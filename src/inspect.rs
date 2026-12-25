//! Quality Control: abre o clipe pronto e confere imagem, som, legendas e enquadramento.
//!
//! Tudo aqui é medido no arquivo final (ou no `.ass` desenhado pelo próprio libass). Quando um
//! problema tem conserto conhecido, `fix` diz qual, e o app gera o clipe de novo uma vez.

use crate::skills::EditingParams;
use crate::state::Beat;
use crate::{face, paths, proc, render, reveng};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Item {
    pub name: String,
    /// "ok", "aviso" ou "falha"
    pub level: String,
    pub detail: String,
    /// "" (sem conserto automático), "repetir" ou "simplificar"
    pub fix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Inspection {
    pub items: Vec<Item>,
    pub passed: bool,
    pub at: u64,
    /// O que o app fez sozinho para corrigir
    pub corrected: String,
    pub duration: f64,
    pub cuts_per_min: f64,
    pub lufs: Option<f64>,
}

pub struct Expect<'a> {
    pub w: u32,
    pub h: u32,
    pub lufs: Option<f64>,
    pub beats: &'a [Beat],
    pub style: Option<&'a EditingParams>,
    /// Estruturas com faixas, listas ou tela preta de propósito
    pub designed: bool,
}

/// Desenha só as legendas num fundo preto e procura texto encostado nas bordas laterais.
/// Devolve (quadros com texto, quadros com texto cortado).
fn text_edges(work: &Path, name: &str, dur: f64) -> Result<(usize, usize)> {
    const W: usize = 270;
    const H: usize = 480;
    let mut c = face::std_command(paths::ffmpeg());
    c.current_dir(work)
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg(format!("color=c=black:s={W}x{H}:r=5:d={dur:.2}"))
        .arg("-vf")
        .arg(format!(
            "ass={name}.ass:fontsdir={}",
            render::quote_filter_path(&paths::fonts_dir())
        ))
        .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut ch = c.spawn()?;
    let mut out = ch.stdout.take().unwrap();
    let mut buf = vec![0u8; W * H];
    let (mut with, mut cut) = (0, 0);
    while out.read_exact(&mut buf).is_ok() {
        if buf.iter().any(|p| *p > 90) {
            with += 1;
        }
        // Vários pixels claros na primeira ou na última coluna: letra cortada
        let edge = |x: usize| (0..H).filter(|y| buf[y * W + x] > 110).count();
        if edge(0) >= 3 || edge(W - 1) >= 3 {
            cut += 1;
        }
    }
    let _ = ch.wait();
    Ok((with, cut))
}

/// Segundos de imagem preta e de imagem parada, e erros de leitura do arquivo.
async fn picture(path: &Path, cancel: &CancellationToken) -> Result<(f64, f64, Vec<String>)> {
    let mut c = proc::command(paths::ffmpeg());
    c.args(["-hide_banner", "-nostats", "-i"]).arg(path).args([
        "-vf",
        "scale=270:-2,blackdetect=d=0.4:pix_th=0.06,freezedetect=n=0.0005:d=2.5",
        "-f",
        "null",
        "-",
    ]);
    let (mut black, mut still, mut errs) = (0.0, 0.0, Vec::new());
    proc::run(c, cancel, |l| {
        let after = |k: &str| {
            l.split_once(k)
                .and_then(|(_, r)| r.split_whitespace().next())
                .and_then(|x| x.parse::<f64>().ok())
        };
        black += after("black_duration:").unwrap_or(0.0);
        still += after("freeze_duration: ").unwrap_or(0.0);
        let low = l.to_lowercase();
        if low.contains("error while decoding")
            || low.contains("invalid data")
            || low.contains("corrupt")
        {
            errs.push(l.chars().take(160).collect());
        }
    })
    .await?;
    Ok((black, still, errs))
}

pub async fn run(
    work: &Path,
    name: &str,
    ex: Expect<'_>,
    cancel: &CancellationToken,
) -> Result<Inspection> {
    let file = work.join(format!("{name}.mp4"));
    let mut items: Vec<Item> = Vec::new();
    let mut add = |n: &str, level: &str, detail: String, fix: &str| {
        items.push(Item {
            name: n.into(),
            level: level.into(),
            detail,
            fix: fix.into(),
        })
    };
    let mut r = Inspection {
        at: crate::state::now(),
        ..Default::default()
    };
    let info = proc::probe(&file).await?;
    r.duration = info.duration;
    let good = info.has_video && info.has_audio && info.duration > 2.0;
    let size = info.width == ex.w && info.height == ex.h;
    add(
        "Arquivo",
        if good && size { "ok" } else { "falha" },
        format!(
            "{}x{}, {:.1} s, {}",
            info.width,
            info.height,
            info.duration,
            if info.has_audio { "com som" } else { "sem som" }
        ),
        if good && size { "" } else { "repetir" },
    );
    if !good {
        r.items = items;
        return Ok(r);
    }

    let (black, still, errs) = picture(&file, cancel).await?;
    if !errs.is_empty() {
        add("Leitura", "falha", errs[0].clone(), "repetir");
    }
    if !ex.designed {
        let bad = black > 0.4;
        add(
            "Tela preta",
            if bad { "falha" } else { "ok" },
            format!("{black:.1} s"),
            if bad { "repetir" } else { "" },
        );
    }
    if still > info.duration * 0.3 {
        add(
            "Imagem parada",
            "aviso",
            format!("{still:.1} s sem movimento"),
            "",
        );
    }

    // Som
    let (lufs, _, peak, silence) = reveng::loudness(&file, cancel).await?;
    r.lufs = lufs;
    match lufs {
        None => add("Volume", "falha", "sem som audível".into(), "repetir"),
        Some(l) => {
            let off = ex.lufs.map(|t| (l - t).abs()).unwrap_or(0.0);
            add(
                "Volume",
                if off > 3.0 { "aviso" } else { "ok" },
                match ex.lufs {
                    Some(t) => format!("{l:.1} LUFS (alvo {t:.1})"),
                    None => format!("{l:.1} LUFS"),
                },
                "",
            );
        }
    }
    if let Some(p) = peak {
        add(
            "Distorção",
            if p > 0.5 { "aviso" } else { "ok" },
            format!("pico de {p:.1} dBTP"),
            "",
        );
    }
    if silence > info.duration * 0.35 {
        add("Silêncio", "aviso", format!("{silence:.1} s sem som"), "");
    }

    // Legendas
    let ass = std::fs::read_to_string(work.join(format!("{name}.ass"))).unwrap_or_default();
    if !ass.is_empty() {
        let (w2, n2, d2) = (work.to_path_buf(), name.to_string(), info.duration);
        if let Ok(Ok((with, cut))) =
            tokio::task::spawn_blocking(move || text_edges(&w2, &n2, d2)).await
        {
            add(
                "Textos",
                if cut > 0 { "falha" } else { "ok" },
                if cut > 0 {
                    format!(
                        "texto cortado na borda em {:.1} s do clipe",
                        cut as f64 / 5.0
                    )
                } else {
                    format!(
                        "na tela em {:.0}% do clipe, dentro das margens",
                        with as f64 / (info.duration * 5.0) * 100.0
                    )
                },
                "",
            );
        }
        let late = ass
            .lines()
            .filter_map(|l| {
                l.strip_prefix("Dialogue: ")?
                    .split(',')
                    .nth(1)
                    .map(ass_secs)
            })
            .filter(|t| *t > info.duration + 0.5)
            .count();
        // A legenda da fala não pode começar depois do fim; a marca d'água passa 1 s de propósito
        add(
            "Tempo das legendas",
            if late > 0 { "falha" } else { "ok" },
            if late > 0 {
                format!("{late} linha(s) depois do fim do clipe")
            } else {
                "todas dentro do clipe".into()
            },
            if late > 0 { "repetir" } else { "" },
        );
    }

    // Rostos
    if !ex.designed
        && let Ok(a) =
            face::analyze_opts(&file, 0.0, info.duration, info.width, info.height, true).await
    {
        let seen: Vec<_> = a
            .frames
            .iter()
            .filter_map(|f| f.faces.iter().max_by(|x, y| x.w.total_cmp(&y.w)))
            .collect();
        if seen.len() > 10 {
            let out = seen
                .iter()
                .filter(|s| s.cx - s.w * 0.42 < 0.0 || s.cx + s.w * 0.42 > 1.0)
                .count() as f64
                / seen.len() as f64;
            add(
                "Enquadramento",
                if out > 0.2 {
                    "falha"
                } else if out > 0.05 {
                    "aviso"
                } else {
                    "ok"
                },
                format!("rosto cortado em {:.0}% do tempo com rosto", out * 100.0),
                if out > 0.2 { "simplificar" } else { "" },
            );
        } else {
            add(
                "Enquadramento",
                "aviso",
                "quase nenhum rosto na tela".into(),
                "",
            );
        }
    }

    // Ritmo
    let cuts = reveng::scene_cuts(&file, cancel).await?;
    r.cuts_per_min = cuts.len() as f64 / (info.duration / 60.0);
    let flash = cuts.windows(2).filter(|w| w[1] - w[0] < 0.25).count();
    add(
        "Cortes",
        if flash > 2 { "aviso" } else { "ok" },
        if flash > 0 {
            format!("{flash} plano(s) com menos de 0,25 s")
        } else {
            format!("{:.0} por minuto", r.cuts_per_min)
        },
        if flash > 4 { "simplificar" } else { "" },
    );
    if let Some(s) = ex.style.filter(|s| s.cuts_per_min > 0.0) {
        let k = r.cuts_per_min / s.cuts_per_min;
        add(
            "Ritmo do canal",
            if (0.4..=2.5).contains(&k) {
                "ok"
            } else {
                "aviso"
            },
            format!(
                "{:.0} cortes por minuto; as referências têm {:.0}",
                r.cuts_per_min, s.cuts_per_min
            ),
            "",
        );
    }

    // Efeitos
    let missing = ex
        .beats
        .iter()
        .filter(|b| b.kind == "ref" && !work.join(&b.image).is_file())
        .count();
    if missing > 0 {
        add(
            "Inserts",
            "falha",
            format!("{missing} arquivo(s) sumiram"),
            "",
        );
    }
    let mut on: Vec<(f64, f64)> = ex
        .beats
        .iter()
        .filter(|b| b.kind != "punch")
        .map(|b| (b.t, b.t + b.dur))
        .collect();
    on.sort_by(|a, b| a.0.total_cmp(&b.0));
    let over = on.windows(2).filter(|w| w[1].0 < w[0].1 - 0.3).count();
    if over > 0 {
        add(
            "Efeitos",
            "aviso",
            format!("{over} efeito(s) um sobre o outro"),
            "",
        );
    }
    r.passed = items.iter().all(|i| i.level != "falha");
    r.items = items;
    Ok(r)
}

/// "0:00:12.34" em segundos.
fn ass_secs(s: &str) -> f64 {
    s.trim()
        .split(':')
        .fold(0.0, |a, p| a * 60.0 + p.parse::<f64>().unwrap_or(0.0))
}

/// Conserto pedido pela inspeção, se houver.
pub fn wanted_fix(i: &Inspection) -> Option<String> {
    ["simplificar", "repetir"]
        .into_iter()
        .find(|f| i.items.iter().any(|x| x.level == "falha" && x.fix == *f))
        .map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escolhe_o_conserto() {
        let it = |l: &str, f: &str| Item {
            level: l.into(),
            fix: f.into(),
            ..Default::default()
        };
        let mut i = Inspection {
            items: vec![it("falha", "repetir"), it("falha", "simplificar")],
            ..Default::default()
        };
        assert_eq!(wanted_fix(&i).as_deref(), Some("simplificar"));
        i.items = vec![it("aviso", "simplificar"), it("falha", "")];
        assert_eq!(wanted_fix(&i), None);
        assert!((ass_secs("0:01:02.50") - 62.5).abs() < 1e-9);
    }
}

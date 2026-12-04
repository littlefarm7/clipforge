//! Renderização dos clipes com ffmpeg: corte, reenquadramento e legendas animadas.

use crate::config::Config;
use crate::face;
use crate::paths;
use crate::proc::{self, ProbeInfo};
use crate::transcribe::{Transcript, Word};
use anyhow::{Context, Result};
use std::fmt::Write as _;
use std::path::Path;
use tokio_util::sync::CancellationToken;

pub(crate) fn ass_color(hex: &str) -> String {
    let h = hex.trim().trim_start_matches('#');
    let (r, g, b) = if h.len() == 6 {
        (&h[0..2], &h[2..4], &h[4..6])
    } else {
        ("FF", "FF", "FF")
    };
    format!(
        "&H00{}{}{}&",
        b.to_uppercase(),
        g.to_uppercase(),
        r.to_uppercase()
    )
}

pub(crate) fn ass_time(t: f64) -> String {
    let t = t.max(0.0);
    let cs = (t * 100.0).round() as u64;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360000,
        (cs / 6000) % 60,
        (cs / 100) % 60,
        cs % 100
    )
}

pub(crate) fn ass_escape(s: &str) -> String {
    s.replace('\\', "＼").replace('{', "(").replace('}', ")")
}

/// Gera legendas estilo "karaokê": grupos curtos com a palavra atual destacada.
/// `position` substitui a posição configurada (a tela dividida usa o meio, na emenda).
/// Nos trechos de `split_parts` (segundos do clipe) as legendas também vão para o meio.
#[allow(clippy::too_many_arguments)]
pub fn build_ass(
    cfg: &Config,
    words: &[Word],
    start: f64,
    end: f64,
    w: u32,
    h: u32,
    position: Option<&str>,
    split_parts: &[(f64, f64)],
) -> String {
    let scale = w.min(h) as f64 / 1080.0;
    let size = (cfg.sub_size as f64 * scale).round();
    let vertical = h > w;
    let (align, margin_v) = match position.unwrap_or(cfg.sub_position.as_str()) {
        "middle" => (5, 0.0),
        "top" => (8, h as f64 * 0.12),
        _ => (2, h as f64 * if vertical { 0.20 } else { 0.10 }),
    };
    let (font, bold) = match cfg.sub_font.as_str() {
        "Poppins" => ("Poppins", -1),
        "Anton" => ("Anton", 0),
        other => (other, -1),
    };
    let outline = (size * 0.08).max(2.0).round();
    let mut s = String::new();
    let _ = write!(
        s,
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {w}\nPlayResY: {h}\nWrapStyle: 0\nScaledBorderAndShadow: yes\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,{font},{size},{primary},&H000000FF&,&H00000000&,&H96000000&,{bold},0,0,0,100,100,1,0,1,{outline},{shadow},{align},{ml},{ml},{mv},1\n\n\
Style: Marca,Poppins,{wm_size},&H8CFFFFFF&,&H000000FF&,&HC8000000&,&HFF000000&,-1,0,0,0,100,100,1,0,1,{wm_outline},0,5,0,0,0,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        primary = ass_color(&cfg.sub_color),
        shadow = (outline * 0.6).round(),
        ml = (w as f64 * 0.08).round(),
        mv = margin_v.round(),
        wm_size = (46.0 * scale).round(),
        wm_outline = (2.0 * scale).max(1.0).round(),
    );
    // Marca d'água semitransparente com o @ do perfil, durante o clipe inteiro.
    // Fica fora do caminho das legendas: perto da borda, ou um pouco abaixo do meio.
    if let Some(text) = cfg.watermark_text() {
        let y = match cfg.watermark_position.as_str() {
            "middle" => h as f64 * 0.58,
            "bottom" => h as f64 * if vertical { 0.92 } else { 0.93 },
            _ => h as f64 * if vertical { 0.07 } else { 0.08 },
        };
        let _ = writeln!(
            s,
            "Dialogue: 1,{},{},Marca,,0,0,0,,{{\\pos({},{})}}{}",
            ass_time(0.0),
            ass_time((end - start).max(0.1) + 1.0),
            (w as f64 / 2.0).round(),
            y.round(),
            ass_escape(&text)
        );
    }
    let hl = ass_color(&cfg.sub_highlight);
    let words: Vec<Word> = words
        .iter()
        .filter(|x| x.end > start && x.start < end)
        .map(|x| Word {
            start: (x.start - start).max(0.0),
            end: (x.end - start).min(end - start),
            text: if cfg.sub_uppercase {
                crate::transcribe::tidy(&x.text).to_uppercase()
            } else {
                crate::transcribe::tidy(&x.text).to_string()
            },
        })
        .collect();
    // Agrupa palavras em linhas curtas
    let per = cfg.words_per_line.clamp(1, 8) as usize;
    let mut groups: Vec<Vec<Word>> = Vec::new();
    let mut cur: Vec<Word> = Vec::new();
    for (i, wd) in words.iter().enumerate() {
        let gap = words.get(i + 1).map(|n| n.start - wd.end).unwrap_or(99.0);
        let punct = wd.text.ends_with(['.', '?', '!', ',', ';', ':', '…']);
        cur.push(wd.clone());
        let chars: usize = cur.iter().map(|x| x.text.chars().count() + 1).sum();
        if cur.len() >= per || punct || gap > 0.6 || chars > 22 {
            groups.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    for (gi, g) in groups.iter().enumerate() {
        let next_start = groups.get(gi + 1).map(|n| n[0].start).unwrap_or(f64::MAX);
        let g_end = (g.last().unwrap().end + 0.25).min(next_start);
        for (i, wd) in g.iter().enumerate() {
            let t0 = if i == 0 {
                wd.start
            } else {
                wd.start.max(g[i - 1].start)
            };
            let t1 = if i + 1 < g.len() {
                g[i + 1].start
            } else {
                g_end
            };
            if t1 - t0 < 0.01 {
                continue;
            }
            let text = g
                .iter()
                .enumerate()
                .map(|(j, x)| {
                    let t = ass_escape(x.text.trim_end_matches([',', ';']));
                    if j == i {
                        format!("{{\\c{hl}\\fscx108\\fscy108}}{t}{{\\r}}")
                    } else {
                        t
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            // Durante a tela dividida, a legenda fica no meio (na emenda das duas imagens)
            let mid = if split_parts.iter().any(|(a, b)| t0 >= *a && t0 < *b) {
                "{\\an5}"
            } else {
                ""
            };
            let _ = writeln!(
                s,
                "Dialogue: 0,{},{},Default,,0,0,0,,{mid}{}",
                ass_time(t0),
                ass_time(t1),
                text
            );
        }
    }
    s
}

/// Codificação do vídeo final (qualidade, cores BT.709, fluidez).
pub(crate) fn video_args(cfg: &Config, fps: f64) -> Vec<String> {
    let mut a: Vec<&str> = if cfg.quality == "720" {
        // "Mais rápida": prioriza o tempo de renderização
        vec!["-c:v", "libx264", "-preset", "veryfast", "-crf", "21"]
    } else {
        // Máxima nitidez: compressão cuidadosa, qualidade visual próxima do original
        vec![
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "17",
            "-profile:v",
            "high",
            "-level:v",
            "4.2",
            "-bf",
            "3",
            "-aq-mode",
            "3",
        ]
    };
    // Cores no padrão de vídeo HD, para não ficarem lavadas no celular
    a.extend([
        "-pix_fmt",
        "yuv420p",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-color_range",
        "tv",
    ]);
    let mut v: Vec<String> = a.into_iter().map(String::from).collect();
    v.extend([
        "-r".into(),
        fps.to_string(),
        "-g".into(),
        (fps * 2.0).to_string(),
    ]);
    v
}

/// Quadros por segundo do clipe: 60 quando o original tiver, senão 30.
pub(crate) fn output_fps(cfg: &Config, info: &ProbeInfo) -> f64 {
    if cfg.quality != "720" && info.fps >= 47.0 {
        60.0
    } else {
        30.0
    }
}

/// Gera a miniatura do clipe (um quadro perto do começo).
pub(crate) async fn thumbnail(work: &Path, name: &str, dur: f64) {
    let mut c = crate::proc::command(paths::ffmpeg());
    c.current_dir(work);
    c.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-ss",
        &format!("{:.2}", (dur * 0.3).min(3.0)),
        "-i",
        &format!("{name}.mp4"),
    ]);
    c.args([
        "-frames:v",
        "1",
        "-vf",
        "scale=360:-2",
        "-q:v",
        "4",
        &format!("{name}.jpg"),
    ]);
    let _ = proc::output(c).await;
}

pub(crate) fn quote_filter_path(p: &Path) -> String {
    // O ffmpeg aceita "/" no Windows; ":" (de "C:") precisa ser escapado no filtro
    let s = p.to_string_lossy().replace('\\', "/");
    format!("'{}'", s.replace('\'', "'\\''").replace(':', "\\:"))
}

pub struct RenderJob<'a> {
    pub cfg: &'a Config,
    pub src: &'a Path,
    pub info: &'a ProbeInfo,
    pub transcript: &'a Transcript,
    pub work: &'a Path,
    pub name: &'a str,
    pub start: f64,
    pub end: f64,
    /// Enquadramento escolhido para o clipe: "auto", "speaker", "split", "center" ou "fit"
    pub framing: &'a str,
    /// Estrutura de edição (ver `structures`); "classic" usa o caminho abaixo
    pub structure: &'a str,
    pub clip: &'a crate::state::Clip,
}

/// Filtros da tela dividida: duas metades empilhadas, cada uma aproximada no rosto de
/// uma pessoa (o rosto ocupa cerca de um terço da largura). `input` é o rótulo de
/// entrada e `out` o de saída.
fn split_chain(
    input: &str,
    out: &str,
    top: face::Spot,
    bottom: face::Spot,
    src: (f64, f64),
    w: u32,
    h: u32,
) -> String {
    let (sw0, sh0) = src;
    let ph = (h / 4) * 2;
    let even = |v: f64| ((v / 2.0).round() as u32).max(1) * 2;
    let panel = |p: face::Spot| {
        // Largura do recorte: rosto ≈ 32% da largura do painel, sem passar da imagem
        let mut cw = (p.w * sw0 / 0.32).max(w as f64 * 0.5);
        let mut ch = cw * ph as f64 / w as f64;
        if ch > sh0 {
            ch = sh0;
            cw = ch * w as f64 / ph as f64;
        }
        if cw > sw0 {
            cw = sw0;
            ch = cw * ph as f64 / w as f64;
        }
        let (cw, ch) = (even(cw).min(even(sw0) - 2), even(ch).min(even(sh0) - 2));
        // Rosto um pouco acima do centro do painel
        let x = ((p.x * sw0 - cw as f64 / 2.0).clamp(0.0, sw0 - cw as f64) as u32 / 2) * 2;
        let y = ((p.y * sh0 - ch as f64 * 0.42).clamp(0.0, sh0 - ch as f64) as u32 / 2) * 2;
        let sharp = if w as f64 / cw as f64 > 1.1 {
            ",unsharp=5:5:0.6:5:5:0.0"
        } else {
            ""
        };
        format!("crop={cw}:{ch}:{x}:{y},scale={w}:{ph}:flags=lanczos{sharp}")
    };
    format!(
        "[{input}]split=2[sa][sb];[sa]{}[st];[sb]{}[su];[st][su]vstack,scale={w}:{h},setsar=1[{out}]",
        panel(top),
        panel(bottom)
    )
}

/// Renderiza o clipe e devolve a descrição do enquadramento usado.
pub async fn render(
    job: RenderJob<'_>,
    cancel: &CancellationToken,
    mut progress: impl FnMut(f32),
) -> Result<String> {
    if job.structure != "classic" && job.info.has_video {
        return crate::edit::render(&job, cancel, progress).await;
    }
    let cfg = job.cfg;
    let (w, h) = cfg.out_size();
    let dur = (job.end - job.start).max(0.5);
    // Mantém a fluidez do original: 60 quadros/s quando o vídeo tiver, senão 30
    let fps = output_fps(cfg, job.info);
    let mut graph;
    let mut inputs: Vec<String> = vec![];
    let mut framing_desc = String::from("Só áudio");
    let mut sub_position: Option<&str> = None;
    let mut split_parts: Vec<(f64, f64)> = Vec::new();

    if !job.info.has_video {
        // Só áudio (podcast): fundo escuro + legendas
        inputs.extend([
            "-f".into(),
            "lavfi".into(),
            "-t".into(),
            format!("{dur:.3}"),
            "-i".into(),
            format!("color=c=0x111318:s={w}x{h}:r={fps}"),
        ]);
        graph = "[1:v]setsar=1[v0]".to_string();
    } else {
        let (sw0, sh0) = (job.info.width.max(1) as f64, job.info.height.max(1) as f64);
        // Largura da imagem escalada para a altura de saída
        let sw = ((sw0 * h as f64 / sh0 / 2.0).round() as u32) * 2;
        let mut mode = cfg.crop_mode.as_str();
        if mode == "face" && sw <= w + 8 {
            mode = "center";
        }
        // Quanto a imagem é ampliada: acima de 10% recebe um leve realce de nitidez
        let upscale = if mode == "blur" {
            (w as f64 / sw0).min(h as f64 / sh0)
        } else {
            (w as f64 / sw0).max(h as f64 / sh0)
        };
        let sharpen = if upscale > 1.1 {
            ",unsharp=5:5:0.6:5:5:0.0"
        } else {
            ""
        };
        // Escolha do enquadramento: a do clipe (se houver) ou a geral
        let choice = match job.framing {
            "" | "auto" => match mode {
                "center" => "center",
                "blur" => "fit",
                _ => "auto",
            },
            c => c,
        };
        let crop_frac = w as f64 / sw as f64;
        let plan = if sw <= w + 8 && choice != "fit" {
            // Vídeo original já vertical: não há o que recortar dos lados
            face::plan(&face::Analysis::default(), crop_frac, "center")
        } else if choice == "center" || choice == "fit" {
            face::plan(&face::Analysis::default(), crop_frac, choice)
        } else {
            match face::analyze(job.src, job.start, dur, job.info.width, job.info.height).await {
                Ok(a) => face::plan(&a, crop_frac, choice),
                Err(e) => {
                    eprintln!("análise de enquadramento falhou: {e:#}");
                    face::plan(&face::Analysis::default(), crop_frac, "center")
                }
            }
        };
        framing_desc = plan.desc.clone();
        graph = match plan.layout {
            face::Layout::Fit => format!(
                "[0:v]split=2[a][b];[a]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},boxblur=20:2[bg];\
[b]scale={w}:{h}:force_original_aspect_ratio=decrease:flags=lanczos{sharpen}[fg];[bg][fg]overlay=(W-w)/2:(H-h)/2,setsar=1[v0]"
            ),
            face::Layout::Split(top, bottom) => {
                sub_position = Some("middle");
                split_chain("0:v", "v0", top, bottom, (sw0, sh0), w, h)
            }
            face::Layout::Path => {
                let path = face::camera_path(&plan.targets, &plan.hard_cuts, crop_frac, dur, fps);
                let max_x = (sw - w) as f64;
                let to_x = |c: f64| (c * sw as f64 - w as f64 / 2.0).clamp(0.0, max_x).round();
                let x0 = path
                    .first()
                    .map(|c| to_x(*c))
                    .unwrap_or((max_x / 2.0).round());
                // Uma posição por quadro: movimento contínuo (ou corte seco quando planejado)
                let mut cmds = String::new();
                let mut prev = x0;
                for (k, c) in path.iter().enumerate() {
                    let x = to_x(*c);
                    if x != prev {
                        let _ = writeln!(cmds, "{:.4} crop@cf x {x};", k as f64 / fps);
                        prev = x;
                    }
                }
                let cmd_name = format!("{}.cmd", job.name);
                tokio::fs::write(job.work.join(&cmd_name), &cmds).await?;
                let send = if cmds.is_empty() {
                    String::new()
                } else {
                    format!("sendcmd=f={cmd_name},")
                };
                match plan.split_pos.filter(|_| !plan.split_parts.is_empty()) {
                    // Clipe misto: segue quem fala e mostra a tela dividida só na conversa rápida
                    Some((top, bottom)) => {
                        split_parts = plan.split_parts.clone();
                        let enable: Vec<String> = plan
                            .split_parts
                            .iter()
                            .map(|(a, b)| format!("between(t\\,{a:.2}\\,{b:.2})"))
                            .collect();
                        format!(
                            "[0:v]split=2[pa][pb];[pa]scale={sw}:{h}:flags=lanczos,{send}crop@cf={w}:{h}:{x0}:0{sharpen},setsar=1[pv];\
{};[pv][sv]overlay=0:0:enable='{}'[v0]",
                            split_chain("pb", "sv", top, bottom, (sw0, sh0), w, h),
                            enable.join("+")
                        )
                    }
                    None => format!(
                        "[0:v]scale={sw}:{h}:flags=lanczos,{send}crop@cf={w}:{h}:{x0}:0{sharpen},setsar=1[v0]"
                    ),
                }
            }
            face::Layout::Center => format!(
                "[0:v]scale={w}:{h}:force_original_aspect_ratio=increase:flags=lanczos,crop={w}:{h}{sharpen},setsar=1[v0]"
            ),
        };
    }

    let with_subs = cfg.subtitles && !job.transcript.words.is_empty();
    let hook = cfg.hook_title && !job.clip.title.trim().is_empty();
    if with_subs || cfg.watermark_text().is_some() || hook {
        let ass_name = format!("{}.ass", job.name);
        let ass = build_ass(
            cfg,
            if with_subs {
                &job.transcript.words
            } else {
                &[]
            },
            job.start,
            job.end,
            w,
            h,
            sub_position,
            &split_parts,
        );
        let ass = if hook {
            let sc = crate::captions::Scene { cfg, w, h, dur };
            crate::captions::with_hook(ass, &sc, &job.clip.title)
        } else {
            ass
        };
        tokio::fs::write(job.work.join(&ass_name), ass).await?;
        let _ = write!(
            graph,
            ";[v0]ass={ass_name}:fontsdir={}[v]",
            quote_filter_path(&paths::fonts_dir())
        );
    } else {
        graph.push_str(";[v0]null[v]");
    }

    let out = format!("{}.mp4", job.name);
    let mut c = crate::proc::command(paths::ffmpeg());
    c.current_dir(job.work);
    c.args(["-hide_banner", "-y", "-nostats", "-progress", "pipe:1"]);
    c.args([
        "-ss",
        &format!("{:.3}", job.start),
        "-t",
        &format!("{dur:.3}"),
        "-i",
    ])
    .arg(job.src);
    c.args(&inputs);
    c.args(["-filter_complex", &graph, "-map", "[v]", "-map", "0:a?"]);
    c.args(video_args(cfg, fps));
    c.args([
        "-c:a",
        "aac",
        "-b:a",
        "192k",
        "-ar",
        "48000",
        "-movflags",
        "+faststart",
        "-shortest",
    ]);
    c.args(["-threads", &cfg.threads().to_string()]);
    c.arg(&out);
    proc::run(c, cancel, |line| {
        if let Some(v) = line
            .strip_prefix("out_time_us=")
            .or_else(|| line.strip_prefix("out_time_ms="))
            && let Ok(us) = v.trim().parse::<f64>()
        {
            progress(((us / 1e6) / dur).clamp(0.0, 1.0) as f32);
        }
    })
    .await
    .context("falha ao renderizar o clipe")?;

    thumbnail(job.work, job.name, dur).await;
    Ok(framing_desc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marca_dagua_com_arroba_do_perfil() {
        let mut cfg = Config::default();
        assert!(!build_ass(&cfg, &[], 0.0, 10.0, 1080, 1920, None, &[]).contains("Marca,,"));
        cfg.watermark = "  meu perfil ".into();
        assert_eq!(cfg.watermark_text().as_deref(), Some("@meuperfil"));
        cfg.watermark = "@@canal".into();
        let ass = build_ass(&cfg, &[], 0.0, 10.0, 1080, 1920, None, &[]);
        assert!(
            ass.contains("Marca,,0,0,0,,{\\pos(540,134)}@canal"),
            "{ass}"
        );
        cfg.watermark = "@".into();
        assert!(cfg.watermark_text().is_none());
    }
}

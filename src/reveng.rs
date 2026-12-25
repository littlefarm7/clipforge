//! Engenharia reversa de canais de cortes.
//!
//! O que é **medido** (`Measured`, calculado pelo app), o que foi **visto** nos quadros (`Seen`,
//! por um modelo com visão) e o que foi **interpretado** da fala (`Study`) ficam separados. O que
//! não pôde ser analisado vai para `gaps` e aparece no Blueprint: nada é preenchido por suposição.
//!
//! Método inspirado no REV (reverse-engineer-video, MIT) e no Vortex Studio; código próprio.

use crate::channels::{self, Channel, Reference};
use crate::config::Config;
use crate::llm::{Llm, extract_json};
use crate::transcribe::Transcript;
use crate::{face, paths, proc};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Measured {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub aspect: String,
    /// Momentos dos cortes (segundos)
    pub cuts: Vec<f64>,
    pub cuts_per_min: f64,
    pub avg_shot: f64,
    /// Volume integrado (LUFS), variação (LU) e pico (dBTP)
    pub lufs: Option<f64>,
    pub lra: Option<f64>,
    pub peak: Option<f64>,
    /// Parte do vídeo em silêncio (0..1)
    pub silence: Option<f64>,
    /// Rosto principal: centro e largura (0..1 da imagem), e parte do tempo com rosto
    pub face_x: Option<f64>,
    pub face_y: Option<f64>,
    pub face_w: Option<f64>,
    pub face_time: f64,
    /// Parte do tempo com duas pessoas ou mais
    pub two_people: f64,
    /// Cortes que continuam na mesma cena com outro tamanho (zoom seco), por minuto
    pub punch_ins_per_min: f64,
    /// Momentos em que uma imagem entra por cima da cena
    pub overlays: Vec<f64>,
    /// Onde elas ficam: topo e altura da caixa (0..1 da altura do vídeo)
    pub overlay_top: Option<f64>,
    pub overlay_height: Option<f64>,
    /// Fala
    pub words_per_min: Option<f64>,
    pub first_word: Option<f64>,
    pub tail: Option<f64>,
}

/// Resumo do que foi visto nos quadros. As frequências são contadas pelo app a partir da
/// descrição quadro a quadro; o modelo não informa porcentagens.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Seen {
    pub model: String,
    pub frames: Vec<FrameSeen>,
    pub style: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FrameSeen {
    pub t: f64,
    pub caption: String,
    /// "top", "middle", "bottom" ou ""
    pub caption_position: String,
    /// Medidas nas letras pelo app (modelos com visão erram cores)
    pub caption_color: String,
    pub caption_highlight: String,
    /// Título fixo ou de abertura (fora da legenda da fala)
    pub title: String,
    /// "none", "overlay" ou "fullscreen"
    pub insert: String,
    pub insert_what: String,
    pub split_screen: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Study {
    pub model: String,
    pub subject: String,
    /// "pergunta", "afirmacao", "historia", "numero", "piada", "conflito", "revelacao", "outro"
    pub hook_type: String,
    pub hook: String,
    pub structure: String,
    pub emotions: Vec<String>,
    /// "conclusao", "punchline", "risada", "pergunta", "corte_seco", "chamada", "outro"
    pub ending: String,
    pub context: String,
    pub why: String,
}

// ---------- Medição ----------

fn aspect_of(w: u32, h: u32) -> String {
    let r = w as f64 / h.max(1) as f64;
    [
        ("9:16", 0.5625),
        ("4:5", 0.8),
        ("1:1", 1.0),
        ("16:9", 1.7778),
    ]
    .into_iter()
    .min_by(|a, b| (a.1 - r).abs().total_cmp(&(b.1 - r).abs()))
    .map(|a| a.0.to_string())
    .unwrap_or_default()
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    (!v.is_empty()).then(|| v[v.len() / 2])
}

fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

/// Volume integrado, variação e pico de um arquivo (EBU R128), e o total de silêncio.
pub async fn loudness(
    path: &Path,
    cancel: &CancellationToken,
) -> Result<(Option<f64>, Option<f64>, Option<f64>, f64)> {
    let mut c = proc::command(paths::ffmpeg());
    c.args(["-hide_banner", "-nostats", "-i"]).arg(path).args([
        "-vn",
        "-af",
        "silencedetect=noise=-38dB:d=0.35,ebur128=peak=true:framelog=verbose",
        "-f",
        "null",
        "-",
    ]);
    let (mut i, mut lra, mut pk, mut sil, mut summary) = (None, None, None, 0.0, false);
    proc::run(c, cancel, |l| {
        let l = l.trim();
        let num = |s: &str| s.split_whitespace().next().and_then(|x| x.parse().ok());
        if l.contains("Summary:") {
            summary = true;
        }
        if let Some((_, r)) = l.split_once("silence_duration: ") {
            sil += num(r).unwrap_or(0.0);
        }
        if summary {
            if let Some(r) = l.strip_prefix("I:") {
                i = num(r);
            } else if let Some(r) = l.strip_prefix("LRA:") {
                lra = num(r);
            } else if let Some(r) = l.strip_prefix("Peak:") {
                pk = num(r);
            }
        }
    })
    .await?;
    let ok = |v: Option<f64>| v.filter(|x: &f64| x.is_finite() && *x > -70.0);
    Ok((ok(i), lra, pk, sil))
}

/// Momentos em que a imagem muda de uma vez (cortes). Fusões lentas não são detectadas.
pub async fn scene_cuts(path: &Path, cancel: &CancellationToken) -> Result<Vec<f64>> {
    let mut c = proc::command(paths::ffmpeg());
    c.args(["-hide_banner", "-nostats", "-i"]).arg(path).args([
        "-an",
        "-vf",
        "scale=256:-2,select='gt(scene,0.28)',metadata=print:file=-",
        "-f",
        "null",
        "-",
    ]);
    let mut out: Vec<f64> = Vec::new();
    proc::run(c, cancel, |l| {
        if let Some((_, r)) = l.split_once("pts_time:")
            && let Some(t) = r
                .split_whitespace()
                .next()
                .and_then(|x| x.parse::<f64>().ok())
            && out.last().is_none_or(|p| t - p > 0.12)
        {
            out.push(round(t, 3));
        }
    })
    .await?;
    Ok(out)
}

/// Linhas com uma borda reta de lado a lado: o topo e a base de uma imagem colada na cena.
/// Cenas filmadas quase nunca têm uma borda dessas na largura toda.
fn straight_edges(f: &[u8], w: usize, h: usize) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for y in 2..h - 2 {
        let (a, b) = (&f[(y - 1) * w..y * w], &f[(y + 1) * w..(y + 2) * w]);
        let n = a
            .iter()
            .zip(b)
            .filter(|(p, q)| p.abs_diff(**q) > 14)
            .count();
        if n * 100 >= w * 80 && out.last().is_none_or(|l| y - l > 3) {
            out.push(y);
        }
    }
    out
}

/// Procura imagens coladas por cima da cena. `edges` são as bordas de cada quadro. Devolve o
/// quadro em que cada uma entra e as linhas do topo e da base.
fn find_overlays(edges: &[Vec<usize>], h: usize, fps: f64) -> Vec<(usize, usize, usize)> {
    // Bordas que ficam quase o vídeo todo são do formato (faixa preta, tela dividida)
    let common = |y: usize| {
        let n = edges
            .iter()
            .filter(|e| e.iter().any(|x| x.abs_diff(y) <= 2))
            .count();
        n * 100 > edges.len() * 35
    };
    let boxes: Vec<Option<(usize, usize)>> = edges
        .iter()
        .map(|e| {
            let e: Vec<usize> = e.iter().copied().filter(|y| !common(*y)).collect();
            e.iter()
                .flat_map(|a| e.iter().map(move |b| (*a, *b)))
                .filter(|(a, b)| b > a && (h * 15 / 100..=h * 72 / 100).contains(&(b - a)))
                .max_by_key(|(a, b)| b - a)
        })
        .collect();
    let (gap, min) = ((fps * 0.45).ceil() as usize, (fps * 0.4).ceil() as usize);
    let mut out = Vec::new();
    let mut i = 0;
    while i < boxes.len() {
        let Some((top, base)) = boxes[i] else {
            i += 1;
            continue;
        };
        let (start, mut end, mut n) = (i, i, 0);
        while i < boxes.len() && i - end <= gap {
            if boxes[i].is_some() {
                end = i;
                n += 1;
            }
            i += 1;
        }
        if n >= min {
            out.push((start, top, base));
        }
    }
    out
}

/// Momentos em que entram e, na mediana, o topo e a altura da caixa.
async fn overlays(
    path: &Path,
    dur: f64,
    cancel: &CancellationToken,
) -> Result<(Vec<f64>, Option<f64>, Option<f64>)> {
    const W: usize = 90;
    const H: usize = 240;
    const FPS: f64 = 6.0;
    let mut c = proc::command(paths::ffmpeg());
    c.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-t",
        &format!("{:.1}", dur.min(300.0)),
        "-i",
    ])
    .arg(path)
    .args([
        "-an",
        "-vf",
        &format!("fps={FPS},scale={W}:{H}:flags=area"),
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
        "-",
    ]);
    let v = tokio::select! {
        v = proc::output(c) => v?,
        _ = cancel.cancelled() => anyhow::bail!("Cancelado"),
    };
    let edges: Vec<Vec<usize>> = v
        .chunks_exact(W * H)
        .map(|f| straight_edges(f, W, H))
        .collect();
    let v = find_overlays(&edges, H, FPS);
    let mid = |k: &dyn Fn(&(usize, usize, usize)) -> usize| {
        median(v.iter().map(|x| k(x) as f64 / H as f64).collect()).map(|m| round(m, 3))
    };
    Ok((
        v.iter().map(|x| round(x.0 as f64 / FPS, 1)).collect(),
        mid(&|x| x.1),
        mid(&|x| x.2 - x.1),
    ))
}

/// Dos cortes achados, quantos continuam na mesma cena: as cores antes e depois são quase as
/// mesmas. Uma troca de câmera ou de pessoa muda o fundo e as cores.
async fn punch_ins(path: &Path, cuts: &[f64], cancel: &CancellationToken) -> Result<usize> {
    const W: usize = 48;
    const H: usize = 48;
    const FPS: f64 = 10.0;
    if cuts.is_empty() {
        return Ok(0);
    }
    let mut c = proc::command(paths::ffmpeg());
    c.args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args([
            "-an",
            "-vf",
            &format!("fps={FPS},scale={W}:{H}"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ]);
    let v = tokio::select! {
        v = proc::output(c) => v?,
        _ = cancel.cancelled() => anyhow::bail!("Cancelado"),
    };
    let frames: Vec<&[u8]> = v.chunks_exact(W * H * 3).collect();
    let hist = |f: &[u8]| {
        let mut h = [0f64; 125];
        for p in f.chunks_exact(3) {
            let k = |v: u8| (v as usize * 5) / 256;
            h[k(p[0]) * 25 + k(p[1]) * 5 + k(p[2])] += 1.0 / (W * H) as f64;
        }
        h
    };
    let at =
        |t: f64| frames.get(((t * FPS).round().max(0.0) as usize).min(frames.len().max(1) - 1));
    Ok(cuts
        .iter()
        .filter(|t| {
            let (Some(a), Some(b)) = (at(**t - 0.2), at(**t + 0.15)) else {
                return false;
            };
            let (a, b) = (hist(a), hist(b));
            let same: f64 = a.iter().zip(&b).map(|(x, y)| x.min(*y)).sum();
            if crate::paths::env("DEBUG_CUTS").is_some() {
                eprintln!("{t:.2} {same:.2}");
            }
            same >= SAME_SCENE
        })
        .count())
}

/// Sobreposição mínima das cores para dois quadros serem da mesma cena.
const SAME_SCENE: f64 = 0.72;

pub async fn measure(
    src: &Path,
    transcript: Option<&Transcript>,
    cancel: &CancellationToken,
) -> Result<Measured> {
    let info = proc::probe(src)
        .await
        .context("não foi possível ler o vídeo")?;
    ensure!(info.duration > 1.0, "o vídeo é muito curto");
    let mut m = Measured {
        duration: round(info.duration, 2),
        width: info.width,
        height: info.height,
        fps: round(info.fps, 2),
        ..Default::default()
    };
    let min = info.duration / 60.0;
    if info.has_video {
        m.aspect = aspect_of(info.width, info.height);
        m.cuts = scene_cuts(src, cancel).await?;
        m.cuts_per_min = round(m.cuts.len() as f64 / min, 1);
        m.avg_shot = round(info.duration / (m.cuts.len() + 1) as f64, 2);
        (m.overlays, m.overlay_top, m.overlay_height) =
            overlays(src, info.duration, cancel).await?;
        m.punch_ins_per_min = round(punch_ins(src, &m.cuts, cancel).await? as f64 / min, 1);
        // Rostos: até 3 minutos bastam para o enquadramento típico
        let look = info.duration.min(180.0);
        if let Ok(a) = face::analyze_opts(src, 0.0, look, info.width, info.height, true).await
            && !a.frames.is_empty()
        {
            let n = a.frames.len() as f64;
            let main: Vec<Option<(f64, f64, f64)>> = a
                .frames
                .iter()
                .map(|f| {
                    f.faces
                        .iter()
                        .max_by(|x, y| x.w.total_cmp(&y.w))
                        .map(|s| (s.cx, s.cy, s.w))
                })
                .collect();
            let pick = |k: fn(&(f64, f64, f64)) -> f64| {
                median(main.iter().flatten().map(k).collect()).map(|v| round(v, 3))
            };
            m.face_x = pick(|s| s.0);
            m.face_y = pick(|s| s.1);
            m.face_w = pick(|s| s.2);
            m.face_time = round(main.iter().flatten().count() as f64 / n, 2);
            m.two_people = round(
                a.frames.iter().filter(|f| f.faces.len() >= 2).count() as f64 / n,
                2,
            );
        }
    }
    if info.has_audio {
        let (i, lra, pk, sil) = loudness(src, cancel).await?;
        (m.lufs, m.lra, m.peak) = (i, lra, pk);
        m.silence = Some(round((sil / info.duration).clamp(0.0, 1.0), 3));
    }
    if let Some(t) = transcript.filter(|t| t.words.len() >= 5) {
        let (a, b) = (t.words[0].start, t.words[t.words.len() - 1].end);
        m.words_per_min = Some(round(t.words.len() as f64 / ((b - a).max(1.0) / 60.0), 0));
        m.first_word = Some(round(a, 2));
        m.tail = Some(round((info.duration - b).max(0.0), 2));
    }
    Ok(m)
}

/// Extrai quadros (JPEG) nos momentos pedidos.
pub async fn frames(src: &Path, times: &[f64], dir: &Path, height: u32) -> Result<Vec<Vec<u8>>> {
    tokio::fs::create_dir_all(dir).await?;
    let mut out = Vec::new();
    for (i, t) in times.iter().enumerate() {
        let f = dir.join(format!("{:02}.jpg", i + 1));
        let mut c = proc::command(paths::ffmpeg());
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-ss"])
            .arg(format!("{t:.3}"))
            .arg("-i")
            .arg(src)
            .args(["-frames:v", "1", "-q:v", "3", "-vf"])
            .arg(format!("scale=-2:{height}"))
            .arg(&f);
        proc::output(c).await?;
        out.push(tokio::fs::read(&f).await?);
    }
    Ok(out)
}

/// Medidas de um vídeo e das letras de quadros soltos, para conferência.
pub async fn diagnose(args: &[String]) -> Result<String> {
    let mut out = String::new();
    for a in args {
        let p = Path::new(a);
        if a.ends_with(".jpg") {
            out.push_str(&format!(
                "{a}: {:?}\n",
                letters(&pixels(p, 360, 640).await?, 360, 640)
            ));
        } else {
            let m = measure(p, None, &CancellationToken::new()).await?;
            out.push_str(&format!("{}\n", serde_json::to_string(&m)?));
        }
    }
    Ok(out)
}

// ---------- Visão ----------

const SEE_SYSTEM: &str = "Você descreve quadros de vídeos curtos editados, para um editor. Descreva somente o que \
aparece em cada quadro. Se não houver algo, use \"\" ou \"none\". Nunca suponha. Responda somente com JSON válido.";

fn see_prompt() -> &'static str {
    "Este é um quadro de um vídeo de cortes. Responda com este JSON:\n\
{\"caption\":\"texto exato da legenda da fala neste quadro, ou vazio\",\
\"caption_position\":\"top, middle ou bottom\",\
\"title\":\"texto de um título ou faixa do editor que não seja a legenda da fala; texto de um produto ou objeto não conta; vazio se não houver\",\
\"insert\":\"none, overlay (imagem ou vídeo colado por cima da cena) ou fullscreen (a tela toda é uma imagem ou cena ilustrativa, sem a pessoa que fala)\",\
\"insert_what\":\"o que o insert mostra, ou vazio\",\
\"split_screen\":false,\
\"style\":\"uma frase sobre cor, contraste e elementos gráficos deste quadro\"}"
}

/// Letras de legenda num quadro: altura do centro (0..1) e cores, da mais usada para a menos.
#[derive(Debug, PartialEq)]
struct Letters {
    y: f64,
    colors: Vec<String>,
}

/// Acha letras claras ou coloridas com contorno preto e mede a cor e a altura delas.
/// `rgb` tem `w`×`h` pixels. `None` = nenhum texto com esse aspecto.
fn letters(rgb: &[u8], w: usize, h: usize) -> Option<Letters> {
    let px = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        [rgb[i], rgb[i + 1], rgb[i + 2]]
    };
    let hi = |p: [u8; 3]| p[0].max(p[1]).max(p[2]);
    let lo = |p: [u8; 3]| p[0].min(p[1]).min(p[2]);
    let dark = |p| hi(p) < 60;
    let ink = |p| hi(p) >= 150 && (lo(p) >= 185 || (hi(p) - lo(p)) as f64 >= hi(p) as f64 * 0.6);
    // Um traço de letra é estreito e tem preto dos dois lados
    let max_run = w / 22;
    let mut rows: Vec<Vec<[u8; 3]>> = vec![Vec::new(); h];
    for (y, row) in rows.iter_mut().enumerate() {
        let mut x = 1;
        while x < w {
            if !ink(px(x, y)) {
                x += 1;
                continue;
            }
            let a = x;
            while x < w && ink(px(x, y)) {
                x += 1;
            }
            let edge = |from: usize, step: isize| {
                (1..=4).any(|k| {
                    let i = from as isize + step * k;
                    i >= 0 && (i as usize) < w && dark(px(i as usize, y))
                })
            };
            if x - a >= 2 && x - a <= max_run && edge(a, -1) && edge(x - 1, 1) {
                row.push(px((a + x) / 2, y));
            }
        }
    }
    // Faixa de linhas com mais traços: as letras ficam juntas; o resto é ruído da cena
    let band = (h as f64 * 0.14) as usize;
    let n: Vec<usize> = rows
        .iter()
        .map(|r| if r.len() >= 4 { r.len() } else { 0 })
        .collect();
    let mut sum: usize = n[..band].iter().sum();
    let (mut best, mut at) = (sum, 0);
    for y in band..h {
        sum = sum + n[y] - n[y - band];
        if sum > best {
            (best, at) = (sum, y + 1 - band);
        }
    }
    if best < h / 5 {
        return None;
    }
    let mut groups: BTreeMap<u8, (usize, [u32; 3])> = BTreeMap::new();
    let (mut ys, mut total) = (0.0, 0usize);
    for y in at..(at + band).min(h) {
        if n[y] == 0 {
            continue;
        }
        for p in &rows[y] {
            let (mx, mn) = (hi(*p) as f64, lo(*p) as f64);
            // Branco, ou um dos 12 setores de matiz
            let k = if mx - mn < mx * 0.25 {
                12
            } else {
                let [r, g, b] = p.map(|v| v as f64);
                let d = mx - mn;
                let hue = if mx == r {
                    ((g - b) / d).rem_euclid(6.0)
                } else if mx == g {
                    (b - r) / d + 2.0
                } else {
                    (r - g) / d + 4.0
                };
                ((hue * 2.0).round() as u8) % 12
            };
            let e = groups.entry(k).or_default();
            e.0 += 1;
            for (sum, v) in e.1.iter_mut().zip(p) {
                *sum += *v as u32;
            }
            ys += y as f64;
            total += 1;
        }
    }
    let mut g: Vec<_> = groups.into_values().collect();
    g.sort_by_key(|x| std::cmp::Reverse(x.0));
    Some(Letters {
        y: round(ys / total.max(1) as f64 / h as f64, 3),
        // Uma cor só vale com pelo menos 12% dos traços
        colors: g
            .into_iter()
            .filter(|x| x.0 * 100 >= total * 12)
            .take(2)
            .map(|(n, c)| {
                let c = c.map(|v| v / n as u32);
                format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
            })
            .collect(),
    })
}

/// Lê um JPEG em pixels RGB.
async fn pixels(jpg: &Path, w: u32, h: u32) -> Result<Vec<u8>> {
    let mut c = proc::command(paths::ffmpeg());
    c.args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(jpg)
        .args([
            "-vf",
            &format!("scale={w}:{h}"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ]);
    let v = proc::output(c).await?;
    ensure!(v.len() == (w * h * 3) as usize, "quadro incompleto");
    Ok(v)
}

/// Troca a posição e a cor da legenda pelo que foi medido nas letras.
fn measured_caption(f: &mut FrameSeen, l: Option<Letters>) {
    (f.caption_color, f.caption_highlight) = (String::new(), String::new());
    let Some(l) = l.filter(|_| !f.caption.is_empty()) else {
        return;
    };
    f.caption_position = if l.y < 0.36 {
        "top"
    } else if l.y < 0.62 {
        "middle"
    } else {
        "bottom"
    }
    .into();
    let mut c = l.colors.into_iter();
    f.caption_color = c.next().unwrap_or_default();
    f.caption_highlight = c.next().unwrap_or_default();
}

fn short(v: &Value, n: usize) -> String {
    v.as_str().unwrap_or("").trim().chars().take(n).collect()
}

/// Lê a descrição de um quadro, aceitando só valores conhecidos.
fn parse_frame(v: &Value, t: f64) -> FrameSeen {
    let one = |k: &str, ok: &[&str], other: &str| {
        let s = short(&v[k], 20).to_lowercase();
        if ok.contains(&s.as_str()) {
            s
        } else {
            other.to_string()
        }
    };
    let caption = short(&v["caption"], 200);
    let has = !caption.is_empty();
    let insert = one("insert", &["overlay", "fullscreen"], "none");
    let clean = |k: &str| {
        let s = short(&v[k], 200);
        if ["none", "nenhum", "vazio", "n/a"].contains(&s.to_lowercase().as_str()) {
            String::new()
        } else {
            s
        }
    };
    FrameSeen {
        t: round(t, 2),
        caption_position: if has {
            one("caption_position", &["top", "middle", "bottom"], "")
        } else {
            String::new()
        },
        caption,
        // Texto dentro de um insert (a caixa de um produto) não é título do editor
        title: if insert == "none" {
            clean("title")
        } else {
            String::new()
        },
        insert_what: clean("insert_what"),
        insert,
        split_screen: v["split_screen"] == true,
        ..Default::default()
    }
}

async fn see(
    llm: &Llm,
    model: &str,
    src: &Path,
    dir: &Path,
    m: &Measured,
    t: Option<&Transcript>,
    cancel: &CancellationToken,
) -> Result<Seen> {
    // Oito quadros espalhados, no meio de uma palavra quando houver fala (é quando há legenda)
    let times: Vec<f64> = (0..8)
        .map(|i| {
            let want = m.duration * (i as f64 + 0.35) / 8.0;
            t.and_then(|t| {
                t.words
                    .iter()
                    .map(|w| (w.start + w.end) / 2.0)
                    .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()))
            })
            .filter(|x| (x - want).abs() < m.duration / 16.0)
            .unwrap_or(want)
        })
        .collect();
    let imgs = frames(src, &times, &dir.join("frames"), 720).await?;
    let mut out = Seen {
        model: model.into(),
        ..Default::default()
    };
    let mut styles = Vec::new();
    let (pw, ph) = if m.width > m.height {
        (640, 360)
    } else {
        (360, 640)
    };
    for (i, (img, t)) in imgs.into_iter().zip(times).enumerate() {
        ensure!(!cancel.is_cancelled(), "Cancelado");
        let r = llm.ask(SEE_SYSTEM, see_prompt(), true, &[img]).await?;
        if let Some(v) = extract_json(&r) {
            let st = short(&v["style"], 200);
            if !st.is_empty() {
                styles.push(st);
            }
            let mut f = parse_frame(&v, t);
            let jpg = dir.join("frames").join(format!("{:02}.jpg", i + 1));
            let rgb = pixels(&jpg, pw, ph).await?;
            measured_caption(&mut f, letters(&rgb, pw as usize, ph as usize));
            out.frames.push(f);
        }
    }
    ensure!(!out.frames.is_empty(), "o modelo não descreveu os quadros");
    fixed_text(&mut out.frames);
    out.style = styles.into_iter().take(3).collect::<Vec<_>>().join(" ");
    Ok(out)
}

/// O mesmo texto na maioria dos quadros é um título fixo, e não a legenda da fala.
fn fixed_text(f: &mut [FrameSeen]) {
    if f.len() < 4 {
        return;
    }
    let same = mode(f.iter().map(|x| x.caption.as_str()));
    if let Some((text, n)) = same
        && n * 2 > f.len()
    {
        for x in f.iter_mut().filter(|x| x.caption == text) {
            x.title = std::mem::take(&mut x.caption);
            x.caption_position.clear();
            x.caption_color.clear();
            x.caption_highlight.clear();
        }
    }
}

// ---------- Estudo da fala ----------

const STUDY_SYSTEM: &str = "Você é um editor sênior de cortes. Estuda um corte pronto, publicado por um canal, para \
entender COMO ele foi escolhido e montado. Baseie-se só na transcrição recebida; se algo não dá para saber por ela, \
deixe vazio. Responda somente com JSON válido.";

async fn study(llm: &Llm, model: &str, title: &str, t: &Transcript, m: &Measured) -> Result<Study> {
    let lines: String = t
        .segments()
        .iter()
        .map(|s| format!("[{:.1}-{:.1}] {}\n", s.start, s.end, s.text))
        .collect::<String>()
        .chars()
        .take(9000)
        .collect();
    let user = format!(
        "Corte publicado: \"{title}\" ({:.0} s)\n{lines}\n\
Responda com este JSON:\n{{\"subject\":\"assunto\",\
\"hook_type\":\"pergunta|afirmacao|historia|numero|piada|conflito|revelacao|outro\",\
\"hook\":\"a primeira frase, copiada da transcrição\",\
\"structure\":\"como a história anda do gancho ao final, em uma frase\",\
\"emotions\":[\"até 3 emoções principais\"],\
\"ending\":\"conclusao|punchline|risada|pergunta|corte_seco|chamada|outro\",\
\"context\":\"como quem não viu o original entende a cena, em uma frase\",\
\"why\":\"por que um editor escolheria este momento, em uma frase\"}}",
        m.duration
    );
    let v = extract_json(&llm.chat(STUDY_SYSTEM, &user, true).await?)
        .context("a IA respondeu sem JSON")?;
    let pick = |k: &str, ok: &[&str]| {
        let s = channels::slug(v[k].as_str().unwrap_or("")).replace('-', "_");
        if ok.contains(&s.as_str()) {
            s
        } else {
            "outro".into()
        }
    };
    Ok(Study {
        model: model.into(),
        subject: short(&v["subject"], 200),
        hook_type: pick(
            "hook_type",
            &[
                "pergunta",
                "afirmacao",
                "historia",
                "numero",
                "piada",
                "conflito",
                "revelacao",
            ],
        ),
        hook: short(&v["hook"], 300),
        structure: short(&v["structure"], 400),
        emotions: strings(&v["emotions"], 3, 40)
            .into_iter()
            .map(|e| e.to_lowercase())
            .collect(),
        ending: pick(
            "ending",
            &[
                "conclusao",
                "punchline",
                "risada",
                "pergunta",
                "corte_seco",
                "chamada",
            ],
        ),
        context: short(&v["context"], 400),
        why: short(&v["why"], 400),
    })
}

pub fn strings(v: &Value, max: usize, len: usize) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|x| short(x, len))
        .filter(|s| !s.is_empty())
        .take(max)
        .collect()
}

/// Estuda uma referência: mede, transcreve, vê os quadros e interpreta a fala.
pub async fn run(
    cfg: &Config,
    channel: &str,
    id: &str,
    src: &Path,
    cancel: &CancellationToken,
    report: &(dyn Fn(&str, f32) + Sync),
) -> Result<Reference> {
    let dir = channels::ref_dir(channel, id)?;
    let mut r = channels::reference(channel, id)?;
    r.gaps.clear();
    let info = proc::probe(src).await?;
    let tpath = dir.join("transcript.json");
    let mut t: Option<Transcript> = channels::read_json(&tpath);
    if t.is_none() && info.has_audio {
        report("Ouvindo a referência", 0.05);
        match crate::transcribe::transcribe(cfg, src, &dir, cancel, |p, _| {
            report("Ouvindo a referência", 0.05 + p * 0.3)
        })
        .await
        {
            Ok(x) => {
                channels::write_json(&tpath, &x)?;
                t = Some(x);
            }
            Err(e) if cancel.is_cancelled() => return Err(e),
            Err(e) => r.gaps.push(format!("Fala não transcrita: {e:#}")),
        }
    }
    let t = t.filter(|t| !t.words.is_empty());
    if t.is_none() && r.gaps.is_empty() {
        r.gaps
            .push("Sem fala: ganchos e narrativa não foram analisados.".into());
    }
    report("Medindo cortes, rostos e som", 0.4);
    let m = measure(src, t.as_ref(), cancel).await?;
    channels::write_json(&dir.join("measurements.json"), &m)?;
    r.measured = Some(m.clone());
    channels::save_reference(channel, &r)?;

    let named = |l: &Llm, c: &Config| {
        if l.is_local {
            "IA do computador".to_string()
        } else {
            c.llm_provider.clone()
        }
    };
    if r.study.is_none()
        && let Some(t) = &t
    {
        report("Estudando a narrativa", 0.6);
        match Llm::from_config(cfg, cancel).await {
            Ok(Some(l)) => match study(&l, &named(&l, cfg), &r.title, t, &m).await {
                Ok(s) => r.study = Some(s),
                Err(e) => r.gaps.push(format!("Narrativa não estudada: {e:#}")),
            },
            Ok(None) => r
                .gaps
                .push("Narrativa não estudada: nenhuma IA está ligada.".into()),
            Err(e) => r.gaps.push(format!("Narrativa não estudada: {e:#}")),
        }
        channels::save_reference(channel, &r)?;
    }
    if r.seen.is_none() && info.has_video {
        report("Vendo os quadros", 0.75);
        match Llm::for_vision(cfg, cancel).await {
            Ok(Some(l)) if l.vision => {
                match see(&l, &named(&l, cfg), src, &dir, &m, t.as_ref(), cancel).await {
                    Ok(s) => r.seen = Some(s),
                    Err(e) => r.gaps.push(format!("Quadros não vistos: {e:#}")),
                }
            }
            Ok(_) => r.gaps.push(
                "Quadros não vistos: a IA em uso não enxerga imagens. Baixe a visão do Gemma 4 ou use Claude em Modelos de IA."
                    .into(),
            ),
            Err(e) => r.gaps.push(format!("Quadros não vistos: {e:#}")),
        }
    }
    ensure!(!cancel.is_cancelled(), "Cancelado");
    r.status = "done".into();
    r.error = None;
    channels::save_reference(channel, &r)?;
    Ok(r)
}

// ---------- Blueprints ----------

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Blueprint {
    /// "editorial" ou "editing"
    pub kind: String,
    pub version: u32,
    pub created: u64,
    pub references: Vec<String>,
    /// Calculado pelo app
    pub measured: Value,
    /// Contado pelo app a partir do que foi visto em cada quadro
    pub observed: Value,
    /// Escrito pelo modelo
    pub interpretation: Value,
    pub gaps: Vec<String>,
}

fn stats(v: Vec<f64>) -> Value {
    let mut v: Vec<f64> = v.into_iter().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_by(f64::total_cmp);
    json!({"mediana": round(v[v.len()/2], 2), "min": round(v[0], 2), "max": round(v[v.len()-1], 2), "n": v.len()})
}

/// Valor mais comum e quantas vezes apareceu.
fn mode<'a>(it: impl Iterator<Item = &'a str>) -> Option<(String, usize)> {
    let mut m: BTreeMap<&str, usize> = BTreeMap::new();
    for s in it.filter(|s| !s.is_empty()) {
        *m.entry(s).or_default() += 1;
    }
    m.into_iter()
        .max_by_key(|x| x.1)
        .map(|(s, n)| (s.to_string(), n))
}

fn counts<'a>(it: impl Iterator<Item = &'a str>) -> Value {
    let mut m: BTreeMap<&str, usize> = BTreeMap::new();
    for s in it.filter(|s| !s.is_empty()) {
        *m.entry(s).or_default() += 1;
    }
    json!(m)
}

pub fn measured_editorial(refs: &[Reference]) -> Value {
    let ms: Vec<&Measured> = refs.iter().filter_map(|r| r.measured.as_ref()).collect();
    json!({
        "duracao_s": stats(ms.iter().map(|m| m.duration).collect()),
        "primeira_palavra_s": stats(ms.iter().filter_map(|m| m.first_word).collect()),
        "sobra_no_final_s": stats(ms.iter().filter_map(|m| m.tail).collect()),
        "palavras_por_min": stats(ms.iter().filter_map(|m| m.words_per_min).collect()),
    })
}

pub fn measured_editing(refs: &[Reference]) -> Value {
    let ms: Vec<&Measured> = refs.iter().filter_map(|r| r.measured.as_ref()).collect();
    let st = |f: fn(&Measured) -> Option<f64>| stats(ms.iter().filter_map(|m| f(m)).collect());
    json!({
        "proporcao": mode(ms.iter().map(|m| m.aspect.as_str())).map(|m| m.0),
        "fps": st(|m| Some(m.fps)),
        "cortes_por_min": st(|m| Some(m.cuts_per_min)),
        "plano_medio_s": st(|m| Some(m.avg_shot)),
        "aproximacoes_por_min": st(|m| Some(m.punch_ins_per_min)),
        "inserts_por_min": st(|m| Some(round(m.overlays.len() as f64 / (m.duration / 60.0), 1))),
        "insert_topo": st(|m| m.overlay_top),
        "insert_altura": st(|m| m.overlay_height),
        "volume_lufs": st(|m| m.lufs),
        "silencio": st(|m| m.silence),
        "rosto_x": st(|m| m.face_x),
        "rosto_y": st(|m| m.face_y),
        "rosto_largura": st(|m| m.face_w),
        "tempo_com_rosto": st(|m| Some(m.face_time)),
        "tempo_com_duas_pessoas": st(|m| Some(m.two_people)),
    })
}

/// Matiz de uma cor (0..360); `None` para branco e cinza.
fn hue(hex: &str) -> Option<u16> {
    let v = |i: usize| {
        u8::from_str_radix(hex.get(i..i + 2)?, 16)
            .ok()
            .map(f64::from)
    };
    let (r, g, b) = (v(1)?, v(3)?, v(5)?);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    if mx - mn < mx * 0.25 {
        return None;
    }
    let d = mx - mn;
    let h = if mx == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    Some((h * 60.0) as u16)
}

/// Conta, nos quadros vistos, legendas, títulos e inserts.
pub fn observed(refs: &[Reference]) -> Value {
    let fr: Vec<&FrameSeen> = refs
        .iter()
        .filter_map(|r| r.seen.as_ref())
        .flat_map(|s| &s.frames)
        .collect();
    if fr.is_empty() {
        return Value::Null;
    }
    let n = fr.len() as f64;
    let caps: Vec<&&FrameSeen> = fr.iter().filter(|f| !f.caption.is_empty()).collect();
    let share = |k: usize| round(k as f64 / n, 2);
    let upper = caps
        .iter()
        .filter(|f| {
            f.caption.chars().any(char::is_alphabetic) && f.caption == f.caption.to_uppercase()
        })
        .count();
    // Título de abertura some depois; um que fica quase o vídeo todo é faixa ou marca do canal
    let seen: Vec<&Seen> = refs.iter().filter_map(|r| r.seen.as_ref()).collect();
    let stays =
        |s: &&&Seen| s.frames.iter().filter(|f| !f.title.is_empty()).count() * 2 > s.frames.len();
    let fixed = seen.iter().filter(stays).count();
    let opening = seen
        .iter()
        .filter(|s| !stays(s))
        .filter(|s| s.frames.first().is_some_and(|f| !f.title.is_empty()))
        .count();
    // Legenda inteira muda de cor dentro do mesmo vídeo: uma cor para cada pessoa
    let by_person = refs
        .iter()
        .filter_map(|r| r.seen.as_ref())
        .filter(|s| {
            let mut f: Vec<u16> = s
                .frames
                .iter()
                .filter(|f| f.caption_highlight.is_empty())
                .filter_map(|f| hue(&f.caption_color))
                .collect();
            f.sort();
            f.windows(2).any(|w| w[1] - w[0] > 25)
        })
        .count();
    let with_caps = refs
        .iter()
        .filter_map(|r| r.seen.as_ref())
        .filter(|s| s.frames.iter().any(|f| !f.caption.is_empty()))
        .count();
    // A cor destacada só conta quando é diferente da principal
    let hl = caps
        .iter()
        .filter(|f| f.caption_highlight != f.caption_color)
        .map(|f| f.caption_highlight.as_str());
    json!({
        "quadros": fr.len(),
        "legenda": {
            "presente": share(caps.len()),
            "posicao": mode(caps.iter().map(|f| f.caption_position.as_str())).map(|m| m.0),
            "palavras": median(caps.iter().map(|f| f.caption.split_whitespace().count() as f64).collect()),
            "maiusculas": if caps.is_empty() { 0.0 } else { round(upper as f64 / caps.len() as f64, 2) },
            "cor": mode(caps.iter().map(|f| f.caption_color.as_str())).map(|m| m.0),
            "destaque": mode(hl).map(|m| m.0),
            "cor_por_pessoa": by_person * 2 > with_caps,
        },
        "titulo_no_inicio": round(opening as f64 / seen.len() as f64, 2),
        "titulo_fixo": round(fixed as f64 / seen.len() as f64, 2),
        "titulo": share(fr.iter().filter(|f| !f.title.is_empty()).count()),
        "insert_por_cima": share(fr.iter().filter(|f| f.insert == "overlay").count()),
        "insert_tela_cheia": share(fr.iter().filter(|f| f.insert == "fullscreen").count()),
        "inserts_vistos": fr.iter().filter(|f| f.insert != "none" && !f.insert_what.is_empty())
            .map(|f| f.insert_what.clone()).take(10).collect::<Vec<_>>(),
        "tela_dividida": share(fr.iter().filter(|f| f.split_screen).count()),
    })
}

const BP_SYSTEM: &str = "Você transforma o estudo de vários cortes de referência no molde de um canal. Escreva só o que \
os dados sustentam; o que aparece em uma referência só não é um padrão. Não copie frases nem conteúdo das referências: \
descreva a técnica. Responda somente com JSON válido.";

fn latest_path(channel: &str, kind: &str) -> Result<(std::path::PathBuf, u32)> {
    let d = channels::dir(channel)?.join("blueprints");
    let v = std::fs::read_dir(&d)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .strip_prefix(&format!("{kind}-v"))?
                .strip_suffix(".json")?
                .parse::<u32>()
                .ok()
        })
        .max()
        .unwrap_or(0);
    Ok((d, v))
}

pub fn latest(channel: &str, kind: &str) -> Option<Blueprint> {
    let (d, v) = latest_path(channel, kind).ok()?;
    channels::read_json(&d.join(format!("{kind}-v{v}.json")))
}

fn markdown(b: &Blueprint, c: &Channel) -> String {
    let name = if b.kind == "editorial" {
        "Editorial Blueprint"
    } else {
        "Editing Blueprint"
    };
    let block = |v: &Value| serde_json::to_string_pretty(v).unwrap_or_default();
    let mut s = format!(
        "# {name} · {} · v{}\n\nReferências usadas: {}\n\n## Medido pelo aplicativo\n\n```json\n{}\n```\n",
        c.name,
        b.version,
        b.references.len(),
        block(&b.measured)
    );
    if !b.observed.is_null() {
        s.push_str(&format!(
            "\n## Contado nos quadros vistos\n\n```json\n{}\n```\n",
            block(&b.observed)
        ));
    }
    s.push_str(&format!(
        "\n## Interpretado pela IA\n\n```json\n{}\n```\n",
        block(&b.interpretation)
    ));
    if !b.gaps.is_empty() {
        s.push_str("\n## Não analisado\n\n");
        for g in &b.gaps {
            s.push_str(&format!("- {g}\n"));
        }
    }
    s
}

/// Junta as referências estudadas nos dois Blueprints do canal.
pub async fn blueprints(
    cfg: &Config,
    channel: &str,
    cancel: &CancellationToken,
    report: &(dyn Fn(&str, f32) + Sync),
) -> Result<(Blueprint, Blueprint)> {
    let c = channels::get(channel)?;
    let refs: Vec<Reference> = channels::references(channel)
        .into_iter()
        .filter(|r| r.status == "done" && r.measured.is_some())
        .collect();
    ensure!(
        !refs.is_empty(),
        "Adicione e analise pelo menos uma referência antes de criar os Blueprints."
    );
    let studies: Vec<&Study> = refs.iter().filter_map(|r| r.study.as_ref()).collect();
    let mut gaps: Vec<String> = refs
        .iter()
        .flat_map(|r| r.gaps.iter().map(|g| format!("{}: {g}", r.title)))
        .collect();
    gaps.push("Música e efeitos sonoros: o app mede volume e silêncio, mas não identifica trilha nem efeitos.".into());
    if refs.len() < 3 {
        gaps.push(format!(
            "Só {} referência(s): os padrões podem não representar o canal. O ideal são 5 ou mais.",
            refs.len()
        ));
    }
    let ids: Vec<String> = refs.iter().map(|r| r.id.clone()).collect();
    let me = measured_editorial(&refs);
    let mv = measured_editing(&refs);
    let ob = observed(&refs);
    let tally = json!({
        "ganchos": counts(studies.iter().map(|s| s.hook_type.as_str())),
        "finais": counts(studies.iter().map(|s| s.ending.as_str())),
        "emocoes": counts(studies.iter().flat_map(|s| s.emotions.iter().map(String::as_str))),
    });

    let llm = Llm::from_config(cfg, cancel).await.ok().flatten();
    let mut ed = Value::Null;
    let mut vi = Value::Null;
    if let Some(l) = &llm {
        report("Escrevendo o Editorial Blueprint", 0.2);
        if !studies.is_empty() {
            let ask = format!(
                "{}\nMedidas: {me}\nContagem: {tally}\nEstudos dos {} cortes:\n{}\n\n\
Responda com este JSON:\n{{\"principles\":[\"4 a 7 regras de seleção, práticas, no imperativo\"],\
\"hooks\":[\"como os ganchos são construídos\"],\"narrative\":[\"estruturas narrativas\"],\
\"context_rule\":\"quanto contexto dar antes do momento forte\",\
\"endings\":[\"como terminar\"],\"exclusions\":[\"o que nunca escolher\"],\
\"weights\":{{\"gancho\":0-10,\"clareza\":0-10,\"autonomia\":0-10,\"retencao\":0-10,\"emocao\":0-10,\"humor\":0-10,\"originalidade\":0-10,\"conclusao\":0-10,\"adequacao\":0-10}}}}",
                channels::describe(&c),
                studies.len(),
                serde_json::to_string(&studies)?
            );
            match l.chat(BP_SYSTEM, &ask, true).await {
                Ok(r) => ed = extract_json(&r).unwrap_or(Value::Null),
                Err(e) => gaps.push(format!("Interpretação editorial não escrita: {e:#}")),
            }
        }
        ensure!(!cancel.is_cancelled(), "Cancelado");
        report("Escrevendo o Editing Blueprint", 0.6);
        let styles: Vec<&str> = refs
            .iter()
            .filter_map(|r| r.seen.as_ref())
            .map(|s| s.style.as_str())
            .collect();
        let ask = format!(
            "{}\nMedidas: {mv}\nContado nos quadros: {ob}\nDescrições visuais: {}\n\n\
Responda com este JSON:\n{{\"summary\":\"a identidade da edição em duas frases\",\
\"rhythm\":\"calmo, moderado ou acelerado\",\
\"instructions\":[\"3 a 6 orientações para o diretor de edição: quando dar zoom, quando usar texto ou insert e quando não usar nada. Descreva o momento, sem repetir números das medidas\"]}}",
            channels::describe(&c),
            json!(styles)
        );
        match l.chat(BP_SYSTEM, &ask, true).await {
            Ok(r) => vi = extract_json(&r).unwrap_or(Value::Null),
            Err(e) => gaps.push(format!("Interpretação visual não escrita: {e:#}")),
        }
    } else {
        gaps.push("Nenhuma IA ligada: os Blueprints trazem só medidas.".into());
    }
    ensure!(!cancel.is_cancelled(), "Cancelado");
    let mut ed_full = json!({"contagem": tally});
    if let (Some(a), Some(b)) = (ed_full.as_object_mut(), ed.as_object()) {
        a.extend(b.clone());
    }
    let mut out = Vec::new();
    for (kind, measured, observed, interpretation) in [
        ("editorial", me, Value::Null, ed_full),
        ("editing", mv, ob, vi),
    ] {
        let (d, v) = latest_path(channel, kind)?;
        let b = Blueprint {
            kind: kind.into(),
            version: v + 1,
            created: crate::state::now(),
            references: ids.clone(),
            measured,
            observed,
            interpretation,
            gaps: gaps.clone(),
        };
        channels::write_json(&d.join(format!("{kind}-v{}.json", b.version)), &b)?;
        std::fs::write(
            d.join(format!("{kind}-v{}.md", b.version)),
            markdown(&b, &c),
        )?;
        out.push(b);
    }
    channels::log(
        channel,
        "blueprint",
        json!({"versao": out[0].version, "referencias": ids.len()}),
    );
    report("Blueprints prontos", 1.0);
    let ev = out.pop().context("sem Blueprint")?;
    let eb = out.pop().context("sem Blueprint")?;
    Ok((eb, ev))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quadro_so_aceita_valores_conhecidos() {
        let f = parse_frame(
            &json!({"caption":"OI GENTE","caption_position":"Bottom","caption_color":"#FFFFFF",
                "insert":"talvez","title":null,"insert_what":"none"}),
            1.234,
        );
        assert_eq!(f.caption_position, "bottom");
        // A cor dita pelo modelo é ignorada: só vale a medida
        assert_eq!(f.caption_color, "");
        assert_eq!((f.insert.as_str(), f.title.as_str()), ("none", ""));
        assert_eq!(f.insert_what, "");
        let f = parse_frame(&json!({"caption":"","caption_position":"top"}), 0.0);
        assert_eq!(f.caption_position, "");
        let f = parse_frame(&json!({"insert":"overlay","title":"MARCA NA CAIXA"}), 0.0);
        assert_eq!(f.title, "");
    }

    #[test]
    fn insert_tem_duas_bordas_retas_que_nao_sao_do_formato() {
        let (w, h) = (90, 240);
        let mut f = vec![60u8; w * h];
        assert!(straight_edges(&f, w, h).is_empty());
        f[70 * w..150 * w].fill(200);
        let e = straight_edges(&f, w, h);
        assert_eq!(e.len(), 2);
        // Fica 1 s na tela, num vídeo de 10 s a 6 quadros/s
        let mut v = vec![vec![]; 60];
        v[20..26].fill(e.clone());
        assert_eq!(find_overlays(&v, h, 6.0), vec![(20, e[0], e[1])]);
        // As mesmas bordas no vídeo todo são faixas do formato
        assert!(find_overlays(&vec![e.clone(); 60], h, 6.0).is_empty());
        // Um quadro só é ruído
        let mut v = vec![vec![]; 60];
        v[20] = e;
        assert!(find_overlays(&v, h, 6.0).is_empty());
    }

    #[test]
    fn texto_que_nao_muda_e_titulo() {
        let f = |c: &str| FrameSeen {
            caption: c.into(),
            ..Default::default()
        };
        let mut v = vec![f("FAIXA"), f("FAIXA"), f("fala"), f("FAIXA")];
        fixed_text(&mut v);
        assert_eq!((v[0].title.as_str(), v[0].caption.as_str()), ("FAIXA", ""));
        assert_eq!(v[2].caption, "fala");
    }

    #[test]
    fn mede_cor_e_altura_das_letras() {
        let (w, h) = (360usize, 640usize);
        let mut img = vec![120u8; w * h * 3];
        assert_eq!(letters(&img, w, h), None);
        // Traços verdes com contorno preto, como uma legenda, perto de 75% da altura
        for y in 460..500 {
            for x in 60..300 {
                let c = if (x / 6) % 2 == 0 {
                    [0, 0, 0]
                } else {
                    [20, 240, 40]
                };
                img[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&c);
            }
        }
        let l = letters(&img, w, h).unwrap();
        assert_eq!(l.colors, vec!["#14F028"]);
        assert!((l.y - 0.75).abs() < 0.01, "{}", l.y);
        assert_eq!(hue("#14F028").map(|h| h / 30), Some(4));
        assert_eq!(hue("#FFFFFF"), None);
    }

    #[test]
    fn frequencias_sao_contadas_pelo_app() {
        let fr = |cap: &str, ins: &str| FrameSeen {
            caption: cap.into(),
            caption_position: "middle".into(),
            insert: ins.into(),
            ..Default::default()
        };
        let r = Reference {
            seen: Some(Seen {
                frames: vec![
                    fr("UM DOIS", "none"),
                    fr("TRES", "fullscreen"),
                    fr("", "none"),
                    fr("QUATRO CINCO SEIS", "none"),
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        let o = observed(&[r]);
        assert_eq!(o["legenda"]["presente"], 0.75);
        assert_eq!(o["legenda"]["maiusculas"], 1.0);
        assert_eq!(o["legenda"]["palavras"], 2.0);
        assert_eq!(o["insert_tela_cheia"], 0.25);
        assert!(observed(&[Reference::default()]).is_null());
    }
}

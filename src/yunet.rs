//! Detector de rostos YuNet (OpenCV Zoo, licença MIT), embutido no programa e executado
//! com o tract (ONNX). Além da caixa do rosto, marca olhos, nariz e cantos da boca, o que
//! permite medir o movimento dos lábios mesmo com o rosto de perfil.

use anyhow::{Context, Result, anyhow};
use std::sync::{Arc, OnceLock};
use tract_onnx::prelude::*;

static MODEL_BYTES: &[u8] = include_bytes!("../assets/face_detection_yunet_2023mar.onnx");
/// Tamanho da entrada do YuNet (pixels).
pub const NET: usize = 640;
const MIN_SCORE: f32 = 0.6;
/// Rostos menores que isto (fração da largura) são ignorados.
const MIN_FACE: f64 = 0.02;

/// Um rosto encontrado (coordenadas 0..1 da imagem analisada).
#[derive(Debug, Clone, Copy)]
pub struct Det {
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    pub score: f32,
    /// Olho direito, olho esquerdo, nariz, canto direito e canto esquerdo da boca
    pub lm: [(f64, f64); 5],
}

type Model = Arc<TypedRunnableModel>;

/// Carrega o YuNet uma única vez (None se não for possível).
fn model() -> Option<&'static Model> {
    static M: OnceLock<Option<Model>> = OnceLock::new();
    M.get_or_init(|| {
        tract_onnx::onnx()
            .model_for_read(&mut std::io::Cursor::new(MODEL_BYTES))
            .and_then(|m| m.with_input_fact(0, f32::fact([1, 3, NET, NET]).into()))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| eprintln!("YuNet indisponível: {e:#}"))
            .ok()
    })
    .as_ref()
}

fn iou(a: &Det, b: &Det) -> f64 {
    let ix = ((a.cx + a.w / 2.0).min(b.cx + b.w / 2.0) - (a.cx - a.w / 2.0).max(b.cx - b.w / 2.0))
        .max(0.0);
    let iy = ((a.cy + a.h / 2.0).min(b.cy + b.h / 2.0) - (a.cy - a.h / 2.0).max(b.cy - b.h / 2.0))
        .max(0.0);
    let inter = ix * iy;
    inter / (a.w * a.h + b.w * b.h - inter).max(1e-9)
}

/// Detecta rostos numa imagem em tons de cinza de `aw`×`ah` (no máximo 640×640).
/// None quando o detector não está disponível ou a imagem não cabe.
pub fn detect_gray(gray: &[u8], aw: usize, ah: usize) -> Option<Vec<Det>> {
    if aw > NET || ah > NET {
        return None;
    }
    let m = model()?;
    run(m, gray, aw, ah)
        .map_err(|e| eprintln!("YuNet: {e:#}"))
        .ok()
}

fn run(model: &Model, gray: &[u8], aw: usize, ah: usize) -> Result<Vec<Det>> {
    // A imagem fica no canto superior esquerdo; o resto da entrada fica preto
    let mut input = tract_ndarray::Array4::<f32>::zeros((1, 3, NET, NET));
    let plane = NET * NET;
    let buf = input.as_slice_mut().context("tensor de entrada")?;
    for y in 0..ah {
        for x in 0..aw {
            let v = gray[y * aw + x] as f32;
            for c in 0..3 {
                buf[c * plane + y * NET + x] = v;
            }
        }
    }
    let out = model.run(tvec!(Tensor::from(input).into()))?;
    if out.len() < 12 {
        return Err(anyhow!("saída inesperada do YuNet"));
    }
    let mut dets = Vec::new();
    for (si, stride) in [8usize, 16, 32].into_iter().enumerate() {
        let cls = out[si].to_plain_array_view::<f32>()?;
        let obj = out[3 + si].to_plain_array_view::<f32>()?;
        let bbox = out[6 + si].to_plain_array_view::<f32>()?;
        let kps = out[9 + si].to_plain_array_view::<f32>()?;
        let (cls, obj, bbox, kps) = (
            cls.as_slice().context("cls")?,
            obj.as_slice().context("obj")?,
            bbox.as_slice().context("bbox")?,
            kps.as_slice().context("kps")?,
        );
        let cols = NET / stride;
        let s = stride as f64;
        for i in 0..cls.len() {
            let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
            if score < MIN_SCORE {
                continue;
            }
            let (r, c) = ((i / cols) as f64, (i % cols) as f64);
            let b = &bbox[i * 4..i * 4 + 4];
            let cx = (c + b[0] as f64) * s / aw as f64;
            let cy = (r + b[1] as f64) * s / ah as f64;
            let w = (b[2] as f64).exp() * s / aw as f64;
            let h = (b[3] as f64).exp() * s / ah as f64;
            if w < MIN_FACE || !(0.0..=1.0).contains(&cx) || !(0.0..=1.0).contains(&cy) {
                continue;
            }
            let k = &kps[i * 10..i * 10 + 10];
            let mut lm = [(0.0, 0.0); 5];
            for (n, p) in lm.iter_mut().enumerate() {
                *p = (
                    (k[2 * n] as f64 + c) * s / aw as f64,
                    (k[2 * n + 1] as f64 + r) * s / ah as f64,
                );
            }
            dets.push(Det {
                cx,
                cy,
                w,
                h,
                score,
                lm,
            });
        }
    }
    // Remove caixas repetidas do mesmo rosto (NMS)
    dets.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<Det> = Vec::new();
    for d in dets {
        if keep.iter().all(|k| iou(k, &d) < 0.3) {
            keep.push(d);
        }
    }
    Ok(keep)
}

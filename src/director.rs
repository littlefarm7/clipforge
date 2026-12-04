//! Diretor de edição: a IA "assiste" a fala de cada clipe e escreve uma linha do tempo de
//! efeitos, como na ideia do HyperFrames (a IA compõe, o motor renderiza). O KERF
//! renderiza a composição com o ffmpeg:
//! - `punch`: zoom rápido e efeito sonoro numa palavra forte;
//! - `text`: um texto de destaque que "salta" na tela (número, nome, frase de impacto);
//! - `ref`: mostra na tela a coisa citada (pessoa, lugar, produto), com a imagem da Wikipédia.
//!
//! Sem IA, uma versão automática marca os números e as frases fortes.

use crate::llm::{Llm, extract_json};
use crate::state::Beat;
use crate::transcribe::{Transcript, tidy};
use std::path::Path;

const SYSTEM: &str = "Você é o diretor de edição de um canal de cortes com milhões de visualizações. \
Você recebe a fala de um clipe vertical, com o tempo de cada frase, e decide os efeitos de edição que \
deixam o vídeo dinâmico e profissional, como um editor humano faria. Use efeitos com moderação: \
um bom clipe de 30 segundos tem de 4 a 9 efeitos, nunca dois no mesmo segundo. \
Tipos de efeito:\n\
- \"punch\": zoom rápido numa palavra ou frase forte (revelação, número, palavrão, punchline). \
Campo \"word\": a palavra exata.\n\
- \"text\": um texto curto que salta na tela para reforçar o que é dito (ex.: \"30 MIL REAIS\", \"3 MESES\", \
\"SÉRIO?\"). Campo \"text\": até 3 palavras, em maiúsculas.\n\
- \"ref\": quando a fala cita algo concreto que dá para mostrar (uma pessoa famosa, time, lugar, marca, \
produto, filme, jogo), mostre a imagem disso. Campo \"query\": o nome exato como estaria na Wikipédia \
(ex.: \"Ronaldo Nazário\", \"iPhone\", \"Praga\"). Só use para coisas reais e conhecidas. \
IMPORTANTE: sempre que a fala citar pelo nome uma pessoa famosa, time, marca, cidade, país, filme ou jogo, \
inclua um \"ref\" no momento em que o nome é dito: é o que faz o vídeo parecer editado por um humano.\n\
Cada efeito tem \"t\": o segundo exato (do vídeo original) em que a palavra é dita, e \"dur\": \
quanto tempo fica (punch 0.8, text 1.2 a 1.8, ref 2 a 3). Responda SOMENTE com JSON válido.";

fn prompt(t: &Transcript, start: f64, end: f64) -> String {
    let mut lines = String::new();
    for s in t.segments() {
        if s.end > start && s.start < end {
            lines.push_str(&format!(
                "[{:.1}-{:.1}] {}\n",
                s.start,
                s.end,
                tidy(&s.text)
            ));
        }
    }
    format!(
        "Fala do clipe (cada linha: [início-fim em segundos] texto):\n{lines}\n\
Responda neste formato:\n\
{{\"beats\":[{{\"t\":12.4,\"type\":\"punch\",\"word\":\"...\",\"dur\":0.8}},\
{{\"t\":15.0,\"type\":\"text\",\"text\":\"...\",\"dur\":1.5}},\
{{\"t\":18.2,\"type\":\"ref\",\"query\":\"...\",\"dur\":2.5}}]}}"
    )
}

/// Lê a composição devolvida pela IA, descartando efeitos fora do clipe ou colados.
fn parse(v: &serde_json::Value, start: f64, end: f64) -> Vec<Beat> {
    let arr = v
        .get("beats")
        .or_else(|| v.get("efeitos"))
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    let mut beats: Vec<Beat> = arr
        .iter()
        .filter_map(|b| {
            let t = b.get("t")?.as_f64()?;
            let kind = b.get("type")?.as_str()?.to_lowercase();
            if !(start + 0.3..end - 0.5).contains(&t) {
                return None;
            }
            let txt = |k: &str| {
                b.get(k)
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(40)
                    .collect::<String>()
            };
            let (text, dur) = match kind.as_str() {
                "punch" => (txt("word"), 0.8),
                "text" => (txt("text").to_uppercase(), 1.5),
                "ref" => (txt("query"), 2.5),
                _ => return None,
            };
            if text.is_empty() {
                return None;
            }
            let dur = b
                .get("dur")
                .and_then(|d| d.as_f64())
                .unwrap_or(dur)
                .clamp(0.5, 3.5);
            Some(Beat {
                t,
                kind,
                text,
                dur,
                image: String::new(),
            })
        })
        .collect();
    beats.sort_by(|a, b| a.t.total_cmp(&b.t));
    // Nunca dois efeitos colados; no máximo 7 por clipe, sendo até 4 textos (texto demais
    // polui a tela). As imagens de referência têm prioridade.
    let mut out: Vec<Beat> = Vec::new();
    for b in beats {
        let texts = out.iter().filter(|x| x.kind == "text").count();
        let gap_ok = out.last().is_none_or(|l| b.t - l.t >= 1.5);
        if gap_ok && out.len() < 7 && (b.kind != "text" || texts < 4) {
            out.push(b);
        }
    }
    out
}

/// Composição automática (sem IA): zoom nas frases fortes e destaque dos números.
pub fn auto(t: &Transcript, start: f64, end: f64) -> Vec<Beat> {
    let mut out: Vec<Beat> = Vec::new();
    let words: Vec<_> = t
        .words
        .iter()
        .filter(|w| w.start >= start + 0.3 && w.end <= end - 0.5)
        .collect();
    for (i, w) in words.iter().enumerate() {
        let txt = tidy(&w.text);
        let digits = txt.chars().any(|c| c.is_ascii_digit());
        let strong = txt.ends_with(['!', '?']);
        if !(digits || strong) || out.last().is_some_and(|l| w.start - l.t < 2.5) {
            continue;
        }
        if digits {
            // Número com a palavra seguinte ("30 mil", "3 meses")
            let mut text = txt.trim_end_matches([',', '.', '?', '!']).to_uppercase();
            if let Some(n) = words.get(i + 1) {
                let n = tidy(&n.text)
                    .trim_end_matches([',', '.', '?', '!'])
                    .to_uppercase();
                if n.chars().count() <= 8 && !n.is_empty() {
                    text = format!("{text} {n}");
                }
            }
            out.push(Beat {
                t: w.start,
                kind: "text".into(),
                text,
                dur: 1.4,
                image: String::new(),
            });
        } else {
            out.push(Beat {
                t: w.start,
                kind: "punch".into(),
                text: txt.to_string(),
                dur: 0.8,
                image: String::new(),
            });
        }
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// Pede a composição à IA; sem resposta válida, usa a composição automática.
pub async fn compose(llm: Option<&Llm>, t: &Transcript, start: f64, end: f64) -> Vec<Beat> {
    if let Some(llm) = llm {
        match llm.chat(SYSTEM, &prompt(t, start, end), true).await {
            Ok(r) => {
                if let Some(v) = extract_json(&r) {
                    let beats = parse(&v, start, end);
                    if !beats.is_empty() {
                        return beats;
                    }
                }
                eprintln!("diretor: resposta sem efeitos aproveitáveis");
            }
            Err(e) => eprintln!("diretor: IA indisponível ({e:#})"),
        }
    }
    auto(t, start, end)
}

/// Baixa a imagem de referência de cada efeito `ref` (Wikipédia em português e, se não
/// achar, em inglês). Efeitos sem imagem são descartados.
pub async fn fetch_images(beats: &mut Vec<Beat>, dir: &Path, clip: &str) {
    let client = crate::models::http_client();
    for (i, b) in beats.iter_mut().enumerate() {
        if b.kind != "ref" {
            continue;
        }
        let file = format!("{clip}_ref{i}.jpg");
        let path = dir.join(&file);
        if path.is_file() {
            b.image = file;
            continue;
        }
        // Duas tentativas por idioma: a Wikimedia às vezes recusa por excesso de pedidos
        for lang in ["pt", "pt", "en", "en"] {
            if b.image == file {
                break;
            }
            if let Some(url) = wiki_image(&client, lang, &b.text).await
                && let Ok(r) = client
                    .get(&url)
                    .timeout(std::time::Duration::from_secs(25))
                    .send()
                    .await
                && r.status().is_success()
                && let Ok(bytes) = r.bytes().await
                && bytes.len() > 2000
                && tokio::fs::write(&path, &bytes).await.is_ok()
            {
                b.image = file.clone();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        }
    }
    for b in beats
        .iter()
        .filter(|b| b.kind == "ref" && b.image.is_empty())
    {
        eprintln!("diretor: sem imagem para \"{}\"", b.text);
    }
    beats.retain(|b| b.kind != "ref" || !b.image.is_empty());
}

/// Imagem principal do artigo da Wikipédia mais parecido com `query`.
async fn wiki_image(client: &reqwest::Client, lang: &str, query: &str) -> Option<String> {
    let base = format!("https://{lang}.wikipedia.org");
    let search: serde_json::Value = client
        .get(format!("{base}/w/api.php"))
        .query(&[
            ("action", "query"),
            ("list", "search"),
            ("srsearch", query),
            ("srlimit", "1"),
            ("format", "json"),
        ])
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let title = search["query"]["search"][0]["title"].as_str()?.to_string();
    let summary: serde_json::Value = client
        .get(format!(
            "{base}/api/rest_v1/page/summary/{}",
            title.replace(' ', "_")
        ))
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    // Miniatura em tamanho padrão da Wikimedia (500 px: nítida e leve); se não der,
    // a miniatura original
    let thumb = summary["thumbnail"]["source"].as_str()?.to_string();
    let sized = match thumb.rfind("px-") {
        Some(p) => {
            let start = thumb[..p].rfind('/').map(|s| s + 1).unwrap_or(p);
            format!("{}500{}", &thumb[..start], &thumb[p..])
        }
        None => thumb.clone(),
    };
    for url in [sized, thumb] {
        if let Ok(r) = client
            .head(&url)
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await
            && r.status().is_success()
        {
            return Some(url);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcribe::Word;

    #[test]
    fn le_a_composicao_da_ia() {
        let v = serde_json::json!({"beats":[
            {"t":12.0,"type":"punch","word":"Ronaldo"},
            {"t":12.5,"type":"text","text":"colado demais"},
            {"t":15.0,"type":"ref","query":"Ronaldo Nazário","dur":2.5},
            {"t":99.0,"type":"text","text":"fora do clipe"},
            {"t":17.0,"type":"emoji","text":"x"}
        ]});
        let b = parse(&v, 10.0, 30.0);
        assert_eq!(b.len(), 2);
        assert_eq!(b[1].kind, "ref");
        assert_eq!(b[1].text, "Ronaldo Nazário");
    }

    #[test]
    fn sem_ia_destaca_numeros_e_frases_fortes() {
        let w = |s: f64, t: &str| Word {
            start: s,
            end: s + 0.3,
            text: t.into(),
        };
        let t = Transcript {
            language: "pt".into(),
            words: vec![
                w(1.0, "custou"),
                w(1.4, "30"),
                w(1.8, "mil"),
                w(5.0, "sério?"),
                w(9.0, "fim"),
            ],
        };
        let b = auto(&t, 0.0, 10.0);
        assert_eq!(b[0].kind, "text");
        assert_eq!(b[0].text, "30 MIL");
        assert_eq!(b[1].kind, "punch");
    }
}

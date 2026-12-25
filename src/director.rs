//! Diretor de edição: a IA "assiste" a fala de cada clipe e escreve uma linha do tempo de
//! efeitos, como na ideia do HyperFrames (a IA compõe, o motor renderiza). O motor
//! KERF renderiza a composição com o ffmpeg:
//! - `punch`: zoom rápido e efeito sonoro numa palavra forte;
//! - `text`: um texto de destaque que "salta" na tela (número, nome, frase de impacto);
//! - `ref`: mostra na tela a coisa citada (pessoa, lugar, produto), com o insert pesquisado (ver `inserts`).
//!
//! Sem IA, uma versão automática marca os números e as frases fortes.

use crate::config::Config;
use crate::llm::{Llm, extract_json};
use crate::skills::EditingParams;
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

/// Quantos efeitos de cada tipo cabem no trecho.
struct Caps {
    punch: usize,
    text: usize,
    refs: usize,
    total: usize,
    gap: f64,
}

fn caps(style: Option<&EditingParams>, dur: f64) -> Caps {
    match style {
        None => Caps {
            punch: 7,
            text: 4,
            refs: 7,
            total: 7,
            gap: 1.5,
        },
        Some(s) => {
            // Teto por minuto da Skill; um clipe curto pode ter pelo menos um, se o tipo é usado
            let n = |r: f64| {
                if r <= 0.0 {
                    0
                } else {
                    ((r * dur / 60.0).round() as usize).max(1)
                }
            };
            let refs = if s.inserts.enabled {
                n(s.inserts.per_min)
            } else {
                0
            };
            let (punch, text) = (n(s.punch_per_min), n(s.text_per_min));
            Caps {
                punch,
                text,
                refs,
                total: punch + text + refs,
                gap: 1.2,
            }
        }
    }
}

fn prompt(
    t: &Transcript,
    start: f64,
    end: f64,
    style: Option<&EditingParams>,
    assets: &[String],
) -> String {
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
    let rules = style
        .map(|s| {
            let c = caps(style, end - start);
            let mode = match s.inserts.mode.as_str() {
                "both" => "Em cada ref, escolha \"mode\": \"overlay\" (por cima da pessoa) ou \"fullscreen\" (tela cheia, quando a imagem conta mais que o rosto).\n",
                _ => "",
            };
            let insert = if c.refs == 0 {
                "Este canal NÃO usa inserts: não inclua nenhum \"ref\".\n".to_string()
            } else {
                format!("Este canal usa inserts: no máximo {}. Além do nome, \"query\" pode ser uma cena concreta e pesquisável (ex.: \"estádio de futebol lotado\"). Em inglês, se for uma cena genérica.\n{mode}", c.refs)
            };
            let own = if c.refs == 0 || assets.is_empty() {
                String::new()
            } else {
                format!(
                    "Imagens que o canal já tem (se a fala citar uma delas, use o nome exato em \"query\"): {}\n",
                    assets.join("; ")
                )
            };
            let pace = if s.cuts_per_min >= 35.0 {
                "O ritmo deste canal é acelerado: distribua os punch pelo clipe todo, nas palavras fortes, e chegue perto do máximo quando a fala permitir.\n"
            } else {
                ""
            };
            let extra: String = s.instructions.iter().map(|i| format!("- {i}\n")).collect();
            format!(
                "MOLDE DO CANAL (vale mais que as regras gerais):\n{extra}\
No máximo {} punch e {} text. Isso é teto, não meta: se a cena já funciona com simplicidade (emoção, silêncio, \
suspense), não coloque nada. Menos efeitos bem colocados valem mais.\n{pace}{insert}{own}\n",
                c.punch, c.text
            )
        })
        .unwrap_or_default();
    format!(
        "{rules}Fala do clipe (cada linha: [início-fim em segundos] texto):\n{lines}\n\
Responda neste formato:\n\
{{\"beats\":[{{\"t\":12.4,\"type\":\"punch\",\"word\":\"...\",\"dur\":0.8}},\
{{\"t\":15.0,\"type\":\"text\",\"text\":\"...\",\"dur\":1.5}},\
{{\"t\":18.2,\"type\":\"ref\",\"query\":\"...\",\"mode\":\"overlay\",\"dur\":2.5}}]}}"
    )
}

/// Lê a composição devolvida pela IA, descartando efeitos fora do clipe, colados ou acima
/// do que o molde permite.
fn parse(v: &serde_json::Value, start: f64, end: f64, style: Option<&EditingParams>) -> Vec<Beat> {
    let arr = v
        .get("beats")
        .or_else(|| v.get("efeitos"))
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    let beats: Vec<Beat> = arr
        .iter()
        .filter_map(|b| {
            let t = b.get("t")?.as_f64()?;
            let kind = b.get("type")?.as_str()?.to_lowercase();
            if !(start + 0.3..end - 0.5).contains(&t) {
                return None;
            }
            let txt = |k: &str, n: usize| {
                b.get(k)
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(n)
                    .collect::<String>()
            };
            let (text, dur) = match kind.as_str() {
                "punch" => (txt("word", 40), 0.8),
                "text" => (txt("text", 40).to_uppercase(), 1.5),
                "ref" => (
                    txt("query", 80),
                    style.map(|s| s.inserts.dur).unwrap_or(2.5),
                ),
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
            let mode = match style.map(|s| s.inserts.mode.as_str()) {
                Some("fullscreen") => "fullscreen".to_string(),
                Some("both") if txt("mode", 12) == "fullscreen" => "fullscreen".into(),
                _ => "overlay".into(),
            };
            Some(Beat {
                t,
                mode: if kind == "ref" { mode } else { String::new() },
                kind,
                text,
                dur,
                ..Default::default()
            })
        })
        .collect();
    limit(beats, end - start, style)
}

/// Aplica os tetos e a distância mínima entre efeitos.
fn limit(mut beats: Vec<Beat>, dur: f64, style: Option<&EditingParams>) -> Vec<Beat> {
    beats.sort_by(|a, b| a.t.total_cmp(&b.t));
    let c = caps(style, dur);
    let mut out: Vec<Beat> = Vec::new();
    for b in beats {
        let n = out.iter().filter(|x| x.kind == b.kind).count();
        let max = match b.kind.as_str() {
            "punch" => c.punch,
            "text" => c.text,
            _ => c.refs,
        };
        if n < max && out.len() < c.total && out.last().is_none_or(|l| b.t - l.t >= c.gap) {
            out.push(b);
        }
    }
    out
}

/// Confere uma timeline antes de ir para o motor. Vazio = pode renderizar.
pub fn validate(
    beats: &[Beat],
    start: f64,
    end: f64,
    style: Option<&EditingParams>,
) -> Vec<String> {
    let mut e = Vec::new();
    let c = caps(style, end - start);
    for (k, max) in [("punch", c.punch), ("text", c.text), ("ref", c.refs)] {
        let n = beats.iter().filter(|b| b.kind == k).count();
        if n > max {
            e.push(format!("{n} efeitos \"{k}\", o molde permite {max}"));
        }
    }
    for b in beats {
        if !["punch", "text", "ref"].contains(&b.kind.as_str()) {
            e.push(format!("efeito desconhecido: {}", b.kind));
        }
        if !(start..end).contains(&b.t) || !(0.3..=8.0).contains(&b.dur) {
            e.push(format!("efeito fora do clipe em {:.1} s", b.t));
        }
        if b.image.contains(['/', '\\']) {
            e.push("insert fora da pasta do projeto".into());
        }
    }
    e
}

/// Composição automática (sem IA): zoom nas frases fortes e destaque dos números.
pub fn auto(t: &Transcript, start: f64, end: f64, style: Option<&EditingParams>) -> Vec<Beat> {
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
                ..Default::default()
            });
        } else {
            out.push(Beat {
                t: w.start,
                kind: "punch".into(),
                text: txt.to_string(),
                dur: 0.8,
                ..Default::default()
            });
        }
        if out.len() >= 8 && style.is_none() {
            break;
        }
    }
    match style {
        Some(_) => limit(out, end - start, style),
        None => out,
    }
}

/// Pede a composição à IA; sem resposta válida, usa a composição automática. Devolve também
/// quem compôs ("ai" ou "auto"). Num molde, uma timeline vazia da IA é uma escolha válida.
pub async fn compose(
    llm: Option<&Llm>,
    t: &Transcript,
    start: f64,
    end: f64,
    style: Option<&EditingParams>,
    assets: Option<&Path>,
) -> (Vec<Beat>, &'static str) {
    let own = assets.map(crate::inserts::asset_names).unwrap_or_default();
    if let Some(llm) = llm {
        match llm
            .chat(SYSTEM, &prompt(t, start, end, style, &own), true)
            .await
        {
            Ok(r) => {
                if let Some(v) = extract_json(&r) {
                    let beats = parse(&v, start, end, style);
                    let chose_none = style.is_some()
                        && v.get("beats")
                            .and_then(|b| b.as_array())
                            .is_some_and(|a| a.is_empty());
                    if !beats.is_empty() || chose_none {
                        return (beats, "ai");
                    }
                }
                eprintln!("diretor: resposta sem efeitos aproveitáveis");
            }
            Err(e) => eprintln!("diretor: IA indisponível ({e:#})"),
        }
    }
    (auto(t, start, end, style), "auto")
}

/// Pesquisa, escolhe e baixa o insert de cada efeito `ref`. Um efeito sem material que sirva
/// é descartado: melhor nenhum insert do que um errado.
pub async fn fetch_inserts(
    beats: &mut Vec<Beat>,
    llm: Option<&Llm>,
    cfg: &Config,
    t: &Transcript,
    assets: Option<&Path>,
    dir: &Path,
    clip: &str,
) {
    let (video, free) = cfg
        .skill
        .as_ref()
        .map(|s| (s.inserts.video, s.inserts.free_only))
        .unwrap_or((true, false));
    for (i, b) in beats.iter_mut().enumerate() {
        if b.kind != "ref" || (!b.image.is_empty() && dir.join(&b.image).is_file()) {
            continue;
        }
        let found = crate::inserts::search(cfg, assets, &b.text, video, free).await;
        let speech = t.text_between(b.t - 6.0, b.t + 6.0);
        for k in crate::inserts::choose(llm, &speech, &b.text, &found).await {
            match crate::inserts::fetch(&found[k], dir, &format!("{clip}_ref{i}")).await {
                Ok(f) => {
                    b.image = f;
                    b.credit = Some(found[k].credit.clone());
                    break;
                }
                Err(e) => eprintln!("diretor: insert recusado ({e:#})"),
            }
        }
        if b.image.is_empty() {
            eprintln!(
                "diretor: nenhum insert serviu para \"{}\" ({} opções)",
                b.text,
                found.len()
            );
        }
    }
    beats.retain(|b| b.kind != "ref" || !b.image.is_empty());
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
        let b = parse(&v, 10.0, 30.0, None);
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
        let b = auto(&t, 0.0, 10.0, None);
        assert_eq!(b[0].kind, "text");
        assert_eq!(b[0].text, "30 MIL");
        assert_eq!(b[1].kind, "punch");
    }

    #[test]
    fn o_molde_limita_os_efeitos() {
        let v = serde_json::json!({"beats":[
            {"t":12.0,"type":"ref","query":"Praga","mode":"fullscreen"},
            {"t":15.0,"type":"text","text":"um"},
            {"t":18.0,"type":"text","text":"dois"},
            {"t":21.0,"type":"text","text":"tres"}]});
        let mut p = EditingParams {
            text_per_min: 4.0,
            ..Default::default()
        };
        p.inserts.enabled = false;
        let b = parse(&v, 10.0, 40.0, Some(&p));
        assert_eq!(
            b.iter().map(|b| b.kind.as_str()).collect::<Vec<_>>(),
            ["text", "text"]
        );
        assert!(validate(&b, 10.0, 40.0, Some(&p)).is_empty());
        p.inserts.enabled = true;
        p.inserts.mode = "both".into();
        let b = parse(&v, 10.0, 40.0, Some(&p));
        assert_eq!(
            (b[0].kind.as_str(), b[0].mode.as_str()),
            ("ref", "fullscreen")
        );
        p.inserts.enabled = false;
        assert_eq!(validate(&b, 10.0, 40.0, Some(&p)).len(), 1);
    }
}

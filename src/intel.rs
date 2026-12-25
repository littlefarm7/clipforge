//! Clip Intelligence: seleção de cortes em etapas, guiada pela Skill editorial do canal.
//!
//! 1. Lê a conversa inteira em blocos e mapeia assuntos e momentos.
//! 2. Levanta candidatos com gancho, assunto e conclusão.
//! 3. Relê cada candidato com o que vem antes e depois e corrige o começo e o fim.
//! 4. Dá notas por critério; a nota final é calculada pelo app com os pesos da Skill.
//! 5. Diversifica: assuntos repetidos perdem lugar.
//!
//! As notas são a opinião de um modelo sobre critérios editoriais, não uma previsão de views.

use crate::channels::{self, Channel};
use crate::config::Config;
use crate::highlights;
use crate::llm::{ContextOverflow, Llm, extract_json};
use crate::reveng::strings;
use crate::skills::{CRITERIA, EditorialParams};
use crate::state::Candidate;
use crate::transcribe::{Segment, Transcript};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use tokio_util::sync::CancellationToken;

/// Quanto do vídeo, em segundos, a revisão lê antes e depois do candidato.
const BEFORE: f64 = 75.0;
const AFTER: f64 = 60.0;

const FIND_SYSTEM: &str = "Você é o editor-chefe de um canal de cortes. Lê a transcrição de uma conversa longa e \
encontra momentos que viram bons cortes. Um bom corte tem começo, meio e fim: inclui a pergunta que gerou a resposta \
e a preparação da piada, e só termina depois da conclusão. Use somente o que está na transcrição. \
Responda somente com JSON válido.";

const REVIEW_SYSTEM: &str = "Você é o revisor final de um canal de cortes. Recebe um candidato com o que foi dito antes \
e depois, e decide onde ele deve começar e terminar para funcionar sozinho. Depois dá notas honestas: 5 é mediano, \
8 é raro. Use somente o que está na transcrição. Responda somente com JSON válido.";

/// Regras da Skill em texto, para os dois pedidos.
fn rules(ch: &Channel, p: &EditorialParams, feedback: &[String]) -> String {
    let mut s = channels::describe(ch);
    let mut sect = |t: &str, v: &[String]| {
        if !v.is_empty() {
            s.push_str(&format!("{t}:\n"));
            for x in v {
                s.push_str(&format!("- {x}\n"));
            }
        }
    };
    sect("Princípios do canal", &p.principles);
    sect("Ganchos do canal", &p.hooks);
    sect("Estruturas narrativas", &p.narrative);
    sect("Como terminar", &p.endings);
    sect("Nunca escolher", &p.exclusions);
    sect(
        "Correções recentes do dono do canal (leve em conta)",
        feedback,
    );
    let memory = channels::memory(&ch.id);
    if !memory.is_empty() {
        s.push_str(&format!(
            "Preferências do dono do canal (sempre valem):\n{memory}\n"
        ));
    }
    if !p.context_rule.is_empty() {
        s.push_str(&format!("Contexto: {}\n", p.context_rule));
    }
    s.push_str(&format!(
        "Duração: de {:.0} a {:.0} segundos.\n",
        p.min_len, p.max_len
    ));
    s
}

fn fine(s: &Segment) -> String {
    format!("[{:.1}-{:.1}] {}", s.start, s.end, s.text)
}

/// Nota final (0 a 100): média das notas ponderada pelos pesos da Skill.
pub fn weigh(scores: &std::collections::BTreeMap<String, f64>, p: &EditorialParams) -> u32 {
    let (mut sum, mut tot) = (0.0, 0.0);
    for (k, w) in &p.weights {
        if let Some(n) = scores.get(k) {
            sum += n.clamp(0.0, 10.0) * w;
            tot += w;
        }
    }
    if tot > 0.0 {
        (sum / tot * 10.0).round() as u32
    } else {
        0
    }
}

/// "né?", "sabe?", "entendeu?": parecem pergunta, mas quem fala vai continuar.
fn tag_question(t: &str) -> bool {
    let t = t.trim_end();
    let last: Vec<String> = t
        .split_whitespace()
        .rev()
        .take(2)
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase()
        })
        .collect();
    t.ends_with('?')
        && (last.first().is_some_and(|w| {
            [
                "né", "sabe", "entendeu", "entende", "tá", "certo", "viu", "ok", "right",
            ]
            .contains(&w.as_str())
        }) || last == ["é", "não"])
}

/// Onde a frase de abertura escolhida pela IA é dita. Ela pode estar no meio de uma frase
/// longa; vale quando vem depois de uma vírgula, ponto ou pausa, e perto do trecho.
fn anchor(t: &Transcript, hook: &str, start: f64) -> Option<f64> {
    let norm = |w: &str| {
        w.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let want: Vec<String> = hook
        .split_whitespace()
        .map(norm)
        .filter(|w| !w.is_empty())
        .take(5)
        .collect();
    if want.len() < 3 {
        return None;
    }
    let w = &t.words;
    (0..w.len().saturating_sub(want.len() - 1))
        .filter(|i| (w[*i].start - start).abs() <= 20.0)
        .filter(|i| {
            want.iter()
                .enumerate()
                .all(|(k, x)| norm(&w[i + k].text) == *x)
        })
        .filter(|i| {
            *i == 0
                || w[i - 1]
                    .text
                    .trim_end()
                    .ends_with([',', '.', '?', '!', ':', ';', '…'])
                || w[*i].start - w[i - 1].end > 0.3
        })
        .map(|i| {
            // Pequena folga, sem invadir a palavra anterior
            let prev = if i > 0 { w[i - 1].end } else { 0.0 };
            (w[i].start - 0.12).max(prev.min(w[i].start))
        })
        .min_by(|a, b| (a - start).abs().total_cmp(&(b - start).abs()))
}

/// Ajustes que não dependem da opinião do modelo: começa e termina em frases inteiras, não
/// corta a pergunta que gerou a resposta e não para no meio de uma frase.
pub fn repair(start: f64, end: f64, segs: &[Segment], p: &EditorialParams) -> (f64, f64) {
    if segs.is_empty() {
        return (start, end);
    }
    let near = |f: &dyn Fn(&Segment) -> f64, x: f64| {
        (0..segs.len())
            .min_by(|a, b| {
                (f(&segs[*a]) - x)
                    .abs()
                    .total_cmp(&(f(&segs[*b]) - x).abs())
            })
            .unwrap_or(0)
    };
    let mut a = near(&|s| s.start, start);
    let mut b = near(&|s| s.end, end).max(a);
    let limit = p.max_len * 1.15;
    let done =
        |s: &Segment| s.text.trim_end().ends_with(['.', '?', '!', '…']) && !tag_question(&s.text);
    // A pergunta logo antes faz parte da resposta
    if a > 0
        && segs[a - 1].text.trim_end().ends_with('?')
        && !tag_question(&segs[a - 1].text)
        && segs[a].start - segs[a - 1].end < 2.0
        && segs[a - 1].end - segs[a - 1].start < 14.0
        && segs[b].end - segs[a - 1].start <= limit
    {
        a -= 1;
    }
    while !done(&segs[b])
        && b + 1 < segs.len()
        && segs[b + 1].start - segs[b].end < 1.2
        && segs[b + 1].end - segs[a].start <= limit
    {
        b += 1;
    }
    while segs[b].end - segs[a].start < p.min_len && b + 1 < segs.len() {
        b += 1;
    }
    // Longo demais: tira do final, parando numa frase completa quando der
    if segs[b].end - segs[a].start > limit {
        let fits = |i: usize| segs[i].end - segs[a].start <= p.max_len;
        let ok = |i: &usize| fits(*i) && segs[*i].end - segs[a].start >= p.min_len;
        b = (a..=b)
            .rev()
            .find(|i| ok(i) && done(&segs[*i]))
            .or_else(|| (a..=b).rev().find(|i| fits(*i)))
            .unwrap_or(a);
    }
    let next = segs.get(b + 1).map(|s| s.start).unwrap_or(f64::MAX);
    let prev = if a > 0 { segs[a - 1].end } else { 0.0 };
    (
        (segs[a].start - 0.15).max(prev.min(segs[a].start)),
        (segs[b].end + 0.35).min(next.max(segs[b].end)),
    )
}

/// Etapas 3 e 4: relê o trecho com o contexto em volta, corrige os limites e dá as notas.
pub async fn review(
    llm: &Llm,
    ch: &Channel,
    p: &EditorialParams,
    t: &Transcript,
    start: f64,
    end: f64,
    feedback: &[String],
) -> Result<Candidate> {
    let segs = t.segments();
    let part = |a: f64, b: f64| {
        segs.iter()
            .filter(|s| s.start >= a - 0.05 && s.start < b - 0.05)
            .map(fine)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let crit: String = CRITERIA
        .iter()
        .map(|(k, d)| format!("- {k}: {d}\n"))
        .collect();
    let names = CRITERIA
        .iter()
        .map(|(k, _)| format!("\"{k}\":0"))
        .collect::<Vec<_>>()
        .join(",");
    let user = format!(
        "{}\nANTES DO TRECHO:\n{}\n\nTRECHO CANDIDATO:\n{}\n\nDEPOIS DO TRECHO:\n{}\n\n\
Confira: começa no meio de uma explicação? Falta a pergunta ou a preparação da piada? Termina antes da conclusão? \
Mistura assuntos? Corrija \"start\" e \"end\" usando os tempos mostrados (podem ir para antes ou depois do trecho).\n\
Critérios, de 0 a 10:\n{crit}\n\
Responda com este JSON:\n{{\"start\":0.0,\"end\":0.0,\"title\":\"título em forma de gancho, até 55 caracteres, no idioma da fala\",\
\"subject\":\"assunto em poucas palavras\",\"people\":2,\"context\":\"o que quem não viu o vídeo precisa saber\",\
\"hook\":\"a frase que abre o corte\",\"conclusion\":\"como o corte termina\",\"emotions\":[\"\"],\
\"scores\":{{{names}}},\"reason\":\"por que escolher, em uma frase\",\"problems\":[\"o que ainda atrapalha, se houver\"]}}",
        rules(ch, p, feedback),
        part(start - BEFORE, start),
        part(start, end),
        part(end, end + AFTER),
    );
    let v = extract_json(&llm.chat(REVIEW_SYSTEM, &user, true).await?)
        .context("a IA respondeu sem JSON")?;
    let scores: std::collections::BTreeMap<String, f64> = CRITERIA
        .iter()
        .filter_map(|(k, _)| {
            let n = &v["scores"][*k];
            let n = n.as_f64().or_else(|| n.as_str()?.parse().ok())?;
            Some((k.to_string(), n.clamp(0.0, 10.0)))
        })
        .collect();
    ensure!(scores.len() >= 5, "a IA não deu as notas do trecho");
    let time = |k: &str| highlights::parse_time(&v[k]);
    // Limites novos só valem perto do trecho: um número inventado não leva o corte embora
    let (mut a, mut b) = (start, end);
    if let (Some(x), Some(y)) = (time("start"), time("end"))
        && x >= start - BEFORE - 1.0
        && y <= end + AFTER + 1.0
        && y - x >= p.min_len * 0.5
        && x < end
        && y > start
    {
        (a, b) = (x, y);
    }
    let (mut a, b) = repair(a, b, &segs, p);
    // Começa no gancho que a IA apontou, menos quando a abertura é a pergunta da conversa
    let opens_with_question = segs
        .iter()
        .find(|s| s.end > a + 0.5)
        .is_some_and(|s| s.text.trim_end().ends_with('?') && !tag_question(&s.text));
    if !opens_with_question
        && let Some(h) = anchor(t, v["hook"].as_str().unwrap_or(""), a)
        && (p.min_len * 0.85..=p.max_len * 1.15).contains(&(b - h))
    {
        a = h;
    }
    let txt = |k: &str, n: usize| {
        v[k].as_str()
            .unwrap_or("")
            .trim()
            .chars()
            .take(n)
            .collect::<String>()
    };
    let mut problems = strings(&v["problems"], 4, 200);
    let dur = b - a;
    if dur < p.min_len * 0.9 || dur > p.max_len * 1.2 {
        problems.push(format!(
            "Dura {dur:.0} s, fora da faixa da Skill ({:.0} a {:.0} s).",
            p.min_len, p.max_len
        ));
    }
    Ok(Candidate {
        start: a,
        end: b,
        ai_start: a,
        ai_end: b,
        title: txt("title", 90),
        subject: txt("subject", 120),
        people: v["people"].as_u64().unwrap_or(0).min(12) as u32,
        context: txt("context", 300),
        hook: txt("hook", 300),
        conclusion: txt("conclusion", 300),
        emotions: strings(&v["emotions"], 4, 40),
        score: weigh(&scores, p),
        scores,
        reason: txt("reason", 300),
        problems,
        text: t.text_between(a, b),
        ..Default::default()
    })
}

/// Palavras com conteúdo, para comparar assuntos.
fn terms(s: &str) -> HashSet<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 4)
        .map(String::from)
        .collect()
}

fn similar(a: &Candidate, b: &Candidate) -> f64 {
    let jac = |x: &HashSet<String>, y: &HashSet<String>| {
        let i = x.intersection(y).count() as f64;
        i / (x.len() + y.len()).max(1) as f64 * 2.0
    };
    let sub = jac(&terms(&a.subject), &terms(&b.subject));
    let txt = jac(&terms(&a.text), &terms(&b.text));
    sub.max(txt * 1.2).min(1.0)
}

/// Etapa 5: ordena, tira sobreposições e marca os recomendados com variedade de assuntos.
pub fn diversify(mut c: Vec<Candidate>, want: usize, min_score: u32) -> Vec<Candidate> {
    c.sort_by(|a, b| b.score.cmp(&a.score).then(a.start.total_cmp(&b.start)));
    let mut kept: Vec<Candidate> = Vec::new();
    for x in c {
        let clash = kept.iter().any(|k| {
            let i = (k.end.min(x.end) - k.start.max(x.start)).max(0.0);
            i / (k.end - k.start).min(x.end - x.start).max(0.1) > 0.3
        });
        if !clash {
            kept.push(x);
        }
    }
    let mut chosen: Vec<usize> = Vec::new();
    while chosen.len() < want {
        let best = (0..kept.len())
            .filter(|i| !chosen.contains(i) && kept[*i].score >= min_score)
            .map(|i| {
                let near = chosen
                    .iter()
                    .map(|j| similar(&kept[i], &kept[*j]))
                    .fold(0.0, f64::max);
                (i, kept[i].score as f64 * (1.0 - 0.45 * near))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((i, _)) = best else { break };
        chosen.push(i);
    }
    for i in &chosen {
        kept[*i].recommended = true;
    }
    kept.sort_by(|a, b| {
        b.recommended
            .cmp(&a.recommended)
            .then(b.score.cmp(&a.score))
    });
    for (i, k) in kept.iter_mut().enumerate() {
        k.index = i as u32;
    }
    kept
}

/// Resultado da análise: candidatos, mapa de assuntos e avisos.
pub struct Found {
    pub candidates: Vec<Candidate>,
    pub topics: Vec<Value>,
    pub notice: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub async fn find(
    cfg: &Config,
    ch: &Channel,
    p: &EditorialParams,
    t: &Transcript,
    duration: f64,
    feedback: &[String],
    cancel: &CancellationToken,
    report: &(dyn Fn(&str, f32) + Sync),
) -> Result<Found> {
    let segs = t.segments();
    ensure!(!segs.is_empty(), "Nenhuma fala foi encontrada no vídeo.");
    let want = cfg.max_clips.max(1) as usize;
    let llm = match Llm::from_config(cfg, cancel).await {
        Ok(l) => l,
        Err(e) if cancel.is_cancelled() => return Err(e),
        Err(e) => return by_rules(cfg, p, t, duration, cancel, Some(format!("{e:#}"))).await,
    };
    let Some(llm) = llm else {
        return by_rules(cfg, p, t, duration, cancel, None).await;
    };

    // Etapas 1 e 2
    let sample: String = segs
        .iter()
        .take(120)
        .map(fine)
        .collect::<Vec<_>>()
        .join("\n");
    let cpt = llm.chars_per_token(&sample).await;
    let rule = rules(ch, p, feedback);
    // As regras da Skill também ocupam espaço no pedido
    let budget = llm
        .input_budget()
        .saturating_sub((rule.chars().count() as f64 / cpt) as usize)
        .max(500);
    let mut queue: VecDeque<(usize, usize)> =
        highlights::chunks(&segs, budget, cpt, p.max_len).into();
    let (mut rough, mut topics, mut errors) =
        (Vec::<(f64, f64, f64)>::new(), Vec::new(), Vec::new());
    let mut done = 0;
    while let Some((a, b)) = queue.pop_front() {
        ensure!(!cancel.is_cancelled(), "Cancelado");
        let total = done + queue.len() + 1;
        report(
            &format!("Entendendo a conversa ({}/{total})", done + 1),
            done as f32 / total as f32 * 0.5,
        );
        let part = &segs[a..b];
        let span = part[part.len() - 1].end - part[0].start;
        // Folga para a revisão descartar
        let n = ((want as f64 * 1.8 * span / duration.max(1.0)).ceil() as usize).clamp(2, 10);
        let lines = part
            .iter()
            .map(highlights::line)
            .collect::<Vec<_>>()
            .join("\n");
        let user = format!(
            "{rule}\nTranscrição ([início-fim em segundos] texto):\n{lines}\n\n\
Primeiro divida a conversa em assuntos. Depois indique até {n} candidatos a corte, de assuntos diferentes. \
Se não houver {n} bons, indique menos.\nResponda com este JSON:\n\
{{\"topics\":[{{\"start\":0,\"end\":0,\"subject\":\"\",\"kind\":\"pergunta|historia|humor|discussao|revelacao|confissao|opiniao|explicacao|outro\"}}],\
\"candidates\":[{{\"start\":0,\"end\":0,\"reason\":\"\",\"score\":0}}]}}"
        );
        match llm.chat(FIND_SYSTEM, &user, true).await {
            Ok(r) => match extract_json(&r) {
                Some(v) => {
                    let inside =
                        |x: f64| x >= part[0].start - 5.0 && x <= part[part.len() - 1].end + 5.0;
                    for c in v["candidates"].as_array().into_iter().flatten() {
                        if let (Some(s), Some(e)) = (
                            highlights::parse_time(&c["start"]),
                            highlights::parse_time(&c["end"]),
                        ) && inside(s)
                            && inside(e)
                            && e > s
                        {
                            rough.push((s, e, c["score"].as_f64().unwrap_or(50.0)));
                        }
                    }
                    topics.extend(
                        v["topics"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .take(40)
                            .cloned(),
                    );
                }
                None => errors.push("a IA respondeu sem JSON".to_string()),
            },
            Err(e) if e.is::<ContextOverflow>() && b - a >= 2 => {
                let mid = a + (b - a) / 2;
                queue.push_front((mid, b));
                queue.push_front((a, mid));
                continue;
            }
            Err(e) => errors.push(format!("{e:#}")),
        }
        done += 1;
    }
    if rough.is_empty() {
        let why = errors.first().cloned();
        return by_rules(cfg, p, t, duration, cancel, why).await;
    }
    // Tira repetidos antes da revisão, que custa um pedido por candidato
    rough.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut uniq: Vec<(f64, f64)> = Vec::new();
    for (s, e, _) in rough {
        let (s, e) = repair(s, e, &segs, p);
        let clash = uniq
            .iter()
            .any(|(x, y)| (e.min(*y) - s.max(*x)).max(0.0) / (e - s).min(y - x).max(0.1) > 0.5);
        if !clash {
            uniq.push((s, e));
        }
    }
    uniq.truncate((want * 2).clamp(3, 20));

    // Etapas 3 e 4
    let n = uniq.len();
    let mut out = Vec::new();
    for (i, (s, e)) in uniq.into_iter().enumerate() {
        ensure!(!cancel.is_cancelled(), "Cancelado");
        report(
            &format!("Avaliando candidato {}/{n}", i + 1),
            0.5 + 0.5 * i as f32 / n as f32,
        );
        match review(&llm, ch, p, t, s, e, feedback).await {
            Ok(c) => out.push(c),
            Err(e) => {
                eprintln!("candidato {} não avaliado: {e:#}", i + 1);
                errors.push(format!("{e:#}"));
            }
        }
    }
    if out.is_empty() {
        return by_rules(cfg, p, t, duration, cancel, errors.first().cloned()).await;
    }
    for c in out.iter_mut().filter(|c| c.title.is_empty()) {
        c.title = c
            .text
            .split_whitespace()
            .take(8)
            .collect::<Vec<_>>()
            .join(" ");
    }
    let candidates = diversify(out, want, p.min_score);
    let good = candidates.iter().filter(|c| c.recommended).count();
    let notice = (good < want).then(|| {
        format!(
            "{good} de {want} cortes passaram da nota mínima da Skill ({}). Os outros aparecem abaixo para você decidir.",
            p.min_score
        )
    });
    Ok(Found {
        candidates,
        topics,
        notice,
    })
}

/// Sem IA: usa a escolha automática por ritmo da fala, e diz isso.
async fn by_rules(
    cfg: &Config,
    p: &EditorialParams,
    t: &Transcript,
    duration: f64,
    cancel: &CancellationToken,
    why: Option<String>,
) -> Result<Found> {
    let mut c = cfg.clone();
    c.llm_provider = "none".into();
    c.min_len = p.min_len;
    c.max_len = p.max_len;
    let (v, _) = highlights::find(&c, t, duration, cancel, |_, _| {}).await?;
    let candidates = v
        .into_iter()
        .enumerate()
        .map(|(i, x)| Candidate {
            index: i as u32,
            start: x.start,
            end: x.end,
            ai_start: x.start,
            ai_end: x.end,
            title: x.title,
            reason: x.reason,
            text: t.text_between(x.start, x.end),
            recommended: true,
            problems: vec!["Escolhido sem IA: contexto e final não foram conferidos.".into()],
            ..Default::default()
        })
        .collect();
    let notice = match why {
        Some(w) => crate::friendly::ai_notice(&w),
        None => "Nenhuma IA está ligada: os trechos foram escolhidos só pelo ritmo da fala.".into(),
    };
    Ok(Found {
        candidates,
        topics: vec![],
        notice: Some(notice),
    })
}

/// Candidato como texto curto, para o agente e o histórico.
pub fn brief(c: &Candidate) -> Value {
    json!({"indice": c.index, "titulo": c.title, "inicio": c.start, "fim": c.end, "duracao": (c.end-c.start).round(),
        "assunto": c.subject, "nota": c.score, "notas": c.scores, "recomendado": c.recommended,
        "decisao": c.decision, "motivo": c.reason, "problemas": c.problems})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(a: f64, b: f64, t: &str) -> Segment {
        Segment {
            start: a,
            end: b,
            text: t.into(),
            first: 0,
            last: 0,
        }
    }

    fn p() -> EditorialParams {
        EditorialParams {
            min_len: 10.0,
            max_len: 30.0,
            ..Default::default()
        }
    }

    #[test]
    fn pergunta_entra_e_frase_termina() {
        let s = vec![
            seg(0.0, 5.0, "Outro assunto."),
            seg(6.0, 9.0, "Quanto custou isso?"),
            seg(9.5, 15.0, "Custou trinta mil."),
            seg(15.2, 20.0, "E aí eu fui lá e"),
            seg(20.2, 24.0, "comprei outro."),
            seg(26.0, 30.0, "Mudando de assunto."),
        ];
        let (a, b) = repair(9.5, 20.0, &s, &p());
        assert!((a - 5.85).abs() < 0.01, "{a}");
        assert!((b - 24.35).abs() < 0.01, "{b}");
    }

    #[test]
    fn ne_nao_e_final_nem_pergunta() {
        for t in [
            "bastante diferentes, né?",
            "é assim, sabe?",
            "Legal, não é?",
        ] {
            assert!(tag_question(t), "{t}");
        }
        assert!(!tag_question("Quanto custou?") && !tag_question("né"));
        let s = vec![
            seg(0.0, 8.0, "São bem diferentes, né?"),
            seg(8.2, 14.0, "A primeira era independente."),
            seg(20.0, 30.0, "Outra coisa."),
        ];
        let (_, b) = repair(
            0.0,
            8.0,
            &s,
            &EditorialParams {
                min_len: 6.0,
                ..p()
            },
        );
        assert!((b - 14.35).abs() < 0.01, "{b}");
    }

    #[test]
    fn comeca_no_gancho_dentro_da_frase() {
        let mut t = Transcript::default();
        for (i, w) in "que se a gente tiver que resumir seria a seguinte, a Hungria no século 20, ela foi vítima"
            .split(' ')
            .enumerate()
        {
            t.words.push(crate::transcribe::Word {
                start: 100.0 + i as f64 * 0.5,
                end: 100.4 + i as f64 * 0.5,
                text: w.into(),
            });
        }
        let h = anchor(&t, "A Hungria no século 20, ela foi", 100.0).unwrap();
        assert!((h - 104.9).abs() < 0.01, "{h}");
        // No meio de uma oração, sem pausa nem vírgula, não vale
        assert_eq!(anchor(&t, "gente tiver que resumir", 100.0), None);
        assert_eq!(anchor(&t, "frase que ninguém disse", 100.0), None);
        assert_eq!(anchor(&t, "A Hungria no século 20", 200.0), None);
    }

    #[test]
    fn corte_longo_para_numa_frase_completa() {
        let s: Vec<Segment> = (0..12)
            .map(|i| {
                let t = if i % 2 == 0 {
                    "frase aberta,"
                } else {
                    "frase fechada."
                };
                seg(i as f64 * 5.0, i as f64 * 5.0 + 4.8, t)
            })
            .collect();
        let (a, b) = repair(0.0, 58.0, &s, &p());
        assert_eq!(a, 0.0);
        assert!(b <= 31.0 && b > 29.0, "{b}");
    }

    #[test]
    fn nota_usa_os_pesos_da_skill() {
        let mut e = p();
        e.weights = [("humor".to_string(), 10.0), ("gancho".to_string(), 0.0)].into();
        let s = [("humor".to_string(), 8.0), ("gancho".to_string(), 1.0)].into();
        assert_eq!(weigh(&s, &e), 80);
    }

    #[test]
    fn assuntos_repetidos_perdem_lugar() {
        let c = |i: f64, sub: &str, n: u32| Candidate {
            start: i,
            end: i + 20.0,
            subject: sub.into(),
            score: n,
            ..Default::default()
        };
        let v = diversify(
            vec![
                c(0.0, "treino de futebol", 90),
                c(50.0, "treino futebol chute", 85),
                c(100.0, "celular dobrável", 70),
                c(105.0, "celular dobrável", 60),
                c(200.0, "conversa fraca", 20),
            ],
            2,
            40,
        );
        assert_eq!(v.len(), 4);
        let r: Vec<&str> = v
            .iter()
            .filter(|x| x.recommended)
            .map(|x| x.subject.as_str())
            .collect();
        assert_eq!(r, vec!["treino de futebol", "celular dobrável"]);
    }
}

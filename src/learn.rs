//! Aprendizado por canal: as correções da pessoa viram evidência para as próximas decisões.
//!
//! As correções entram nos pedidos seguintes à IA, e o app pode propor uma versão nova da
//! Skill. A proposta nunca entra em uso sozinha: a pessoa aprova em Skills.

use crate::channels;
use crate::skills::{self, Params, Skill};
use crate::state::{Candidate, Clip};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const REASONS: [&str; 9] = [
    "Começo fraco",
    "Falta contexto",
    "Final ruim",
    "Assunto fraco",
    "Longo demais",
    "Curto demais",
    "Repetido",
    "Fora do canal",
    "Outro",
];

pub fn decided(channel: &str, project: &str, c: &Candidate) {
    if channel.is_empty() {
        return;
    }
    channels::log(
        channel,
        "decisao",
        json!({"projeto": project, "decisao": c.decision, "motivo": c.reject_reason, "titulo": c.title,
            "assunto": c.subject, "inicio": c.start, "fim": c.end, "ia_inicio": c.ai_start, "ia_fim": c.ai_end,
            "nota": c.score}),
    );
}

/// Registra o que mudou num clipe já produzido.
pub fn clip_edited(channel: &str, project: &str, old: &Clip, new: &Clip) {
    // Pedir uma edição nova não é uma correção dos efeitos
    if channel.is_empty() || (new.planned_by.is_empty() && !old.planned_by.is_empty()) {
        return;
    }
    // Só conta efeitos do trecho que continuou no clipe: encurtar não é "remover um efeito"
    let count = |c: &Clip, k: &str| {
        c.beats
            .iter()
            .filter(|b| b.kind == k && b.t >= new.start && b.t < new.end - 0.3)
            .count() as i64
    };
    let diff: BTreeMap<&str, i64> = ["punch", "text", "ref"]
        .into_iter()
        .map(|k| (k, count(new, k) - count(old, k)))
        .filter(|x| x.1 != 0)
        .collect();
    let same = (old.start - new.start).abs() < 0.05 && (old.end - new.end).abs() < 0.05;
    if same && diff.is_empty() && old.title == new.title && old.structure == new.structure {
        return;
    }
    channels::log(
        channel,
        "correcao",
        json!({"projeto": project, "titulo_antes": old.title, "titulo": new.title,
            "ia_inicio": old.start, "ia_fim": old.end, "inicio": new.start, "fim": new.end,
            "efeitos": diff, "estrutura": new.structure}),
    );
}

fn num(v: &Value, k: &str) -> f64 {
    v["dados"][k].as_f64().unwrap_or(0.0)
}

/// Decisões e correções recentes em frases, para os pedidos à IA.
pub fn evidence(channel: &str) -> Vec<String> {
    let mut out = Vec::new();
    for h in channels::history(channel, None, 200) {
        if out.len() >= 8 {
            break;
        }
        let d = &h["dados"];
        let title = d["titulo"].as_str().unwrap_or("");
        let moved = |out: &mut Vec<String>| {
            let (a0, b0, a, b) = (
                num(&h, "ia_inicio"),
                num(&h, "ia_fim"),
                num(&h, "inicio"),
                num(&h, "fim"),
            );
            if (a - a0).abs() > 0.8 || (b - b0).abs() > 0.8 {
                out.push(format!(
                    "\"{title}\": você sugeriu {:.0} s e o dono deixou {:.0} s (começo {:+.0} s, final {:+.0} s).",
                    b0 - a0,
                    b - a,
                    a - a0,
                    b - b0
                ));
            }
        };
        match h["tipo"].as_str() {
            Some("decisao") if d["decisao"] == "rejected" => out.push(format!(
                "Rejeitado \"{title}\" ({}): {}.",
                d["assunto"].as_str().unwrap_or(""),
                d["motivo"]
                    .as_str()
                    .filter(|m| !m.is_empty())
                    .unwrap_or("sem motivo informado")
            )),
            Some("decisao") | Some("correcao") => moved(&mut out),
            _ => {}
        }
    }
    out
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Muda os parâmetros conforme as correções. Devolve as mudanças em texto.
/// Precisa de pelo menos 3 casos iguais: uma correção isolada não é um padrão.
pub fn adjust(p: &mut Params, hist: &[Value]) -> Vec<String> {
    const MIN: usize = 3;
    let mut why = Vec::new();
    let of = |t: &str| hist.iter().filter(|h| h["tipo"] == t).collect::<Vec<_>>();
    match p {
        Params::Editorial(e) => {
            let kept: Vec<f64> = hist
                .iter()
                .filter(|h| h["tipo"] == "correcao" || h["dados"]["decisao"] == "approved")
                .filter(|h| {
                    let old = num(h, "ia_fim") - num(h, "ia_inicio");
                    (num(h, "fim") - num(h, "inicio") - old).abs() > 1.5
                })
                .map(|h| num(h, "fim") - num(h, "inicio"))
                .filter(|d| *d > 3.0)
                .collect();
            if kept.len() >= MIN {
                let n = kept.len();
                let lo = kept.iter().copied().fold(f64::MAX, f64::min);
                let hi = kept.iter().copied().fold(0.0, f64::max);
                let m = median(kept);
                let (a, b) = (
                    ((e.min_len + lo) / 2.0).round().max(5.0),
                    ((e.max_len + hi) / 2.0).round(),
                );
                if b > a + 4.0 && ((a - e.min_len).abs() >= 2.0 || (b - e.max_len).abs() >= 2.0) {
                    why.push(format!(
                        "Duração de {:.0}–{:.0} s para {a:.0}–{b:.0} s: em {n} ajustes você deixou cerca de {m:.0} s.",
                        e.min_len, e.max_len
                    ));
                    (e.min_len, e.max_len) = (a, b);
                }
            }
            let mut n: BTreeMap<String, usize> = BTreeMap::new();
            for h in of("decisao") {
                if h["dados"]["decisao"] == "rejected"
                    && let Some(m) = h["dados"]["motivo"].as_str().filter(|m| !m.is_empty())
                {
                    *n.entry(m.to_string()).or_default() += 1;
                }
            }
            for (m, k) in n.iter().filter(|x| *x.1 >= MIN) {
                let (crit, rule) = match m.as_str() {
                    "Começo fraco" => (
                        "gancho",
                        "Trechos cujo começo não prende nos primeiros 3 segundos.",
                    ),
                    "Falta contexto" => (
                        "autonomia",
                        "Trechos que não se entendem sem o vídeo inteiro.",
                    ),
                    "Final ruim" => ("conclusao", "Trechos sem conclusão clara."),
                    "Fora do canal" => ("adequacao", "Assuntos fora do nicho do canal."),
                    "Assunto fraco" => ("retencao", "Assuntos mornos, sem curiosidade."),
                    _ => continue,
                };
                let w = e.weights.entry(crit.into()).or_insert(5.0);
                let new = (*w + 1.5).min(10.0);
                if new > *w || !e.exclusions.iter().any(|x| x == rule) {
                    why.push(format!(
                        "Peso de \"{crit}\" de {w:.1} para {new:.1}: {k} rejeições por \"{m}\"."
                    ));
                    *w = new;
                    if !e.exclusions.iter().any(|x| x == rule) {
                        e.exclusions.push(rule.into());
                    }
                }
            }
        }
        Params::Editing(e) => {
            let fixes = of("correcao");
            for (k, name) in [("punch", "zooms"), ("text", "textos"), ("ref", "inserts")] {
                let d: Vec<f64> = fixes
                    .iter()
                    .filter_map(|h| h["dados"]["efeitos"][k].as_f64())
                    .collect();
                let down = d.iter().filter(|x| **x < 0.0).count();
                let up = d.len() - down;
                let f = if down >= MIN && down > up * 2 {
                    0.6
                } else if up >= MIN && up > down * 2 {
                    1.4
                } else {
                    continue;
                };
                let v = match k {
                    "punch" => &mut e.punch_per_min,
                    "text" => &mut e.text_per_min,
                    _ => &mut e.inserts.per_min,
                };
                let new = ((*v * f) * 10.0).round() / 10.0;
                if (new - *v).abs() >= 0.1 && new <= 30.0 {
                    let act = if f < 1.0 { "removeu" } else { "adicionou" };
                    why.push(format!(
                        "Teto de {name} de {v:.1} para {new:.1} por minuto: você {act} {name} em {} clipes.",
                        down.max(up)
                    ));
                    *v = new;
                }
            }
        }
    }
    why
}

/// Propõe uma versão nova da Skill em uso a partir do histórico posterior a ela.
pub fn propose(channel: &str, kind: &str) -> Result<(Skill, Vec<String>)> {
    let c = channels::get(channel)?;
    let id = if kind == "editorial" {
        &c.editorial_skill
    } else {
        &c.editing_skill
    };
    if id.is_empty() {
        bail!("O canal ainda não tem uma Skill própria deste tipo. Crie o molde primeiro.");
    }
    let mut s = skills::active(channel, id)?;
    let since = s.created;
    let hist: Vec<Value> = channels::history(channel, None, 2000)
        .into_iter()
        .filter(|h| h["t"].as_u64().unwrap_or(0) >= since)
        .collect();
    let why = adjust(&mut s.params, &hist);
    if why.is_empty() {
        bail!(
            "Ainda não há correções repetidas o bastante para propor uma mudança (são precisos 3 casos parecidos)."
        );
    }
    s.reason = format!("Proposta a partir das suas correções: {}", why.join(" "));
    s.basis
        .insert("última mudança".into(), "correções do dono do canal".into());
    Ok((skills::add_version(channel, s)?, why))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::{EditingParams, EditorialParams};

    fn cut(a: f64, b: f64) -> Value {
        json!({"tipo":"correcao","dados":{"ia_inicio":0.0,"ia_fim":45.0,"inicio":a,"fim":b,"efeitos":{"text":-1}}})
    }

    #[test]
    fn uma_correcao_isolada_nao_muda_a_skill() {
        let mut p = Params::Editorial(EditorialParams::default());
        assert!(adjust(&mut p, &[cut(0.0, 32.0), cut(0.0, 30.0)]).is_empty());
        assert_eq!(p, Params::Editorial(EditorialParams::default()));
    }

    #[test]
    fn tres_correcoes_viram_proposta() {
        let h = [cut(0.0, 32.0), cut(0.0, 30.0), cut(2.0, 30.0)];
        let mut p = Params::Editorial(EditorialParams::default());
        assert_eq!(adjust(&mut p, &h).len(), 1);
        let Params::Editorial(e) = &p else { panic!() };
        assert_eq!((e.min_len, e.max_len), (27.0, 46.0));
        let mut p = Params::Editing(EditingParams::default());
        let why = adjust(&mut p, &h);
        let Params::Editing(e) = &p else { panic!() };
        assert_eq!(e.text_per_min, 3.0);
        assert!(why[0].contains("removeu textos em 3 clipes"), "{why:?}");
    }

    #[test]
    fn rejeicoes_repetidas_mudam_o_peso() {
        let r = json!({"tipo":"decisao","dados":{"decisao":"rejected","motivo":"Final ruim"}});
        let mut e = EditorialParams::default();
        e.weights.insert("conclusao".into(), 6.0);
        let mut p = Params::Editorial(e);
        assert_eq!(adjust(&mut p, &[r.clone(), r.clone(), r]).len(), 1);
        let Params::Editorial(e) = &p else { panic!() };
        assert_eq!(e.weights["conclusao"], 7.5);
    }
}

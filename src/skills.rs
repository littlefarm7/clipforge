//! Skill Factory: transforma Blueprints em Skills executáveis e versionadas.
//!
//! Uma Skill não é só um texto: traz parâmetros que o motor executa (duração, pesos da nota,
//! legendas, ritmo, inserts), instruções para a IA, exemplos e a origem de cada parâmetro.
//!
//! ```text
//! skills/<id>/state.json          versões, situação e qual está em uso
//! skills/<id>/v<N>/skill.json     parâmetros, instruções e exemplos (não muda depois de criada)
//! skills/<id>/v<N>/SKILL.md       a mesma coisa para ler
//! ```

use crate::channels::{self, Channel, read_json, write_json};
use crate::reveng::{Blueprint, strings};
use crate::structures::{self, StyleOpts};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const CRITERIA: [(&str, &str); 9] = [
    ("gancho", "os primeiros 3 segundos prendem"),
    ("clareza", "dá para entender de primeira"),
    ("autonomia", "faz sentido para quem nunca viu o vídeo"),
    ("retencao", "mantém a curiosidade até o fim"),
    ("emocao", "intensidade emocional"),
    ("humor", "é engraçado"),
    ("originalidade", "é diferente do comum"),
    (
        "conclusao",
        "termina na resposta, no punchline ou na virada",
    ),
    ("adequacao", "combina com a identidade do canal"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EditorialParams {
    pub min_len: f64,
    pub max_len: f64,
    /// Peso (0 a 10) de cada critério da nota
    pub weights: BTreeMap<String, f64>,
    /// Nota mínima (0 a 100) para sugerir um corte
    pub min_score: u32,
    pub principles: Vec<String>,
    pub hooks: Vec<String>,
    pub narrative: Vec<String>,
    pub context_rule: String,
    pub endings: Vec<String>,
    pub exclusions: Vec<String>,
}

impl Default for EditorialParams {
    fn default() -> Self {
        let w = [10.0, 8.0, 9.0, 8.0, 7.0, 5.0, 5.0, 9.0, 6.0];
        Self {
            min_len: 25.0,
            max_len: 60.0,
            weights: CRITERIA
                .iter()
                .zip(w)
                .map(|((k, _), w)| (k.to_string(), w))
                .collect(),
            min_score: 45,
            principles: vec![
                "Comece numa pergunta, provocação ou afirmação forte.".into(),
                "Mantenha um assunto só por clipe.".into(),
                "Inclua a preparação necessária para a piada ou a revelação funcionar.".into(),
            ],
            hooks: vec![],
            narrative: vec![],
            context_rule: "Só o contexto necessário para entender o momento forte.".into(),
            endings: vec!["Termine na conclusão, no punchline ou logo depois da risada.".into()],
            exclusions: vec![
                "Apresentações, anúncios e pedidos de inscrição.".into(),
                "Trechos que dependem de algo que o clipe não mostra.".into(),
            ],
        }
    }
}

/// Legenda própria da Skill (sem ela, vale a legenda da estrutura de edição).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CaptionStyle {
    /// "top", "middle" ou "bottom"
    pub position: String,
    pub words: u32,
    pub uppercase: bool,
    pub color: String,
    pub highlight: String,
    pub font: String,
    pub size: u32,
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            position: "bottom".into(),
            words: 3,
            uppercase: true,
            color: "#FFFFFF".into(),
            highlight: "#FFE000".into(),
            font: "Anton".into(),
            size: 90,
        }
    }
}

/// Inserts: imagens ou cenas que ilustram o que é falado.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct InsertRules {
    pub enabled: bool,
    /// "overlay" (por cima da cena), "fullscreen" (tela cheia) ou "both"
    pub mode: String,
    pub per_min: f64,
    pub dur: f64,
    pub video: bool,
    /// Só materiais com licença livre declarada
    pub free_only: bool,
    /// Caixa dos inserts por cima, de lado a lado: topo e altura (0..1 da altura do vídeo).
    /// Altura 0 = cartão com moldura no alto, o padrão do motor.
    pub top: f64,
    pub height: f64,
}

impl Default for InsertRules {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: "overlay".into(),
            per_min: 2.0,
            dur: 2.5,
            video: true,
            free_only: false,
            top: 0.0,
            height: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EditingParams {
    /// Estrutura do motor KERF que monta o clipe (ver `structures`)
    pub structure: String,
    pub aspect: String,
    pub cut_pauses: bool,
    pub reactions: bool,
    pub emphasis_zoom: bool,
    pub speaker_colors: bool,
    pub censor: bool,
    pub sfx: bool,
    pub hook_title: bool,
    pub captions: Option<CaptionStyle>,
    /// Zooms de ênfase e textos de impacto por minuto: teto, não meta
    pub punch_per_min: f64,
    pub text_per_min: f64,
    pub inserts: InsertRules,
    pub lufs: f64,
    /// Largura do rosto na tela, medida nas referências (0..1; 0 = padrão do motor)
    pub face_width: f64,
    /// Ritmo do canal: falas longas seguem este passo, e a inspeção compara (0 = sem referência)
    pub cuts_per_min: f64,
    pub instructions: Vec<String>,
}

impl Default for EditingParams {
    fn default() -> Self {
        Self {
            structure: "turbo".into(),
            aspect: "9:16".into(),
            cut_pauses: true,
            reactions: true,
            emphasis_zoom: true,
            speaker_colors: true,
            censor: true,
            sfx: true,
            hook_title: true,
            captions: None,
            punch_per_min: 6.0,
            text_per_min: 5.0,
            inserts: InsertRules::default(),
            lufs: -12.0,
            face_width: 0.0,
            cuts_per_min: 0.0,
            instructions: vec![],
        }
    }
}

impl EditingParams {
    /// Opções do motor. Música e textos próprios continuam vindo dos ajustes da pessoa.
    pub fn style(&self, saved: Option<&StyleOpts>) -> StyleOpts {
        let base = match saved {
            Some(s) => structures::effective(&self.structure, s),
            None => structures::defaults(&self.structure),
        };
        StyleOpts {
            cut_pauses: self.cut_pauses,
            reactions: self.reactions,
            emphasis_zoom: self.emphasis_zoom,
            speaker_colors: self.speaker_colors,
            censor: self.censor,
            sfx: self.sfx,
            caption: self.captions.clone(),
            lufs: Some(self.lufs),
            ..base
        }
    }

    pub fn from_structure(id: &str) -> Self {
        let d = structures::defaults(id);
        Self {
            structure: id.into(),
            cut_pauses: d.cut_pauses,
            reactions: d.reactions,
            emphasis_zoom: d.emphasis_zoom,
            speaker_colors: d.speaker_colors,
            censor: d.censor,
            sfx: d.sfx,
            lufs: structures::loudness(id),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "params", rename_all = "lowercase")]
pub enum Params {
    Editorial(EditorialParams),
    Editing(EditingParams),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: u32,
    pub created: u64,
    #[serde(flatten)]
    pub params: Params,
    /// De onde veio cada parâmetro: "medido", "contado nos quadros", "IA", "correções", "padrão"
    #[serde(default)]
    pub basis: BTreeMap<String, String>,
    #[serde(default)]
    pub examples: Vec<Value>,
    /// Por que esta versão existe
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct VersionState {
    pub version: u32,
    /// "rascunho", "validada", "reprovada"
    pub status: String,
    pub report: Vec<Check>,
    /// Impressão digital do skill.json, conferida a cada uso
    pub fingerprint: String,
    pub created: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SkillState {
    /// Versão em uso (0 = nenhuma aprovada)
    pub active: u32,
    pub versions: Vec<VersionState>,
}

// ---------- Globais ----------

fn global_dir() -> PathBuf {
    crate::paths::data_dir().join("global").join("skills")
}

/// Skills que vêm com o app: a seleção padrão e uma de edição para cada estrutura do motor.
fn builtin() -> Vec<Skill> {
    let mk = |id: &str, name: &str, d: &str, params| Skill {
        id: id.into(),
        name: name.into(),
        description: d.into(),
        version: 1,
        created: 0,
        params,
        basis: BTreeMap::new(),
        examples: vec![],
        reason: "Vem com o ClipForge".into(),
    };
    let mut v = vec![mk(
        "corte-inteligente",
        "Corte Inteligente",
        "Seleção de momentos com gancho, contexto e conclusão",
        Params::Editorial(EditorialParams::default()),
    )];
    v.extend(
        structures::ALL
            .iter()
            .filter(|i| !matches!(i.id, "top" | "meme"))
            .map(|i| {
                mk(
                    &format!("estilo-{}", i.id.replace('_', "-")),
                    i.name,
                    i.tagline,
                    Params::Editing(EditingParams::from_structure(i.id)),
                )
            }),
    );
    v
}

pub const DEFAULT_EDITORIAL: &str = "corte-inteligente";
pub const DEFAULT_EDITING: &str = "estilo-turbo";

// ---------- Armazenamento ----------

/// Pasta das Skills: a do canal, ou a global quando `channel` é vazio.
fn base(channel: &str) -> Result<PathBuf> {
    if channel.is_empty() {
        Ok(global_dir())
    } else {
        Ok(channels::dir(channel)?.join("skills"))
    }
}

fn skill_dir(channel: &str, id: &str) -> Result<PathBuf> {
    channels::check_id(id)?;
    Ok(base(channel)?.join(id))
}

/// FNV-1a de 64 bits: detecta alteração acidental ou manual do arquivo da versão.
fn fingerprint(bytes: &[u8]) -> String {
    let h = bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ *b as u64).wrapping_mul(0x100000001b3)
    });
    format!("{h:016x}")
}

pub fn state(channel: &str, id: &str) -> Result<SkillState> {
    read_json(&skill_dir(channel, id)?.join("state.json")).context("Skill não encontrada")
}

/// Lê uma versão e confere se o arquivo não foi alterado por fora.
pub fn load(channel: &str, id: &str, version: u32) -> Result<Skill> {
    let st = state(channel, id)?;
    let v = st
        .versions
        .iter()
        .find(|v| v.version == version)
        .context("versão da Skill não encontrada")?;
    let bytes = std::fs::read(skill_dir(channel, id)?.join(format!("v{version}/skill.json")))?;
    ensure!(
        fingerprint(&bytes) == v.fingerprint,
        "o arquivo da Skill {id} v{version} foi alterado por fora do app; restaure outra versão"
    );
    Ok(serde_json::from_slice(&bytes)?)
}

/// Skill em uso com este identificador: a do canal substitui a global.
pub fn active(channel: &str, id: &str) -> Result<Skill> {
    for scope in [channel, ""] {
        if let Ok(st) = state(scope, id)
            && st.active > 0
        {
            return load(scope, id, st.active);
        }
        if channel.is_empty() {
            break;
        }
    }
    builtin()
        .into_iter()
        .find(|s| s.id == id)
        .with_context(|| format!("a Skill {id} não existe ou ainda não foi aprovada"))
}

/// Lista para a interface: Skills do canal (se houver) e globais.
pub fn list(channel: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut scopes = vec![("", "global")];
    if !channel.is_empty() {
        scopes.insert(0, (channel, "canal"));
    }
    for (scope, label) in scopes {
        let Ok(b) = base(scope) else { continue };
        let mut ids: Vec<String> = std::fs::read_dir(b)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join("state.json").is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        ids.sort();
        for id in ids {
            let Ok(st) = state(scope, &id) else { continue };
            let last = st.versions.iter().map(|v| v.version).max().unwrap_or(0);
            let shown = if st.active > 0 { st.active } else { last };
            match load(scope, &id, shown) {
                Ok(s) => out.push(json!({"skill": s, "scope": label, "channel": scope, "state": st})),
                Err(e) => out.push(json!({"id": id, "scope": label, "channel": scope, "state": st, "error": format!("{e:#}")})),
            }
        }
    }
    for s in builtin() {
        if !out
            .iter()
            .any(|o| o["scope"] == "global" && o["skill"]["id"] == s.id)
        {
            out.push(
                json!({"skill": s, "scope": "global", "channel": "", "builtin": true,
                "state": {"active": 1, "versions": [{"version": 1, "status": "validada"}]}}),
            );
        }
    }
    out
}

fn markdown(s: &Skill) -> String {
    let mut o = format!(
        "# {} · v{}\n\n{}\n\nMotivo desta versão: {}\n",
        s.name, s.version, s.description, s.reason
    );
    let mut sect = |t: &str, v: &[String]| {
        if !v.is_empty() {
            o.push_str(&format!("\n## {t}\n\n"));
            for x in v {
                o.push_str(&format!("- {x}\n"));
            }
        }
    };
    match &s.params {
        Params::Editorial(p) => {
            sect("Princípios", &p.principles);
            sect("Ganchos", &p.hooks);
            sect("Narrativa", &p.narrative);
            sect("Finais", &p.endings);
            sect("Nunca escolher", &p.exclusions);
        }
        Params::Editing(p) => sect("Orientações de edição", &p.instructions),
    }
    o.push_str(&format!(
        "\n## Parâmetros\n\n```json\n{}\n```\n",
        serde_json::to_string_pretty(&s.params).unwrap_or_default()
    ));
    if !s.basis.is_empty() {
        o.push_str("\n## Origem dos parâmetros\n\n");
        for (k, v) in &s.basis {
            o.push_str(&format!("- {k}: {v}\n"));
        }
    }
    o
}

/// Grava uma versão nova, já validada (ou reprovada). Não a coloca em uso.
pub fn add_version(channel: &str, mut s: Skill) -> Result<Skill> {
    let d = skill_dir(channel, &s.id)?;
    let mut st: SkillState = read_json(&d.join("state.json")).unwrap_or_default();
    s.version = st.versions.iter().map(|v| v.version).max().unwrap_or(0) + 1;
    s.created = crate::state::now();
    let report = validate(&s);
    let vd = d.join(format!("v{}", s.version));
    std::fs::create_dir_all(&vd)?;
    let bytes = serde_json::to_vec_pretty(&s)?;
    std::fs::write(vd.join("skill.json"), &bytes)?;
    std::fs::write(vd.join("SKILL.md"), markdown(&s))?;
    st.versions.push(VersionState {
        version: s.version,
        status: if report.iter().all(|c| c.ok) {
            "validada".into()
        } else {
            "reprovada".into()
        },
        report,
        fingerprint: fingerprint(&bytes),
        created: s.created,
        reason: s.reason.clone(),
    });
    write_json(&d.join("state.json"), &st)?;
    if !channel.is_empty() {
        channels::log(
            channel,
            "skill",
            json!({"acao":"versao","skill":s.id,"versao":s.version,"motivo":s.reason}),
        );
    }
    Ok(s)
}

/// Coloca uma versão em uso: aprovação do molde, de uma proposta ou restauração.
pub fn activate(channel: &str, id: &str, version: u32) -> Result<()> {
    let mut st = state(channel, id)?;
    let v = st
        .versions
        .iter()
        .find(|v| v.version == version)
        .context("versão não encontrada")?;
    ensure!(
        v.status == "validada",
        "esta versão não passou na validação e não pode ser usada"
    );
    let s = load(channel, id, version)?;
    let old = st.active;
    st.active = version;
    write_json(&skill_dir(channel, id)?.join("state.json"), &st)?;
    if !channel.is_empty() {
        let mut c = channels::get(channel)?;
        match s.params {
            Params::Editorial(_) => c.editorial_skill = id.into(),
            Params::Editing(_) => c.editing_skill = id.into(),
        }
        channels::save(&c)?;
        channels::log(
            channel,
            "skill",
            json!({"acao":"aprovada","skill":id,"versao":version,"anterior":old}),
        );
    }
    Ok(())
}

/// Copia a versão em uso de um canal para as globais (aprovada, porque já estava em uso).
pub fn promote(channel: &str, id: &str) -> Result<Skill> {
    ensure!(!channel.is_empty(), "escolha uma Skill de um canal");
    let mut s = load(channel, id, state(channel, id)?.active)?;
    s.id = channels::slug(&format!("{channel}-{id}"));
    s.name = format!("{} ({})", s.name, channels::get(channel)?.name);
    s.reason = "Copiada de um canal".into();
    let s = add_version("", s)?;
    activate("", &s.id, s.version)?;
    Ok(s)
}

// ---------- Validação e testes ----------

/// Confere se os parâmetros são executáveis pelo motor.
pub fn validate(s: &Skill) -> Vec<Check> {
    let mut out = Vec::new();
    let mut ck = |name: &str, ok: bool, detail: String| {
        out.push(Check {
            name: name.into(),
            ok,
            detail,
        })
    };
    ck("Nome", !s.name.trim().is_empty(), s.name.clone());
    match &s.params {
        Params::Editorial(p) => {
            ck(
                "Duração",
                p.min_len >= 3.0 && p.max_len > p.min_len + 2.0 && p.max_len <= 600.0,
                format!("{:.0} a {:.0} s", p.min_len, p.max_len),
            );
            let known = p
                .weights
                .iter()
                .all(|(k, w)| CRITERIA.iter().any(|c| c.0 == k) && (0.0..=10.0).contains(w));
            ck(
                "Pesos",
                known && p.weights.values().sum::<f64>() > 0.0,
                format!("{} critérios", p.weights.len()),
            );
            ck(
                "Regras",
                !p.principles.is_empty(),
                format!("{} princípios", p.principles.len()),
            );
            ck("Nota mínima", p.min_score <= 90, p.min_score.to_string());
        }
        Params::Editing(p) => {
            ck(
                "Estrutura do motor",
                structures::info(&p.structure).is_some(),
                p.structure.clone(),
            );
            ck(
                "Proporção",
                ["9:16", "1:1", "4:5", "16:9"].contains(&p.aspect.as_str()),
                p.aspect.clone(),
            );
            ck(
                "Volume",
                (-24.0..=-8.0).contains(&p.lufs),
                format!("{:.1} LUFS", p.lufs),
            );
            ck(
                "Tamanho do rosto",
                (0.0..=0.9).contains(&p.face_width),
                format!("{:.0}% da largura", p.face_width * 100.0),
            );
            let rate = |v: f64| (0.0..=30.0).contains(&v);
            ck(
                "Ritmo dos efeitos",
                rate(p.punch_per_min) && rate(p.text_per_min) && rate(p.inserts.per_min),
                format!(
                    "até {:.1} zooms, {:.1} textos e {:.1} inserts por minuto",
                    p.punch_per_min, p.text_per_min, p.inserts.per_min
                ),
            );
            ck(
                "Inserts",
                ["overlay", "fullscreen", "both"].contains(&p.inserts.mode.as_str())
                    && (0.8..=8.0).contains(&p.inserts.dur)
                    && p.inserts.top >= 0.0
                    && p.inserts.height >= 0.0
                    && p.inserts.top + p.inserts.height <= 1.0,
                format!("{} por {:.1} s", p.inserts.mode, p.inserts.dur),
            );
            if let Some(c) = &p.captions {
                let hex = |s: &str| {
                    s.len() == 7
                        && s.starts_with('#')
                        && s[1..].chars().all(|c| c.is_ascii_hexdigit())
                };
                ck(
                    "Legenda",
                    hex(&c.color)
                        && hex(&c.highlight)
                        && (1..=8).contains(&c.words)
                        && (40..=160).contains(&c.size)
                        && ["Anton", "Poppins", "Archivo Black"].contains(&c.font.as_str())
                        && ["top", "middle", "bottom"].contains(&c.position.as_str()),
                    format!("{} palavra(s), {}, {}", c.words, c.position, c.color),
                );
            }
        }
    }
    out
}

/// Testa uma versão com o material do canal, sem renderizar: a Skill editorial precisa
/// aceitar os cortes que a originaram; a de edição precisa gerar uma timeline válida.
pub async fn test(
    cfg: &crate::config::Config,
    channel: &str,
    id: &str,
    version: u32,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Vec<Check>> {
    let s = load(channel, id, version)?;
    let mut out = validate(&s);
    let refs: Vec<(channels::Reference, crate::transcribe::Transcript)> =
        channels::references(channel)
            .into_iter()
            .filter_map(|r| {
                let t = read_json(
                    &channels::ref_dir(channel, &r.id)
                        .ok()?
                        .join("transcript.json"),
                )?;
                Some((r, t))
            })
            .collect();
    if refs.is_empty() {
        out.push(Check {
            name: "Material do canal".into(),
            ok: false,
            detail: "não há referência transcrita para testar".into(),
        });
        return Ok(out);
    }
    match &s.params {
        Params::Editorial(p) => {
            let ok = refs
                .iter()
                .filter_map(|(r, _)| r.measured.as_ref())
                .filter(|m| m.duration >= p.min_len * 0.9 && m.duration <= p.max_len * 1.1)
                .count();
            out.push(Check {
                name: "Duração das referências".into(),
                ok: ok * 10 >= refs.len() * 6,
                detail: format!("{ok} de {} cabem na faixa da Skill", refs.len()),
            });
            match crate::llm::Llm::from_config(cfg, cancel).await? {
                None => out.push(Check {
                    name: "Nota das referências".into(),
                    ok: false,
                    detail: "ligue uma IA para este teste".into(),
                }),
                Some(l) => {
                    let ch = channels::get(channel)?;
                    let mut notes = Vec::new();
                    for (r, t) in refs.iter().take(3) {
                        let end = t.words.last().map(|w| w.end).unwrap_or(0.0);
                        let v = crate::intel::review(&l, &ch, p, t, 0.0, end, &[]).await?;
                        notes.push((r.title.clone(), v.score));
                    }
                    let avg = notes.iter().map(|n| n.1).sum::<u32>() / notes.len().max(1) as u32;
                    out.push(Check {
                        name: "Nota das referências".into(),
                        ok: avg >= p.min_score,
                        detail: format!(
                            "média {avg} (mínimo {}): {}",
                            p.min_score,
                            notes
                                .iter()
                                .map(|n| format!("{} = {}", n.0, n.1))
                                .collect::<Vec<_>>()
                                .join("; ")
                        ),
                    });
                }
            }
        }
        Params::Editing(p) => {
            for (r, t) in refs.iter().take(3) {
                let end = t.words.last().map(|w| w.end).unwrap_or(0.0);
                let beats = crate::director::auto(t, 0.0, end, Some(p));
                let errs = crate::director::validate(&beats, 0.0, end, Some(p));
                out.push(Check {
                    name: format!("Timeline em \"{}\"", r.title),
                    ok: errs.is_empty(),
                    detail: if errs.is_empty() {
                        format!("{} efeitos", beats.len())
                    } else {
                        errs.join("; ")
                    },
                });
            }
        }
    }
    let mut st = state(channel, id)?;
    let all = out.iter().all(|c| c.ok);
    if let Some(v) = st.versions.iter_mut().find(|v| v.version == version) {
        v.report = out.clone();
        // Um teste ruim avisa, mas só a validação técnica bloqueia o uso
        if validate(&s).iter().all(|c| c.ok) {
            v.status = "validada".into();
        }
    }
    write_json(&skill_dir(channel, id)?.join("state.json"), &st)?;
    channels::log(
        channel,
        "skill",
        json!({"acao":"testada","skill":id,"versao":version,"passou":all}),
    );
    Ok(out)
}

// ---------- Dos Blueprints às Skills ----------

fn num(v: &Value, path: &str) -> Option<f64> {
    v.pointer(path)?.as_f64()
}

pub fn editorial_from(b: &Blueprint) -> (EditorialParams, BTreeMap<String, String>) {
    let mut p = EditorialParams::default();
    let mut basis: BTreeMap<String, String> = BTreeMap::new();
    let mut set = |k: &str, v: &str| {
        basis.insert(k.into(), v.into());
    };
    if let (Some(a), Some(z)) = (
        num(&b.measured, "/duracao_s/min"),
        num(&b.measured, "/duracao_s/max"),
    ) {
        p.min_len = (a * 0.9).round().clamp(6.0, 300.0);
        p.max_len = (z * 1.1).round().clamp(p.min_len + 6.0, 600.0);
        set("duração", "medido nas referências");
    }
    let i = &b.interpretation;
    for (k, dst, n) in [
        ("principles", &mut p.principles, 7),
        ("hooks", &mut p.hooks, 5),
        ("narrative", &mut p.narrative, 5),
        ("endings", &mut p.endings, 5),
        ("exclusions", &mut p.exclusions, 7),
    ] {
        let v = strings(&i[k], n, 300);
        if !v.is_empty() {
            *dst = v;
            set(k, "interpretado pela IA a partir das referências");
        }
    }
    if let Some(c) = i["context_rule"].as_str().filter(|c| !c.trim().is_empty()) {
        p.context_rule = c.trim().chars().take(300).collect();
        set(
            "context_rule",
            "interpretado pela IA a partir das referências",
        );
    }
    let mut any = false;
    for (k, _) in CRITERIA {
        if let Some(w) = i["weights"][k].as_f64() {
            p.weights.insert(k.into(), w.clamp(0.0, 10.0));
            any = true;
        }
    }
    // Pesos todos zerados não servem para comparar cortes
    if any && p.weights.values().sum::<f64>() > 0.0 {
        set("weights", "interpretado pela IA a partir das referências");
    } else {
        p.weights = EditorialParams::default().weights;
    }
    (p, basis)
}

pub fn editing_from(b: &Blueprint, c: &Channel) -> (EditingParams, BTreeMap<String, String>) {
    let mut p = EditingParams::default();
    let mut basis: BTreeMap<String, String> = BTreeMap::new();
    let mut set = |k: &str, v: &str| {
        basis.insert(k.into(), v.into());
    };
    let m = &b.measured;
    let med = |k: &str| num(m, &format!("/{k}/mediana"));
    if !c.identity.format.is_empty() {
        p.aspect = c.identity.format.clone();
        set("aspect", "identidade do canal");
    } else if let Some(a) = m["proporcao"].as_str() {
        p.aspect = a.into();
        set("aspect", "medido nas referências");
    }
    if let Some(cpm) = med("cortes_por_min") {
        p.cuts_per_min = cpm;
        p.structure = if cpm >= 8.0 { "turbo" } else { "conversa" }.into();
        let punch = med("aproximacoes_por_min").unwrap_or(0.0);
        p.emphasis_zoom = punch >= 1.0 || cpm >= 12.0;
        p.punch_per_min = punch.max(if cpm >= 12.0 { 3.0 } else { 1.0 }).min(12.0);
        set("structure", "medido: cortes por minuto");
        set("emphasis_zoom", "medido: zooms secos na mesma cena");
        set("punch_per_min", "medido: zooms secos na mesma cena");
        set("cuts_per_min", "medido nas referências");
    }
    if let Some(s) = med("silencio") {
        p.cut_pauses = s < 0.08;
        set("cut_pauses", "medido: silêncio nas referências");
    }
    if let Some(two) = med("tempo_com_duas_pessoas") {
        p.reactions = two > 0.05 || p.cuts_per_min >= 8.0;
        set("reactions", "medido: pessoas na tela e ritmo");
    }
    if let Some(l) = med("volume_lufs") {
        p.lufs = l.clamp(-16.0, -9.0);
        set("lufs", "medido nas referências");
    }
    if let Some(f) = med("rosto_largura") {
        p.face_width = f;
        set("face_width", "medido nas referências");
    }
    let o = &b.observed;
    if !o.is_null() {
        let from = "contado nos quadros vistos";
        let cap = &o["legenda"];
        if num(cap, "/presente").unwrap_or(0.0) >= 0.3 {
            let mut s = CaptionStyle::default();
            if let Some(x) = cap["posicao"].as_str() {
                s.position = x.into();
            }
            if let Some(w) = cap["palavras"].as_f64() {
                s.words = (w.round() as u32).clamp(1, 8);
            }
            s.uppercase = num(cap, "/maiusculas").unwrap_or(1.0) >= 0.5;
            if let Some(x) = cap["cor"].as_str() {
                s.color = x.into();
            }
            // Sem destaque visto, a palavra falada fica da mesma cor
            s.highlight = cap["destaque"].as_str().unwrap_or(&s.color).into();
            if !s.uppercase {
                s.font = "Poppins".into();
            }
            if s.words >= 5 {
                s.size = 70;
            }
            p.speaker_colors = cap["cor_por_pessoa"] == true;
            set("speaker_colors", "medido nas letras das legendas");
            // A legenda com uma cor por pessoa já existe no motor, em frases curtas
            if !p.speaker_colors {
                p.captions = Some(s);
            }
            set("captions", "medido nas letras e contado nos quadros");
        }
        p.hook_title = num(o, "/titulo_no_inicio").unwrap_or(0.0) >= 0.4;
        set("hook_title", from);
        // Faixa fixa e marca do canal não são textos de impacto
        let title = num(o, "/titulo").unwrap_or(0.0) - num(o, "/titulo_fixo").unwrap_or(0.0);
        p.text_per_min = if title >= 0.1 { 4.0 } else { 1.0 };
        set("text_per_min", from);
        let (ov, fu) = (
            num(o, "/insert_por_cima").unwrap_or(0.0),
            num(o, "/insert_tela_cheia").unwrap_or(0.0),
        );
        // Quantos: o maior entre o que foi medido na imagem e o que foi visto nos quadros.
        // Um estilo sem inserts nas referências fica sem inserts.
        let timed = med("inserts_por_min").unwrap_or(0.0);
        let sampled = (ov + fu) * 60.0 / p.inserts.dur;
        p.inserts.enabled = timed >= 0.5 || ov + fu >= 0.05;
        p.inserts.mode = if fu > 0.0 && (ov > 0.0 || timed >= 0.5) {
            "both"
        } else if fu > 0.0 {
            "fullscreen"
        } else {
            "overlay"
        }
        .into();
        p.inserts.per_min = if p.inserts.enabled {
            timed.max(sampled).clamp(1.0, 8.0).round()
        } else {
            0.0
        };
        if let (Some(t), Some(h)) = (med("insert_topo"), med("insert_altura")) {
            (p.inserts.top, p.inserts.height) = (t, h);
        }
        set("inserts", "medido na imagem e contado nos quadros vistos");
    }
    p.instructions = strings(&b.interpretation["instructions"], 6, 300);
    if !p.instructions.is_empty() {
        set("instructions", "interpretado pela IA");
    }
    (p, basis)
}

/// Gera as duas Skills do canal a partir dos Blueprints mais recentes. Elas ficam prontas
/// para revisão: só entram em uso quando a pessoa aprova.
pub fn from_blueprints(channel: &str) -> Result<(Skill, Skill)> {
    let c = channels::get(channel)?;
    let (Some(eb), Some(vb)) = (
        crate::reveng::latest(channel, "editorial"),
        crate::reveng::latest(channel, "editing"),
    ) else {
        bail!("Crie os Blueprints antes das Skills.");
    };
    let examples: Vec<Value> = channels::references(channel)
        .iter()
        .filter_map(|r| r.study.as_ref())
        .take(5)
        .map(|s| json!({"gancho": s.hook_type, "estrutura": s.structure, "final": s.ending, "motivo": s.why}))
        .collect();
    let (p, basis) = editorial_from(&eb);
    let a = add_version(
        channel,
        Skill {
            id: "selecao".into(),
            name: format!("Seleção · {}", c.name),
            description: "Como este canal escolhe os momentos".into(),
            version: 0,
            created: 0,
            params: Params::Editorial(p),
            basis,
            examples,
            reason: format!("Editorial Blueprint v{}", eb.version),
        },
    )?;
    let (p, basis) = editing_from(&vb, &c);
    let summary = vb.interpretation["summary"].as_str().unwrap_or("").trim();
    let b = add_version(
        channel,
        Skill {
            id: "edicao".into(),
            name: format!("Edição · {}", c.name),
            description: if summary.is_empty() {
                "Como este canal edita os clipes".into()
            } else {
                summary.chars().take(400).collect()
            },
            version: 0,
            created: 0,
            params: Params::Editing(p),
            basis,
            examples: vec![],
            reason: format!("Editing Blueprint v{}", vb.version),
        },
    )?;
    Ok((a, b))
}

/// Skills em uso num canal, com as globais como padrão.
pub fn for_channel(c: &Channel) -> Result<(Skill, EditorialParams, Skill, EditingParams)> {
    let pick = |id: &str, d: &str| active(&c.id, if id.is_empty() { d } else { id });
    let a = pick(&c.editorial_skill, DEFAULT_EDITORIAL)?;
    let b = pick(&c.editing_skill, DEFAULT_EDITING)?;
    match (a.params.clone(), b.params.clone()) {
        (Params::Editorial(mut p), Params::Editing(mut q)) => {
            // A identidade do canal manda na duração e no formato
            if c.identity.max_len > 0.0 {
                p.min_len = c.identity.min_len.max(3.0);
                p.max_len = c.identity.max_len.max(p.min_len + 3.0);
            }
            if !c.identity.format.is_empty() {
                q.aspect = c.identity.format.clone();
            }
            Ok((a, p, b, q))
        }
        _ => bail!("as Skills do canal estão trocadas (seleção e edição)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bp(measured: Value, observed: Value, interpretation: Value) -> Blueprint {
        Blueprint {
            measured,
            observed,
            interpretation,
            ..Default::default()
        }
    }

    #[test]
    fn globais_sao_validas() {
        for s in builtin() {
            assert!(
                validate(&s).iter().all(|c| c.ok),
                "{}: {:?}",
                s.id,
                validate(&s)
            );
        }
        assert!(active("", DEFAULT_EDITORIAL).is_ok());
    }

    #[test]
    fn estilo_sem_inserts_nao_ganha_inserts() {
        let m = json!({"cortes_por_min":{"mediana":3.0},"silencio":{"mediana":0.2},"volume_lufs":{"mediana":-14.0}});
        let c = Channel::default();
        let o = json!({"insert_por_cima":0.0,"insert_tela_cheia":0.0,"titulo":0.0,"legenda":{"presente":0.0}});
        let (p, basis) = editing_from(&bp(m.clone(), o, Value::Null), &c);
        assert!(!p.inserts.enabled && p.captions.is_none());
        assert_eq!((p.structure.as_str(), p.cut_pauses), ("conversa", false));
        assert!(basis["inserts"].starts_with("medido"));
        let o = json!({"insert_por_cima":0.0,"insert_tela_cheia":0.25,"titulo":0.0,
            "legenda":{"presente":0.9,"posicao":"middle","palavras":1.0,"maiusculas":0.0,"cor":"#FFFFFF","destaque":null}});
        let (p, _) = editing_from(&bp(m, o, Value::Null), &c);
        assert!(p.inserts.enabled);
        assert_eq!(
            (p.inserts.mode.as_str(), p.inserts.per_min),
            ("fullscreen", 6.0)
        );
        let cap = p.captions.unwrap();
        assert_eq!(
            (cap.words, cap.highlight.as_str(), cap.uppercase),
            (1, "#FFFFFF", false)
        );
    }

    #[test]
    fn duracao_vem_da_medida_e_nao_da_ia() {
        let b = bp(
            json!({"duracao_s":{"min":20.0,"max":50.0}}),
            Value::Null,
            json!({"principles":["Comece forte"],"weights":{"humor":99,"inventado":5}}),
        );
        let (p, basis) = editorial_from(&b);
        assert_eq!((p.min_len, p.max_len), (18.0, 55.0));
        assert_eq!(p.weights["humor"], 10.0);
        assert!(!p.weights.contains_key("inventado"));
        assert_eq!(basis["duração"], "medido nas referências");
    }
}

//! Canais: cada um é um espaço de trabalho independente, com pasta própria.
//!
//! ```text
//! channels/<canal>/
//!   channel.json  identity/  references/  blueprints/  skills/
//!   projects/     assets/    history/     notes/
//! ```
//! Nada de um canal é lido por outro: toda função recebe o canal e monta o caminho a partir dele.

use crate::paths;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Identity {
    pub description: String,
    pub niche: String,
    pub audience: String,
    pub language: String,
    pub platform: String,
    /// "9:16", "1:1", "4:5" ou "16:9"
    pub format: String,
    pub visual: String,
    pub content_type: String,
    /// Duração desejada dos clipes, em segundos (0 = a Skill decide)
    pub min_len: f64,
    pub max_len: f64,
    /// @ mostrado como marca d'água nos clipes do canal
    pub handle: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub created: u64,
    pub archived: bool,
    pub identity: Identity,
    /// Skills em uso ("" = a global padrão)
    pub editorial_skill: String,
    pub editing_skill: String,
}

pub fn root() -> PathBuf {
    paths::data_dir().join("channels")
}

/// Identificadores viram nomes de pasta: só letras simples, números e hífen.
pub fn check_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 80
            && !id.starts_with('-')
            && id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
        "identificador inválido"
    );
    Ok(())
}

pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        let c = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'ê' | 'è' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ô' | 'õ' | 'ò' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s: String = s.chars().take(50).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "canal".into() } else { s }
}

pub fn dir(id: &str) -> Result<PathBuf> {
    check_id(id)?;
    let d = root().join(id);
    ensure!(d.join("channel.json").is_file(), "canal não encontrado");
    Ok(d)
}

/// Grava por troca de arquivo: uma queda no meio não deixa um JSON pela metade.
pub fn write_json(path: &Path, v: &impl Serialize) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(v)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub fn get(id: &str) -> Result<Channel> {
    read_json(&dir(id)?.join("channel.json")).context("o cadastro do canal está danificado")
}

pub fn save(c: &Channel) -> Result<()> {
    let d = root().join(&c.id);
    write_json(&d.join("channel.json"), c)?;
    // Cópia para leitura; a oficial é o channel.json
    write_json(&d.join("identity/identity.json"), &c.identity)
}

pub fn list() -> Vec<Channel> {
    let mut v: Vec<Channel> = std::fs::read_dir(root())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| read_json(&e.path().join("channel.json")))
        .collect();
    v.sort_by(|a, b| b.created.cmp(&a.created).then(a.id.cmp(&b.id)));
    v
}

fn clean(mut i: Identity) -> Identity {
    for f in [
        &mut i.description,
        &mut i.niche,
        &mut i.audience,
        &mut i.language,
        &mut i.platform,
        &mut i.visual,
        &mut i.content_type,
        &mut i.handle,
    ] {
        *f = f.trim().chars().take(1500).collect();
    }
    if !["9:16", "1:1", "4:5", "16:9"].contains(&i.format.as_str()) {
        i.format = "9:16".into();
    }
    i.min_len = i.min_len.clamp(0.0, 600.0);
    i.max_len = i.max_len.clamp(0.0, 600.0);
    if i.max_len > 0.0 && i.max_len < i.min_len {
        std::mem::swap(&mut i.min_len, &mut i.max_len);
    }
    i
}

pub fn create(name: &str, identity: Identity) -> Result<Channel> {
    let name: String = name.trim().chars().take(80).collect();
    ensure!(!name.is_empty(), "Dê um nome ao canal.");
    std::fs::create_dir_all(root())?;
    let base = slug(&name);
    // A criação falha se a pasta existe: nada é sobrescrito
    let id = (1..200)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|id| std::fs::create_dir(root().join(id)).is_ok())
        .context("não foi possível criar a pasta do canal")?;
    for d in [
        "identity",
        "references",
        "blueprints",
        "skills",
        "projects",
        "assets",
        "history",
        "notes",
    ] {
        std::fs::create_dir_all(root().join(&id).join(d))?;
    }
    let c = Channel {
        id,
        name,
        created: crate::state::now(),
        identity: clean(identity),
        ..Default::default()
    };
    save(&c)?;
    log(&c.id, "canal", json!({"acao": "criado", "nome": c.name}));
    Ok(c)
}

pub fn update(id: &str, name: Option<&str>, identity: Option<Identity>) -> Result<Channel> {
    let mut c = get(id)?;
    if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
        c.name = n.chars().take(80).collect();
    }
    if let Some(i) = identity {
        c.identity = clean(i);
    }
    save(&c)?;
    log(id, "identidade", json!({"nome": c.name}));
    Ok(c)
}

/// Texto da identidade para os pedidos à IA.
pub fn describe(c: &Channel) -> String {
    let i = &c.identity;
    let mut s = format!("Canal: {}\n", c.name);
    for (k, v) in [
        ("Descrição", &i.description),
        ("Nicho", &i.niche),
        ("Público", &i.audience),
        ("Idioma", &i.language),
        ("Plataforma", &i.platform),
        ("Formato", &i.format),
        ("Identidade visual", &i.visual),
        ("Tipo de conteúdo", &i.content_type),
    ] {
        if !v.is_empty() {
            s.push_str(&format!("{k}: {v}\n"));
        }
    }
    if i.max_len > 0.0 {
        s.push_str(&format!(
            "Duração desejada: {:.0} a {:.0} s\n",
            i.min_len, i.max_len
        ));
    }
    s
}

/// Preferências duradouras do dono do canal (o texto pode ser editado à mão).
pub fn memory_path(id: &str) -> Result<PathBuf> {
    Ok(dir(id)?.join("notes/memoria.md"))
}

/// As preferências mais recentes que cabem num pedido à IA.
pub fn memory(id: &str) -> String {
    let m = memory_path(id)
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let skip = m.chars().count().saturating_sub(2500);
    m.chars().skip(skip).collect::<String>().trim().to_string()
}

// ---------- Histórico ----------

/// Acrescenta um registro ao histórico do canal (uma linha JSON por decisão).
pub fn log(id: &str, kind: &str, data: Value) {
    let Ok(d) = dir(id) else { return };
    let line = json!({"t": crate::state::now(), "tipo": kind, "dados": data});
    let _ = std::fs::create_dir_all(d.join("history"));
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(d.join("history/history.jsonl"))
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Registros do histórico, do mais novo para o mais antigo.
pub fn history(id: &str, kind: Option<&str>, limit: usize) -> Vec<Value> {
    let Ok(d) = dir(id) else { return vec![] };
    std::fs::read_to_string(d.join("history/history.jsonl"))
        .unwrap_or_default()
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| kind.is_none_or(|k| v["tipo"] == k))
        .take(limit)
        .collect()
}

// ---------- Referências ----------

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Reference {
    pub id: String,
    pub title: String,
    pub source: String,
    pub created: u64,
    /// "queued", "running", "done", "error"
    pub status: String,
    pub error: Option<String>,
    /// Calculado pelo app
    pub measured: Option<crate::reveng::Measured>,
    /// Visto nos quadros por um modelo com visão
    pub seen: Option<crate::reveng::Seen>,
    /// Interpretado da fala
    pub study: Option<crate::reveng::Study>,
    /// O que não foi possível analisar, e por quê
    pub gaps: Vec<String>,
}

pub fn ref_dir(channel: &str, id: &str) -> Result<PathBuf> {
    check_id(id)?;
    Ok(dir(channel)?.join("references").join(id))
}

pub fn references(channel: &str) -> Vec<Reference> {
    let Ok(d) = dir(channel) else { return vec![] };
    let mut v: Vec<Reference> = std::fs::read_dir(d.join("references"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| read_json(&e.path().join("reference.json")))
        .collect();
    v.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(&b.id)));
    v
}

pub fn reference(channel: &str, id: &str) -> Result<Reference> {
    read_json(&ref_dir(channel, id)?.join("reference.json")).context("referência não encontrada")
}

pub fn save_reference(channel: &str, r: &Reference) -> Result<()> {
    write_json(&ref_dir(channel, &r.id)?.join("reference.json"), r)
}

pub fn new_reference(channel: &str, title: &str, source: &str) -> Result<Reference> {
    dir(channel)?;
    let r = Reference {
        id: crate::new_id(),
        title: title.chars().take(200).collect(),
        source: source.into(),
        created: crate::state::now(),
        status: "queued".into(),
        ..Default::default()
    };
    save_reference(channel, &r)?;
    log(
        channel,
        "referencia",
        json!({"acao": "adicionada", "titulo": r.title}),
    );
    Ok(r)
}

pub fn delete_reference(channel: &str, id: &str) -> Result<()> {
    let d = ref_dir(channel, id)?;
    ensure!(d.is_dir(), "referência não encontrada");
    std::fs::remove_dir_all(d)?;
    log(channel, "referencia", json!({"acao": "removida", "id": id}));
    Ok(())
}

/// Caminho de um arquivo dentro do canal, sem sair dele (nem por atalhos do sistema).
pub fn inside(channel: &str, rel: &str) -> Result<PathBuf> {
    let base = dir(channel)?.canonicalize()?;
    let rel = Path::new(rel.trim_start_matches('/'));
    if rel.components().any(|c| {
        !matches!(
            c,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    }) {
        bail!("o caminho precisa ficar dentro da pasta do canal");
    }
    let p = base.join(rel);
    // Confere a parte que já existe, seguindo atalhos
    let mut real = p.as_path();
    while !real.exists() {
        real = real.parent().context("caminho inválido")?;
    }
    ensure!(
        real.canonicalize()?.starts_with(&base),
        "o caminho precisa ficar dentro da pasta do canal"
    );
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomes_viram_pastas_seguras() {
        assert_eq!(slug("PodCuts"), "podcuts");
        assert_eq!(slug("  Ciência & Ação!! "), "ciencia-acao");
        assert_eq!(slug("../../etc"), "etc");
        assert_eq!(slug("日本"), "canal");
        for bad in ["", "..", "a/b", "A", "-x"] {
            assert!(check_id(bad).is_err(), "{bad}");
        }
    }
}

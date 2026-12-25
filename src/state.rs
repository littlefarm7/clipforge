//! Estado global: projetos, fila de trabalhos, configuração e downloads de modelos.

use crate::config::Config;
use crate::models::DownloadState;
use crate::paths;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Clip {
    pub index: u32,
    pub name: String,
    pub start: f64,
    pub end: f64,
    pub title: String,
    pub score: u32,
    pub reason: String,
    pub text: String,
    /// "pending", "rendering", "done", "error"
    pub status: String,
    pub progress: f32,
    pub error: Option<String>,
    /// Incrementa a cada renderização (evita cache do navegador)
    pub rev: u32,
    /// Enquadramento pedido pelo usuário para este clipe ("auto" ou vazio = automático)
    pub framing: String,
    /// Enquadramento usado na última renderização (para mostrar na tela)
    pub framing_desc: String,
    /// Estrutura de edição deste clipe ("" = a do projeto)
    pub structure: String,
    /// Texto de contexto do meme (escrito pela IA)
    pub context: String,
    /// Momentos de uma lista (Top Momentos); vazio nas outras estruturas
    pub items: Vec<Moment>,
    /// Composição de efeitos escrita pelo diretor de edição
    pub beats: Vec<Beat>,
    /// Quem escreveu a composição: "ai" ou "auto" (vazio = ainda não planejada)
    pub planned_by: String,
    /// Inspeção do último arquivo gerado
    pub inspection: Option<crate::inspect::Inspection>,
    /// Quando ficou pronto
    pub finished: u64,
    /// Trecho do corte aprovado que deu origem ao clipe (o clipe pode ser ajustado depois)
    pub origin: Option<(f64, f64)>,
}

/// Um possível corte, avaliado pela IA e à espera da revisão da pessoa.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Candidate {
    pub index: u32,
    pub start: f64,
    pub end: f64,
    /// Trecho sugerido pela IA, antes de ajustes da pessoa
    pub ai_start: f64,
    pub ai_end: f64,
    pub title: String,
    pub subject: String,
    /// Quantas pessoas falam (estimado pela IA pela transcrição)
    pub people: u32,
    pub context: String,
    pub hook: String,
    pub conclusion: String,
    pub emotions: Vec<String>,
    /// Notas de 0 a 10 por critério
    pub scores: std::collections::BTreeMap<String, f64>,
    /// Nota final (0 a 100), calculada com os pesos da Skill. Não é previsão de viralização.
    pub score: u32,
    pub reason: String,
    pub problems: Vec<String>,
    pub text: String,
    /// Entre os melhores depois de diversificar os assuntos
    pub recommended: bool,
    /// "" (à espera), "approved" ou "rejected"
    pub decision: String,
    pub reject_reason: String,
}

/// Um efeito da composição do diretor de edição (tempo no vídeo original).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Beat {
    pub t: f64,
    /// "punch", "text" ou "ref"
    pub kind: String,
    /// Palavra (punch), texto (text) ou o que mostrar (ref)
    pub text: String,
    pub dur: f64,
    /// Imagem ou vídeo do insert "ref" (arquivo na pasta do projeto)
    pub image: String,
    /// "overlay" (por cima) ou "fullscreen" (tela cheia); vazio = por cima
    pub mode: String,
    /// De onde veio o insert, com autor e licença, para conferir antes de publicar
    pub credit: Option<crate::inserts::Credit>,
}

/// Um momento de uma lista do Top Momentos.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Moment {
    pub start: f64,
    pub end: f64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Project {
    pub id: String,
    pub title: String,
    pub source: String,
    pub created: u64,
    /// "queued", "running", "done", "error", "cancelled"
    pub status: String,
    pub stage: String,
    pub progress: f32,
    pub error: Option<String>,
    /// Mensagem técnica original do erro (mostrada em "Detalhes técnicos")
    pub error_detail: Option<String>,
    /// Aviso que não impede o resultado (ex.: menos clipes que o pedido)
    pub notice: Option<String>,
    pub duration: f64,
    pub language: String,
    /// Estrutura de edição escolhida ao criar o projeto
    pub structure: String,
    /// IA que escolheu os trechos (nome para mostrar)
    pub ai_model: String,
    pub clips: Vec<Clip>,
    /// Canal dono do projeto ("" = corte rápido, fora de canais)
    pub channel: String,
    /// Skills usadas, com a versão ("selecao v2")
    pub skills: Vec<String>,
    pub candidates: Vec<Candidate>,
}

/// Andamento de um trabalho que não é um projeto (estudo de referência, Blueprint...).
#[derive(Debug, Clone, Serialize, Default)]
pub struct Task {
    pub id: String,
    pub channel: String,
    pub label: String,
    pub stage: String,
    pub progress: f32,
    /// "queued", "running", "done", "error", "cancelled"
    pub status: String,
    pub error: Option<String>,
    pub updated: u64,
}

#[derive(Debug, Clone)]
pub enum Job {
    /// Processa o projeto inteiro (reaproveita download/transcrição existentes).
    Full(String),
    /// Re-renderiza um clipe.
    Clip(String, u32),
    /// Produz os cortes aprovados de um projeto de canal.
    Produce(String),
    /// Estuda uma referência de um canal (canal, referência).
    Study(String, String),
    /// Junta as referências nos Blueprints e gera as Skills para revisão.
    Molde(String),
}

pub struct Inner {
    pub projects: Mutex<HashMap<String, Project>>,
    pub config: RwLock<Config>,
    pub queue: mpsc::UnboundedSender<Job>,
    pub cancels: Mutex<HashMap<String, CancellationToken>>,
    pub downloads: Mutex<HashMap<String, DownloadState>>,
    pub shutdown: tokio::sync::Notify,
    pub tasks: Mutex<HashMap<String, Task>>,
    /// Conversas do agente que estão respondendo agora
    pub agent_busy: Mutex<std::collections::HashSet<String>>,
}

/// Pasta de cada projeto. Os de canal ficam dentro do canal.
static DIRS: RwLock<Option<HashMap<String, PathBuf>>> = RwLock::new(None);

#[derive(Clone)]
pub struct App(pub Arc<Inner>);

impl std::ops::Deref for App {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl App {
    pub fn new(queue: mpsc::UnboundedSender<Job>) -> Self {
        let mut projects = HashMap::new();
        let mut roots = vec![paths::projects_dir()];
        roots.extend(
            crate::channels::list()
                .iter()
                .map(|c| crate::channels::root().join(&c.id).join("projects")),
        );
        for e in roots
            .iter()
            .flat_map(|r| std::fs::read_dir(r).into_iter().flatten().flatten())
        {
            let p = e.path().join("project.json");
            if let Some(mut pr) = std::fs::read_to_string(&p)
                .ok()
                .and_then(|s| serde_json::from_str::<Project>(&s).ok())
            {
                // Trabalhos interrompidos ao fechar o app
                if pr.status == "running" || pr.status == "queued" {
                    pr.status = "error".into();
                    pr.error = Some(
                        "Interrompido (o aplicativo foi fechado). Clique em \"Tentar de novo\"."
                            .into(),
                    );
                }
                for c in pr.clips.iter_mut() {
                    if c.status == "rendering" || c.status == "pending" {
                        c.status =
                            if std::path::Path::new(&e.path().join(format!("{}.mp4", c.name)))
                                .is_file()
                            {
                                "done".into()
                            } else {
                                "error".into()
                            };
                    }
                }
                Self::register_dir(&pr.id, e.path());
                projects.insert(pr.id.clone(), pr);
            }
        }
        // Estudos interrompidos ao fechar o app podem ser refeitos com um clique
        for c in crate::channels::list() {
            for mut r in crate::channels::references(&c.id) {
                if r.status == "running" || r.status == "queued" {
                    r.status = "error".into();
                    r.error = Some("Interrompido. Clique em \"Estudar de novo\".".into());
                    let _ = crate::channels::save_reference(&c.id, &r);
                }
            }
        }
        App(Arc::new(Inner {
            projects: Mutex::new(projects),
            config: RwLock::new(Config::load()),
            queue,
            cancels: Mutex::new(HashMap::new()),
            downloads: Mutex::new(HashMap::new()),
            shutdown: tokio::sync::Notify::new(),
            tasks: Mutex::new(HashMap::new()),
            agent_busy: Mutex::new(Default::default()),
        }))
    }

    pub fn config(&self) -> Config {
        self.config.read().unwrap().clone()
    }

    pub fn register_dir(id: &str, dir: PathBuf) {
        DIRS.write()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(id.to_string(), dir);
    }

    pub fn project_dir(id: &str) -> PathBuf {
        DIRS.read()
            .unwrap()
            .as_ref()
            .and_then(|m| m.get(id).cloned())
            .unwrap_or_else(|| paths::projects_dir().join(id))
    }

    /// Cria ou atualiza o andamento de um trabalho.
    pub fn task(&self, id: &str, f: impl FnOnce(&mut Task)) {
        let mut m = self.tasks.lock().unwrap();
        let t = m.entry(id.to_string()).or_insert_with(|| Task {
            id: id.to_string(),
            ..Default::default()
        });
        f(t);
        t.updated = now();
    }

    pub fn get(&self, id: &str) -> Option<Project> {
        self.projects.lock().unwrap().get(id).cloned()
    }

    /// Altera um projeto; com `persist` grava o project.json.
    pub fn update(&self, id: &str, persist: bool, f: impl FnOnce(&mut Project)) {
        let snapshot = {
            let mut map = self.projects.lock().unwrap();
            let Some(p) = map.get_mut(id) else { return };
            f(p);
            persist.then(|| p.clone())
        };
        if let Some(p) = snapshot {
            Self::save(&p);
        }
    }

    pub fn save(p: &Project) {
        let dir = Self::project_dir(&p.id);
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(s) = serde_json::to_string_pretty(p) {
            let tmp = dir.join("project.json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(tmp, dir.join("project.json"));
            }
        }
    }

    pub fn insert(&self, p: Project) {
        Self::save(&p);
        self.projects.lock().unwrap().insert(p.id.clone(), p);
    }

    pub fn cancel_token(&self, id: &str) -> CancellationToken {
        self.cancels
            .lock()
            .unwrap()
            .entry(id.to_string())
            .or_default()
            .clone()
    }

    pub fn cancel(&self, id: &str) {
        if let Some(t) = self.cancels.lock().unwrap().remove(id) {
            t.cancel();
        }
    }

    pub fn enqueue(&self, job: Job) {
        let _ = self.queue.send(job);
    }
}

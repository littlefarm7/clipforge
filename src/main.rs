//! ClipForge — gera clipes curtos e virais a partir de vídeos longos, 100% local.

// No Windows o app roda sem janela de console (a interface é a página no navegador).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod accounts;
mod agent;
mod api;
mod captions;
mod channels;
mod config;
mod director;
mod edit;
mod face;
mod friendly;
mod hardware;
mod highlights;
mod inserts;
mod inspect;
mod intel;
mod learn;
mod llm;
mod models;
mod ops;
mod paths;
mod pipeline;
mod proc;
mod render;
mod reveng;
mod skills;
mod state;
mod structures;
mod transcribe;
mod yunet;

use axum::extract::{DefaultBodyLimit, Multipart, Path as AxPath, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use config::Config;
use serde::Deserialize;
use serde_json::{Value, json};
use state::{App, Job, Project, now};
use tokio::io::AsyncWriteExt;

pub static FONTS: &[(&str, &[u8])] = &[
    (
        "Anton-Regular.ttf",
        include_bytes!("../assets/fonts/Anton-Regular.ttf"),
    ),
    (
        "Poppins-Bold.ttf",
        include_bytes!("../assets/fonts/Poppins-Bold.ttf"),
    ),
    (
        "Poppins-ExtraBold.ttf",
        include_bytes!("../assets/fonts/Poppins-ExtraBold.ttf"),
    ),
    (
        "Poppins-ExtraBoldItalic.ttf",
        include_bytes!("../assets/fonts/Poppins-ExtraBoldItalic.ttf"),
    ),
    (
        "ArchivoBlack-Regular.ttf",
        include_bytes!("../assets/fonts/ArchivoBlack-Regular.ttf"),
    ),
    (
        "SpaceGrotesk.ttf",
        include_bytes!("../assets/fonts/SpaceGrotesk.ttf"),
    ),
    (
        "SpaceMono-Regular.ttf",
        include_bytes!("../assets/fonts/SpaceMono-Regular.ttf"),
    ),
    (
        "SpaceMono-Bold.ttf",
        include_bytes!("../assets/fonts/SpaceMono-Bold.ttf"),
    ),
];

/// Fontes só da interface (as de `FONTS` também vão para as legendas dos vídeos).
static UI_FONTS: &[(&str, &[u8])] = &[
    (
        "ChakraPetch-400.woff2",
        include_bytes!("../assets/fonts/ChakraPetch-400.woff2"),
    ),
    (
        "ChakraPetch-600.woff2",
        include_bytes!("../assets/fonts/ChakraPetch-600.woff2"),
    ),
    (
        "ChakraPetch-700.woff2",
        include_bytes!("../assets/fonts/ChakraPetch-700.woff2"),
    ),
];

static INDEX: &str = include_str!("../assets/index.html");

/// Um arquivo da interface. Em desenvolvimento, `CLIPFORGE_UI` lê da pasta sem recompilar.
fn ui_file(name: &'static str, kind: &'static str, text: &'static str) -> Response {
    let live = paths::env("UI").and_then(|d| std::fs::read_to_string(format!("{d}/{name}")).ok());
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-store"),
        ],
        live.unwrap_or_else(|| text.to_string()),
    )
        .into_response()
}

type ApiResult = Result<Json<Value>, ApiError>;

struct ApiError(anyhow::Error);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("{:#}", self.0)})),
        )
            .into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError(e.into())
    }
}

fn err(msg: &str) -> ApiError {
    ApiError(anyhow::anyhow!(msg.to_string()))
}

fn new_id() -> String {
    let u = uuid::Uuid::new_v4().simple().to_string();
    format!("{}-{}", now(), &u[..8])
}

// ---------- Projetos ----------

async fn api_state(State(app): State<App>) -> Json<Value> {
    let mut list: Vec<Project> = app.projects.lock().unwrap().values().cloned().collect();
    list.sort_by(|a, b| b.created.cmp(&a.created).then(b.id.cmp(&a.id)));
    let downloads = app.downloads.lock().unwrap().clone();
    // Nome do vídeo de origem: a revisão toca os trechos direto dele
    let sources: std::collections::HashMap<&str, String> = list
        .iter()
        .filter(|p| !p.candidates.is_empty())
        .filter_map(|p| {
            let f = pipeline::find_source(&App::project_dir(&p.id))?;
            Some((p.id.as_str(), f.file_name()?.to_string_lossy().into_owned()))
        })
        .collect();
    Json(json!({"projects": list, "sources": sources, "downloads": downloads}))
}

#[derive(Deserialize)]
struct NewProject {
    url: String,
    /// Estrutura de edição (vazio = a padrão dos ajustes)
    #[serde(default)]
    structure: String,
    /// Canal dono do projeto (vazio = corte rápido)
    #[serde(default)]
    channel: String,
}

/// Estrutura válida pedida pela interface, ou a padrão dos ajustes.
fn pick_structure(app: &App, s: &str) -> String {
    if structures::info(s).is_some() {
        s.to_string()
    } else {
        app.config().structure
    }
}

async fn api_new_project(State(app): State<App>, Json(req): Json<NewProject>) -> ApiResult {
    let url = req.url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(err("Cole um link válido (começando com https://)."));
    }
    let p = ops::prepare_project(
        &app,
        &req.channel,
        &url,
        &url,
        pick_structure(&app, &req.structure),
    )?;
    app.enqueue(Job::Full(p.id.clone()));
    Ok(Json(json!({"id": p.id})))
}

async fn api_upload(State(app): State<App>, mut mp: Multipart) -> ApiResult {
    let mut structure = String::new();
    let mut channel = String::new();
    while let Some(mut field) = mp.next_field().await? {
        if field.name() == Some("structure") {
            structure = field.text().await.unwrap_or_default();
            continue;
        }
        if field.name() == Some("channel") {
            channel = field.text().await.unwrap_or_default();
            continue;
        }
        if field.name() != Some("file") {
            continue;
        }
        let fname = field.file_name().unwrap_or("video.mp4").to_string();
        let title = std::path::Path::new(&fname)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or(fname.clone());
        let p = ops::prepare_project(
            &app,
            &channel,
            &title,
            &fname,
            pick_structure(&app, &structure),
        )?;
        if let Err(e) = api::save_upload(&mut field, &App::project_dir(&p.id), &fname).await {
            app.projects.lock().unwrap().remove(&p.id);
            let _ = tokio::fs::remove_dir_all(App::project_dir(&p.id)).await;
            return Err(e.into());
        }
        app.enqueue(Job::Full(p.id.clone()));
        return Ok(Json(json!({"id": p.id})));
    }
    Err(err("nenhum arquivo enviado"))
}

fn valid_id(id: &str) -> Result<(), ApiError> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(err("id inválido"));
    }
    Ok(())
}

async fn api_cancel(State(app): State<App>, AxPath(id): AxPath<String>) -> ApiResult {
    valid_id(&id)?;
    app.cancel(&id);
    app.update(&id, true, |p| {
        if p.status == "queued" || p.status == "running" {
            p.status = "cancelled".into();
            p.error = Some("Cancelado pelo usuário.".into());
        }
    });
    Ok(Json(json!({"ok": true})))
}

async fn api_retry(State(app): State<App>, AxPath(id): AxPath<String>) -> ApiResult {
    valid_id(&id)?;
    let p = app.get(&id).ok_or_else(|| err("projeto não encontrado"))?;
    if p.status == "running" || p.status == "queued" {
        return Err(err("o projeto já está em processamento"));
    }
    app.update(&id, true, |p| {
        p.status = "queued".into();
        p.stage = "Na fila".into();
        p.progress = 0.0;
        p.error = None;
    });
    app.enqueue(Job::Full(id));
    Ok(Json(json!({"ok": true})))
}

/// Apaga a transcrição para refazê-la com as configurações atuais.
async fn api_retranscribe(State(app): State<App>, AxPath(id): AxPath<String>) -> ApiResult {
    valid_id(&id)?;
    let _ = tokio::fs::remove_file(App::project_dir(&id).join("transcript.json")).await;
    api_retry(State(app), AxPath(id)).await
}

async fn api_delete(State(app): State<App>, AxPath(id): AxPath<String>) -> ApiResult {
    valid_id(&id)?;
    app.cancel(&id);
    app.projects.lock().unwrap().remove(&id);
    let dir = App::project_dir(&id);
    // Aguarda processos terminarem de liberar os arquivos
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let _ = tokio::fs::remove_dir_all(dir).await;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct ClipEdit {
    start: f64,
    end: f64,
    title: Option<String>,
    /// "auto", "speaker", "split", "center" ou "fit"
    framing: Option<String>,
    /// Estrutura de edição deste clipe
    structure: Option<String>,
    /// Texto de contexto do meme
    context: Option<String>,
    /// Efeitos que ficam, pelo tempo no vídeo original (ausente = todos)
    keep: Option<Vec<f64>>,
    /// Pede uma edição nova ao diretor
    #[serde(default)]
    replan: bool,
}

async fn api_clip_render(
    State(app): State<App>,
    AxPath((id, idx)): AxPath<(String, u32)>,
    Json(req): Json<ClipEdit>,
) -> ApiResult {
    valid_id(&id)?;
    ops::edit_clip(&app, &id, idx, |c| {
        c.start = req.start;
        c.end = req.end;
        if let Some(t) = &req.title {
            c.title = t.trim().to_string();
        }
        if let Some(f) = &req.framing
            && ["auto", "speaker", "split", "center", "fit"].contains(&f.as_str())
        {
            c.framing = f.clone();
        }
        if let Some(st) = &req.structure
            && structures::info(st).is_some()
        {
            c.structure = st.clone();
        }
        if let Some(ctx) = &req.context {
            c.context = ctx.trim().chars().take(200).collect();
        }
        if req.replan {
            c.beats.clear();
            c.planned_by.clear();
        }
        if let Some(keep) = &req.keep {
            c.beats
                .retain(|b| keep.iter().any(|k| (k - b.t).abs() < 0.01));
        }
    })?;
    Ok(Json(json!({"ok": true})))
}

// ---------- Estruturas e músicas ----------

async fn api_structures(State(app): State<App>) -> Json<Value> {
    let cfg = app.config();
    let list: Vec<Value> = structures::ALL
        .iter()
        .map(
            |i| json!({"info": i, "defaults": structures::defaults(i.id), "opts": cfg.style(i.id)}),
        )
        .collect();
    Json(json!({"structures": list}))
}

fn music_name(name: &str) -> Option<String> {
    let n = std::path::Path::new(name)
        .file_name()?
        .to_string_lossy()
        .into_owned();
    let ext = std::path::Path::new(&n)
        .extension()?
        .to_string_lossy()
        .to_lowercase();
    ["mp3", "m4a", "aac", "wav", "ogg", "opus", "flac"]
        .contains(&ext.as_str())
        .then_some(n)
}

async fn api_music_list() -> Json<Value> {
    let mut list: Vec<Value> = std::fs::read_dir(paths::music_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = music_name(&e.file_name().to_string_lossy())?;
            let size = e.metadata().ok()?.len();
            Some(json!({"name": name, "size": size}))
        })
        .collect();
    list.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Json(json!({"music": list}))
}

async fn api_music_upload(mut mp: Multipart) -> ApiResult {
    while let Some(mut field) = mp.next_field().await? {
        if field.name() != Some("file") {
            continue;
        }
        let fname = field.file_name().unwrap_or("").to_string();
        let name = music_name(&fname).ok_or_else(|| {
            err("Formato de música não suportado. Use MP3, M4A, WAV, OGG, OPUS ou FLAC.")
        })?;
        let dir = paths::music_dir();
        tokio::fs::create_dir_all(&dir).await?;
        let tmp = dir.join(format!(".{name}.upload"));
        let mut f = tokio::fs::File::create(&tmp).await?;
        while let Some(chunk) = field.chunk().await? {
            f.write_all(&chunk).await?;
        }
        f.flush().await?;
        drop(f);
        tokio::fs::rename(&tmp, dir.join(&name)).await?;
        return Ok(Json(json!({"name": name})));
    }
    Err(err("nenhum arquivo enviado"))
}

#[derive(Deserialize)]
struct MusicDelete {
    name: String,
}

async fn api_music_delete(Json(req): Json<MusicDelete>) -> ApiResult {
    let name = music_name(&req.name).ok_or_else(|| err("música inválida"))?;
    let _ = tokio::fs::remove_file(paths::music_dir().join(name)).await;
    Ok(Json(json!({"ok": true})))
}

async fn music_file(AxPath(name): AxPath<String>) -> Response {
    let Some(name) = music_name(&name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(paths::music_dir().join(&name)).await {
        Ok(bytes) => {
            let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
            let ct = match ext.as_str() {
                "mp3" => "audio/mpeg",
                "m4a" | "aac" => "audio/mp4",
                "wav" => "audio/wav",
                "ogg" | "opus" => "audio/ogg",
                "flac" => "audio/flac",
                _ => "application/octet-stream",
            };
            ([(header::CONTENT_TYPE, ct)], bytes).into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

// ---------- Configuração ----------

async fn api_get_config(State(app): State<App>) -> Json<Config> {
    Json(app.config())
}

async fn api_set_config(State(app): State<App>, Json(cfg): Json<Config>) -> ApiResult {
    cfg.save()?;
    paths::set_models_root(&cfg.models_dir);
    *app.config.write().unwrap() = cfg;
    Ok(Json(json!({"ok": true})))
}

async fn api_test_llm(Json(cfg): Json<Config>) -> ApiResult {
    let cancel = tokio_util::sync::CancellationToken::new();
    let llm = llm::Llm::from_config(&cfg, &cancel)
        .await?
        .ok_or_else(|| err("IA desativada (modo sem IA)"))?;
    let r = llm
        .chat(
            "Responda de forma curtíssima.",
            "Diga apenas: OK, estou funcionando.",
            false,
        )
        .await?;
    Ok(Json(json!({"reply": r})))
}

// ---------- Modelos ----------

async fn api_models(State(app): State<App>) -> Json<Value> {
    let mark = |kind: &str, cat: Vec<models::ModelInfo>| {
        let inst = models::installed(kind);
        let cat_files: Vec<&str> = cat.iter().map(|m| m.file).collect();
        let mut v: Vec<Value> = cat
            .iter()
            .map(|m| {
                let mut j = serde_json::to_value(m).unwrap();
                j["installed"] = json!(inst.iter().any(|(f, _)| f == m.file));
                j
            })
            .collect();
        for (f, size) in inst
            .iter()
            .filter(|(f, _)| !cat_files.contains(&f.as_str()))
        {
            v.push(json!({"id": f, "name": f, "file": f, "url": "", "size_mb": size / 1_000_000, "desc": "Modelo personalizado", "installed": true}));
        }
        v
    };
    let downloads = app.downloads.lock().unwrap().clone();
    Json(json!({
        "whisper": mark("whisper", models::whisper_catalog()),
        "llm": mark("llm", models::llm_catalog()),
        "downloads": downloads,
    }))
}

#[derive(Deserialize)]
struct DownloadReq {
    kind: String,
    id: Option<String>,
    url: Option<String>,
}

async fn api_model_download(State(app): State<App>, Json(req): Json<DownloadReq>) -> ApiResult {
    let kind = if req.kind == "whisper" {
        "whisper"
    } else {
        "llm"
    };
    let (url, file) = if let Some(id) = &req.id {
        let cat = if kind == "whisper" {
            models::whisper_catalog()
        } else {
            models::llm_catalog()
        };
        let m = cat
            .into_iter()
            .find(|m| m.id == id)
            .ok_or_else(|| err("modelo desconhecido"))?;
        (m.url.to_string(), m.file.to_string())
    } else {
        let url = req.url.clone().unwrap_or_default().trim().to_string();
        if !url.starts_with("https://") {
            return Err(err("informe um link https:// para o arquivo do modelo"));
        }
        let file = models::safe_file_name(&url)?;
        let ok_ext = if kind == "whisper" {
            file.ends_with(".bin")
        } else {
            file.ends_with(".gguf")
        };
        if !ok_ext {
            return Err(err(if kind == "whisper" {
                "o arquivo deve terminar em .bin"
            } else {
                "o arquivo deve terminar em .gguf"
            }));
        }
        (url, file)
    };
    models::start_download(&app, kind, url, file);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct DeleteModel {
    kind: String,
    file: String,
}

async fn api_model_delete(State(app): State<App>, Json(req): Json<DeleteModel>) -> ApiResult {
    let file = models::safe_file_name(&req.file)?;
    let kind = if req.kind == "whisper" {
        "whisper"
    } else {
        "llm"
    };
    tokio::fs::remove_file(models::dir_for(kind).join(&file)).await?;
    app.downloads
        .lock()
        .unwrap()
        .remove(&format!("{kind}/{file}"));
    Ok(Json(json!({"ok": true})))
}

// ---------- Sistema ----------

async fn tool_version(cmd: std::path::PathBuf, args: &[&str]) -> String {
    let mut c = proc::command(&cmd);
    c.args(args);
    match tokio::time::timeout(std::time::Duration::from_secs(20), proc::output(c)).await {
        Ok(Ok(out)) => String::from_utf8_lossy(&out)
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(80)
            .collect(),
        _ => "não encontrado".into(),
    }
}

async fn api_system() -> Json<Value> {
    let (ff, yt) = tokio::join!(
        tool_version(paths::ffmpeg(), &["-version"]),
        tool_version(paths::ytdlp(), &["--version"])
    );
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "ffmpeg": ff,
        "ytdlp": yt,
        "whisper": paths::whisper_cli().to_string_lossy(),
        "llama": paths::llama_server().to_string_lossy(),
        "avx2": paths::cpu_has_avx2(),
        "threads": Config::default().threads(),
        "data_dir": paths::data_dir().to_string_lossy(),
    }))
}

/// O computador, os níveis de qualidade e o que cada modelo pede.
async fn api_machine() -> Json<Value> {
    let m = tokio::task::spawn_blocking(hardware::machine)
        .await
        .unwrap_or_default();
    let have = models::installed("llm");
    let fits: std::collections::HashMap<&str, hardware::Fit> = models::llm_catalog()
        .iter()
        .map(|i| {
            let inst = have.iter().any(|(f, _)| f == i.file);
            (i.file, hardware::fit(&m, i, inst))
        })
        .collect();
    Json(json!({
        "ram_gb": m.ram_gb,
        "machine": m,
        "recommended": hardware::best_tier(&m),
        "tiers": models::tiers(),
        "fits": fits,
    }))
}

#[derive(Deserialize)]
struct SetupReq {
    /// "local", "online" ou "none"
    mode: String,
    tier: Option<String>,
    key: Option<String>,
}

/// Configura tudo de uma vez e começa a baixar o que faltar.
async fn api_setup(State(app): State<App>, Json(req): Json<SetupReq>) -> ApiResult {
    let mut cfg = app.config();
    let tiers = models::tiers();
    let rec = tokio::task::spawn_blocking(|| hardware::best_tier(&hardware::machine())).await?;
    let tier_id = req.tier.as_deref().unwrap_or(rec);
    let tier = tiers
        .iter()
        .find(|t| t.id == tier_id)
        .ok_or_else(|| err("nível de qualidade desconhecido"))?;
    let mut needed: Vec<(&str, &str)> = Vec::new();
    match req.mode.as_str() {
        "local" => {
            cfg.stt_provider = "local".into();
            cfg.whisper_model = tier.whisper_file.into();
            cfg.llm_provider = "local".into();
            cfg.llm_local_model = tier.llm_file.into();
            cfg.tier = tier.id.into();
            needed.push(("whisper", tier.whisper_file));
            needed.push(("llm", tier.llm_file));
            // Com o Gemma, a visão vem junto: é ela que estuda as legendas e os inserts
            if let Some(v) = models::vision_file(tier.llm_file) {
                needed.push(("llm", v.file));
            }
        }
        "online" => {
            let key = req.key.unwrap_or_default().trim().to_string();
            if key.len() < 10 {
                return Err(err("Cole a chave completa da Groq."));
            }
            cfg.stt_provider = "api".into();
            cfg.stt_api_base = "https://api.groq.com/openai/v1".into();
            cfg.stt_api_model = "whisper-large-v3-turbo".into();
            cfg.stt_api_key = key.clone();
            cfg.llm_provider = "api".into();
            cfg.llm_api_base = "https://api.groq.com/openai/v1".into();
            cfg.llm_api_model = "llama-3.3-70b-versatile".into();
            cfg.llm_api_key = key;
        }
        "opencode" => {
            // IA grátis na nuvem (Pollinations, sem chave); transcrição no computador
            cfg.stt_provider = "local".into();
            cfg.whisper_model = tier.whisper_file.into();
            cfg.llm_provider = "opencode".into();
            cfg.tier = tier.id.into();
            needed.push(("whisper", tier.whisper_file));
        }
        // Assinaturas e Ollama: a IA dos cortes muda, a transcrição fica no computador
        "claude" | "opencode-go" | "ollama" => {
            cfg.stt_provider = "local".into();
            if cfg.whisper_model.is_empty() {
                cfg.whisper_model = tier.whisper_file.into();
            }
            cfg.llm_provider = req.mode.clone();
        }
        "none" => {
            cfg.stt_provider = "local".into();
            cfg.whisper_model = tier.whisper_file.into();
            cfg.llm_provider = "none".into();
            cfg.tier = tier.id.into();
            needed.push(("whisper", tier.whisper_file));
        }
        _ => return Err(err("modo desconhecido")),
    }
    cfg.save()?;
    *app.config.write().unwrap() = cfg;
    for (kind, file) in needed {
        if !models::dir_for(kind).join(file).is_file()
            && let Some(m) = models::by_file(kind, file)
        {
            models::start_download(&app, kind, m.url.to_string(), m.file.to_string());
        }
    }
    Ok(Json(json!({"ok": true, "tier": tier.id})))
}

async fn api_ytdlp_update() -> ApiResult {
    let out = pipeline::update_ytdlp().await?;
    Ok(Json(json!({ "output": out })))
}

/// Vídeos e imagens de um projeto (aceita pedir só um pedaço, para avançar no vídeo).
async fn project_file(
    AxPath((id, path)): AxPath<(String, String)>,
    req: axum::extract::Request,
) -> Response {
    let rel = std::path::Path::new(&path);
    let safe = valid_id(&id).is_ok()
        && rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !safe {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tower_http::services::ServeFile::new(App::project_dir(&id).join(rel))
        .try_call(req)
        .await
    {
        Ok(r) => r.into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn api_open_folder(AxPath(id): AxPath<String>) -> ApiResult {
    valid_id(&id)?;
    open_external(App::project_dir(&id).as_os_str());
    Ok(Json(json!({"ok": true})))
}

async fn api_shutdown(State(app): State<App>) -> Json<Value> {
    app.shutdown.notify_one();
    Json(json!({"ok": true}))
}

/// Fontes embutidas, usadas pela interface (títulos e prévia das legendas).
async fn font(AxPath(name): AxPath<String>) -> Response {
    match FONTS.iter().chain(UI_FONTS).find(|(n, _)| *n == name) {
        Some((_, bytes)) => (
            [
                (header::CONTENT_TYPE, "font/ttf"),
                (header::CACHE_CONTROL, "max-age=86400"),
            ],
            *bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn index() -> Response {
    ui_file("index.html", "text/html; charset=utf-8", INDEX)
}

/// Abre um link ou pasta com o programa padrão do sistema.
fn open_external(target: &std::ffi::OsStr) {
    #[cfg(target_os = "windows")]
    let mut c = {
        let mut c = std::process::Command::new("explorer");
        c.arg(target);
        c
    };
    #[cfg(target_os = "macos")]
    let mut c = {
        let mut c = std::process::Command::new("open");
        c.arg(target);
        c
    };
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut c = {
        let mut c = std::process::Command::new("xdg-open");
        // Remove variáveis do AppImage que podem atrapalhar o navegador
        c.arg(target)
            .env_remove("LD_LIBRARY_PATH")
            .env_remove("APPIMAGE")
            .env_remove("APPDIR");
        c
    };
    let _ = c
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

fn open_browser(url: &str) {
    if paths::env("NO_BROWSER").is_some() {
        return;
    }
    open_external(std::ffi::OsStr::new(url));
}

async fn existing_instance() -> Option<u16> {
    let port: u16 = std::fs::read_to_string(paths::data_dir().join("port"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let c = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .ok()?;
    let r = c
        .get(format!("http://127.0.0.1:{port}/api/ping"))
        .send()
        .await
        .ok()?;
    (r.text().await.ok()? == "clipforge").then_some(port)
}

/// Diagnóstico: `clipforge --diagnostico-enquadramento VIDEO INICIO DURACAO [modo]`
/// mostra, em JSON, o enquadramento escolhido e o alvo da câmera a cada 0,1 s.
async fn framing_diagnostics(args: &[String]) -> anyhow::Result<()> {
    let video = std::path::PathBuf::from(&args[0]);
    let start: f64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let dur: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30.0);
    let choice = args.get(3).map(String::as_str).unwrap_or("auto");
    let info = proc::probe(&video).await?;
    let mut a = face::analyze_opts(&video, start, dur, info.width, info.height, true).await?;
    edit::merge_tracks(&mut a);
    let crop_frac = (info.height as f64 * 9.0 / 16.0) / info.width.max(1) as f64;
    let p = face::plan(&a, crop_frac, choice);
    println!(
        "{}",
        json!({
            "desc": p.desc,
            "layout": format!("{:?}", p.layout),
            "tracks": a.tracks,
            "hard_cuts": p.hard_cuts,
            "split_parts": p.split_parts,
            "speakers": p.speakers.iter().map(|s| s.map(|t| t.to_string()).unwrap_or("-".into())).collect::<Vec<String>>(),
            "targets": p.targets.iter().map(|x| (x * 1000.0).round() / 1000.0).collect::<Vec<_>>(),
            "frames": a.frames.iter().map(|f| json!({
                "voice": (f.voice * 1000.0).round() / 1000.0,
                "cut": f.cut,
                "faces": f.faces.iter().map(|s| json!([s.track, (s.cx * 1000.0).round() / 1000.0, (s.mouth * 100.0).round() / 100.0])).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    );
    Ok(())
}

/// Teste: `--estrutura VIDEO TRANSCRICAO.json ESTRUTURA INICIO FIM PASTA [MOMENTOS.json]`
/// monta um clipe numa estrutura sem passar pela interface.
async fn structure_cli(args: &[String]) -> anyhow::Result<()> {
    let video = std::path::PathBuf::from(&args[0]);
    let transcript: transcribe::Transcript = serde_json::from_slice(&std::fs::read(&args[1])?)?;
    let structure = args[2].clone();
    let start: f64 = args[3].parse()?;
    let end: f64 = args[4].parse()?;
    let work = std::path::PathBuf::from(&args[5]);
    std::fs::create_dir_all(&work)?;
    paths::init();
    let mut clip = state::Clip {
        name: "teste".into(),
        start,
        end,
        title: "Ninguém esperava essa resposta".into(),
        context: "Minha mãe: você tem que andar com amigos que te apoiam\nMeus amigos:".into(),
        ..Default::default()
    };
    if let Some(m) = args.get(6) {
        clip.items = serde_json::from_slice(&std::fs::read(m)?)?;
    }
    let cfg = Config::load();
    let info = proc::probe(&video).await?;
    if cfg.director && structure != "classic" {
        let token = tokio_util::sync::CancellationToken::new();
        let llm = match cfg.llm_provider.as_str() {
            "none" => None,
            _ => llm::Llm::from_config(&cfg, &token).await.ok().flatten(),
        };
        let t0 = std::time::Instant::now();
        let (mut beats, _) =
            director::compose(llm.as_ref(), &transcript, start, end, None, None).await;
        director::fetch_inserts(
            &mut beats,
            llm.as_ref(),
            &cfg,
            &transcript,
            None,
            &work,
            "teste",
        )
        .await;
        eprintln!(
            "diretor ({:.0} s): {}",
            t0.elapsed().as_secs_f64(),
            serde_json::to_string(&beats)?
        );
        clip.beats = beats;
    }
    let job = render::RenderJob {
        cfg: &cfg,
        src: &video,
        info: &info,
        transcript: &transcript,
        work: &work,
        name: "teste",
        start,
        end,
        framing: "",
        structure: &structure,
        clip: &clip,
    };
    let t0 = std::time::Instant::now();
    let desc = render::render(job, &tokio_util::sync::CancellationToken::new(), |_| {}).await?;
    println!("{desc} ({:.1} s)", t0.elapsed().as_secs_f64());
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    paths::migrate_old_dirs()?;
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--estrutura") && args.len() >= 8 {
        return structure_cli(&args[2..]).await;
    }
    if args.get(1).map(String::as_str) == Some("--diagnostico-enquadramento") && args.len() >= 3 {
        return framing_diagnostics(&args[2..]).await;
    }
    // Diagnóstico: `--medir VIDEO [QUADRO.jpg...]` mostra as medidas da engenharia reversa
    if args.get(1).map(String::as_str) == Some("--medir") && args.len() >= 3 {
        println!("{}", reveng::diagnose(&args[2..]).await?);
        return Ok(());
    }
    paths::init();
    if let Some(port) = existing_instance().await {
        let url = format!("http://127.0.0.1:{port}/");
        println!("ClipForge já está aberto em {url}");
        open_browser(&url);
        return Ok(());
    }

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let app = App::new(tx);
    tokio::spawn(pipeline::worker(app.clone(), rx));
    // Mantém o baixador de vídeos em dia, sem a pessoa precisar fazer nada
    tokio::spawn(pipeline::auto_update_ytdlp());

    let router = Router::new()
        .route("/", get(index))
        .route(
            "/app.css",
            get(|| async { ui_file("app.css", "text/css", include_str!("../assets/app.css")) }),
        )
        .route(
            "/app.js",
            get(|| async {
                ui_file(
                    "app.js",
                    "text/javascript",
                    include_str!("../assets/app.js"),
                )
            }),
        )
        .route(
            "/studio.js",
            get(|| async {
                ui_file(
                    "studio.js",
                    "text/javascript",
                    include_str!("../assets/studio.js"),
                )
            }),
        )
        .route(
            "/logo.svg",
            get(|| async {
                ui_file(
                    "logo.svg",
                    "image/svg+xml",
                    include_str!("../assets/logo.svg"),
                )
            }),
        )
        .route("/api/ping", get(|| async { "clipforge" }))
        .route("/fonts/{name}", get(font))
        .route(
            "/api/version",
            get(|| async { Json(json!({"version": env!("CARGO_PKG_VERSION")})) }),
        )
        .route("/api/state", get(api_state))
        .route("/api/projects", post(api_new_project))
        .route("/api/upload", post(api_upload))
        .route("/api/projects/{id}/cancel", post(api_cancel))
        .route("/api/projects/{id}/retry", post(api_retry))
        .route("/api/projects/{id}/retranscribe", post(api_retranscribe))
        .route("/api/projects/{id}/delete", post(api_delete))
        .route("/api/projects/{id}/open", post(api_open_folder))
        .route(
            "/api/projects/{id}/clips/{idx}/render",
            post(api_clip_render),
        )
        .route("/api/config", get(api_get_config).post(api_set_config))
        .route("/api/structures", get(api_structures))
        .route("/api/music", get(api_music_list).post(api_music_upload))
        .route("/api/music/delete", post(api_music_delete))
        .route("/music/{name}", get(music_file))
        .route("/api/test-llm", post(api_test_llm))
        .route("/api/models", get(api_models))
        .route("/api/models/download", post(api_model_download))
        .route("/api/models/delete", post(api_model_delete))
        .route("/api/system", get(api_system))
        .route("/api/machine", get(api_machine))
        .route("/api/setup", post(api_setup))
        .route("/api/ytdlp-update", post(api_ytdlp_update))
        .route("/api/shutdown", post(api_shutdown))
        .merge(api::routes())
        .route("/files/{id}/{*path}", get(project_file))
        .layer(DefaultBodyLimit::disable())
        .layer(axum::middleware::from_fn(api::only_local))
        .with_state(app.clone());

    let port_env: Option<u16> = paths::env("PORT").and_then(|p| p.parse().ok());
    let mut listener = None;
    for port in port_env.into_iter().chain(7861..7900) {
        if let Ok(l) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            listener = Some(l);
            break;
        }
    }
    let listener =
        listener.ok_or_else(|| anyhow::anyhow!("nenhuma porta livre entre 7861 e 7899"))?;
    let port = listener.local_addr()?.port();
    let _ = std::fs::write(paths::data_dir().join("port"), port.to_string());
    let url = format!("http://127.0.0.1:{port}/");
    println!("ClipForge rodando em {url}  (feche pelo botão \"Sair\" na página ou com Ctrl+C)");
    open_browser(&url);

    let app2 = app.clone();
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = app2.shutdown.notified() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        })
        .await?;
    let _ = std::fs::remove_file(paths::data_dir().join("port"));
    // Cancela trabalhos em andamento (encerra ffmpeg/whisper/llama)
    for (_, t) in app.cancels.lock().unwrap().drain() {
        t.cancel();
    }
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    Ok(())
}

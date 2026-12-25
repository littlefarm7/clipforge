//! Rotas HTTP dos canais, Skills, revisão, agente, contas e ferramentas.

use crate::channels::{self, Identity};
use crate::state::{App, Job};
use crate::{ApiResult, accounts, agent, err, learn, models, ops, paths, proc, skills, valid_id};
use axum::extract::{Multipart, Path as AxPath, Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::io::AsyncWriteExt;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/home", get(home))
        .route("/api/channels", get(list).post(create))
        .route("/api/channels/{c}", get(channel).post(update))
        .route("/api/channels/{c}/archive", post(archive))
        .route("/api/channels/{c}/open", post(open))
        .route("/api/channels/{c}/references", post(add_ref))
        .route("/api/channels/{c}/references/upload", post(upload_ref))
        .route("/api/channels/{c}/references/{r}/study", post(study_ref))
        .route("/api/channels/{c}/references/{r}/delete", post(del_ref))
        .route("/api/channels/{c}/molde", post(molde))
        .route("/api/channels/{c}/propose", post(propose))
        .route("/api/skills", get(all_skills))
        .route("/api/skills/act", post(skill_act))
        .route("/api/projects/{id}/candidates/{i}", post(decide))
        .route("/api/projects/{id}/produce", post(produce))
        .route("/api/tasks/{id}/cancel", post(cancel_task))
        .route("/api/agent", get(agent_get).post(agent_post))
        .route("/api/accounts", get(accounts_get))
        .route("/api/accounts/claude/login", post(claude_login))
        .route("/api/accounts/go/login", post(go_login))
        .route("/api/accounts/go/logout", post(go_logout))
        .route("/api/accounts/ollama", get(ollama))
        .route("/api/tools", get(tools))
        .route("/api/tools/ytdlp", post(install_ytdlp))
        .route("/api/tools/models-dir", post(models_dir))
}

/// Só a própria página do app pode usar a API. Sem isto, um site aberto no navegador poderia
/// mandar pedidos para 127.0.0.1 (ou apontar um domínio dele para cá).
pub async fn only_local(req: Request, next: Next) -> Response {
    if !from_app(req.headers()) {
        return (StatusCode::FORBIDDEN, "acesso só pela página do ClipForge").into_response();
    }
    next.run(req).await
}

fn from_app(h: &axum::http::HeaderMap) -> bool {
    let local = |h: &str| {
        let name = h
            .rsplit_once(':')
            .filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit()))
            .map_or(h, |x| x.0);
        name == "127.0.0.1" || name == "localhost"
    };
    let get = |n: &str| h.get(n).map(|v| v.to_str().unwrap_or("?"));
    get("host").is_none_or(local)
        && get("origin").is_none_or(|o| o.strip_prefix("http://").is_some_and(local))
}

// ---------- Canais ----------

fn totals(app: &App, channel: Option<&str>) -> Value {
    let ps = app.projects.lock().unwrap();
    let clips: Vec<_> = ps
        .values()
        .filter(|p| channel.is_none_or(|c| p.channel == c))
        .flat_map(|p| p.clips.iter().map(move |c| (p, c)))
        .filter(|(_, c)| c.status == "done")
        .collect();
    let secs: f64 = clips
        .iter()
        .map(|(_, c)| {
            c.inspection
                .as_ref()
                .map(|i| i.duration)
                .filter(|d| *d > 0.0)
                .unwrap_or(c.end - c.start)
        })
        .sum();
    let checked = clips.iter().filter(|(_, c)| c.inspection.is_some()).count();
    let ok = clips
        .iter()
        .filter(|(_, c)| c.inspection.as_ref().is_some_and(|i| i.passed))
        .count();
    let when: Vec<u64> = clips
        .iter()
        .map(|(p, c)| {
            if c.finished > 0 {
                c.finished
            } else {
                p.created
            }
        })
        .collect();
    json!({"clips": clips.len(), "seconds": secs, "inspected": checked, "passed": ok, "when": when})
}

async fn home(State(app): State<App>) -> Json<Value> {
    let ch: Vec<Value> = channels::list()
        .into_iter()
        .filter(|c| !c.archived)
        .map(|c| {
            let refs = channels::references(&c.id).len();
            json!({"totals": totals(&app, Some(&c.id)), "refs": refs, "channel": c})
        })
        .collect();
    let mut tasks: Vec<_> = app.tasks.lock().unwrap().values().cloned().collect();
    tasks.sort_by_key(|t| std::cmp::Reverse(t.updated));
    Json(
        json!({"channels": ch, "totals": totals(&app, None), "tasks": tasks, "now": crate::state::now()}),
    )
}

async fn list() -> Json<Value> {
    Json(json!({"channels": channels::list()}))
}

#[derive(Deserialize)]
struct NewChannel {
    name: Option<String>,
    identity: Option<Identity>,
}

async fn create(Json(r): Json<NewChannel>) -> ApiResult {
    let c = channels::create(
        r.name.as_deref().unwrap_or(""),
        r.identity.unwrap_or_default(),
    )?;
    Ok(Json(json!({"channel": c})))
}

async fn channel(AxPath(c): AxPath<String>) -> ApiResult {
    let ch = channels::get(&c)?;
    Ok(Json(json!({
        "channel": ch,
        "references": channels::references(&c),
        "editorial": crate::reveng::latest(&c, "editorial"),
        "editing": crate::reveng::latest(&c, "editing"),
        "skills": skills::list(&c),
        "history": channels::history(&c, None, 60),
        "dir": channels::dir(&c)?.to_string_lossy(),
        "reasons": learn::REASONS,
    })))
}

async fn update(AxPath(c): AxPath<String>, Json(r): Json<NewChannel>) -> ApiResult {
    Ok(Json(
        json!({"channel": channels::update(&c, r.name.as_deref(), r.identity)?}),
    ))
}

#[derive(Deserialize)]
struct Archive {
    archived: bool,
}

async fn archive(AxPath(c): AxPath<String>, Json(r): Json<Archive>) -> ApiResult {
    let mut ch = channels::get(&c)?;
    ch.archived = r.archived;
    channels::save(&ch)?;
    Ok(Json(json!({"ok": true})))
}

async fn open(AxPath(c): AxPath<String>) -> ApiResult {
    crate::open_external(channels::dir(&c)?.as_os_str());
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Links {
    urls: Vec<String>,
}

async fn add_ref(
    State(app): State<App>,
    AxPath(c): AxPath<String>,
    Json(r): Json<Links>,
) -> ApiResult {
    let urls: Vec<&String> = r
        .urls
        .iter()
        .filter(|u| !u.trim().is_empty())
        .take(20)
        .collect();
    if urls.is_empty() || urls.iter().any(|u| !ops::is_link(u.trim())) {
        return Err(err(
            "Cole links válidos (começando com https://), um por linha.",
        ));
    }
    for u in &urls {
        ops::add_reference_link(&app, &c, u)?;
    }
    Ok(Json(json!({"added": urls.len()})))
}

async fn upload_ref(
    State(app): State<App>,
    AxPath(c): AxPath<String>,
    mut mp: Multipart,
) -> ApiResult {
    channels::dir(&c)?;
    let mut n = 0;
    while let Some(mut f) = mp.next_field().await? {
        if f.name() != Some("file") {
            continue;
        }
        let name = f.file_name().unwrap_or("video.mp4").to_string();
        let title = std::path::Path::new(&name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let r = channels::new_reference(&c, &title, &name)?;
        let dir = channels::ref_dir(&c, &r.id)?;
        save_upload(&mut f, &dir, &name).await?;
        ops::study(&app, &c, &r)?;
        n += 1;
    }
    if n == 0 {
        return Err(err("nenhum arquivo enviado"));
    }
    Ok(Json(json!({"added": n})))
}

/// Grava o vídeo enviado como `source.<ext>`.
pub async fn save_upload(
    f: &mut axum::extract::multipart::Field<'_>,
    dir: &std::path::Path,
    name: &str,
) -> anyhow::Result<()> {
    let ext = std::path::Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()) && e.len() <= 5)
        .unwrap_or_else(|| "mp4".into());
    tokio::fs::create_dir_all(dir).await?;
    let tmp = dir.join("source.upload");
    let mut out = tokio::fs::File::create(&tmp).await?;
    while let Some(b) = f.chunk().await? {
        out.write_all(&b).await?;
    }
    out.flush().await?;
    drop(out);
    tokio::fs::rename(&tmp, dir.join(format!("source.{ext}"))).await?;
    Ok(())
}

async fn study_ref(State(app): State<App>, AxPath((c, r)): AxPath<(String, String)>) -> ApiResult {
    ops::restudy(&app, &c, &r)?;
    Ok(Json(json!({"ok": true})))
}

async fn del_ref(State(app): State<App>, AxPath((c, r)): AxPath<(String, String)>) -> ApiResult {
    app.cancel(&crate::pipeline::task_key(&Job::Study(
        c.clone(),
        r.clone(),
    )));
    channels::delete_reference(&c, &r)?;
    Ok(Json(json!({"ok": true})))
}

async fn molde(State(app): State<App>, AxPath(c): AxPath<String>) -> ApiResult {
    ops::make_molde(&app, &c)?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Kind {
    kind: String,
}

async fn propose(AxPath(c): AxPath<String>, Json(r): Json<Kind>) -> ApiResult {
    let (s, why) = learn::propose(&c, &r.kind)?;
    Ok(Json(
        json!({"skill": s.id, "version": s.version, "changes": why}),
    ))
}

// ---------- Skills ----------

async fn all_skills() -> Json<Value> {
    let mut v = skills::list("");
    for c in channels::list().into_iter().filter(|c| !c.archived) {
        v.extend(
            skills::list(&c.id)
                .into_iter()
                .filter(|s| s["scope"] == "canal"),
        );
    }
    Json(json!({"skills": v}))
}

#[derive(Deserialize)]
struct SkillAct {
    #[serde(default)]
    channel: String,
    id: String,
    #[serde(default)]
    version: u32,
    /// "activate", "test", "promote" ou "save" (versão nova com os parâmetros enviados)
    act: String,
    params: Option<skills::Params>,
}

async fn skill_act(State(app): State<App>, Json(r): Json<SkillAct>) -> ApiResult {
    Ok(Json(match r.act.as_str() {
        "activate" => {
            skills::activate(&r.channel, &r.id, r.version)?;
            json!({"ok": true})
        }
        "test" => {
            let cancel = tokio_util::sync::CancellationToken::new();
            json!({"report": skills::test(&app.config(), &r.channel, &r.id, r.version, &cancel).await?})
        }
        "promote" => json!({"skill": skills::promote(&r.channel, &r.id)?}),
        "save" => {
            let mut s = skills::load(&r.channel, &r.id, r.version)?;
            let p = r.params.ok_or_else(|| err("faltam os parâmetros"))?;
            if std::mem::discriminant(&p) != std::mem::discriminant(&s.params) {
                return Err(err("o tipo da Skill não pode mudar"));
            }
            s.params = p;
            s.reason = format!("Editada por você a partir da v{}", r.version);
            json!({"skill": skills::add_version(&r.channel, s)?})
        }
        "use_global" => {
            // Usa uma Skill global no canal
            let s = skills::active("", &r.id)?;
            let mut c = channels::get(&r.channel)?;
            match s.params {
                skills::Params::Editorial(_) => c.editorial_skill = s.id,
                skills::Params::Editing(_) => c.editing_skill = s.id,
            }
            channels::save(&c)?;
            json!({"ok": true})
        }
        _ => return Err(err("ação desconhecida")),
    }))
}

// ---------- Revisão e produção ----------

async fn decide(
    State(app): State<App>,
    AxPath((id, i)): AxPath<(String, u32)>,
    Json(d): Json<ops::Decision>,
) -> ApiResult {
    valid_id(&id)?;
    Ok(Json(json!({"candidate": ops::decide(&app, &id, i, d)?})))
}

async fn produce(State(app): State<App>, AxPath(id): AxPath<String>) -> ApiResult {
    valid_id(&id)?;
    Ok(Json(json!({"approved": ops::produce(&app, &id)?})))
}

async fn cancel_task(State(app): State<App>, AxPath(id): AxPath<String>) -> ApiResult {
    app.cancel(&id);
    Ok(Json(json!({"ok": true})))
}

// ---------- Agente ----------

async fn agent_get(State(app): State<App>, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    let c = q.get("channel").cloned().unwrap_or_default();
    let busy = app.agent_busy.lock().unwrap().contains(&c);
    Ok(Json(json!({"chat": agent::chat(&c)?, "busy": busy})))
}

#[derive(Deserialize)]
struct AgentReq {
    #[serde(default)]
    channel: String,
    text: Option<String>,
    allow: Option<bool>,
    #[serde(default)]
    clear: bool,
    #[serde(default)]
    stop: bool,
}

async fn agent_post(State(app): State<App>, Json(r): Json<AgentReq>) -> ApiResult {
    if r.stop {
        app.cancel(&format!("agente-{}", r.channel));
    } else if r.clear {
        if app.agent_busy.lock().unwrap().contains(&r.channel) {
            return Err(err("espere o assistente terminar"));
        }
        agent::clear(&r.channel)?;
    } else if let Some(a) = r.allow {
        agent::start(&app, &r.channel, agent::Input::Allow(a))?;
    } else {
        let t = r
            .text
            .unwrap_or_default()
            .trim()
            .chars()
            .take(8000)
            .collect::<String>();
        if t.is_empty() {
            return Err(err("Escreva uma mensagem."));
        }
        agent::start(&app, &r.channel, agent::Input::Text(t))?;
    }
    Ok(Json(json!({"ok": true})))
}

// ---------- Contas ----------

async fn accounts_get(State(app): State<App>) -> Json<Value> {
    let cfg = app.config();
    let (installed, logged) = accounts::claude_status().await;
    let signed = accounts::go_signed_in() || !cfg.go_key.trim().is_empty();
    let (mut go_models, mut go_error) = (vec![], None);
    if signed {
        match accounts::go_models(&cfg.go_key).await {
            Ok(m) => go_models = m,
            Err(e) => go_error = Some(format!("{e:#}")),
        }
    }
    let login = match &*accounts::GO_LOGIN.lock().unwrap() {
        Some(Ok(l)) => json!(l),
        Some(Err(e)) => json!({"error": e}),
        None => Value::Null,
    };
    Json(json!({
        "claude": {"installed": installed, "logged": logged, "models": accounts::CLAUDE_MODELS},
        "go": {"logged": signed, "account": accounts::go_signed_in(), "models": go_models, "error": go_error, "login": login},
    }))
}

async fn claude_login() -> ApiResult {
    if !accounts::claude_status().await.1 {
        accounts::claude_sign_in().await?;
    }
    Ok(Json(json!({"ok": true})))
}

/// Começa o login e devolve logo; a página acompanha por /api/accounts.
async fn go_login() -> ApiResult {
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let r = accounts::go_sign_in(|l| {
            crate::open_browser(&l.url);
            *accounts::GO_LOGIN.lock().unwrap() = Some(Ok(l.clone()));
            let _ = tx.send(l);
        })
        .await;
        *accounts::GO_LOGIN.lock().unwrap() = r.err().map(|e| Err(format!("{e:#}")));
    });
    match rx.await {
        Ok(l) => Ok(Json(json!(l))),
        Err(_) => {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let e = accounts::GO_LOGIN
                .lock()
                .unwrap()
                .clone()
                .and_then(|r| r.err());
            Err(err(&e.unwrap_or_else(|| "o login não começou".into())))
        }
    }
}

async fn go_logout() -> ApiResult {
    accounts::go_sign_out().await;
    *accounts::GO_LOGIN.lock().unwrap() = None;
    Ok(Json(json!({"ok": true})))
}

async fn ollama(State(app): State<App>) -> ApiResult {
    let base = app.config().ollama_base;
    let v: Value = models::http_client()
        .get(format!("{}/api/tags", base.trim().trim_end_matches('/')))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .map_err(|_| err("O Ollama não respondeu. Abra o Ollama e confira o endereço."))?
        .json()
        .await?;
    let m: Vec<&str> = v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str())
        .collect();
    Ok(Json(json!({"models": m})))
}

// ---------- Ferramentas ----------

async fn version(p: std::path::PathBuf, arg: &str) -> Option<String> {
    let mut c = proc::command(&p);
    c.arg(arg);
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        c.stdin(std::process::Stdio::null()).output(),
    )
    .await
    .ok()?
    .ok()?;
    let t = String::from_utf8_lossy(if out.stdout.is_empty() {
        &out.stderr
    } else {
        &out.stdout
    })
    .into_owned();
    let line = t
        .lines()
        .find(|l| l.to_lowercase().contains("version") || l.starts_with("20"));
    Some(
        line.or(t.lines().next())
            .unwrap_or("instalado")
            .trim()
            .chars()
            .take(70)
            .collect(),
    )
}

async fn tools(State(app): State<App>) -> Json<Value> {
    let (ff, fp, yt, wh, ll, latest) = tokio::join!(
        version(paths::ffmpeg(), "-version"),
        version(paths::ffprobe(), "-version"),
        version(paths::ytdlp(), "--version"),
        version(paths::whisper_cli(), "--version"),
        version(paths::llama_server(), "--version"),
        latest_ytdlp(),
    );
    let row = |id: &str, name: &str, what: &str, v: Option<String>| json!({"id": id, "name": name, "what": what, "version": v, "status": if v.is_some() {"installed"} else {"missing"}});
    let mut yt_row = row("ytdlp", "yt-dlp", "Baixa vídeos por link", yt.clone());
    if let (Some(a), Some(b)) = (&yt, &latest)
        && a != b
    {
        yt_row["status"] = json!("update");
        yt_row["latest"] = json!(b);
    }
    let dl = app.downloads.lock().unwrap().clone();
    let mark = |kind: &str, m: models::ModelInfo| {
        let p = models::dir_for(kind).join(m.file);
        let size = p.metadata().map(|x| x.len()).ok();
        let d = dl.get(&format!("{kind}/{}", m.file));
        // Muito menor que o esperado = download interrompido ou arquivo estragado
        let broken = size.is_some_and(|s| s < m.size_mb as u64 * 1_000_000 * 85 / 100);
        let status = match (size, d) {
            (_, Some(d)) if !d.done => "downloading",
            (Some(_), _) if broken => "broken",
            (Some(_), _) => "installed",
            (None, Some(d)) if d.error.is_some() => "error",
            _ => "missing",
        };
        json!({"kind": kind, "id": m.id, "name": m.name, "file": m.file, "what": m.desc, "size_mb": m.size_mb, "status": status,
            "progress": d.filter(|d| !d.done && d.total > 0).map(|d| d.downloaded as f64 / d.total as f64),
            "error": d.and_then(|d| d.error.clone())})
    };
    let mut ms: Vec<Value> = models::whisper_catalog()
        .into_iter()
        .map(|m| mark("whisper", m))
        .collect();
    ms.extend(models::llm_catalog().into_iter().map(|m| mark("llm", m)));
    ms.extend(models::vision_catalog().into_iter().map(|m| mark("llm", m)));
    Json(json!({
        "tools": [
            row("ffmpeg", "FFmpeg", "Corta, edita e exporta", ff),
            row("ffprobe", "FFprobe", "Lê as informações dos vídeos", fp),
            yt_row,
            row("whisper", "whisper.cpp", "Transcreve a fala", wh),
            row("llama", "llama.cpp", "Roda a IA no computador", ll),
            json!({"id": "yunet", "name": "YuNet", "what": "Encontra os rostos", "status": "installed", "version": "embutido no app"}),
        ],
        "models": ms,
        "models_dir": paths::models_root().to_string_lossy(),
        "data_dir": paths::data_dir().to_string_lossy(),
        "free_bytes": crate::hardware::free_space(&paths::models_root()),
    }))
}

/// Versão mais nova do yt-dlp, lida uma vez por hora.
async fn latest_ytdlp() -> Option<String> {
    static LAST: std::sync::Mutex<Option<(u64, Option<String>)>> = std::sync::Mutex::new(None);
    let now = crate::state::now();
    if let Some((t, v)) = &*LAST.lock().unwrap()
        && now - t < 3600
    {
        return v.clone();
    }
    let v = async {
        let r = models::http_client()
            .get("https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest")
            .timeout(std::time::Duration::from_secs(6))
            .send()
            .await
            .ok()?;
        r.json::<Value>().await.ok()?["tag_name"]
            .as_str()
            .map(String::from)
    }
    .await;
    *LAST.lock().unwrap() = Some((now, v.clone()));
    v
}

/// Instala o yt-dlp oficial na pasta do usuário, ou atualiza o que já existe.
async fn install_ytdlp() -> ApiResult {
    let dest = paths::user_bin_dir().join(paths::exe("yt-dlp"));
    if dest.is_file() {
        return Ok(Json(
            json!({"output": crate::pipeline::update_ytdlp().await?}),
        ));
    }
    let asset = if cfg!(windows) {
        "yt-dlp.exe"
    } else if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else {
        "yt-dlp_linux"
    };
    let url = format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{asset}");
    std::fs::create_dir_all(paths::user_bin_dir())?;
    models::download(&url, &dest, |_, _| {}).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(Json(json!({"output": "yt-dlp instalado"})))
}

#[derive(Deserialize)]
struct Dir {
    dir: String,
}

/// Escolhe onde ficam os modelos. Os que já existem não são movidos nem apagados.
async fn models_dir(State(app): State<App>, Json(r): Json<Dir>) -> ApiResult {
    let d = r.dir.trim();
    if !d.is_empty() {
        let p = std::path::Path::new(d);
        if !p.is_absolute() {
            return Err(err("Informe o caminho completo da pasta."));
        }
        std::fs::create_dir_all(p.join("whisper"))?;
        std::fs::create_dir_all(p.join("llm"))?;
        let t = p.join(".teste-clipforge");
        std::fs::write(&t, b"ok").map_err(|_| err("Não é possível gravar nesta pasta."))?;
        let _ = std::fs::remove_file(t);
    }
    let mut c = app.config();
    c.models_dir = d.into();
    c.save()?;
    paths::set_models_root(d);
    *app.config.write().unwrap() = c;
    Ok(Json(json!({"ok": true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_a_pagina_do_app_usa_a_api() {
        let ok = |host: &str, origin: Option<&str>| {
            let mut h = axum::http::HeaderMap::new();
            h.insert("host", host.parse().unwrap());
            if let Some(o) = origin {
                h.insert("origin", o.parse().unwrap());
            }
            from_app(&h)
        };
        assert!(ok("127.0.0.1:7861", None));
        assert!(ok("localhost:7861", Some("http://127.0.0.1:7861")));
        for o in ["https://site.com", "http://127.0.0.1.site.com", "null"] {
            assert!(!ok("127.0.0.1:7861", Some(o)), "{o}");
        }
        assert!(!ok("site.com:7861", None));
    }
}

//! Assinaturas do usuário: Claude (pelo Claude Code original) e OpenCode Go.
//!
//! - Claude: o login é feito no próprio Claude Code. Aqui só se executa o programa oficial
//!   (`claude auth login` e `claude -p`); a credencial nunca é lida, guardada nem repassada.
//! - OpenCode Go: fluxo de dispositivo do OAuth do Console do OpenCode. O ClipForge se
//!   identifica com o próprio nome, nunca vê a senha e guarda só o código de renovação.
//!
//! O fluxo do OpenCode Go foi adaptado do Vortex Studio (mesmo autor).

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;

// ---------- Claude ----------

/// Apelidos aceitos pelo Claude Code; sempre apontam para a versão atual.
pub const CLAUDE_MODELS: &[&str] = &["sonnet", "opus", "haiku", "fable"];

/// Onde o Claude Code foi instalado (PATH e pastas comuns, que apps abertos pelo menu
/// do sistema costumam não enxergar).
pub fn claude_program() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(h) = dirs::home_dir() {
        for d in [
            ".local/bin",
            ".claude/local",
            ".npm-global/bin",
            "AppData/Roaming/npm",
        ] {
            dirs.push(h.join(d));
        }
    }
    dirs.push("/usr/local/bin".into());
    dirs.push("/opt/homebrew/bin".into());
    if let Some(p) = crate::paths::env("CLAUDE") {
        return Some(p.into());
    }
    dirs.iter()
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

fn claude_command() -> Result<tokio::process::Command> {
    let p = claude_program()
        .context("O Claude Code não está instalado. Veja como instalar em Modelos de IA.")?;
    let mut c = crate::proc::command(p);
    // Variáveis do AppImage atrapalham programas de fora
    c.env_remove("LD_LIBRARY_PATH").kill_on_drop(true);
    Ok(c)
}

/// Instalado e com login? Não faz pedidos ao modelo.
pub async fn claude_status() -> (bool, bool) {
    let Ok(mut c) = claude_command() else {
        return (false, false);
    };
    c.args(["auth", "status", "--json"]).stdin(Stdio::null());
    let out = tokio::time::timeout(Duration::from_secs(30), c.output()).await;
    let logged = matches!(out, Ok(Ok(o)) if serde_json::from_slice::<Value>(&o.stdout)
        .is_ok_and(|v| v["loggedIn"] == true));
    (true, logged)
}

/// Abre o login do próprio Claude Code (página da Anthropic no navegador) e espera o fim.
pub async fn claude_sign_in() -> Result<()> {
    let mut c = claude_command()?;
    c.args(["auth", "login", "--claudeai"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = c.spawn().context("O Claude Code não abriu")?;
    if tokio::time::timeout(Duration::from_secs(900), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
        bail!("O login não foi concluído em 15 minutos. Tente de novo.");
    }
    if !claude_status().await.1 {
        bail!("O login não foi concluído. Tente de novo.");
    }
    Ok(())
}

fn claude_failure(text: &str) -> anyhow::Error {
    let t: String = text.trim().chars().take(400).collect();
    let low = t.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| low.contains(x));
    if has(&["not logged in", "/login", "oauth token", "invalid api key"]) {
        anyhow::anyhow!("O Claude Code está sem login. Clique em Entrar com a conta Claude.")
    } else if has(&["hit your", "usage limit", "limit reached", "rate limit"]) {
        anyhow::anyhow!("Sua assinatura do Claude atingiu um limite de uso: {t}")
    } else if has(&["prompt is too long"]) {
        crate::llm::ContextOverflow.into()
    } else {
        anyhow::anyhow!("Claude Code: {t}")
    }
}

/// Um pedido ao Claude pela assinatura, sem as ferramentas, regras e extensões do Claude Code.
pub async fn claude_ask(
    model: &str,
    system: &str,
    user: &str,
    images: &[Vec<u8>],
) -> Result<String> {
    let tmp = crate::paths::data_dir()
        .join("tmp")
        .join(uuid::Uuid::new_v4().simple().to_string());
    // Pasta vazia: nada do computador entra na conversa
    let cwd = tmp.join("vazia");
    tokio::fs::create_dir_all(&cwd).await?;
    let res = claude_ask_in(&tmp, &cwd, model, system, user, images).await;
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    res
}

async fn claude_ask_in(
    tmp: &std::path::Path,
    cwd: &std::path::Path,
    model: &str,
    system: &str,
    user: &str,
    images: &[Vec<u8>],
) -> Result<String> {
    // Em arquivo: no Windows, textos longos não passam bem como argumento
    let sys = tmp.join("instrucoes.txt");
    tokio::fs::write(&sys, system).await?;
    let mut content: Vec<Value> = images
        .iter()
        .map(|jpg| {
            json!({"type":"image","source":{"type":"base64","media_type":"image/jpeg",
                "data": base64::engine::general_purpose::STANDARD.encode(jpg)}})
        })
        .collect();
    content.push(json!({"type":"text","text":user}));
    let msg = json!({"type":"user","message":{"role":"user","content":content}});
    let mut c = claude_command()?;
    c.current_dir(cwd)
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--model",
            model,
            "--tools",
            "",
            "--setting-sources",
            "",
            "--disable-slash-commands",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--permission-mode",
            "dontAsk",
            "--system-prompt-file",
        ])
        .arg(&sys)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().context("O Claude Code não abriu")?;
    let mut stdin = child.stdin.take().context("sem entrada")?;
    let line = format!("{msg}\n");
    // Escreve em paralelo: imagens grandes não cabem no buffer do sistema de uma vez
    let writer = tokio::spawn(async move {
        let _ = stdin.write_all(line.as_bytes()).await;
        let _ = stdin.shutdown().await;
    });
    let mut errs = BufReader::new(child.stderr.take().context("sem saída")?).lines();
    let err_task = tokio::spawn(async move {
        let mut last = String::new();
        while let Ok(Some(l)) = errs.next_line().await {
            if !l.trim().is_empty() {
                last = l;
            }
        }
        last
    });
    let mut lines = BufReader::new(child.stdout.take().context("sem saída")?).lines();
    let read = async {
        while let Some(l) = lines.next_line().await? {
            let Ok(v) = serde_json::from_str::<Value>(&l) else {
                continue;
            };
            if v["type"] == "result" {
                let text = v["result"].as_str().unwrap_or("").to_string();
                if v["is_error"] == true {
                    return Err(claude_failure(&text));
                }
                return Ok(Some(text));
            }
        }
        Ok(None)
    };
    let out = tokio::time::timeout(Duration::from_secs(900), read)
        .await
        .context("O Claude demorou demais para responder")??;
    let _ = child.kill().await;
    writer.abort();
    match out {
        Some(t) => Ok(t),
        None => Err(claude_failure(
            &err_task
                .await
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "o programa fechou antes do fim".into()),
        )),
    }
}

// ---------- OpenCode Go ----------

const GO_SERVER: &str = "https://opencode.ai";
const CLIENT: &str = "clipforge";

fn go_server() -> String {
    crate::paths::env("OPENCODE_SERVER").unwrap_or_else(|| GO_SERVER.into())
}

/// Endereço do plano Go. O `/inference/openai` é outro: cobra por uso.
pub fn go_base() -> String {
    format!("{}/inference/go", go_server())
}

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    refresh: String,
    workspace: Option<String>,
}

/// O que a pessoa confirma no navegador.
#[derive(Debug, Clone, Serialize)]
pub struct LoginRequest {
    pub url: String,
    pub code: String,
}

/// Acesso de curta duração, só na memória. A trava impede duas renovações ao mesmo tempo
/// (cada código de renovação só vale uma vez).
static ACCESS: Mutex<Option<(String, Instant)>> = Mutex::const_new(None);
/// Situação do login em andamento, para a interface.
pub static GO_LOGIN: std::sync::Mutex<Option<Result<LoginRequest, String>>> =
    std::sync::Mutex::new(None);

fn login_file() -> PathBuf {
    crate::paths::data_dir().join("opencode-login.json")
}

fn load() -> Option<Saved> {
    serde_json::from_slice(&std::fs::read(login_file()).ok()?).ok()
}

/// Grava com permissão só para o dono do computador.
fn store(s: &Saved) -> Result<()> {
    let p = login_file();
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    use std::io::Write;
    o.open(p)?.write_all(&serde_json::to_vec(s)?)?;
    Ok(())
}

pub fn go_signed_in() -> bool {
    load().is_some()
}

async fn post(path: &str, mut body: Value) -> Result<Value> {
    body["client_id"] = CLIENT.into();
    let r = reqwest::Client::builder()
        .user_agent(concat!("clipforge/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        // Um redirecionamento levaria o código para outro endereço
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .post(format!("{}/console/auth/{path}", go_server()))
        .json(&body)
        .send()
        .await
        .context("Não foi possível conectar ao OpenCode. Verifique a internet.")?;
    let st = r.status();
    let v: Value = r.json().await.unwrap_or_default();
    if st.is_success() || v["error"].is_string() {
        Ok(v)
    } else {
        bail!("O OpenCode não concluiu o login (erro {st}).")
    }
}

async fn keep(token: &Value, workspace: Option<String>) -> Result<String> {
    let (Some(a), Some(r)) = (
        token["access_token"].as_str().filter(|t| !t.is_empty()),
        token["refresh_token"].as_str().filter(|t| !t.is_empty()),
    ) else {
        bail!("O OpenCode devolveu um login incompleto.");
    };
    store(&Saved {
        refresh: r.into(),
        workspace: token["org_id"].as_str().map(String::from).or(workspace),
    })?;
    let life = token["expires_in"].as_u64().unwrap_or(300);
    // Renova antes de vencer, para não falhar no meio de um pedido
    *ACCESS.lock().await = Some((
        a.into(),
        Instant::now() + Duration::from_secs(life - (life / 2).min(300)),
    ));
    Ok(a.into())
}

/// Pede o login, entrega o endereço e o código a `show` e espera a confirmação no navegador.
pub async fn go_sign_in(show: impl FnOnce(LoginRequest)) -> Result<()> {
    let d = post("device/code", json!({"supports_org_scope": true})).await?;
    let txt = |k: &str| d[k].as_str().unwrap_or_default().to_string();
    let (secret, code) = (txt("device_code"), txt("user_code"));
    let link = d["verification_uri_complete"]
        .as_str()
        .or(d["verification_uri"].as_str())
        .unwrap_or_default();
    // A pessoa vai confirmar um acesso nesta página: ela tem de ser do OpenCode
    let url = reqwest::Url::parse(&go_server())
        .and_then(|b| Ok((b.join(link)?, b)))
        .ok()
        .filter(|(u, b)| u.origin() == b.origin())
        .map(|(u, _)| u.to_string())
        .context("O OpenCode respondeu de um jeito inesperado.")?;
    if secret.is_empty() || code.is_empty() {
        bail!("O OpenCode respondeu de um jeito inesperado.");
    }
    show(LoginRequest { url, code });
    let limit = Instant::now() + Duration::from_secs(d["expires_in"].as_u64().unwrap_or(600));
    let mut pause = Duration::from_secs(d["interval"].as_u64().unwrap_or(5));
    while Instant::now() < limit {
        tokio::time::sleep(pause).await;
        let t = post(
            "device/token",
            json!({"grant_type":"urn:ietf:params:oauth:grant-type:device_code","device_code":secret}),
        )
        .await?;
        match t["error"].as_str() {
            None => {
                keep(&t, None).await?;
                return Ok(());
            }
            Some("authorization_pending") => {}
            Some("slow_down") => pause += Duration::from_secs(5),
            Some("access_denied") => bail!("O acesso foi negado no navegador."),
            Some("expired_token") => break,
            Some(o) => bail!("O OpenCode não concluiu o login: {o}."),
        }
    }
    bail!("O código venceu antes da confirmação. Tente entrar de novo.")
}

pub async fn go_sign_out() {
    if let Some(s) = load() {
        // Sem internet, o login ainda é apagado deste computador
        let _ = post(
            "oauth/revoke",
            json!({"token": s.refresh, "token_type_hint": "refresh_token"}),
        )
        .await;
    }
    let _ = std::fs::remove_file(login_file());
    *ACCESS.lock().await = None;
}

/// Acesso para um pedido: a chave do Console, se houver, ou o login (renovado se preciso).
pub async fn go_token(key: &str) -> Result<String> {
    if !key.trim().is_empty() {
        return Ok(key.trim().into());
    }
    static RENEW: Mutex<()> = Mutex::const_new(());
    let _one = RENEW.lock().await;
    if let Some((t, until)) = &*ACCESS.lock().await
        && Instant::now() < *until
    {
        return Ok(t.clone());
    }
    let s = load().context("Entre na sua conta do OpenCode em Modelos de IA.")?;
    let t = post(
        "device/token",
        json!({"grant_type":"refresh_token","refresh_token":s.refresh}),
    )
    .await?;
    match t["error"].as_str() {
        None => keep(&t, s.workspace).await,
        Some("invalid_grant") => {
            let _ = std::fs::remove_file(login_file());
            bail!("O login do OpenCode venceu. Entre de novo em Modelos de IA.")
        }
        Some(o) => bail!("O OpenCode não renovou o acesso: {o}."),
    }
}

/// Modelos de conversa do plano Go. Os gratuitos (`-free`) só funcionam dentro do OpenCode.
pub async fn go_models(key: &str) -> Result<Vec<String>> {
    let tok = go_token(key).await?;
    let r = crate::models::http_client()
        .get(format!("{}/v1/models", go_base()))
        .bearer_auth(tok)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .context("Não foi possível conectar ao OpenCode.")?;
    if !r.status().is_success() {
        bail!("O OpenCode recusou o acesso ({}).", r.status());
    }
    let v: Value = r.json().await?;
    let mut m: Vec<String> = v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["type"].as_str().is_none_or(|t| t == "chat"))
        .filter_map(|m| m["id"].as_str().map(String::from))
        .filter(|id| !id.ends_with("-free"))
        .collect();
    m.sort();
    Ok(m)
}

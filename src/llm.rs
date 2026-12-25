//! Cliente de chat compatível com OpenAI e servidor llama.cpp local.

use crate::config::Config;
use crate::paths;
use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde_json::json;
use std::time::Duration;
use tokio::process::Child;
use tokio_util::sync::CancellationToken;

/// O texto enviado não cabe no contexto do modelo (ou no limite de tokens do provedor).
#[derive(Debug)]
pub struct ContextOverflow;

/// Tokens reservados para a resposta do modelo local (lista de clipes em JSON).
/// Para APIs não há limite fixo: modelos que "pensam" antes de responder precisam de folga.
const LOCAL_RESPONSE_TOKENS: u32 = 2048;

/// Modelos que sempre "pensam" antes de responder (DeepSeek R1): o raciocínio vem antes do
/// JSON e precisa de bem mais espaço.
const THINKING_RESPONSE_TOKENS: u32 = 6144;

/// O modelo local sempre raciocina antes de responder (não dá para desligar).
pub fn always_thinks(file: &str) -> bool {
    file.to_lowercase().contains("deepseek-r1")
}

impl std::fmt::Display for ContextOverflow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("o trecho da transcrição é maior que o contexto do modelo de IA")
    }
}

impl std::error::Error for ContextOverflow {}

fn is_context_overflow(body: &str) -> bool {
    let b = body.to_lowercase();
    b.contains("exceed_context_size")
        || b.contains("context_length_exceeded")
        || b.contains("request too large")
        || b.contains("reduce the length")
        || (b.contains("context")
            && (b.contains("exceed") || b.contains("too long") || b.contains("maximum")))
}

/// Pollinations: IA grátis e aberta, sem conta e sem chave, feita para apps usarem.
pub const POLLINATIONS_BASE: &str = "https://text.pollinations.ai/openai";

fn pollinations_base() -> String {
    crate::paths::env("POLLINATIONS_BASE").unwrap_or_else(|| POLLINATIONS_BASE.to_string())
}

/// Modelos do Pollinations liberados sem chave (lidos na hora; esta é a reserva).
const POLLINATIONS_FREE: &[&str] = &["openai-fast"];

/// Um modelo de IA na nuvem: endereço, chave e nome do modelo.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    base: String,
    key: String,
    model: String,
    /// Nome mostrado no projeto ("Pollinations · openai-fast")
    label: String,
    /// Serviço sem chave com limite por minuto: espera um pouco antes de trocar
    patient: bool,
    /// Identificador da conversa (o plano Go do OpenCode exige)
    session: String,
}

/// Último modelo do OpenCode que respondeu (para mostrar no projeto).
pub static LAST_MODEL: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Modelos que bateram o limite recentemente: ficam de fora por um tempo (vale para o app todo).
static COOLDOWN: std::sync::Mutex<Vec<(String, std::time::Instant)>> =
    std::sync::Mutex::new(Vec::new());
const COOLDOWN_SECS: u64 = 15 * 60;

fn cooling(model: &str) -> bool {
    let mut c = COOLDOWN.lock().unwrap();
    c.retain(|(_, t)| t.elapsed().as_secs() < COOLDOWN_SECS);
    c.iter().any(|(m, _)| m == model)
}

fn cool_down(model: &str) {
    let mut c = COOLDOWN.lock().unwrap();
    c.retain(|(m, _)| m != model);
    c.push((model.to_string(), std::time::Instant::now()));
}

/// A resposta indica limite de uso, cota ou modelo indisponível: vale tentar outro modelo.
fn should_switch(status: u16, body: &str) -> bool {
    let b = body.to_lowercase();
    status == 429
        || status == 402
        || status == 403
        || status == 404
        || status >= 500
        || b.contains("limit")
        || b.contains("quota")
        || b.contains("rate")
        || b.contains("not found")
        || b.contains("unavailable")
        || b.contains("overloaded")
}

/// Modelos grátis do Pollinations disponíveis sem chave agora.
async fn pollinations_models(client: &reqwest::Client) -> Vec<String> {
    let url = pollinations_base();
    let root = url.trim_end_matches("/openai");
    let mut out: Vec<String> = Vec::new();
    if let Ok(r) = client
        .get(format!("{root}/models"))
        .timeout(Duration::from_secs(15))
        .send()
        .await
        && let Ok(v) = r.json::<serde_json::Value>().await
        && let Some(list) = v.as_array().or_else(|| v["data"].as_array())
    {
        for m in list {
            let anon = m["tier"].as_str().is_none_or(|t| t == "anonymous");
            let text = m["output_modalities"]
                .as_array()
                .is_none_or(|o| o.iter().any(|x| x == "text"));
            if let Some(name) = m["name"].as_str().or_else(|| m["id"].as_str())
                && anon
                && text
            {
                out.push(name.to_string());
            }
        }
    }
    if out.is_empty() {
        out = POLLINATIONS_FREE.iter().map(|s| s.to_string()).collect();
    }
    out
}

/// Modelos grátis na nuvem que aceitam qualquer aplicativo sem chave. Os do OpenCode não
/// entram: o serviço só os libera dentro do próprio OpenCode.
async fn free_chain(client: &reqwest::Client) -> Vec<Route> {
    pollinations_models(client)
        .await
        .into_iter()
        .map(|m| Route {
            base: pollinations_base(),
            key: String::new(),
            label: format!("Pollinations · {m}"),
            model: m,
            patient: true,
            session: String::new(),
        })
        .collect()
}

pub struct Llm {
    base: String,
    key: String,
    model: String,
    /// Modelos grátis para trocar sozinho quando um bate o limite
    chain: Vec<Route>,
    /// Modelo da lista que está sendo usado agora
    current: std::sync::Mutex<usize>,
    /// IA local de reserva, ligada só se todos os modelos online acabarem
    fallback: tokio::sync::Mutex<Option<Box<Llm>>>,
    /// Ajustes (para ligar a IA local de reserva)
    cfg: Option<Config>,
    client: reqwest::Client,
    /// Claude pela assinatura: modelo pedido ao Claude Code
    claude: Option<String>,
    /// OpenCode Go: chave do Console (vazia = login na conta)
    go_key: Option<String>,
    /// O modelo enxerga imagens
    pub vision: bool,
    /// Mantém o llama-server vivo enquanto o cliente existir.
    _server: Option<Child>,
    pub is_local: bool,
    /// Tokens reservados para a resposta do modelo local
    resp_tokens: u32,
    /// Tamanho real do contexto do modelo local (tokens)
    pub ctx: u32,
    /// Endereço raiz do llama-server local (para /tokenize)
    root: Option<String>,
}

impl Llm {
    /// Cliente para um servidor compatível com OpenAI.
    fn http(base: &str, key: &str, model: &str, cfg: &Config) -> Llm {
        Llm {
            base: base.trim().trim_end_matches('/').to_string(),
            key: key.trim().to_string(),
            model: model.trim().to_string(),
            chain: vec![],
            current: Default::default(),
            fallback: Default::default(),
            cfg: Some(cfg.clone()),
            client: crate::models::http_client(),
            claude: None,
            go_key: None,
            vision: true,
            _server: None,
            is_local: false,
            resp_tokens: LOCAL_RESPONSE_TOKENS,
            ctx: 0,
            root: None,
        }
    }

    /// Model Router: abre a IA escolhida pela pessoa. As Skills e o agente usam só esta
    /// função, por isso funcionam com qualquer provedor.
    pub async fn from_config(cfg: &Config, cancel: &CancellationToken) -> Result<Option<Llm>> {
        Ok(Some(match cfg.llm_provider.as_str() {
            "api" => {
                if cfg.llm_api_base.trim().is_empty() || cfg.llm_api_model.trim().is_empty() {
                    bail!("Configure o endereço e o modelo da API de IA.");
                }
                Self::http(&cfg.llm_api_base, &cfg.llm_api_key, &cfg.llm_api_model, cfg)
            }
            "ollama" => {
                if cfg.ollama_model.trim().is_empty() {
                    bail!("Escolha um modelo do Ollama em Modelos de IA.");
                }
                let base = format!("{}/v1", cfg.ollama_base.trim().trim_end_matches('/'));
                Self::http(&base, "", &cfg.ollama_model, cfg)
            }
            "claude" => Llm {
                claude: Some(cfg.claude_model.clone()),
                ..Self::http("", "", &cfg.claude_model, cfg)
            },
            "opencode-go" => {
                if cfg.go_model.trim().is_empty() {
                    bail!("Escolha um modelo do OpenCode Go em Modelos de IA.");
                }
                // Confere o acesso antes de começar
                crate::accounts::go_token(&cfg.go_key).await?;
                let base = format!("{}/openai/v1", crate::accounts::go_base());
                Llm {
                    go_key: Some(cfg.go_key.clone()),
                    ..Self::http(&base, "", &cfg.go_model, cfg)
                }
            }
            "opencode" => {
                let l = Self::http("", "", "", cfg);
                let chain = free_chain(&l.client).await;
                Llm {
                    chain,
                    vision: false,
                    ..l
                }
            }
            "local" => start_local(cfg, cancel).await?,
            _ => return Ok(None),
        }))
    }

    /// IA para ver quadros de vídeo: o provedor escolhido para imagens ou o principal. No
    /// computador, usa o modelo local que tem visão instalada.
    pub async fn for_vision(cfg: &Config, cancel: &CancellationToken) -> Result<Option<Llm>> {
        let mut c = cfg.clone();
        if !c.vision_provider.is_empty() {
            c.llm_provider = c.vision_provider.clone();
        }
        c.want_vision = true;
        if c.llm_provider == "local" || c.llm_provider == "opencode" {
            let Some(m) = crate::models::local_vision_model(&c.llm_local_model) else {
                return Ok(None);
            };
            c.llm_provider = "local".into();
            c.llm_local_model = m;
        }
        Self::from_config(&c, cancel).await
    }

    /// Quantos tokens de transcrição cabem em um pedido.
    pub fn input_budget(&self) -> usize {
        if self.is_local {
            // Reserva espaço para as instruções (~700 tokens) e para a resposta
            (self.ctx as usize)
                .saturating_sub(self.resp_tokens as usize + 700)
                .max(600)
        } else {
            // Planos gratuitos (ex.: Groq) limitam os tokens por minuto; blocos menores evitam recusas
            6000
        }
    }

    /// Maior pedido (instruções + transcrição) aceito pelo modelo local.
    pub fn prompt_limit(&self) -> usize {
        (self.ctx as usize).saturating_sub(self.resp_tokens as usize + 32)
    }

    /// Conta os tokens com o tokenizador do próprio modelo (só no modelo local).
    pub async fn count_tokens(&self, text: &str) -> Option<usize> {
        let root = self.root.as_ref()?;
        let r = self
            .client
            .post(format!("{root}/tokenize"))
            .json(&json!({ "content": text }))
            .timeout(Duration::from_secs(120))
            .send()
            .await
            .ok()?;
        let v: serde_json::Value = r.json().await.ok()?;
        Some(v["tokens"].as_array()?.len())
    }

    /// Quantos caracteres cabem, em média, em um token deste modelo para este texto.
    /// No modelo local é medido; nas APIs usa um valor conservador.
    pub async fn chars_per_token(&self, sample: &str) -> f64 {
        let chars = sample.chars().count();
        if chars > 200
            && let Some(n) = self.count_tokens(sample).await
            && n > 0
        {
            // 10% de margem de segurança
            return (chars as f64 / n as f64 * 0.9).clamp(0.8, 5.0);
        }
        2.5
    }

    pub async fn chat(&self, system: &str, user: &str, want_json: bool) -> Result<String> {
        self.ask(system, user, want_json, &[]).await
    }

    /// Pergunta à IA. Se o provedor falha ou bate o limite de uso, o mesmo pedido (com todo o
    /// contexto) vai para o próximo modelo e, por fim, para a IA do computador, quando houver.
    /// Cada pedido é completo, então nada se perde na troca.
    pub async fn ask(
        &self,
        system: &str,
        user: &str,
        want_json: bool,
        images: &[Vec<u8>],
    ) -> Result<String> {
        if self.chain.is_empty() {
            let res = if let Some(m) = &self.claude {
                crate::accounts::claude_ask(m, system, user, images).await
            } else {
                let r = Route {
                    base: self.base.clone(),
                    key: match &self.go_key {
                        Some(k) => crate::accounts::go_token(k).await?,
                        None => self.key.clone(),
                    },
                    model: self.model.clone(),
                    label: self.model.clone(),
                    patient: false,
                    session: self
                        .go_key
                        .is_some()
                        .then(|| format!("ses_{}", session_id()))
                        .unwrap_or_default(),
                };
                self.chat_with(&r, false, system, user, want_json, images)
                    .await
            };
            return match res {
                Err(e) if !self.is_local && !e.is::<ContextOverflow>() && images.is_empty() => {
                    match self.ask_local(system, user, want_json).await {
                        Some(r) => {
                            eprintln!("IA principal falhou ({e:#}); usando a do computador");
                            r
                        }
                        None => Err(e),
                    }
                }
                r => r,
            };
        }
        let n = self.chain.len();
        let start = *self.current.lock().unwrap();
        let mut last_err = None;
        for k in 0..n {
            let i = (start + k) % n;
            let route = &self.chain[i];
            let model = &route.label;
            if k > 0 && cooling(model) {
                continue;
            }
            match self
                .chat_with(route, true, system, user, want_json, images)
                .await
            {
                Ok(r) if !r.trim().is_empty() => {
                    *self.current.lock().unwrap() = i;
                    *LAST_MODEL.lock().unwrap() = model.clone();
                    return Ok(r);
                }
                Ok(_) => {
                    cool_down(model);
                    last_err = Some(anyhow::anyhow!("{model} devolveu uma resposta vazia"));
                }
                Err(e) if e.is::<ContextOverflow>() => return Err(e),
                Err(e) => {
                    eprintln!("IA grátis: {model} indisponível, trocando de modelo ({e:#})");
                    cool_down(model);
                    last_err = Some(e);
                }
            }
        }
        // Todos os modelos online acabaram: IA do computador, se estiver instalada
        if images.is_empty()
            && let Some(r) = self.ask_local(system, user, want_json).await
        {
            return r;
        }
        Err(last_err
            .unwrap_or_else(|| anyhow::anyhow!("nenhum modelo grátis disponível"))
            .context("todos os modelos grátis na nuvem atingiram o limite de uso"))
    }

    /// Reserva: a IA do computador, ligada só quando a principal falha. `None` = não instalada.
    async fn ask_local(&self, system: &str, user: &str, json: bool) -> Option<Result<String>> {
        let cfg = self.cfg.as_ref()?;
        if !paths::llm_models_dir().join(&cfg.llm_local_model).is_file() {
            return None;
        }
        let mut fb = self.fallback.lock().await;
        if fb.is_none() {
            match start_local(cfg, &CancellationToken::new()).await {
                Ok(l) => *fb = Some(Box::new(l)),
                Err(e) => return Some(Err(e)),
            }
        }
        *LAST_MODEL.lock().unwrap() = format!("{} (no computador)", cfg.llm_local_model);
        Some(Box::pin(fb.as_ref()?.ask(system, user, json, &[])).await)
    }

    async fn chat_with(
        &self,
        route: &Route,
        in_chain: bool,
        system: &str,
        user: &str,
        want_json: bool,
        images: &[Vec<u8>],
    ) -> Result<String> {
        let model = route.model.as_str();
        // O Pollinations já aponta direto para o chat (".../openai")
        let url = if route.base.ends_with("/openai") {
            route.base.clone()
        } else {
            format!("{}/chat/completions", route.base)
        };
        let content = if images.is_empty() {
            json!(user)
        } else {
            let mut c: Vec<serde_json::Value> = images
                .iter()
                .map(|jpg| {
                    let b = base64::engine::general_purpose::STANDARD.encode(jpg);
                    json!({"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{b}")}})
                })
                .collect();
            c.push(json!({"type":"text","text":user}));
            json!(c)
        };
        let mut body = json!({
            "model": model,
            "temperature": 0.3,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": content}
            ]
        });
        if want_json {
            body["response_format"] = json!({"type": "json_object"});
        }
        if self.is_local {
            body["max_tokens"] = json!(self.resp_tokens);
            // Modelos que "pensam" antes de responder (Qwen3.5, Gemma 4): resposta direta,
            // bem mais rápida no computador
            body["chat_template_kwargs"] = json!({"enable_thinking": false});
        }
        // Serviço sem chave: um pedido por vez (os outros esperam na fila)
        let _turn = if route.patient {
            Some(PATIENT_QUEUE.lock().await)
        } else {
            None
        };
        let mut tries = 0;
        loop {
            tries += 1;
            let mut req = self
                .client
                .post(&url)
                .json(&body)
                .timeout(Duration::from_secs(1200));
            if !route.key.is_empty() {
                req = req.bearer_auth(&route.key);
            }
            if !route.session.is_empty() {
                req = req.header("x-opencode-session", &route.session);
            }
            let resp = req
                .send()
                .await
                .with_context(|| format!("falha ao conectar em {url}"))?;
            let st = resp.status();
            if st.is_success() {
                let v: serde_json::Value = resp.json().await?;
                let msg = &v["choices"][0]["message"];
                let content = msg["content"]
                    .as_str()
                    .filter(|c| !c.trim().is_empty())
                    .or_else(|| msg["reasoning_content"].as_str())
                    .unwrap_or("")
                    .to_string();
                return Ok(content);
            }
            let text = resp.text().await.unwrap_or_default();
            if is_context_overflow(&text) {
                return Err(ContextOverflow.into());
            }
            // Alguns provedores não aceitam response_format: tenta de novo sem ele.
            if st.as_u16() == 400 && body.get("response_format").is_some() {
                body.as_object_mut().unwrap().remove("response_format");
                continue;
            }
            // Serviço sem chave com limite por minuto: espera o tempo pedido e tenta de novo
            if in_chain && route.patient && is_wait_limit(st.as_u16(), &text) && tries < 5 {
                let wait = retry_after(&text).unwrap_or(46).clamp(3, 90) + 1;
                eprintln!("IA grátis: {} pediu {wait}s de espera", route.label);
                tokio::time::sleep(Duration::from_secs(wait)).await;
                continue;
            }
            // Na lista de modelos grátis, limite de uso troca de modelo na hora
            if in_chain && should_switch(st.as_u16(), &text) {
                bail!(
                    "{model} respondeu {st}: {}",
                    text.chars().take(300).collect::<String>()
                );
            }
            if (st.as_u16() == 429 || st.is_server_error()) && tries < 4 {
                tokio::time::sleep(Duration::from_secs(8 * tries)).await;
                continue;
            }
            bail!(
                "API de IA respondeu {st}: {}",
                text.chars().take(600).collect::<String>()
            );
        }
    }
}

/// Segundos de espera pedidos numa resposta de limite ("retryAfterSeconds": 12, ou
/// "Retry after 40s" no texto da mensagem).
fn retry_after(body: &str) -> Option<u64> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body)
        && let Some(s) = ["retryAfterSeconds", "retry_after", "retryAfter"]
            .iter()
            .find_map(|k| v[k].as_f64().or_else(|| v["error"][k].as_f64()))
    {
        return Some(s.ceil() as u64);
    }
    let low = body.to_lowercase();
    let i = low.find("retry after ")? + "retry after ".len();
    let n: String = low[i..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    n.parse().ok()
}

/// O serviço sem chave pediu para esperar (limite por minuto), não acabou de vez.
fn is_wait_limit(status: u16, body: &str) -> bool {
    let b = body.to_lowercase();
    status == 429 || (status == 402 && (b.contains("free_limit") || b.contains("retry after")))
}

/// Um identificador por execução do app (o plano Go agrupa os pedidos por conversa).
fn session_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| uuid::Uuid::new_v4().simple().to_string())
}

/// Fila dos pedidos ao serviço sem chave: um de cada vez, como ele exige.
static PATIENT_QUEUE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn free_port() -> Result<u16> {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    Ok(l.local_addr()?.port())
}

async fn start_local(cfg: &Config, cancel: &CancellationToken) -> Result<Llm> {
    if cfg.llm_local_model.is_empty() {
        bail!(
            "Escolha um modelo de IA local em Configurações → IA (baixe um em Configurações → Modelos)."
        );
    }
    let model = paths::llm_models_dir().join(&cfg.llm_local_model);
    if !model.is_file() {
        bail!(
            "Modelo local \"{}\" não encontrado. Baixe-o em Configurações → Modelos.",
            cfg.llm_local_model
        );
    }
    // Contexto automático conforme a memória do computador
    let ctx_wanted = if cfg.llm_ctx > 0 {
        cfg.llm_ctx.max(2048)
    } else {
        let ram = paths::total_ram_gb();
        if ram >= 15.0 {
            16384
        } else if always_thinks(&cfg.llm_local_model) && (ram >= 7.5 || ram <= 0.0) {
            // O raciocínio ocupa espaço: mais contexto para sobrar lugar para a transcrição
            12288
        } else if ram >= 7.5 || ram <= 0.0 {
            8192
        } else {
            4096
        }
    };
    let port = free_port().await?;
    let mut c = crate::proc::command(paths::llama_server());
    c.arg("-m").arg(&model);
    c.args(["--host", "127.0.0.1", "--port", &port.to_string()]);
    c.args([
        "-c",
        &ctx_wanted.to_string(),
        "-t",
        &cfg.threads().to_string(),
        "-np",
        "1",
    ]);
    let vision = cfg
        .want_vision
        .then(|| crate::models::vision_file(&cfg.llm_local_model))
        .flatten()
        .map(|v| paths::llm_models_dir().join(v.file))
        .filter(|p| p.is_file());
    if let Some(p) = &vision {
        c.arg("--mmproj").arg(p);
    }
    c.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdin(std::process::Stdio::null());
    c.kill_on_drop(true);
    let mut child = c
        .spawn()
        .context("não foi possível iniciar o llama-server")?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let health = format!("http://127.0.0.1:{port}/health");
    let started = std::time::Instant::now();
    loop {
        if cancel.is_cancelled() {
            bail!("Cancelado");
        }
        if let Some(st) = child.try_wait()? {
            bail!(
                "o llama-server encerrou ({st}). Verifique se há memória RAM suficiente para o modelo."
            );
        }
        if let Ok(r) = client.get(&health).send().await
            && r.status().is_success()
        {
            break;
        }
        if started.elapsed() > Duration::from_secs(300) {
            bail!("o modelo local demorou demais para carregar");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // O llama-server pode reduzir o contexto para caber na memória: usa o valor real
    let root = format!("http://127.0.0.1:{port}");
    let mut ctx = ctx_wanted;
    if let Ok(r) = client.get(format!("{root}/props")).send().await
        && let Ok(v) = r.json::<serde_json::Value>().await
        && let Some(n) = v["default_generation_settings"]["n_ctx"]
            .as_u64()
            .or_else(|| v["n_ctx"].as_u64())
        && n > 0
    {
        ctx = n as u32;
    }
    Ok(Llm {
        claude: None,
        go_key: None,
        vision: vision.is_some(),
        base: format!("{root}/v1"),
        key: String::new(),
        model: "local".into(),
        chain: vec![],
        current: Default::default(),
        fallback: Default::default(),
        cfg: None,
        client,
        _server: Some(child),
        is_local: true,
        resp_tokens: if always_thinks(&cfg.llm_local_model) {
            THINKING_RESPONSE_TOKENS
        } else {
            LOCAL_RESPONSE_TOKENS
        },
        ctx,
        root: Some(root),
    })
}

/// Remove o raciocínio de modelos que "pensam" antes de responder (<think>...</think>).
fn strip_thinking(s: &str) -> &str {
    match (s.find("<think>"), s.rfind("</think>")) {
        (_, Some(end)) => &s[end + "</think>".len()..],
        // Raciocínio sem fim (resposta cortada): não há JSON aproveitável depois dele
        (Some(_), None) => "",
        _ => s,
    }
}

/// Posição do `}` que fecha o `{` em `open`, respeitando textos entre aspas.
fn matching_brace(s: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    for (i, &c) in s.iter().enumerate().skip(open) {
        if in_str {
            match c {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Extrai o JSON da resposta do modelo. Aceita texto em volta, blocos ```json,
/// raciocínio <think> e respostas cortadas no meio (aproveita os clipes completos).
pub fn extract_json(s: &str) -> Option<serde_json::Value> {
    let s = strip_thinking(s).trim();
    if let Ok(v) = serde_json::from_str(s) {
        return Some(v);
    }
    if let (Some(start), Some(end)) = (s.find(['{', '[']), s.rfind(['}', ']']))
        && end > start
        && let Ok(v) = serde_json::from_str(&s[start..=end])
    {
        return Some(v);
    }
    // Resposta incompleta: recolhe cada objeto de clipe que esteja inteiro
    let bytes = s.as_bytes();
    let mut clips = Vec::new();
    let mut i = 0;
    while let Some(pos) = s[i..].find('{') {
        let open = i + pos;
        match matching_brace(bytes, open) {
            Some(close) => match serde_json::from_str::<serde_json::Value>(&s[open..=close]) {
                Ok(v) if v.get("start").is_some() => {
                    clips.push(v);
                    i = close + 1;
                }
                _ => i = open + 1,
            },
            None => i = open + 1,
        }
    }
    (!clips.is_empty()).then_some(serde_json::Value::Array(clips))
}

#[cfg(test)]
mod tests {
    use super::{extract_json, is_context_overflow, is_wait_limit, retry_after};

    #[test]
    fn le_json_com_raciocinio_e_resposta_cortada() {
        let v = extract_json("<think>vou escolher {start} e {end}</think>\n```json\n{\"clips\":[{\"start\":1,\"end\":30}]}\n```").unwrap();
        assert_eq!(v["clips"][0]["end"], 30);
        // Cortada no meio do terceiro clipe: aproveita os dois primeiros
        let v = extract_json(r#"{"clips":[{"start":1,"end":30,"title":"a {b}"},{"start":40,"end":80,"title":"c"},{"start":90,"en"#).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 2);
        assert!(extract_json("<think>pensando sem fim {").is_none());
    }

    #[test]
    fn le_o_tempo_de_espera_do_limite() {
        assert_eq!(
            retry_after(r#"{"error":"x","retryAfterSeconds":11.2}"#),
            Some(12)
        );
        assert_eq!(retry_after(r#"{"error":{"retry_after":5}}"#), Some(5));
        assert_eq!(retry_after("Too Many Requests"), None);
        let pol = r#"{"status":402,"error":{"code":"FREE_LIMIT","message":"Free limit reached: 1 reply every 45 seconds per IP. Retry after 40s, or get"}}"#;
        assert_eq!(retry_after(pol), Some(40));
        assert!(is_wait_limit(402, pol));
        assert!(!is_wait_limit(402, r#"{"error":"Payment Required"}"#));
    }

    #[test]
    fn reconhece_erro_de_contexto() {
        // Erro real do llama-server
        assert!(is_context_overflow(
            r#"{"error":{"code":400,"message":"request (9901 tokens) exceeds the available context size (8192 tokens), try increasing it","type":"exceed_context_size_error","n_prompt_tokens":9901,"n_ctx":8192}}"#
        ));
        // OpenAI
        assert!(is_context_overflow(
            r#"{"error":{"message":"This model's maximum context length is 8192 tokens","code":"context_length_exceeded"}}"#
        ));
        // Groq (limite de tokens por minuto)
        assert!(is_context_overflow(
            r#"{"error":{"message":"Request too large for model on tokens per minute (TPM): Limit 12000, Requested 15000"}}"#
        ));
        assert!(!is_context_overflow(
            r#"{"error":{"message":"Invalid API key"}}"#
        ));
    }
}

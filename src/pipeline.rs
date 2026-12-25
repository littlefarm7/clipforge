//! Fluxo completo: baixar → transcrever → escolher trechos → renderizar.

use crate::channels;
use crate::config::Config;
use crate::highlights;
use crate::paths;
use crate::proc;
use crate::render::{self, RenderJob};
use crate::state::{App, Clip, Job, Project};
use crate::transcribe::{self, Transcript};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Processa a fila, um trabalho por vez (o processamento já usa todos os núcleos).
pub async fn worker(app: App, mut rx: mpsc::UnboundedReceiver<Job>) {
    while let Some(job) = rx.recv().await {
        let id = match &job {
            Job::Full(id) | Job::Clip(id, _) | Job::Produce(id) => id.clone(),
            Job::Study(..) | Job::Molde(_) => {
                run_task(&app, &job).await;
                continue;
            }
        };
        let cancel = app.cancel_token(&id);
        if cancel.is_cancelled() || app.get(&id).is_none() {
            continue;
        }
        let res = match &job {
            Job::Clip(id, idx) => run_clip(&app, id, *idx, &cancel).await,
            Job::Produce(id) => run_produce(&app, id, &cancel).await,
            _ => run_full(&app, &id, &cancel).await,
        };
        let cancelled = cancel.is_cancelled();
        match res {
            Ok(()) => app.update(&id, true, |p| {
                // Projetos de canal param na revisão dos cortes
                if p.status != "review" {
                    p.status = "done".into();
                    p.stage = "Concluído".into();
                }
                p.progress = 1.0;
                p.error = None;
            }),
            Err(e) => {
                eprintln!("[{id}] erro: {e:#}");
                app.update(&id, true, |p| {
                    p.status = if cancelled {
                        "cancelled".into()
                    } else {
                        "error".into()
                    };
                    let raw = format!("{e:#}");
                    p.error = Some(if cancelled {
                        "Você cancelou este projeto.".into()
                    } else {
                        crate::friendly::error(&raw)
                    });
                    p.error_detail = (!cancelled).then_some(raw);
                    for c in p.clips.iter_mut() {
                        if c.status == "rendering" || c.status == "pending" {
                            c.status = "error".into();
                        }
                    }
                });
            }
        }
        app.cancels.lock().unwrap().remove(&id);
    }
}

pub fn task_key(job: &Job) -> String {
    match job {
        Job::Study(c, r) => format!("ref-{c}-{r}"),
        Job::Molde(c) => format!("molde-{c}"),
        Job::Full(id) | Job::Clip(id, _) | Job::Produce(id) => id.clone(),
    }
}

/// Trabalhos dos canais que não são projetos: estudo de referência e criação do molde.
async fn run_task(app: &App, job: &Job) {
    let key = task_key(job);
    let cancel = app.cancel_token(&key);
    if cancel.is_cancelled() {
        return;
    }
    app.task(&key, |t| {
        t.status = "running".into();
        t.error = None;
    });
    let report = |s: &str, p: f32| {
        app.task(&key, |t| {
            t.stage = s.into();
            t.progress = p;
        })
    };
    let res = match job {
        Job::Study(c, r) => {
            let res = study(app, c, r, &cancel, &report).await;
            if let Err(e) = &res
                && let Ok(mut x) = channels::reference(c, r)
            {
                x.status = "error".into();
                x.error = Some(if cancel.is_cancelled() {
                    "Cancelado.".into()
                } else {
                    crate::friendly::error(&format!("{e:#}"))
                });
                let _ = channels::save_reference(c, &x);
            }
            res
        }
        Job::Molde(c) => {
            let r = crate::reveng::blueprints(&app.config(), c, &cancel, &report).await;
            r.and_then(|_| crate::skills::from_blueprints(c).map(|_| ()))
        }
        _ => Ok(()),
    };
    let cancelled = cancel.is_cancelled();
    app.task(&key, |t| {
        t.progress = 1.0;
        t.status = match &res {
            Ok(()) => "done",
            Err(_) if cancelled => "cancelled",
            Err(_) => "error",
        }
        .into();
        if let Err(e) = &res {
            eprintln!("[{key}] erro: {e:#}");
            t.error = (!cancelled).then(|| format!("{e:#}"));
        }
    });
    app.cancels.lock().unwrap().remove(&key);
}

async fn study(
    app: &App,
    channel: &str,
    id: &str,
    cancel: &CancellationToken,
    report: &(dyn Fn(&str, f32) + Sync),
) -> Result<()> {
    let cfg = app.config();
    let mut r = channels::reference(channel, id)?;
    r.status = "running".into();
    channels::save_reference(channel, &r)?;
    let dir = channels::ref_dir(channel, id)?;
    let src = match find_source(&dir) {
        Some(s) => s,
        None => {
            if !r.source.starts_with("http") {
                bail!("o arquivo da referência não foi encontrado");
            }
            let (p, title) = download(&cfg, &r.source, &dir, cancel, report).await?;
            if let Some(t) = title {
                r.title = t;
                channels::save_reference(channel, &r)?;
            }
            p
        }
    };
    if cfg.stt_provider != "api" {
        crate::models::ensure(app, "whisper", &cfg.whisper_model, cancel, |p| {
            report("Preparando a transcrição", p)
        })
        .await?;
    }
    crate::reveng::run(&cfg, channel, id, &src, cancel, report).await?;
    Ok(())
}

/// Ajustes do projeto: os do app mais as Skills e a identidade do canal.
pub fn project_config(app: &App, p: &Project) -> Result<(Config, Option<ChannelSkills>)> {
    let mut cfg = app.config();
    if p.channel.is_empty() {
        return Ok((cfg, None));
    }
    let ch = channels::get(&p.channel)?;
    let (a, ep, b, vp) = crate::skills::for_channel(&ch)?;
    cfg.structure = vp.structure.clone();
    cfg.aspect = vp.aspect.clone();
    cfg.hook_title = vp.hook_title;
    cfg.director = true;
    cfg.min_len = ep.min_len;
    cfg.max_len = ep.max_len;
    if !ch.identity.handle.is_empty() {
        cfg.watermark = ch.identity.handle.clone();
    }
    cfg.skill = Some(vp);
    let used = vec![
        format!("{} v{}", a.name, a.version),
        format!("{} v{}", b.name, b.version),
    ];
    Ok((
        cfg,
        Some(ChannelSkills {
            channel: ch,
            editorial: ep,
            used,
        }),
    ))
}

pub struct ChannelSkills {
    pub channel: channels::Channel,
    pub editorial: crate::skills::EditorialParams,
    pub used: Vec<String>,
}

fn stage(app: &App, id: &str, stage: &str, progress: f32) {
    app.update(id, false, |p| {
        p.stage = stage.to_string();
        p.progress = progress;
    });
}

pub fn find_source(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // Ignora metadados e arquivos intermediários do yt-dlp (source.f137.mp4, .part...)
            let parts: Vec<&str> = n.split('.').collect();
            let intermediate = parts.len() > 2
                && parts[1].starts_with('f')
                && parts[1][1..].chars().all(|c| c.is_ascii_digit());
            n.starts_with("source.")
                && !intermediate
                && !n.ends_with(".json")
                && !n.ends_with(".part")
                && !n.ends_with(".ytdl")
                && !n.ends_with(".upload")
        })
}

/// Divide argumentos respeitando aspas simples e duplas.
fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    for ch in s.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(ch);
                has = true;
            }
            (None, c) if c.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Atualiza o yt-dlp (os sites mudam com frequência). Retorna a última linha da saída.
pub async fn update_ytdlp() -> Result<String> {
    let bin = paths::user_bin_dir().join(paths::exe("yt-dlp"));
    if !bin.is_file() {
        bail!("o yt-dlp não está na pasta do usuário");
    }
    let mut c = crate::proc::command(&bin);
    c.arg("-U");
    let out = tokio::time::timeout(std::time::Duration::from_secs(180), proc::output(c))
        .await
        .context("a atualização do yt-dlp demorou demais")??;
    let _ = std::fs::write(
        paths::data_dir().join("ytdlp-updated"),
        crate::state::now().to_string(),
    );
    Ok(String::from_utf8_lossy(&out)
        .trim()
        .lines()
        .last()
        .unwrap_or("")
        .to_string())
}

/// Atualiza o yt-dlp em segundo plano se a última atualização tiver mais de 2 dias.
pub async fn auto_update_ytdlp() {
    let last: u64 = std::fs::read_to_string(paths::data_dir().join("ytdlp-updated"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    if crate::state::now().saturating_sub(last) > 2 * 86400 {
        match update_ytdlp().await {
            Ok(msg) => eprintln!("yt-dlp: {msg}"),
            Err(e) => eprintln!("não foi possível atualizar o yt-dlp: {e:#}"),
        }
    }
}

/// O site pediu login: vale tentar com o login salvo no navegador.
fn needs_login(msg: &str) -> bool {
    let t = msg.to_lowercase();
    [
        "sign in to confirm",
        "login required",
        "use --cookies",
        "confirm your age",
        "age-restricted",
        "members-only",
    ]
    .iter()
    .any(|p| t.contains(p))
}

/// Erro típico de yt-dlp desatualizado (o site mudou).
fn looks_outdated(msg: &str) -> bool {
    let t = msg.to_lowercase();
    [
        "unable to extract",
        "nsig",
        "signature",
        "http error 403",
        "requested format is not available",
        "please report this issue",
        "unable to download webpage",
    ]
    .iter()
    .any(|p| t.contains(p))
}

/// Baixa o vídeo e resolve sozinho os problemas mais comuns:
/// atualiza o yt-dlp quando o site mudou e usa o login do navegador quando o site pede.
async fn download(
    cfg: &Config,
    url: &str,
    dir: &Path,
    cancel: &CancellationToken,
    report: &(dyn Fn(&str, f32) + Sync),
) -> Result<(PathBuf, Option<String>)> {
    let first = match download_once(cfg, url, dir, cancel, report, &[]).await {
        Ok(p) => return Ok(p),
        Err(e) => e,
    };
    if cancel.is_cancelled() {
        return Err(first);
    }
    let mut msg = format!("{first:#}");
    if looks_outdated(&msg) && !needs_login(&msg) {
        report("Atualizando o baixador de vídeos", 0.0);
        if update_ytdlp().await.is_ok() {
            match download_once(cfg, url, dir, cancel, report, &[]).await {
                Ok(p) => return Ok(p),
                Err(e) => msg = format!("{e:#}"),
            }
        }
    }
    if needs_login(&msg) {
        for browser in [
            "firefox", "chrome", "edge", "brave", "chromium", "opera", "vivaldi",
        ] {
            if cancel.is_cancelled() {
                break;
            }
            report("Usando o login do seu navegador", 0.0);
            if let Ok(p) = download_once(
                cfg,
                url,
                dir,
                cancel,
                report,
                &["--cookies-from-browser", browser],
            )
            .await
            {
                return Ok(p);
            }
        }
    }
    Err(first)
}

async fn download_once(
    cfg: &Config,
    url: &str,
    dir: &Path,
    cancel: &CancellationToken,
    report: &(dyn Fn(&str, f32) + Sync),
    extra: &[&str],
) -> Result<(PathBuf, Option<String>)> {
    report("Baixando vídeo", 0.0);
    // Para clipes verticais/quadrados o vídeo é recortado: baixar em resolução maior
    // (até 4K) deixa o recorte nítido em vez de ampliado.
    let height = match (cfg.quality.as_str(), cfg.aspect.as_str()) {
        ("720", _) => 1080,
        (_, "16:9") => 1080,
        _ => 2160,
    };
    let mut c = crate::proc::command(paths::ytdlp());
    c.current_dir(dir);
    c.args([
        "--newline",
        "--no-playlist",
        "--no-mtime",
        "--write-info-json",
        "--restrict-filenames",
    ]);
    c.args([
        "-f",
        // Prefere imagem SDR (HDR fica com cores lavadas depois de convertido)
        &format!(
            "bv*[height<={height}][dynamic_range=SDR]+ba/bv*[height<={height}]+ba/b[height<={height}]/bv*+ba/b"
        ),
    ]);
    c.args(["--merge-output-format", "mp4", "-o", "source.%(ext)s"]);
    c.arg("--ffmpeg-location").arg(paths::ffmpeg());
    c.args(split_args(&cfg.ytdlp_args));
    c.args(extra);
    // O deno embutido resolve os desafios JavaScript do YouTube; precisa estar no PATH
    if let Some(dir) = paths::bundled_bin_dir() {
        let mut dirs = vec![dir];
        dirs.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        if let Ok(p) = std::env::join_paths(dirs) {
            c.env("PATH", p);
        }
    }
    c.arg("--").arg(url);
    let mut part = 0;
    let mut last = 0.0f32;
    proc::run(c, cancel, |line| {
        if let Some(rest) = line.strip_prefix("[download]") {
            if let Some(pct) = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.strip_suffix('%'))
                .and_then(|s| s.parse::<f32>().ok())
            {
                let pct = pct / 100.0;
                if pct + 0.2 < last {
                    part += 1; // segunda parte (áudio)
                }
                last = pct;
                let label = if part == 0 {
                    "Baixando vídeo"
                } else {
                    "Baixando áudio"
                };
                report(label, pct);
            }
        } else if line.starts_with("[Merger]") {
            report("Juntando áudio e vídeo", 1.0);
        }
    })
    .await
    .context("não foi possível baixar o vídeo (yt-dlp)")?;
    let title = std::fs::read_to_string(dir.join("source.info.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v["title"].as_str().map(String::from));
    Ok((
        find_source(dir).context("arquivo baixado não encontrado")?,
        title,
    ))
}

async fn run_full(app: &App, id: &str, cancel: &CancellationToken) -> Result<()> {
    let (cfg, skills) = project_config(app, &app.get(id).context("projeto não existe")?)?;
    let dir = App::project_dir(id);
    tokio::fs::create_dir_all(&dir).await?;
    app.update(id, true, |p| {
        p.status = "running".into();
        p.error = None;
        p.error_detail = None;
        p.notice = None;
    });
    let project = app.get(id).context("projeto não existe")?;

    // 1. Vídeo de origem
    let src = match find_source(&dir) {
        Some(s) => s,
        None => {
            if project.source.starts_with("http://") || project.source.starts_with("https://") {
                let (p, title) = download(&cfg, &project.source, &dir, cancel, &|s, p| {
                    stage(app, id, s, p)
                })
                .await?;
                if let Some(t) = title {
                    app.update(id, true, |p| p.title = t);
                }
                p
            } else {
                bail!("arquivo de vídeo de origem não encontrado");
            }
        }
    };
    let info = proc::probe(&src)
        .await
        .context("não foi possível ler o vídeo")?;
    if info.duration <= 1.0 {
        bail!("o vídeo é muito curto ou não pôde ser lido");
    }
    app.update(id, true, |p| p.duration = info.duration);

    // 2. Transcrição (reaproveitada se já existir)
    let tpath = dir.join("transcript.json");
    let transcript: Transcript = match tokio::fs::read(&tpath)
        .await
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
    {
        Some(t) => t,
        None => {
            if cfg.stt_provider != "api" {
                let label = "Preparando a transcrição (só na primeira vez)";
                stage(app, id, label, 0.0);
                crate::models::ensure(app, "whisper", &cfg.whisper_model, cancel, |pr| {
                    stage(app, id, label, pr)
                })
                .await?;
            }
            stage(app, id, "Transcrevendo", 0.0);
            let t = transcribe::transcribe(&cfg, &src, &dir, cancel, |pr, label| {
                stage(app, id, label, pr)
            })
            .await?;
            if t.words.is_empty() {
                bail!("nenhuma fala detectada no vídeo");
            }
            tokio::fs::write(&tpath, serde_json::to_vec(&t)?).await?;
            t
        }
    };
    let lang = transcript.language.clone();
    app.update(id, true, |p| p.language = lang);

    // 3. Melhores trechos
    let mut cfg = cfg;
    let mut ai_notice = None;
    if cfg.llm_provider == "local" {
        let label = "Preparando a inteligência artificial (só na primeira vez)";
        stage(app, id, label, 0.0);
        if let Err(e) = crate::models::ensure(app, "llm", &cfg.llm_local_model, cancel, |pr| {
            stage(app, id, label, pr)
        })
        .await
        {
            if cancel.is_cancelled() {
                return Err(e);
            }
            // Sem a IA, os cortes são escolhidos automaticamente
            ai_notice = Some(crate::friendly::ai_notice(&format!("baixar: {e:#}")));
            cfg.llm_provider = "none".into();
        }
    }
    // Qual IA escolheu os trechos (aparece no projeto)
    let ai_name = match cfg.llm_provider.as_str() {
        "local" => crate::models::by_file("llm", &cfg.llm_local_model)
            .map(|m| m.name.to_string())
            .unwrap_or_else(|| cfg.llm_local_model.clone()),
        "api" => format!("{} (internet)", cfg.llm_api_model),
        "opencode" => "IA grátis na nuvem".to_string(),
        _ => "Sem IA (escolha automática)".to_string(),
    };
    app.update(id, true, |p| p.ai_model = ai_name);
    if let Some(sk) = &skills {
        return pick_moments(
            app,
            id,
            &cfg,
            sk,
            &transcript,
            info.duration,
            ai_notice,
            cancel,
        )
        .await;
    }
    // Estrutura de edição do projeto: muda a duração dos trechos e o pedido à IA
    let structure = if project.structure.is_empty() {
        cfg.structure.clone()
    } else {
        project.structure.clone()
    };
    cfg.structure = structure.clone();
    {
        let st = structure.clone();
        app.update(id, true, |p| p.structure = st);
    }
    if let Some((lo, hi)) = crate::structures::length_override(&structure) {
        cfg.min_len = lo;
        cfg.max_len = hi;
    }
    let lists = cfg.max_clips.max(1);
    let per_list = cfg.style(&structure).items.clamp(2, 8);
    if structure == "top" {
        // Cada clipe é uma lista: pede momentos suficientes para todas
        cfg.max_clips = (lists * per_list).min(40);
    }
    stage(app, id, "Analisando", 0.0);
    let (cands, notice) =
        highlights::find(&cfg, &transcript, info.duration, cancel, |pr, label| {
            stage(app, id, label, pr)
        })
        .await?;
    let ai_notice = ai_notice.or(notice);
    if cfg.llm_provider == "opencode" {
        let used = crate::llm::LAST_MODEL.lock().unwrap().clone();
        if !used.is_empty() {
            app.update(id, true, |p| p.ai_model = used);
        }
    }
    if cands.is_empty() {
        bail!("nenhum trecho adequado foi encontrado (tente diminuir a duração mínima)");
    }
    // Remove clipes antigos
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("clip_") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let clips: Vec<Clip> = if structure == "top" {
        top_lists(&cands, &transcript, lists as usize, per_list as usize)
    } else {
        cands
            .iter()
            .enumerate()
            .map(|(i, c)| Clip {
                index: i as u32,
                name: format!("clip_{:02}", i + 1),
                start: c.start,
                end: c.end,
                title: c.title.clone(),
                score: c.score,
                reason: c.reason.clone(),
                text: transcript.text_between(c.start, c.end),
                status: "pending".into(),
                context: c.context.clone(),
                ..Default::default()
            })
            .collect()
    };
    let n = clips.len();
    let wanted = if structure == "top" {
        lists as usize
    } else {
        cfg.max_clips.max(1) as usize
    };
    let count_notice = (n < wanted).then(|| {
        format!(
            "Foram criados {n} de {wanted} clipes: o vídeo não tem trechos suficientes de {:.0}–{:.0} segundos \
sem repetir conteúdo. Para ter mais clipes, escolha uma duração mais curta.",
            cfg.min_len, cfg.max_len
        )
    });
    let notice = match (ai_notice, count_notice) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    };
    // Diretor de edição: a IA compõe os efeitos de cada clipe (menos no Clássico)
    let mut clips = clips;
    if cfg.director && structure != "classic" {
        plan_edits(app, id, &cfg, &mut clips, &transcript, &dir, cancel).await?;
    }
    app.update(id, true, |p| {
        p.clips = clips;
        p.notice = notice;
    });

    // 4. Renderização
    for i in 0..n {
        if cancel.is_cancelled() {
            bail!("Cancelado");
        }
        render_one(
            app,
            id,
            i as u32,
            &src,
            &info,
            &transcript,
            &dir,
            cancel,
            Some((i, n)),
        )
        .await?;
    }
    Ok(())
}

/// O diretor de edição escreve a timeline dos clipes que ainda não têm uma.
async fn plan_edits(
    app: &App,
    id: &str,
    cfg: &Config,
    clips: &mut [Clip],
    transcript: &Transcript,
    dir: &Path,
    cancel: &CancellationToken,
) -> Result<()> {
    stage(app, id, "Planejando a edição", 0.0);
    // Modelos que sempre raciocinam (DeepSeek R1) levariam muitos minutos por clipe no
    // computador: a edição usa a composição automática, que é instantânea
    let slow = cfg.llm_provider == "local" && crate::llm::always_thinks(&cfg.llm_local_model);
    let llm = if cfg.llm_provider == "none" || slow {
        None
    } else {
        crate::llm::Llm::from_config(cfg, cancel)
            .await
            .ok()
            .flatten()
    };
    let assets = app
        .get(id)
        .and_then(|p| channels::dir(&p.channel).ok())
        .map(|d| d.join("assets"));
    let total = clips.len().max(1);
    for (i, c) in clips.iter_mut().enumerate() {
        if cancel.is_cancelled() {
            bail!("Cancelado");
        }
        let ranges: Vec<(f64, f64)> = if c.items.is_empty() {
            vec![(c.start, c.end)]
        } else {
            c.items.iter().map(|m| (m.start, m.end)).collect()
        };
        let mut beats = Vec::new();
        for (a, b) in ranges {
            let style = cfg.skill.as_ref();
            let (x, by) =
                crate::director::compose(llm.as_ref(), transcript, a, b, style, assets.as_deref())
                    .await;
            c.planned_by = by.into();
            beats.extend(x);
        }
        stage(
            app,
            id,
            "Pesquisando inserts",
            (i as f32 + 0.5) / total as f32,
        );
        crate::director::fetch_inserts(
            &mut beats,
            llm.as_ref(),
            cfg,
            transcript,
            assets.as_deref(),
            dir,
            &c.name,
        )
        .await;
        c.beats = beats;
        stage(
            app,
            id,
            "Planejando a edição",
            (i + 1) as f32 / total as f32,
        );
    }
    Ok(())
}

/// Projeto de canal, primeira parte: encontra e avalia os cortes, e para na revisão.
#[allow(clippy::too_many_arguments)]
async fn pick_moments(
    app: &App,
    id: &str,
    cfg: &Config,
    sk: &ChannelSkills,
    transcript: &Transcript,
    duration: f64,
    notice: Option<String>,
    cancel: &CancellationToken,
) -> Result<()> {
    let found = crate::intel::find(
        cfg,
        &sk.channel,
        &sk.editorial,
        transcript,
        duration,
        &crate::learn::evidence(&sk.channel.id),
        cancel,
        &|s, p| stage(app, id, s, p),
    )
    .await?;
    if found.candidates.is_empty() {
        bail!("nenhum trecho adequado foi encontrado (tente diminuir a duração mínima)");
    }
    let dir = App::project_dir(id);
    channels::write_json(&dir.join("topics.json"), &found.topics)?;
    channels::write_json(&dir.join("candidates.json"), &found.candidates)?;
    let n = found.candidates.iter().filter(|c| c.recommended).count();
    app.update(id, true, |p| {
        p.candidates = found.candidates;
        p.notice = notice.or(found.notice);
        p.skills = sk.used.clone();
        p.structure = cfg.structure.clone();
        p.status = "review".into();
        p.stage = "Esperando a sua revisão".into();
    });
    channels::log(
        &sk.channel.id,
        "analise",
        serde_json::json!({"projeto": id, "recomendados": n, "skills": sk.used}),
    );
    Ok(())
}

/// Projeto de canal, segunda parte: produz os cortes aprovados que ainda não têm clipe.
async fn run_produce(app: &App, id: &str, cancel: &CancellationToken) -> Result<()> {
    let project = app.get(id).context("projeto não existe")?;
    let (cfg, _) = project_config(app, &project)?;
    let dir = App::project_dir(id);
    app.update(id, true, |p| {
        p.status = "running".into();
        p.error = None;
        p.error_detail = None;
    });
    let src = find_source(&dir).context("vídeo de origem não encontrado")?;
    let info = proc::probe(&src).await?;
    let transcript: Transcript =
        channels::read_json(&dir.join("transcript.json")).context("transcrição não encontrada")?;
    let have: Vec<(f64, f64)> = project
        .clips
        .iter()
        .map(|c| c.origin.unwrap_or((c.start, c.end)))
        .collect();
    let next = project.clips.iter().map(|c| c.index + 1).max().unwrap_or(0);
    let mut clips: Vec<Clip> = project
        .candidates
        .iter()
        .filter(|c| c.decision == "approved")
        .filter(|c| {
            !have
                .iter()
                .any(|h| (h.0 - c.start).abs() < 0.05 && (h.1 - c.end).abs() < 0.05)
        })
        .enumerate()
        .map(|(i, c)| Clip {
            index: next + i as u32,
            name: format!("clip_{:02}", next as usize + i + 1),
            start: c.start,
            end: c.end,
            title: c.title.clone(),
            score: c.score,
            reason: c.reason.clone(),
            text: transcript.text_between(c.start, c.end),
            context: c.title.clone(),
            origin: Some((c.start, c.end)),
            status: "pending".into(),
            ..Default::default()
        })
        .collect();
    if clips.is_empty() {
        bail!("aprove pelo menos um corte novo para produzir");
    }
    plan_edits(app, id, &cfg, &mut clips, &transcript, &dir, cancel).await?;
    let todo: Vec<u32> = clips.iter().map(|c| c.index).collect();
    app.update(id, true, |p| p.clips.extend(clips));
    let n = todo.len();
    for (i, idx) in todo.into_iter().enumerate() {
        if cancel.is_cancelled() {
            bail!("Cancelado");
        }
        render_one(
            app,
            id,
            idx,
            &src,
            &info,
            &transcript,
            &dir,
            cancel,
            Some((i, n)),
        )
        .await?;
    }
    Ok(())
}

/// Guarda cada versão do clipe com a timeline e a inspeção: `clips/<clipe>/v<N>/`.
fn archive(dir: &Path, clip: &Clip, project: &Project) -> Result<()> {
    let v = dir
        .join("clips")
        .join(&clip.name)
        .join(format!("v{}", clip.rev));
    std::fs::create_dir_all(&v)?;
    let (from, to) = (dir.join(format!("{}.mp4", clip.name)), v.join("clip.mp4"));
    let _ = std::fs::remove_file(&to);
    // Atalho físico: a versão guardada não ocupa espaço em dobro
    if std::fs::hard_link(&from, &to).is_err() {
        std::fs::copy(&from, &to)?;
    }
    channels::write_json(
        &v.join("clip.json"),
        &serde_json::json!({
            "titulo": clip.title, "inicio": clip.start, "fim": clip.end, "nota": clip.score,
            "skills": project.skills, "timeline": {"versao": 1, "por": clip.planned_by, "efeitos": clip.beats},
            "enquadramento": clip.framing_desc, "inspecao": clip.inspection,
        }),
    )
}

/// Monta as listas do Top Momentos: os melhores momentos são distribuídos entre as listas
/// (a melhor lista primeiro) e, dentro de cada uma, ficam em ordem cronológica.
fn top_lists(
    cands: &[highlights::Candidate],
    transcript: &Transcript,
    lists: usize,
    per_list: usize,
) -> Vec<Clip> {
    let n_lists = cands.len().div_ceil(per_list).clamp(1, lists);
    let take = (n_lists * per_list).min(cands.len());
    let mut groups: Vec<Vec<&highlights::Candidate>> = vec![Vec::new(); n_lists];
    for (i, c) in cands.iter().take(take).enumerate() {
        groups[i % n_lists].push(c);
    }
    groups
        .into_iter()
        .filter(|g| g.len() >= 2 || n_lists == 1)
        .enumerate()
        .map(|(i, mut g)| {
            g.sort_by(|a, b| a.start.total_cmp(&b.start));
            let items: Vec<crate::state::Moment> = g
                .iter()
                .map(|c| crate::state::Moment {
                    start: c.start,
                    end: c.end,
                    label: c.label.clone(),
                })
                .collect();
            let text = g
                .iter()
                .map(|c| transcript.text_between(c.start, c.end))
                .collect::<Vec<_>>()
                .join(" … ");
            Clip {
                index: i as u32,
                name: format!("clip_{:02}", i + 1),
                start: items.first().map(|m| m.start).unwrap_or(0.0),
                end: items.last().map(|m| m.end).unwrap_or(0.0),
                title: g.first().map(|c| c.title.clone()).unwrap_or_default(),
                score: (g.iter().map(|c| c.score).sum::<u32>() / g.len().max(1) as u32),
                reason: format!("{} momentos em ordem cronológica.", g.len()),
                text,
                status: "pending".into(),
                items,
                ..Default::default()
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
async fn render_one(
    app: &App,
    id: &str,
    idx: u32,
    src: &Path,
    info: &proc::ProbeInfo,
    transcript: &Transcript,
    dir: &Path,
    cancel: &CancellationToken,
    batch: Option<(usize, usize)>,
) -> Result<()> {
    let project = app.get(id).context("projeto não existe")?;
    let (mut cfg, skills) = project_config(app, &project)?;
    if let Some(sk) = skills {
        app.update(id, false, |p| p.skills = sk.used);
    }
    let clip = app
        .get(id)
        .and_then(|p| p.clips.into_iter().find(|c| c.index == idx))
        .context("clipe não encontrado")?;
    let label = match batch {
        Some((i, n)) => format!("Gerando clipe {}/{}", i + 1, n),
        None => format!("Renderizando clipe {}", idx + 1),
    };
    let set_clip = |f: &dyn Fn(&mut Clip)| {
        app.update(id, false, |p| {
            if let Some(c) = p.clips.iter_mut().find(|c| c.index == idx) {
                f(c);
            }
        })
    };
    set_clip(&|c| {
        c.status = "rendering".into();
        c.progress = 0.0;
        c.error = None;
    });
    stage(
        app,
        id,
        &label,
        batch.map(|(i, n)| i as f32 / n as f32).unwrap_or(0.0),
    );
    let project_structure = app.get(id).map(|p| p.structure).unwrap_or_default();
    // Projetos antigos (sem estrutura salva) continuam no Clássico
    let structure = [clip.structure.as_str(), project_structure.as_str()]
        .into_iter()
        .find(|s| crate::structures::info(s).is_some())
        .unwrap_or("classic")
        .to_string();
    // Uma timeline inválida não chega ao motor
    let bad = crate::director::validate(&clip.beats, clip.start, clip.end, None)
        .into_iter()
        .any(|e| !e.contains("o molde permite"));
    let mut clip = clip;
    if bad {
        clip.beats
            .retain(|b| b.t >= clip.start && b.t < clip.end && !b.image.contains(['/', '\\']));
    }
    let mp4 = dir.join(format!("{}.mp4", clip.name));
    let mut corrected = String::new();
    let mut inspection = None;
    let mut res = Ok(String::new());
    for round in 0..2 {
        // A versão anterior continua guardada em clips/: o motor escreve num arquivo novo
        let _ = tokio::fs::remove_file(&mp4).await;
        let job = RenderJob {
            cfg: &cfg,
            src,
            info,
            transcript,
            work: dir,
            name: &clip.name,
            start: clip.start,
            end: clip.end,
            framing: &clip.framing,
            structure: &structure,
            clip: &clip,
        };
        res = render::render(job, cancel, |pr| {
            set_clip(&|c| c.progress = pr);
            let total = match batch {
                Some((i, n)) => (i as f32 + pr) / n as f32,
                None => pr,
            };
            stage(app, id, &label, total);
        })
        .await;
        if res.is_err() {
            break;
        }
        stage(app, id, "Inspecionando o clipe", 1.0);
        let (w, h) = cfg.out_size();
        let lufs = (structure != "classic").then(|| {
            cfg.style(&structure)
                .lufs
                .unwrap_or_else(|| crate::structures::loudness(&structure))
        });
        let seen = crate::inspect::run(
            dir,
            &clip.name,
            crate::inspect::Expect {
                w,
                h,
                lufs,
                beats: &clip.beats,
                style: cfg.skill.as_ref(),
                designed: !info.has_video
                    || matches!(
                        structure.as_str(),
                        "top" | "meme" | "react_split" | "react_destaque"
                    ),
            },
            cancel,
        )
        .await;
        match seen {
            Ok(i) => {
                let fix = crate::inspect::wanted_fix(&i);
                inspection = Some(i);
                match fix.filter(|_| round == 0) {
                    Some(f) => {
                        if f == "simplificar" {
                            // Menos movimento de câmera: sem zooms de ênfase nem reações
                            let mut st = cfg.style(&structure);
                            st.emphasis_zoom = false;
                            st.reactions = false;
                            if let Some(sk) = cfg.skill.as_mut() {
                                sk.emphasis_zoom = false;
                                sk.reactions = false;
                            }
                            cfg.styles.insert(structure.clone(), st);
                            clip.beats.retain(|b| b.kind != "punch");
                            corrected = "O app tirou os zooms e refez o clipe.".into();
                        } else {
                            corrected = "O app refez o clipe.".into();
                        }
                    }
                    None => break,
                }
            }
            Err(e) => {
                if cancel.is_cancelled() {
                    res = Err(e);
                } else {
                    eprintln!("[{id}] inspeção não concluída: {e:#}");
                }
                break;
            }
        }
    }
    if let Some(i) = inspection.as_mut() {
        i.corrected = corrected;
    }
    match res {
        Ok(desc) => {
            app.update(id, true, |p| {
                if let Some(c) = p.clips.iter_mut().find(|c| c.index == idx) {
                    c.status = "done".into();
                    c.progress = 1.0;
                    c.rev += 1;
                    c.framing_desc = desc;
                    c.beats = clip.beats.clone();
                    c.inspection = inspection;
                    c.finished = crate::state::now();
                }
            });
            if let Some(p) = app.get(id)
                && let Some(c) = p.clips.iter().find(|c| c.index == idx)
                && let Err(e) = archive(dir, c, &p)
            {
                eprintln!("[{id}] a versão do clipe não foi guardada: {e:#}");
            }
            Ok(())
        }
        Err(e) => {
            let msg = format!("{e:#}");
            app.update(id, true, |p| {
                if let Some(c) = p.clips.iter_mut().find(|c| c.index == idx) {
                    c.status = "error".into();
                    c.error = Some(msg);
                }
            });
            if cancel.is_cancelled() {
                return Err(e);
            }
            // Um clipe com erro não interrompe os demais em lote
            if batch.is_some() { Ok(()) } else { Err(e) }
        }
    }
}

async fn run_clip(app: &App, id: &str, idx: u32, cancel: &CancellationToken) -> Result<()> {
    let dir = App::project_dir(id);
    app.update(id, true, |p| {
        p.status = "running".into();
        p.error = None;
    });
    let src = find_source(&dir).context("vídeo de origem não encontrado")?;
    let info = proc::probe(&src).await?;
    let transcript: Transcript = tokio::fs::read(dir.join("transcript.json"))
        .await
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let text = transcript.text_between(
        app.get(id)
            .and_then(|p| p.clips.iter().find(|c| c.index == idx).map(|c| c.start))
            .unwrap_or(0.0),
        app.get(id)
            .and_then(|p| p.clips.iter().find(|c| c.index == idx).map(|c| c.end))
            .unwrap_or(0.0),
    );
    app.update(id, false, |p| {
        if let Some(c) = p.clips.iter_mut().find(|c| c.index == idx) {
            c.text = text;
        }
    });
    let project = app.get(id).context("projeto não existe")?;
    let (cfg, _) = project_config(app, &project)?;
    if let Some(c) = project.clips.iter().find(|c| c.index == idx)
        && c.planned_by.is_empty()
        && !project.channel.is_empty()
    {
        let mut one = [c.clone()];
        plan_edits(app, id, &cfg, &mut one, &transcript, &dir, cancel).await?;
        let [new] = one;
        app.update(id, true, |p| {
            if let Some(c) = p.clips.iter_mut().find(|c| c.index == idx) {
                c.beats = new.beats;
                c.planned_by = new.planned_by;
            }
        });
    }
    render_one(app, id, idx, &src, &info, &transcript, &dir, cancel, None).await
}

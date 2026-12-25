//! Operações do app, usadas igualmente pela interface (HTTP) e pelo agente.

use crate::channels::{self, Reference};
use crate::state::{App, Candidate, Clip, Job, Project, now};
use crate::{learn, pipeline};
use anyhow::{Context, Result, ensure};

pub fn is_link(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

/// Prepara um projeto novo e a pasta dele (dentro do canal, se houver um).
pub fn prepare_project(
    app: &App,
    channel: &str,
    title: &str,
    source: &str,
    structure: String,
) -> Result<Project> {
    let id = crate::new_id();
    let dir = if channel.is_empty() {
        crate::paths::projects_dir().join(&id)
    } else {
        channels::dir(channel)?.join("projects").join(&id)
    };
    std::fs::create_dir_all(&dir)?;
    App::register_dir(&id, dir);
    let p = Project {
        id,
        title: title.into(),
        source: source.into(),
        created: now(),
        status: "queued".into(),
        stage: "Na fila".into(),
        structure,
        channel: channel.into(),
        ..Default::default()
    };
    app.insert(p.clone());
    if !channel.is_empty() {
        channels::log(
            channel,
            "projeto",
            serde_json::json!({"acao":"criado","projeto":p.id,"titulo":title}),
        );
    }
    Ok(p)
}

fn enqueue_task(app: &App, job: Job, channel: &str, label: String) -> Result<()> {
    let key = pipeline::task_key(&job);
    let busy = app
        .tasks
        .lock()
        .unwrap()
        .get(&key)
        .is_some_and(|t| t.status == "queued" || t.status == "running");
    ensure!(!busy, "este trabalho já está em andamento");
    app.task(&key, |t| {
        t.channel = channel.into();
        t.label = label;
        t.stage = "Na fila".into();
        t.progress = 0.0;
        t.status = "queued".into();
        t.error = None;
    });
    app.enqueue(job);
    Ok(())
}

pub fn study(app: &App, channel: &str, r: &Reference) -> Result<()> {
    enqueue_task(
        app,
        Job::Study(channel.into(), r.id.clone()),
        channel,
        format!("Estudando \"{}\"", r.title),
    )
}

pub fn add_reference_link(app: &App, channel: &str, url: &str) -> Result<Reference> {
    let url = url.trim();
    ensure!(
        is_link(url),
        "Cole um link válido (começando com https://)."
    );
    let r = channels::new_reference(channel, url, url)?;
    study(app, channel, &r)?;
    Ok(r)
}

pub fn restudy(app: &App, channel: &str, id: &str) -> Result<()> {
    let mut r = channels::reference(channel, id)?;
    // Um estudo interrompido continua de onde parou; um completo refaz o que depende de IA.
    // A transcrição e o vídeo são sempre reaproveitados.
    if r.status == "done" {
        r.study = None;
        r.seen = None;
    }
    r.status = "queued".into();
    r.error = None;
    study(app, channel, &r)?;
    channels::save_reference(channel, &r)
}

pub fn make_molde(app: &App, channel: &str) -> Result<()> {
    let ready = channels::references(channel)
        .iter()
        .filter(|r| r.measured.is_some())
        .count();
    let waiting = channels::references(channel)
        .iter()
        .filter(|r| r.status == "queued" || r.status == "running")
        .count();
    ensure!(
        ready + waiting > 0,
        "Adicione pelo menos uma referência ao canal."
    );
    enqueue_task(
        app,
        Job::Molde(channel.into()),
        channel,
        "Criando o molde do canal".into(),
    )
}

/// Aprova, rejeita ou ajusta um corte sugerido.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct Decision {
    /// "approved", "rejected" ou "" (volta a esperar)
    pub decision: Option<String>,
    pub reason: String,
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub title: Option<String>,
}

pub fn decide(app: &App, project: &str, index: u32, d: Decision) -> Result<Candidate> {
    let p = app.get(project).context("projeto não encontrado")?;
    ensure!(
        p.status != "running" && p.status != "queued",
        "espere o processamento atual terminar"
    );
    let mut c = p
        .candidates
        .iter()
        .find(|c| c.index == index)
        .cloned()
        .context("corte não encontrado")?;
    let (a, b) = (d.start.unwrap_or(c.start), d.end.unwrap_or(c.end));
    let limit = if p.duration > 0.0 {
        p.duration
    } else {
        f64::MAX
    };
    ensure!(
        a.is_finite() && b.is_finite() && a >= 0.0 && b > a + 1.0 && b - a <= 600.0 && a < limit,
        "tempos inválidos"
    );
    let moved = (a - c.start).abs() > 0.01 || (b - c.end).abs() > 0.01;
    c.start = a;
    c.end = b.min(limit);
    if moved && let Some(t) = transcript(project) {
        c.text = t.text_between(c.start, c.end);
    }
    if let Some(t) = d
        .title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
    {
        c.title = t.chars().take(120).collect();
    }
    if let Some(x) = d.decision {
        ensure!(
            ["", "approved", "rejected"].contains(&x.as_str()),
            "decisão desconhecida"
        );
        c.decision = x;
        c.reject_reason = d.reason.trim().chars().take(300).collect();
        if !c.decision.is_empty() {
            learn::decided(&p.channel, project, &c);
        }
    }
    app.update(project, true, |p| {
        if let Some(x) = p.candidates.iter_mut().find(|x| x.index == index) {
            *x = c.clone();
        }
    });
    Ok(c)
}

pub fn transcript(project: &str) -> Option<crate::transcribe::Transcript> {
    channels::read_json(&App::project_dir(project).join("transcript.json"))
}

pub fn produce(app: &App, project: &str) -> Result<usize> {
    let p = app.get(project).context("projeto não encontrado")?;
    ensure!(
        p.status != "running" && p.status != "queued",
        "espere o processamento atual terminar"
    );
    let n = p
        .candidates
        .iter()
        .filter(|c| c.decision == "approved")
        .count();
    ensure!(n > 0, "Aprove pelo menos um corte antes de produzir.");
    app.update(project, true, |p| {
        p.status = "queued".into();
        p.stage = "Na fila".into();
        p.progress = 0.0;
        p.error = None;
    });
    app.enqueue(Job::Produce(project.into()));
    Ok(n)
}

/// Altera um clipe pronto e o coloca para gerar de novo. A mudança vira feedback do canal.
pub fn edit_clip(app: &App, project: &str, index: u32, f: impl FnOnce(&mut Clip)) -> Result<()> {
    let p = app.get(project).context("projeto não encontrado")?;
    ensure!(
        p.status != "running" && p.status != "queued",
        "aguarde o processamento atual terminar"
    );
    let old = p
        .clips
        .iter()
        .find(|c| c.index == index)
        .cloned()
        .context("clipe não encontrado")?;
    let mut new = old.clone();
    f(&mut new);
    ensure!(
        new.start.is_finite()
            && new.end.is_finite()
            && new.start >= 0.0
            && new.end > new.start
            && new.end - new.start <= 600.0,
        "tempos inválidos"
    );
    if p.duration > 0.0 {
        new.end = new.end.min(p.duration);
    }
    // Efeitos que ficaram fora do novo trecho saem
    if new.items.is_empty() {
        let (a, b) = (new.start, new.end);
        new.beats.retain(|x| x.t >= a && x.t < b - 0.3);
    }
    new.status = "pending".into();
    learn::clip_edited(&p.channel, project, &old, &new);
    app.update(project, true, |p| {
        if let Some(c) = p.clips.iter_mut().find(|c| c.index == index) {
            *c = new;
        }
        p.status = "queued".into();
        p.stage = "Na fila".into();
    });
    app.enqueue(Job::Clip(project.into(), index));
    Ok(())
}

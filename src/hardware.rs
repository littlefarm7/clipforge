//! O computador da pessoa e o que roda nele: uma resposta simples para "esta IA funciona aqui?".

use crate::models::ModelInfo;
use crate::paths;
use serde::Serialize;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Machine {
    pub ram_gb: f64,
    pub cpu: String,
    pub cores: usize,
    pub avx2: bool,
    /// Só informação: o llama.cpp do pacote usa o processador
    pub gpu: String,
    pub disk_gb: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Fit {
    /// "bem", "devagar" ou "nao"
    pub level: &'static str,
    pub why: String,
}

fn run(p: &str, args: &[&str]) -> Option<String> {
    let mut c = crate::face::std_command(p);
    let o = c
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !s.is_empty()).then_some(s)
}

fn cpu_name() -> String {
    let raw = if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split_once(':'))
                .map(|x| x.1.trim().to_string())
        })
    } else if cfg!(target_os = "macos") {
        run("sysctl", &["-n", "machdep.cpu.brand_string"])
    } else {
        ps("(Get-CimInstance Win32_Processor | Select-Object -First 1).Name")
    };
    raw.unwrap_or_default()
        .replace("(R)", "")
        .replace("(TM)", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn ps(cmd: &str) -> Option<String> {
    run(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", cmd],
    )
}

fn gpu_name() -> String {
    if let Some(s) = run(
        "nvidia-smi",
        &["--query-gpu=name,memory.total", "--format=csv,noheader"],
    ) {
        return s.lines().next().unwrap_or("").to_string();
    }
    let s = if cfg!(target_os = "linux") {
        run("lspci", &[]).and_then(|s| {
            s.lines()
                .find(|l| l.contains("VGA") || l.contains("3D controller"))
                .and_then(|l| l.split_once(": "))
                .map(|x| x.1.to_string())
        })
    } else if cfg!(target_os = "macos") {
        // Nos Macs com chip Apple a placa faz parte do processador
        None
    } else {
        ps("(Get-CimInstance Win32_VideoController | Select-Object -First 1).Name")
    };
    s.unwrap_or_default().chars().take(90).collect()
}

/// Lido uma vez por execução (o espaço em disco é sempre atual).
pub fn machine() -> Machine {
    static M: std::sync::OnceLock<Machine> = std::sync::OnceLock::new();
    let mut m = M
        .get_or_init(|| Machine {
            ram_gb: (paths::total_ram_gb() * 10.0).round() / 10.0,
            cpu: cpu_name(),
            cores: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1),
            avx2: paths::cpu_has_avx2(),
            gpu: gpu_name(),
            disk_gb: None,
        })
        .clone();
    m.disk_gb = free_space(&paths::models_root()).map(|b| b as f64 / 1e9);
    m
}

/// Espaço livre no disco da pasta, em bytes.
pub fn free_space(p: &std::path::Path) -> Option<u64> {
    let mut d = p;
    while !d.exists() {
        d = d.parent()?;
    }
    fs4::available_space(d).ok()
}

/// Memória que o modelo precisa: o arquivo inteiro, a conversa e o próprio programa.
fn need_gb(size_mb: u32) -> f64 {
    size_mb as f64 / 1000.0 * 1.25 + 0.9
}

/// Avalia se um modelo de linguagem funciona neste computador.
pub fn fit(m: &Machine, i: &ModelInfo, installed: bool) -> Fit {
    let need = need_gb(i.size_mb);
    let size = i.size_mb as f64 / 1000.0;
    let n = |v: f64| format!("{v:.1}").replace('.', ",");
    if !installed && m.disk_gb.is_some_and(|d| d < size * 1.05) {
        return Fit {
            level: "nao",
            why: format!(
                "Falta espaço: precisa de {} GB e há {} GB livres.",
                n(size),
                n(m.disk_gb.unwrap_or(0.0))
            ),
        };
    }
    if m.ram_gb <= 0.0 {
        return Fit {
            level: "devagar",
            why: format!("Precisa de cerca de {} GB de memória livre.", n(need)),
        };
    }
    // O sistema e os programas abertos também ocupam memória
    if need > m.ram_gb - 2.0 {
        return Fit {
            level: "nao",
            why: format!(
                "Precisa de cerca de {} GB de memória; este computador tem {}.",
                n(need + 2.0),
                n(m.ram_gb)
            ),
        };
    }
    let strong = strong(m);
    if crate::llm::always_thinks(i.file) {
        return Fit {
            level: "devagar",
            why: "Pensa muito antes de responder: cada vídeo leva bem mais tempo.".into(),
        };
    }
    if need > m.ram_gb * 0.7 {
        return Fit {
            level: "devagar",
            why: "Cabe na memória, mas com pouca folga. Feche outros programas antes de usar."
                .into(),
        };
    }
    if !strong && i.size_mb > 5000 {
        return Fit {
            level: "devagar",
            why: format!(
                "Funciona, mas o processador ({} núcleos) leva alguns minutos por etapa.",
                m.cores
            ),
        };
    }
    Fit {
        level: "bem",
        why: if strong || i.size_mb < 3000 {
            "Boa folga de memória e processador adequado."
        } else {
            "Boa folga de memória. Um vídeo longo pode levar alguns minutos."
        }
        .into(),
    }
}

fn strong(m: &Machine) -> bool {
    m.cpu.starts_with("Apple") || (m.avx2 && m.cores >= 8)
}

/// O conjunto ideal para o computador: o melhor nível que a memória e o disco comportam.
pub fn best_tier(m: &Machine) -> &'static str {
    let mut id = crate::models::recommended_tier(m.ram_gb);
    // Memória sobrando não basta: o maior modelo fica lento num processador simples
    if id == "best" && !strong(m) {
        id = "balanced";
    }
    if let Some(d) = m.disk_gb {
        let fits = |id: &str| {
            crate::models::tiers()
                .iter()
                .any(|t| t.id == id && t.size_mb as f64 / 1000.0 * 1.1 < d)
        };
        while !fits(id) {
            id = match id {
                "best" => "balanced",
                "balanced" => "fast",
                "fast" => "mini",
                _ => break,
            };
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(ram: f64, cores: usize, disk: f64) -> Machine {
        Machine {
            ram_gb: ram,
            cores,
            avx2: true,
            disk_gb: Some(disk),
            ..Default::default()
        }
    }

    fn model(id: &str) -> ModelInfo {
        crate::models::llm_catalog()
            .into_iter()
            .find(|m| m.id == id)
            .unwrap()
    }

    #[test]
    fn diz_o_que_roda_em_cada_computador() {
        let (small, big) = (model("qwen3-4b-2507"), model("gemma4-12b"));
        assert_eq!(fit(&pc(8.0, 4, 100.0), &small, false).level, "bem");
        assert_eq!(fit(&pc(8.0, 4, 100.0), &big, false).level, "nao");
        assert_eq!(fit(&pc(32.0, 16, 100.0), &big, false).level, "bem");
        assert_eq!(fit(&pc(32.0, 4, 100.0), &big, false).level, "devagar");
        assert_eq!(fit(&pc(4.0, 4, 100.0), &small, false).level, "nao");
    }

    #[test]
    fn sem_espaco_nao_baixa_mas_o_instalado_continua() {
        let m = model("gemma4-e4b");
        let f = fit(&pc(32.0, 16, 2.0), &m, false);
        assert_eq!(f.level, "nao");
        assert!(f.why.contains("Falta espaço"));
        assert_eq!(fit(&pc(32.0, 16, 2.0), &m, true).level, "bem");
        assert_eq!(best_tier(&pc(32.0, 16, 100.0)), "best");
        assert_eq!(best_tier(&pc(32.0, 16, 4.0)), "fast");
        // O recomendado nunca é um modelo que "roda devagar"
        for (ram, cores) in [
            (4.5, 2),
            (6.0, 4),
            (6.4, 4),
            (8.0, 4),
            (12.0, 4),
            (16.0, 4),
            (16.0, 8),
            (64.0, 24),
        ] {
            let c = pc(ram, cores, 200.0);
            let t = best_tier(&c);
            let t = crate::models::tiers()
                .into_iter()
                .find(|x| x.id == t)
                .unwrap();
            let i = crate::models::by_file("llm", t.llm_file).unwrap();
            assert_eq!(fit(&c, &i, false).level, "bem", "{ram} GB, {cores} núcleos");
        }
    }
}

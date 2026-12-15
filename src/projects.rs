//! The user's projects from the Gestionale, fetched through `claude -p` and cached for the day.
//!
//! A separate call because claude.ai connectors may still be connecting when `claude -p` starts:
//! here we can retry, and the analysis gets the list without depending on the connector.

use std::time::Duration;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::analyze::{ProjectRef, project_schema, run_claude};
use crate::config;

const GESTIONALE_TOOL: &str = "mcp__claude_ai_Gestionale__list_my_projects";
const ATTEMPTS: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_secs(10);

// claude.ai connectors are still "pending" when -p starts: ToolSearch waits for them,
// otherwise Claude answers that the tool is missing.
const PROMPT: &str = "Il connettore Gestionale è attivo ma all'avvio può essere ancora in connessione: se list_my_projects non è tra i tuoi tool, caricalo con ToolSearch (query \"select:mcp__claude_ai_Gestionale__list_my_projects\"), che aspetta i server in connessione. Poi chiama list_my_projects e restituisci tutti i progetti: per ognuno il nome del cliente come da Gestionale (customer), il nome del progetto (project_name), l'id (project_id) e short_name, il nome breve con cui in azienda si chiama quel cliente o prodotto (es. \"Acme\" invece di \"Acme Holding S.p.A.\"), adatto come nome di cartella. Se una delle cartelle esistenti elencate in fondo corrisponde, usa esattamente quel nome. Se il tool non è disponibile restituisci available=false e projects vuoto.\n\nCartelle esistenti: ";

#[derive(Serialize, Deserialize)]
struct Cache {
    date: String,
    projects: Vec<ProjectRef>,
}

#[derive(Deserialize)]
struct Fetched {
    available: bool,
    projects: Vec<ProjectRef>,
}

/// Today's cached list, else a fresh fetch, else yesterday's (or older) list rather than nothing.
pub fn my_projects() -> Vec<ProjectRef> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let cached = read_cache();
    if let Some(cache) = cached.as_ref().filter(|c| c.date == today) {
        return cache.projects.clone();
    }
    match fetch() {
        Ok(projects) => {
            write_cache(&Cache { date: today, projects: projects.clone() });
            projects
        }
        Err(err) => {
            crate::log(&format!("progetti dal Gestionale non disponibili: {err:#}"));
            cached.map(|c| c.projects).unwrap_or_default()
        }
    }
}

fn fetch() -> Result<Vec<ProjectRef>> {
    for attempt in 1..=ATTEMPTS {
        let prompt = format!("{PROMPT}{}", existing_folders().join(", "));
        let fetched: Fetched = serde_json::from_value(run_claude(&prompt, "", &schema(), GESTIONALE_TOOL)?)?;
        if fetched.available && !fetched.projects.is_empty() {
            return Ok(fetched.projects);
        }
        crate::log(&format!("Gestionale non ancora pronto (tentativo {attempt}/{ATTEMPTS})"));
        std::thread::sleep(RETRY_DELAY);
    }
    bail!("Gestionale non raggiungibile dopo {ATTEMPTS} tentativi")
}

/// Customer folders already in the archive, so short names stay the same over time.
fn existing_folders() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(config::meetings_root()) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|name| !name.starts_with('_') && !name.starts_with('.'))
        .collect()
}

fn read_cache() -> Option<Cache> {
    serde_json::from_slice(&std::fs::read(config::projects_cache()).ok()?).ok()
}

fn write_cache(cache: &Cache) {
    if let Ok(json) = serde_json::to_vec_pretty(cache) {
        let _ = std::fs::write(config::projects_cache(), json);
    }
}

fn schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "available": {"type": "boolean"},
            "projects": {"type": "array", "items": project_schema()}
        },
        "required": ["available", "projects"],
        "additionalProperties": false
    })
}

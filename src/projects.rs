//! Clients and their projects, from `clienti.json` in the app folder: written by hand or by a sync command.
//!
//! The sync command (setting `sync_command`, e.g. a Claude Code skill that reads a project management
//! system) runs through `claude -p` at most once a day and rewrites the file itself.

use std::process::Command;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::config;

/// Enough for a skill to read the projects and write the file; the skill's own `allowed-tools` grant the rest.
const SYNC_TOOLS: &str = "Skill,ToolSearch,Read,Write,Glob";

#[derive(Serialize, Deserialize, Clone)]
pub struct Client {
    /// What people call the client (e.g. "Acme" rather than "Acme Holding S.p.A."): the archive folder name.
    pub name: String,
    #[serde(default)]
    pub legal_name: Option<String>,
    #[serde(default)]
    pub projects: Vec<Project>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Project {
    pub name: String,
    #[serde(default)]
    pub id: Option<u64>,
}

#[derive(Serialize, Deserialize, Default)]
struct ClientsFile {
    /// Day of the last sync (YYYY-MM-DD); absent in a hand-written file.
    #[serde(default)]
    updated: Option<String>,
    #[serde(default)]
    clients: Vec<Client>,
}

/// The clients list, synced first when a sync command is set and today's sync hasn't run yet.
pub fn clients() -> Vec<Client> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let synced_today = read().updated.as_deref() == Some(today.as_str());
    if let Some(command) = config::sync_command().filter(|_| !synced_today)
        && let Err(err) = sync(&command)
    {
        crate::log(&format!("sincronizzazione clienti non riuscita, uso l'elenco esistente: {err:#}"));
    }
    read().clients
}

fn sync(command: &str) -> Result<()> {
    crate::log(&format!("sincronizzazione clienti con {command}"));
    // The file path goes as the argument, so a skill doesn't have to work out where the app keeps it.
    let prompt = format!("{command} {}", config::clients_file().display());
    let output = Command::new(config::tool("claude"))
        .args(["-p", &prompt, "--tools", SYNC_TOOLS, "--no-session-persistence"])
        .current_dir(config::meetings_root())
        .output()?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stdout).trim());
    }
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    if read().updated.as_deref() != Some(today.as_str()) {
        bail!("il comando non ha aggiornato {}: {}", config::clients_file().display(), String::from_utf8_lossy(&output.stdout).trim());
    }
    Ok(())
}

fn read() -> ClientsFile {
    let Ok(json) = std::fs::read(config::clients_file()) else {
        return ClientsFile::default();
    };
    serde_json::from_slice(&json).unwrap_or_else(|err| {
        crate::log(&format!("{} non valido: {err}", config::clients_file().display()));
        ClientsFile::default()
    })
}

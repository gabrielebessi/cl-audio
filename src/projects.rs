//! Clients and their projects, from `clienti.json` in the app folder: written by hand or by a sync command.
//!
//! The sync command (setting `sync_command`, e.g. a Claude Code skill that reads a project management
//! system) runs through `claude -p` at most once a day and rewrites the file itself.

use std::process::Command;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::{config, notifications};

/// Enough for a skill to read the projects and write the file; the skill's own `allowed-tools` grant the rest.
const VSCODE_BUNDLE_ID: &str = "com.microsoft.VSCode";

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
    let file = read();
    let Some(command) = config::sync_command().filter(|_| file.updated.as_deref() != Some(today.as_str())) else {
        return file.clients;
    };
    if let Err(err) = sync(&command) {
        crate::log(&format!("sincronizzazione clienti non riuscita, uso l'elenco esistente: {err:#}"));
        return file.clients;
    }
    read().clients
}

/// Opens clienti.json for editing, creating it with a sample client to fill in.
pub fn open_for_editing() {
    let file = config::clients_file();
    if !file.exists() {
        let sample = ClientsFile {
            updated: None,
            clients: vec![Client {
                name: "Nome della cartella del cliente".to_string(),
                legal_name: Some("Ragione sociale".to_string()),
                projects: vec![Project { name: "Nome del progetto".to_string(), id: None }],
            }],
        };
        if let Err(err) = write(&sample) {
            crate::log(&format!("{} non creato: {err:#}", file.display()));
            return;
        }
    }
    // VS Code when installed (plain JSON, no smart quotes), else the default text editor.
    let in_vscode = Command::new("/usr/bin/open").args(["-b", VSCODE_BUNDLE_ID]).arg(&file).status().is_ok_and(|s| s.success());
    if !in_vscode {
        let _ = Command::new("/usr/bin/open").arg("-t").arg(&file).spawn();
    }
}

/// "Sincronizza clienti ora" from the menu: runs in the background and reports with a notification.
pub fn sync_now() {
    let Some(command) = config::sync_command() else {
        notifications::notify("Nessun comando di sincronizzazione impostato: aggiungi sync_command in settings.json.", None);
        return;
    };
    std::thread::spawn(move || match sync(&command) {
        Ok(()) => {
            let clients = read().clients;
            let projects: usize = clients.iter().map(|c| c.projects.len()).sum();
            notifications::notify(&format!("Clienti sincronizzati: {} clienti, {projects} progetti.", clients.len()), None);
        }
        Err(err) => {
            crate::log(&format!("sincronizzazione clienti non riuscita: {err:#}"));
            notifications::notify("Sincronizzazione dei clienti non riuscita: dettagli nel log.", None);
        }
    });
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

fn write(file: &ClientsFile) -> Result<()> {
    std::fs::create_dir_all(config::clients_file().parent().unwrap())?;
    std::fs::write(config::clients_file(), serde_json::to_vec_pretty(file)?)?;
    Ok(())
}

fn read() -> ClientsFile {
    let Ok(json) = std::fs::read(config::clients_file()) else {
        return ClientsFile::default();
    };
    // TextEdit turns typed quotes into curly ones by default: accept them as plain quotes.
    let text = String::from_utf8_lossy(&json).replace(['“', '”'], "\"");
    serde_json::from_str(&text).unwrap_or_else(|err| {
        crate::log(&format!("{} non valido: {err}", config::clients_file().display()));
        notifications::notify(&format!("clienti.json non è valido ({err}): correggilo da «Modifica clienti e progetti…»."), None);
        ClientsFile::default()
    })
}

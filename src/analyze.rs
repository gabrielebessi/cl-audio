//! Summary, action items and project suggestion through `claude -p` with the user's own login.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config;

/// Read-only calendar search: the only tool the analysis may run (in -p mode everything else is denied).
/// Creating, changing or answering invites stays blocked.
const CALENDAR_TOOL: &str = "mcp__claude_ai_Microsoft_365__outlook_calendar_search";

const PROMPT: &str = r#"Ricevi su stdin la trascrizione automatica di una riunione Teams{of_company}, iniziata il {started}.
"{me}" è l'utente di questo Mac{works_at}. "Voce 1", "Voce 2"… sono i partecipanti collegati, separati automaticamente in base al timbro: possono essere clienti, fornitori o colleghi{of_company}. La separazione può sbagliare: la stessa persona può comparire come due voci, e un intervento brevissimo può finire alla voce sbagliata. Se compare "Teams" la separazione non è riuscita. La trascrizione può contenere errori di riconoscimento: correggi i nomi propri quando il contesto è chiaro, anche confrontandoli con i nomi dei clienti qui sotto.

0. Cerca l'evento del calendario Outlook di questa riunione con outlook_calendar_search (caricalo con ToolSearch; intervallo: lo stesso giorno, attorno all'orario di inizio). Se lo trovi usa oggetto e partecipanti per i passi successivi; se il tool non è disponibile o non c'è un evento, prosegui senza.

1. Scegli il cliente di cui si parla tra quelli elencati in fondo (client = il suo "name", copiato esattamente) e, se si capisce, il progetto tra i suoi (project = "name" del progetto, project_id = il suo "id"; altrimenti null). Un cliente può avere più progetti: scegli quello di cui si parla. Se nessun cliente è plausibile lascia client, project e project_id a null. In alternatives metti fino a 4 altre coppie cliente/progetto plausibili dello stesso elenco.
2. title: titolo breve della riunione (massimo 6 parole).
3. summary: riassunto in Markdown, sintetico, con sezioni "Contesto", "Punti discussi", "Decisioni" (ometti le sezioni vuote).
4. actions_ours: cosa deve fare {us}. actions_others: cosa devono fare cliente o terzi, con persona e azienda quando emergono.
5. speakers: per ogni etichetta "Voce N" presente nella trascrizione, il nome da mostrare. Usa i partecipanti dell'evento (escluso {me}) e gli indizi nel testo: saluti, nomi chiamati, ruoli, chi si prende un'attività. Se due voci sono chiaramente la stessa persona dai loro lo stesso nome. Formato: "Nome Cognome" (o solo il nome se il cognome non è noto); se non sei sicuro "Voce N (forse Nome)"; se non hai indizi lascia "Voce N".
Usa questi nomi anche in riassunto e attività. Non inventare responsabili né scadenze: se non sono detti, null. Scrivi tutto in italiano.

Clienti e progetti (JSON):
"#;

#[derive(Serialize, Deserialize, Clone)]
pub struct ProjectRef {
    /// A client's `name` in clienti.json: the archive folder.
    pub client: String,
    pub project: Option<String>,
    pub project_id: Option<u64>,
}

#[derive(Serialize, Deserialize)]
pub struct Action {
    pub task: String,
    pub owner: Option<String>,
    #[serde(default)]
    pub company: Option<String>,
    pub due: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Speaker {
    /// The label in the transcript, e.g. "Voce 2".
    pub voice: String,
    pub name: String,
}

#[derive(Serialize, Deserialize)]
pub struct Analysis {
    pub title: String,
    pub client: Option<String>,
    pub project: Option<String>,
    pub project_id: Option<u64>,
    pub project_reason: String,
    pub alternatives: Vec<ProjectRef>,
    pub summary: String,
    pub actions_ours: Vec<Action>,
    pub actions_others: Vec<Action>,
    #[serde(default)]
    pub speakers: Vec<Speaker>,
}

#[derive(Deserialize)]
struct ClaudeOutput {
    structured_output: Option<serde_json::Value>,
    result: Option<String>,
}

/// `started` is the meeting folder name, e.g. "2026-12-15 1036".
pub fn analyze(transcript: &str, started: &str) -> Result<Analysis> {
    let clients = crate::projects::clients();
    let company = config::company();
    let prompt = PROMPT
        .replace("{started}", started)
        .replace("{me}", &config::my_name())
        .replace("{of_company}", &company.as_ref().map_or(String::new(), |c| format!(" di {c}")))
        .replace("{works_at}", &company.as_ref().map_or(String::new(), |c| format!(", che lavora in {c}")))
        .replace("{us}", &company.unwrap_or_else(|| "l'utente e la sua azienda".to_string()))
        + &serde_json::to_string(&clients)?;
    Ok(serde_json::from_value(run_claude(&prompt, transcript, &schema(), CALENDAR_TOOL)?)?)
}

/// Runs `claude -p` with `stdin` piped in and returns the output validated against `schema`.
/// `allowed_tools` are the only tools it may run, beyond ToolSearch to load them.
pub fn run_claude(prompt: &str, stdin: &str, schema: &serde_json::Value, allowed_tools: &str) -> Result<serde_json::Value> {
    let mut child = Command::new(config::tool("claude"))
        .args(["-p", prompt, "--output-format", "json", "--json-schema", &schema.to_string()])
        .args(["--tools", "ToolSearch", "--allowedTools", allowed_tools, "--no-session-persistence"])
        .current_dir(config::meetings_root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("avvio di claude")?;
    child.stdin.take().unwrap().write_all(stdin.as_bytes())?;
    let output = child.wait_with_output()?;

    let parsed: ClaudeOutput = serde_json::from_slice(&output.stdout)
        .with_context(|| format!("risposta di claude non leggibile: {}", String::from_utf8_lossy(&output.stderr).trim()))?;
    match parsed.structured_output {
        Some(value) => Ok(value),
        None => bail!("claude non ha restituito il risultato: {}", parsed.result.unwrap_or_default()),
    }
}

fn schema() -> serde_json::Value {
    let nullable_string = serde_json::json!({"type": ["string", "null"]});
    let action = |with_company: bool| {
        let mut properties = serde_json::json!({"task": {"type": "string"}, "owner": nullable_string, "due": nullable_string});
        let mut required = vec!["task", "owner", "due"];
        if with_company {
            properties["company"] = nullable_string.clone();
            required.push("company");
        }
        serde_json::json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
    };
    serde_json::json!({
        "type": "object",
        "properties": {
            "title": {"type": "string"},
            "client": nullable_string,
            "project": nullable_string,
            "project_id": {"type": ["integer", "null"]},
            "project_reason": {"type": "string"},
            "alternatives": {"type": "array", "items": project_schema()},
            "summary": {"type": "string"},
            "actions_ours": {"type": "array", "items": action(false)},
            "actions_others": {"type": "array", "items": action(true)},
            "speakers": {"type": "array", "items": {
                "type": "object",
                "properties": {"voice": {"type": "string"}, "name": {"type": "string"}},
                "required": ["voice", "name"],
                "additionalProperties": false
            }}
        },
        "required": ["title", "client", "project", "project_id", "project_reason", "alternatives", "summary", "actions_ours", "actions_others", "speakers"],
        "additionalProperties": false
    })
}

fn project_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "client": {"type": "string"},
            "project": {"type": ["string", "null"]},
            "project_id": {"type": ["integer", "null"]}
        },
        "required": ["client", "project", "project_id"],
        "additionalProperties": false
    })
}

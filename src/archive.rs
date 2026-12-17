//! Writes summary and action items, then moves the meeting into <Cliente>/<data ora - titolo>/.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::analyze::{Action, Analysis, ProjectRef};
use crate::todo::TodoList;
use crate::{config, dialogs, projects, transcribe};

pub const SUMMARY_FILE: &str = "riassunto.md";
pub const ACTIONS_FILE: &str = "attivita.md";
pub const META_FILE: &str = "meta.json";

/// `dir` is named after the start time ("2026-12-14 1530"), see controller.
pub fn archive(dir: &Path, analysis: &Analysis) -> Result<PathBuf> {
    let started = started(dir);
    let project = confirm_project(analysis);

    name_voices(&dir.join(transcribe::TRANSCRIPT_FILE), analysis)?;
    std::fs::write(dir.join(SUMMARY_FILE), summary_markdown(&started, project.as_ref(), analysis))?;
    std::fs::write(dir.join(ACTIONS_FILE), actions_markdown(&started, analysis))?;
    let meta = serde_json::json!({"started": started, "project": project, "analysis": analysis});
    std::fs::write(dir.join(META_FILE), serde_json::to_string_pretty(&meta)?)?;

    move_meeting(dir, project.as_ref(), &format!("{started} - {}", sanitize(&analysis.title)))
}

/// Without Claude: the user picks the client from clienti.json; the actions are the ones written by hand.
pub fn archive_plain(dir: &Path, list: &TodoList) -> Result<PathBuf> {
    let started = started(dir);
    let project = choose_project("In quale cliente archivio la riunione?", all_projects(), config::UNSORTED_FOLDER);
    let (ours, others) = list.kept();
    if !ours.is_empty() || !others.is_empty() {
        std::fs::write(dir.join(ACTIONS_FILE), format!("# Attività ({started})\n\n{}", actions_sections(&ours, &others)))?;
    }
    let meta = serde_json::json!({"started": started, "project": project});
    std::fs::write(dir.join(META_FILE), serde_json::to_string_pretty(&meta)?)?;
    move_meeting(dir, project.as_ref(), &started)
}

fn started(dir: &Path) -> String {
    dir.file_name().unwrap().to_string_lossy().to_string()
}

/// Into <root>/<cliente>/<name>, or "_Da smistare" without a project.
fn move_meeting(dir: &Path, project: Option<&ProjectRef>, name: &str) -> Result<PathBuf> {
    let client_folder = project.map_or(config::UNSORTED_FOLDER.to_string(), |p| sanitize(&p.client));
    let target = unique_path(&config::meetings_root().join(client_folder).join(name));
    std::fs::create_dir_all(target.parent().unwrap())?;
    std::fs::rename(dir, &target)?;
    Ok(target)
}

/// Replaces the "Voce N" labels with the names Claude found; the label stays where there is no name.
fn name_voices(transcript: &Path, analysis: &Analysis) -> Result<()> {
    let mut text = std::fs::read_to_string(transcript)?;
    for speaker in &analysis.speakers {
        // Matching "] Voce 1:**" keeps "Voce 1" from also matching "Voce 10".
        text = text.replace(&format!("] {}:**", speaker.voice), &format!("] {}:**", speaker.name));
    }
    std::fs::write(transcript, text)?;
    Ok(())
}

/// Suggested project first, then the alternatives; cancelling leaves the meeting unsorted.
fn confirm_project(analysis: &Analysis) -> Option<ProjectRef> {
    let suggested = analysis.client.as_ref().map(|client| ProjectRef {
        client: client.clone(),
        project: analysis.project.clone(),
        project_id: analysis.project_id,
    });
    let candidates: Vec<ProjectRef> = suggested.into_iter().chain(analysis.alternatives.iter().cloned()).collect();
    let prompt = format!("«{}»\nProgetto suggerito ({}). Confermi?", analysis.title, analysis.project_reason);
    let default = candidates.first().map_or(config::UNSORTED_FOLDER.to_string(), label);
    choose_project(&prompt, candidates, &default)
}

/// Cancelling, or choosing "_Da smistare", leaves the meeting unsorted.
fn choose_project(prompt: &str, candidates: Vec<ProjectRef>, default: &str) -> Option<ProjectRef> {
    let mut options: Vec<String> = candidates.iter().map(label).collect();
    options.push(config::UNSORTED_FOLDER.to_string());
    let choice = dialogs::choose(prompt, &options, default)?;
    candidates.into_iter().find(|p| label(p) == choice)
}

/// Every client of clienti.json, one entry per project (or the bare client when it has none).
fn all_projects() -> Vec<ProjectRef> {
    let mut all = Vec::new();
    for client in projects::clients() {
        if client.projects.is_empty() {
            all.push(ProjectRef { client: client.name.clone(), project: None, project_id: None });
        }
        for project in &client.projects {
            all.push(ProjectRef { client: client.name.clone(), project: Some(project.name.clone()), project_id: project.id });
        }
    }
    all
}

fn summary_markdown(started: &str, project: Option<&ProjectRef>, analysis: &Analysis) -> String {
    let project_line = project.map_or("da smistare".to_string(), label);
    format!("# {}\n\n**Data:** {started}  \n**Progetto:** {project_line}\n\n{}\n", analysis.title, analysis.summary.trim())
}

fn actions_markdown(started: &str, analysis: &Analysis) -> String {
    format!("# Attività — {} ({started})\n\n{}", analysis.title, actions_sections(&analysis.actions_ours, &analysis.actions_others))
}

/// "## <azienda>" and "## Cliente e terzi" with their checklists; also used for the live list.
pub fn actions_sections(ours: &[Action], others: &[Action]) -> String {
    let us = config::company().unwrap_or_else(|| "Noi".to_string());
    let mut out = format!("## {us}\n\n");
    push_actions(&mut out, ours);
    out.push_str("\n## Cliente e terzi\n\n");
    push_actions(&mut out, others);
    out
}

/// "Acme — Portale clienti", or just "Acme" when the project isn't known.
fn label(project: &ProjectRef) -> String {
    match &project.project {
        Some(name) => format!("{} — {name}", project.client),
        None => project.client.clone(),
    }
}

fn push_actions(out: &mut String, actions: &[Action]) {
    if actions.is_empty() {
        out.push_str("_Nessuna_\n");
    }
    for action in actions {
        out.push_str(&format!("- [{}] {}", if action.done { "x" } else { " " }, action.task));
        let who: Vec<&str> = [action.owner.as_deref(), action.company.as_deref()].into_iter().flatten().collect();
        if !who.is_empty() {
            out.push_str(&format!(" — **{}**", who.join(", ")));
        }
        if let Some(due) = &action.due {
            out.push_str(&format!(" (entro {due})"));
        }
        out.push('\n');
    }
}

/// Folder names: no path separators or characters Finder dislikes.
fn sanitize(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| *c != ':').map(|c| if matches!(c, '/' | '\\') { '-' } else { c }).collect();
    cleaned.trim().trim_matches('.').to_string()
}

fn unique_path(path: &Path) -> PathBuf {
    let mut candidate = path.to_path_buf();
    let mut n = 2;
    while candidate.exists() {
        candidate = PathBuf::from(format!("{} ({n})", path.display()));
        n += 1;
    }
    candidate
}

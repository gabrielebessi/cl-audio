//! Writes summary and action items, then moves the meeting into <Cliente>/<data ora - titolo>/.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::analyze::{Action, Analysis, ProjectRef};
use crate::{config, dialogs, transcribe};

pub const SUMMARY_FILE: &str = "riassunto.md";
pub const ACTIONS_FILE: &str = "attivita.md";
pub const META_FILE: &str = "meta.json";

/// `dir` is named after the start time ("2026-12-14 1530"), see controller.
pub fn archive(dir: &Path, analysis: &Analysis) -> Result<PathBuf> {
    let started = dir.file_name().unwrap().to_string_lossy().to_string();
    let project = confirm_project(analysis);
    let customer_folder = project.as_ref().map_or(config::UNSORTED_FOLDER.to_string(), |p| sanitize(&p.short_name));

    name_voices(&dir.join(transcribe::TRANSCRIPT_FILE), analysis)?;
    std::fs::write(dir.join(SUMMARY_FILE), summary_markdown(&started, project.as_ref(), analysis))?;
    std::fs::write(dir.join(ACTIONS_FILE), actions_markdown(&started, analysis))?;
    let meta = serde_json::json!({"started": started, "project": project, "analysis": analysis});
    std::fs::write(dir.join(META_FILE), serde_json::to_string_pretty(&meta)?)?;

    let target = unique_path(&config::meetings_root().join(customer_folder).join(format!("{started} - {}", sanitize(&analysis.title))));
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
    let suggested = match (&analysis.customer, &analysis.short_name, &analysis.project_name) {
        (Some(customer), Some(short_name), Some(project_name)) => Some(ProjectRef {
            customer: customer.clone(),
            short_name: short_name.clone(),
            project_name: project_name.clone(),
            project_id: analysis.project_id,
        }),
        _ => None,
    };
    let candidates: Vec<ProjectRef> = suggested.into_iter().chain(analysis.alternatives.iter().cloned()).collect();
    let label = |p: &ProjectRef| format!("{} — {}", p.short_name, p.project_name);
    let mut options: Vec<String> = candidates.iter().map(label).collect();
    options.push(config::UNSORTED_FOLDER.to_string());

    let prompt = format!("«{}»\nProgetto suggerito ({}). Confermi?", analysis.title, analysis.project_reason);
    let choice = dialogs::choose(&prompt, &options, &options[0])?;
    candidates.into_iter().find(|p| label(p) == choice)
}

fn summary_markdown(started: &str, project: Option<&ProjectRef>, analysis: &Analysis) -> String {
    let project_line = project.map_or("da smistare".to_string(), |p| format!("{} — {} ({})", p.short_name, p.project_name, p.customer));
    format!("# {}\n\n**Data:** {started}  \n**Progetto:** {project_line}\n\n{}\n", analysis.title, analysis.summary.trim())
}

fn actions_markdown(started: &str, analysis: &Analysis) -> String {
    let mut out = format!("# Attività — {} ({started})\n\n## Dieffetech\n\n", analysis.title);
    push_actions(&mut out, &analysis.actions_dieffetech);
    out.push_str("\n## Cliente e terzi\n\n");
    push_actions(&mut out, &analysis.actions_others);
    out
}

fn push_actions(out: &mut String, actions: &[Action]) {
    if actions.is_empty() {
        out.push_str("_Nessuna_\n");
    }
    for action in actions {
        out.push_str(&format!("- [ ] {}", action.task));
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

//! After a meeting: transcription → analysis (unless turned off) → archive. Each step can be rerun on the same folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;

use crate::{analyze, archive, config, live, notifications, transcribe};

pub fn process(dir: &Path) -> Result<PathBuf> {
    crate::log(&format!("elaborazione di {}", dir.display()));
    let transcript = transcribe::transcribe(dir)?;
    let started = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
    let list = live::saved_list(dir);
    let target = if config::claude_analysis() {
        let mut analysis = analyze::analyze(&transcript, &started, &list)?;
        // The user's own items come first and exactly as written: Claude was told to leave them out.
        let (ours, others) = list.mine();
        analysis.actions_ours.splice(0..0, ours);
        analysis.actions_others.splice(0..0, others);
        live::remove_files(dir);
        archive::archive(dir, &analysis)?
    } else {
        live::remove_files(dir);
        archive::archive_plain(dir, &list)?
    };
    crate::log(&format!("archiviata in {}", target.display()));
    Ok(target)
}

/// Folders being recorded or processed right now: "Rielabora" must not touch them.
static BUSY: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// Marks a folder as in use; false if someone already holds it.
pub fn claim(dir: &Path) -> bool {
    let mut busy = BUSY.lock().unwrap();
    let set = busy.get_or_insert_with(HashSet::new);
    let claimed = set.insert(dir.to_path_buf());
    write_busy_file(set);
    claimed
}

fn release(dir: &Path) {
    if let Some(set) = BUSY.lock().unwrap().as_mut() {
        set.remove(dir);
        write_busy_file(set);
    }
}

/// One folder per line, for bundle.sh: it must not replace the app while it records or processes.
fn write_busy_file(set: &HashSet<PathBuf>) {
    let lines: Vec<String> = set.iter().map(|p| p.display().to_string()).collect();
    if let Err(err) = std::fs::write(config::busy_file(), lines.join("\n")) {
        crate::log(&format!("{} non scritto: {err}", config::busy_file().display()));
    }
}

/// Runs in the background on a claimed folder; on failure it stays in "_In lavorazione" for a retry.
pub fn process_in_background(dir: PathBuf) {
    std::thread::spawn(move || {
        match process(&dir) {
            Ok(target) => notifications::notify(&archived_message(&target), Some(&target)),
            Err(err) => {
                crate::log(&format!("elaborazione fallita per {}: {err:#}", dir.display()));
                notifications::notify("Elaborazione non riuscita: la registrazione è in \"_In lavorazione\". Usa \"Rielabora\" dal menu.", Some(&dir));
            }
        }
        release(&dir);
    });
}

/// "Acme › 2026-12-15 1036 - Titolo": readable, unlike the full path.
fn archived_message(target: &Path) -> String {
    let name = |p: Option<&Path>| p.and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    format!("Riunione archiviata in {} › {}. Clicca per aprirla.", name(target.parent()), name(Some(target)))
}

/// Retries every leftover folder that nobody is using.
pub fn retry_pending() {
    let pending = pending_folders();
    if pending.is_empty() {
        notifications::notify("Nessuna registrazione in sospeso.", None);
    }
    for dir in pending {
        if claim(&dir) {
            process_in_background(dir);
        }
    }
}

/// Folders left in "_In lavorazione" by a failed run or a crash.
fn pending_folders() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(crate::config::processing_root()) else {
        return Vec::new();
    };
    entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}

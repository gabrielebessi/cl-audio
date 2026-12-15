//! After a meeting: transcription → analysis → archive. Each step can be rerun on the same folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;

use crate::{analyze, archive, notifications, transcribe};

pub fn process(dir: &Path) -> Result<PathBuf> {
    crate::log(&format!("elaborazione di {}", dir.display()));
    let transcript = transcribe::transcribe(dir)?;
    let started = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
    let analysis = analyze::analyze(&transcript, &started)?;
    let target = archive::archive(dir, &analysis)?;
    crate::log(&format!("archiviata in {}", target.display()));
    Ok(target)
}

/// Folders being recorded or processed right now: "Rielabora" must not touch them.
static BUSY: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// Marks a folder as in use; false if someone already holds it.
pub fn claim(dir: &Path) -> bool {
    BUSY.lock().unwrap().get_or_insert_with(HashSet::new).insert(dir.to_path_buf())
}

fn release(dir: &Path) {
    if let Some(set) = BUSY.lock().unwrap().as_mut() {
        set.remove(dir);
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

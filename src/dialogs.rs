//! Native dialogs through osascript: values travel as argv, so no AppleScript escaping is needed.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config;

fn osascript(script: &str, args: &[&str]) -> Option<String> {
    let output = Command::new("/usr/bin/osascript").arg("-e").arg(script).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// "Teams meeting in progress: record it?" Ignoring the dialog until it expires counts as no.
pub fn ask_to_record() -> bool {
    let script = format!(
        r#"on run argv
    if (item 2 of argv) is "" then
        display dialog (item 1 of argv) with title (item 3 of argv) buttons {{"Ignora", "Registra"}} default button "Registra" giving up after {0}
    else
        display dialog (item 1 of argv) with title (item 3 of argv) with icon (POSIX file (item 2 of argv)) buttons {{"Ignora", "Registra"}} default button "Registra" giving up after {0}
    end if
    return button returned of result
end run"#,
        config::PROMPT_TIMEOUT_SECS
    );
    let icon = config::app_icon().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let message = "Riunione Teams in corso. Vuoi registrarla?\n\nRicorda di avvisare i partecipanti.";
    osascript(&script, &[message, &icon, crate::APP_NAME]).as_deref() == Some("Registra")
}

/// Lets the user confirm or change the suggested project. `None` when the dialog is cancelled.
pub fn choose(prompt: &str, options: &[String], default: &str) -> Option<String> {
    let script = r#"on run argv
    set choice to choose from list (items 4 thru -1 of argv) with title (item 1 of argv) with prompt (item 2 of argv) default items {item 3 of argv}
    if choice is false then return ""
    return item 1 of choice
end run"#;
    let mut args = vec![crate::APP_NAME, prompt, default];
    args.extend(options.iter().map(String::as_str));
    osascript(script, &args).filter(|s| !s.is_empty())
}

/// Folder picker starting from `current`; `None` when cancelled.
pub fn choose_folder(prompt: &str, current: &Path) -> Option<PathBuf> {
    let _ = std::fs::create_dir_all(current);
    let script = r#"on run argv
    set chosen to choose folder with prompt (item 1 of argv) default location (POSIX file (item 2 of argv))
    return POSIX path of chosen
end run"#;
    osascript(script, &[prompt, &current.to_string_lossy()]).filter(|s| !s.is_empty()).map(PathBuf::from)
}

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// New Teams is `com.microsoft.teams2`; the prefix also covers its helper processes.
pub const TEAMS_BUNDLE_PREFIX: &str = "com.microsoft.teams";
pub const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// How long Teams may release the mic before we consider the meeting over (rejoin, device switch).
pub const END_GRACE: Duration = Duration::from_secs(30);
/// Live draft during the call: new audio transcribed every minute, action items every few minutes.
pub const LIVE_CHUNK: Duration = Duration::from_secs(60);
pub const LIVE_ACTIONS_EVERY: Duration = Duration::from_secs(240);
pub const PROMPT_TIMEOUT_SECS: u32 = 120;
pub const UNSORTED_FOLDER: &str = "_Da smistare";
pub const PROCESSING_FOLDER: &str = "_In lavorazione";

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").expect("HOME non impostata"))
}

fn app_support() -> PathBuf {
    home().join("Library/Application Support/cl-audio")
}

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    #[serde(default)]
    meetings_root: Option<PathBuf>,
    /// The user's company, named in prompts and in the action items heading.
    #[serde(default)]
    company: Option<String>,
    /// A `claude -p` prompt that rewrites clienti.json, e.g. a skill: "/my-plugin:cl-audio-sync".
    #[serde(default)]
    sync_command: Option<String>,
    /// Summary, action items, speaker names and project through `claude -p`; off: transcript only.
    #[serde(default)]
    claude_analysis: Option<bool>,
}

pub fn settings_file() -> PathBuf {
    app_support().join("settings.json")
}

fn read_settings() -> Settings {
    std::fs::read(settings_file()).ok().and_then(|json| serde_json::from_slice(&json).ok()).unwrap_or_default()
}

/// Where meetings are archived: chosen from the menu, `~/Riunioni` by default.
pub fn meetings_root() -> PathBuf {
    read_settings().meetings_root.unwrap_or_else(|| home().join("Riunioni"))
}

/// Applies to the next meetings: the ones already archived stay where they are.
pub fn set_meetings_root(folder: &Path) -> anyhow::Result<()> {
    write_settings(Settings { meetings_root: Some(folder.to_path_buf()), ..read_settings() })
}

/// On by default.
pub fn claude_analysis() -> bool {
    read_settings().claude_analysis.unwrap_or(true)
}

pub fn set_claude_analysis(enabled: bool) -> anyhow::Result<()> {
    write_settings(Settings { claude_analysis: Some(enabled), ..read_settings() })
}

fn write_settings(settings: Settings) -> anyhow::Result<()> {
    std::fs::create_dir_all(app_support())?;
    std::fs::write(settings_file(), serde_json::to_vec_pretty(&settings)?)?;
    Ok(())
}

pub fn processing_root() -> PathBuf {
    meetings_root().join(PROCESSING_FOLDER)
}

pub fn company() -> Option<String> {
    read_settings().company.filter(|c| !c.trim().is_empty())
}

pub fn sync_command() -> Option<String> {
    read_settings().sync_command.filter(|c| !c.trim().is_empty())
}

/// Clients and projects (see projects.rs).
pub fn clients_file() -> PathBuf {
    app_support().join("clienti.json")
}

pub fn whisper_model() -> PathBuf {
    app_support().join("models/ggml-large-v3-turbo.bin")
}

/// Silero VAD for whisper: each track is silent while the other side talks.
pub fn vad_model() -> PathBuf {
    app_support().join("models/ggml-silero-v5.1.2.bin")
}

pub fn segmentation_model() -> PathBuf {
    app_support().join("models/sherpa-onnx-pyannote-segmentation-3-0/model.onnx")
}

pub fn speaker_embedding_model() -> PathBuf {
    app_support().join("models/wespeaker_en_voxceleb_resnet34_LM.onnx")
}

/// First name of the macOS user: the label of the microphone track.
pub fn my_name() -> String {
    let full_name = std::process::Command::new("/usr/bin/id").arg("-F").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let first = full_name.and_then(|n| n.split_whitespace().next().map(str::to_string)).unwrap_or_else(|| "io".to_string());
    // The account name may be all lowercase ("mario").
    let mut chars = first.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// The app icon inside the bundle, for dialogs; `None` when running the bare binary.
pub fn app_icon() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let icon = exe.parent()?.parent()?.join("Resources/AppIcon.icns");
    icon.exists().then_some(icon)
}

/// Folders the running app is recording or processing (see pipeline.rs); read by bundle.sh.
pub fn busy_file() -> PathBuf {
    app_support().join("busy")
}

pub fn log_file() -> PathBuf {
    home().join("Library/Logs/cl-audio.log")
}

/// An app bundle does not inherit the shell PATH, so look in the usual install folders.
pub fn tool(name: &str) -> PathBuf {
    let candidates = [
        PathBuf::from("/opt/homebrew/bin").join(name),
        PathBuf::from("/usr/local/bin").join(name),
        home().join(".local/bin").join(name),
    ];
    candidates.into_iter().find(|p| p.exists()).unwrap_or_else(|| PathBuf::from(name))
}

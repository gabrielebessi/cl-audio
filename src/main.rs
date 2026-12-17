mod analyze;
mod archive;
mod config;
mod controller;
mod coreaudio;
mod diarize;
mod dialogs;
mod live;
mod notifications;
mod overlay;
mod pipeline;
mod projects;
mod recorder;
mod todo;
mod transcribe;
mod tray;

use std::io::Write;

pub const APP_NAME: &str = "cl-audio";
use std::path::PathBuf;
use std::time::Duration;

pub fn log(message: &str) {
    let line = format!("{} {message}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    eprint!("{line}");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(config::log_file()) {
        let _ = file.write_all(line.as_bytes());
    }
}

const USAGE: &str = "uso:
  cl-audio                   app nella barra dei menu
  cl-audio probe             processi audio visti da Core Audio
  cl-audio record <sec>      registra per <sec> secondi in \"_In lavorazione\"
  cl-audio process <dir>     trascrive, analizza e archivia una cartella
  cl-audio projects          clienti e progetti (sincronizza se serve)";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => tray::run(),
        ["probe"] => probe(),
        ["record", seconds] => record(seconds.parse()?),
        ["process", dir] => {
            let target = pipeline::process(&PathBuf::from(dir))?;
            println!("{}", target.display());
            Ok(())
        }
        ["projects"] => {
            for client in projects::clients() {
                let projects: Vec<&str> = client.projects.iter().map(|p| p.name.as_str()).collect();
                println!("{:<20} {}", client.name, projects.join(" · "));
            }
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            Ok(())
        }
    }
}

/// Lists the processes Core Audio sees, to check how Teams shows up during a call.
fn probe() -> anyhow::Result<()> {
    for p in coreaudio::list_processes()? {
        let teams = if coreaudio::is_teams(&p) { "TEAMS" } else { "" };
        println!("{:>6} in={} out={} {} {}", p.pid, p.is_running_input as u8, p.is_running_output as u8, p.bundle_id, teams);
    }
    println!("Teams usa il microfono: {}", coreaudio::teams_uses_mic());
    println!("Microfono di Teams (UID): {:?}", coreaudio::teams_input_device_uid());
    Ok(())
}

fn record(seconds: u64) -> anyhow::Result<()> {
    let dir = config::processing_root().join(chrono::Local::now().format("%Y-%m-%d %H%M").to_string());
    let recording = recorder::Recording::start(&dir)?;
    std::thread::sleep(Duration::from_secs(seconds));
    println!("{}", recording.stop().display());
    Ok(())
}

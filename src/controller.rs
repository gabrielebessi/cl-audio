//! Background loop: watches Teams, asks before recording, stops when the call ends.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Instant;

use crate::recorder::Recording;
use crate::{config, coreaudio, dialogs, notifications, pipeline};

pub enum Command {
    StartNow,
    Stop,
    /// Finalizes an ongoing recording without processing it (it stays in "_In lavorazione") and exits.
    Quit,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Status {
    Idle,
    Recording,
}

enum State {
    Idle,
    /// The user said no to this call: don't ask again until Teams releases the mic.
    Declined,
    /// `saw_call`: Teams used the mic during this recording, so its end can close the recording.
    Recording { recording: Recording, last_in_call: Instant, manual: bool, saw_call: bool },
}

pub fn run(commands: Receiver<Command>, mut on_status: impl FnMut(Status)) {
    let mut state = State::Idle;
    loop {
        match commands.recv_timeout(config::POLL_INTERVAL) {
            Ok(Command::Quit) => break,
            Ok(command) => state = handle_command(state, command),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        state = tick(state, coreaudio::teams_uses_mic());
        on_status(match state {
            State::Recording { .. } => Status::Recording,
            _ => Status::Idle,
        });
    }
    if let State::Recording { recording, .. } = state {
        recording.stop();
    }
}

fn handle_command(state: State, command: Command) -> State {
    match (state, command) {
        (State::Recording { recording, .. }, Command::Stop) => {
            finish(recording);
            State::Declined
        }
        (State::Idle | State::Declined, Command::StartNow) => start(true).unwrap_or(State::Idle),
        (state, _) => state,
    }
}

fn tick(state: State, in_call: bool) -> State {
    match state {
        State::Idle if in_call => {
            if dialogs::ask_to_record() {
                start(false).unwrap_or(State::Declined)
            } else {
                State::Declined
            }
        }
        State::Declined if !in_call => State::Idle,
        State::Recording { recording, manual, .. } if in_call => State::Recording { recording, last_in_call: Instant::now(), manual, saw_call: true },
        State::Recording { recording, last_in_call, manual, saw_call } => {
            if !saw_call || last_in_call.elapsed() < config::END_GRACE {
                return State::Recording { recording, last_in_call, manual, saw_call };
            }
            // A manual recording may go on without Teams (a meeting in the room): ask instead of stopping.
            if manual && !dialogs::stop_after_call() {
                return State::Recording { recording, last_in_call, manual, saw_call: false };
            }
            finish(recording);
            State::Idle
        }
        state => state,
    }
}

/// Manual recordings ("Registra ora") stop from the menu, or with a question when a Teams call they
/// overlapped ends; there may be no call to watch at all.
fn start(manual: bool) -> Option<State> {
    let name = chrono::Local::now().format("%Y-%m-%d %H%M").to_string();
    let mut dir = config::processing_root().join(&name);
    for n in 2.. {
        if !dir.exists() {
            break;
        }
        dir = config::processing_root().join(format!("{name}-{n}"));
    }
    pipeline::claim(&dir);
    match Recording::start(&dir) {
        Ok(recording) => Some(State::Recording { recording, last_in_call: Instant::now(), manual, saw_call: !manual }),
        Err(err) => {
            let _ = std::fs::remove_dir_all(&dir);
            crate::log(&format!("avvio registrazione fallito: {err:#}"));
            notifications::notify("Impossibile avviare la registrazione: controlla i permessi di microfono e audio.", None);
            None
        }
    }
}

fn finish(recording: Recording) {
    let dir = recording.stop();
    notifications::notify("Registrazione terminata: trascrizione e riassunto in corso.", None);
    pipeline::process_in_background(dir);
}

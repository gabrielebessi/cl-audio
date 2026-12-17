//! Draft during the call: every minute the new audio of each track is transcribed into
//! trascrizione-live.md, and every few minutes (or on "Aggiorna ora") Claude updates the action items
//! in attivita-live.json, which the overlay shows and edits. Voices are not separated here; the full
//! transcript, summary and final list come after the call.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::recorder::{MIC_FILE, TEAMS_FILE};
use crate::todo::{Edit, TodoList};
use crate::transcribe::{self, Segment};
use crate::{analyze, config};

pub const TRANSCRIPT_FILE: &str = "trascrizione-live.md";
pub const ACTIONS_FILE: &str = "attivita-live.json";
/// Prefix of the temporary chunks next to the tracks.
const CHUNK_PREFIX: &str = "live-";
/// Speech ending this close to the end of a chunk may be cut mid-sentence: it waits for the next chunk.
const TAIL_MS: u64 = 3000;
/// Shorter chunks are not worth a whisper run.
const MIN_CHUNK_MS: u64 = 5000;
pub const OTHERS: &str = "Partecipanti";

/// The meeting being recorded, shared with the overlay.
pub struct Session {
    dir: PathBuf,
    list: Mutex<TodoList>,
    segments: Mutex<Vec<Segment>>,
    stopped: AtomicBool,
    refresh: AtomicBool,
    updating: AtomicBool,
}

static CURRENT: Mutex<Option<Arc<Session>>> = Mutex::new(None);

pub fn current() -> Option<Arc<Session>> {
    CURRENT.lock().unwrap().clone()
}

/// Stops at drop; a step already running finishes on its own but writes nothing more.
pub struct Live {
    session: Arc<Session>,
}

struct Track {
    wav: PathBuf,
    speaker: String,
    /// Audio before this point is already in the draft.
    done_ms: u64,
}

impl Live {
    pub fn start(dir: &Path) -> Live {
        let session = Arc::new(Session {
            dir: dir.to_path_buf(),
            list: Mutex::new(TodoList::default()),
            segments: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            refresh: AtomicBool::new(false),
            updating: AtomicBool::new(false),
        });
        *CURRENT.lock().unwrap() = Some(session.clone());
        let running = session.clone();
        std::thread::spawn(move || run(&running));
        Live { session }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.session.stopped.store(true, Ordering::SeqCst);
        *CURRENT.lock().unwrap() = None;
    }
}

impl Session {
    pub fn list_json(&self) -> serde_json::Value {
        serde_json::to_value(&*self.list.lock().unwrap()).unwrap_or_default()
    }

    pub fn segments_json(&self) -> serde_json::Value {
        serde_json::to_value(&*self.segments.lock().unwrap()).unwrap_or_default()
    }

    pub fn segment_count(&self) -> usize {
        self.segments.lock().unwrap().len()
    }

    pub fn is_updating(&self) -> bool {
        self.updating.load(Ordering::SeqCst)
    }

    /// "Aggiorna ora": the loop wakes up, transcribes what's new and asks Claude.
    /// The overlay shows it as running at once, since the transcription before Claude takes a while.
    pub fn request_refresh(&self) {
        self.updating.store(true, Ordering::SeqCst);
        self.refresh.store(true, Ordering::SeqCst);
    }

    /// A change from the overlay; "Unisci" asks Claude in the background.
    pub fn edit(self: &Arc<Self>, edit: Edit) {
        let merge = self.list.lock().unwrap().apply_edit(edit);
        self.save_list();
        let Some((id, mine, theirs)) = merge else { return };
        let session = self.clone();
        std::thread::spawn(move || {
            let merged = analyze::merge_action(&mine, &theirs)
                .inspect_err(|err| crate::log(&format!("unione dell'attività non riuscita: {err:#}")))
                .ok();
            session.list.lock().unwrap().merge_done(id, merged);
            session.save_list();
        });
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// After the stop the folder belongs to the final processing: the draft must not change under it.
    fn save_list(&self) {
        if self.stopped() {
            return;
        }
        if let Err(err) = self.list.lock().unwrap().save(&self.dir.join(ACTIONS_FILE)) {
            crate::log(&format!("{ACTIONS_FILE} non scritto: {err:#}"));
        }
    }
}

/// The list the user kept during the meeting; empty if there was none.
pub fn saved_list(dir: &Path) -> TodoList {
    TodoList::load(&dir.join(ACTIONS_FILE))
}

/// Removes the draft and any leftover chunk: the final files replace it.
pub fn remove_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name == TRANSCRIPT_FILE || name == ACTIONS_FILE || name.starts_with(CHUNK_PREFIX) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn run(session: &Session) {
    let me = config::my_name();
    let mut tracks = [
        Track { wav: session.dir.join(MIC_FILE), speaker: me.clone(), done_ms: 0 },
        Track { wav: session.dir.join(TEAMS_FILE), speaker: OTHERS.to_string(), done_ms: 0 },
    ];
    let header = format!("# Trascrizione in corso\n\n_Bozza aggiornata ogni minuto: {me} = microfono di questo Mac · {OTHERS} = gli altri collegati. La trascrizione completa arriva a fine riunione._\n");
    let mut last_update = Instant::now();
    let mut new_speech = false;

    while wait(config::LIVE_CHUNK, session) {
        let asked = session.refresh.swap(false, Ordering::SeqCst);
        new_speech |= transcribe_tracks(session, &mut tracks);
        let transcript = transcribe::render(&session.segments.lock().unwrap(), &header);
        if session.stopped() {
            break;
        }
        if let Err(err) = std::fs::write(session.dir.join(TRANSCRIPT_FILE), &transcript) {
            crate::log(&format!("{TRANSCRIPT_FILE} non scritto: {err}"));
        }
        let due = new_speech && last_update.elapsed() >= config::LIVE_ACTIONS_EVERY;
        if config::claude_analysis() && (asked || due) {
            update_actions(session, &transcript);
            last_update = Instant::now();
            new_speech = false;
        }
        session.updating.store(session.refresh.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

/// True when some new speech made it into the draft.
fn transcribe_tracks(session: &Session, tracks: &mut [Track]) -> bool {
    let mut new_speech = false;
    for track in tracks {
        match transcribe_new(&session.dir, track) {
            Ok(new) => {
                new_speech |= !new.is_empty();
                let mut segments = session.segments.lock().unwrap();
                segments.extend(new);
                segments.sort_by_key(|s| s.start_ms);
            }
            Err(err) => crate::log(&format!("trascrizione live di {}: {err:#}", track.wav.display())),
        }
    }
    new_speech
}

/// Claude answers on a snapshot; the answer is applied to the list as it is by then.
fn update_actions(session: &Session, transcript: &str) {
    let (sent, list) = session.list.lock().unwrap().for_claude();
    session.updating.store(true, Ordering::SeqCst);
    let result = analyze::live_update(transcript, &list);
    session.updating.store(false, Ordering::SeqCst);
    match result {
        Ok(proposed) => {
            session.list.lock().unwrap().apply_update(&sent, proposed);
            session.save_list();
        }
        Err(err) => crate::log(&format!("attività live non aggiornate: {err:#}")),
    }
}

/// Transcribes the track from `done_ms` to what is on disk and moves `done_ms` forward.
/// Times are made absolute; the speaker is the track's.
fn transcribe_new(dir: &Path, track: &mut Track) -> Result<Vec<Segment>> {
    if !track.wav.exists() {
        return Ok(Vec::new());
    }
    let chunk = dir.join(format!("{CHUNK_PREFIX}{}", track.wav.with_extension("16k.wav").file_name().unwrap().to_string_lossy()));
    let result = transcribe_chunk(&chunk, track);
    let _ = std::fs::remove_file(&chunk);
    result
}

fn transcribe_chunk(chunk: &Path, track: &mut Track) -> Result<Vec<Segment>> {
    transcribe::to_16k(&track.wav, chunk, track.done_ms)?;
    let reader = hound::WavReader::open(chunk)?;
    let length_ms = reader.duration() as u64 * 1000 / reader.spec().sample_rate as u64;
    drop(reader);
    if length_ms < MIN_CHUNK_MS {
        return Ok(Vec::new());
    }

    let cut = length_ms - TAIL_MS;
    let mut next = cut;
    let mut done = Vec::new();
    for mut segment in transcribe::whisper(chunk)? {
        if segment.end_ms > cut {
            next = next.min(segment.start_ms);
            continue;
        }
        segment.start_ms += track.done_ms;
        segment.end_ms += track.done_ms;
        segment.speaker = track.speaker.clone();
        done.push(segment);
    }
    track.done_ms += next;
    Ok(done)
}

/// Sleeps up to `duration`, less on "Aggiorna ora"; false as soon as the recording stops.
fn wait(duration: Duration, session: &Session) -> bool {
    let until = Instant::now() + duration;
    while Instant::now() < until && !session.refresh.load(Ordering::SeqCst) {
        if session.stopped() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    !session.stopped()
}

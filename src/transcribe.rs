//! Local transcription with whisper.cpp. The mic track is the user; the Teams track is split by voice
//! ("Voce 1", "Voce 2"…), and Claude later puts names on the voices.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{config, diarize};
use crate::recorder::{MIC_FILE, TEAMS_FILE};

pub const TRANSCRIPT_FILE: &str = "trascrizione.md";
pub const AUDIO_FILE: &str = "audio.m4a";

/// Label of the remote side when diarization is unavailable.
const REMOTE_FALLBACK: &str = "Teams";

#[derive(Serialize)]
pub struct Segment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker: String,
    pub text: String,
}

#[derive(Deserialize)]
struct WhisperOutput {
    transcription: Vec<WhisperSegment>,
}

#[derive(Deserialize)]
struct WhisperSegment {
    offsets: WhisperOffsets,
    text: String,
}

#[derive(Deserialize)]
struct WhisperOffsets {
    from: u64,
    to: u64,
}

/// Writes trascrizione.md and audio.m4a, then removes the raw WAV tracks. Skipped if already done.
pub fn transcribe(dir: &Path) -> Result<String> {
    let transcript_path = dir.join(TRANSCRIPT_FILE);
    if transcript_path.exists() {
        return Ok(std::fs::read_to_string(transcript_path)?);
    }
    let wavs: Vec<PathBuf> = [dir.join(MIC_FILE), dir.join(TEAMS_FILE)].into_iter().filter(|p| p.exists()).collect();
    if wavs.is_empty() {
        bail!("nessuna traccia audio in {}", dir.display());
    }

    let me = config::my_name();
    let mut segments = Vec::new();
    for wav in &wavs {
        let (mut track, input_16k) = transcribe_track(wav)?;
        if wav.ends_with(MIC_FILE) {
            track.iter_mut().for_each(|s| s.speaker = me.clone());
        } else {
            label_voices(&mut track, &input_16k);
        }
        std::fs::remove_file(&input_16k)?;
        segments.extend(track);
    }
    segments.sort_by_key(|s| s.start_ms);
    let header = format!("# Trascrizione\n\n_{me} = microfono di questo Mac · gli altri sono i partecipanti collegati, separati per voce_\n");
    let transcript = render(&segments, &header);
    std::fs::write(&transcript_path, &transcript)?;

    mix_to_m4a(&wavs, &dir.join(AUDIO_FILE))?;
    for wav in wavs {
        std::fs::remove_file(wav)?;
    }
    Ok(transcript)
}

/// Segments with an empty speaker, plus the 16 kHz copy (the caller deletes it after diarization).
fn transcribe_track(wav: &Path) -> Result<(Vec<Segment>, PathBuf)> {
    let input = wav.with_extension("16k.wav");
    to_16k(wav, &input, 0)?;
    Ok((whisper(&input)?, input))
}

/// whisper.cpp wants 16 kHz mono; `from_ms` skips the start (live chunks).
pub fn to_16k(wav: &Path, output: &Path, from_ms: u64) -> Result<()> {
    run(Command::new(config::tool("ffmpeg"))
        .args(["-y", "-loglevel", "error", "-ss", &format!("{}ms", from_ms), "-i"])
        .arg(wav)
        .args(["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"])
        .arg(output))
}

/// Segments of a 16 kHz WAV, with an empty speaker and times from the start of the file.
pub fn whisper(input: &Path) -> Result<Vec<Segment>> {
    // whisper appends ".json" to -of: mic.16k.wav -> mic.16k -> mic.16k.json
    let out_base = input.with_extension("");
    let json_path = PathBuf::from(format!("{}.json", out_base.display()));
    run(Command::new(config::tool("whisper-cli"))
        .arg("-m")
        .arg(config::whisper_model())
        // Without VAD, whisper drops speech after long silences and misplaces timestamps;
        // short segments (-ml 60) keep the merge of the two tracks in the right order.
        .arg("--vad")
        .arg("-vm")
        .arg(config::vad_model())
        .args(["-ml", "60", "-sow", "-l", "it", "-oj", "-np", "-f"])
        .arg(input)
        .arg("-of")
        .arg(&out_base))?;

    let output: WhisperOutput = serde_json::from_slice(&std::fs::read(&json_path)?).context("JSON di whisper non valido")?;
    std::fs::remove_file(&json_path)?;

    Ok(output
        .transcription
        .into_iter()
        .map(|s| Segment { start_ms: s.offsets.from, end_ms: s.offsets.to, speaker: String::new(), text: s.text.trim().to_string() })
        .filter(|s| !is_noise(&s.text))
        .collect())
}

/// "Voce N" from the voice that speaks most during each segment; "Teams" if diarization fails.
fn label_voices(segments: &mut [Segment], input_16k: &Path) {
    let turns = diarize::turns(input_16k).unwrap_or_else(|err| {
        crate::log(&format!("separazione delle voci non riuscita: {err:#}"));
        Vec::new()
    });
    for segment in segments {
        segment.speaker = match diarize::voice_at(&turns, segment.start_ms, segment.end_ms) {
            Some(voice) => format!("Voce {voice}"),
            None => REMOTE_FALLBACK.to_string(),
        };
    }
}

/// Whisper writes markers like [BLANK_AUDIO] and, on silence in Italian, the Amara.org credit.
fn is_noise(text: &str) -> bool {
    text.is_empty() || (text.starts_with('[') && text.ends_with(']')) || text.contains("Amara.org")
}

/// Consecutive segments of the same speaker become one paragraph, after `header`.
pub fn render(segments: &[Segment], header: &str) -> String {
    let mut out = header.to_string();
    let mut current: Option<&str> = None;
    for segment in segments {
        if current == Some(segment.speaker.as_str()) {
            out.push(' ');
        } else {
            out.push_str(&format!("\n\n**[{}] {}:** ", timestamp(segment.start_ms), segment.speaker));
            current = Some(segment.speaker.as_str());
        }
        out.push_str(&segment.text);
    }
    out.push('\n');
    out
}

fn timestamp(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

fn mix_to_m4a(wavs: &[PathBuf], output: &Path) -> Result<()> {
    let mut command = Command::new(config::tool("ffmpeg"));
    command.args(["-y", "-loglevel", "error"]);
    for wav in wavs {
        command.arg("-i").arg(wav);
    }
    if wavs.len() > 1 {
        command.args(["-filter_complex", &format!("amix=inputs={}:duration=longest:normalize=0", wavs.len())]);
    }
    command.args(["-c:a", "aac", "-b:a", "64k"]).arg(output);
    run(&mut command)
}

fn run(command: &mut Command) -> Result<()> {
    let output = command.output().with_context(|| format!("avvio di {:?}", command.get_program()))?;
    if !output.status.success() {
        bail!("{:?} fallito: {}", command.get_program(), String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(())
}

//! Records two tracks: the microphone (us) and Teams' output (remote participants).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::coreaudio::TeamsTap;
use crate::live::Live;

pub const MIC_FILE: &str = "mic.wav";
pub const TEAMS_FILE: &str = "teams.wav";

/// Header lengths are rewritten every ~10 s, so a crash loses at most those seconds.
const FLUSH_EVERY_SECONDS: u32 = 10;

pub struct Recording {
    pub dir: PathBuf,
    mic: cpal::Stream,
    tap: Option<TeamsTap>,
    end_signals: Vec<Sender<Vec<f32>>>,
    writers: Vec<JoinHandle<()>>,
    live: Live,
}

impl Recording {
    pub fn start(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let (mic, mic_signal, mic_writer) = start_mic(&dir.join(MIC_FILE))?;
        let mut end_signals = vec![mic_signal];
        let mut writers = vec![mic_writer];

        // Without the Teams track we still keep the mic: better half a meeting than nothing.
        let (tx, rx) = channel();
        let tap = match TeamsTap::start(tx.clone()) {
            Ok(tap) => {
                writers.push(spawn_writer(&dir.join(TEAMS_FILE), tap.sample_rate, tap.channels, rx)?);
                end_signals.push(tx);
                Some(tap)
            }
            Err(err) => {
                crate::log(&format!("audio Teams non catturato: {err:#}"));
                None
            }
        };
        crate::log(&format!("registrazione avviata in {}", dir.display()));
        Ok(Recording { dir: dir.to_path_buf(), mic, tap, end_signals, writers, live: Live::start(dir) })
    }

    /// Stops capturing and waits until both files are finalized.
    pub fn stop(self) -> PathBuf {
        drop(self.live);
        drop(self.mic);
        drop(self.tap);
        for signal in &self.end_signals {
            let _ = signal.send(Vec::new());
        }
        for writer in self.writers {
            let _ = writer.join();
        }
        crate::log(&format!("registrazione chiusa in {}", self.dir.display()));
        self.dir
    }
}

/// The mic Teams is using; the system default only when Teams isn't capturing (manual recording).
fn choose_mic() -> Result<cpal::Device> {
    let host = cpal::default_host();
    let teams_mic = crate::coreaudio::teams_input_device_uid()
        .and_then(|uid| host.device_by_id(&cpal::DeviceId::new(cpal::platform::HostId::CoreAudio, uid)));
    teams_mic.or_else(|| host.default_input_device()).context("nessun microfono disponibile")
}

fn start_mic(path: &Path) -> Result<(cpal::Stream, Sender<Vec<f32>>, JoinHandle<()>)> {
    let device = choose_mic()?;
    crate::log(&format!("microfono: {}", device.description().map(|d| d.to_string()).unwrap_or_default()));
    let supported = device.default_input_config()?;
    if supported.sample_format() != cpal::SampleFormat::F32 {
        bail!("formato microfono non supportato: {:?}", supported.sample_format());
    }
    let config = supported.config();
    let (tx, rx) = channel();
    let writer = spawn_writer(path, config.sample_rate, config.channels, rx)?;
    let sink = tx.clone();
    let stream = device.build_input_stream::<f32, _, _>(
        config,
        move |data, _| {
            let _ = sink.send(data.to_vec());
        },
        |err| crate::log(&format!("errore microfono: {err}")),
        None,
    )?;
    stream.play()?;
    Ok((stream, tx, writer))
}

/// Writes interleaved f32 chunks as mono 16-bit WAV. An empty chunk means "recording over".
fn spawn_writer(path: &Path, sample_rate: u32, channels: u16, rx: std::sync::mpsc::Receiver<Vec<f32>>) -> Result<JoinHandle<()>> {
    let spec = hound::WavSpec { channels: 1, sample_rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut wav = hound::WavWriter::create(path, spec)?;
    let channels = channels.max(1) as usize;
    let flush_every = sample_rate * FLUSH_EVERY_SECONDS;
    Ok(std::thread::spawn(move || {
        let mut since_flush = 0u32;
        while let Ok(chunk) = rx.recv() {
            if chunk.is_empty() {
                break;
            }
            for frame in chunk.chunks(channels) {
                let mono = frame.iter().sum::<f32>() / frame.len() as f32;
                let _ = wav.write_sample((mono.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
            }
            since_flush += (chunk.len() / channels) as u32;
            if since_flush >= flush_every {
                let _ = wav.flush();
                since_flush = 0;
            }
        }
        if let Err(err) = wav.finalize() {
            crate::log(&format!("chiusura WAV: {err}"));
        }
    }))
}

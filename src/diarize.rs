//! Splits the Teams track by voice (sherpa-onnx: pyannote segmentation + speaker embeddings).

use std::path::Path;

use anyhow::{Context, Result, bail};
use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig, OfflineSpeakerSegmentationModelConfig,
    OfflineSpeakerSegmentationPyannoteModelConfig, SpeakerEmbeddingExtractorConfig, Wave,
};

use crate::config;

/// Tuned on test calls: 0.7 rather splits one person in two (Claude can merge them when naming)
/// than merges two people; a window shift of 0.25 is 2.5x faster than 0.1 with the same result.
const CLUSTER_THRESHOLD: f32 = 0.7;
const WINDOW_SHIFT_RATIO: f32 = 0.25;

pub struct Turn {
    pub start_ms: u64,
    pub end_ms: u64,
    /// 1-based, as shown in the transcript ("Voce 1").
    pub voice: u32,
}

/// Voice turns of a 16 kHz mono WAV, in time order.
pub fn turns(wav_16k: &Path) -> Result<Vec<Turn>> {
    let config = OfflineSpeakerDiarizationConfig {
        segmentation: OfflineSpeakerSegmentationModelConfig {
            pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                model: Some(path_string(&config::segmentation_model())),
                window_shift_ratio: WINDOW_SHIFT_RATIO,
            },
            num_threads: 4,
            ..Default::default()
        },
        embedding: SpeakerEmbeddingExtractorConfig {
            model: Some(path_string(&config::speaker_embedding_model())),
            num_threads: 4,
            ..Default::default()
        },
        clustering: FastClusteringConfig { threshold: CLUSTER_THRESHOLD, ..Default::default() },
        ..Default::default()
    };
    let diarization = OfflineSpeakerDiarization::create(&config).context("modelli di diarizzazione non caricati")?;
    let wave = Wave::read(&path_string(wav_16k)).context("WAV non leggibile")?;
    if wave.sample_rate() != diarization.sample_rate() {
        bail!("frequenza {} Hz, attesa {}", wave.sample_rate(), diarization.sample_rate());
    }
    let result = diarization.process(wave.samples()).context("diarizzazione fallita")?;
    Ok(result
        .sort_by_start_time()
        .into_iter()
        .map(|s| Turn { start_ms: (s.start * 1000.0) as u64, end_ms: (s.end * 1000.0) as u64, voice: s.speaker as u32 + 1 })
        .collect())
}

/// The voice that overlaps [start, end] the most; the nearest turn when none overlaps.
pub fn voice_at(turns: &[Turn], start_ms: u64, end_ms: u64) -> Option<u32> {
    let overlap = |t: &Turn| t.end_ms.min(end_ms).saturating_sub(t.start_ms.max(start_ms));
    let distance = |t: &Turn| t.start_ms.abs_diff(start_ms).min(t.end_ms.abs_diff(end_ms));
    turns
        .iter()
        .max_by_key(|t| (overlap(t), std::cmp::Reverse(distance(t))))
        .map(|t| t.voice)
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

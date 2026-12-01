//! # Stratum DSP
//!
//! A professional-grade audio analysis engine for DJ applications, providing
//! accurate BPM detection, key detection, and beat tracking.
//!
//! ## Features
//!
//! - **BPM Detection**: Multi-method onset detection with autocorrelation and comb filterbank
//! - **Key Detection**: Chroma-based analysis with Krumhansl-Kessler template matching
//! - **Beat Tracking**: HMM-based beat grid generation with tempo drift correction
//! - **ML Refinement**: Optional ONNX model for edge case correction (Phase 2)
//!
//! ## Quick Start
//!
//! ```no_run
//! use stratum_dsp::{analyze_audio, AnalysisConfig};
//!
//! // Load audio samples (mono, f32, normalized)
//! let samples: Vec<f32> = vec![]; // Your audio data
//! let sample_rate = 44100;
//!
//! // Analyze
//! let result = analyze_audio(&samples, sample_rate, AnalysisConfig::default())?;
//!
//! println!("BPM: {:.2} (confidence: {:.2})", result.bpm, result.bpm_confidence);
//! println!("Key: {:?} (confidence: {:.2})", result.key, result.key_confidence);
//! # Ok::<(), stratum_dsp::AnalysisError>(())
//! ```
//!
//! ## Architecture
//!
//! The analysis pipeline follows this flow:
//!
//! ```text
//! Audio Input -> Preprocessing -> Feature Extraction -> Analysis -> ML Refinement -> Output
//! ```
//!
//! See the [module documentation](https://docs.rs/stratum-dsp) for details.

#![warn(missing_docs)]
#![warn(clippy::all)]

pub mod analysis;
pub mod config;
pub mod error;
pub mod features;
mod pipeline;
pub mod preprocessing;

#[cfg(feature = "ml")]
pub mod ml;

// Re-export main types
pub use analysis::confidence::{compute_confidence, AnalysisConfidence};
pub use analysis::result::{
    AnalysisMetadata, AnalysisResult, BeatGrid, Key, KeyResult, KeyType, TempoResult,
};
pub use config::AnalysisConfig;
pub use error::AnalysisError;

/// Main analysis function
///
/// Analyzes audio samples and returns comprehensive analysis results including
/// BPM, key, beat grid, and confidence scores.
///
/// # Arguments
///
/// * `samples` - Mono audio samples, normalized to [-1.0, 1.0]
/// * `sample_rate` - Sample rate in Hz (typically 44100 or 48000)
/// * `config` - Analysis configuration parameters
///
/// # Returns
///
/// `AnalysisResult` containing BPM, key, beat grid, and confidence metrics
///
/// # Errors
///
/// Returns `AnalysisError` if analysis fails (invalid input, processing error, etc.)
///
/// # Example
///
/// ```no_run
/// use stratum_dsp::{analyze_audio, AnalysisConfig};
///
/// let samples = vec![0.0f32; 44100 * 30]; // 30 seconds of silence
/// let result = analyze_audio(&samples, 44100, AnalysisConfig::default())?;
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
pub fn analyze_audio(
    samples: &[f32],
    sample_rate: u32,
    config: AnalysisConfig,
) -> Result<AnalysisResult, AnalysisError> {
    use std::time::Instant;
    let start_time = Instant::now();

    log::debug!(
        "Starting audio analysis: {} samples at {} Hz",
        samples.len(),
        sample_rate
    );

    let pipeline::preprocess::Prepared {
        trimmed: trimmed_samples,
        trim_offset_seconds,
    } = pipeline::preprocess::preprocess(samples, sample_rate, &config)?;

    // Phase 1A: Onset Detection
    // Energy-flux onsets. STFT-based onset detectors (spectral flux, HFC, HPSS) run inside
    // `pipeline::tempo` for onset consensus.
    let energy_onsets = pipeline::onsets::detect_onsets(&trimmed_samples, &config)?;

    // Phase 1F: Tempogram-based BPM Detection (replaces Phase 1B period estimation)
    // Compute STFT once (used by tempogram BPM, STFT-based onset detectors and key detection)
    let magnitude_spec_frames =
        pipeline::spectrogram::magnitude_spectrogram(&trimmed_samples, &config)?;

    let pipeline::tempo::TempoStage {
        bpm,
        bpm_confidence,
        onsets_for_beat_tracking,
        diagnostics: tempo_diagnostics,
    } = pipeline::tempo::estimate_tempo(
        &trimmed_samples,
        sample_rate,
        &energy_onsets,
        &magnitude_spec_frames,
        &config,
    )?;

    if bpm == 0.0 {
        log::warn!("Could not estimate BPM: tempogram and legacy methods both failed");
    } else {
        log::debug!(
            "Estimated BPM: {:.2} (confidence: {:.3})",
            bpm,
            bpm_confidence
        );
    }

    let (beat_grid, grid_stability) = pipeline::beats::track_beats(
        &trimmed_samples,
        sample_rate,
        bpm,
        bpm_confidence,
        &onsets_for_beat_tracking,
        energy_onsets.len(),
    );

    let (key, key_confidence, key_clarity) = pipeline::key::detect_key(
        &trimmed_samples,
        sample_rate,
        &magnitude_spec_frames,
        &beat_grid,
        &config,
    )?;

    let processing_time_ms = start_time.elapsed().as_secs_f32() * 1000.0;

    let (confidence_warnings, flags) =
        pipeline::report::confidence_warnings(bpm, grid_stability, key_confidence, key_clarity);

    // Phase 1E: Build result and compute comprehensive confidence scores
    // Shift beat-grid times from trimmed-audio time back to original-audio time. This happens
    // only here, after key detection, because beat-synchronous chroma uses trimmed-audio time.
    let beat_grid = if trim_offset_seconds > 0.0 {
        pipeline::shift_grid(beat_grid, trim_offset_seconds)
    } else {
        beat_grid
    };

    let result = AnalysisResult {
        bpm,
        bpm_confidence,
        key,
        key_confidence,
        key_clarity,
        beat_grid,
        grid_stability,
        metadata: AnalysisMetadata {
            duration_seconds: trimmed_samples.len() as f32 / sample_rate as f32,
            sample_rate,
            processing_time_ms,
            algorithm_version: env!("CARGO_PKG_VERSION").to_string(),
            onset_method_consensus: if energy_onsets.is_empty() { 0.0 } else { 1.0 },
            methods_used: vec![
                "energy_flux".to_string(),
                "chroma_extraction".to_string(),
                "key_detection".to_string(),
            ],
            flags,
            confidence_warnings,
            tempogram_candidates: tempo_diagnostics.candidates,
            tempogram_multi_res_triggered: tempo_diagnostics.multi_res_triggered,
            tempogram_multi_res_used: tempo_diagnostics.multi_res_used,
            tempogram_percussive_triggered: tempo_diagnostics.percussive_triggered,
            tempogram_percussive_used: tempo_diagnostics.percussive_used,
        },
    };

    // Phase 1E: Compute comprehensive confidence scores
    use analysis::confidence::compute_confidence;
    let confidence = compute_confidence(&result);
    log::debug!(
        "Analysis complete: BPM={:.2} (conf={:.3}), Key={:?} (conf={:.3}), Overall confidence={:.3}",
        result.bpm,
        confidence.bpm_confidence,
        result.key,
        confidence.key_confidence,
        confidence.overall_confidence
    );

    // Return result with Phase 1E confidence scoring integrated
    Ok(result)
}

/// Tempo and beat grid only: skips key detection, so it is faster than [`analyze_audio`].
/// Results are identical to the corresponding fields of [`analyze_audio`] for the same input
/// and config.
///
/// # Errors
///
/// Returns an error for invalid input, as [`analyze_audio`] does. It can succeed where
/// [`analyze_audio`] fails in key detection, which this function skips.
pub fn analyze_bpm(
    samples: &[f32],
    sample_rate: u32,
    config: AnalysisConfig,
) -> Result<TempoResult, AnalysisError> {
    let prepared = pipeline::preprocess::preprocess(samples, sample_rate, &config)?;
    let energy_onsets = pipeline::onsets::detect_onsets(&prepared.trimmed, &config)?;
    let spec = pipeline::spectrogram::magnitude_spectrogram(&prepared.trimmed, &config)?;
    let tempo = pipeline::tempo::estimate_tempo(
        &prepared.trimmed,
        sample_rate,
        &energy_onsets,
        &spec,
        &config,
    )?;
    let (beat_grid, grid_stability) = pipeline::beats::track_beats(
        &prepared.trimmed,
        sample_rate,
        tempo.bpm,
        tempo.bpm_confidence,
        &tempo.onsets_for_beat_tracking,
        energy_onsets.len(),
    );
    Ok(TempoResult {
        bpm: tempo.bpm,
        bpm_confidence: tempo.bpm_confidence,
        beat_grid: pipeline::shift_grid(beat_grid, prepared.trim_offset_seconds),
        grid_stability,
    })
}

/// Key only. Skips tempo estimation and beat tracking unless
/// `config.enable_key_beat_synchronous` is set (that mode aligns chroma to beats, so it needs
/// them). Results are identical to the key fields of [`analyze_audio`] for the same input and
/// config.
///
/// # Errors
///
/// Returns an error for invalid input, as [`analyze_audio`] does. It can succeed where
/// [`analyze_audio`] fails in a stage this function skips.
pub fn analyze_key(
    samples: &[f32],
    sample_rate: u32,
    config: AnalysisConfig,
) -> Result<KeyResult, AnalysisError> {
    let prepared = pipeline::preprocess::preprocess(samples, sample_rate, &config)?;
    let spec = pipeline::spectrogram::magnitude_spectrogram(&prepared.trimmed, &config)?;
    let beat_grid = if config.enable_key_beat_synchronous {
        let energy_onsets = pipeline::onsets::detect_onsets(&prepared.trimmed, &config)?;
        let tempo = pipeline::tempo::estimate_tempo(
            &prepared.trimmed,
            sample_rate,
            &energy_onsets,
            &spec,
            &config,
        )?;
        pipeline::beats::track_beats(
            &prepared.trimmed,
            sample_rate,
            tempo.bpm,
            tempo.bpm_confidence,
            &tempo.onsets_for_beat_tracking,
            energy_onsets.len(),
        )
        .0
    } else {
        BeatGrid {
            downbeats: vec![],
            beats: vec![],
            bars: vec![],
        }
    };
    let (key, key_confidence, key_clarity) =
        pipeline::key::detect_key(&prepared.trimmed, sample_rate, &spec, &beat_grid, &config)?;
    Ok(KeyResult {
        key,
        key_confidence,
        key_clarity,
    })
}

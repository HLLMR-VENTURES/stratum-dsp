//! # Stratum DSP
//!
//! Audio analysis for DJ software: tempo (BPM), musical key and beat grid, computed from
//! decoded mono `f32` samples.
//!
//! ## Entry points
//!
//! | Function | Returns | Runs |
//! |---|---|---|
//! | [`analyze_audio`] | [`AnalysisResult`] | every stage |
//! | [`analyze_bpm`] | [`TempoResult`] | tempo and beat grid; skips key detection |
//! | [`analyze_key`] | [`KeyResult`] | key; skips tempo and beat tracking |
//! | [`analyze_with_beats`] | [`AnalysisResult`] | beat grid from the caller; skips tempo estimation and beat tracking |
//! | [`waveform_overview`] | [`WaveformOverview`] | no analysis: peak, RMS and low/mid/high band RMS per point, for drawing a track |
//! | [`waveform_overview_with_bands`] | [`WaveformOverview`] | the same, with your own low/mid/high frequency bands |
#![cfg_attr(
    feature = "decode",
    doc = "| [`analyze_file`] | [`AnalysisResult`] | decodes a file, then [`analyze_audio`] (feature `decode`) |"
)]
#![cfg_attr(
    feature = "decode",
    doc = "| [`decode_file`] | [`DecodedAudio`] | decoding only: mono samples and sample rate (feature `decode`) |"
)]
#![cfg_attr(
    not(feature = "decode"),
    doc = "| `analyze_file` | `AnalysisResult` | decodes a file, then `analyze_audio` (feature `decode`) |"
)]
#![cfg_attr(
    not(feature = "decode"),
    doc = "| `decode_file` | `DecodedAudio` | decoding only: mono samples and sample rate (feature `decode`) |"
)]
//!
//! [`analyze_bpm`] and [`analyze_key`] return the same values as the matching fields of
//! [`analyze_audio`] for the same input and config. [`AnalysisResult::confidence`] holds an
//! overall score and flags, computed by [`compute_confidence`].
//!
//! ## Example
//!
//! ```
//! use stratum_dsp::{analyze_audio, AnalysisConfig};
//!
//! // Mono samples in [-1.0, 1.0]. A 120 BPM click track stands in for decoded audio here.
//! let sample_rate = 44_100;
//! let samples: Vec<f32> = (0..sample_rate as usize * 10)
//!     .map(|i| if i % 22_050 < 441 { 0.8 } else { 0.0 })
//!     .collect();
//!
//! let result = analyze_audio(&samples, sample_rate, &AnalysisConfig::default())?;
//!
//! println!("BPM: {:.2} (confidence {:.2})", result.bpm, result.confidence.bpm_confidence);
//! println!(
//!     "Key: {} / {}",
//!     result.key.map_or("none".to_string(), |k| k.name()),
//!     result.key.map_or("none".to_string(), |k| k.alphanumeric())
//! );
//! # Ok::<(), stratum_dsp::AnalysisError>(())
//! ```
//!
//! ## Pipeline
//!
//! ```text
//! samples -> validate -> normalize -> trim silence
//!         -> onsets + STFT -> tempo (tempogram, legacy fallback) -> BPM refinement
//!         -> beat grid (tempo/phase state space, downbeats)
//!         -> key (chroma/HPCP + templates)
//!         -> AnalysisResult
//! ```
//!
//! `PIPELINE.md` in the repository describes each stage and its decision points.
//!
//! ## Stability
//!
//! The config groups, the waveform bands, the result types and the enums [`AnalysisError`],
//! [`AnalysisFlag`], [`TemplateSet`], [`NormalizationMethod`] and [`TempoEstimator`] are
//! `#[non_exhaustive]`, so later 2.x releases can add fields and variants. Start a config from
//! [`AnalysisConfig::default`] and change its fields, and give a `match` on those enums a `_`
//! arm. [`Key`] is exhaustive. `MIGRATION.md` in the repository covers the changes from 1.x.
//!
//! ## Cargo features
//!
//! - `decode`: `decode_file` and `analyze_file`, which decode audio files with Symphonia.
//!   `decode_file`'s docs list the formats. It is off by default so that WebAssembly builds
//!   work and the dependency tree stays small.
//! - `unstable`: makes the internal `features` (onsets, tempo, beats, chroma, key) and
//!   `preprocessing` (normalization, silence, channel mixing) modules public, for
//!   experimenting with the individual algorithms. They are outside semver: any 2.x release
//!   may change them. Without it, the entry points and the types re-exported at the crate root
//!   are the whole API.
//!
// Without `unstable`, an internal path must not resolve (E0603: private module).
#![cfg_attr(
    not(feature = "unstable"),
    doc = "Internal paths do not resolve without `unstable`:\n\n\
           ```compile_fail,E0603\nuse stratum_dsp::features::key::templates::TemplateSet;\n```"
)]
#![warn(missing_docs)]
#![warn(clippy::all)]

mod analysis;
mod config;
#[cfg(feature = "decode")]
mod decode;
mod error;
mod pipeline;
mod waveform;

/// Internal algorithms (onsets, tempo, beats, chroma, key). Public only with the `unstable`
/// feature, outside semver: any 2.x release may change them.
#[cfg(feature = "unstable")]
pub mod features;
#[cfg(not(feature = "unstable"))]
#[allow(dead_code, unused_imports)] // only the pipeline uses them without `unstable`
mod features;

/// Internal preprocessing (normalization, silence, channel mixing). Public only with the
/// `unstable` feature, outside semver.
#[cfg(feature = "unstable")]
pub mod preprocessing;
#[cfg(not(feature = "unstable"))]
#[allow(dead_code, unused_imports)] // only the pipeline uses them without `unstable`
mod preprocessing;

pub use analysis::confidence::{compute_confidence, AnalysisConfidence};
pub use analysis::result::{
    AnalysisFlag, AnalysisMetadata, AnalysisResult, BeatGrid, Key, KeyResult, KeyType,
    TempoCandidateDebug, TempoDiagnostics, TempoEstimator, TempoResult,
};
pub use config::{
    AnalysisConfig, DiagnosticsConfig, KeyConfig, LegacyTempoConfig, NormalizationMethod,
    OnsetConfig, PreprocessConfig, TemplateSet, TempoConfig, TempogramConfig,
};
#[cfg(feature = "decode")]
pub use decode::{analyze_file, decode_file, DecodedAudio};
pub use error::AnalysisError;
pub use waveform::{
    waveform_overview, waveform_overview_with_bands, FrequencyBand, WaveformBands,
    WaveformOverview, LOW_MID_CROSSOVER_HZ, MID_HIGH_CROSSOVER_HZ,
};

// Compiles and runs the Rust code blocks in README.md as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

// Compiles and runs the 2.0 code blocks in MIGRATION.md (its 1.x blocks are `ignore`).
#[cfg(doctest)]
#[doc = include_str!("../MIGRATION.md")]
struct MigrationDoctests;

/// Run the full analysis: tempo, beat grid and key.
///
/// # Arguments
///
/// * `samples` - Mono audio samples in [-1.0, 1.0]
/// * `sample_rate` - Sample rate in Hz (tuned at 44100)
/// * `config` - Analysis configuration; [`AnalysisConfig::default`] is the tuned set
///
/// # Returns
///
/// An [`AnalysisResult`] with BPM, key, beat grid, their confidences, the overall
/// [`AnalysisConfidence`] (from [`compute_confidence`]) and metadata.
/// `bpm` is 0.0 (with an empty beat grid) when no tempo could be estimated, and `key` is
/// `None` when key detection could not run. Neither case is an error.
///
/// # Errors
///
/// [`AnalysisError::InvalidInput`] for a config that fails [`AnalysisConfig::validate`]
/// (checked first, before any work), empty input, a zero sample rate or non-finite samples.
/// [`AnalysisError::ProcessingError`] if silence trimming leaves no audio. Errors from later
/// stages are passed through.
///
/// # Example
///
/// ```no_run
/// use stratum_dsp::{analyze_audio, AnalysisConfig};
///
/// # let samples: Vec<f32> = vec![];
/// // `samples`: decoded mono f32 audio at 44.1 kHz
/// let result = analyze_audio(&samples, 44100, &AnalysisConfig::default())?;
/// println!("{:.2} BPM, key {}", result.bpm, result.key.map_or("none".to_string(), |k| k.alphanumeric()));
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
pub fn analyze_audio(
    samples: &[f32],
    sample_rate: u32,
    config: &AnalysisConfig,
) -> Result<AnalysisResult, AnalysisError> {
    config.validate()?;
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
    } = pipeline::preprocess::preprocess(samples, sample_rate, config)?;

    // Phase 1A: Onset Detection
    // Energy-flux onsets. STFT-based onset detectors (spectral flux, HFC) run inside
    // `pipeline::tempo` for onset consensus.
    let energy_onsets = pipeline::onsets::detect_onsets(&trimmed_samples, config)?;

    // Phase 1F: Tempogram-based BPM Detection (replaces Phase 1B period estimation)
    // Compute STFT once (used by tempogram BPM, STFT-based onset detectors and key detection)
    let magnitude_spec_frames =
        pipeline::spectrogram::magnitude_spectrogram(&trimmed_samples, config)?;

    let pipeline::tempo::TempoStage {
        bpm,
        bpm_confidence,
        diagnostics: tempo_diagnostics,
        ran_legacy,
        ran_tempogram,
        onset_consensus,
    } = pipeline::tempo::estimate_tempo(
        &trimmed_samples,
        sample_rate,
        &energy_onsets,
        &magnitude_spec_frames,
        config,
    )?;

    if bpm == 0.0 {
        log::warn!(
            "Could not estimate BPM: no rhythm, or the tempogram and legacy methods both failed"
        );
    } else {
        log::debug!(
            "Estimated BPM: {:.2} (confidence: {:.3})",
            bpm,
            bpm_confidence
        );
    }

    let pipeline::beats::Rhythm {
        bpm,
        grid: beat_grid,
        stability: grid_stability,
        doubled,
    } = pipeline::beats::track_beats(&trimmed_samples, sample_rate, bpm, config.tempo.max_bpm);

    let pipeline::key::KeyStage {
        key,
        confidence: key_confidence,
        clarity: key_clarity,
        chroma_extracted,
    } = pipeline::key::detect_key(
        &trimmed_samples,
        sample_rate,
        &magnitude_spec_frames,
        config,
    )?;

    // The stages that ran, in pipeline order (names documented on `methods_used`).
    use analysis::result::method;
    let methods_used: Vec<String> = [
        (method::ONSET_CONSENSUS, onset_consensus.is_some()),
        (method::LEGACY_TEMPO, ran_legacy),
        (method::TEMPOGRAM, ran_tempogram),
        (
            method::MULTI_RESOLUTION,
            tempo_diagnostics.multi_res_used == Some(true),
        ),
        (method::OCTAVE_DOUBLING, doubled),
        (method::STATE_SPACE_BEATS, !beat_grid.beats.is_empty()),
        (
            if config.key.hpcp {
                method::HPCP
            } else {
                method::CHROMA
            },
            chroma_extracted,
        ),
        (method::KEY_TEMPLATES, key.is_some()),
    ]
    .into_iter()
    .filter(|&(_, ran)| ran)
    .map(|(name, _)| name.to_string())
    .collect();

    let processing_time_ms = start_time.elapsed().as_secs_f32() * 1000.0;

    let (confidence_warnings, flags) =
        pipeline::report::confidence_warnings(bpm, grid_stability, key_confidence, key_clarity);

    // Shift beat-grid times from trimmed-audio time back to original-audio time.
    let beat_grid = if trim_offset_seconds > 0.0 {
        pipeline::shift_grid(beat_grid, trim_offset_seconds)
    } else {
        beat_grid
    };

    let mut result = AnalysisResult {
        bpm,
        bpm_confidence,
        key,
        key_confidence,
        key_clarity,
        beat_grid,
        grid_stability,
        confidence: AnalysisConfidence::none(),
        metadata: AnalysisMetadata {
            duration_seconds: trimmed_samples.len() as f32 / sample_rate as f32,
            sample_rate,
            processing_time_ms,
            algorithm_version: env!("CARGO_PKG_VERSION").to_string(),
            onset_method_consensus: onset_consensus,
            methods_used,
            flags,
            confidence_warnings,
            tempo_diagnostics,
        },
    };

    // Overall confidence and score-based flags, computed from the result's own fields.
    result.confidence = compute_confidence(&result);
    log::debug!(
        "Analysis complete: BPM={:.2} (conf={:.3}), Key={:?} (conf={:.3}), Overall confidence={:.3}",
        result.bpm,
        result.confidence.bpm_confidence,
        result.key,
        result.confidence.key_confidence,
        result.confidence.overall_confidence
    );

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
    config: &AnalysisConfig,
) -> Result<TempoResult, AnalysisError> {
    config.validate()?;
    let prepared = pipeline::preprocess::preprocess(samples, sample_rate, config)?;
    let energy_onsets = pipeline::onsets::detect_onsets(&prepared.trimmed, config)?;
    let spec = pipeline::spectrogram::magnitude_spectrogram(&prepared.trimmed, config)?;
    let tempo = pipeline::tempo::estimate_tempo(
        &prepared.trimmed,
        sample_rate,
        &energy_onsets,
        &spec,
        config,
    )?;
    let rhythm = pipeline::beats::track_beats(
        &prepared.trimmed,
        sample_rate,
        tempo.bpm,
        config.tempo.max_bpm,
    );
    Ok(TempoResult {
        bpm: rhythm.bpm,
        bpm_confidence: tempo.bpm_confidence,
        beat_grid: pipeline::shift_grid(rhythm.grid, prepared.trim_offset_seconds),
        grid_stability: rhythm.stability,
    })
}

/// Key only. Skips tempo estimation and beat tracking. Results are identical to the key fields
/// of [`analyze_audio`] for the same input and config.
///
/// # Errors
///
/// Returns an error for invalid input, as [`analyze_audio`] does. It can succeed where
/// [`analyze_audio`] fails in a stage this function skips.
pub fn analyze_key(
    samples: &[f32],
    sample_rate: u32,
    config: &AnalysisConfig,
) -> Result<KeyResult, AnalysisError> {
    config.validate()?;
    let prepared = pipeline::preprocess::preprocess(samples, sample_rate, config)?;
    let spec = pipeline::spectrogram::magnitude_spectrogram(&prepared.trimmed, config)?;
    let k = pipeline::key::detect_key(&prepared.trimmed, sample_rate, &spec, config)?;
    Ok(KeyResult {
        key: k.key,
        key_confidence: k.confidence,
        key_clarity: k.clarity,
    })
}

/// Full analysis with the caller's beat grid instead of the built-in tempo estimation and
/// beat tracking, for when the beats are already known (set by hand in DJ software, or from
/// another analyzer).
///
/// `beats` are beat times in seconds from the start of `samples`, as
/// [`BeatGrid::beats`] reports them. The result keeps them as they are; the downbeats and
/// bars are found from the audio (4/4 or 3/4). `bpm` is 60 / the median beat interval.
/// `grid_stability` says how well the beats fit the audio: steady intervals, and beats that
/// land on onsets. `bpm_confidence` is the same value.
/// Key detection runs as in [`analyze_audio`], with identical results.
/// [`TempoDiagnostics::selected`] is [`TempoEstimator::CallerBeats`].
///
/// Limits:
///
/// - "The audio" here is `samples` with leading and trailing silence trimmed.
/// - Beats outside the audio are kept in the result but not scored. With fewer than 3 beats
///   inside the audio, `grid_stability` is 0.
/// - Downbeats are found when at least 8 beats fall inside the audio. Otherwise, or when
///   the low band has no onsets at the beats, the first beat inside the audio is taken as
///   beat 1 of a 4/4 bar. With fewer than 2 beats inside, the first beat is.
/// - `grid_stability` does not tell a grid at half or double the tempo from the right one.
/// - It does not catch an offset of a few tens of milliseconds. On click tracks, a grid
///   30 ms off still scored 1, and a grid a quarter beat off scored 0.
/// - A grid half a beat off scores low, unless the music has notes between the beats (such
///   as eighth-note hi-hats). Then it can score as high as the right grid.
///
/// ```no_run
/// use stratum_dsp::{analyze_with_beats, AnalysisConfig};
///
/// # let samples: Vec<f32> = vec![];
/// // A 128 BPM grid starting at 0.25 s, for a 3-minute track.
/// let beats: Vec<f32> = (0..384).map(|i| 0.25 + i as f32 * 60.0 / 128.0).collect();
/// let result = analyze_with_beats(&samples, 44100, &beats, &AnalysisConfig::default())?;
/// println!("downbeats: {:?}", &result.beat_grid.downbeats[..4]);
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
///
/// # Errors
///
/// [`AnalysisError::InvalidInput`] when `beats` has fewer than 2 times, or a time that is
/// negative, not finite or not later than the one before it. Also when the beats give a
/// BPM above 1000 or not finite (beats too close together). Otherwise as [`analyze_audio`].
pub fn analyze_with_beats(
    samples: &[f32],
    sample_rate: u32,
    beats: &[f32],
    config: &AnalysisConfig,
) -> Result<AnalysisResult, AnalysisError> {
    config.validate()?;
    if beats.len() < 2 {
        return Err(AnalysisError::InvalidInput(format!(
            "At least 2 beats are needed, got {}",
            beats.len()
        )));
    }
    if let Some(i) = beats.iter().position(|b| !b.is_finite() || *b < 0.0) {
        return Err(AnalysisError::InvalidInput(format!(
            "Beat {i} ({}) is negative or not finite",
            beats[i]
        )));
    }
    if let Some(i) = beats.windows(2).position(|w| w[1] <= w[0]) {
        return Err(AnalysisError::InvalidInput(format!(
            "Beat {} ({}) is not later than beat {i} ({})",
            i + 1,
            beats[i + 1],
            beats[i]
        )));
    }
    const MAX_BPM: f32 = 1000.0;
    let mut intervals: Vec<f32> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    intervals.sort_by(f32::total_cmp);
    let mid = intervals.len() / 2;
    let median = if intervals.len().is_multiple_of(2) {
        (intervals[mid - 1] + intervals[mid]) / 2.0
    } else {
        intervals[mid]
    };
    let bpm = 60.0 / median;
    if !bpm.is_finite() || bpm > MAX_BPM {
        return Err(AnalysisError::InvalidInput(format!(
            "The beats give {bpm} BPM; at most {MAX_BPM} is accepted"
        )));
    }
    let start_time = std::time::Instant::now();

    let prepared = pipeline::preprocess::preprocess(samples, sample_rate, config)?;
    let spec = pipeline::spectrogram::magnitude_spectrogram(&prepared.trimmed, config)?;
    let offset = f64::from(prepared.trim_offset_seconds);
    let trimmed_beats: Vec<f64> = beats.iter().map(|&b| f64::from(b) - offset).collect();
    let fitted = pipeline::beats::fit_beats(&prepared.trimmed, sample_rate, &trimmed_beats);

    let pipeline::key::KeyStage {
        key,
        confidence: key_confidence,
        clarity: key_clarity,
        chroma_extracted,
    } = pipeline::key::detect_key(&prepared.trimmed, sample_rate, &spec, config)?;

    let beat_grid =
        features::beat_tracking::grid_from_beat_times(beats, fitted.meter, fitted.phase)
            .unwrap_or_default();

    use analysis::result::method;
    let methods_used: Vec<String> = [
        (method::CALLER_BEATS, true),
        (
            if config.key.hpcp {
                method::HPCP
            } else {
                method::CHROMA
            },
            chroma_extracted,
        ),
        (method::KEY_TEMPLATES, key.is_some()),
    ]
    .into_iter()
    .filter(|&(_, ran)| ran)
    .map(|(name, _)| name.to_string())
    .collect();

    let (confidence_warnings, flags) =
        pipeline::report::confidence_warnings(bpm, fitted.stability, key_confidence, key_clarity);

    let mut result = AnalysisResult {
        bpm,
        bpm_confidence: fitted.stability,
        key,
        key_confidence,
        key_clarity,
        beat_grid,
        grid_stability: fitted.stability,
        confidence: AnalysisConfidence::none(),
        metadata: AnalysisMetadata {
            duration_seconds: prepared.trimmed.len() as f32 / sample_rate as f32,
            sample_rate,
            processing_time_ms: start_time.elapsed().as_secs_f32() * 1000.0,
            algorithm_version: env!("CARGO_PKG_VERSION").to_string(),
            onset_method_consensus: None,
            methods_used,
            flags,
            confidence_warnings,
            tempo_diagnostics: TempoDiagnostics {
                selected: Some(TempoEstimator::CallerBeats),
                ..TempoDiagnostics::default()
            },
        },
    };
    result.confidence = compute_confidence(&result);
    Ok(result)
}

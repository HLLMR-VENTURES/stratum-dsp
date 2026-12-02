use crate::config::AnalysisConfig;
use crate::error::AnalysisError;

pub(crate) struct Prepared {
    /// Normalized, silence-trimmed samples. All stage times are relative to these.
    pub trimmed: Vec<f32>,
    /// Seconds of leading silence removed; add to every reported time.
    pub trim_offset_seconds: f32,
}

pub(crate) fn preprocess(
    samples: &[f32],
    sample_rate: u32,
    config: &AnalysisConfig,
) -> Result<Prepared, AnalysisError> {
    if samples.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "Empty audio samples".to_string(),
        ));
    }

    if sample_rate == 0 {
        return Err(AnalysisError::InvalidInput(
            "Invalid sample rate".to_string(),
        ));
    }

    if let Some(idx) = samples.iter().position(|s| !s.is_finite()) {
        return Err(AnalysisError::InvalidInput(format!(
            "Non-finite sample (NaN or infinity) at index {}",
            idx
        )));
    }

    validate_config(config)?;

    // Phase 1A: Preprocessing
    let mut processed_samples = samples.to_vec();

    // 1. Normalization
    use crate::preprocessing::normalization::{normalize, NormalizationConfig};
    if config.enable_normalization {
        let norm_config = NormalizationConfig {
            method: config.normalization,
            target_loudness_lufs: -14.0, // Default target
            max_headroom_db: 1.0,
        };
        let _loudness_metadata =
            normalize(&mut processed_samples, norm_config, sample_rate as f32)?;
    } else {
        log::debug!("Skipping normalization (enable_normalization=false)");
    }

    // 2. Silence detection and trimming
    use crate::preprocessing::silence::{detect_and_trim, SilenceDetector};
    let (trimmed_samples, silence_regions) = if config.enable_silence_trimming {
        let silence_detector = SilenceDetector {
            threshold_db: config.min_amplitude_db,
            min_duration_ms: 500,
            frame_size: config.frame_size,
        };
        detect_and_trim(&processed_samples, sample_rate, silence_detector)?
    } else {
        log::debug!("Skipping silence trimming (enable_silence_trimming=false)");
        (processed_samples.clone(), Vec::new())
    };

    if trimmed_samples.is_empty() {
        return Err(AnalysisError::ProcessingError(
            "Audio is entirely silent after trimming".to_string(),
        ));
    }

    // All later stages compute times on the trimmed audio. Leading silence removed by
    // `detect_and_trim` (a silence region starting at sample 0) must be added back to every
    // reported time so results line up with the caller's audio (v1.1 fix).
    let trim_offset_seconds = silence_regions
        .first()
        .filter(|(start, _)| *start == 0)
        .map(|(_, end)| *end as f32 / sample_rate as f32)
        .unwrap_or(0.0);

    // Checked last so inputs failing an earlier check keep returning that error. Same error
    // `detect_energy_flux_onsets` returns; `analyze_key` skips onsets and would otherwise
    // divide by zero in the STFT.
    if config.hop_size == 0 {
        return Err(AnalysisError::InvalidInput(
            "Hop size must be > 0".to_string(),
        ));
    }

    Ok(Prepared {
        trimmed: trimmed_samples,
        trim_offset_seconds,
    })
}

/// Config checks shared by every entry point (1.3.0 review findings 3 and 6). Before 1.4.1
/// these values hung, aborted on allocation, panicked or were silently accepted.
fn validate_config(config: &AnalysisConfig) -> Result<(), AnalysisError> {
    if config.frame_size < 2 {
        return Err(AnalysisError::InvalidInput(format!(
            "frame_size must be >= 2, got {}",
            config.frame_size
        )));
    }
    crate::features::period::bpm_grid_len(config.min_bpm, config.max_bpm, config.bpm_resolution)?;
    Ok(())
}

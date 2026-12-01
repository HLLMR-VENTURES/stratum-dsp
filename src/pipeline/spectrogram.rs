use crate::config::AnalysisConfig;
use crate::error::AnalysisError;
use crate::features::chroma::extractor::compute_stft;

/// Magnitude STFT frames shared by tempo estimation and key detection.
pub(crate) fn magnitude_spectrogram(
    trimmed: &[f32],
    config: &AnalysisConfig,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    compute_stft(trimmed, config.frame_size, config.hop_size)
}

use crate::config::AnalysisConfig;
use crate::error::AnalysisError;
use crate::features::onset::energy_flux::detect_energy_flux_onsets;

/// Energy-flux onsets (sample indices into the trimmed audio).
pub(crate) fn detect_onsets(
    trimmed: &[f32],
    config: &AnalysisConfig,
) -> Result<Vec<usize>, AnalysisError> {
    let energy_onsets = detect_energy_flux_onsets(
        trimmed,
        config.frame_size,
        config.hop_size,
        -20.0, // threshold_db
    )?;

    log::debug!("Detected {} onsets using energy flux", energy_onsets.len());
    Ok(energy_onsets)
}

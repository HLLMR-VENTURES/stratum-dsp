use crate::analysis::result::AnalysisFlag;

/// Human-readable warnings and flags derived from the stage outputs.
pub(crate) fn confidence_warnings(
    bpm: f32,
    grid_stability: f32,
    key_confidence: f32,
    key_clarity: f32,
) -> (Vec<String>, Vec<AnalysisFlag>) {
    // Build confidence warnings
    let mut confidence_warnings = Vec::new();
    let mut flags = Vec::new();

    if bpm == 0.0 {
        confidence_warnings.push(
            "BPM detection failed: no rhythm, too few onsets or an estimation error".to_string(),
        );
    }
    if grid_stability < 0.5 {
        confidence_warnings.push(format!(
            "Low beat grid stability: {:.2} (weak, irregular or drifting beat)",
            grid_stability
        ));
    }
    if key_confidence < 0.3 {
        confidence_warnings.push(format!(
            "Low key detection confidence: {:.2} (may indicate ambiguous or atonal music)",
            key_confidence
        ));
    }
    if key_clarity < 0.2 {
        confidence_warnings.push(format!(
            "Low key clarity: {:.2} (track may be atonal or have weak tonality)",
            key_clarity
        ));
        flags.push(crate::analysis::result::AnalysisFlag::WeakTonality);
    }

    (confidence_warnings, flags)
}

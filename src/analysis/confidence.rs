//! Confidence scoring.
//!
//! [`compute_confidence`] combines the BPM confidence, key confidence (adjusted for key
//! clarity) and grid stability of an [`AnalysisResult`] into an overall score, and adds flags
//! for low scores. [`analyze_audio`](crate::analyze_audio) stores its output in
//! [`AnalysisResult::confidence`].
//!
//! # Example
//!
//! ```no_run
//! use stratum_dsp::{analyze_audio, AnalysisConfig};
//!
//! let samples = vec![0.0f32; 44100 * 30];
//! let result = analyze_audio(&samples, 44100, &AnalysisConfig::default())?;
//!
//! println!("Overall confidence: {:.2}", result.confidence.overall_confidence);
//! # Ok::<(), stratum_dsp::AnalysisError>(())
//! ```

use super::result::{AnalysisFlag, AnalysisResult};
use serde::{Deserialize, Serialize};

/// Confidence scores computed by [`compute_confidence`], held in
/// [`AnalysisResult::confidence`].
///
/// Built only by the library (see [`compute_confidence`]):
///
/// ```compile_fail,E0639
/// use stratum_dsp::AnalysisConfidence;
///
/// let confidence = AnalysisConfidence {
///     bpm_confidence: 1.0,
///     key_confidence: 1.0,
///     grid_stability: 1.0,
///     overall_confidence: 1.0,
///     flags: vec![],
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AnalysisConfidence {
    /// BPM confidence (0.0-1.0): the result's `bpm_confidence`, reduced by 30% when a
    /// metadata warning mentions BPM; 0.0 when `bpm` is 0.
    pub bpm_confidence: f32,

    /// Key confidence (0.0-1.0): the result's `key_confidence`, scaled down for low key
    /// clarity (×0.6 below 0.2, ×0.85 below 0.5) and by 30% when a metadata warning concerns
    /// the key.
    pub key_confidence: f32,

    /// Grid stability (0.0-1.0): the result's `grid_stability`, clamped.
    pub grid_stability: f32,

    /// Overall confidence (0.0-1.0).
    ///
    /// When both BPM and key confidence are above 0: 40% BPM + 30% key + 30% grid stability.
    /// When only one of them is above 0: that one × 0.6. Otherwise 0.0.
    pub overall_confidence: f32,

    /// The result's metadata flags, plus [`AnalysisFlag::MultimodalBpm`] (BPM confidence
    /// below 0.3), [`AnalysisFlag::WeakTonality`] (key confidence below 0.2) and
    /// [`AnalysisFlag::TempoVariation`] (grid stability below 0.3). The two tempo flags are not
    /// added when the result has no tempo (`bpm` is 0.0): there is no tempo to be ambiguous and
    /// no beat grid to be unstable. A flag can appear twice.
    pub flags: Vec<AnalysisFlag>,
}

/// Compute confidence scores for an analysis result.
///
/// [`analyze_audio`](crate::analyze_audio) already stores this function's output in
/// [`AnalysisResult::confidence`]. Call it yourself only for a result whose fields you have
/// changed. The scores are derived only from the result's own fields (not from its
/// `confidence`). Each field of [`AnalysisConfidence`] documents its formula.
///
/// # Example
///
/// ```no_run
/// use stratum_dsp::{analyze_audio, AnalysisConfig};
/// use stratum_dsp::compute_confidence;
///
/// let samples = vec![0.0f32; 44100 * 30];
/// let result = analyze_audio(&samples, 44100, &AnalysisConfig::default())?;
/// let confidence = compute_confidence(&result);
///
/// if confidence.overall_confidence < 0.5 {
///     println!("Warning: Low confidence analysis");
/// }
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
pub fn compute_confidence(result: &AnalysisResult) -> AnalysisConfidence {
    log::debug!("Computing confidence scores for analysis result");

    // 1. BPM Confidence
    let bpm_confidence = compute_bpm_confidence(result);

    // 2. Key Confidence
    let key_confidence = compute_key_confidence(result);

    // 3. Grid Stability (already computed, but we validate it)
    let grid_stability = result.grid_stability.clamp(0.0, 1.0);

    // 4. Overall Confidence (weighted average)
    // Weights: BPM=40%, Key=30%, Grid=30%
    // If any component failed (confidence = 0), reduce overall confidence
    let overall_confidence = if bpm_confidence > 0.0 && key_confidence > 0.0 {
        // All components succeeded: weighted average
        (bpm_confidence * 0.4 + key_confidence * 0.3 + grid_stability * 0.3).clamp(0.0, 1.0)
    } else if bpm_confidence > 0.0 {
        // Only BPM succeeded: use BPM confidence with penalty
        bpm_confidence * 0.6
    } else if key_confidence > 0.0 {
        // Only key succeeded: use key confidence with penalty
        key_confidence * 0.6
    } else {
        // All components failed
        0.0
    };

    // 5. Collect flags
    let mut flags = result.metadata.flags.clone();

    // Add confidence-based flags. The two tempo flags describe a tempo estimate and its beat
    // grid; a result with no tempo (bpm 0.0) has neither, so they do not apply.
    let has_tempo = result.bpm > 0.0;
    if has_tempo && bpm_confidence < 0.3 {
        flags.push(AnalysisFlag::MultimodalBpm);
    }
    if key_confidence < 0.2 {
        flags.push(AnalysisFlag::WeakTonality);
    }
    if has_tempo && grid_stability < 0.3 {
        flags.push(AnalysisFlag::TempoVariation);
    }

    log::debug!(
        "Confidence scores: BPM={:.3}, Key={:.3}, Grid={:.3}, Overall={:.3}",
        bpm_confidence,
        key_confidence,
        grid_stability,
        overall_confidence
    );

    AnalysisConfidence {
        bpm_confidence,
        key_confidence,
        grid_stability,
        overall_confidence,
        flags,
    }
}

impl AnalysisConfidence {
    /// All scores 0.0 and no flags: a placeholder until [`compute_confidence`] runs.
    pub(crate) fn none() -> Self {
        AnalysisConfidence {
            bpm_confidence: 0.0,
            key_confidence: 0.0,
            grid_stability: 0.0,
            overall_confidence: 0.0,
            flags: Vec::new(),
        }
    }

    /// Check if overall confidence is high (>= 0.7)
    ///
    /// # Returns
    ///
    /// `true` if overall confidence is high, `false` otherwise
    pub fn is_high_confidence(&self) -> bool {
        self.overall_confidence >= 0.7
    }

    /// Check if overall confidence is low (< 0.5)
    ///
    /// # Returns
    ///
    /// `true` if overall confidence is low, `false` otherwise
    pub fn is_low_confidence(&self) -> bool {
        self.overall_confidence < 0.5
    }

    /// Check if overall confidence is medium (0.5-0.7)
    ///
    /// # Returns
    ///
    /// `true` if overall confidence is medium, `false` otherwise
    pub fn is_medium_confidence(&self) -> bool {
        self.overall_confidence >= 0.5 && self.overall_confidence < 0.7
    }

    /// Get a human-readable confidence level description
    ///
    /// # Returns
    ///
    /// String describing the confidence level: "High", "Medium", or "Low"
    pub fn confidence_level(&self) -> &'static str {
        if self.is_high_confidence() {
            "High"
        } else if self.is_low_confidence() {
            "Low"
        } else {
            "Medium"
        }
    }
}

/// Compute BPM confidence from analysis result
///
/// BPM confidence is based on:
/// - The confidence reported by tempo estimation
/// - BPM warnings in the metadata
/// - Edge cases (BPM = 0 indicates failure)
fn compute_bpm_confidence(result: &AnalysisResult) -> f32 {
    if result.bpm <= 0.0 {
        // BPM detection failed
        return 0.0;
    }

    // Use the confidence from period estimation
    // This already includes method agreement and peak prominence
    let base_confidence = result.bpm_confidence.clamp(0.0, 1.0);

    // Additional adjustments based on metadata
    // Check if there are warnings about BPM
    let has_bpm_warning = result
        .metadata
        .confidence_warnings
        .iter()
        .any(|w| w.contains("BPM"));

    if has_bpm_warning {
        // Reduce confidence if there are warnings
        base_confidence * 0.7
    } else {
        base_confidence
    }
}

/// Compute key confidence from analysis result
///
/// Key confidence is based on:
/// - The confidence score from key detection
/// - Key clarity (tonal strength) - directly incorporated
/// - Edge cases (low confidence indicates ambiguous/atonal music)
fn compute_key_confidence(result: &AnalysisResult) -> f32 {
    if result.key_confidence <= 0.0 {
        // Key detection failed or returned default
        return 0.0;
    }

    // Use the confidence from key detection
    // This already includes template matching score difference
    let base_confidence = result.key_confidence.clamp(0.0, 1.0);

    // Incorporate key clarity directly: low clarity reduces confidence
    // Key clarity is a strong indicator of detection reliability
    let clarity_adjustment = if result.key_clarity < 0.2 {
        // Low clarity: significant penalty
        0.6
    } else if result.key_clarity < 0.5 {
        // Medium clarity: moderate penalty
        0.85
    } else {
        // High clarity: no penalty (or slight boost)
        1.0
    };

    // Additional adjustments based on metadata warnings
    let has_key_warning = result
        .metadata
        .confidence_warnings
        .iter()
        .any(|w| w.contains("key") || w.contains("Key") || w.contains("tonality"));

    let warning_adjustment = if has_key_warning { 0.7 } else { 1.0 };

    // Apply both adjustments (multiplicative)
    base_confidence * clarity_adjustment * warning_adjustment
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::result::{AnalysisMetadata, AnalysisResult, BeatGrid, Key};

    fn create_test_result(
        bpm: f32,
        bpm_confidence: f32,
        key: Key,
        key_confidence: f32,
        key_clarity: f32,
        grid_stability: f32,
    ) -> AnalysisResult {
        AnalysisResult {
            bpm,
            bpm_confidence,
            key: Some(key),
            key_confidence,
            key_clarity,
            beat_grid: BeatGrid::default(),
            grid_stability,
            confidence: AnalysisConfidence::none(),
            metadata: AnalysisMetadata {
                duration_seconds: 30.0,
                sample_rate: 44100,
                processing_time_ms: 100.0,
                algorithm_version: "0.1.0-alpha".to_string(),
                onset_method_consensus: None,
                methods_used: vec![],
                flags: vec![],
                confidence_warnings: vec![],
                tempo_diagnostics: Default::default(),
            },
        }
    }

    #[test]
    fn test_compute_confidence_all_good() {
        let result = create_test_result(
            120.0,
            0.9,
            Key::Major(0),
            0.8,
            0.7, // High key clarity
            0.85,
        );

        let confidence = compute_confidence(&result);

        assert_eq!(confidence.bpm_confidence, 0.9);
        assert_eq!(confidence.key_confidence, 0.8);
        assert_eq!(confidence.grid_stability, 0.85);

        // Overall: 0.9*0.4 + 0.8*0.3 + 0.85*0.3 = 0.36 + 0.24 + 0.255 = 0.855
        assert!((confidence.overall_confidence - 0.855).abs() < 0.01);
    }

    #[test]
    fn test_compute_confidence_bpm_failed() {
        let result = create_test_result(
            0.0,
            0.0,
            Key::Major(0),
            0.8,
            0.7, // High key clarity
            0.85,
        );

        let confidence = compute_confidence(&result);

        assert_eq!(confidence.bpm_confidence, 0.0);
        assert_eq!(confidence.key_confidence, 0.8);
        assert_eq!(confidence.grid_stability, 0.85);

        // Overall: Only key and grid, but BPM failed so overall is reduced
        // Only key succeeded: 0.8 * 0.6 = 0.48
        assert!((confidence.overall_confidence - 0.48).abs() < 0.01);
    }

    #[test]
    fn no_tempo_result_gets_no_tempo_flags() {
        // bpm 0.0 is "no tempo": no MultimodalBpm, no TempoVariation. Key flags still apply.
        let result = create_test_result(0.0, 0.0, Key::Major(0), 0.1, 0.1, 0.0);
        let flags = compute_confidence(&result).flags;
        assert!(!flags.contains(&AnalysisFlag::MultimodalBpm), "{flags:?}");
        assert!(!flags.contains(&AnalysisFlag::TempoVariation), "{flags:?}");
        assert!(flags.contains(&AnalysisFlag::WeakTonality), "{flags:?}");

        // With a tempo, a weak one and an unstable grid are still flagged.
        let result = create_test_result(120.0, 0.1, Key::Major(0), 0.8, 0.7, 0.1);
        let flags = compute_confidence(&result).flags;
        assert!(flags.contains(&AnalysisFlag::MultimodalBpm), "{flags:?}");
        assert!(flags.contains(&AnalysisFlag::TempoVariation), "{flags:?}");
    }

    #[test]
    fn test_compute_confidence_key_failed() {
        let mut result = create_test_result(
            120.0,
            0.9,
            Key::Major(0),
            0.0,
            0.0, // No key clarity when key failed
            0.85,
        );
        result.key = None; // what analyze_audio reports when key detection could not run

        let confidence = compute_confidence(&result);

        assert_eq!(confidence.bpm_confidence, 0.9);
        assert_eq!(confidence.key_confidence, 0.0);
        assert_eq!(confidence.grid_stability, 0.85);

        // Overall: Only BPM succeeded: 0.9 * 0.6 = 0.54
        assert!((confidence.overall_confidence - 0.54).abs() < 0.01);
    }

    #[test]
    fn test_compute_confidence_all_failed() {
        let result = create_test_result(
            0.0,
            0.0,
            Key::Major(0),
            0.0,
            0.0, // No key clarity
            0.0,
        );

        let confidence = compute_confidence(&result);

        assert_eq!(confidence.bpm_confidence, 0.0);
        assert_eq!(confidence.key_confidence, 0.0);
        assert_eq!(confidence.grid_stability, 0.0);
        assert_eq!(confidence.overall_confidence, 0.0);
    }

    #[test]
    fn test_compute_confidence_with_warnings() {
        let mut result = create_test_result(
            120.0,
            0.9,
            Key::Major(0),
            0.8,
            0.7, // High key clarity
            0.85,
        );

        result
            .metadata
            .confidence_warnings
            .push("BPM detection failed: insufficient onsets".to_string());

        let confidence = compute_confidence(&result);

        // BPM confidence should be reduced due to warning
        assert!(confidence.bpm_confidence < 0.9);
        assert!(confidence.bpm_confidence > 0.0);
    }

    #[test]
    fn test_compute_confidence_clamping() {
        // Test that confidences are clamped to [0, 1]
        let result = create_test_result(
            120.0,
            1.5, // > 1.0
            Key::Major(0),
            -0.5, // < 0.0
            0.7,  // Normal key clarity
            2.0,  // > 1.0
        );

        let confidence = compute_confidence(&result);

        assert!(confidence.bpm_confidence <= 1.0);
        assert!(confidence.key_confidence >= 0.0);
        assert!(confidence.grid_stability <= 1.0);
        assert!(confidence.overall_confidence >= 0.0);
        assert!(confidence.overall_confidence <= 1.0);
    }

    #[test]
    fn test_confidence_helper_methods() {
        let result = create_test_result(120.0, 0.9, Key::Major(0), 0.8, 0.7, 0.85);

        let confidence = compute_confidence(&result);

        // Should be high confidence
        assert!(confidence.is_high_confidence());
        assert!(!confidence.is_low_confidence());
        assert!(!confidence.is_medium_confidence());
        assert_eq!(confidence.confidence_level(), "High");

        // Test low confidence case
        let low_result = create_test_result(0.0, 0.0, Key::Major(0), 0.0, 0.0, 0.0);

        let low_confidence = compute_confidence(&low_result);
        assert!(low_confidence.is_low_confidence());
        assert!(!low_confidence.is_high_confidence());
        assert_eq!(low_confidence.confidence_level(), "Low");
    }

    #[test]
    fn test_key_clarity_adjustment() {
        // Test that low key clarity reduces confidence
        let high_clarity_result = create_test_result(
            120.0,
            0.9,
            Key::Major(0),
            0.8,
            0.7, // High clarity
            0.85,
        );

        let low_clarity_result = create_test_result(
            120.0,
            0.9,
            Key::Major(0),
            0.8,
            0.1, // Low clarity
            0.85,
        );

        let high_conf = compute_confidence(&high_clarity_result);
        let low_conf = compute_confidence(&low_clarity_result);

        // Low clarity should result in lower key confidence
        assert!(low_conf.key_confidence < high_conf.key_confidence);
    }
}

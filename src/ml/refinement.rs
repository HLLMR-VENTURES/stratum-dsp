//! ML refinement (placeholder, requires the `ml` feature).
//!
//! Not implemented: [`refine_with_ml`] always returns
//! [`AnalysisError::NotImplemented`](crate::AnalysisError::NotImplemented). The analysis
//! pipeline is signal processing only.

use crate::analysis::result::AnalysisResult;

/// Refine an analysis result with an ML model.
///
/// # Errors
///
/// Not implemented: always returns
/// [`AnalysisError::NotImplemented`](crate::AnalysisError::NotImplemented).
pub fn refine_with_ml(
    _initial_result: &AnalysisResult,
    _features: &[f32],
    _model: &super::onnx_model::OnnxModel,
) -> Result<AnalysisResult, crate::error::AnalysisError> {
    log::debug!("Refining analysis with ML model");
    Err(crate::error::AnalysisError::NotImplemented(
        "Phase 2: ML refinement not yet implemented (enable during ML integration)".to_string(),
    ))
}

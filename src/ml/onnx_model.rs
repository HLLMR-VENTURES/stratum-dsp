//! ONNX model loading and inference (placeholder, requires the `ml` feature).
//!
//! Not implemented: [`OnnxModel::load`] and [`OnnxModel::infer`] always return
//! [`AnalysisError::NotImplemented`](crate::AnalysisError::NotImplemented).

/// ONNX model for confidence refinement (placeholder; cannot be loaded yet).
#[derive(Debug)]
pub struct OnnxModel {
    // Phase 2 TODO: store ORT session/model state here.
}

impl OnnxModel {
    /// Load an ONNX model from a file.
    ///
    /// # Errors
    ///
    /// Not implemented: always returns
    /// [`AnalysisError::NotImplemented`](crate::AnalysisError::NotImplemented).
    pub fn load(path: &str) -> Result<Self, crate::error::AnalysisError> {
        log::debug!("Loading ONNX model from: {}", path);
        Err(crate::error::AnalysisError::NotImplemented(
            "Phase 2: ONNX model loading not yet implemented (enable during ML integration)"
                .to_string(),
        ))
    }

    /// Run inference on a feature vector.
    ///
    /// # Errors
    ///
    /// Not implemented: always returns
    /// [`AnalysisError::NotImplemented`](crate::AnalysisError::NotImplemented).
    pub fn infer(&self, features: &[f32]) -> Result<f32, crate::error::AnalysisError> {
        log::debug!("Running ONNX inference on {} features", features.len());
        let _ = features; // Suppress unused warning
        Err(crate::error::AnalysisError::NotImplemented(
            "Phase 2: ONNX inference not yet implemented (enable during ML integration)"
                .to_string(),
        ))
    }
}

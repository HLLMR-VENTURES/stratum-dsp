//! Placeholder for ML refinement (requires the `ml` feature).
//!
//! **Not implemented.** Model loading, inference and refinement return
//! [`AnalysisError::NotImplemented`], and edge-case detection returns an empty list.
//! [`analyze_audio`](crate::analyze_audio) does not call this module. Enabling the feature
//! only adds the `ort` (ONNX Runtime) dependency.
//!
//! [`AnalysisError::NotImplemented`]: crate::AnalysisError::NotImplemented

#[cfg(feature = "ml")]
pub mod onnx_model;

#[cfg(feature = "ml")]
pub mod refinement;

#[cfg(feature = "ml")]
pub mod edge_cases;

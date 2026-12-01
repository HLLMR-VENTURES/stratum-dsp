//! Result types and confidence scoring.
//!
//! - [`result`] holds [`AnalysisResult`](result::AnalysisResult),
//!   [`TempoResult`](result::TempoResult), [`KeyResult`](result::KeyResult),
//!   [`Key`](result::Key) and related types.
//! - [`confidence`] holds [`compute_confidence`](confidence::compute_confidence).
//! - [`metadata`] holds a standalone metadata type that the library does not use.

pub mod confidence;
pub mod metadata;
pub mod result;

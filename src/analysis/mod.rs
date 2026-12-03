//! Result types and confidence scoring.
//!
//! - [`result`] holds [`AnalysisResult`](result::AnalysisResult),
//!   [`TempoResult`](result::TempoResult), [`KeyResult`](result::KeyResult),
//!   [`Key`](result::Key) and related types.
//! - [`confidence`] holds [`compute_confidence`](confidence::compute_confidence).

pub mod confidence;
pub mod result;

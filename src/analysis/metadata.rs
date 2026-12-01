//! Standalone metadata type.
//!
//! **Not the metadata in analysis results.** [`AnalysisResult::metadata`] is a
//! [`result::AnalysisMetadata`](super::result::AnalysisMetadata), which is also the type
//! re-exported at the crate root. Nothing in the library produces or reads this module's type.
//!
//! [`AnalysisResult::metadata`]: super::result::AnalysisResult::metadata

use super::result::AnalysisFlag;

/// Standalone metadata with a subset of the fields of
/// [`result::AnalysisMetadata`](super::result::AnalysisMetadata). Not used by the library.
#[derive(Debug, Clone)]
pub struct AnalysisMetadata {
    /// Algorithm version
    pub algorithm_version: String,

    /// Onset method consensus score
    pub onset_method_consensus: f32,

    /// Methods used
    pub methods_used: Vec<String>,

    /// Analysis flags
    pub flags: Vec<AnalysisFlag>,
}

impl Default for AnalysisMetadata {
    fn default() -> Self {
        Self {
            algorithm_version: env!("CARGO_PKG_VERSION").to_string(),
            onset_method_consensus: 0.0,
            methods_used: vec![],
            flags: vec![],
        }
    }
}

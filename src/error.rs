//! Error types for the audio analysis engine

use std::fmt;

/// Errors that can occur during audio analysis
///
/// Later releases may add variants, so matching needs a wildcard arm (`_ =>`):
///
/// ```compile_fail,E0004
/// use stratum_dsp::AnalysisError;
///
/// fn kind(error: AnalysisError) -> &'static str {
///     match error {
///         AnalysisError::InvalidInput(_) => "invalid input",
///         AnalysisError::DecodingError(_) => "decoding",
///         AnalysisError::ProcessingError(_) => "processing",
///         AnalysisError::NumericalError(_) => "numerical",
///     }
/// }
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum AnalysisError {
    /// Invalid input parameters
    InvalidInput(String),

    /// Audio decoding error. The library does not decode audio and does not return this
    /// variant; it is available to callers that wrap decoding and analysis together.
    DecodingError(String),

    /// Processing error during analysis
    ProcessingError(String),

    /// Numerical error (overflow, underflow, etc.)
    NumericalError(String),
}

impl fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnalysisError::InvalidInput(msg) => write!(f, "Invalid input: {}", msg),
            AnalysisError::DecodingError(msg) => write!(f, "Decoding error: {}", msg),
            AnalysisError::ProcessingError(msg) => write!(f, "Processing error: {}", msg),
            AnalysisError::NumericalError(msg) => write!(f, "Numerical error: {}", msg),
        }
    }
}

impl std::error::Error for AnalysisError {}

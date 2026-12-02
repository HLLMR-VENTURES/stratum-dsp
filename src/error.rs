//! Error types for the audio analysis engine

use std::fmt;

/// Errors that can occur during audio analysis
///
/// Later releases may add variants. Keep a wildcard arm (`_ =>`) when matching. (It will be
/// `#[non_exhaustive]` from 2.0; adding that attribute now would itself be a breaking change.)
#[derive(Debug, Clone)]
pub enum AnalysisError {
    /// Invalid input parameters
    InvalidInput(String),

    /// Audio decoding error. The library does not decode audio and does not return this
    /// variant; it is available to callers that wrap decoding and analysis together.
    DecodingError(String),

    /// Processing error during analysis
    ProcessingError(String),

    /// Feature not implemented. Returned by the placeholder functions in the `ml` module.
    NotImplemented(String),

    /// Numerical error (overflow, underflow, etc.)
    NumericalError(String),
}

impl fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnalysisError::InvalidInput(msg) => write!(f, "Invalid input: {}", msg),
            AnalysisError::DecodingError(msg) => write!(f, "Decoding error: {}", msg),
            AnalysisError::ProcessingError(msg) => write!(f, "Processing error: {}", msg),
            AnalysisError::NotImplemented(msg) => write!(f, "Not implemented: {}", msg),
            AnalysisError::NumericalError(msg) => write!(f, "Numerical error: {}", msg),
        }
    }
}

impl std::error::Error for AnalysisError {}

//! Audio normalization utilities
//!
//! Supports multiple normalization methods:
//! - Peak normalization (fast)
//! - RMS normalization
//! - Loudness normalization: integrated loudness in LUFS per ITU-R BS.1770-5
//!
//! # Example
//!
//! ```no_run
//! # #[cfg(feature = "unstable")] {
//! use stratum_dsp::preprocessing::normalization::{
//!     normalize, NormalizationConfig, NormalizationMethod
//! };
//!
//! let mut samples = vec![0.5f32; 44100];
//! let config = NormalizationConfig {
//!     method: NormalizationMethod::Peak,
//!     target_loudness_lufs: -14.0,
//!     max_headroom_db: 1.0,
//! };
//!
//! let metadata = normalize(&mut samples, config, 44100.0)?;
//! # }
//! # Ok::<(), stratum_dsp::AnalysisError>(())
//! ```

use crate::error::AnalysisError;

/// Normalization method
///
/// Later releases may add methods, so matching needs a wildcard arm (`_ =>`):
///
/// ```compile_fail,E0004
/// use stratum_dsp::NormalizationMethod;
///
/// fn name(method: NormalizationMethod) -> &'static str {
///     match method {
///         NormalizationMethod::Peak => "peak",
///         NormalizationMethod::RMS => "rms",
///         NormalizationMethod::Loudness => "loudness",
///     }
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NormalizationMethod {
    /// Simple peak normalization (fast, scales to max peak)
    Peak,
    /// RMS-based normalization (scales to target RMS level)
    RMS,
    /// Loudness normalization to `target_loudness_lufs`, measured as integrated loudness per
    /// ITU-R BS.1770-5 (K-weighting, 400 ms gating blocks, -70 LUFS absolute and -10 LU
    /// relative gates). The samples are measured as one channel. Audio shorter than 400 ms or
    /// quieter than -70 LUFS falls back to peak normalization. Needs a sample rate above
    /// about 3.4 kHz. Before 1.4.1 this used a 1.68 kHz high-pass instead of K-weighting and
    /// did not measure LUFS.
    Loudness,
}

/// Normalization configuration
#[derive(Debug, Clone)]
pub struct NormalizationConfig {
    /// Target loudness in LUFS (default: -14.0, YouTube standard)
    pub target_loudness_lufs: f32,

    /// Maximum headroom in dB (default: 1.0)
    pub max_headroom_db: f32,

    /// Normalization method
    pub method: NormalizationMethod,
}

impl Default for NormalizationConfig {
    fn default() -> Self {
        Self {
            target_loudness_lufs: -14.0,
            max_headroom_db: 1.0,
            method: NormalizationMethod::Peak,
        }
    }
}

/// Loudness metadata returned from normalization
#[derive(Debug, Clone)]
pub struct LoudnessMetadata {
    /// Measured loudness in LUFS (before normalization)
    pub measured_lufs: Option<f32>,
    /// Peak level in dB (before normalization)
    pub peak_db: f32,
    /// RMS level in dB (before normalization)
    pub rms_db: f32,
    /// Gain applied in dB
    pub gain_db: f32,
}

impl Default for LoudnessMetadata {
    fn default() -> Self {
        Self {
            measured_lufs: None,
            peak_db: f32::NEG_INFINITY,
            rms_db: f32::NEG_INFINITY,
            gain_db: 0.0,
        }
    }
}

/// Numerical stability epsilon for divisions
const EPSILON: f32 = 1e-10;

/// ITU-R BS.1770-5 K-weighting and gated integrated loudness.
///
/// Implements Recommendation ITU-R BS.1770-5 (11/2023), section 2 and equations (1)–(7):
///
/// 1. K-weighting: stage 1 high shelf (head model) then stage 2 high-pass ("RLB"). BS.1770
///    gives the coefficients at 48 kHz (Tables 1 and 2) and asks other sample rates to
///    reproduce the same response. Both stages are derived here from their analog
///    prototypes with the bilinear transform, so the 48 kHz case reproduces Tables 1 and 2
///    (checked by a test).
/// 2. Mean square in 400 ms gating blocks with 75 % overlap; incomplete blocks at the end are
///    not used.
/// 3. Block loudness `-0.691 + 10·log10(Σ Gᵢ·zᵢ)`, with `Gᵢ = 1.0` for every channel given
///    (left, right and centre all weigh 1.0 in BS.1770 Table 3).
/// 4. Absolute gate at -70 LKFS, then a relative gate 10 LU below the loudness of the blocks
///    that passed the absolute gate.
///
/// Tested against the EBU Tech 3341 v4.0 (2023) minimum-requirement signals 1–5 and the
/// BS.1770 statement that a 0 dBFS 997 Hz sine in one front channel reads -3.01 LKFS.
mod bs1770 {
    /// Absolute gating threshold (LKFS).
    const ABSOLUTE_GATE_LKFS: f64 = -70.0;
    /// Relative gating threshold below the absolute-gated loudness (LU).
    const RELATIVE_GATE_LU: f64 = -10.0;
    /// Gating block duration (seconds).
    const BLOCK_SECONDS: f64 = 0.4;

    // Analog prototype parameters of the two K-weighting stages, as used by libebur128 and
    // pyloudnorm. At 48 kHz they reproduce BS.1770-5 Tables 1 and 2 (see the
    // `k_weighting_matches_bs1770_tables_at_48khz` test).
    const SHELF_F0_HZ: f64 = 1681.974450955533;
    const SHELF_GAIN_DB: f64 = 3.999843853973347;
    const SHELF_Q: f64 = 0.7071752369554196;
    const SHELF_VB_EXPONENT: f64 = 0.4996667741545416;
    const HIGHPASS_F0_HZ: f64 = 38.13547087602444;
    const HIGHPASS_Q: f64 = 0.5003270373238773;

    /// The shelf stage can only be built when its corner frequency is below Nyquist.
    pub(super) const MIN_SAMPLE_RATE_HZ: f64 = 2.0 * SHELF_F0_HZ;

    /// Biquad coefficients `[b0, b1, b2, a1, a2]` (a0 = 1).
    pub(super) type Coefficients = [f64; 5];

    /// Stage 1 (high shelf) and stage 2 (high-pass) coefficients at `sample_rate`.
    pub(super) fn k_weighting(sample_rate: f64) -> (Coefficients, Coefficients) {
        let k = (std::f64::consts::PI * SHELF_F0_HZ / sample_rate).tan();
        let vh = 10f64.powf(SHELF_GAIN_DB / 20.0);
        let vb = vh.powf(SHELF_VB_EXPONENT);
        let a0 = 1.0 + k / SHELF_Q + k * k;
        let shelf = [
            (vh + vb * k / SHELF_Q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / SHELF_Q + k * k) / a0,
            2.0 * (k * k - 1.0) / a0,
            (1.0 - k / SHELF_Q + k * k) / a0,
        ];

        let k = (std::f64::consts::PI * HIGHPASS_F0_HZ / sample_rate).tan();
        let a0 = 1.0 + k / HIGHPASS_Q + k * k;
        let highpass = [
            1.0,
            -2.0,
            1.0,
            2.0 * (k * k - 1.0) / a0,
            (1.0 - k / HIGHPASS_Q + k * k) / a0,
        ];
        (shelf, highpass)
    }

    /// K-weight one channel (both stages, transposed direct form II, f64 state).
    fn k_weight(samples: &[f32], sample_rate: f64) -> Vec<f64> {
        let (s1, s2) = k_weighting(sample_rate);
        let mut out = Vec::with_capacity(samples.len());
        let (mut z1a, mut z2a, mut z1b, mut z2b) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for &x in samples {
            let x = x as f64;
            let y = s1[0] * x + z1a;
            z1a = s1[1] * x - s1[3] * y + z2a;
            z2a = s1[2] * x - s1[4] * y;
            let w = s2[0] * y + z1b;
            z1b = s2[1] * y - s2[3] * w + z2b;
            z2b = s2[2] * y - s2[4] * w;
            out.push(w);
        }
        out
    }

    fn lkfs(power: f64) -> f64 {
        -0.691 + 10.0 * power.log10()
    }

    /// Gated integrated loudness (LKFS, the same scale as LUFS) of equally long channels,
    /// each weighted 1.0.
    ///
    /// `None` when there is no complete 400 ms block or no block passes the absolute gate.
    /// The caller checks that `sample_rate` is above [`MIN_SAMPLE_RATE_HZ`].
    pub(super) fn integrated_loudness(channels: &[&[f32]], sample_rate: f64) -> Option<f64> {
        let len = channels.iter().map(|c| c.len()).min()?;
        let block = (BLOCK_SECONDS * sample_rate).round() as usize;
        if block == 0 || len < block {
            return None;
        }
        // Prefix sums of the K-weighted squares give each block's mean square in O(1).
        let prefix: Vec<Vec<f64>> = channels
            .iter()
            .map(|ch| {
                let mut acc = 0.0f64;
                let mut p = Vec::with_capacity(len + 1);
                p.push(0.0);
                for y in k_weight(&ch[..len], sample_rate) {
                    acc += y * y;
                    p.push(acc);
                }
                p
            })
            .collect();

        // Block j starts at j·Tg/4 (75 % overlap), to the nearest sample.
        let mut powers = Vec::new();
        for j in 0usize.. {
            let start = (j as f64 * block as f64 / 4.0).round() as usize;
            let end = start + block;
            if end > len {
                break;
            }
            let z: f64 = prefix
                .iter()
                .map(|p| (p[end] - p[start]) / block as f64)
                .sum();
            powers.push(z);
        }

        let above_absolute: Vec<f64> = powers
            .into_iter()
            .filter(|&z| z > 0.0 && lkfs(z) > ABSOLUTE_GATE_LKFS)
            .collect();
        if above_absolute.is_empty() {
            return None;
        }
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let relative_gate = lkfs(mean(&above_absolute)) + RELATIVE_GATE_LU;
        let gated: Vec<f64> = above_absolute
            .into_iter()
            .filter(|&z| lkfs(z) > relative_gate)
            .collect();
        // Never empty: the loudest block is at least the mean, which is 10 LU above the gate.
        Some(lkfs(mean(&gated)))
    }
}

/// Integrated loudness (LUFS) of a single channel, measured per ITU-R BS.1770-5.
///
/// The samples are one channel with weight 1.0. A mono signal played on both stereo channels
/// reads 3.01 LU louder than this value.
///
/// Returns `Ok(None)` when the audio is shorter than one 400 ms gating block or every block
/// is below the -70 LUFS absolute gate.
fn calculate_lufs(samples: &[f32], sample_rate: f32) -> Result<Option<f32>, AnalysisError> {
    if samples.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "Empty audio samples".to_string(),
        ));
    }
    let sample_rate = sample_rate as f64;
    if !(sample_rate.is_finite() && sample_rate > bs1770::MIN_SAMPLE_RATE_HZ) {
        return Err(AnalysisError::InvalidInput(format!(
            "Loudness measurement needs a sample rate above {:.0} Hz, got {}",
            bs1770::MIN_SAMPLE_RATE_HZ,
            sample_rate
        )));
    }
    Ok(bs1770::integrated_loudness(&[samples], sample_rate).map(|l| l as f32))
}

/// Normalize audio samples using peak normalization
fn normalize_peak(
    samples: &mut [f32],
    max_headroom_db: f32,
) -> Result<LoudnessMetadata, AnalysisError> {
    if samples.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "Empty audio samples".to_string(),
        ));
    }

    // Find peak value
    let peak = samples.iter().map(|&x| x.abs()).fold(0.0f32, f32::max);

    if peak <= EPSILON {
        log::warn!("Audio is silent or extremely quiet, cannot normalize");
        return Ok(LoudnessMetadata {
            measured_lufs: None,
            peak_db: f32::NEG_INFINITY,
            rms_db: f32::NEG_INFINITY,
            gain_db: 0.0,
        });
    }

    // Calculate peak in dB
    let peak_db = 20.0 * peak.log10();

    // Calculate target peak (leave headroom)
    // max_headroom_db is the headroom below 0 dB, so target is 0 dB - headroom
    let target_peak_linear = 10.0_f32.powf((0.0 - max_headroom_db) / 20.0);
    let gain_linear = target_peak_linear / peak;
    let gain_db = 20.0 * gain_linear.log10();

    // Ensure we don't exceed 1.0
    let gain_linear = gain_linear.min(1.0 / peak);

    // Apply gain
    for sample in samples.iter_mut() {
        *sample *= gain_linear;
    }

    // Calculate RMS for metadata
    let rms = (samples.iter().map(|&x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
    let rms_db = if rms > EPSILON {
        20.0 * rms.log10()
    } else {
        f32::NEG_INFINITY
    };

    log::debug!(
        "Peak normalization: peak={:.2} dB, gain={:.2} dB",
        peak_db,
        gain_db
    );

    Ok(LoudnessMetadata {
        measured_lufs: None,
        peak_db,
        rms_db,
        gain_db,
    })
}

/// Normalize audio samples using RMS normalization
fn normalize_rms(
    samples: &mut [f32],
    target_rms_db: f32,
    max_headroom_db: f32,
) -> Result<LoudnessMetadata, AnalysisError> {
    if samples.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "Empty audio samples".to_string(),
        ));
    }

    // Calculate current RMS
    let rms_sq = samples.iter().map(|&x| x * x).sum::<f32>() / samples.len() as f32;
    let rms = rms_sq.sqrt();

    if rms <= EPSILON {
        log::warn!("Audio is silent or extremely quiet, cannot normalize");
        return Ok(LoudnessMetadata {
            measured_lufs: None,
            peak_db: f32::NEG_INFINITY,
            rms_db: f32::NEG_INFINITY,
            gain_db: 0.0,
        });
    }

    let rms_db = 20.0 * rms.log10();

    // Find peak to check headroom
    let peak = samples.iter().map(|&x| x.abs()).fold(0.0f32, f32::max);
    let peak_db = 20.0 * peak.log10();

    // Calculate target RMS
    let target_rms_linear = 10.0_f32.powf((target_rms_db - max_headroom_db) / 20.0);
    let gain_linear = target_rms_linear / rms;
    let gain_db = 20.0 * gain_linear.log10();

    // Check if gain would cause clipping. The limit keeps `max_headroom_db` below full scale,
    // as peak and loudness normalization do (1.3.0 review finding 15: it limited to 1.0).
    let new_peak = peak * gain_linear;
    let target_peak_linear = 10.0_f32.powf(-max_headroom_db / 20.0);
    if new_peak > target_peak_linear {
        log::warn!("RMS normalization would cause clipping, limiting gain");
        let max_gain_linear = target_peak_linear / peak;
        let max_gain_db = 20.0 * max_gain_linear.log10();

        // Apply limited gain
        for sample in samples.iter_mut() {
            *sample *= max_gain_linear;
        }

        return Ok(LoudnessMetadata {
            measured_lufs: None,
            peak_db,
            rms_db,
            gain_db: max_gain_db,
        });
    }

    // Apply gain
    for sample in samples.iter_mut() {
        *sample *= gain_linear;
    }

    log::debug!(
        "RMS normalization: rms={:.2} dB, gain={:.2} dB",
        rms_db,
        gain_db
    );

    Ok(LoudnessMetadata {
        measured_lufs: None,
        peak_db,
        rms_db,
        gain_db,
    })
}

/// Normalize audio samples using integrated loudness (ITU-R BS.1770-5)
fn normalize_lufs(
    samples: &mut [f32],
    target_lufs: f32,
    max_headroom_db: f32,
    sample_rate: f32,
) -> Result<LoudnessMetadata, AnalysisError> {
    if samples.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "Empty audio samples".to_string(),
        ));
    }

    // Calculate current LUFS
    let Some(measured_lufs) = calculate_lufs(samples, sample_rate)? else {
        log::warn!(
            "Audio is too short (< 400 ms) or too quiet (< -70 LUFS) for a loudness \
             measurement, using peak normalization fallback"
        );
        return normalize_peak(samples, max_headroom_db);
    };

    // Calculate gain needed to reach target LUFS
    let lufs_diff = target_lufs - measured_lufs;
    let gain_db = lufs_diff;
    let gain_linear = 10.0_f32.powf(gain_db / 20.0);

    // Check peak to ensure we don't clip
    let peak = samples.iter().map(|&x| x.abs()).fold(0.0f32, f32::max);
    let peak_db = 20.0 * peak.log10();

    let new_peak = peak * gain_linear;
    let target_peak_linear = 10.0_f32.powf((0.0 - max_headroom_db) / 20.0);
    if new_peak > target_peak_linear {
        log::warn!("LUFS normalization would cause clipping, limiting gain to preserve headroom");
        let max_gain_linear = target_peak_linear / peak;
        let max_gain_db = 20.0 * max_gain_linear.log10();

        // Apply limited gain
        for sample in samples.iter_mut() {
            *sample *= max_gain_linear;
        }

        // Calculate RMS for metadata
        let rms = (samples.iter().map(|&x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
        let rms_db = if rms > EPSILON {
            20.0 * rms.log10()
        } else {
            f32::NEG_INFINITY
        };

        return Ok(LoudnessMetadata {
            measured_lufs: Some(measured_lufs),
            peak_db,
            rms_db,
            gain_db: max_gain_db,
        });
    }

    // Apply gain
    for sample in samples.iter_mut() {
        *sample *= gain_linear;
    }

    // Calculate RMS for metadata
    let rms = (samples.iter().map(|&x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
    let rms_db = if rms > EPSILON {
        20.0 * rms.log10()
    } else {
        f32::NEG_INFINITY
    };

    log::debug!(
        "LUFS normalization: measured={:.2} LUFS, target={:.2} LUFS, gain={:.2} dB",
        measured_lufs,
        target_lufs,
        gain_db
    );

    Ok(LoudnessMetadata {
        measured_lufs: Some(measured_lufs),
        peak_db,
        rms_db,
        gain_db,
    })
}

/// Normalize audio samples
///
/// # Arguments
///
/// * `samples` - Audio samples to normalize (modified in-place)
/// * `config` - Normalization configuration
/// * `sample_rate` - Sample rate in Hz (required for LUFS method)
///
/// # Returns
///
/// `LoudnessMetadata` containing loudness information and applied gain
///
/// # Errors
///
/// Returns `AnalysisError` if normalization fails (empty samples, invalid config, etc.)
///
/// # Example
///
/// ```no_run
/// # #[cfg(feature = "unstable")] {
/// use stratum_dsp::preprocessing::normalization::{
///     normalize, NormalizationConfig, NormalizationMethod
/// };
///
/// let mut samples = vec![0.5f32; 44100];
/// let config = NormalizationConfig {
///     method: NormalizationMethod::Peak,
///     target_loudness_lufs: -14.0,
///     max_headroom_db: 1.0,
/// };
///
/// let metadata = normalize(&mut samples, config, 44100.0)?;
/// println!("Applied gain: {:.2} dB", metadata.gain_db);
/// # }
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
pub fn normalize(
    samples: &mut [f32],
    config: NormalizationConfig,
    sample_rate: f32,
) -> Result<LoudnessMetadata, AnalysisError> {
    log::debug!(
        "Normalizing {} samples using {:?} at {} Hz",
        samples.len(),
        config.method,
        sample_rate
    );

    // 1.3.0 review finding 15: one NaN made every output sample NaN.
    if let Some(idx) = samples.iter().position(|s| !s.is_finite()) {
        return Err(AnalysisError::InvalidInput(format!(
            "Non-finite sample (NaN or infinity) at index {idx}"
        )));
    }

    match config.method {
        NormalizationMethod::Peak => normalize_peak(samples, config.max_headroom_db),
        NormalizationMethod::RMS => {
            // Convert target LUFS to approximate RMS dB
            // This is a rough approximation: LUFS ≈ RMS - 3 dB for typical music
            let target_rms_db = config.target_loudness_lufs + 3.0;
            normalize_rms(samples, target_rms_db, config.max_headroom_db)
        }
        NormalizationMethod::Loudness => normalize_lufs(
            samples,
            config.target_loudness_lufs,
            config.max_headroom_db,
            sample_rate,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 1.3.0 review finding 15: NaN samples passed and turned every sample into NaN.
    #[test]
    fn test_non_finite_samples_are_rejected() {
        for method in [
            NormalizationMethod::Peak,
            NormalizationMethod::RMS,
            NormalizationMethod::Loudness,
        ] {
            let mut x = vec![0.5, f32::NAN, 0.5];
            let cfg = NormalizationConfig {
                method,
                ..NormalizationConfig::default()
            };
            assert!(normalize(&mut x, cfg, 44100.0).is_err(), "{method:?}");
        }
    }

    // 1.3.0 review finding 15: RMS limiting ignored `max_headroom_db` and peaked at 1.0.
    #[test]
    fn test_rms_limiting_keeps_headroom() {
        let mut x = vec![0.0f32; 100];
        x[50] = 0.1;
        let cfg = NormalizationConfig {
            method: NormalizationMethod::RMS,
            target_loudness_lufs: -14.0,
            max_headroom_db: 1.0,
        };
        normalize(&mut x, cfg, 44100.0).unwrap();
        let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak <= 10f32.powf(-1.0 / 20.0) + 1e-6, "peak {peak}");
    }

    /// Generate a test signal: sine wave at 440 Hz
    fn generate_test_signal(length: usize, amplitude: f32, sample_rate: f32) -> Vec<f32> {
        let freq = 440.0;
        (0..length)
            .map(|i| {
                let t = i as f32 / sample_rate;
                amplitude * (2.0 * std::f32::consts::PI * freq * t).sin()
            })
            .collect()
    }

    #[test]
    fn test_peak_normalization() {
        let mut samples = generate_test_signal(44100, 0.5, 44100.0);

        let config = NormalizationConfig {
            method: NormalizationMethod::Peak,
            target_loudness_lufs: -14.0,
            max_headroom_db: 1.0,
        };

        let _metadata = normalize(&mut samples, config, 44100.0).unwrap();

        // Check that peak is approximately at target (with headroom)
        let new_peak = samples.iter().map(|&x| x.abs()).fold(0.0f32, f32::max);
        let target_peak = 10.0_f32.powf((0.0 - 1.0) / 20.0); // 1 dB headroom from 0 dB

        assert!(
            (new_peak - target_peak).abs() < 0.01,
            "Peak normalization failed: expected ~{:.3}, got {:.3}",
            target_peak,
            new_peak
        );
        assert!(
            new_peak <= 1.0,
            "Peak normalization caused clipping: peak = {:.3}",
            new_peak
        );
    }

    #[test]
    fn test_rms_normalization() {
        let mut samples = generate_test_signal(44100, 0.3, 44100.0);

        let config = NormalizationConfig {
            method: NormalizationMethod::RMS,
            target_loudness_lufs: -14.0,
            max_headroom_db: 1.0,
        };

        let _metadata = normalize(&mut samples, config, 44100.0).unwrap();

        // Check that RMS is approximately at target
        let rms = (samples.iter().map(|&x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
        let target_rms_db = -14.0 + 3.0; // Approximate conversion
        let target_rms = 10.0_f32.powf((target_rms_db - 1.0) / 20.0); // With headroom

        assert!(
            (rms - target_rms).abs() < 0.1,
            "RMS normalization failed: expected ~{:.3}, got {:.3}",
            target_rms,
            rms
        );

        // Check no clipping
        let peak = samples.iter().map(|&x| x.abs()).fold(0.0f32, f32::max);
        assert!(peak <= 1.0, "RMS normalization caused clipping");
    }

    #[test]
    fn test_lufs_calculation() {
        // 2 s of a 440 Hz sine at peak 0.8 (-1.94 dBFS), one channel: about -5 LUFS.
        let samples = generate_test_signal(48000 * 2, 0.8, 48000.0);
        let lufs = calculate_lufs(&samples, 48000.0).unwrap().unwrap();
        assert!((-6.0..-4.0).contains(&lufs), "{lufs:.2} LUFS");
    }

    #[test]
    fn test_lufs_normalization() {
        // Generate test signal
        let mut samples = generate_test_signal(48000 * 2, 0.5, 48000.0); // 2 seconds

        let config = NormalizationConfig {
            method: NormalizationMethod::Loudness,
            target_loudness_lufs: -14.0,
            max_headroom_db: 1.0,
        };

        let metadata = normalize(&mut samples, config, 48000.0).unwrap();

        // Verify metadata
        assert!(
            metadata.measured_lufs.is_some(),
            "LUFS normalization should return measured LUFS"
        );
        assert!(metadata.gain_db != 0.0, "Gain should be applied");

        // Verify no clipping
        let peak = samples.iter().map(|&x| x.abs()).fold(0.0f32, f32::max);
        assert!(
            peak <= 1.0,
            "LUFS normalization caused clipping: peak = {:.3}",
            peak
        );
    }

    #[test]
    fn test_silent_audio() {
        let mut samples = vec![0.0f32; 44100];

        let config = NormalizationConfig {
            method: NormalizationMethod::Peak,
            target_loudness_lufs: -14.0,
            max_headroom_db: 1.0,
        };

        // Should handle silently without error
        let metadata = normalize(&mut samples, config, 44100.0).unwrap();
        assert_eq!(metadata.gain_db, 0.0, "Silent audio should not apply gain");
        assert_eq!(metadata.peak_db, f32::NEG_INFINITY);
    }

    #[test]
    fn test_ultra_quiet_audio() {
        // Very quiet signal (near silence)
        let mut samples = generate_test_signal(44100, 1e-6, 44100.0);

        let config = NormalizationConfig {
            method: NormalizationMethod::Peak,
            target_loudness_lufs: -14.0,
            max_headroom_db: 1.0,
        };

        // Should handle gracefully
        let _metadata = normalize(&mut samples, config, 44100.0).unwrap();
        // May or may not apply gain depending on epsilon threshold
    }

    #[test]
    fn test_empty_samples() {
        let mut samples = vec![];

        let config = NormalizationConfig::default();

        let result = normalize(&mut samples, config, 44100.0);
        assert!(result.is_err(), "Empty samples should return error");
    }

    // ---- ITU-R BS.1770-5 / EBU Tech 3341 conformance (1.3.0 review finding 4) ----

    /// Sine at `freq_hz` with peak level `dbfs`, continuing the phase across segments.
    fn tone_segments(segments: &[(f64, f64)], freq_hz: f64, sample_rate: f64) -> Vec<f32> {
        let mut out = Vec::new();
        for &(seconds, dbfs) in segments {
            let amp = 10f64.powf(dbfs / 20.0);
            let n = (seconds * sample_rate).round() as usize;
            for _ in 0..n {
                let t = out.len() as f64 / sample_rate;
                out.push((amp * (2.0 * std::f64::consts::PI * freq_hz * t).sin()) as f32);
            }
        }
        out
    }

    fn stereo_loudness(segments: &[(f64, f64)], sample_rate: f64) -> f64 {
        // Tech 3341: the same signal in phase on both channels.
        let x = tone_segments(segments, 1000.0, sample_rate);
        bs1770::integrated_loudness(&[&x, &x], sample_rate).unwrap()
    }

    #[test]
    fn k_weighting_matches_bs1770_tables_at_48khz() {
        let (s1, s2) = bs1770::k_weighting(48_000.0);
        // BS.1770-5 Table 1 (stage 1) and Table 2 (stage 2), as [b0, b1, b2, a1, a2].
        let table1 = [
            1.53512485958697,
            -2.69169618940638,
            1.19839281085285,
            -1.69065929318241,
            0.73248077421585,
        ];
        let table2 = [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621];
        for (got, want) in s1.iter().zip(table1).chain(s2.iter().zip(table2)) {
            assert!((got - want).abs() < 1e-8, "got {got}, table {want}");
        }
    }

    #[test]
    fn ebu_tech_3341_minimum_requirement_signals_1_to_5() {
        // EBU Tech 3341 v4.0 (2023) Table 1: stereo 1 kHz tones; expected I ±0.1 LUFS.
        // (case, [(seconds, dBFS)], expected LUFS)
        type Case = (&'static str, Vec<(f64, f64)>, f64);
        let cases: [Case; 5] = [
            ("1", vec![(20.0, -23.0)], -23.0),
            ("2", vec![(20.0, -33.0)], -33.0),
            (
                "3",
                vec![(10.0, -36.0), (60.0, -23.0), (10.0, -36.0)],
                -23.0,
            ),
            (
                "4",
                vec![
                    (10.0, -72.0),
                    (10.0, -36.0),
                    (60.0, -23.0),
                    (10.0, -36.0),
                    (10.0, -72.0),
                ],
                -23.0,
            ),
            (
                "5",
                vec![(20.0, -26.0), (20.1, -20.0), (20.0, -26.0)],
                -23.0,
            ),
        ];
        for sample_rate in [48_000.0, 44_100.0] {
            for (name, segments, expected) in &cases {
                let got = stereo_loudness(segments, sample_rate);
                assert!(
                    (got - expected).abs() <= 0.1,
                    "Tech 3341 case {name} at {sample_rate} Hz: {got:.3} LUFS, expected {expected}"
                );
            }
        }
    }

    #[test]
    fn full_scale_997_hz_in_one_channel_reads_minus_3_01_lkfs() {
        // BS.1770-5: "If a 0 dB FS, 1 kHz (997 Hz to be exact) sine wave is applied to the
        // left, centre, or right channel input, the indicated loudness will equal -3.01 LKFS."
        for sample_rate in [48_000.0f32, 44_100.0, 96_000.0] {
            let x = tone_segments(&[(5.0, 0.0)], 997.0, sample_rate as f64);
            let got = calculate_lufs(&x, sample_rate).unwrap().unwrap();
            assert!((got + 3.01).abs() < 0.02, "{sample_rate} Hz: {got:.3} LKFS");
        }
    }

    #[test]
    fn bass_tone_is_measured_not_treated_as_silent() {
        // 1.3.0 review finding 4: a 100 Hz sine at peak 0.1 read as silent (`None`). At
        // 100 Hz the high-pass stage is about 1.2 dB down and the shelf adds nothing, while
        // at 997 Hz the shelf adds 0.69 dB; so this reads about 1.9 dB below a 997 Hz tone at
        // the same level (-23.01 LUFS): about -24.9 LUFS.
        let x = tone_segments(&[(10.0, -20.0)], 100.0, 48_000.0);
        let got = calculate_lufs(&x, 48_000.0).unwrap().unwrap();
        assert!((-25.2..-24.6).contains(&got), "{got:.2} LUFS");
    }

    #[test]
    fn loudness_needs_one_full_block_and_a_usable_sample_rate() {
        // Shorter than one 400 ms block: no measurement, normalization falls back to peak.
        let short = tone_segments(&[(0.3, -20.0)], 1000.0, 48_000.0);
        assert_eq!(calculate_lufs(&short, 48_000.0).unwrap(), None);
        // All blocks below the -70 LUFS absolute gate.
        let quiet = tone_segments(&[(2.0, -80.0)], 1000.0, 48_000.0);
        assert_eq!(calculate_lufs(&quiet, 48_000.0).unwrap(), None);
        // The shelf stage cannot be built below about 3.4 kHz.
        assert!(calculate_lufs(&short, 3_000.0).is_err());
        assert!(calculate_lufs(&short, f32::NAN).is_err());
    }
}

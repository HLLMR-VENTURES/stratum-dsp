//! Tempogram-based BPM detection (main entry point)
//!
//! Combines FFT and autocorrelation tempogram methods for maximum accuracy.
//! Compares both methods and selects the best estimate or uses ensemble approach.
//!
//! # Reference
//!
//! Grosche, P., Müller, M., & Serrà, J. (2012). Robust Local Features for Remote Folk Music Identification.
//! *IEEE Transactions on Audio, Speech, and Language Processing*.
//!
//! # Algorithm
//!
//! 1. Extract novelty curve from magnitude spectrogram
//! 2. Compute FFT tempogram (frequency-domain analysis)
//! 3. Compute autocorrelation tempogram (direct hypothesis testing)
//! 4. Compare results and select best estimate or use ensemble
//!
//! # Example
//!
//! ```no_run
//! # #[cfg(feature = "unstable")] {
//! use stratum_dsp::features::period::tempogram::estimate_bpm_tempogram;
//!
//! let magnitude_spec_frames = vec![vec![0.0f32; 1024]; 100];
//! let result = estimate_bpm_tempogram(&magnitude_spec_frames, 44100, 512, 40.0, 240.0, 0.5)?;
//! println!("BPM: {:.2} (confidence: {:.3})", result.bpm, result.confidence);
//! # }
//! # Ok::<(), stratum_dsp::AnalysisError>(())
//! ```

use super::novelty::{
    combined_novelty, combined_novelty_with_params, energy_flux_novelty, energy_flux_novelty_band,
    hfc_novelty, hfc_novelty_band, mel_superflux_novelty, superflux_novelty,
    superflux_novelty_band,
};
use super::tempogram_autocorr::{autocorrelation_tempogram, find_best_bpm_autocorr};
use super::tempogram_fft::{fft_tempogram, find_best_bpm_fft};
use super::BpmEstimate;
use crate::error::AnalysisError;

/// A best candidate scoring at or below this means no candidate has any support: the
/// tempogram estimators return an error instead of a tempo. Scores are normalized to about
/// 0–1, so any real peak is far above it.
const MIN_CANDIDATE_SCORE: f32 = 1e-6;

/// Minimum periodicity of the novelty curve for a tempo. Below it there is no tempo.
///
/// The measure: for a stretch of the curve, its best autocorrelation (the mean product of the
/// curve with itself one beat later) over every whole-frame lag in the BPM range, as a
/// fraction of the stretch's mean square (its value at lag 0); the curve's periodicity is the
/// best stretch. A stretch is four beats at `min_bpm` (or the whole curve when shorter), and
/// stretches overlap by half. Every lag is checked, not only the BPM grid's, so a coarse
/// `bpm_resolution` cannot step over the beat; and a tempo exists if some stretch of the
/// track repeats, so one loud transient cannot hide a steady pulse elsewhere (Codex review
/// 2026-12-03, findings 1 and 2).
///
/// Candidate scores are relative to the strongest candidate, so they can't tell a weak peak
/// from no peak: a steady tone, whose novelty is only its start and its end, scored 40 BPM
/// (the range floor) until 2.2.0; it scores 0.0013. A curve with any repeating onsets scores
/// far higher; in the fixtures and synthetic tests (clicks at 40–174 BPM, clicks 28 dB under a
/// tone, music, noise) the lowest was 0.64. For a non-negative stretch the best lag is at
/// least about the average over the lags, close to `mean² / mean square`, so a value below
/// 0.02 needs every stretch to have nearly all its novelty in isolated events with no two of
/// them one beat apart.
const MIN_PERIODICITY: f32 = 0.02;

/// The beat lags in frames for the BPM range, shortest (at `max_bpm`) to longest (at
/// `min_bpm`), converted as `autocorrelation_tempogram` converts its candidates. At least 1:
/// lag 0 is the curve's energy, not a beat.
fn beat_lag_range(sample_rate: u32, hop_size: u32, min_bpm: f32, max_bpm: f32) -> (usize, usize) {
    let frame_rate = sample_rate as f32 / hop_size as f32;
    let lag = |bpm: f32| (frame_rate / (bpm / 60.0)) as usize;
    (lag(max_bpm).max(1), lag(min_bpm))
}

/// The novelty curve's periodicity (see [`MIN_PERIODICITY`]): the best, over overlapping
/// windows of the curve, of [`window_periodicity`]. A window is four of the longest beat lags
/// (four beats at `min_bpm`), or the whole curve when that is shorter, and windows start every
/// half window; the last one ends at the curve's end.
fn periodicity(novelty: &[f32], lags: (usize, usize)) -> f32 {
    let n = novelty.len();
    if n == 0 {
        return 0.0;
    }
    let window = lags.1.saturating_mul(4).clamp(1, n);
    let hop = (window / 2).max(1);
    let mut best = 0.0f32;
    let mut start = 0;
    loop {
        let end = start + window;
        best = best.max(window_periodicity(&novelty[start..end], lags));
        if end == n {
            return best;
        }
        start = (start + hop).min(n - window);
    }
}

/// The best autocorrelation of `x` over every lag in `lags` (inclusive), as a fraction of its
/// mean square (its autocorrelation at lag 0); 0.0 when `x` is all zeros. The autocorrelation
/// at a lag is the mean product of `x` with itself that many frames later, as in
/// `autocorrelation_tempogram`.
fn window_periodicity(x: &[f32], lags: (usize, usize)) -> f32 {
    let n = x.len();
    let mean_square = x.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / n.max(1) as f64;
    if mean_square <= 0.0 {
        return 0.0;
    }
    let (lag_min, lag_max) = lags;
    let mut best = 0.0f64;
    for lag in lag_min..=lag_max.min(n.saturating_sub(1)) {
        let sum: f64 = x
            .iter()
            .zip(&x[lag..])
            .map(|(&a, &b)| a as f64 * b as f64)
            .sum();
        best = best.max(sum / (n - lag) as f64);
    }
    (best / mean_square) as f32
}

fn no_tempo_error() -> AnalysisError {
    AnalysisError::ProcessingError(
        "No tempo: the novelty curve has no periodicity in the BPM range (input has no rhythm)"
            .to_string(),
    )
}

/// Configuration for band-limited novelty fusion inside the tempogram BPM estimator.
///
/// This targets the dominant remaining bottleneck we’ve observed empirically:
/// **candidate generation** (GT not present in top-N candidates), especially in the
/// 60–90 and 120–150 BPM ambiguity bands.
#[derive(Debug, Clone)]
pub struct TempogramBandFusionConfig {
    /// Enable multi-band novelty + tempogram fusion.
    pub enabled: bool,
    /// Upper cutoff for "low" band in Hz (inclusive-ish; converted to bins).
    pub low_max_hz: f32,
    /// Upper cutoff for "mid" band in Hz (high band starts at this).
    pub mid_max_hz: f32,
    /// Upper cutoff for "high" band in Hz. If <= 0, uses Nyquist.
    pub high_max_hz: f32,
    /// Weight for the full-band tempogram contribution when band-score fusion is enabled.
    pub w_full: f32,
    /// Weight for the low band contribution.
    pub w_low: f32,
    /// Weight for the mid band contribution.
    pub w_mid: f32,
    /// Weight for the high band contribution.
    pub w_high: f32,
    /// If true, bands contribute only to candidate seeding; scoring uses full-band only.
    pub seed_only: bool,
    /// Normalized support threshold for counting a band as supporting a candidate (0..1).
    pub support_threshold: f32,
    /// Consensus bonus applied when multiple bands support the same candidate.
    pub consensus_bonus: f32,
    /// Enable log-mel novelty tempogram as an additional candidate generator/support signal.
    pub enable_mel: bool,
    /// Mel band count used by log-mel novelty.
    pub mel_n_mels: usize,
    /// Minimum mel frequency (Hz).
    pub mel_fmin_hz: f32,
    /// Maximum mel frequency (Hz). If <= 0, uses Nyquist.
    pub mel_fmax_hz: f32,
    /// Max-filter neighborhood radius in mel bins (SuperFlux-style reference).
    pub mel_max_filter_bins: usize,
    /// Weight for mel variant when `seed_only=false` (scoring fusion). In seed-only mode, this
    /// is still used for logging/diagnostics, but scoring remains full-band-only.
    pub w_mel: f32,
    /// Novelty weights for combining {spectral, energy, HFC}.
    pub novelty_w_spectral: f32,
    /// Novelty weight for energy flux.
    pub novelty_w_energy: f32,
    /// Novelty weight for HFC.
    pub novelty_w_hfc: f32,
    /// Novelty conditioning windows.
    pub novelty_local_mean_window: usize,
    /// Novelty moving-average smoothing window (frames). Use 0/1 to disable.
    pub novelty_smooth_window: usize,
    /// Optional: emit debug prints (stderr) for this track ID when running multi-resolution fusion.
    pub debug_track_id: Option<u32>,
    /// Optional: ground-truth BPM for debug scoring prints.
    pub debug_gt_bpm: Option<f32>,
    /// Optional: how many top candidates per hop to print in debug output.
    pub debug_top_n: usize,
    /// SuperFlux max-filter neighborhood radius (bins).
    pub superflux_max_filter_bins: usize,
}

/// Debug view of scored tempogram BPM candidates (validation/tuning only).
#[derive(Debug, Clone)]
pub struct TempogramCandidateDebug {
    /// Candidate tempo in BPM.
    pub bpm: f32,
    /// Combined score used for ranking (blended FFT+autocorr, with mild priors).
    pub score: f32,
    /// FFT-method normalized support in [0, 1].
    pub fft_norm: f32,
    /// Autocorrelation-method normalized support in [0, 1].
    pub autocorr_norm: f32,
    /// True if this candidate is within 0.75 BPM of the tempo this estimator picked. The
    /// pipeline refines and octave-corrects that tempo afterwards, so the final BPM can differ.
    pub selected: bool,
}
/// Estimate BPM using tempogram approach (dual method: FFT + Autocorrelation)
///
/// This is the main entry point for tempogram-based BPM detection. It combines
/// both FFT and autocorrelation tempogram methods for maximum accuracy.
///
/// # Reference
///
/// Grosche, P., Müller, M., & Serrà, J. (2012). Robust Local Features for Remote Folk Music Identification.
/// *IEEE Transactions on Audio, Speech, and Language Processing*.
///
/// # Arguments
///
/// * `magnitude_spec_frames` - FFT magnitude spectrogram (n_frames × n_bins)
/// * `sample_rate` - Sample rate in Hz
/// * `hop_size` - Hop size used for STFT (samples per frame)
/// * `min_bpm` - Minimum BPM to consider (default: 40.0)
/// * `max_bpm` - Maximum BPM to consider (default: 240.0)
/// * `bpm_resolution` - BPM resolution for autocorrelation tempogram (default: 0.5)
///
/// # Returns
///
/// Best BPM estimate with confidence and method agreement
///
/// # Errors
///
/// Returns `AnalysisError` if:
/// - Spectrogram is empty
/// - Invalid parameters
/// - Tempogram computation fails
/// - No BPM candidate has any support (silence, DC): no tempo, rather than the lowest BPM in
///   range (since 1.4.1)
/// - The novelty curve has no periodicity in the BPM range (a steady tone: only its start and
///   its end are onsets): no tempo, rather than the lowest BPM in range (since 2.2.0)
///
/// # Strategy
///
/// 1. **Extract novelty curve**: Combine spectral flux, energy flux, and HFC
/// 2. **FFT tempogram**: Fast frequency-domain analysis (more consistent)
/// 3. **Autocorrelation tempogram**: Direct hypothesis testing (better resolution)
/// 4. **Selection logic**:
///    - If both agree (±2 BPM): Use average, boost confidence
///    - If FFT more confident: Use FFT (more consistent)
///    - If autocorr more confident: Use autocorr (better resolution)
///    - If disagree significantly: Flag for review, use ensemble
pub fn estimate_bpm_tempogram<S: AsRef<[f32]>>(
    magnitude_spec_frames: &[S],
    sample_rate: u32,
    hop_size: u32,
    min_bpm: f32,
    max_bpm: f32,
    bpm_resolution: f32,
) -> Result<BpmEstimate, AnalysisError> {
    estimate_tempogram(
        magnitude_spec_frames,
        sample_rate,
        hop_size,
        min_bpm,
        max_bpm,
        bpm_resolution,
        0,
        None,
    )?
    .map(|(est, _)| est)
    .ok_or_else(no_tempo_error)
}

/// Estimate BPM using tempogram approach with **band fusion** enabled.
pub fn estimate_bpm_tempogram_band_fusion<S: AsRef<[f32]>>(
    magnitude_spec_frames: &[S],
    sample_rate: u32,
    hop_size: u32,
    min_bpm: f32,
    max_bpm: f32,
    bpm_resolution: f32,
    band_cfg: TempogramBandFusionConfig,
) -> Result<BpmEstimate, AnalysisError> {
    estimate_tempogram(
        magnitude_spec_frames,
        sample_rate,
        hop_size,
        min_bpm,
        max_bpm,
        bpm_resolution,
        0,
        Some(band_cfg),
    )?
    .map(|(est, _)| est)
    .ok_or_else(no_tempo_error)
}

/// Estimate BPM using tempogram analysis and return top-N candidates for diagnostics.
pub fn estimate_bpm_tempogram_with_candidates<S: AsRef<[f32]>>(
    magnitude_spec_frames: &[S],
    sample_rate: u32,
    hop_size: u32,
    min_bpm: f32,
    max_bpm: f32,
    bpm_resolution: f32,
    top_n: usize,
) -> Result<(BpmEstimate, Vec<TempogramCandidateDebug>), AnalysisError> {
    estimate_tempogram(
        magnitude_spec_frames,
        sample_rate,
        hop_size,
        min_bpm,
        max_bpm,
        bpm_resolution,
        top_n,
        None,
    )?
    .ok_or_else(no_tempo_error)
}

/// Estimate BPM using tempogram analysis with optional **multi-band novelty fusion**.
#[allow(clippy::too_many_arguments)]
pub fn estimate_bpm_tempogram_with_candidates_band_fusion<S: AsRef<[f32]>>(
    magnitude_spec_frames: &[S],
    sample_rate: u32,
    hop_size: u32,
    min_bpm: f32,
    max_bpm: f32,
    bpm_resolution: f32,
    top_n: usize,
    band_cfg: TempogramBandFusionConfig,
) -> Result<(BpmEstimate, Vec<TempogramCandidateDebug>), AnalysisError> {
    estimate_tempogram(
        magnitude_spec_frames,
        sample_rate,
        hop_size,
        min_bpm,
        max_bpm,
        bpm_resolution,
        top_n,
        Some(band_cfg),
    )?
    .ok_or_else(no_tempo_error)
}

/// The tempogram estimate and its `top_n` best candidates (none for 0), with band fusion when
/// `band_cfg` is given. `Ok(None)` means the input has no rhythm ([`MIN_PERIODICITY`]): no
/// tempo, where the public functions return an error. The pipeline uses this so that it can
/// tell "no tempo" from a failure, which falls back to the legacy estimator.
#[allow(clippy::too_many_arguments)]
pub(crate) fn estimate_tempogram<S: AsRef<[f32]>>(
    magnitude_spec_frames: &[S],
    sample_rate: u32,
    hop_size: u32,
    min_bpm: f32,
    max_bpm: f32,
    bpm_resolution: f32,
    top_n: usize,
    band_cfg: Option<TempogramBandFusionConfig>,
) -> Result<Option<(BpmEstimate, Vec<TempogramCandidateDebug>)>, AnalysisError> {
    let Some((est, mut cands)) = estimate_bpm_tempogram_impl(
        magnitude_spec_frames,
        sample_rate,
        hop_size,
        min_bpm,
        max_bpm,
        bpm_resolution,
        band_cfg,
    )?
    else {
        return Ok(None);
    };
    cands.truncate(top_n);
    Ok(Some((est, cands)))
}

// --- implementation ---

fn estimate_bpm_tempogram_impl<S: AsRef<[f32]>>(
    magnitude_spec_frames: &[S],
    sample_rate: u32,
    hop_size: u32,
    min_bpm: f32,
    max_bpm: f32,
    bpm_resolution: f32,
    band_cfg: Option<TempogramBandFusionConfig>,
) -> Result<Option<(BpmEstimate, Vec<TempogramCandidateDebug>)>, AnalysisError> {
    log::debug!("Estimating BPM using tempogram: {} frames, sample_rate={}, hop_size={}, BPM range=[{:.1}, {:.1}]",
                magnitude_spec_frames.len(), sample_rate, hop_size, min_bpm, max_bpm);

    // --- Step 1: novelty extraction (full-band + optional multi-band) ---
    let n_bins = magnitude_spec_frames
        .first()
        .map(|f| f.as_ref().len())
        .unwrap_or(0);
    if n_bins == 0 {
        return Err(AnalysisError::InvalidInput(
            "Empty magnitude frames".to_string(),
        ));
    }

    // Infer FFT size from the STFT magnitude width (compute_stft returns frame_size/2 + 1).
    let fft_size = (n_bins.saturating_sub(1)).saturating_mul(2).max(2);
    let freq_resolution = sample_rate as f32 / fft_size as f32;

    fn hz_to_bin(freq_hz: f32, freq_resolution: f32, n_bins: usize) -> usize {
        if !freq_hz.is_finite()
            || freq_hz <= 0.0
            || !freq_resolution.is_finite()
            || freq_resolution <= 0.0
        {
            return 0;
        }
        let b = (freq_hz / freq_resolution).round() as isize;
        b.clamp(0, (n_bins as isize).saturating_sub(1)) as usize
    }

    #[derive(Clone)]
    struct Variant {
        name: &'static str,
        w: f32,
        fft: Vec<(f32, f32)>,
        autocorr: Vec<(f32, f32)>,
        max_fft: f32,
        max_autocorr: f32,
    }

    // Full-band novelty (baseline).
    let sf_k = band_cfg
        .as_ref()
        .map(|c| c.superflux_max_filter_bins)
        .unwrap_or(4);
    let spectral_full = superflux_novelty(magnitude_spec_frames, sf_k)?;
    let energy_full = energy_flux_novelty(magnitude_spec_frames)?;
    let hfc_full = hfc_novelty(magnitude_spec_frames, sample_rate)?;
    let novelty_full = if let Some(cfg) = band_cfg.as_ref() {
        combined_novelty_with_params(
            &spectral_full,
            &energy_full,
            &hfc_full,
            cfg.novelty_w_spectral,
            cfg.novelty_w_energy,
            cfg.novelty_w_hfc,
            cfg.novelty_local_mean_window,
            cfg.novelty_smooth_window,
        )
    } else {
        combined_novelty(&spectral_full, &energy_full, &hfc_full)
    };
    if novelty_full.is_empty() {
        return Err(AnalysisError::ProcessingError(
            "Novelty curve is empty after extraction".to_string(),
        ));
    }

    let fft_full = fft_tempogram(&novelty_full, sample_rate, hop_size, min_bpm, max_bpm)?;
    let autocorr_full = autocorrelation_tempogram(
        &novelty_full,
        sample_rate,
        hop_size,
        min_bpm,
        max_bpm,
        bpm_resolution,
    )?;

    // No periodicity in the BPM range: no tempo. Checked on the full-band curve, which every
    // estimate is scored on (the band and mel curves only seed candidates by default).
    let periodicity = periodicity(
        &novelty_full,
        beat_lag_range(sample_rate, hop_size, min_bpm, max_bpm),
    );
    if periodicity < MIN_PERIODICITY {
        log::debug!(
            "No tempo: novelty periodicity {:.4} below {MIN_PERIODICITY} (no rhythm)",
            periodicity
        );
        return Ok(None);
    }

    let fft_best = find_best_bpm_fft(&fft_full);
    let autocorr_best = find_best_bpm_autocorr(&autocorr_full);

    let mut seed_variants: Vec<Variant> = Vec::new();
    seed_variants.push(Variant {
        name: "full",
        w: band_cfg.as_ref().map(|c| c.w_full).unwrap_or(1.0),
        max_fft: fft_full.first().map(|(_, p)| *p).unwrap_or(1.0).max(1e-12),
        max_autocorr: autocorr_full
            .first()
            .map(|(_, s)| *s)
            .unwrap_or(1.0)
            .max(1e-12),
        fft: fft_full,
        autocorr: autocorr_full,
    });

    if let Some(cfg) = band_cfg.as_ref() {
        if cfg.enabled {
            // Define 3 musically motivated bands:
            // - low:   (≈kick/bass fundamentals)        up to low_max_hz
            // - mid:   (≈snare/body/rhythm textures)    low_max_hz..mid_max_hz
            // - high:  (≈hi-hats/attacks/transients)    mid_max_hz..high_max_hz/Nyquist
            //
            // Start at bin 1 to avoid DC.
            let b0 = 1usize.min(n_bins.saturating_sub(1));
            let b_low = hz_to_bin(cfg.low_max_hz, freq_resolution, n_bins).max(b0);
            let b_mid = hz_to_bin(cfg.mid_max_hz, freq_resolution, n_bins).max(b_low + 1);
            let b_hi = if cfg.high_max_hz > 0.0 {
                hz_to_bin(cfg.high_max_hz, freq_resolution, n_bins).max(b_mid + 1)
            } else {
                n_bins
            };
            let b_hi = b_hi.min(n_bins);

            let bands: [(&'static str, usize, usize, f32); 3] = [
                ("low", b0, b_low, cfg.w_low),
                ("mid", b_low, b_mid, cfg.w_mid),
                ("high", b_mid, b_hi, cfg.w_high),
            ];

            for (name, start, end, w) in bands {
                if !(w.is_finite() && w > 0.0) {
                    continue;
                }
                if end <= start + 1 {
                    continue;
                }

                let spectral = superflux_novelty_band(magnitude_spec_frames, sf_k, start, end)?;
                let energy = energy_flux_novelty_band(magnitude_spec_frames, start, end)?;
                let hfc = hfc_novelty_band(magnitude_spec_frames, start, end)?;
                let novelty = if let Some(cfg) = band_cfg.as_ref() {
                    combined_novelty_with_params(
                        &spectral,
                        &energy,
                        &hfc,
                        cfg.novelty_w_spectral,
                        cfg.novelty_w_energy,
                        cfg.novelty_w_hfc,
                        cfg.novelty_local_mean_window,
                        cfg.novelty_smooth_window,
                    )
                } else {
                    combined_novelty(&spectral, &energy, &hfc)
                };
                if novelty.is_empty() {
                    continue;
                }

                let fft = fft_tempogram(&novelty, sample_rate, hop_size, min_bpm, max_bpm)?;
                let autocorr = autocorrelation_tempogram(
                    &novelty,
                    sample_rate,
                    hop_size,
                    min_bpm,
                    max_bpm,
                    bpm_resolution,
                )?;

                seed_variants.push(Variant {
                    name,
                    w,
                    max_fft: fft.first().map(|(_, p)| *p).unwrap_or(1.0).max(1e-12),
                    max_autocorr: autocorr.first().map(|(_, s)| *s).unwrap_or(1.0).max(1e-12),
                    fft,
                    autocorr,
                });
            }
        }
    }

    // Additional representation: log-mel novelty tempogram.
    if let Some(cfg) = band_cfg.as_ref() {
        if cfg.enable_mel {
            let mel_curve = mel_superflux_novelty(
                magnitude_spec_frames,
                sample_rate,
                cfg.mel_n_mels,
                cfg.mel_fmin_hz,
                cfg.mel_fmax_hz,
                cfg.mel_max_filter_bins,
            )?;
            if !mel_curve.is_empty() {
                let fft = fft_tempogram(&mel_curve, sample_rate, hop_size, min_bpm, max_bpm)?;
                let autocorr = autocorrelation_tempogram(
                    &mel_curve,
                    sample_rate,
                    hop_size,
                    min_bpm,
                    max_bpm,
                    bpm_resolution,
                )?;
                seed_variants.push(Variant {
                    name: "mel",
                    w: cfg.w_mel,
                    max_fft: fft.first().map(|(_, p)| *p).unwrap_or(1.0).max(1e-12),
                    max_autocorr: autocorr.first().map(|(_, s)| *s).unwrap_or(1.0).max(1e-12),
                    fft,
                    autocorr,
                });
            }
        }
    }

    // Scoring variants:
    // - Always include full-band.
    // - If seed_only, bands are used ONLY for peak seeding (candidate generation), not scoring.
    let seed_only = band_cfg.as_ref().map(|c| c.seed_only).unwrap_or(true);
    let score_variants: Vec<Variant> = if seed_only {
        seed_variants
            .iter()
            .filter(|v| v.name == "full")
            .cloned()
            .collect()
    } else {
        seed_variants.clone()
    };

    let support_threshold = band_cfg
        .as_ref()
        .map(|c| c.support_threshold)
        .unwrap_or(0.25)
        .clamp(0.0, 1.0);
    let consensus_bonus = band_cfg
        .as_ref()
        .map(|c| c.consensus_bonus)
        .unwrap_or(0.0)
        .max(0.0);

    let w_sum: f32 = score_variants
        .iter()
        .map(|v| v.w.max(0.0))
        .sum::<f32>()
        .max(1e-6);

    // Step 4: Metrical-level selection (tempo folding) + scoring
    //
    // Empirically, the dominant failure mode is tempo octave / metrical-level selection (e.g., 2×).
    // Instead of preferring the higher BPM when harmonic relationships exist, we explicitly score
    // tempo-related candidates {T, T/2, 2T, T/3, 3T, 2T/3, 3T/2} using both tempograms and a
    // mild prior toward common DJ/tempo ranges (60–180 BPM) while preserving support for 40–240.
    let (fft_primary_bpm, fft_primary_conf) = fft_best
        .map(|r| (r.bpm, r.confidence))
        .unwrap_or((0.0, 0.0));
    let (autocorr_primary_bpm, autocorr_primary_conf) = autocorr_best
        .map(|r| (r.bpm, r.confidence))
        .unwrap_or((0.0, 0.0));

    // "Empty" guard: if all variants are empty in both representations, we failed.
    let all_empty = seed_variants
        .iter()
        .all(|v| v.fft.is_empty() && v.autocorr.is_empty());
    if all_empty {
        return Err(AnalysisError::ProcessingError(
            "Both FFT and autocorrelation tempograms are empty".to_string(),
        ));
    }

    fn lookup_nearest(tempogram: &[(f32, f32)], bpm: f32, tol_bpm: f32) -> f32 {
        let mut best_d = f32::INFINITY;
        let mut best_v = 0.0f32;
        for (b, v) in tempogram.iter() {
            let d = (*b - bpm).abs();
            if d <= tol_bpm && d < best_d {
                best_d = d;
                best_v = *v;
            }
        }
        best_v
    }

    fn push_candidate(cands: &mut Vec<f32>, bpm: f32, min_bpm: f32, max_bpm: f32) {
        if bpm.is_finite() && bpm >= min_bpm && bpm <= max_bpm {
            cands.push(bpm);
        }
    }

    // Seed candidates: top-N peaks from both methods + primary picks
    let mut seed_bpms: Vec<f32> = Vec::new();
    for v in &seed_variants {
        seed_bpms.extend(v.fft.iter().take(8).map(|(b, _)| *b));
        seed_bpms.extend(v.autocorr.iter().take(8).map(|(b, _)| *b));
    }
    if fft_primary_bpm > 0.0 {
        seed_bpms.push(fft_primary_bpm);
    }
    if autocorr_primary_bpm > 0.0 {
        seed_bpms.push(autocorr_primary_bpm);
    }

    // Tempo folding factors to resolve metrical-level ambiguity
    const FACTORS: [f32; 7] = [1.0, 0.5, 2.0, 1.0 / 3.0, 3.0, 2.0 / 3.0, 3.0 / 2.0];

    let mut candidates: Vec<f32> = Vec::new();
    for base in seed_bpms {
        for f in FACTORS {
            push_candidate(&mut candidates, base * f, min_bpm, max_bpm);
        }
    }

    // Deduplicate by clustering within ~0.75 BPM
    candidates.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut uniq: Vec<f32> = Vec::new();
    for bpm in candidates {
        if let Some(last) = uniq.last().copied() {
            if (bpm - last).abs() < 0.75 {
                continue;
            }
        }
        uniq.push(bpm);
    }

    // Preferable (but not exclusive) tempo range.
    //
    // Note: FMA ground truth includes many >180 BPM tracks; keep the prior mild.
    const PREFERRED_MIN: f32 = 60.0;
    const PREFERRED_MAX: f32 = 180.0;

    #[derive(Debug, Clone)]
    struct ScoredCandidate {
        bpm: f32,
        score: f32,
        fft_norm: f32,
        autocorr_norm: f32,
    }

    let mut scored: Vec<ScoredCandidate> = Vec::with_capacity(uniq.len());
    for bpm in uniq {
        // Use a nearest-neighbor lookup (not max-over-window) to avoid score plateaus where
        // adjacent BPMs all inherit the same peak strength (which collapses confidence to 0.0).
        let mut fft_acc = 0.0f32;
        let mut autocorr_acc = 0.0f32;
        for v in &score_variants {
            if v.w <= 0.0 {
                continue;
            }
            let fft_val = lookup_nearest(&v.fft, bpm, 0.75);
            let autocorr_val = lookup_nearest(&v.autocorr, bpm, bpm_resolution.max(0.5));
            fft_acc += v.w * (fft_val / v.max_fft).clamp(0.0, 1.0);
            autocorr_acc += v.w * (autocorr_val / v.max_autocorr).clamp(0.0, 1.0);
        }
        let fft_norm = (fft_acc / w_sum).clamp(0.0, 1.0);
        let autocorr_norm = (autocorr_acc / w_sum).clamp(0.0, 1.0);

        // Weighted combination:
        // Empirically, the FFT tempogram peak is often a stronger global indicator, while
        // autocorrelation can be broad/ambiguous for dense novelty curves. We therefore
        // bias the combination toward FFT while still incorporating autocorr support.
        // Weighted combination:
        // Autocorr gives finer BPM resolution and tends to be strong on rhythmic material,
        // while FFT provides global robustness. Use a balanced blend.
        let mut score = 0.55 * autocorr_norm + 0.45 * fft_norm;

        // Band-consensus bonus: if multiple bands (low/mid/high) support this BPM, lightly boost it.
        // This is intentionally *not* the same as letting bands directly drive the score.
        if consensus_bonus > 0.0
            && band_cfg
                .as_ref()
                .map(|c| c.enabled || c.enable_mel)
                .unwrap_or(false)
        {
            let mut support_bands = 0u32;
            for v in &seed_variants {
                if v.name == "full" {
                    continue;
                }
                let s_fft = (lookup_nearest(&v.fft, bpm, 0.75) / v.max_fft).clamp(0.0, 1.0);
                let s_ac = (lookup_nearest(&v.autocorr, bpm, bpm_resolution.max(0.5))
                    / v.max_autocorr)
                    .clamp(0.0, 1.0);
                let s = s_fft.max(s_ac);
                if s >= support_threshold {
                    support_bands += 1;
                }
            }
            if support_bands >= 2 {
                score *= 1.0 + consensus_bonus * (support_bands as f32 - 1.0);
            }
        }

        // Mild metrical prior: penalize extreme tempos unless strongly supported
        if bpm > PREFERRED_MAX {
            score *= 0.80;
        } else if bpm < PREFERRED_MIN {
            score *= 0.90;
        }

        scored.push(ScoredCandidate {
            bpm,
            score,
            fft_norm,
            autocorr_norm,
        });
    }

    scored.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut best = scored.first().cloned().ok_or_else(|| {
        AnalysisError::ProcessingError("No BPM candidates could be scored".to_string())
    })?;
    // Input with no rhythm (silence, DC, a steady tone) leaves every candidate at score 0.
    // Picking the first one would report the lowest BPM in range as a tempo; fail instead so
    // the caller can fall back and finally report "no tempo" (bpm 0.0).
    if best.score.is_nan() || best.score <= MIN_CANDIDATE_SCORE {
        return Err(AnalysisError::ProcessingError(
            "No tempo: every BPM candidate scored zero (input has no rhythm)".to_string(),
        ));
    }

    // Tempo-octave correction (DJ-centric metrical-level selection):
    // If the best candidate is above the preferred range (>180), check whether its /2 fold
    // is competitively scored. If so, prefer the folded value.
    //
    // This directly targets the dominant empirical error mode: ~2× predictions.
    if best.bpm > PREFERRED_MAX {
        let folded = best.bpm / 2.0;
        if folded >= min_bpm && folded <= max_bpm {
            if let Some(folded_scored) = scored
                .iter()
                .find(|c| (c.bpm - folded).abs() < 0.75)
                .cloned()
            {
                // Default behavior: tempo-octave ambiguity is common above ~180.
                // Keep the high BPM only if it is substantially stronger in *both* representations.
                let eps = 1e-6;
                let autocorr_ratio =
                    (best.autocorr_norm + eps) / (folded_scored.autocorr_norm + eps);
                let fft_ratio = (best.fft_norm + eps) / (folded_scored.fft_norm + eps);

                // Fold unless high BPM is convincingly stronger.
                if !(autocorr_ratio > 2.0 && fft_ratio > 2.0) {
                    log::debug!(
                        "Tempo-octave fold applied: {:.2} -> {:.2} (scores: high={:.3}, half={:.3}, ratios: autocorr={:.2}, fft={:.2})",
                        best.bpm,
                        folded_scored.bpm,
                        best.score,
                        folded_scored.score,
                        autocorr_ratio,
                        fft_ratio
                    );
                    best = folded_scored;
                }
            }
        }
    }

    let second = scored.get(1).cloned();

    // Confidence from separation between best and second-best scores
    let confidence = if best.score > 1e-12 {
        let second_score = second.as_ref().map(|s| s.score).unwrap_or(0.0);
        ((best.score - second_score).max(0.0) / best.score).clamp(0.0, 1.0)
    } else {
        0.0
    };

    // Method agreement: count methods whose primary pick matches the chosen BPM
    let mut method_agreement = 0u32;
    if fft_primary_bpm > 0.0 && (fft_primary_bpm - best.bpm).abs() < 2.0 {
        method_agreement += 1;
    }
    if autocorr_primary_bpm > 0.0 && (autocorr_primary_bpm - best.bpm).abs() < 2.0 {
        method_agreement += 1;
    }

    log::debug!(
        "Tempogram metrical selection: chosen {:.2} BPM (score={:.3}, conf={:.3}, fft_norm={:.3}, autocorr_norm={:.3}), primary FFT={:.2} (conf={:.3}), primary Autocorr={:.2} (conf={:.3}), variants={:?}",
        best.bpm,
        best.score,
        confidence,
        best.fft_norm,
        best.autocorr_norm,
        fft_primary_bpm,
        fft_primary_conf,
        autocorr_primary_bpm,
        autocorr_primary_conf,
        format_args!(
            "seed=[{}], score=[{}]",
            seed_variants.iter().map(|v| v.name).collect::<Vec<_>>().join("+"),
            score_variants.iter().map(|v| v.name).collect::<Vec<_>>().join("+")
        )
    );
    if let Some(s) = second {
        log::debug!(
            "Runner-up {:.2} BPM (score={:.3}, fft_norm={:.3}, autocorr_norm={:.3})",
            s.bpm,
            s.score,
            s.fft_norm,
            s.autocorr_norm
        );
    }
    for (i, c) in scored.iter().take(5).enumerate() {
        log::debug!(
            "Top {}: {:.2} BPM (score={:.3}, fft_norm={:.3}, autocorr_norm={:.3})",
            i + 1,
            c.bpm,
            c.score,
            c.fft_norm,
            c.autocorr_norm
        );
    }

    let estimate = BpmEstimate {
        bpm: best.bpm,
        confidence,
        method_agreement,
    };

    let diagnostics: Vec<TempogramCandidateDebug> = scored
        .iter()
        .map(|c| TempogramCandidateDebug {
            bpm: c.bpm,
            score: c.score,
            fft_norm: c.fft_norm,
            autocorr_norm: c.autocorr_norm,
            selected: (c.bpm - best.bpm).abs() < 0.75,
        })
        .collect();

    Ok(Some((estimate, diagnostics)))
}

#[cfg(test)]
#[allow(clippy::needless_range_loop)]
mod tests {
    use super::*;

    #[test]
    fn test_estimate_bpm_tempogram_basic() {
        // Create spectrogram with periodic pattern
        let mut spectrogram = vec![vec![0.1f32; 1024]; 500];

        // Add periodic pattern (simulating 120 BPM)
        let period = 43; // Approximate for 120 BPM at 44.1kHz, 512 hop
        for (i, frame) in spectrogram.iter_mut().enumerate() {
            if i % period == 0 {
                for bin in 0..512 {
                    frame[bin] = 1.0;
                }
            }
        }

        let result = estimate_bpm_tempogram(&spectrogram, 44100, 512, 100.0, 140.0, 0.5).unwrap();

        // Should find BPM around 120
        assert!(
            result.bpm >= 115.0 && result.bpm <= 125.0,
            "Expected BPM around 120, got {:.1}",
            result.bpm
        );
        assert!(result.confidence >= 0.0 && result.confidence <= 1.0);
    }

    #[test]
    fn test_estimate_bpm_tempogram_empty() {
        let spectrogram: Vec<Vec<f32>> = vec![];
        let result = estimate_bpm_tempogram(&spectrogram, 44100, 512, 40.0, 240.0, 0.5);
        assert!(result.is_err());
    }

    // 1.3.0 review finding 1: every candidate scores 0, which used to return the lowest BPM
    // in range (40.0) as a success.
    #[test]
    fn test_estimate_bpm_tempogram_without_rhythm_is_an_error() {
        let silent = vec![vec![0.0f32; 1025]; 100];
        assert!(estimate_bpm_tempogram(&silent, 44100, 512, 40.0, 240.0, 1.0).is_err());
        let steady = vec![vec![0.5f32; 1025]; 400];
        assert!(estimate_bpm_tempogram(&steady, 44100, 512, 40.0, 240.0, 1.0).is_err());
    }

    /// Spectrogram with a broadband hit at each of `hits` (frame indices) on a quiet floor.
    fn hits_spectrogram(n_frames: usize, hits: impl IntoIterator<Item = usize>) -> Vec<Vec<f32>> {
        let mut spec = vec![vec![0.1f32; 1025]; n_frames];
        for h in hits {
            spec[h].iter_mut().for_each(|v| *v = 1.0);
        }
        spec
    }

    // A steady tone's novelty is its start and its end, 5 s apart. Until 2.2.0 that scored
    // 40 BPM, the range floor; it has no periodicity in the BPM range, so it is no tempo.
    #[test]
    fn test_onsets_further_apart_than_a_beat_are_no_tempo() {
        let spec = hits_spectrogram(500, [10, 440]);
        let none = estimate_tempogram(&spec, 44100, 512, 40.0, 240.0, 1.0, 10, None).unwrap();
        assert!(none.is_none());
        assert!(estimate_bpm_tempogram(&spec, 44100, 512, 40.0, 240.0, 1.0).is_err());
    }

    // The no-periodicity rule is not a rule against slow tempos: a pulse every 1.5 s is
    // 40 BPM.
    #[test]
    fn test_a_40_bpm_pulse_is_still_a_tempo() {
        // 86.13 frames per second: one beat at 40 BPM is 129.2 frames.
        let spec = hits_spectrogram(1300, (0..10).map(|i| 10 + (i as f32 * 129.2) as usize));
        let (est, _) = estimate_tempogram(&spec, 44100, 512, 40.0, 240.0, 1.0, 10, None)
            .unwrap()
            .expect("a periodic pulse has a tempo");
        assert!((est.bpm - 40.0).abs() <= 1.0, "got {} BPM", est.bpm);
    }

    // Codex review 2026-12-03, finding 1: the check used to look only at the lags of the BPM
    // grid. With a 100 BPM step that is 40, 140 and 240 BPM (lags 129, 36 and 21), none of
    // which lines up with a pulse every 50 frames (103.4 BPM), so a clear pulse was no tempo.
    #[test]
    fn test_no_tempo_check_does_not_depend_on_the_bpm_grid() {
        let spec = hits_spectrogram(2001, (0..40).map(|i| 11 + 50 * i));
        let est = estimate_bpm_tempogram(&spec, 44100, 512, 40.0, 240.0, 100.0)
            .expect("a pulse every 50 frames has a tempo");
        assert!((40.0..=240.0).contains(&est.bpm), "got {} BPM", est.bpm);
    }

    /// The review's curve for finding 2: a weak pulse (0.01) every 43 frames, about 46 beats,
    /// plus one loud transient (1.0) at frame 1010.
    fn weak_pulse_with_one_loud_transient() -> Vec<f32> {
        let mut raw = vec![0.0f32; 2000];
        for i in (10..2000).step_by(43) {
            raw[i] = 0.01;
        }
        raw[1010] = 1.0;
        raw
    }

    // Codex review 2026-12-03, finding 2: measured over the whole curve, one loud transient
    // dominated the curve's energy, and a weak but steady pulse scored about 0.01, "no
    // rhythm". The check now takes the best stretch of the curve.
    #[test]
    fn test_one_loud_transient_does_not_hide_a_pulse() {
        let raw = weak_pulse_with_one_loud_transient();
        // The pipeline's conditioning (local mean, smoothing, normalization).
        let novelty = combined_novelty(&raw, &raw, &raw);
        let lags = beat_lag_range(44100, 512, 40.0, 240.0);
        let p = periodicity(&novelty, lags);
        assert!(p >= MIN_PERIODICITY, "periodicity {p}");
        // Without the transient, the same pulse scores about 1.
        let mut steady = raw.clone();
        steady[1010] = 0.0;
        let p = periodicity(&combined_novelty(&steady, &steady, &steady), lags);
        assert!(p > 0.9, "periodicity {p}");
    }

    // The same through the whole estimator: hits that add 0.01 to every bin every 43 frames
    // (120 BPM), and one that adds 1.0.
    #[test]
    fn test_one_loud_hit_does_not_hide_a_weak_pulse() {
        let mut spec = vec![vec![0.1f32; 1025]; 2001];
        for (i, frame) in spec.iter_mut().enumerate() {
            if i >= 11 && (i - 11) % 43 == 0 {
                frame.iter_mut().for_each(|v| *v += 0.01);
            }
        }
        spec[1011].iter_mut().for_each(|v| *v += 1.0);
        let (est, _) = estimate_tempogram(&spec, 44100, 512, 40.0, 240.0, 1.0, 10, None)
            .unwrap()
            .expect("a steady pulse has a tempo, whatever else is in the track");
        assert!((40.0..=240.0).contains(&est.bpm), "got {} BPM", est.bpm);
    }

    // The check is over stretches of the curve, so a long track is checked stretch by
    // stretch: a long tone (its start and its end, nothing in between) is still no tempo.
    #[test]
    fn test_a_long_tone_is_still_no_tempo() {
        let spec = hits_spectrogram(6000, [10, 5900]);
        let none = estimate_tempogram(&spec, 44100, 512, 40.0, 240.0, 1.0, 10, None).unwrap();
        assert!(none.is_none());
    }

    #[test]
    fn test_estimate_bpm_tempogram_agreement() {
        // This test would require mocking the tempogram methods to ensure agreement
        // For now, we test that the function runs without error
        let spectrogram = vec![vec![0.5f32; 1024]; 200];
        let result = estimate_bpm_tempogram(&spectrogram, 44100, 512, 40.0, 240.0, 0.5);

        // Should either succeed or fail gracefully
        match result {
            Ok(est) => {
                assert!(est.bpm >= 40.0 && est.bpm <= 240.0);
                assert!(est.confidence >= 0.0 && est.confidence <= 1.0);
            }
            Err(_) => {
                // Failure is acceptable for random input
            }
        }
    }
}

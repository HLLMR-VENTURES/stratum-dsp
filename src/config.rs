//! Analysis settings. [`AnalysisConfig::default`] is the tuned set; the benchmark results in
//! the README are measured with it.

use crate::error::AnalysisError;
pub use crate::features::key::templates::TemplateSet;
pub use crate::preprocessing::normalization::NormalizationMethod;

/// Settings for [`analyze_audio`](crate::analyze_audio),
/// [`analyze_bpm`](crate::analyze_bpm) and [`analyze_key`](crate::analyze_key).
///
/// Start from the default and change fields; the struct is `#[non_exhaustive]`, so it can't
/// be built with a literal:
///
/// ```
/// let mut config = stratum_dsp::AnalysisConfig::default();
/// config.tempo.min_bpm = 70.0;
/// config.tempo.max_bpm = 180.0;
/// config.validate()?;
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct AnalysisConfig {
    /// Normalization and silence trimming.
    pub preprocess: PreprocessConfig,
    /// STFT frame size in samples, used by onsets, tempo and (unless
    /// [`KeyConfig::stft_override`]) key. Must be at least 2. Default: 2048.
    pub frame_size: usize,
    /// STFT hop size in samples. Default: 512.
    pub hop_size: usize,
    /// Onset detection and consensus.
    pub onset: OnsetConfig,
    /// Tempo range and estimation.
    pub tempo: TempoConfig,
    /// Key detection.
    pub key: KeyConfig,
    /// Debug output. Off by default; changes no result.
    pub diagnostics: DiagnosticsConfig,
}

impl Default for AnalysisConfig {
    fn default() -> Self {
        Self {
            preprocess: PreprocessConfig::default(),
            frame_size: 2048,
            hop_size: 512,
            onset: OnsetConfig::default(),
            tempo: TempoConfig::default(),
            key: KeyConfig::default(),
            diagnostics: DiagnosticsConfig::default(),
        }
    }
}

impl AnalysisConfig {
    /// Checks the values the analysis can't use. Every entry point calls this, so an
    /// invalid config is reported as [`AnalysisError::InvalidInput`] before any work.
    ///
    /// # Errors
    ///
    /// [`AnalysisError::InvalidInput`], with a message naming the field by its path, for:
    /// - `frame_size` below 2, `hop_size` 0, `key.stft_frame_size` below 2 or
    ///   `key.stft_hop_size` 0;
    /// - `tempo.min_bpm` that isn't finite and above 0, or `tempo.max_bpm` that isn't finite
    ///   and above `tempo.min_bpm`;
    /// - `tempo.bpm_resolution` that isn't finite and positive, is too small to change
    ///   `tempo.max_bpm` in `f32`, or splits the BPM range into more than 200,000 steps;
    /// - `onset.threshold_percentile` outside 0.0–1.0;
    /// - a weight that isn't finite and non-negative: `onset.consensus_weights[0..3]`,
    ///   `tempo.tempogram.multi_res_w512`, `multi_res_w256`, `multi_res_w1024`,
    ///   `band_w_full`, `band_w_low`, `band_w_mid`, `band_w_high`, `novelty_w_spectral`,
    ///   `novelty_w_energy`, `novelty_w_hfc` or `mel_weight`;
    /// - `preprocess.silence_threshold_db` that isn't finite.
    pub fn validate(&self) -> Result<(), AnalysisError> {
        let bad = |msg: String| Err(AnalysisError::InvalidInput(msg));
        if self.frame_size < 2 {
            return bad(format!("frame_size must be >= 2, got {}", self.frame_size));
        }
        if self.hop_size == 0 {
            return bad("hop_size must be >= 1, got 0".to_string());
        }
        if self.key.stft_frame_size < 2 {
            return bad(format!(
                "key.stft_frame_size must be >= 2, got {}",
                self.key.stft_frame_size
            ));
        }
        if self.key.stft_hop_size == 0 {
            return bad("key.stft_hop_size must be >= 1, got 0".to_string());
        }

        let (min, max, res) = (
            self.tempo.min_bpm,
            self.tempo.max_bpm,
            self.tempo.bpm_resolution,
        );
        if !(min.is_finite() && min > 0.0) {
            return bad(format!("tempo.min_bpm must be finite and > 0, got {min}"));
        }
        if !(max.is_finite() && max > min) {
            return bad(format!(
                "tempo.max_bpm must be finite and > tempo.min_bpm ({min}), got {max}"
            ));
        }
        if !(res.is_finite() && res > 0.0) {
            return bad(format!(
                "tempo.bpm_resolution must be finite and > 0, got {res}"
            ));
        }
        // The range and sign are checked above, so what is left here is the step itself:
        // below f32 precision at max_bpm, or more than 200,000 steps.
        if let Err(e) = crate::features::period::bpm_grid_len(min, max, res) {
            let detail = match e {
                AnalysisError::InvalidInput(m) => m,
                other => other.to_string(),
            };
            return bad(format!("tempo.bpm_resolution is invalid: {detail}"));
        }

        let p = self.onset.threshold_percentile;
        if !(0.0..=1.0).contains(&p) {
            return bad(format!(
                "onset.threshold_percentile must be in 0.0-1.0, got {p}"
            ));
        }

        let w = &self.onset.consensus_weights;
        let t = &self.tempo.tempogram;
        let weights = [
            ("onset.consensus_weights[0]", w[0]),
            ("onset.consensus_weights[1]", w[1]),
            ("onset.consensus_weights[2]", w[2]),
            ("tempo.tempogram.multi_res_w512", t.multi_res_w512),
            ("tempo.tempogram.multi_res_w256", t.multi_res_w256),
            ("tempo.tempogram.multi_res_w1024", t.multi_res_w1024),
            ("tempo.tempogram.band_w_full", t.band_w_full),
            ("tempo.tempogram.band_w_low", t.band_w_low),
            ("tempo.tempogram.band_w_mid", t.band_w_mid),
            ("tempo.tempogram.band_w_high", t.band_w_high),
            ("tempo.tempogram.novelty_w_spectral", t.novelty_w_spectral),
            ("tempo.tempogram.novelty_w_energy", t.novelty_w_energy),
            ("tempo.tempogram.novelty_w_hfc", t.novelty_w_hfc),
            ("tempo.tempogram.mel_weight", t.mel_weight),
        ];
        for (name, value) in weights {
            if !(value.is_finite() && value >= 0.0) {
                return bad(format!("{name} must be finite and >= 0, got {value}"));
            }
        }

        let db = self.preprocess.silence_threshold_db;
        if !db.is_finite() {
            return bad(format!(
                "preprocess.silence_threshold_db must be finite, got {db}"
            ));
        }
        Ok(())
    }
}

/// Normalization and silence trimming, applied before every other stage.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PreprocessConfig {
    /// Enable the normalization step. Default: true.
    pub normalize: bool,

    /// Normalization method to use. Default: `Peak`.
    pub normalization: NormalizationMethod,

    /// Enable silence detection and trimming. Default: true.
    pub trim_silence: bool,

    /// Silence detection threshold in dB. Frames with RMS below this threshold are considered
    /// silent. Default: -40.0.
    pub silence_threshold_db: f32,
}

impl Default for PreprocessConfig {
    fn default() -> Self {
        Self {
            normalize: true,
            normalization: NormalizationMethod::Peak,
            trim_silence: true,
            silence_threshold_db: -40.0,
        }
    }
}

/// Onset detection and consensus (used by the legacy BPM fallback).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct OnsetConfig {
    /// Enable multi-detector onset consensus (spectral flux + HFC). Default: true.
    ///
    /// Only the legacy BPM estimator uses this onset list. Tempogram BPM works on novelty
    /// curves, and since 1.4.0 the beat tracker computes its own onset strength from the audio,
    /// so this and the onset fields below change the beat grid only through the BPM.
    pub consensus: bool,

    /// Threshold percentile for STFT-based onset detectors (spectral flux / HFC).
    /// Range: [0.0, 1.0]. Default: 0.80.
    pub threshold_percentile: f32,

    /// Onset clustering tolerance window in milliseconds for consensus voting.
    /// Default: 50 ms.
    pub consensus_tolerance_ms: u32,

    /// Consensus method weights `[energy_flux, spectral_flux, hfc]`.
    /// Default: `[0.25, 0.25, 0.25]`.
    pub consensus_weights: [f32; 3],
}

impl Default for OnsetConfig {
    fn default() -> Self {
        Self {
            consensus: true,
            threshold_percentile: 0.80,
            consensus_tolerance_ms: 50,
            consensus_weights: [0.25, 0.25, 0.25],
        }
    }
}

/// Tempo range and estimation.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TempoConfig {
    /// Minimum BPM to consider. Must be finite and above 0. Default: 40.0.
    pub min_bpm: f32,

    /// Maximum BPM to consider. Must be finite and above `min_bpm`. Default: 240.0.
    pub max_bpm: f32,

    /// BPM step of the comb filterbank and autocorrelation tempogram. Must be positive and
    /// split `min_bpm..max_bpm` into at most 200,000 steps (0.001 BPM over the default range);
    /// finer values are rejected with `InvalidInput`. Default: 1.0.
    pub bpm_resolution: f32,

    /// Tempogram BPM estimator tuning.
    pub tempogram: TempogramConfig,

    /// Legacy (onset-based) BPM estimator guardrails.
    pub legacy: LegacyTempoConfig,
}

impl Default for TempoConfig {
    fn default() -> Self {
        Self {
            min_bpm: 40.0,  // Lowered from 60.0 to catch slower tracks (ballads, ambient, etc.)
            max_bpm: 240.0, // Raised from 180.0 to catch high-tempo tracks (drum & bass, etc.)
            bpm_resolution: 1.0,
            tempogram: TempogramConfig::default(),
            legacy: LegacyTempoConfig::default(),
        }
    }
}

/// Tuning of the tempogram BPM estimator: multi-resolution fusion, band fusion, novelty
/// weighting and log-mel novelty.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TempogramConfig {
    /// Enable **true** multi-resolution tempogram BPM estimation.
    ///
    /// When enabled, BPM estimation recomputes STFT at hop sizes {256, 512, 1024} and fuses
    /// candidates using a cross-resolution scoring rule. This is intended to reduce
    /// metrical-level (T vs 2T vs T/2) errors.
    ///
    /// Default: true (Phase 1F tuning path).
    pub multi_resolution: bool,

    /// Multi-resolution fusion: number of hop=512 candidates to consider as anchors.
    /// Default: 25.
    pub multi_res_top_k: usize,

    /// Multi-resolution fusion weight for hop=512 (global beat). Default: 0.45.
    pub multi_res_w512: f32,
    /// Multi-resolution fusion weight for hop=256 (fine transients). Default: 0.35.
    pub multi_res_w256: f32,
    /// Multi-resolution fusion weight for hop=1024 (structural/metre level). Default: 0.20.
    pub multi_res_w1024: f32,

    /// Structural discount factor applied when hop=1024 supports 2T instead of T.
    /// Default: 0.85.
    pub multi_res_structural_discount: f32,

    /// Factor applied to hop=512 support when evaluating the 2T / T/2 hypotheses.
    /// Default: 0.92.
    pub multi_res_double_time_512_factor: f32,

    /// Minimum score margin (absolute) required to switch between T / 2T / T/2 hypotheses.
    /// Default: 0.08.
    pub multi_res_margin_threshold: f32,

    /// Enable multi-band novelty fusion inside the tempogram estimator.
    ///
    /// This computes novelty curves over low/mid/high frequency bands, runs the tempogram
    /// on each, then fuses their support when scoring BPM candidates. This is primarily
    /// intended to improve **candidate generation** (getting GT into top-N candidates),
    /// which is currently the limiting factor after metrical selection improvements.
    ///
    /// Default: true (Phase 1F tuning path).
    pub band_fusion: bool,

    /// Band split cutoffs (Hz). Bands are: low=[~0..low_max], mid=[low_max..mid_max], high=[mid_max..high_max].
    /// If `band_high_max_hz <= 0`, high extends to Nyquist. Default: 200.0.
    pub band_low_max_hz: f32,
    /// Upper cutoff for the mid band (Hz). Default: 2000.0.
    pub band_mid_max_hz: f32,
    /// Upper cutoff for the high band (Hz). If <= 0, uses Nyquist. Default: 8000.0.
    pub band_high_max_hz: f32,

    /// Weight for the full-band tempogram contribution when band-score fusion is enabled.
    /// Default: 0.40.
    pub band_w_full: f32,
    /// Weight for the low band contribution. Default: 0.25.
    pub band_w_low: f32,
    /// Weight for the mid band contribution. Default: 0.20.
    pub band_w_mid: f32,
    /// Weight for the high band contribution. Default: 0.15.
    pub band_w_high: f32,

    /// If true, multi-band tempograms contribute **only to candidate seeding** (peak proposals),
    /// while final candidate scoring remains full-band-only.
    ///
    /// This is the safer default: high-frequency bands often emphasize subdivisions (hi-hats),
    /// which can otherwise increase 2× / 3:2 metrical errors if they directly affect scoring.
    ///
    /// Default: true.
    pub band_seed_only: bool,

    /// Minimum per-band normalized support required to count as "supporting" a BPM candidate
    /// for band-consensus scoring.
    ///
    /// Range: [0, 1]. Default: 0.25.
    pub band_support_threshold: f32,

    /// Bonus multiplier applied when **multiple bands** support the same BPM candidate.
    ///
    /// This is a lightweight "consensus" heuristic intended to reduce metrical/subdivision errors
    /// (e.g., a 2× tempo supported only by the high band should not win over a tempo supported by
    /// low+mid bands).
    ///
    /// Score adjustment: `score *= (1 + bonus * max(0, support_bands - 1))`. Default: 0.08.
    pub band_consensus_bonus: f32,

    /// Tempogram novelty weights for combining {spectral, energy, HFC}: this one weights
    /// spectral flux. Default: 0.30.
    pub novelty_w_spectral: f32,
    /// Tempogram novelty weight for energy flux. Default: 0.35.
    pub novelty_w_energy: f32,
    /// Tempogram novelty weight for HFC. Default: 0.35.
    pub novelty_w_hfc: f32,
    /// Tempogram novelty conditioning windows. Default: 16.
    pub novelty_local_mean_window: usize,
    /// Tempogram novelty moving-average smoothing window (frames). Use 0/1 to disable.
    /// Default: 5.
    pub novelty_smooth_window: usize,

    /// Enable log-mel novelty tempogram as an additional candidate generator/support signal.
    ///
    /// This computes a log-mel SuperFlux-style novelty curve, then runs the tempogram on it.
    /// The resulting candidates are used for seeding and for the consensus bonus logic.
    ///
    /// Default: true.
    pub mel_novelty: bool,
    /// Mel band count used by log-mel novelty. Default: 40.
    pub mel_n_mels: usize,
    /// Minimum mel frequency (Hz). Default: 30.0.
    pub mel_fmin_hz: f32,
    /// Maximum mel frequency (Hz). If <= 0, uses Nyquist. Default: 8000.0.
    pub mel_fmax_hz: f32,
    /// Max-filter neighborhood radius in mel bins (SuperFlux-style reference). Default: 2.
    pub mel_max_filter_bins: usize,
    /// Weight for mel variant when band scoring fusion is enabled (`band_seed_only=false`).
    /// Default: 0.15.
    pub mel_weight: f32,

    /// SuperFlux max-filter neighborhood radius (bins) used by the tempogram novelty extractor.
    /// Default: 4.
    pub superflux_max_filter_bins: usize,
}

impl Default for TempogramConfig {
    fn default() -> Self {
        Self {
            multi_resolution: true,
            multi_res_top_k: 25,
            multi_res_w512: 0.45,
            multi_res_w256: 0.35,
            multi_res_w1024: 0.20,
            multi_res_structural_discount: 0.85,
            multi_res_double_time_512_factor: 0.92,
            multi_res_margin_threshold: 0.08,
            band_fusion: true,
            // Default cutoffs (Hz): ~kick/bass fundamentals, then body/rhythm textures, then attacks.
            band_low_max_hz: 200.0,
            band_mid_max_hz: 2000.0,
            band_high_max_hz: 8000.0,
            // Default weights: keep full-band as anchor, but allow bands to pull candidates into view.
            band_w_full: 0.40,
            band_w_low: 0.25,
            band_w_mid: 0.20,
            band_w_high: 0.15,
            band_seed_only: true,
            band_support_threshold: 0.25,
            band_consensus_bonus: 0.08,
            // Novelty weighting defaults (tuned on 200-track validation):
            // shift weight toward transient-heavy signals (energy/HFC) to reduce octave/subdivision traps.
            novelty_w_spectral: 0.30,
            novelty_w_energy: 0.35,
            novelty_w_hfc: 0.35,
            novelty_local_mean_window: 16,
            novelty_smooth_window: 5,
            mel_novelty: true,
            mel_n_mels: 40,
            mel_fmin_hz: 30.0,
            mel_fmax_hz: 8000.0,
            mel_max_filter_bins: 2,
            mel_weight: 0.15,
            superflux_max_filter_bins: 4,
        }
    }
}

/// Guardrails of the legacy (onset-based) BPM estimator: soft confidence multipliers by tempo
/// range.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct LegacyTempoConfig {
    /// Enable legacy BPM guardrails (soft confidence caps by tempo range). Default: true.
    pub guardrails: bool,

    /// Preferred BPM range lower bound (default: 72.0; range 72–168).
    pub preferred_min: f32,
    /// Preferred BPM range upper bound (default: 168.0).
    pub preferred_max: f32,

    /// Soft BPM range lower bound (default: 60.0; range 60–210).
    /// Values in [soft_min, preferred_min) or (preferred_max, soft_max] get a medium cap.
    pub soft_min: f32,
    /// Soft BPM range upper bound (default: 210.0).
    pub soft_max: f32,

    /// Confidence caps by range.
    /// - preferred: inside [preferred_min, preferred_max]
    /// - soft: inside [soft_min, soft_max] but outside preferred
    /// - extreme: outside [soft_min, soft_max]
    ///
    /// **Multiplier semantics**: these are applied as `confidence *= multiplier` to legacy
    /// candidates/estimates (softly biasing the selection). This field is the preferred-range
    /// multiplier (default: 1.30).
    pub conf_mul_preferred: f32,
    /// Confidence multiplier for the soft band (default: 0.70).
    pub conf_mul_soft: f32,
    /// Confidence multiplier for extremes (default: 0.01).
    pub conf_mul_extreme: f32,
}

impl Default for LegacyTempoConfig {
    fn default() -> Self {
        Self {
            guardrails: true,
            // Tuned defaults (empirical, small-batch): slightly wider preferred band and
            // slightly less aggressive down-weighting while keeping a strong extreme penalty.
            preferred_min: 72.0,
            preferred_max: 168.0,
            soft_min: 60.0,
            soft_max: 210.0,
            conf_mul_preferred: 1.30,
            conf_mul_soft: 0.70,
            conf_mul_extreme: 0.01,
        }
    }
}

/// Key detection.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct KeyConfig {
    /// Template set to use for key detection.
    ///
    /// - `KrumhanslKessler`: Krumhansl-Kessler (1982) templates (empirical, from listening experiments)
    /// - `Temperley`: Temperley (1999) templates (statistical, from corpus analysis)
    /// - `FaraldoBraw`: Faraldo (2017) profiles measured on electronic dance music, scored by
    ///   correlation
    ///
    /// Default: `FaraldoBraw` since 1.3.0 (`KrumhanslKessler` before).
    pub templates: TemplateSet,

    /// Enable soft chroma mapping (default: true).
    /// Soft mapping spreads frequency bins to neighboring semitones for robustness.
    pub soft_chroma_mapping: bool,

    /// Soft mapping standard deviation in semitones (default: 0.5).
    /// Lower values = sharper mapping, higher values = more spread.
    pub soft_mapping_sigma: f32,

    /// Chroma sharpening power (default: 1.0 = no sharpening, 1.5-2.0 recommended).
    /// Power > 1.0 emphasizes prominent semitones, improving key detection.
    pub chroma_sharpening_power: f32,

    /// Enable a lightweight percussive-suppression step for key detection by time-smoothing
    /// the STFT magnitude spectrogram prior to chroma extraction.
    ///
    /// This is HPSS-inspired (harmonic content is sustained in time; percussive is transient),
    /// but uses a cheap moving-average rather than full iterative HPSS.
    ///
    /// Default: true.
    pub spectrogram_time_smoothing: bool,

    /// Half-window size (in frames) for the key spectrogram time-smoothing.
    /// Effective window length is `2*margin + 1`.
    ///
    /// Default: 12 (≈ 12 * hop_size samples ≈ 140 ms at 44.1kHz with hop=512).
    pub spectrogram_smooth_margin: usize,

    /// Enable a harmonic-emphasized spectrogram for key detection via a time-smoothing-derived
    /// soft mask (cheap HPSS-inspired).
    ///
    /// If enabled, key detection uses `harmonic_spectrogram_time_mask()` instead of raw/time-smoothed
    /// magnitudes when extracting chroma.
    ///
    /// Default: true.
    pub harmonic_mask: bool,

    /// Soft-mask exponent \(p\) for harmonic masking (>= 1.0). Higher values produce harder masks.
    /// Default: 2.0.
    pub harmonic_mask_power: f32,

    /// Enable a key-only STFT override (compute a separate STFT for key detection).
    ///
    /// Rationale: key detection benefits from higher frequency resolution than BPM/onset work.
    /// A larger FFT size improves pitch precision at low frequencies where semitone spacing is small.
    ///
    /// Default: true (key detection uses its own 8192-point STFT).
    pub stft_override: bool,

    /// FFT frame size used for key-only STFT when `stft_override` is true.
    /// Default: 8192.
    pub stft_frame_size: usize,

    /// Hop size used for key-only STFT when `stft_override` is true.
    /// Default: 512.
    pub stft_hop_size: usize,

    /// Enable HPCP-style pitch-class profile extraction for key detection.
    ///
    /// This uses spectral peak picking + harmonic summation to form a more robust tonal profile
    /// than raw STFT-bin chroma on real-world mixes.
    ///
    /// Default: true.
    pub hpcp: bool,

    /// Number of spectral peaks per frame used for HPCP extraction.
    /// Default: 24.
    pub hpcp_peaks_per_frame: usize,

    /// Number of harmonics per peak used for HPCP extraction.
    /// Default: 4.
    pub hpcp_num_harmonics: usize,

    /// Harmonic decay factor applied per harmonic (0..1). Lower values emphasize fundamentals.
    /// Default: 0.60.
    pub hpcp_harmonic_decay: f32,

    /// Magnitude compression exponent for peak weights (0..1].
    /// Default: 0.50 (sqrt).
    pub hpcp_mag_power: f32,
}

impl Default for KeyConfig {
    fn default() -> Self {
        Self {
            templates: TemplateSet::FaraldoBraw,
            soft_chroma_mapping: true,
            soft_mapping_sigma: 0.5,
            chroma_sharpening_power: 1.0, // No sharpening by default (can be enabled with 1.5-2.0)
            spectrogram_time_smoothing: true,
            spectrogram_smooth_margin: 12,
            harmonic_mask: true,
            harmonic_mask_power: 2.0,
            stft_override: true,
            stft_frame_size: 8192,
            stft_hop_size: 512,
            hpcp: true,
            hpcp_peaks_per_frame: 24,
            hpcp_num_harmonics: 4,
            hpcp_harmonic_decay: 0.60,
            hpcp_mag_power: 0.50,
        }
    }
}

/// Debug output for validation and tuning. Off by default; changes no result.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DiagnosticsConfig {
    /// If set, the `analyze_file` example passes this track ID through to the
    /// multi-resolution fusion so it can print detailed scoring diagnostics. Default: `None`.
    pub track_id: Option<u32>,
    /// Optional reference (ground-truth) BPM passed alongside `track_id`. Default: `None`.
    pub reference_bpm: Option<f32>,
    /// Number of top candidates per hop to print when `track_id` is set. Default: 5.
    pub top_n: usize,

    /// Emit the tempogram BPM candidate list (top-N) into `AnalysisMetadata` for
    /// validation/tuning.
    ///
    /// Default: false (avoid bloating outputs in normal use).
    pub emit_tempo_candidates: bool,

    /// Number of tempogram candidates to emit when `emit_tempo_candidates` is enabled.
    /// Default: 10.
    pub tempo_candidates_top_n: usize,
}

impl Default for DiagnosticsConfig {
    fn default() -> Self {
        Self {
            track_id: None,
            reference_bpm: None,
            top_n: 5,
            emit_tempo_candidates: false,
            tempo_candidates_top_n: 10,
        }
    }
}

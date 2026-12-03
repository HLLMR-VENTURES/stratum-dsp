# Migrating from 1.x to 2.0

2.0 changes the API, not the analysis. With `AnalysisConfig::default()`, BPM, key and beat
grid are the same as in 1.5.0. The one visible difference in the values: where 1.x reported
C major with confidence 0.0 because key detection could not run, 2.0 reports no key (`None`).

Update the dependency:

```toml
[dependencies]
stratum-dsp = "2"
```

2.0 needs Rust 1.87 or later.

The sections below go from the changes most code hits to the ones few users will see. Each
has the 1.x code and the 2.0 code.

1. [The config is passed by reference](#1-the-config-is-passed-by-reference)
2. [Config fields are grouped](#2-config-fields-are-grouped)
3. [`key` is an `Option<Key>`](#3-key-is-an-optionkey)
4. [`Key::numerical()` is removed](#4-keynumerical-is-removed)
5. [Results: confidence, tempo diagnostics, onset consensus, methods](#5-results-confidence-tempo-diagnostics-onset-consensus-methods)
6. [Import paths and the `unstable` feature](#6-import-paths-and-the-unstable-feature)
7. [Removed items](#7-removed-items)
8. [Matching on enums needs a `_` arm](#8-matching-on-enums-needs-a-_-arm)
9. [Other behaviour changes](#9-other-behaviour-changes)

## 1. The config is passed by reference

`analyze_audio`, `analyze_bpm` and `analyze_key` take `&AnalysisConfig`. One config can be used
for many calls without cloning it.

1.x:

```rust,ignore
let result = analyze_audio(&samples, 44_100, AnalysisConfig::default())?;
```

2.0:

```rust
use stratum_dsp::{analyze_audio, AnalysisConfig, AnalysisError, AnalysisResult};

fn analyze(samples: &[f32]) -> Result<AnalysisResult, AnalysisError> {
    analyze_audio(samples, 44_100, &AnalysisConfig::default())
}
```

## 2. Config fields are grouped

`AnalysisConfig` has nested groups, and every config struct is `#[non_exhaustive]`. Struct
literals, including `..AnalysisConfig::default()`, no longer compile outside the crate. Start
from the default and change fields. `validate()` reports a value the analysis can't use; every
entry point calls it first, so calling it yourself is optional.

1.x:

```rust,ignore
use stratum_dsp::features::key::templates::TemplateSet;

let config = AnalysisConfig {
    min_bpm: 70.0,
    max_bpm: 180.0,
    enable_silence_trimming: false,
    key_template_set: TemplateSet::Temperley,
    ..AnalysisConfig::default()
};
```

2.0:

```rust
use stratum_dsp::{AnalysisConfig, AnalysisError, TemplateSet};

fn config() -> Result<AnalysisConfig, AnalysisError> {
    let mut config = AnalysisConfig::default();
    config.tempo.min_bpm = 70.0;
    config.tempo.max_bpm = 180.0;
    config.preprocess.trim_silence = false;
    config.key.templates = TemplateSet::Temperley;
    config.validate()?;
    Ok(config)
}
```

The groups:

| Field of `AnalysisConfig` | Type | Holds |
|---|---|---|
| `preprocess` | `PreprocessConfig` | normalization and silence trimming |
| `frame_size`, `hop_size` | `usize` | the STFT shared by onsets and tempo, and by key when `key.stft_override` is off (unchanged) |
| `onset` | `OnsetConfig` | onset consensus |
| `tempo` | `TempoConfig` | BPM range and step; `tempo.tempogram` (`TempogramConfig`) and `tempo.legacy` (`LegacyTempoConfig`) |
| `key` | `KeyConfig` | key detection |
| `diagnostics` | `DiagnosticsConfig` | debug output; changes no result |

### Fields that moved

Defaults are the same as in 1.5.0.

| 1.x field | 2.0 field | Default |
|---|---|---|
| `min_amplitude_db` | `preprocess.silence_threshold_db` | `-40.0` |
| `normalization` | `preprocess.normalization` | `NormalizationMethod::Peak` |
| `enable_normalization` | `preprocess.normalize` | `true` |
| `enable_silence_trimming` | `preprocess.trim_silence` | `true` |
| `frame_size` | `frame_size` | `2048` |
| `hop_size` | `hop_size` | `512` |
| `enable_onset_consensus` | `onset.consensus` | `true` |
| `onset_threshold_percentile` | `onset.threshold_percentile` | `0.80` |
| `onset_consensus_tolerance_ms` | `onset.consensus_tolerance_ms` | `50` |
| `min_bpm` | `tempo.min_bpm` | `40.0` |
| `max_bpm` | `tempo.max_bpm` | `240.0` |
| `bpm_resolution` | `tempo.bpm_resolution` | `1.0` |
| `enable_tempogram_multi_resolution` | `tempo.tempogram.multi_resolution` | `true` |
| `tempogram_multi_res_top_k` | `tempo.tempogram.multi_res_top_k` | `25` |
| `tempogram_multi_res_w512` | `tempo.tempogram.multi_res_w512` | `0.45` |
| `tempogram_multi_res_w256` | `tempo.tempogram.multi_res_w256` | `0.35` |
| `tempogram_multi_res_w1024` | `tempo.tempogram.multi_res_w1024` | `0.20` |
| `tempogram_multi_res_structural_discount` | `tempo.tempogram.multi_res_structural_discount` | `0.85` |
| `tempogram_multi_res_double_time_512_factor` | `tempo.tempogram.multi_res_double_time_512_factor` | `0.92` |
| `tempogram_multi_res_margin_threshold` | `tempo.tempogram.multi_res_margin_threshold` | `0.08` |
| `enable_tempogram_band_fusion` | `tempo.tempogram.band_fusion` | `true` |
| `tempogram_band_low_max_hz` | `tempo.tempogram.band_low_max_hz` | `200.0` |
| `tempogram_band_mid_max_hz` | `tempo.tempogram.band_mid_max_hz` | `2000.0` |
| `tempogram_band_high_max_hz` | `tempo.tempogram.band_high_max_hz` | `8000.0` |
| `tempogram_band_w_full` | `tempo.tempogram.band_w_full` | `0.40` |
| `tempogram_band_w_low` | `tempo.tempogram.band_w_low` | `0.25` |
| `tempogram_band_w_mid` | `tempo.tempogram.band_w_mid` | `0.20` |
| `tempogram_band_w_high` | `tempo.tempogram.band_w_high` | `0.15` |
| `tempogram_band_seed_only` | `tempo.tempogram.band_seed_only` | `true` |
| `tempogram_band_support_threshold` | `tempo.tempogram.band_support_threshold` | `0.25` |
| `tempogram_band_consensus_bonus` | `tempo.tempogram.band_consensus_bonus` | `0.08` |
| `tempogram_novelty_w_spectral` | `tempo.tempogram.novelty_w_spectral` | `0.30` |
| `tempogram_novelty_w_energy` | `tempo.tempogram.novelty_w_energy` | `0.35` |
| `tempogram_novelty_w_hfc` | `tempo.tempogram.novelty_w_hfc` | `0.35` |
| `tempogram_novelty_local_mean_window` | `tempo.tempogram.novelty_local_mean_window` | `16` |
| `tempogram_novelty_smooth_window` | `tempo.tempogram.novelty_smooth_window` | `5` |
| `enable_tempogram_mel_novelty` | `tempo.tempogram.mel_novelty` | `true` |
| `tempogram_mel_n_mels` | `tempo.tempogram.mel_n_mels` | `40` |
| `tempogram_mel_fmin_hz` | `tempo.tempogram.mel_fmin_hz` | `30.0` |
| `tempogram_mel_fmax_hz` | `tempo.tempogram.mel_fmax_hz` | `8000.0` |
| `tempogram_mel_max_filter_bins` | `tempo.tempogram.mel_max_filter_bins` | `2` |
| `tempogram_mel_weight` | `tempo.tempogram.mel_weight` | `0.15` |
| `tempogram_superflux_max_filter_bins` | `tempo.tempogram.superflux_max_filter_bins` | `4` |
| `enable_legacy_bpm_guardrails` | `tempo.legacy.guardrails` | `true` |
| `legacy_bpm_preferred_min` | `tempo.legacy.preferred_min` | `72.0` |
| `legacy_bpm_preferred_max` | `tempo.legacy.preferred_max` | `168.0` |
| `legacy_bpm_soft_min` | `tempo.legacy.soft_min` | `60.0` |
| `legacy_bpm_soft_max` | `tempo.legacy.soft_max` | `210.0` |
| `legacy_bpm_conf_mul_preferred` | `tempo.legacy.conf_mul_preferred` | `1.30` |
| `legacy_bpm_conf_mul_soft` | `tempo.legacy.conf_mul_soft` | `0.70` |
| `legacy_bpm_conf_mul_extreme` | `tempo.legacy.conf_mul_extreme` | `0.01` |
| `key_template_set` | `key.templates` | `TemplateSet::FaraldoBraw` |
| `soft_chroma_mapping` | `key.soft_chroma_mapping` | `true` |
| `soft_mapping_sigma` | `key.soft_mapping_sigma` | `0.5` |
| `chroma_sharpening_power` | `key.chroma_sharpening_power` | `1.0` |
| `enable_key_spectrogram_time_smoothing` | `key.spectrogram_time_smoothing` | `true` |
| `key_spectrogram_smooth_margin` | `key.spectrogram_smooth_margin` | `12` |
| `enable_key_harmonic_mask` | `key.harmonic_mask` | `true` |
| `key_harmonic_mask_power` | `key.harmonic_mask_power` | `2.0` |
| `enable_key_stft_override` | `key.stft_override` | `true` |
| `key_stft_frame_size` | `key.stft_frame_size` | `8192` |
| `key_stft_hop_size` | `key.stft_hop_size` | `512` |
| `enable_key_hpcp` | `key.hpcp` | `true` |
| `key_hpcp_peaks_per_frame` | `key.hpcp_peaks_per_frame` | `24` |
| `key_hpcp_num_harmonics` | `key.hpcp_num_harmonics` | `4` |
| `key_hpcp_harmonic_decay` | `key.hpcp_harmonic_decay` | `0.60` |
| `key_hpcp_mag_power` | `key.hpcp_mag_power` | `0.50` |
| `debug_track_id` | `diagnostics.track_id` | `None` |
| `debug_gt_bpm` | `diagnostics.reference_bpm` | `None` |
| `debug_top_n` | `diagnostics.top_n` | `5` |
| `emit_tempogram_candidates` | `diagnostics.emit_tempo_candidates` | `false` |
| `tempogram_candidates_top_n` | `diagnostics.tempo_candidates_top_n` | `10` |

### Fields removed in 2.0

**Switches.** 1.5.0 had 18 experiment switches, all off by default. Each was turned on by itself
on top of the default config and run on a development set:

- key switches on GiantSteps MTG Key (1,159 tracks). The default scores 64.3 % (weighted
  MIREX score, mir_eval default rule).
- tempo switches on MTG Tempo (1,157 tracks). The default scores 83.1 % Accuracy1 (within
  ±4 %).

A key switch would have stayed if it scored at least 0.5 points above the default, and no more
than 1.0 point below it on major-key tracks. A tempo switch would have stayed if it raised
Accuracy1 by at least 0.5 points. None did, so all 18 are removed in 2.0, with their
parameters and their code. If you set one of them, delete the line: the default is what 1.x
ran when the switch was off.

| 1.x switch (and its parameters) | Measured with the switch on | Default |
|---|---|---|
| `enable_hpss_onsets` (`hpss_margin`) | 83.1 % Accuracy1, the same tracks correct; median 38,640 ms per track, about 62 times slower | 83.1 %, 624 ms |
| `force_legacy_bpm` | 53.2 % Accuracy1 | 83.1 % |
| `enable_bpm_fusion` | 83.1 % Accuracy1 | 83.1 % |
| `tempogram_multi_res_use_human_prior` | 83.2 % Accuracy1 (+0.1, under the 0.5-point bar) | 83.1 % |
| `enable_tempogram_percussive_fallback` (`hpss_margin`) | 83.1 % Accuracy1; wall time 874 s against 174 s | 83.1 % |
| `enable_key_frame_weighting` (`key_min_tonalness`, `key_tonalness_power`, `key_energy_power`) | 60.6 % | 64.3 % |
| `enable_key_hpss_harmonic` (`key_hpss_frame_step`, `key_hpss_time_margin`, `key_hpss_freq_margin`, `key_hpss_mask_power`) | 64.66 % against 64.35 % (+0.31, under the 0.5-point bar) | 64.3 % |
| `enable_key_log_frequency` | 57.6 % | 64.3 % |
| `enable_key_beat_synchronous` | 42.5 % | 64.3 % |
| `enable_key_multi_scale` (`key_multi_scale_lengths`, `key_multi_scale_hop`, `key_multi_scale_min_clarity`, `key_multi_scale_weights`) | 63.6 % | 64.3 % |
| `enable_key_ensemble` (`key_ensemble_kk_weight`, `key_ensemble_temperley_weight`) | 54.6 % | 64.3 % |
| `enable_key_tuning_compensation` (`key_tuning_max_abs_semitones`, `key_tuning_frame_step`, `key_tuning_peak_rel_threshold`) | 64.2 %; 60.7 % on major-key tracks against 64.0 % | 64.3 % |
| `enable_key_edge_trim` (`key_edge_trim_fraction`) | 62.6 % | 64.3 % |
| `enable_key_segment_voting` (`key_segment_len_frames`, `key_segment_hop_frames`, `key_segment_min_clarity`) | 63.7 % | 64.3 % |
| `enable_key_mode_heuristic` (`key_mode_third_ratio_margin`, `key_mode_flip_min_score_ratio`) | 53.3 % | 64.3 % |
| `enable_key_hpcp_whitening` (`key_hpcp_whitening_smooth_bins`) | 63.1 % | 64.3 % |
| `enable_key_hpcp_bass_blend` (`key_hpcp_bass_fmin_hz`, `key_hpcp_bass_fmax_hz`, `key_hpcp_bass_weight`) | 64.0 % | 64.3 % |
| `enable_key_minor_harmonic_bonus` (`key_minor_leading_tone_bonus_weight`) | 63.8 % | 64.3 % |

`hpss_margin` was used by both HPSS switches. The full tables, with exact-key scores and
timings, are in the
[phase 6 plan](https://github.com/HLLMR-VENTURES/stratum-dsp/blob/main/docs/superpowers/plans/2026-12-02-v2-phase6-api-2.0.md#task-1-results).

**Fields with no effect.** These are removed. Delete the line if you set one:

| 1.x field | Why it is removed |
|---|---|
| `center_frequency`, `enable_key_median`, `key_median_segment_length_frames`, `key_median_segment_hop_frames`, `key_median_min_segments`, `enable_ml_refinement` | the pipeline never read them |
| `onset_consensus_weights` | had no effect: the weights only set a per-cluster confidence that the pipeline never read |

## 3. `key` is an `Option<Key>`

`AnalysisResult::key` and `KeyResult::key` are `Option<Key>`. `None` means key detection could
not run: the input was shorter than the key FFT (8192 samples at the defaults), or chroma
extraction or detection failed. `key_confidence` and `key_clarity` are then 0.0. In 1.x these
cases returned `Key::Major(0)` (C major) with confidence 0.0.

`Key`'s variants are unchanged, and it stays exhaustive: matching `Major` and `Minor` needs no
`_` arm. (`numerical` and `from_numerical` were removed; see section 4.)

1.x:

```rust,ignore
let text = match result.key {
    Key::Major(t) => format!("major, tonic {t}"),
    Key::Minor(t) => format!("minor, tonic {t}"),
};
let label = result.key.alphanumeric();
```

2.0:

```rust
use stratum_dsp::{AnalysisResult, Key};

fn describe(result: &AnalysisResult) -> (String, String) {
    let text = match result.key {
        Some(Key::Major(t)) => format!("major, tonic {t}"),
        Some(Key::Minor(t)) => format!("minor, tonic {t}"),
        None => "no key".to_string(),
    };
    let label = result.key.map_or("none".to_string(), |k| k.alphanumeric());
    (text, label)
}
```

## 4. `Key::numerical()` is removed

`Key::numerical()` and `Key::from_numerical()` were deprecated in 1.1.0 and are removed. Their
numbering matched no common key wheel. The supported notations are:

| Method | C major | A minor | Parse with |
|---|---|---|---|
| `Key::name()` | `C` | `Am` | |
| `Key::alphanumeric()` | `8B` | `8A` | `Key::from_alphanumeric` |
| `Key::open_key()` | `1d` | `1m` | `Key::from_open_key` |

1.x:

```rust,ignore
let label = result.key.numerical(); // "1A" for C major
```

2.0:

```rust
use stratum_dsp::{AnalysisResult, Key};

fn label(result: &AnalysisResult) -> Option<String> {
    result.key.map(|k| k.alphanumeric()) // "8B" for C major
}
```

Do not read strings stored by 1.x `numerical()` as alphanumeric notation. The same string
names different keys: `1A` is C major in 1.x `numerical()` and G# minor in alphanumeric
notation. To convert stored 1.x data, this function returns exactly what 1.x `numerical()`
returned (the crate's `tests/migration.rs` checks it against 1.5.0's output for all 24 keys):

```rust
use stratum_dsp::Key;

/// The 1.x `Key::numerical()` string: majors "1A"–"12A" from C, minors "1B"–"12B" from A
/// minor, each step a fifth up. For data stored by 1.x.
fn legacy_numerical(key: Key) -> String {
    let (tonic, start, letter) = match key {
        Key::Major(t) => (t, 0, 'A'),
        Key::Minor(t) => (t, 9, 'B'),
    };
    // 7 × 7 = 49 ≡ 1 (mod 12), so multiplying by 7 turns a semitone offset into a count
    // of fifths.
    let fifths = (tonic % 12 + 12 - start) % 12 * 7 % 12;
    format!("{}{}", fifths + 1, letter)
}

/// The key a stored 1.x `numerical()` string names, or `None`.
fn from_legacy_numerical(s: &str) -> Option<Key> {
    (0..12u32)
        .flat_map(|t| [Key::Major(t), Key::Minor(t)])
        .find(|&k| legacy_numerical(k).eq_ignore_ascii_case(s.trim()))
}

assert_eq!(legacy_numerical(Key::Major(0)), "1A");
assert_eq!(legacy_numerical(Key::Minor(9)), "1B");
// Convert a stored 1.x string to alphanumeric notation:
assert_eq!(from_legacy_numerical("1A").map(|k| k.alphanumeric()), Some("8B".to_string()));
```

## 5. Results: confidence, tempo diagnostics, onset consensus, methods

- **`result.confidence`** holds the overall confidence. It is what `compute_confidence(&result)`
  returns, with the same values. `compute_confidence` still exists; call it only for a result
  whose fields you have changed.
- **`metadata.tempo_diagnostics`** groups the tempo diagnostics:

  | 1.x `metadata` field | 2.0 |
  |---|---|
  | `tempogram_candidates` | `tempo_diagnostics.candidates` |
  | `tempogram_multi_res_triggered` | `tempo_diagnostics.multi_res_triggered` |
  | `tempogram_multi_res_used` | `tempo_diagnostics.multi_res_used` |
  | `tempogram_percussive_triggered`, `tempogram_percussive_used` | removed, with the percussive fallback |
  | (none) | `tempo_diagnostics.selected`: `Some(TempoEstimator::Tempogram)` or `Some(TempoEstimator::LegacyTempo)`, the estimate that set the BPM; `None` when there is no tempo |

- **`metadata.onset_method_consensus`** is an `Option<f32>`: the fraction of onset clusters
  that at least two detectors found. It is `None` when onset consensus did not run (switched
  off with `onset.consensus`, failed, or found no onsets). In 1.x it was an `f32` that was 1.0
  whenever energy-flux detection found any onset, and did not measure agreement.
- **`metadata.methods_used`** names the stages that ran, in pipeline order: `onset_consensus`,
  `legacy_tempo`, `tempogram`, `multi_resolution`, `octave_doubling`, `state_space_beats`,
  `hpcp` or `chroma`, `key_templates`. In 1.x it was always
  `["energy_flux", "chroma_extraction", "key_detection"]`.

1.x:

```rust,ignore
let confidence = compute_confidence(&result);
println!("overall {:.2}", confidence.overall_confidence);
if let Some(candidates) = &result.metadata.tempogram_candidates {
    println!("{} tempo candidates", candidates.len());
}
let used_multi_res = result.metadata.tempogram_multi_res_used == Some(true);
let consensus: f32 = result.metadata.onset_method_consensus;
```

2.0:

```rust
use stratum_dsp::{AnalysisResult, TempoEstimator};

fn report(result: &AnalysisResult) {
    println!("overall {:.2}", result.confidence.overall_confidence);
    let diagnostics = &result.metadata.tempo_diagnostics;
    if let Some(candidates) = &diagnostics.candidates {
        println!("{} tempo candidates", candidates.len());
    }
    let used_multi_res = diagnostics.multi_res_used == Some(true);
    let from_legacy = diagnostics.selected == Some(TempoEstimator::LegacyTempo);
    let consensus: Option<f32> = result.metadata.onset_method_consensus;
    println!("{used_multi_res} {from_legacy} {consensus:?}");
}
```

**JSON.** A serialized `AnalysisResult` changes shape: `key` is `null` when there is no key,
`confidence` is new, `metadata.tempo_diagnostics` replaces the `tempogram_*` keys, and
`onset_method_consensus` can be `null`. JSON of a whole 1.x `AnalysisResult` does not
deserialize as a 2.0 `AnalysisResult` (serde reports the missing `tempo_diagnostics`). JSON of
a 1.x `TempoResult` or `KeyResult` still does.

## 6. Import paths and the `unstable` feature

The `analysis`, `config` and `error` modules are private. Every public type is at the crate
root.

| 1.x path | 2.0 path |
|---|---|
| `stratum_dsp::analysis::result::Key` (and `AnalysisResult`, `AnalysisMetadata`, `AnalysisFlag`, `BeatGrid`, `KeyResult`, `TempoResult`, `TempoCandidateDebug`, `KeyType`) | `stratum_dsp::Key` (and the rest, by name) |
| `stratum_dsp::analysis::confidence::{compute_confidence, AnalysisConfidence}` | `stratum_dsp::{compute_confidence, AnalysisConfidence}` |
| `stratum_dsp::config::AnalysisConfig` | `stratum_dsp::AnalysisConfig` |
| `stratum_dsp::error::AnalysisError` | `stratum_dsp::AnalysisError` |
| `stratum_dsp::features::key::templates::TemplateSet` | `stratum_dsp::TemplateSet` |
| `stratum_dsp::preprocessing::normalization::NormalizationMethod` | `stratum_dsp::NormalizationMethod` |

New at the root: `PreprocessConfig`, `OnsetConfig`, `TempoConfig`, `TempogramConfig`,
`LegacyTempoConfig`, `KeyConfig`, `DiagnosticsConfig`, `TempoDiagnostics` and
`TempoEstimator`.

1.x:

```rust,ignore
use stratum_dsp::analysis::result::Key;
use stratum_dsp::features::key::templates::TemplateSet;
```

2.0:

```rust
use stratum_dsp::{Key, TemplateSet};
```

The `features` (onsets, tempo, beats, chroma, key) and `preprocessing` (normalization,
silence, channel mixing) modules hold the individual algorithms. In 2.0 they are public only
with the `unstable` feature, at the same paths as in 1.x. They are outside semver: any 2.x
release may change them.

```toml
[dependencies]
stratum-dsp = { version = "2", features = ["unstable"] }
```

## 7. Removed items

| Removed | Notes |
|---|---|
| The `ml` feature, the `ml` module and the `ort` dependency | A placeholder: nothing in it worked, and `analyze_audio` did not use it. |
| `AnalysisError::NotImplemented` | Only the `ml` module returned it. |
| `Key::numerical`, `Key::from_numerical` | See [section 4](#4-keynumerical-is-removed). |
| `features::beat_tracking::generate_beat_grid` | The 1.x onset-list beat grid. Deprecated since 1.4.0; the pipeline has used the state-space tracker since 1.4.0. |
| `features::beat_tracking::hmm` (`HmmBeatTracker`), `features::beat_tracking::bayesian` (`BayesianBeatTracker`) | Deprecated since 1.4.0. |
| `features::beat_tracking::BeatPosition` | The type `HmmBeatTracker::track_beats` returned. It was not itself deprecated. |
| `analysis::metadata::AnalysisMetadata` | An unused duplicate. The metadata in results is `stratum_dsp::AnalysisMetadata`. |

These internal items went with the switches in section 2. They were in `features`, which now
needs `unstable`:

- `features::onset::hpss` (`hpss_decompose`, `detect_hpss_onsets`).
- In `features::key`: `detect_key_weighted` (merged into `detect_key`),
  `detect_key_weighted_mode_heuristic`, `detect_key_multi_scale`, `detect_key_median`,
  `detect_key_ensemble`. `features::key` re-exports only `detect_key` from its detector.
- In `features::chroma::extractor`: `estimate_tuning_offset_semitones_from_spectrogram`,
  `convert_linear_to_log_frequency_spectrogram`, `extract_beat_synchronous_chroma`,
  `extract_chroma_from_log_frequency_spectrogram`,
  `extract_chroma_from_spectrogram_with_options`,
  `extract_hpcp_bass_blend_from_spectrogram_with_options_and_energy_tuned`,
  `harmonic_spectrogram_hpss_median_mask`.
- `extract_chroma_from_spectrogram_with_options_and_energy_tuned` is removed. Use
  `extract_chroma_from_spectrogram_with_options_and_energy`, which has the same signature as in
  1.x.
- `extract_hpcp_from_spectrogram_with_options_and_energy_tuned` is replaced by
  `extract_hpcp_from_spectrogram_with_options_and_energy`, which has no
  `tuning_offset_semitones`, `enable_whitening` or `whitening_smooth_bins` parameter.
- `features::period::multi_resolution::multi_resolution_tempogram_from_samples` lost its
  `use_human_prior: bool` parameter (the removed `tempogram_multi_res_use_human_prior`).
- `KeyTemplates::get_template` returns `Option<&[f32]>`, `None` for an index above 23. In 1.x
  it panicked.

## 8. Matching on enums needs a `_` arm

These enums are `#[non_exhaustive]`: `AnalysisError`, `AnalysisFlag`, `TemplateSet`,
`NormalizationMethod` and the new `TempoEstimator`. A `match` on them needs a wildcard arm, so
that later 2.x releases can add variants. `Key` is not affected.

1.x:

```rust,ignore
let text = match error {
    AnalysisError::InvalidInput(m) => format!("bad input: {m}"),
    AnalysisError::DecodingError(m) => format!("decoding: {m}"),
    AnalysisError::ProcessingError(m) => format!("analysis failed: {m}"),
    AnalysisError::NotImplemented(m) => format!("not implemented: {m}"),
    AnalysisError::NumericalError(m) => format!("numerical: {m}"),
};
```

2.0:

```rust
use stratum_dsp::AnalysisError;

fn describe(error: &AnalysisError) -> String {
    match error {
        AnalysisError::InvalidInput(m) => format!("bad input: {m}"),
        AnalysisError::ProcessingError(m) => format!("analysis failed: {m}"),
        other => other.to_string(),
    }
}
```

The result, confidence and diagnostics structs are `#[non_exhaustive]` too: `AnalysisResult`,
`AnalysisMetadata`, `AnalysisConfidence`, `BeatGrid`, `TempoCandidateDebug`,
`TempoDiagnostics`, and (already in 1.x) `TempoResult` and `KeyResult`. Code outside the crate
can read their fields but can't build them with a struct literal. For an empty grid, use
`BeatGrid::default()`.

## 9. Other behaviour changes

- **A bad config is reported first.** Every entry point calls `config.validate()` before it
  looks at the samples. A call with both a bad config and bad samples now returns the config
  error. `hop_size` 0 is caught there too; 1.x found it only after silence trimming.
- **`validate()` rejects more values**, as `AnalysisError::InvalidInput` naming the field:
  `key.stft_frame_size` 0 or 1 and `key.stft_hop_size` 0 (1.x raised them silently to 256
  and 1; a `key.stft_frame_size` of 2–255 is still raised to 256); `onset.threshold_percentile` outside 0.0–1.0; a negative or non-finite
  `tempo.tempogram` weight; a non-finite
  `preprocess.silence_threshold_db`. The 1.4.1 checks (`frame_size`, the BPM range,
  `bpm_resolution`) are unchanged.
- **`diagnostics.tempo_candidates_top_n` is applied.** With
  `diagnostics.emit_tempo_candidates` on, `tempo_diagnostics.candidates` holds at most
  `tempo_candidates_top_n` candidates (default 10), best first; 0 gives an empty list. 1.x
  ignored the limit on the default (multi-resolution) path: 25 candidates at the defaults.
- **Legacy tempo errors don't fail the analysis.** In 1.x, an error from the legacy
  (onset-interval) tempo estimator failed the whole call, even when the tempogram had an
  estimate. In 2.0 the error is logged as a warning and the tempogram estimate is used. With no
  estimate from either, `bpm` is 0.0, as before.
- **`analyze_key` runs only the key stages.** In 1.x it also ran tempo and beat tracking when
  `enable_key_beat_synchronous` was on. With the default config nothing changes.
- **Example programs.** In `analyze_batch --json`, `key` is `null` when there is no key and on
  failed rows (1.x wrote `"C"` when there was no key and `""` on failed rows), and the
  `tempogram_percussive_*` keys are gone.

  `analyze_file --json` still prints its own flat summary, not the serialized
  `AnalysisResult`: `bpm`, `bpm_confidence`, `key` (a name such as `"Am"`), `key_confidence`,
  `key_clarity`, `grid_stability`, `tempogram_multi_res_triggered` and
  `tempogram_multi_res_used` when set, `bpm_candidates` with `--bpm-candidates`, and
  `processing_time_ms`. What changed: `key` is `null` when there is no key (1.x wrote
  `"C"`); the `tempogram_percussive_triggered` and `tempogram_percussive_used` keys are gone;
  `bpm_candidates` holds at most `--bpm-candidates-top N` entries (default 10; 1.x gave 25 at
  the defaults). The flags of the removed switches, such as `--force-legacy-bpm` and
  `--key-hpss`, are gone; like any unknown flag, they are ignored.

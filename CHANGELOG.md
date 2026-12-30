# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> Detailed phase-by-phase implementation history and tuning logs live in `docs/progress-reports/`.

## [Unreleased]

## [2.3.0] - 2026-12-30

Waveform bands you choose. Existing calls and their results are the same as in 2.2.1.

### Added
- `waveform_overview_with_bands`: `waveform_overview` with your own frequency limits for the low,
  mid and high bands (`WaveformBands`, `FrequencyBand`). Bands can overlap or leave gaps, and
  either limit can be open. `waveform_overview` and its 200 Hz / 2 kHz split are unchanged.
  Suggested by Pavel Fomin.

## [2.2.1] - 2026-12-30

Less memory for tempo estimation. No API changes, and the same results as 2.2.0.

### Fixed
- Tracks whose tempo is ambiguous go through multi-resolution tempo estimation, which used far
  more memory than the rest of the analysis. For a nine-minute track (23,770,624 samples at
  44.1 kHz), the peak heap of `analyze_audio` on those tracks drops from 1,186 MiB to 604 MiB,
  including the 91 MiB of input samples. That is the peak of any other track of that length,
  which has not changed:
  - Full-band SuperFlux novelty kept a log-compressed copy of the whole spectrogram. It now
    keeps two rows, as the band-limited version already did. Thanks to Pavel Fomin, who found
    this and reported it with measurements.
  - The hop-1024 frames and half of the hop-256 frames were copies of hop-512 frames. They are
    now borrowed.

### Changed
- With the `unstable` feature (outside semver), the tempogram functions and most of the novelty
  functions take rows of any type that is `AsRef<[f32]>`, not only `Vec<f32>`. Calls that pass
  a `Vec<Vec<f32>>` still compile; an empty `vec![]` with no type now needs one.

## [2.2.0] - 2026-12-03

Faster analysis (v2 phase 8). No API changes. Results are the same as 2.1.0's on every
benchmark track; only input with no repeating onsets changes (see Fixed).

### Changed
- `analyze_audio` is about 3.4 times faster: median analysis time per 2-minute GiantSteps track
  357 ms, against 1,231 ms for 2.1.0 (Linux, one thread, run back to back). `analyze_bpm` on
  30-second excerpts: Ballroom 204 ms (was 365 ms), GTZAN 51 ms (was 63 ms). Every change
  gives the same floats as the code it replaces, and is tested against a copy of that code:
  - Key detection computes and conditions only the spectrogram bins its pitch-class extractor
    reads (up to 3.5 kHz for HPCP: 652 of 4,097 bins), and smooths the spectrogram row by row.
  - Multi-resolution tempo estimation reuses the shared STFT and the base tempogram instead of
    computing them again; its hop-1024 frames and half of its hop-256 frames are hop-512
    frames.
  - SuperFlux novelty takes logarithms only of the bins it reads and uses a linear-time
    maximum filter; the STFT reuses its buffers.
- Per track, every key, tempo, confidence, beat and downbeat on GiantSteps Key (604) and Tempo
  (664), MTG Key and MTG Tempo (1,159 each), Ballroom (698) and GTZAN (999) is identical to
  2.1.0.

### Fixed
- Input with no rhythm (a steady tone) reported 40 BPM, the bottom of the tempo range: tempo
  candidates are scored relative to the strongest, so a tempogram with no real peak still had
  a winner. Tempo estimation now first checks that the onset curve repeats within the BPM
  range at all: over stretches of the curve four slowest beats long, overlapping by half, the
  best stretch's autocorrelation at its best beat lag (every whole-frame lag in the BPM range,
  whatever `bpm_resolution` is) must be at least 2 % of that stretch's energy. If not, `bpm`
  is 0.0 ("no tempo", as documented), with confidence 0 and no beat grid. Taking the best
  stretch means one loud transient cannot hide a steady pulse elsewhere in the track. The
  steady tone in the test fixtures scores 0.13 %; the lowest test input with onsets scores
  64 %; no benchmark track falls below 2 %, so none changes. A 40 BPM click track still gives
  40 BPM. A pure sine with no silence around it still gets a tempo, as before.
- A result with no tempo no longer gets the `MultimodalBpm` and `TempoVariation` flags, which
  describe a tempo estimate.

## [2.1.0] - 2026-12-03

New features (v2 phase 7). No breaking API changes. `analyze_audio`, `analyze_bpm` and
`analyze_key` are not changed.

### Added
- `waveform_overview(samples, sample_rate, points)` returns a `WaveformOverview` for drawing a
  track: per point, the peak, the RMS and the RMS of three bands, split by 4th-order
  Linkwitz–Riley crossovers at 200 Hz and 2 kHz (`LOW_MID_CROSSOVER_HZ`,
  `MID_HIGH_CROSSOVER_HZ`).
- `analyze_with_beats(samples, sample_rate, beats, config)`: full analysis with the caller's
  beat times instead of the built-in tempo estimation and beat tracking. The beats are kept as
  given; `bpm` is 60 / the median beat interval; `grid_stability` (and `bpm_confidence`) scores
  how well the beats fit the audio; downbeats and bars are found from the audio; key detection
  runs as in `analyze_audio`. Its docs list the limits.
- `TempoEstimator::CallerBeats`, and the method name `caller_beats` in
  `metadata.methods_used`, for results from `analyze_with_beats`.
- The `decode` feature, off by default: `decode_file(path)` decodes an audio file to mono `f32`
  samples and their sample rate (`DecodedAudio`), and `analyze_file(path, config)` decodes and
  runs `analyze_audio`. It uses Symphonia 0.6.1. Formats: MP3, AAC-LC (M4A/MP4 or ADTS), ALAC,
  FLAC, WAV, AIFF, OGG Vorbis, and MKV/WebM with those codecs. A packet that can't be decoded is
  replaced with silence of the same length; a packet with no length in the file (in an MKV
  track with no default frame duration, say) gets the length of a packet that decoded. The
  sample rate is the decoder's, even if the file's header gives another; a stream whose rate
  changes partway through is an error. `analyze_file` checks the config before it opens the
  file. Encoder delay and padding are not trimmed.
- CI checks the library for `wasm32-unknown-unknown` with default features. This is why
  `decode` is off by default.

### Changed
- The examples (`analyze_file`, `analyze_batch` and the `giantsteps` and `beats` benchmark
  runners) decode with `decode_file` (Symphonia 0.6) and need `--features decode`, for example
  `cargo run --release --features decode --example giantsteps`. The Symphonia 0.5
  dev-dependency is removed.
- Benchmark figures do not change. With gapless trimming off and MP3/Vorbis output clamped to
  [-1, 1], `decode_file` gives the same samples, bit for bit, as the 2.0 examples' Symphonia 0.5
  decoding on every benchmark file that decodes: GiantSteps Key 604/604, GiantSteps Tempo
  664/664, MTG Key 1,486/1,486, Ballroom 698/698 and GTZAN 999/1,000 (`jazz.00054.wav` has no
  RIFF header and fails with both versions).

## [2.0.0] - 2026-12-03

The 2.0 API (v2 phase 6). Breaking: [`MIGRATION.md`](MIGRATION.md) gives the 1.x and 2.0 code
for each change. Default BPM, key and beat results are unchanged from 1.5.0: on the
GiantSteps MTG Key and MTG Tempo development sets (1,159 tracks each), comparing every track's
estimate and confidence with a run at the last 1.5.0-equivalent commit, 0 of 1,159 key
estimates and 0 of 1,159 tempo estimates changed. The only
change to these values is that "no key" is reported as `None` instead of C major with
confidence 0.0.

### Breaking
- `analyze_audio`, `analyze_bpm` and `analyze_key` take the config by reference:
  `analyze_audio(&samples, sr, &AnalysisConfig::default())`.
  ([section 1](MIGRATION.md#1-the-config-is-passed-by-reference))
- `AnalysisConfig` is split into `#[non_exhaustive]` groups: `preprocess`, `onset`, `tempo`
  (with `tempo.tempogram` and `tempo.legacy`), `key` and `diagnostics`; `frame_size` and
  `hop_size` stay at the top. Defaults are unchanged. Build a config from
  `AnalysisConfig::default()` and set fields; struct literals no longer compile.
  ([section 2](MIGRATION.md#2-config-fields-are-grouped))
- `AnalysisResult::key` and `KeyResult::key` are `Option<Key>`; `None` when key detection
  could not run. ([section 3](MIGRATION.md#3-key-is-an-optionkey))
- `Key::numerical()` and `Key::from_numerical()` are removed; use `alphanumeric()` or
  `open_key()`. MIGRATION.md has a function that reproduces the 1.x strings.
  ([section 4](MIGRATION.md#4-keynumerical-is-removed))
- Results: the five `metadata.tempogram_*` fields are replaced by `metadata.tempo_diagnostics`
  (the two percussive fields are gone); `metadata.onset_method_consensus` is an `Option<f32>`.
  ([section 5](MIGRATION.md#5-results-confidence-tempo-diagnostics-onset-consensus-methods))
- The `analysis`, `config` and `error` modules are private; every public type is at the crate
  root (`stratum_dsp::Key`, `stratum_dsp::TemplateSet`, ...). The `features` and
  `preprocessing` modules need the `unstable` feature.
  ([section 6](MIGRATION.md#6-import-paths-and-the-unstable-feature))
- Removed: the `ml` feature, `AnalysisError::NotImplemented`, `generate_beat_grid`,
  `HmmBeatTracker` and `BayesianBeatTracker`. ([section 7](MIGRATION.md#7-removed-items))
- `AnalysisError`, `AnalysisFlag`, `TemplateSet` and `NormalizationMethod` are
  `#[non_exhaustive]`, so a `match` on them needs a `_` arm; so are `AnalysisResult`,
  `AnalysisMetadata`, `AnalysisConfidence`, `BeatGrid` and `TempoCandidateDebug`, which can no
  longer be built with a struct literal. `KeyTemplates::get_template` returns `Option`.
  ([section 8](MIGRATION.md#8-matching-on-enums-needs-a-_-arm))

### Removed
- 18 experiment switches that were off by default, with their 28 parameters and their code.
  Each was measured on its own on the development sets (GiantSteps MTG Key, 1,159 tracks,
  default 64.3 % weighted MIREX score; MTG Tempo, 1,157 tracks, default 83.1 % Accuracy1). A
  switch had to gain at least 0.5 points to stay, and a key switch also had to stay within
  1.0 point of the default on major-key tracks; none passed
  ([details](MIGRATION.md#fields-removed-in-20)).
  - Tempo: `enable_hpss_onsets` (83.1 %, about 62 times slower per track),
    `force_legacy_bpm` (53.2 %), `enable_bpm_fusion` (83.1 %),
    `tempogram_multi_res_use_human_prior` (83.2 %), `enable_tempogram_percussive_fallback`
    (83.1 %, 5 times the wall time).
  - Key: `enable_key_frame_weighting` (60.6 %), `enable_key_hpss_harmonic` (64.66 % against
    64.35 %), `enable_key_log_frequency` (57.6 %), `enable_key_beat_synchronous` (42.5 %),
    `enable_key_multi_scale` (63.6 %), `enable_key_ensemble` (54.6 %),
    `enable_key_tuning_compensation` (64.2 %; 60.7 % on major-key tracks against 64.0 %),
    `enable_key_edge_trim` (62.6 %), `enable_key_segment_voting` (63.7 %),
    `enable_key_mode_heuristic` (53.3 %), `enable_key_hpcp_whitening` (63.1 %),
    `enable_key_hpcp_bass_blend` (64.0 %), `enable_key_minor_harmonic_bonus` (63.8 %).
- 6 config fields the pipeline never read: `center_frequency`, `enable_key_median`,
  `key_median_segment_length_frames`, `key_median_segment_hop_frames`,
  `key_median_min_segments`, `enable_ml_refinement`.
- `onset_consensus_weights`. It had no effect: the weights only set a per-cluster confidence
  that the pipeline never read. The consensus keeps the onsets found by at least 2 of the 3
  detectors, whatever the weights.
- The `ml` feature, the `ml` module and the `ort` dependency (a placeholder that did nothing),
  and `AnalysisError::NotImplemented`, which only it returned.
- The 1.x beat trackers, deprecated in 1.4.0: `generate_beat_grid`, `HmmBeatTracker`,
  `BayesianBeatTracker`; and `BeatPosition`, the type `HmmBeatTracker` returned.
- The unused `analysis::metadata::AnalysisMetadata`.
- Internal functions left without a caller by the switch removals (listed in
  [section 7](MIGRATION.md#7-removed-items) of MIGRATION.md).

### Changed
- Results report what ran. `result.confidence` holds the overall confidence (what
  `compute_confidence` returns; 1.x computed it, logged it and dropped it).
  `metadata.methods_used` names the stages that ran; in 1.x it was always the same three
  names. `metadata.onset_method_consensus` is the fraction of onset clusters found by at least
  two detectors; in 1.x it was 1.0 whenever any onset was found.
  `metadata.tempo_diagnostics.selected` records which tempo estimator set the BPM.
- An error in the legacy tempo estimator no longer fails the analysis. It is logged, and the
  tempogram estimate is used.
- Every entry point validates the config before it looks at the samples, so a bad config is
  reported first. `key.stft_frame_size` 0 or 1 and `key.stft_hop_size` 0 are now rejected by
  `validate()` (1.x raised them to 256 and 1); a `key.stft_frame_size` of 2–255 is still
  raised to 256.
- `analyze_key` never runs tempo or beat tracking (1.x did with
  `enable_key_beat_synchronous`).
- `analyze_batch --json` writes `null` as the key when there is no key and on failed rows
  (1.x wrote `"C"` and `""`), and no longer writes the `tempogram_percussive_*` keys.
- `analyze_file --json` writes `null` as the key when there is no key (1.x wrote `"C"`), no
  longer writes the `tempogram_percussive_*` keys, and limits `bpm_candidates` to
  `--bpm-candidates-top` (default 10). It is still a flat summary, not the serialized
  `AnalysisResult`.

### Added
- `AnalysisConfig::validate()`, which every entry point calls first. Besides the 1.4.1
  checks, it rejects a key STFT size below 2 or hop of 0, `onset.threshold_percentile`
  outside 0.0–1.0, negative or non-finite weights, and a non-finite
  `preprocess.silence_threshold_db`. Its errors name the field by its path.
- The `unstable` feature: makes the `features` and `preprocessing` modules public. They are
  outside semver.
- `rust-version = "1.87"` in `Cargo.toml`, the lowest version that builds, checked by a CI job.
- New at the crate root: the config groups, `TempoDiagnostics`, `TempoEstimator`,
  `AnalysisFlag`, `TempoCandidateDebug`, `TemplateSet` and `NormalizationMethod`.
- `MIGRATION.md`.

### Fixed
- `diagnostics.tempo_candidates_top_n` limits the emitted candidate list on the default path.
  With `tempo.tempogram.multi_resolution` on (the default), 1.x emitted every candidate it had
  fetched (25 at the defaults) whatever the limit. A limit above 25 could also change the BPM,
  because the ambiguity check read the longer list. The check now reads
  `max(tempo.tempogram.multi_res_top_k, 10)` candidates (25 at the defaults) whatever the
  limit.

## [1.5.0] - 2026-12-02

Tempo octave choice (v2 phase 5). No breaking API changes.

### Changed
- **Fast music is no longer reported at half speed as often.** When the tempo stage's BPM is
  below 90 and the 500–2500 Hz onsets (snare and hi-hats) repeat every half beat, the reported
  BPM is doubled and the beat grid is tracked at the doubled tempo. Drum & bass at 174 BPM is
  now reported as 174, not 87. On GiantSteps Tempo (v2 annotations) Accuracy1 rises from
  60.2 % to 71.9 %: 94 tracks fixed, 17 broken. Half-tempo errors fall from 150 to 58;
  double-tempo errors rise from 18 to 35. Estimates are never halved, and never doubled
  above `max_bpm` or when the track has no detectable rhythm. The rule was chosen on a
  development set, MTG Tempo (see the
  [phase 5 plan](https://github.com/HLLMR-VENTURES/stratum-dsp/blob/main/docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md)).
- Beat grids follow the new tempo: Ballroom beat F-measure 78.1 % → 78.8 %, GTZAN 76.9 % →
  77.0 %.

### Added
- Benchmark: MTG Tempo (tapped tempos for 1,159 MTG Key tracks, Schreiber & Müller 2018) as
  the tempo development set. `scripts/fetch_giantsteps.ps1 -Datasets mtg-tempo` fetches it at
  a pinned commit and checks its SHA-256; `--dataset mtg-tempo` runs it.

## [1.4.1] - 2026-12-02

Fixes from the 1.3.0 code review. No breaking API changes. Default BPM and key results on
GiantSteps are unchanged: key 63.6 % weighted, tempo Accuracy1 60.2 %, Accuracy2 85.6 %.

### Fixed
- **Input with no rhythm no longer reports 40 BPM.** Silence-like input that reached the
  tempogram (DC, a tone shorter than one analysis window) scored every candidate 0 and
  returned `min_bpm`. It now reports no tempo: `bpm` 0.0, as documented. A steady tone
  several seconds long can still get a BPM; that needs a separate fix.
- **`bpm_confidence` stays within 0.0–1.0.** The legacy fallback counted candidates instead of
  methods, so two comb-filter peaks counted as "two methods agree", and boosted scores up to
  2.73 reached the result. Agreement now counts distinct methods, and the reported confidence
  is capped at 1.0.
- **Invalid config values return `InvalidInput`** from every entry point instead of panicking,
  hanging or returning a wrong result: `frame_size` below 2, a BPM range that is not finite
  with `0 < min_bpm < max_bpm`, and a `bpm_resolution` that is not positive or splits the BPM
  range into more than 200,000 steps. Before, `bpm_resolution = 1e-7` looped forever and
  tried to allocate about 16 GB.
- **`NormalizationMethod::Loudness` measures integrated loudness per ITU-R BS.1770-5.** It used a
  1.68 kHz high-pass instead of K-weighting and no gating, so it did not measure LUFS. It now
  uses the K-weighting filters at any sample rate above about 3.4 kHz, 400 ms blocks with
  75 % overlap, and the -70 LUFS and -10 LU gates. It matches the EBU Tech 3341 test signals
  1–5 within 0.1 LU. The samples are measured as one channel. The default normalization
  (peak) is unchanged.
- BPM refinement keeps the result within `min_bpm`..`max_bpm`; it could land up to 3 % outside.
- Silence trimming measures the samples after the last whole frame instead of treating them as
  silent. Up to `frame_size / 2` samples (23 ms at the defaults) were dropped unseen.
- Key detection runs when the input is at least one key FFT frame long. It was gated on
  `frame_size`, so a large `frame_size` skipped key detection on short input.
- Sample rates of 60 Hz and below no longer panic in mel novelty, key tuning or key HPSS.
- Public helpers return `Err` instead of panicking or returning NaN: `compute_stft` with a hop
  of 0 or a frame size below 2, `convert_linear_to_log_frequency_spectrogram` with
  `fmin >= fmax`, and `detect_key_changes` with an overlap at least the segment length.
  `Key::from_numerical` no longer panics on non-ASCII text.
- `detect_key_changes` picks the primary key deterministically when counts tie: by summed
  confidence, then first appearance.
- `normalize` rejects non-finite samples. RMS normalization keeps peaks within
  `max_headroom_db`.
- `vote_onsets` counts each method once per cluster, and compares positions without `i32`
  overflow. `detect_energy_flux_onsets` tests a single flux value.
- `estimate_bpm_from_autocorrelation` uses the lags a short signal has instead of returning no
  candidates.
- GiantSteps benchmark: `inf` annotations are rejected, unreadable folder entries are errors,
  and a run that finds fewer than 604 key or 664 tempo tracks does not overwrite the published
  results. `scripts/fetch_giantsteps.ps1` works in folders whose path contains `[ ]`, and stops
  when an `md5` folder is empty.
- The `analyze_file` and `analyze_batch` examples stop only at end of stream and report other
  decode errors.
- Tests: 32-bit PCM fixtures decode with the right sign, and integration tests assert BPM and
  key instead of skipping when confidence is 0.

### Changed
- The benchmark and README name the key metrics more exactly. The headline 63.6 % is the
  mir_eval default, where a fifth below scores 0. MIREX has scored fifths in both directions
  since 2017; that score is 65.3 %.
- Docs: `detect_key` and the key detector module describe the default templates and scoring;
  `multi_resolution_analysis` no longer claims to validate consistency. `AnalysisResult`,
  `AnalysisMetadata`, `AnalysisFlag` and `AnalysisError` are documented as types that may
  grow; `#[non_exhaustive]` is planned for 2.0.

## [1.4.0] - 2026-12-02

Beat tracker rework, measured on a new public beat benchmark. Beat grids change; BPM and key do
not. No breaking API changes: the replaced tracker's public types are deprecated, not removed.

### Added
- Beat-tracking benchmark on Ballroom (698 excerpts, development) and GTZAN (1,000 excerpts,
  test): `scripts/fetch_beats.ps1` fetches the data, and `cargo run --release --example beats`
  scores beats and downbeats as mir_eval does (F-measure, CMLt, AMLt). Method and summary
  results are in `benchmarks/beats/`.

### Changed
- **New beat tracker.** `analyze_bpm` and `analyze_audio` now track beats with a tempo-and-phase
  state-space model (after Krebs, Böck & Widmer 2015) on the audio's onset strength. Before, they
  laid a fixed grid from the first onset at the nominal BPM. The new grid follows tempo drift and
  ramps, keeps its phase through breakdowns, and doesn't depend on whether the first onset falls
  on a beat. Beat F-measure: Ballroom 30.0 % → 78.1 %, GTZAN 26.2 % → 76.9 %.
- **Downbeats come from the audio:** beat 1 is where the kick and bass land hardest, and 3/4 is
  chosen when it fits clearly better than 4/4. Before, the first beat was taken as beat 1.
  Downbeat F-measure: Ballroom 2.4 % → 40.5 %, GTZAN 2.0 % → 35.4 %.
- **`grid_stability` now also measures whether the beats land on onsets**, not only how even
  the intervals are. Audio without a clear beat (a steady tone, noise) gets an empty grid and
  stability 0.0 instead of a regular grid, as documented for "no tempo". A BPM outside 20–300
  also gets no grid.
- Beat grids and `grid_stability` change for most inputs. BPM is unchanged. Key is unchanged
  except with `enable_key_beat_synchronous`, which aligns chroma to the new beats.

### Deprecated
- `generate_beat_grid`, `HmmBeatTracker` and `BayesianBeatTracker`: the pipeline no longer uses
  them. They still work and are removed in 2.0.

### Fixed
- The 1.x beat tracker's hidden Markov model had five tempo states that always scored the same,
  and its Viterbi pass multiplied raw probabilities until they underflowed. It is replaced (see
  Changed).

## [1.3.0] - 2026-12-01

Key detection rework, plus a public benchmark. Key results change. The API gains one enum
variant, `TemplateSet::FaraldoBraw`; code that matches `TemplateSet` exhaustively needs an arm
for it.

### Added
- Public benchmark on GiantSteps Key (604 tracks) and GiantSteps Tempo (664 tracks):
  - `scripts/fetch_giantsteps.ps1` fetches the data, md5-verified, into the git-ignored
    `.bench-data/`.
  - `cargo run --release --example giantsteps` runs it. Key is scored like mir_eval's MIREX
    weighted score; tempo with Accuracy1 and Accuracy2 at ±4 %.
  - Results and method are in `benchmarks/giantsteps/`. For 1.2.0: key 45.5 % MIREX weighted
    (30.5 % exact); tempo 60.2 % Accuracy1 and 85.6 % Accuracy2.
- Key development set: `fetch_giantsteps.ps1 -Datasets mtg-key` fetches GiantSteps MTG Key
  (1,486 tracks, no overlap with GiantSteps Key), and `--dataset mtg-key` scores it. Key
  defaults are now chosen on this set and reported on GiantSteps Key.
- Key results in the benchmark also give accuracy per reference mode (major/minor), the share
  of minor estimates, and a `key_confidence` reliability table.
- `TemplateSet::FaraldoBraw`: key profiles measured on electronic dance music (Faraldo 2017).

### Changed
- **Key detection rework.** GiantSteps Key: MIREX weighted score 45.5 % → 63.6 %, exact key
  30.5 % → 56.3 %; estimates a fifth above the true key drop from 133 to 44 of 604. New
  defaults, chosen on the development set:
  - `key_template_set`: `FaraldoBraw` (was `KrumhanslKessler`), scored by correlation.
  - HPCP peaks are taken from 25–3500 Hz (was 100–5000 Hz), which keeps the bass line.
  - `enable_key_frame_weighting` and `enable_key_segment_voting` are off: one unweighted global
    decision scored better.
- **`key_confidence` is now a calibrated probability** that the key is exactly right, fitted on
  the development set for electronic dance music. It used to stay below 0.2 and barely
  separate right from wrong answers. Fewer results now carry the "Low key detection
  confidence" warning.

### Fixed
- HPCP harmonic summation added each spectral peak to its *harmonics* (`f0·h`) instead of to
  the fundamentals it could belong to (`f0/h`). Every note's 3rd harmonic therefore credited
  the fifth above it, which pulled key estimates towards the dominant.

### Documentation
- Roadmap: key detection rework added as v2 phase 3, ahead of the beat tracker; later phases
  renumbered.
- README accuracy figures now come from the GiantSteps benchmark. The earlier private-library
  figures (87.7 % ±2 BPM, 72.1 % key) are retired. Known limitations now cover uncalibrated
  confidence scores and slow parallel analysis on Windows.
- README rewritten for 1.2: corrected repository links, key notation, configuration defaults
  and example commands; README code examples now run as doctests; accuracy and speed figures
  labelled as v1.0.0 measurements on a private library.
- `AnalysisConfig` field docs now state the actual defaults (about 20 were wrong) and mark
  fields that have no effect. Result, confidence, error and `ml` docs describe what the code
  does.
- `PIPELINE.md`, `DEVELOPMENT.md`, `CONTRIBUTING.md` and `ROADMAP.md` updated for the 1.2
  pipeline stages and the v2 roadmap. Development reports in `docs/` marked as historical.

## [1.2.0] - 2026-12-01

Internal restructuring with no change in results, plus two focused entry points.

### Added
- `analyze_bpm()` → `TempoResult`: tempo and beat grid without key detection.
- `analyze_key()` → `KeyResult`: key without tempo or beat tracking (unless
  `enable_key_beat_synchronous` is set). Both return exactly the values `analyze_audio`
  reports for the same input and config. `analyze_key` can succeed on input where
  `analyze_audio` fails in the BPM stage, since it doesn't run that stage.

### Changed
- `analyze_audio` is now a sequence of internal pipeline stages (`src/pipeline/`) instead of
  one 1,600-line function. Results are unchanged; a golden-output test (`tests/golden.rs`)
  pins them.

## [1.1.0] - 2026-11-30

Correctness release. No breaking API changes; `Key::numerical()` and `Key::from_numerical()`
are deprecated but still work. Every fix below has a regression test
(`tests/regressions_v1_1.rs` plus unit tests next to the code).

### Fixed
- **Key detection mode bias and zero confidence.** Major and minor template scores were
  normalized separately, which forced the best major and best minor key to tie at 1.0. Ties
  resolved to the major key and `key_confidence` collapsed to ~0 (reported in [#1]). The
  per-mode normalization is removed; templates were already L2-normalized.
- **Nondeterministic key results.** A "top-3 weighted vote" through a `HashMap` could only
  change the result on exact ties, where it depended on hash iteration order. Removed;
  sorting is now stable and deterministic.
- **BPM precision.** The autocorrelation tempogram truncated the beat period to a whole number
  of novelty frames, worth several BPM near 128–175 (e.g. 128 → 127.0, 140 → 139.85, [#1]).
  A new refinement stage (`features::period::refine`) searches ±3 % around the chosen tempo
  using harmonic phase coherence over the whole track, and reports the nearest whole BPM
  when it fits essentially as well. The tempo family (e.g. 87 vs 174) is never changed.
- **Beat grid shifted by leading silence.** Beat times were relative to the silence-trimmed
  audio, so every beat was early by the length of the trimmed intro. Times are now relative
  to the start of the audio passed to `analyze_audio`.
- **Beat grid ~35 ms early.** Onsets were stamped at the start of the analysis frame in which a
  transient first appeared (`frame_size - hop_size` samples early). A new phase-alignment stage
  (`features::beat_tracking::phase`) measures the offset against a fine energy envelope and
  shifts the grid; residual error on click tracks is ~1.5 ms.
- **Panics on NaN.** `partial_cmp().unwrap()` sorts replaced with `total_cmp` throughout, and
  `analyze_audio` now returns `AnalysisError::InvalidInput` for NaN/infinite samples.
- `metadata.algorithm_version` reported `"0.1.0-alpha"`; it now reports the crate version.

### Added
- `Key::alphanumeric()` / `Key::from_alphanumeric()`: the number-and-letter key wheel used by
  most DJ software (C major = `8B`, A minor = `8A`; same number = relative major/minor).
- `Key::open_key()` / `Key::from_open_key()` (Open Key: C major = `1d`, A minor = `1m`).

### Deprecated
- `Key::numerical()` / `Key::from_numerical()`: non-standard wheel numbering (major keys are
  lettered `A` and C major is `1A`). Use `Key::alphanumeric()` / `Key::from_alphanumeric()`
  or `Key::open_key()` / `Key::from_open_key()`.

### Changed
- **Dependencies:** `symphonia`, `rayon` and `serde_json` were never used by the library and
  are now dev-dependencies (examples only). The library's runtime dependencies are `rustfft`,
  `serde` and `log` (plus `ort` with the `ml` feature). This removes the Symphonia 0.5
  constraint for downstream crates.
- `metadata.duration_seconds` is now documented as the duration *after* silence trimming
  (its existing behaviour); beat-grid docs state that times are relative to the input audio.
- Crate metadata: repository URL points at `HLLMR-VENTURES/stratum-dsp`; development folders
  (`docs/`, `validation/`, `archive/`, ...) are excluded from the published package.

## [1.0.0] - 2025-12-18

### Production Ready
- **BPM Detection**: 87.7% accuracy (±2 BPM) on 155 verified Beatport/ZipDJ tracks
- **Key Detection**: 72.1% accuracy (exact match vs ground truth, matches Mixed In Key performance)
- **Beat Grid**: HMM-based tracking with stability scoring
- **Performance**: ~200ms per 3-minute track, 21 tracks/sec batch throughput (7.7× speedup)

### Core Features
- **Tempogram BPM** (Grosche et al. 2012): FFT + autocorrelation tempogram with multi-resolution escalation
- **Krumhansl-Kessler key detection**: Chroma-based analysis with HPSS preprocessing and circle-of-fifths weighting
- **Confidence scoring**: Comprehensive confidence metrics for all analysis components
- **Parallel batch processing**: CPU-1 workers default for high-throughput library scans

### Validation
- 155 real-world DJ tracks (Beatport, ZipDJ) with verified ground truth
- Full validation results documented in `docs/progress-reports/PHASE_1F_VALIDATION.md`
- Reference baseline: Mixed In Key achieves 98.1% ±2 BPM and 72.1% key accuracy on same dataset

### API
```rust
use stratum_dsp::{analyze_audio, AnalysisConfig};

let result = analyze_audio(&samples, 44100, AnalysisConfig::default())?;
println!("BPM: {:.1} | Key: {} ({})", 
    result.bpm, 
    result.key.name(), 
    result.key.numerical()
);
```

### Documentation
- Complete pipeline documentation (`PIPELINE.md`)
- Validation reports and benchmarks
- Literature reviews for all algorithms
- Development and contribution guides

---

## Pre-1.0.0 development notes

> This section was headed `[Unreleased]` and sat below the 1.0.0 entry. Everything in it
> shipped in 1.0.0 or earlier; the heading was renamed so it no longer reads as pending work.
> The "Planned" items are superseded by [`ROADMAP.md`](ROADMAP.md).

### Planned
- Phase 2 ML refinement (feature-gated `ml`)
- Key detection improvements (harmonic-only chroma, better aggregation)

### Added
- `examples/analyze_batch.rs`: parallel batch processing (CPU-1 workers default)
- `docs/progress-reports/PHASE_1F_BENCHMARKS.md`: batch throughput + outlier analysis
- `CONTRIBUTING.md`: contributor guidelines and development workflow
- Validation tooling cleanup:
  - `validation/tools/` (run scripts) and `validation/analysis/` (post-run analysis)
  - `validation/_id3.py`, `validation/_keys.py`: shared ID3/key parsing utilities
  - `validation/tools/build_hllmr_metadata.py`: GT snapshot tool for real-world DJ tracks
- `archive/`: archived "construction debris" not compiled as part of the crate

### Changed
- **README.md**: Major update with validation results table, performance benchmarks, known limitations
- Documentation: top-level docs focus on the current pipeline and canonical workflows
- Defaults: HPSS percussive tempogram fallback is opt-in (avoids multi-second outliers)
- Key detection: Fixed Krumhansl-Kessler template alignment (canonical profiles + L2 normalization)
  - Minor keys now correctly detected (was previously biased toward major)
  - Key accuracy improved from 1.5% to 72.1% vs GT

### Removed
- Unused dependencies: `ndarray`, `ndarray-linalg`
- Unimplemented public IO stubs moved out of the crate (archived under `archive/`)

[Unreleased]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v2.2.1...HEAD
[2.2.1]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v2.2.0...v2.2.1
[2.2.0]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v2.1.0...v2.2.0
[2.1.0]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v2.0.0...v2.1.0
[2.0.0]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v1.5.0...v2.0.0
[1.5.0]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v1.4.1...v1.5.0
[1.4.1]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v1.4.0...v1.4.1
[1.4.0]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v1.3.0...v1.4.0
[1.3.0]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/HLLMR-VENTURES/stratum-dsp/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/HLLMR-VENTURES/stratum-dsp/releases/tag/v1.0.0
[#1]: https://github.com/HLLMR-VENTURES/stratum-dsp/issues/1

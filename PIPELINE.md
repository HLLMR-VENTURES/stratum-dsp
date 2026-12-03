# Stratum DSP - Processing Pipeline

This document describes the runtime processing flow and decision points of `stratum-dsp` as
of 2.0. It covers:

- what happens, and in which order, inside `analyze_audio()`, `analyze_bpm()` and `analyze_key()`
- why particular branches and fallbacks exist
- where the legacy (onset-list) BPM estimator fits in
- which files implement each stage

> Source of truth: the entry points in `src/lib.rs` and the stage functions in `src/pipeline/`.
> If this document and the code disagree, the code is right; please open an issue.

Defaults quoted below are those of `AnalysisConfig::default()` (`src/config.rs`). Config fields
are named by their path from `AnalysisConfig`, for example `tempo.min_bpm`.

---

## Entry points and stages

Each public entry point is a sequence of internal stage functions (`src/pipeline/`, private to
the crate):

| Stage | Function | File | `analyze_audio` | `analyze_bpm` | `analyze_key` |
|---|---|---|---|---|---|
| Validate the config | `AnalysisConfig::validate` | `src/config.rs` | yes | yes | yes |
| Check samples, normalize, trim | `preprocess` | `src/pipeline/preprocess.rs` | yes | yes | yes |
| Energy-flux onsets | `detect_onsets` | `src/pipeline/onsets.rs` | yes | yes | no |
| STFT magnitudes | `magnitude_spectrogram` | `src/pipeline/spectrogram.rs` | yes | yes | yes |
| Onset consensus, tempo, refinement | `estimate_tempo` | `src/pipeline/tempo.rs` | yes | yes | no |
| Tempo octave, beat grid | `track_beats` | `src/pipeline/beats.rs` | yes | yes | no |
| Key | `detect_key` | `src/pipeline/key.rs` | yes | no | yes |
| Warnings and flags | `confidence_warnings` | `src/pipeline/report.rs` | yes | no | no |

Because the same stage functions run with the same inputs, `analyze_bpm` and `analyze_key`
return exactly the values `analyze_audio` reports in the matching fields. `tests/golden.rs`
pins the output of all three.

All stages work in **trimmed-audio time**. The entry points shift beat-grid times back to the
time of the audio the caller passed in (`pipeline::shift_grid`) before returning.

---

## High-level flow (`analyze_audio`)

```text
analyze_audio(samples, sample_rate, &config)
  ├─ Config validation (AnalysisConfig::validate)
  ├─ Sample validation
  ├─ Preprocessing
  │   ├─ Normalization (Peak/RMS/LUFS)
  │   └─ Silence detection + trim
  ├─ Energy-flux onsets (on samples)
  ├─ STFT magnitudes (shared by onset consensus and tempo; key too if key.stft_override is off)
  ├─ Tempo
  │   ├─ Onset consensus (energy flux + spectral flux + HFC) -> onsets for legacy BPM
  │   ├─ Tempogram BPM (primary)
  │   │   ├─ Novelty curves (full band, low/mid/high bands, log-mel)
  │   │   ├─ FFT tempogram + autocorrelation tempogram
  │   │   ├─ No periodicity in the novelty -> no tempo (BPM 0.0, no legacy fallback)
  │   │   ├─ Candidate folding + scoring + preferred-range gating
  │   │   └─ Multi-resolution escalation when the estimate is ambiguous
  │   ├─ Legacy onset-list BPM (runs too; used only if the tempogram gives no estimate)
  │   └─ BPM refinement (±3%, never changes the tempo family)
  ├─ Beat tracking (onset strength, tempo/phase state space, tempo octave, downbeats)
  ├─ Key detection (key-only STFT, harmonic mask, HPCP, templates, calibrated confidence)
  ├─ Methods list (metadata.methods_used)
  ├─ Warnings and flags
  ├─ Shift beat grid to input time
  └─ Confidence scoring (stored in result.confidence)
```

---

## 0) Validation

### 0.1 Config

**File**: `src/config.rs` (`AnalysisConfig::validate`)

Every entry point calls `config.validate()` first, before it looks at the samples. It returns
`AnalysisError::InvalidInput`, with a message naming the field by its path, for:

- `frame_size` below 2, `hop_size` 0, `key.stft_frame_size` below 2 or `key.stft_hop_size` 0
- a BPM range that is not finite with `0 < tempo.min_bpm < tempo.max_bpm`
- a `tempo.bpm_resolution` that is not finite and positive, is too small to change
  `tempo.max_bpm` in `f32`, or splits the range into more than 200,000 steps
- `onset.threshold_percentile` outside 0.0–1.0
- a negative or non-finite `tempo.tempogram` weight
- a non-finite `preprocess.silence_threshold_db`

### 0.2 Samples

**File**: `src/pipeline/preprocess.rs`

- **Empty samples** → `AnalysisError::InvalidInput("Empty audio samples")`
- **sample_rate == 0** → `AnalysisError::InvalidInput("Invalid sample rate")`
- **NaN or infinite sample** → `AnalysisError::InvalidInput("Non-finite sample ...")`

---

## 1) Preprocessing

### 1.1 Normalization

**Files**: `src/pipeline/preprocess.rs`, `src/preprocessing/normalization.rs`

- Applied to a working copy of the samples when `preprocess.normalize` is true (default).
- Method: `preprocess.normalization` (default: Peak).
- LUFS target: **-14 LUFS**, 1 dB max headroom.

### 1.2 Silence detection + trimming

**Files**: `src/pipeline/preprocess.rs`, `src/preprocessing/silence.rs`

Runs when `preprocess.trim_silence` is true (default).

**Key parameters**:
- `threshold_db = preprocess.silence_threshold_db` (default: -40 dB)
- `min_duration_ms = 500`
- `frame_size = config.frame_size`

The length of leading silence removed is kept as `trim_offset_seconds` and added back to
beat-grid times at the end.

### Decision points

- If trimming removes everything → `AnalysisError::ProcessingError("Audio is entirely silent after trimming")`

---

## 2) Onset detection

Onsets are computed in two layers:

1. **Energy flux on samples** (always computed): `detect_energy_flux_onsets(...)` in
   `src/features/onset/energy_flux.rs`, called from `src/pipeline/onsets.rs`.
2. **Multi-detector consensus** (default: on, `onset.consensus`), run inside the tempo
   stage (`src/pipeline/tempo.rs`) when the STFT is non-empty. It combines:
   - energy flux (samples)
   - spectral flux (STFT): `src/features/onset/spectral_flux.rs`
   - HFC (STFT): `src/features/onset/hfc.rs`

   Voting: `vote_onsets(...)` in `src/features/onset/consensus.rs`, with equal weights.
   The pipeline keeps the onsets found by at least 2 detectors (`voted_by >= 2`), or all
   clustered onsets when none are, sorted by time. The weights only set each cluster's
   `confidence`, which the pipeline doesn't read, so they are not configurable.

**Output** (inside the tempo stage):
- `onsets_for_legacy: Vec<usize>` (sample indices)

It starts as the energy-flux onsets and is replaced by the consensus result when it has any.
(Until 1.3 the same onsets also fed beat tracking; since 1.4.0 the beat tracker computes its
own onset strength.)

### Notes

- Consensus clusters onsets within `onset.consensus_tolerance_ms` (default: 50 ms) and records
  which detectors agreed. The fraction of clusters found by at least two detectors is reported
  as `metadata.onset_method_consensus` (`None` when consensus did not run).
- Selection policy:
  - prefer onsets confirmed by **≥2 methods**
  - if none are, use the full clustered set (≥1 method)
  - if consensus fails or yields nothing, keep the energy-flux onsets
- Tempogram BPM estimation does **not** use these onsets. It works on novelty curves derived
  from the STFT. The onsets feed the legacy BPM estimator.

---

## 3) BPM estimation

**File**: `src/pipeline/tempo.rs` (`estimate_tempo`)

### 3.1 STFT magnitude spectrogram

**Function**: `compute_stft(samples, frame_size, hop_size)` in
`src/features/chroma/extractor.rs`, called from `src/pipeline/spectrogram.rs`.

The STFT (default 2048-point frames, hop 512) is computed once and shared by onset consensus
and the tempogram. Key detection uses it only when `key.stft_override` is off; by default it
computes its own 8192-point STFT (section 5).

### Decision point

- If the STFT has no frames → log a warning; tempo falls back to the legacy estimator.

### 3.2 Tempogram BPM estimation (primary path)

**Entry points**: `estimate_bpm_tempogram*` in `src/features/period/tempogram.rs`

#### 3.2.1 Novelty curves

**File**: `src/features/period/novelty.rs`

- Spectral flux, energy flux and HFC novelty, combined with weights
  `tempo.tempogram.novelty_w_{spectral,energy,hfc}` (default: 0.30 / 0.35 / 0.35).
- Conditioning: local-mean subtraction + half-wave rectification, light smoothing,
  normalization.
- **Band fusion** (`tempo.tempogram.band_fusion`, default on): novelty and tempograms are also
  computed for low/mid/high frequency bands. By default (`tempo.tempogram.band_seed_only`) the
  bands only propose candidates; final scoring stays full-band.
- **Log-mel novelty** (`tempo.tempogram.mel_novelty`, default on): a SuperFlux-style log-mel
  novelty curve adds candidates and consensus support.

#### 3.2.2 Two periodicity representations

**FFT tempogram**: `src/features/period/tempogram_fft.rs`
- Mean removal + Hann window, FFT, frequency bins mapped to BPM.

**Autocorrelation tempogram**: `src/features/period/tempogram_autocorr.rs`
- For each BPM hypothesis, scores autocorrelation at the matching lag.

#### 3.2.3 Candidate generation + metrical-level folding

**File**: `src/features/period/tempogram.rs`

- The candidate family includes T, T/2, 2T, T/3, 3T, 2T/3 and 3T/2.
- Seeds are the top peaks of both tempograms (and of the band/mel tempograms when enabled).

#### 3.2.4 Preferred tempo range

**File**: `src/features/period/tempogram.rs`

- Preferred range: **60–180 BPM**. This is a soft prior, not a clamp; the search range is
  `min_bpm`..`max_bpm` (default 40–240).
- Scores outside the preferred range are reduced.
- **Tempo-octave folding gate**: if the best candidate is above 180 BPM, it is compared with
  its half. It folds to half unless the >180 candidate is clearly stronger in **both** the FFT
  and the autocorrelation evidence.

#### 3.2.5 Output

A `BpmEstimate` with:
- `bpm`
- `confidence` (separation between the best and runner-up candidates)
- `method_agreement`

#### 3.2.6 Multi-resolution escalation

**Files**:
- `src/features/period/multi_resolution.rs` (multi-resolution tempogram)
- `src/pipeline/tempo.rs` (gating and acceptance)

**Why**: the dominant failure mode is metrical-level ambiguity (T vs 2T vs T/2). Recomputing
the STFT at several hop sizes helps tell these apart.

**What happens** (when `tempo.tempogram.multi_resolution` is on, the default):
- A base estimate is always computed at the configured hop size (default 512).
- If the base estimate looks ambiguous (a competing tempo-family candidate, weak confidence, or
  a tempo in a known trap range), the stage escalates:
  - recompute STFT magnitudes at hop sizes **{256, 512, 1024}**
  - run the tempogram at each
  - fuse candidates with a cross-resolution score and decide between T and its family members

**Safety rule**: multi-resolution never promotes an in-range tempo to an extreme one (e.g.
120 → 240). It corrects folding errors; it doesn't create them.

Whether escalation was considered and whether its result was used are reported in
`metadata.tempo_diagnostics.multi_res_triggered` and `multi_res_used`.

**Knobs** (`tempo.tempogram`, and `analyze_file` CLI flags):
- `multi_resolution` (`--no-tempogram-multi-res` to disable)
- `multi_res_top_k` (`--multi-res-top-k N`)
- `multi_res_w512`, `multi_res_w256`, `multi_res_w1024`
- `multi_res_structural_discount`
- `multi_res_double_time_512_factor`
- `multi_res_margin_threshold`

### 3.3 Legacy BPM estimation (fallback path)

**Entry point**: `estimate_bpm` / `estimate_bpm_with_guardrails` in `src/features/period/mod.rs`

Components:
- Autocorrelation of an onset-list-derived signal: `src/features/period/autocorrelation.rs`
- Comb filterbank scoring: `src/features/period/comb_filter.rs`
- Candidate filtering and merging: `src/features/period/candidate_filter.rs`

With `tempo.legacy.guardrails` (default on), legacy candidates get confidence multipliers
by tempo range (preferred 72–168, soft 60–210, extreme outside that) so extreme tempos rarely
win.

It runs whenever there are at least two onsets (`legacy_estimate` in `src/pipeline/tempo.rs`).
If it returns an error, the error is logged as a warning and the analysis goes on without a
legacy estimate. (Before 2.0 such an error failed the whole analysis.)

### 3.4 BPM refinement

**File**: `src/features/period/refine.rs` (`refine_bpm_within`), called at the end of `estimate_tempo`.

The tempogram works in whole novelty frames, which costs precision at high tempos. Refinement
searches ±3% around the chosen BPM using harmonic phase coherence over the whole track, and
reports the nearest whole BPM when it fits about as well. It never changes the tempo family
(e.g. 87 vs 174).

### Decision points for BPM estimation

**Tempogram used when**:
- the STFT has frames and the tempogram estimation succeeds.

**Legacy used when**:
- the STFT is empty, **or**
- the tempogram estimation returns an error,

and the legacy estimator found a tempo.

**If both fail**: `bpm = 0.0`, `bpm_confidence = 0.0`; a warning is recorded in metadata.

The estimate that set the BPM is recorded in `metadata.tempo_diagnostics.selected`
(`TempoEstimator::Tempogram` or `TempoEstimator::LegacyTempo`; `None` without a tempo).

### Optional modes (A/B testing and tuning)

- **Skip preprocessing**: `preprocess.normalize = false`, `preprocess.trim_silence = false`
  (CLI: `--no-preprocess`)
- **Skip onset consensus**: `onset.consensus = false` (CLI: `--no-onset-consensus`)
- **Skip multi-resolution**: `tempo.tempogram.multi_resolution = false`
  (CLI: `--no-tempogram-multi-res`)
- **Emit tempo candidates**: `diagnostics.emit_tempo_candidates = true` (CLI:
  `--bpm-candidates`) fills `metadata.tempo_diagnostics.candidates` with the
  `diagnostics.tempo_candidates_top_n` (default 10) highest-scoring tempogram candidates,
  best first.

2.0 removed the tempo switches that were off by default (HPSS onsets, forced legacy BPM, BPM
fusion, the multi-resolution human prior and the HPSS percussive fallback). None raised
Accuracy1 on MTG Tempo; the figures are in [`MIGRATION.md`](MIGRATION.md#fields-removed-in-20).

---

## 4) Beat tracking

**Files**: `src/pipeline/beats.rs` (`track_beats`), `src/features/beat_tracking/state_space.rs`

**Inputs**: the trimmed samples and the BPM from section 3.

**Steps** (since 1.4.0; settings chosen on the Ballroom development set, see
[`benchmarks/beats/`](benchmarks/beats/README.md)):
1. **Onset strength** (`onset_strength`): its own STFT with a hop of `round(sample_rate / 100)`
   samples (about 100 frames per second; the exact rate, for example 99.77 at 22.05 kHz, is
   used for every frame-to-time conversion), a Hann window of the power of two nearest 46 ms
   (2048 samples at 44.1 and 48 kHz, 1024 at 22.05 kHz), log-magnitude in log-spaced bands
   (12 per octave, 30 Hz–16 kHz), SuperFlux (each band compared with the maximum of its
   neighbours in the previous frame). It also keeps one curve per band group: below 150 Hz
   (used for downbeats), 150–500 Hz, 500–2500 Hz (used for the tempo octave) and from
   2500 Hz.
2. **Tempo and phase** (`track`): a hidden Markov model whose states are (beat period in
   frames, position in the beat), after Krebs, Böck & Widmer (2015).
   - Periods cover ±10 % around the BPM, so the grid stays in the reported tempo family.
     BPMs outside 20–300 get no grid.
   - The period may change only at a beat, with probability falling off as
     `exp(-1000·|τ'/τ − 1|)`.
   - The first 1/16 of each beat's positions score the onset strength; the rest score its
     complement. Onset strength is floored at 1/16, so passages without onsets (a breakdown)
     don't favour any tempo.
   - Viterbi decoding in the log domain.
3. **Tempo octave** (`octave::choose`, `src/features/period/octave.rs`; since phase 5, chosen
   on the MTG Tempo development set, see the
   [phase 5 plan](https://github.com/HLLMR-VENTURES/stratum-dsp/blob/main/docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md)). Only when
   step 2 found a rhythm (onset evidence at least 1.1, see step 6). If the BPM from
   section 3 is below 90, its double is within `max_bpm`, and the 500–2500 Hz curve (snare
   and hi-hats) repeats every half beat, the BPM is doubled and step 2 runs again at the
   doubled tempo.
   - Periodicity: remove a 1 s moving average, half-wave rectify, scale to unit RMS, then
     the autocorrelation at half a beat (the best within ±2 % of the lag). Doubled when above
     0.42.
   - The doubled tempo is kept only if its beats also have onset evidence of at least 1.1.
   - The reported BPM (`analyze_audio`, `analyze_bpm`) is the BPM after this step. It is never
     halved.
4. **Beat times**: the strongest onset in each decoded beat window, refined to a fraction of a
   frame; then each time is replaced by a straight-line fit over 4 beats either side (removes
   frame jitter, keeps tempo ramps); then +10 ms, because onset strength peaks before the
   transient's centre. Beats at or after the end of the audio are dropped.
5. **Downbeats** (`bar_phase`): for 4/4 and 3/4, every bar phase is scored by the mean
   low-band onset strength on its beats (kick and bass land on beat 1). 3/4 is chosen only if
   it fits 30 % better than 4/4. Every 4th (or 3rd) beat from that phase is a downbeat and starts
   a bar.
6. **Onset evidence and grid stability.** Evidence is the onset strength at the decoded beats
   divided by the onset strength everywhere (both as ±2-frame local maxima): about 1 when the
   beats are not on onsets, about 2 on typical music.
   - Below 1.1 the grid is empty and stability is 0.0 (no clear rhythm).
   - Otherwise stability is the beat-interval regularity before smoothing,
     `1 / (1 + coefficient of variation)`, times the evidence mapped linearly from 1.1 (0) to
     1.5 (1).

The 1.x onset-list tracker (`generate_beat_grid`, `HmmBeatTracker`, `BayesianBeatTracker`)
was removed in 2.0. The v1.1 phase alignment (`phase.rs`) is still in the crate but the
pipeline doesn't use it.

### Decision points

- BPM is 0, not finite, or outside 20–300 → empty grid, stability 0.0
- Too little audio for an onset-strength curve, or onset evidence below 1.1 → empty grid,
  stability 0.0

---

## 5) Key detection

**Files**: `src/pipeline/key.rs` (`detect_key`), `src/features/chroma/`, `src/features/key/`

Default path:

1. **Key-only STFT** (`key.stft_override`, default on): `key.stft_frame_size`-point frames
   (default 8192), hop `key.stft_hop_size` (default 512), for finer pitch resolution than the
   shared 2048-point STFT. With `key.stft_override` off, the shared STFT is used.
2. **Percussion suppression**, first enabled of:
   - harmonic soft mask from time smoothing (`key.harmonic_mask`, default **on**;
     `harmonic_spectrogram_time_mask`)
   - plain time smoothing (`key.spectrogram_time_smoothing`, default on)
3. **Pitch-class features**:
   - **HPCP** (`key.hpcp`, default **on**): spectral peaks between 25 and 3500 Hz;
     each peak also credits the fundamentals it could be a harmonic of (`f0/2`, `f0/3`, ...)
     (`extract_hpcp_from_spectrogram_with_options_and_energy` in
     `src/features/chroma/extractor.rs`)
   - otherwise STFT-bin chroma (`extract_chroma_from_spectrogram_with_options_and_energy`)
4. Optional sharpening (`key.chroma_sharpening_power` > 1; default 1.0, off), then temporal
   smoothing over 5 frames.
5. **Template matching** (`detect_key` in `src/features/key/detector.rs`): the chroma frames
   are summed and scored against all 24 templates.

   Templates: `key.templates`, default `FaraldoBraw` since 1.3.0: Faraldo's profiles for
   electronic dance music, mean-centred so the score ranks keys as Pearson correlation does.
6. Key clarity (`src/features/key/key_clarity.rs`).
7. **Key confidence**: the Pearson correlation between the summed chroma and the chosen key's
   template, mapped through a logistic curve fitted on the GiantSteps MTG Key development set.
   It estimates the probability that the key is exactly right (`calibrated_key_confidence` in
   `src/pipeline/key.rs`).

2.0 removed the key switches that were off by default (HPSS harmonic part, log-frequency
spectrogram, tuning compensation, beat-synchronous chroma, edge trimming, frame weighting,
ensemble, multi-scale and segment voting, mode heuristic, minor harmonic bonus, HPCP whitening
and bass blend). Each scored lower than the default on GiantSteps MTG Key; the figures are in
[`MIGRATION.md`](MIGRATION.md#fields-removed-in-20).

The 1.3.0 defaults were chosen on GiantSteps MTG Key and are reported on GiantSteps Key; see
[`benchmarks/giantsteps/`](benchmarks/giantsteps/README.md).

### Decision points

- Fewer samples than the key FFT size (`key.stft_frame_size`, at least 256, with
  `key.stft_override`; otherwise `frame_size`) → skip key detection; key is `None` with 0
  confidence and clarity
- Chroma extraction or key detection fails → key is `None` with 0 confidence (not fatal)

---

## 6) Result assembly + confidence scoring

**Files**:
- `src/lib.rs` (assembly)
- `src/pipeline/report.rs` (warnings and flags)
- `src/analysis/result.rs`, `src/analysis/confidence.rs`

### Warnings and flags

`confidence_warnings` records a warning in `metadata.confidence_warnings` for:
- BPM detection failed (bpm == 0)
- grid stability < 0.5
- key confidence < 0.3
- key clarity < 0.2 (also adds `AnalysisFlag::WeakTonality`)

### Methods list

`metadata.methods_used` names the stages that ran, in pipeline order:

| Name | When |
|---|---|
| `onset_consensus` | onset consensus produced a value (`metadata.onset_method_consensus`) |
| `legacy_tempo` | the legacy tempo estimator ran (two or more onsets) |
| `tempogram` | the tempogram tempo estimator ran (the STFT has frames) |
| `multi_resolution` | the multi-resolution tempogram result was used |
| `octave_doubling` | the tempo octave choice doubled the BPM |
| `state_space_beats` | the beat grid is not empty |
| `hpcp` / `chroma` | key detection extracted HPCP or chroma, by `key.hpcp` |
| `key_templates` | a key was found |

Which tempo estimate set the BPM is in `metadata.tempo_diagnostics.selected`.

### Confidence

`compute_confidence(&result)` (`src/analysis/confidence.rs`) is called after assembly. Its
output is stored in `result.confidence` and logged at debug level.

---

## Where the legacy BPM methods fit

The legacy estimator is a **fallback branch** of the tempo stage:

```text
Tempogram path (primary)
  ├─ STFT magnitudes
  ├─ novelty -> tempograms -> fold/score/select (-> multi-resolution if ambiguous)
  └─ bpm

Legacy path (always runs with two or more onsets; used if the tempogram fails, but not when
it finds no rhythm)
  ├─ onset list (consensus or energy flux)
  ├─ autocorrelation + comb filterbank + merge (+ guardrails)
  └─ bpm

Either path -> BPM refinement
```

The legacy estimator's result is used only as a fallback. Its errors are logged and don't fail
the analysis.

---

## Validation + A/B testing

### CLI example (used by the validation harness)

**Binary**: `examples/analyze_file.rs`

```text
cargo run --release --features decode --example analyze_file -- --json <audio_file>
```

Run it without arguments to list the flags; most `AnalysisConfig` fields have one.

### FMA validation harness

**Docs**: `validation/README.md`
**Scripts**:
- `python -m validation.tools.prepare_test_batch`
- `python -m validation.tools.run_validation`
- `python -m validation.analysis.analyze_results`

---

## Appendix: module map

The `features` and `preprocessing` modules are private unless the crate is built with the
`unstable` feature.

| Stage | Pipeline file | Algorithm entry points | Algorithm files |
|---|---|---|---|
| Config validation | — | `AnalysisConfig::validate` | `src/config.rs` |
| Preprocessing | `src/pipeline/preprocess.rs` | `normalize`, `detect_and_trim` | `src/preprocessing/*` |
| Onsets | `src/pipeline/onsets.rs`, `src/pipeline/tempo.rs` | `detect_energy_flux_onsets`, `vote_onsets` | `src/features/onset/*` |
| STFT | `src/pipeline/spectrogram.rs` | `compute_stft` | `src/features/chroma/extractor.rs` |
| BPM (primary) | `src/pipeline/tempo.rs` | `estimate_bpm_tempogram*`, `multi_resolution_tempogram_from_samples` | `src/features/period/{novelty,tempogram*,multi_resolution}.rs` |
| BPM (legacy) | `src/pipeline/tempo.rs` | `estimate_bpm` | `src/features/period/{autocorrelation,comb_filter,candidate_filter}.rs` |
| BPM refinement | `src/pipeline/tempo.rs` | `refine_bpm_within` | `src/features/period/refine.rs` |
| Tempo octave | `src/pipeline/beats.rs` | `choose` | `src/features/period/octave.rs` |
| Beat grid | `src/pipeline/beats.rs` | `onset_strength`, `track`, `bar_phase` | `src/features/beat_tracking/state_space.rs` |
| Key | `src/pipeline/key.rs` | `harmonic_spectrogram_time_mask`, `extract_hpcp_from_spectrogram_with_options_and_energy`, `detect_key` | `src/features/chroma/*`, `src/features/key/*` |
| Warnings | `src/pipeline/report.rs` | `confidence_warnings` | — |
| Methods list, assembly | `src/lib.rs` | `analyze_audio` | `src/analysis/result.rs` |
| Confidence | `src/lib.rs` | `compute_confidence` | `src/analysis/confidence.rs` |

---

## Appendix: debugging guide

The log output shows which path the pipeline took and why. The library logs through the `log`
crate; your program needs a logger (e.g. `env_logger`) to see it.

### Enable debug logging

With the example binary:

```text
cargo run --release --features decode --example analyze_file -- <audio_file> --debug --json
```

In your own program using `env_logger`, set `RUST_LOG=debug` before running it.

### Key log messages, by stage

#### Preprocessing

- **Invalid config or empty/invalid input**: early exit before any DSP work.
- **"Audio is entirely silent after trimming"**: trimming removed everything (hard error).

#### Onset detection

- **"Detected {N} onsets using energy flux"**: if `N` is very small (0–1), the legacy BPM
  fallback (if needed) may fail.
- **"Onset consensus: chosen …"**: how many consensus onsets went to the legacy BPM estimator.

#### BPM estimation (tempogram)

- **"Could not compute STFT for tempogram"**: the tempogram can't run; legacy fallback.
- **"Legacy tempo estimation failed, continuing without it: …"**: the legacy estimator returned
  an error; the analysis goes on without it.
- **"Tempogram BPM detection failed: …"**: the tempogram errored; legacy fallback.
- **`No tempo: novelty periodicity … below 0.02`**: the novelty curve does not repeat at any
  lag in the BPM range (a steady tone: only its start and end are onsets). BPM is 0.0, with
  no legacy fallback.
- **`Tempogram metrical selection: chosen …`**: chosen tempo and its FFT/autocorrelation
  evidence.
- **`Tempo-octave fold applied: … -> …`**: a >180 BPM candidate was folded to half.
- **"ambiguity signals: …"**: why multi-resolution escalation was or wasn't triggered.
- **"BPM refinement: … -> …"**: the refinement step changed the BPM.

#### Beat tracking

- **"Skipping beat tracking: BPM=…"**: no BPM, so the grid is empty.
- **"No beat grid: onset evidence … below 1.1"**: the decoded beats don't land on onsets more
  than other frames do, so there is no rhythm to report.
- **"Tempo octave: … -> … BPM (half-beat periodicity …)"** / **"Tempo octave: keeping …"**:
  the octave choice and the 500–2500 Hz periodicity at half a beat (doubled above 0.42).
- **"Beat grid: … beats, … downbeats (N/4 time), stability=…"**: the decoded grid and the
  meter chosen for downbeats. Stability near 1.0 means steady beat intervals.

#### Key detection

- **"Skipping key detection: insufficient samples …"**: input shorter than one key FFT frame.
- **"Detected key: … confidence … clarity …"**: low clarity often means ambiguous tonality.

### Common "what happened?" cases

- **BPM ≈ 200 when the true tempo is ≈ 100**: double-time error. Look for
  `Tempo-octave fold applied`, the multi-resolution logs, and `Tempo octave:` (a slow estimate
  doubled by the beat stage).
- **BPM ≈ 87 when the true tempo is ≈ 174**: half-time error. `Tempo octave: keeping …` shows
  the half-beat periodicity that was too low to double it.
- **Many results pinned near the minimum BPM**: weak novelty periodicity plus strong priors;
  check the novelty and STFT settings.
- **Frequent legacy fallback**: the STFT may be empty (very short clips) or the tempogram is
  erroring; check the STFT and tempogram logs.

# Stratum DSP - Processing Pipeline

This document describes the runtime processing flow and decision points of `stratum-dsp` as
of v1.2. It covers:

- what happens, and in which order, inside `analyze_audio()`, `analyze_bpm()` and `analyze_key()`
- why particular branches and fallbacks exist
- where the legacy (onset-list) BPM estimator fits in
- which files implement each stage

> Source of truth: the entry points in `src/lib.rs` and the stage functions in `src/pipeline/`.
> If this document and the code disagree, the code is right; please open an issue.

Defaults quoted below are those of `AnalysisConfig::default()` (`src/config.rs`).

---

## Entry points and stages

Each public entry point is a sequence of internal stage functions (`src/pipeline/`, private to
the crate):

| Stage | Function | File | `analyze_audio` | `analyze_bpm` | `analyze_key` |
|---|---|---|---|---|---|
| Validate, normalize, trim | `preprocess` | `src/pipeline/preprocess.rs` | yes | yes | yes |
| Energy-flux onsets | `detect_onsets` | `src/pipeline/onsets.rs` | yes | yes | only if beat-synchronous key |
| STFT magnitudes | `magnitude_spectrogram` | `src/pipeline/spectrogram.rs` | yes | yes | yes |
| Onset consensus, tempo, refinement | `estimate_tempo` | `src/pipeline/tempo.rs` | yes | yes | only if beat-synchronous key |
| Tempo octave, beat grid | `track_beats` | `src/pipeline/beats.rs` | yes | yes | only if beat-synchronous key |
| Key | `detect_key` | `src/pipeline/key.rs` | yes | no | yes |
| Warnings and flags | `confidence_warnings` | `src/pipeline/report.rs` | yes | no | no |

"Beat-synchronous key" means `config.enable_key_beat_synchronous` (default: false). Because the
same stage functions run with the same inputs, `analyze_bpm` and `analyze_key` return exactly
the values `analyze_audio` reports in the matching fields. `tests/golden.rs` pins the output of
all three.

All stages work in **trimmed-audio time**. The entry points shift beat-grid times back to the
time of the audio the caller passed in (`pipeline::shift_grid`), after key detection, because
beat-synchronous chroma needs trimmed-audio times.

---

## High-level flow (`analyze_audio`)

```text
analyze_audio(samples, sample_rate, config)
  ├─ Input validation
  ├─ Preprocessing
  │   ├─ Normalization (Peak/RMS/LUFS)
  │   └─ Silence detection + trim
  ├─ Energy-flux onsets (on samples)
  ├─ STFT magnitudes (shared by onset consensus, tempo and key)
  ├─ Tempo
  │   ├─ Onset consensus (spectral flux + HFC + optional HPSS) -> onsets for legacy BPM
  │   ├─ Tempogram BPM (primary)
  │   │   ├─ Novelty curves (full band, low/mid/high bands, log-mel)
  │   │   ├─ FFT tempogram + autocorrelation tempogram
  │   │   ├─ Candidate folding + scoring + preferred-range gating
  │   │   └─ Multi-resolution escalation when the estimate is ambiguous
  │   ├─ Legacy onset-list BPM (fallback if the tempogram fails)
  │   └─ BPM refinement (±3%, never changes the tempo family)
  ├─ Beat tracking (onset strength, tempo/phase state space, tempo octave, downbeats)
  ├─ Key detection (key-only STFT, harmonic mask, HPCP, templates, calibrated confidence)
  ├─ Warnings and flags
  ├─ Shift beat grid to input time
  └─ Confidence scoring (computed and logged; not returned)
```

---

## 0) Validation

**File**: `src/pipeline/preprocess.rs`

### Decision points

- **Empty samples** → `AnalysisError::InvalidInput("Empty audio samples")`
- **sample_rate == 0** → `AnalysisError::InvalidInput("Invalid sample rate")`
- **NaN or infinite sample** → `AnalysisError::InvalidInput("Non-finite sample ...")`
- **hop_size == 0** → `AnalysisError::InvalidInput("Hop size must be > 0")` (checked after trimming)

---

## 1) Preprocessing

### 1.1 Normalization

**Files**: `src/pipeline/preprocess.rs`, `src/preprocessing/normalization.rs`

- Applied to a working copy of the samples when `enable_normalization` is true (default).
- Method: `AnalysisConfig.normalization` (default: Peak).
- LUFS target: **-14 LUFS**, 1 dB max headroom.

### 1.2 Silence detection + trimming

**Files**: `src/pipeline/preprocess.rs`, `src/preprocessing/silence.rs`

Runs when `enable_silence_trimming` is true (default).

**Key parameters**:
- `threshold_db = config.min_amplitude_db` (default: -40 dB)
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
2. **Multi-detector consensus** (default: on, `enable_onset_consensus`), run inside the tempo
   stage (`src/pipeline/tempo.rs`) when the STFT is non-empty. It combines:
   - energy flux (samples)
   - spectral flux (STFT): `src/features/onset/spectral_flux.rs`
   - HFC (STFT): `src/features/onset/hfc.rs`
   - HPSS (STFT, `enable_hpss_onsets`, default off; more expensive): `src/features/onset/hpss.rs`

   Voting: `vote_onsets(...)` in `src/features/onset/consensus.rs`.

**Output** (inside the tempo stage):
- `onsets_for_legacy: Vec<usize>` (sample indices)

It starts as the energy-flux onsets and is replaced by the consensus result when it has any.
(Until 1.3 the same onsets also fed beat tracking; since 1.4.0 the beat tracker computes its
own onset strength.)

### Notes

- Consensus clusters onsets within `onset_consensus_tolerance_ms` (default: 50 ms) and records
  which detectors agreed.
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

The STFT (default 2048-point frames, hop 512) is computed once and shared by onset consensus,
the tempogram and key detection.

### Decision point

- If the STFT has no frames → log a warning; tempo falls back to the legacy estimator.

### 3.2 Tempogram BPM estimation (primary path)

**Entry points**: `estimate_bpm_tempogram*` in `src/features/period/tempogram.rs`

#### 3.2.1 Novelty curves

**File**: `src/features/period/novelty.rs`

- Spectral flux, energy flux and HFC novelty, combined with weights
  `tempogram_novelty_w_{spectral,energy,hfc}` (default: 0.30 / 0.35 / 0.35).
- Conditioning: local-mean subtraction + half-wave rectification, light smoothing,
  normalization.
- **Band fusion** (`enable_tempogram_band_fusion`, default on): novelty and tempograms are also
  computed for low/mid/high frequency bands. By default (`tempogram_band_seed_only`) the bands
  only propose candidates; final scoring stays full-band.
- **Log-mel novelty** (`enable_tempogram_mel_novelty`, default on): a SuperFlux-style log-mel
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

**What happens** (when `enable_tempogram_multi_resolution` is on, the default):
- A base estimate is always computed at the configured hop size (default 512).
- If the base estimate looks ambiguous (a competing tempo-family candidate, weak confidence, or
  a tempo in a known trap range), the stage escalates:
  - recompute STFT magnitudes at hop sizes **{256, 512, 1024}**
  - run the tempogram at each
  - fuse candidates with a cross-resolution score and decide between T and its family members

**Safety rule**: multi-resolution never promotes an in-range tempo to an extreme one (e.g.
120 → 240). It corrects folding errors; it doesn't create them.

**HPSS percussive fallback** (`enable_tempogram_percussive_fallback`, default **off**): in
ambiguous cases, re-runs the tempogram on the percussive part of an HPSS decomposition. Off by
default because it is expensive and caused multi-second outliers in batch runs.

**Knobs** (`AnalysisConfig`, and `analyze_file` CLI flags):
- `enable_tempogram_multi_resolution` (`--no-tempogram-multi-res` to disable)
- `tempogram_multi_res_top_k` (`--multi-res-top-k N`)
- `tempogram_multi_res_w512`, `tempogram_multi_res_w256`, `tempogram_multi_res_w1024`
- `tempogram_multi_res_structural_discount`
- `tempogram_multi_res_double_time_512_factor`
- `tempogram_multi_res_margin_threshold`
- `tempogram_multi_res_use_human_prior` (`--multi-res-human-prior`)

### 3.3 Legacy BPM estimation (fallback path)

**Entry point**: `estimate_bpm` / `estimate_bpm_with_guardrails` in `src/features/period/mod.rs`

Components:
- Autocorrelation of an onset-list-derived signal: `src/features/period/autocorrelation.rs`
- Comb filterbank scoring: `src/features/period/comb_filter.rs`
- Candidate filtering and merging: `src/features/period/candidate_filter.rs`

With `enable_legacy_bpm_guardrails` (default on), legacy candidates get confidence multipliers
by tempo range (preferred 72–168, soft 60–210, extreme outside that) so extreme tempos rarely
win.

### 3.4 BPM refinement

**File**: `src/features/period/refine.rs` (`refine_bpm`), called at the end of `estimate_tempo`.

The tempogram works in whole novelty frames, which costs precision at high tempos. Refinement
searches ±3% around the chosen BPM using harmonic phase coherence over the whole track, and
reports the nearest whole BPM when it fits about as well. It never changes the tempo family
(e.g. 87 vs 174).

### Decision points for BPM estimation

**Tempogram used when**:
- the STFT has frames and the tempogram estimation succeeds, and `force_legacy_bpm` is false.

**Legacy used when**:
- the STFT is empty, **or**
- the tempogram estimation returns an error, **or**
- `force_legacy_bpm` is true.

**If both fail**: `bpm = 0.0`, `bpm_confidence = 0.0`; a warning is recorded in metadata.

### Optional modes (A/B testing and tuning)

- **Skip preprocessing**: `enable_normalization=false`, `enable_silence_trimming=false` (CLI: `--no-preprocess`)
- **Skip onset consensus**: `enable_onset_consensus=false` (CLI: `--no-onset-consensus`)
- **Force legacy BPM**: `force_legacy_bpm=true` (CLI: `--force-legacy-bpm`)
- **BPM fusion (validator)**: `enable_bpm_fusion=true` (CLI: `--bpm-fusion`). Does **not**
  override the tempogram BPM; it only adjusts the BPM confidence based on agreement with the
  legacy estimate.
- **Skip multi-resolution**: `enable_tempogram_multi_resolution=false` (CLI: `--no-tempogram-multi-res`)
- **Emit tempo candidates**: `emit_tempogram_candidates=true` (CLI: `--bpm-candidates`) fills
  `metadata.tempogram_candidates`.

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
   [phase 5 plan](docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md)). Only when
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
and the v1.1 phase alignment (`phase.rs`) are no longer used by the pipeline. The first three
are deprecated and are removed in 2.0.

### Decision points

- BPM is 0, not finite, or outside 20–300 → empty grid, stability 0.0
- Too little audio for an onset-strength curve, or onset evidence below 1.1 → empty grid,
  stability 0.0

---

## 5) Key detection

**Files**: `src/pipeline/key.rs` (`detect_key`), `src/features/chroma/`, `src/features/key/`

Default path:

1. **Key-only STFT** (`enable_key_stft_override`, default on): 8192-point frames, hop 512, for
   finer pitch resolution than the shared 2048-point STFT.
2. **Percussion suppression**, first enabled of:
   - median-filter HPSS harmonic part (`enable_key_hpss_harmonic`, default off)
   - harmonic soft mask from time smoothing (`enable_key_harmonic_mask`, default **on**)
   - plain time smoothing (`enable_key_spectrogram_time_smoothing`, default on)
3. Optional log-frequency spectrogram (`enable_key_log_frequency`, default off) and tuning
   compensation (`enable_key_tuning_compensation`, default off).
4. **Pitch-class features**, first enabled of:
   - beat-synchronous chroma (`enable_key_beat_synchronous`, default off; needs a beat grid)
   - log-frequency chroma
   - **HPCP** (`enable_key_hpcp`, default **on**): spectral peaks between 25 and 3500 Hz;
     each peak also credits the fundamentals it could be a harmonic of (`f0/2`, `f0/3`, ...)
   - STFT-bin chroma (`extract_chroma_with_options` in `src/features/chroma/extractor.rs`)
5. Optional sharpening (`chroma_sharpening_power` > 1; default 1.0, off), temporal smoothing,
   optional edge trimming (`enable_key_edge_trim`, default off).
6. Optional frame weighting by tonalness and energy (`enable_key_frame_weighting`, default
   off since 1.3.0).
7. **Template matching** (`src/features/key/detector.rs`), first enabled of:
   - K-K + Temperley ensemble (`enable_key_ensemble`, default off)
   - multi-scale voting (`enable_key_multi_scale`, default off)
   - segment voting (`enable_key_segment_voting`, default off since 1.3.0): windowed
     detection with clarity-weighted score accumulation
   - **single global detection** (default): the chroma frames are summed and scored against
     all 24 templates

   Templates: `key_template_set`, default `FaraldoBraw` since 1.3.0: Faraldo's profiles for
   electronic dance music, mean-centred so the score ranks keys as Pearson correlation does.
   The mode heuristic (`enable_key_mode_heuristic`) and minor harmonic bonus
   (`enable_key_minor_harmonic_bonus`) are both off by default.
8. Key clarity (`src/features/key/key_clarity.rs`).
9. **Key confidence**: the Pearson correlation between the summed chroma and the chosen key's
   template, mapped through a logistic curve fitted on the GiantSteps MTG Key development set.
   It estimates the probability that the key is exactly right (`calibrated_key_confidence` in
   `src/pipeline/key.rs`).

The 1.3.0 defaults were chosen on GiantSteps MTG Key and are reported on GiantSteps Key; see
[`benchmarks/giantsteps/`](benchmarks/giantsteps/README.md).

### Decision points

- Fewer samples than `frame_size` → skip key detection; key `Key::Major(0)` with 0 confidence
  and clarity
- Chroma extraction or key detection fails → same default key with 0 confidence (not fatal)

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

### Confidence

`compute_confidence(&result)` is called after assembly and its scores are logged at debug level.
They are **not** stored in the result; callers call `compute_confidence` themselves.

---

## Where the legacy BPM methods fit

The legacy estimator is a **fallback branch** of the tempo stage:

```text
Tempogram path (primary)
  ├─ STFT magnitudes
  ├─ novelty -> tempograms -> fold/score/select (-> multi-resolution if ambiguous)
  └─ bpm

Legacy path (fallback, or force_legacy_bpm)
  ├─ onset list (consensus or energy flux)
  ├─ autocorrelation + comb filterbank + merge (+ guardrails)
  └─ bpm

Either path -> BPM refinement
```

It also serves as the comparison estimate for `enable_bpm_fusion` and for A/B tests.

---

## Validation + A/B testing

### CLI example (used by the validation harness)

**Binary**: `examples/analyze_file.rs`

```text
cargo run --release --example analyze_file -- --json <audio_file>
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

| Stage | Pipeline file | Algorithm entry points | Algorithm files |
|---|---|---|---|
| Preprocessing | `src/pipeline/preprocess.rs` | `normalize`, `detect_and_trim` | `src/preprocessing/*` |
| Onsets | `src/pipeline/onsets.rs`, `src/pipeline/tempo.rs` | `detect_energy_flux_onsets`, `vote_onsets` | `src/features/onset/*` |
| STFT | `src/pipeline/spectrogram.rs` | `compute_stft` | `src/features/chroma/extractor.rs` |
| BPM (primary) | `src/pipeline/tempo.rs` | `estimate_bpm_tempogram*`, `multi_resolution_tempogram_from_samples` | `src/features/period/{novelty,tempogram*,multi_resolution}.rs` |
| BPM (legacy) | `src/pipeline/tempo.rs` | `estimate_bpm` | `src/features/period/{autocorrelation,comb_filter,candidate_filter}.rs` |
| BPM refinement | `src/pipeline/tempo.rs` | `refine_bpm` | `src/features/period/refine.rs` |
| Tempo octave | `src/pipeline/beats.rs` | `choose` | `src/features/period/octave.rs` |
| Beat grid | `src/pipeline/beats.rs` | `onset_strength`, `track`, `bar_phase` | `src/features/beat_tracking/state_space.rs` |
| Key | `src/pipeline/key.rs` | `extract_chroma_with_options`, `detect_key` | `src/features/chroma/*`, `src/features/key/*` |
| Warnings | `src/pipeline/report.rs` | `confidence_warnings` | — |
| Confidence | `src/lib.rs` | `compute_confidence` | `src/analysis/confidence.rs` |

---

## Appendix: debugging guide

The log output shows which path the pipeline took and why. The library logs through the `log`
crate; your program needs a logger (e.g. `env_logger`) to see it.

### Enable debug logging

With the example binary:

```text
cargo run --release --example analyze_file -- <audio_file> --debug --json
```

In your own program using `env_logger`, set `RUST_LOG=debug` before running it.

### Key log messages, by stage

#### Preprocessing

- **Empty/invalid input**: early exit before any DSP work.
- **"Audio is entirely silent after trimming"**: trimming removed everything (hard error).

#### Onset detection

- **"Detected {N} onsets using energy flux"**: if `N` is very small (0–1), the legacy BPM
  fallback (if needed) may fail.
- **"Onset consensus: chosen …"**: how many consensus onsets went to the legacy BPM estimator.

#### BPM estimation (tempogram)

- **"Could not compute STFT for tempogram"**: the tempogram can't run; legacy fallback.
- **"Tempogram BPM detection failed: …"**: the tempogram errored; legacy fallback.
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

- **"Skipping key detection: insufficient samples …"**: input shorter than one frame.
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

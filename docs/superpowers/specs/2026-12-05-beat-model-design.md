# Learned beat and downbeat tracking: scope

Date: 2026-12-05. Status: scope for the owner's review. Nothing here is built yet.

## Decisions taken

- **Port an existing model** rather than train one (owner, 2026-12-05): Beat This! (Foscarin,
  Schlüter and Widmer, ISMIR 2024, from JKU Linz, the madmom group). Its code and trained
  weights are MIT-licensed, which fits stratum's MIT OR Apache-2.0.
- **The model lives in a separate add-on**, `stratum-dsp-ml`, in its own repository (owner,
  2026-12-05), so stratum-dsp carries no machine-learning code, weights or tooling.
  stratum-dsp gains one entry point that knows nothing about machine learning: analysis from
  beat and downbeat curves the caller supplies. The add-on computes those curves.

## Why

Stratum's beat grid is good and its downbeats are not. On GTZAN, our test set:

| | Beat F-measure | Downbeat F-measure |
|---|---|---|
| stratum 2.2 (state-space tracker on an onset-strength curve) | 77.0 % | 35.0 % |
| Beat This! small model, as published (Table 2) | 88.8 % | 77.2 % |
| Beat This! `small0`, Python reference, scored with mir_eval on our GTZAN copy (2026-12-05) | 88.5 % | 77.2 % |

Beat This! never trained on GTZAN. The published row averages three seeds on 993 excerpts (it
drops those without downbeat annotations); our benchmark scores 998 for beats. Downbeats would
more than double either way.

The beat tracker already takes any frame-wise activation curve: `state_space::track(activation,
fps, bpm, params)`. Today that curve is the onset strength; a learned beat probability can
replace it. Two of the tracker's settings were made for the onset curve and must change for a
learned one: `Params::latency_s` (10 ms, added to every beat in `track()` and subtracted in
`bar_phase()`) and the evidence thresholds. Downbeats today come from `bar_phase`, which uses
low-frequency onsets at each beat; a learned downbeat probability can replace that feature.

The public `analyze_with_beats` is not enough for an add-on: it takes beat times but finds the
downbeats itself from low-frequency onsets, so the model's downbeats, the main gain, would be
lost. The tracker locked to the reported BPM, the tempo-doubling check, the meter choice and
the silence-trim handling are all internal. Hence the new entry point.

## Goal

- **stratum-dsp:** a model-agnostic entry point that turns caller-supplied beat and downbeat
  curves into a beat grid, using stratum's own tracker, tempo-doubling check and meter choice.
  Every existing entry point gives bit for bit what 2.2 gives.
- **stratum-dsp-ml:** a pure-Rust crate, no C dependency, that turns audio into those curves
  with the Beat This! small model and calls the entry point.

## Checked (2026-12-05)

- **Licence.** `CPJKU/beat_this` LICENSE: MIT, "Copyright (c) 2024 Institute of Computational
  Perception, JKU Linz, Austria". The README hosts the checkpoints with the code; no separate
  licence is stated for them. The annotations repo `CPJKU/beat_this_annotations` is also MIT.
  madmom's own models are CC BY-NC-SA 4.0 (non-commercial; madmom's PyPI page and paper), so
  they are not an option.
- **Model.** Checkpoint `small0` downloaded (8,451,101 bytes) and read without PyTorch:
  2,101,357 parameters, all float32, so about 8.4 MB of weights. Hyperparameters: transformer
  width 128, 6 layers, head size 32, stem width 32, sum head, partial transformers, 50 frames
  per second. Trained on "all data except the GTZAN dataset" (README).
- **Input.** Mono audio at 22,050 Hz; 128-band log-mel spectrogram (Slaney mel scale, 30 Hz to
  11 kHz, FFT 1024, hop 441, magnitude, `ln(1 + 1000·x)`). The network sees 1,500 frames (30 s)
  at a time; longer audio is cut into chunks that overlap by 12 frames, and 6 frames of output
  are dropped at each chunk border (details under the add-on's data flow).
- **Network.** A convolution stem; three blocks each made of a frequency-wise and a time-wise
  transformer (rotary positions, RMS norm, gated attention, GELU feed-forward) and a strided
  convolution with batch norm; a linear projection; six transformer layers; a head that gives
  beat and downbeat logits per frame. Every operation is ordinary and can be written in plain
  Rust.
- **Speed of the reference.** PyTorch 2.15 CPU on this machine (Ryzen 7 7800X3D), small model,
  five GiantSteps 2-minute tracks: median **5.6 s per track on one thread**, 1.6 s on eight.
  Stratum 2.2 takes 0.36 s. By operation count, about half the work is the time-wise attention
  in the three front-end blocks.
- **The published score holds on our data.** `beat-this` 1.1.0 with `small0`, no DBN, run on
  our GTZAN copy and scored with mir_eval 0.8.2 defaults (beats before 5 s ignored): beat F
  88.5 % over 998 excerpts. On the 992 that have downbeat annotations (the paper's 993 less
  `jazz.00054`, which libsndfile cannot read): beat F 88.7 %, downbeat F 77.2 %, against the
  published 88.8 % and 77.2 %. This is a check of the upstream model, not of a port.
- **crates.io size limit.** Cargo's publishing guide states a 10 MB limit per `.crate` file.
  Float32 weights compress little, so the weights alone take about 8 MB of it.
- **Fold splits.** `beat_this_annotations/ballroom/8-folds.split` gives each Ballroom track's
  fold, matching the `fold0`–`fold7` checkpoints.
- **This machine cannot train.** No NVIDIA GPU (AMD Radeon RX 6950 XT). Not needed for a port.

## Not checked

- Whether the checkpoints' own hosting page states a licence other than the repo's MIT. The
  repo README presents them as part of the project, and third-party conversions on Hugging
  Face describe the weights as MIT.
- The licence status of the recordings Beat This! trained on. JKU released the weights under
  MIT; we can only rely on that. This is the same position as anyone using a published model.
- The current GitHub procedure for creating the add-on's repository and its ruleset. That is
  checked when the repository is created (see Irreversible steps).

## Part 1: the entry point in stratum-dsp

### API

```rust
pub fn analyze_with_activations(
    samples: &[f32],
    sample_rate: u32,
    activations: &BeatActivations,
    config: &AnalysisConfig,
) -> Result<AnalysisResult, AnalysisError>;
```

- `BeatActivations` is `#[non_exhaustive]`, built with
  `BeatActivations::new(beat: Vec<f32>, downbeat: Vec<f32>, fps: f64)`. Both curves are
  probabilities in [0, 1], one value per frame, frame `i` at time `i / fps` seconds from the
  start of `samples` (untrimmed). Setters cover the settings that depend on the model that
  produced the curves: the evidence thresholds (see "No rhythm" below) and the 3/4 margin.
  Their defaults are the values chosen for Beat This! on the development set, documented as
  such.
- Errors (`InvalidInput`): curves of different lengths, empty curves, a value outside [0, 1] or
  not finite, `fps` outside a supported range. The range is set in phase 1 from what the
  tracker can hold: `track()` builds a state space whose size grows with `fps` and stores
  periods as `u16`, so a very high rate can overflow or use too much memory, and a very low one
  cannot represent the tempo. It must include 50 (Beat This!) and the onset curve's rate. Curves
  may be shorter or longer than the audio: frames past the end of the audio are ignored, and
  audio past the end of the curves has no beats.
- Everything else in the result is as in `analyze_audio`: tempo from the tempo stage, key
  detection identical, confidence and warnings computed the same way. `methods_used` gains a
  new name for the caller's curves.
- **Released first behind the existing `unstable` feature** (outside semver), in a 2.x minor
  release. The add-on pins that exact stratum-dsp version. Once the add-on has passed its
  GTZAN gate and the API has settled, a later minor release makes it stable and the add-on
  moves to an ordinary `^2.x` requirement. This way the API is proven by its first user before
  it is promised.

### What it does

1. Validate, then preprocess exactly as `analyze_audio` does under `config.preprocess`
   (normalisation and silence trimming as configured, including turned off). The curves are
   not touched by this: they stay on the untrimmed timeline. The tracker runs on the frames
   that fall inside the trimmed span, but beat times are computed from frame indices on the
   original timeline (frame `i` at `i / fps`) and only then shifted by the trim offset in
   seconds. The trim point usually falls between two frames, and this keeps that fraction of
   a frame instead of rounding it away (up to 20 ms at 50 fps). If no frame falls inside the
   trimmed span, the grid is empty.
2. Tempo stage as in `analyze_audio`.
3. **Beats:** the beat curve goes to the existing `track()` at the tempo stage's BPM, with
   `latency_s` 0 (the curve's frames are already on the beat). The grid follows the reported
   tempo, as now. (The alternative, Beat This!'s own peak picking, which needs no BPM but can
   disagree with it, is compared on the development set. If it beats this by more than
   1 point, the work stops for re-planning, because the entry point would then need a
   different shape.)
4. **Tempo doubling:** as in `track_beats` today, with both of its evidence checks measured on
   the caller's curve. First, tracking at the tempo stage's BPM must pass the evidence
   threshold, or there is no grid and no doubling. Then `octave::choose` on the onset strength
   proposes doubling, and the doubled tempo is kept only if tracking at it also passes. The
   reported BPM can differ from `analyze_audio` when either check decides differently.
5. **Downbeats:** the meter (4 or 3) and the first downbeat come from the mean downbeat
   probability at each beat position (no latency shift), replacing `bar_phase`'s low-band onset
   feature, with the caller's 3/4 margin. `grid_from_beat_times` is unchanged.
6. **No rhythm:** two checks, both must pass for a grid.
   - Relative evidence, as today: `beat_evidence()` is the ratio of the curve at the tracked
     beats to the curve around them. A ratio does not change when the whole curve is scaled,
     so on its own it cannot tell a confident pulse from a faint one.
   - An absolute floor, new: a high percentile of the beat probability (which percentile, and
     the floor, chosen on the development set) must reach a minimum. A model that is unsure
     everywhere gives no grid.
7. Stability uses the same formula as today, with the caller's thresholds.

### Tests and benchmark in stratum-dsp

- Unit and integration tests use synthetic curves (impulse trains at known tempos, with and
  without accented downbeats, flat curves, curves shorter and longer than the audio). No model,
  no weights.
- `examples/beats` gains an option to read curves from files (one per track: frame rate, beat
  curve, downbeat curve) and score `analyze_with_activations` on Ballroom or GTZAN. The add-on
  writes those files; the benchmark and its scorer stay in one place.
- Every existing benchmark gives identical per-track results, as phase 8 checked.

## Part 2: the add-on, stratum-dsp-ml

### Packaging

- **Repository** `HLLMR-VENTURES/stratum-dsp-ml`, crate `stratum-dsp-ml`. Its own CI (tests,
  clippy, formatting, a `wasm32-unknown-unknown` check, and `cargo package` with a check that
  the `.crate` is under 10 MB), its own releases, the same checklist as stratum-dsp.
- **The weights are in the crate**: one little-endian float32 file embedded with
  `include_bytes!`, a generated table of tensor names, shapes and offsets, JKU's MIT licence
  notice and the citation. Stored as published: float32, batch norm not folded into the
  convolutions, nothing quantised, since any of those would change the outputs. A conversion
  script records the SHA-256 of the source checkpoint. A second model later (a key model, for
  instance) would need its weights in a crate of their own, because of the size limit.
- **Dependencies:** stratum-dsp, and nothing else to start with. Matrix products are written by
  hand, blocked for cache and written so the compiler vectorises them, with no `unsafe` SIMD to
  start with. If the speed gate fails, `matrixmultiply` (pure Rust, MIT OR Apache-2.0) is the
  fallback, with the owner's approval as a new dependency.
- **The Python reference harness lives here**, not in stratum-dsp.
- **WebAssembly:** pure Rust, so it builds; the binary carries 8.4 MB of weights.
  `wasm32-unknown-unknown` cannot spawn threads, so there more than one thread runs the chunks
  one after another (documented).
- **Memory.** Materialising every attention score at once would take 288 MB per chunk in the
  first front-end block (32 frequency rows × 1,500² float32). Attention is computed one row and
  head at a time (9 MB), or tiled with a running softmax if that is not enough. Budget: at most
  64 MB of working memory per chunk in flight. With more than one thread, memory grows with the
  number of chunks running at once.

### API

- `beat_activations(samples, sample_rate, &ModelConfig) -> Result<BeatActivations, _>`: audio to
  curves, for callers who want them.
- `analyze_audio(samples, sample_rate, &AnalysisConfig, &ModelConfig) -> Result<AnalysisResult,
  _>`: curves, then `stratum_dsp::analyze_with_activations`. This is what most callers use.
- `ModelConfig` (`#[non_exhaustive]`) holds `threads: usize`, default 1. The 30-second chunks
  are independent, so more than 1 runs them on `std::thread::scope` threads. No thread pool and
  no dependency. A 2-minute track has five chunks.

### Data flow

1. **The network gets what the reference gets**: the caller's mono samples, not normalised and
   not trimmed. The reference does neither, and `ln(1 + 1000·x)` depends on gain.
2. Resampling to 22,050 Hz with a pure-Rust resampler written for the add-on. The reference uses
   soxr; the difference is measured at the beat level (see Verification).
3. Log-mel spectrogram, matching torchaudio's `MelSpectrogram` with the settings above.
4. **Chunks exactly as the reference** (`split_piece` and `aggregate_prediction` in
   `beat_this/inference.py`), for a track of `N` frames: chunks of 1,500 frames starting every
   1,488 frames, the first starting at frame −6; zero padding where a chunk runs past either
   end of the track. When `N` is above 1,488, the last chunk starts at `N − 1,494`, so it ends
   6 zero frames past the end of the track and may overlap the one before by much more than
   12 frames. A track of at most 1,488 frames is one chunk: the whole track with 6 zero frames
   on each side. 6 frames are dropped at each side of every chunk's output; where outputs still
   overlap, the earlier chunk's frames are kept (`keep_first`). Golden tests cover `N` just
   below, at and just above 1,488 and 1,500.
5. Beat and downbeat logits at 50 frames per second, turned into probabilities, returned as
   `BeatActivations` with the thresholds and margin chosen for this model.

### Verification of the port

- **Reference harness** (Python, WSL): the `beat-this` package with PyTorch CPU dumps, for a few
  fixtures, the resampled audio, the spectrogram, the logits and the beats. The fixtures are
  generated, so no copyrighted audio enters either repository.
- **Golden tests** compare each stage with the reference: spectrogram, then logits, each with an
  absolute tolerance set from the measured float differences (expected around 1e-4 for the
  spectrogram and 1e-3 for the logits). Each layer type also gets a unit test against a small
  PyTorch-computed case.
- **Whole-set parity**: on GTZAN and Ballroom, beats and downbeats from the Rust port with Beat
  This!'s peak picking against the Python reference, both run on the same untrimmed,
  unnormalised audio. Matching is one-to-one within ±20 ms (one frame), scored as an
  F-measure with the reference as ground truth, so missing and extra events both count, and
  nothing is trimmed. Gate: F at least 99.5 % over each set for beats and for downbeats, and
  every track listed whose F is below 95 %, each one explained. The resampler is the most
  likely source of differences.

## Evaluation

- **Test: GTZAN** (998 excerpts, stratum's existing set and scorer, mir_eval rules). Not in Beat
  This!'s training data, and none of this work's choices are made on it: the finished add-on
  with the entry point is run on it once, after all choices are fixed. Two caveats, stated with
  the result:
  - GTZAN is not fully clean for stratum. Phase 5 looked at GTZAN's tempo accuracy when choosing
    the octave rule (`benchmarks/beats/README.md`), and the entry point keeps that rule.
  - The reference (Python Beat This! as published) has already been scored on GTZAN. That
    measures the upstream model, not our choices, but it means the target is known in advance.
- **Development: Ballroom, without leakage, and its limit.** The small model trained on
  Ballroom, so its Ballroom score is not a fair number. For the entry point's choices (beat
  method, evidence thresholds, 3/4 margin), each Ballroom track is scored with the `fold*`
  checkpoint that did not train on it, using the published fold file. Those are the large
  (20M-parameter) model, run once in Python to save their curves, and fed to the entry point
  through the benchmark's curve files. This means the entry point can be built and tuned
  before the port exists. Thresholds and margins depend on how a model's probabilities are
  scaled, so a choice made on the large model may not carry over to the small one. There is no
  free, annotated beat and downbeat set outside both Beat This!'s training data and GTZAN to
  check that. What is checked on clean data before GTZAN: the rhythmless fixtures, and BPM
  agreement on MTG Tempo (electronic music, not in Beat This!'s training data). If the GTZAN
  gate then fails, nothing is re-tuned on GTZAN; the work stops for re-planning. Ballroom with
  the shipped small model is reported too, marked as trained-on.
- **Speed**: median per track on GiantSteps (2-minute tracks) and GTZAN, one thread and four,
  on the benchmark machine, back to back with stratum-dsp alone.

## Phases and gates

Each gate that fails stops the work for re-planning with the owner.

| # | Where | Phase | Gate |
|---|---|---|---|
| 0 | add-on repo (created first, with the owner's word) | Reference harness: fixtures; fold-model Ballroom curves; `small0` curves for MTG Tempo and for stratum's rhythmless test signals (sine, noises, sweep, pad); `small0` reference beats for GTZAN and Ballroom (for phase 2's parity check only: no curve of GTZAN goes through the entry point before phase 4) | Our Rust scorer and mir_eval give the same numbers on the same `small0` beats |
| 1 | stratum-dsp | Entry point, curve-file option in `examples/beats`, choices made on the fold-model Ballroom curves; released behind `unstable` | Peak picking not more than 1 point better than the tracker; the rhythmless audio fixtures (sine, noises, sweep, pad), run through Python `small0` and the entry point, give empty grids; BPM on MTG Tempo (with `small0` curves) no worse than `analyze_audio`; every existing benchmark identical |
| 2 | add-on repo | Port: resampler, mel spectrogram, network, chunking, weight conversion | Golden tests and whole-set parity pass |
| 3 | add-on repo | Speed and memory | One thread at most 2× PyTorch's one-thread time (≤ 11 s per 2-minute track) and at most 64 MB working memory per chunk; otherwise re-plan (for example `matrixmultiply`) |
| 4 | both | GTZAN test run of the add-on through the entry point; documentation; packaging check; release of `stratum-dsp-ml` 0.1.0 | Before GTZAN: the rhythmless audio fixtures give empty grids with the Rust port. Then beat F ≥ 85 % and downbeat F ≥ 70 % on GTZAN, or it does not ship |
| 5 | stratum-dsp | Make the entry point stable in a later minor release; the add-on moves to `^2.x` | — |
| B | later, separate plan | Tempo from the learned beat curve, chosen on MTG Tempo, tested on GiantSteps Tempo | — |

Each phase gets its own implementation plan, a Codex review, and the usual PR, CI and release
steps.

## Out of scope

- Training our own model. Weights live in the add-on, so weights we train later could replace
  them without changing stratum-dsp.
- The large Beat This! model (20M parameters, 78 MB). It does not fit on crates.io and, as
  published, scores 0.3 points more beat F and 1.1 more downbeat F on GTZAN than the small one.
- A learned key model. No permissively licensed one is known; it would need training. That is
  a separate scope.
- GPU inference, ONNX runtimes (`tract`, `ort`), real-time or streaming tracking.
- Any change to stratum-dsp's existing entry points or defaults.

## Risks

- **Speed.** About 15–30× slower than stratum-dsp alone on one thread. That is the add-on's
  cost; callers who need speed don't use it, and `threads` helps those who can.
- **Port fidelity.** Small float differences, the resampler, and torchaudio's spectrogram
  details (centre padding, window normalisation) can move beats. The staged golden tests are
  there to find which stage differs.
- **Development choices made on the large model.** See Evaluation: they may not carry over to
  the small model, and the first clean check is GTZAN.
- **Two repositories.** A change to the entry point needs coordinated changes in both. Until the
  entry point is stable, the add-on pins an exact stratum-dsp version, so a stratum-dsp release
  never breaks it silently; each stratum-dsp release then needs an add-on release to follow.
- **Downbeats only as good as the meter rule.** A constant meter per track, as now. Pieces that
  change meter keep the error they have today.
- **Classical and expressive music** stay weak: Beat This! scores 76 % beat F on ASAP and 63 % on
  SMC in its own cross-validation.
- **Upstream changes.** JKU may publish new weights. Updating is a new add-on release, with its
  results re-run.

## Irreversible steps (each needs the owner's word at the time)

- Creating `HLLMR-VENTURES/stratum-dsp-ml` and its ruleset. This is an administrative change:
  the current GitHub procedure is checked first and what changes is listed. The ruleset
  requires the CI check and a pull request, and no approvals.
- Publishing `stratum-dsp-ml` to crates.io claims the name for good; versions can be yanked but
  not deleted. It also redistributes JKU's weights publicly under their MIT licence, with
  their notice.
- Releasing the entry point as stable makes it part of the 2.x API.

## Credit

The add-on's README, and stratum-dsp's README where it mentions the add-on, credit Beat This!
and cite the paper: F. Foscarin, J. Schlüter, G. Widmer. "Beat This! Accurate Beat Tracking
Without DBN Postprocessing." ISMIR 2024. Neither crate's name or description suggests JKU
endorses it.

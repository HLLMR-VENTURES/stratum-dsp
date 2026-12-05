# Learned beat and downbeat tracking: scope

Date: 2026-12-05. Status: scope for the owner's review. Nothing here is built yet.

## Decision taken

The owner chose, on 2026-12-05, to **port an existing model** rather than train one: Beat This!
(Foscarin, Schlüter and Widmer, ISMIR 2024, from JKU Linz, the madmom group). Its code and
trained weights are MIT-licensed, which fits stratum's MIT OR Apache-2.0.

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

## Goal

An opt-in learned beat and downbeat tracker, in pure Rust with no C dependency, that a caller
turns on with a Cargo feature and a config setting. With it off, every result stays bit for bit
what 2.2 gives.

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
  are dropped at each chunk border (details in Data flow, step 4).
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

## Design

### Packaging

- **A new feature `beat-model`** in `stratum-dsp`, off by default. The inference code lives in
  `stratum-dsp` (`src/features/beat_model/`) and compiles only with the feature.
- **A companion crate `stratum-dsp-beat-model`** holds only the weights: one little-endian
  float32 file embedded with `include_bytes!`, a generated table of tensor names, shapes and
  offsets, JKU's MIT licence notice, and the citation. It is a member of a workspace in the same
  repo (CI coverage below). `beat-model = ["dep:stratum-dsp-beat-model"]`. Users who leave the
  feature off never download 8 MB.
- **Weights are stored as published**: float32, batch norm not folded into the convolutions,
  nothing quantised. Any of those would change the outputs. A conversion script records the
  SHA-256 of the source checkpoint.
- **No new dependency in `stratum-dsp`.** Matrix products are written by hand, blocked for
  cache and written so the compiler vectorises them, with no `unsafe` SIMD to start with. If
  the speed gate fails, `matrixmultiply` (pure Rust, MIT OR Apache-2.0) is the fallback, and it
  needs the owner's approval as a new dependency.
- **WebAssembly keeps working**: the code is pure Rust. A WebAssembly build with the feature
  carries the 8.4 MB of weights in the binary. `wasm32-unknown-unknown` cannot spawn threads,
  so there `threads` above 1 runs the chunks one after another (documented). CI adds a wasm
  check with `--features beat-model`.
- **CI covers both packages explicitly.** Workspace membership alone does not make the existing
  root-package commands test the companion crate, so CI adds `-p stratum-dsp-beat-model` test
  and `cargo package -p stratum-dsp-beat-model` steps, and the package step checks the
  compressed `.crate` size is under 10 MB.
- **Memory.** Materialising every attention score at once would take 288 MB per chunk in the
  first front-end block (32 frequency rows × 1,500² float32). Attention is computed one row and
  head at a time (9 MB), or tiled with a running softmax if that is not enough. Budget: at most
  64 MB of working memory per chunk in flight, measured in phase 2. With `threads` above 1,
  memory grows with the number of chunks running at once.

### API

- `AnalysisConfig` gains `beats: BeatConfig` with `tracker: BeatTracker`, where `BeatTracker` is
  `#[non_exhaustive]` with `StateSpace` (default, today's tracker) and `Neural`. Adding a field
  to the `#[non_exhaustive]` config is not a breaking change.
- `Neural` exists whether or not the feature is on, so that code compiles the same either way.
  Without the feature, `validate()` returns `InvalidInput` saying the `beat-model` feature is
  needed. Every entry point already calls `validate()` before any work.
- `BeatConfig` also gets `threads: usize`, default 1. The 30-second chunks are independent, so
  more than 1 runs them on `std::thread::scope` threads. No thread pool and no dependency. A
  2-minute track has five chunks.
- Everything else, `analyze_audio`, `analyze_bpm`, `analyze_with_beats` and the result types,
  is unchanged. The neural tracker fills the same `BeatGrid`.

### Data flow with `Neural`

1. **The network gets what the reference gets**: the caller's mono samples before peak
   normalisation and before silence trimming. The reference neither normalises nor trims, and
   `ln(1 + 1000·x)` depends on gain, so feeding it the normalised, trimmed audio would break
   parity and move the chunk boundaries. The learned curves are then cut to the trimmed span,
   so the steps below work in trimmed-audio time as today, and the grid goes back to
   original-audio time at the end, as now.
2. Resampling to 22,050 Hz. That needs a pure-Rust resampler, which the crate does not have
   yet. The reference uses soxr; the difference is measured at the beat level (see
   Verification).
3. Log-mel spectrogram, matching torchaudio's `MelSpectrogram` with the settings above.
4. **Chunks exactly as the reference** (`split_piece` and `aggregate_prediction` in
   `beat_this/inference.py`): chunks of 1,500 frames starting every 1,488 frames, the first
   starting at frame −6; zero padding where a chunk runs past either end of the track; the last
   chunk shifted left to end at the end of the track (so it may overlap the one before by much
   more than 12 frames); 6 frames dropped at each side of every chunk's output; where outputs
   still overlap, the earlier chunk's frames are kept (`keep_first`). A track shorter than one
   chunk is a single shorter chunk. Output: beat and downbeat logits at 50 frames per second.
5. **Beats.** Two candidates, chosen on the development set:
   - (a) the beat probability fed to the existing `track()`, with `latency_s` set to 0 (the
     network's frames are already on the beat), so the grid follows the reported tempo, as now;
   - (b) Beat This!'s own peak picking (`postprocessor.py`, without the DBN), which needs no
     BPM but can disagree with it.
   (a) is preferred if it scores within 1 point of (b), because a DJ grid should agree with
   the BPM and be steady.
6. **Octave choice.** It stays as today: `octave::choose` on the onset strength (still computed,
   it is cheap) proposes doubling, and the doubled tempo is accepted only if tracking at it
   passes the evidence threshold, now measured on the learned curve. So the reported BPM can
   differ from the default path only when that acceptance test decides differently. This is
   measured on MTG Tempo and GiantSteps Tempo and reported.
7. **Downbeats.** The meter (4 or 3) and the first downbeat come from the mean downbeat
   probability at each beat position (no latency shift), replacing `bar_phase`'s low-band onset
   feature, with the 3/4 margin re-chosen on the development set. `grid_from_beat_times` is
   unchanged.
8. **No rhythm.** The grid stays empty when the beat probability shows no beat. The current
   `MIN_EVIDENCE` and `FULL_EVIDENCE` were set for onset curves, so new values are chosen on the
   development set. The existing rhythmless fixtures (sine, noises, sweep, pad) must still give
   an empty grid.
9. **The tempo stage is unchanged.** Tempo from the learned curve is a separate later step (see
   Phases).

### Evaluation

- **Test: GTZAN** (998 excerpts, our existing set and scorer, mir_eval rules). Not in Beat
  This!'s training data, and none of this work's choices are made on it: stratum's port is run
  on it once, after all choices are fixed. Two caveats, stated with the result:
  - GTZAN is not fully clean for stratum. Phase 5 looked at GTZAN's tempo accuracy when choosing
    the octave rule (`benchmarks/beats/README.md`), and the neural path keeps that rule.
  - Phase 0 scores the *reference* (Python Beat This! as published) on GTZAN. That measures the
    upstream model, not our choices, but it means the target is known in advance.
- **Development: Ballroom, without leakage, and its limit.** The small model trained on
  Ballroom, so its Ballroom score is not a fair number. For choices 5, 7 and 8, each Ballroom
  track is scored with the `fold*` checkpoint that did not train on it, using the published
  fold file. Those are the large (20M-parameter) model, run once in Python to save their
  activations. Thresholds and margins depend on how a model's probabilities are scaled, so a
  choice made on the large model may not carry over to the small one. There is no free,
  annotated beat and downbeat set outside both Beat This!'s training data and GTZAN to check
  that. What is checked on clean data before GTZAN: the rhythmless fixtures, and BPM agreement
  on MTG Tempo (electronic music, not in Beat This!'s training data). If the GTZAN gate then
  fails, nothing is re-tuned on GTZAN; the work stops for re-planning. Ballroom with the
  shipped small model is reported too, marked as trained-on.
- **Speed**: median per track on GiantSteps (2-minute tracks) and GTZAN, one thread and four,
  on the benchmark machine, back to back with 2.2.
- **Default path unchanged**: every existing benchmark (GiantSteps Key and Tempo, MTG Key and
  Tempo, Ballroom, GTZAN) gives identical per-track results with the feature on and the default
  config, as phase 8 checked.

### Verification of the port

- **Reference harness** (Python, WSL, under `benchmarks/beat_model/`): the `beat-this` package
  with PyTorch CPU dumps, for a few fixtures, the resampled audio, the spectrogram, the logits
  and the beats. The fixtures are generated or already in `tests/fixtures/`, so no copyrighted
  audio enters the repo.
- **Golden tests** in Rust compare each stage with the reference: spectrogram, then logits,
  each with an absolute tolerance set from the measured float differences (expected around
  1e-4 for the spectrogram and 1e-3 for the logits). Each layer type also gets a unit test
  against a small PyTorch-computed case.
- **Whole-set parity**: on GTZAN and Ballroom, beats and downbeats from the Rust port with Beat
  This!'s peak picking against the Python reference, both run on the same untrimmed,
  unnormalised audio. Matching is one-to-one within ±20 ms (one frame), scored as an
  F-measure with the reference as ground truth, so missing and extra events both count, and
  nothing is trimmed. Gate: F at least 99.5 % over each set for beats and for downbeats, and
  every track listed whose F is below 95 %, each one explained. The resampler is the most
  likely source of differences.

## Phases and gates

Each gate that fails stops the work for re-planning with the owner.

| # | Phase | Gate |
|---|---|---|
| 0 | Reference harness: fixtures, fold-model Ballroom activations, GTZAN reference scores for `small0` | Two separate checks: our Rust scorer and mir_eval give the same numbers on the same `small0` beats; and `small0` on the paper's 993-excerpt subset is within 1 point of the published small-model mean (one seed against a three-seed mean, so this checks the harness, not the port) |
| 1 | Port: resampler, mel spectrogram, network, chunking, weight conversion, companion crate | Golden tests and whole-set parity pass |
| 2 | Speed and memory | One thread at most 2× PyTorch's one-thread time (≤ 11 s per 2-minute track) and at most 64 MB working memory per chunk; otherwise re-plan (for example `matrixmultiply`) |
| 3 | Integration: beats (a) or (b), octave acceptance, downbeats, no-rhythm thresholds, chosen on Ballroom folds | Rhythmless fixtures give empty grids; BPM on MTG Tempo no worse than the default path; default path bit-identical |
| 4 | GTZAN test run, documentation, packaging check (`cargo package -p stratum-dsp-beat-model` under 10 MB), release as 2.3.0 | Beat F ≥ 85 % and downbeat F ≥ 70 % on GTZAN, or it does not ship |
| B | Later, separate plan: tempo from the learned beat curve, chosen on MTG Tempo, tested on GiantSteps Tempo | — |

Each phase gets its own implementation plan, a Codex review, and the usual PR, CI and release
steps.

## Out of scope

- Training our own model. The design keeps the weights in their own crate, so weights we train
  later could replace them without changing the inference code.
- The large Beat This! model (20M parameters, 78 MB). It does not fit on crates.io and, as
  published, scores 0.3 points more beat F and 1.1 more downbeat F on GTZAN than the small one.
- A learned key model. No permissively licensed one is known; it would need training. That is
  a separate scope.
- GPU inference, ONNX runtimes (`tract`, `ort`), real-time or streaming tracking.
- Changing any default. `StateSpace` stays the default tracker.

## Risks

- **Speed.** About 15–30× slower than the default analysis on one thread. This is why it is
  opt-in, and why `threads` exists. Callers who need speed keep the default.
- **Port fidelity.** Small float differences, the resampler, and torchaudio's spectrogram
  details (centre padding, window normalisation) can move beats. The staged golden tests are
  there to find which stage differs.
- **Development choices made on the large model.** See Evaluation: they may not carry over to
  the small model, and the first clean check is GTZAN.
- **Downbeats only as good as the meter rule.** A constant meter per track, as now. Pieces that
  change meter keep the error they have today.
- **Classical and expressive music** stay weak: Beat This! scores 76 % beat F on ASAP and 63 % on
  SMC in its own cross-validation.
- **Upstream changes.** JKU may publish new weights. The companion crate's version follows the
  checkpoint it holds; updating is a new release of that crate, and its results are re-run.

## Irreversible steps (each needs the owner's word at the time)

- Publishing `stratum-dsp-beat-model` to crates.io claims the name for good; versions can be
  yanked but not deleted.
- Publishing redistributes JKU's weights publicly under their MIT licence, with their notice.
- Releasing 2.3.0 with the new feature and config field makes them part of the stable 2.x API.

## Credit

The companion crate's README and stratum's README credit Beat This! and cite the paper:
F. Foscarin, J. Schlüter, G. Widmer. "Beat This! Accurate Beat Tracking Without DBN
Postprocessing." ISMIR 2024. Neither crate's name or description suggests JKU endorses it.

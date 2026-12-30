# Stratum DSP - Roadmap

The detailed plan for v2 is in
[`docs/superpowers/plans/2026-11-30-v2-roadmap.md`](docs/superpowers/plans/2026-11-30-v2-roadmap.md).
This page summarizes it.

## Status

- **1.0.0** (2025-12-18): first stable release. Tempogram BPM, key detection, beat grid.
- **1.1.0** (2026-11-30): correctness release (key mode bias, BPM precision, beat-grid timing).
- **1.2.0** (2026-12-01): `analyze_audio` split into pipeline stages; `analyze_bpm` and
  `analyze_key` added. Results unchanged. This is v2 phase 1.
- **1.3.0** (2026-12-01): key detection rework (v2 phase 3) and the public GiantSteps benchmark
  (v2 phase 2).
- **1.4.0** (2026-12-02): state-space beat tracker with downbeats from the audio (v2 phase 4)
  and the Ballroom/GTZAN beat benchmark.
- **1.4.1** (2026-12-02): fixes from the 1.3.0 code review (no-rhythm input, confidence range,
  config validation, BS.1770 loudness). Results unchanged.
- **1.5.0** (2026-12-02): tempo octave choice (v2 phase 5): fast music is no longer
  reported at half speed as often. GiantSteps Tempo Accuracy1 60.2 % → 71.9 %.
- **2.0.0** (2026-12-03): the 2.0 API (v2 phase 6). Breaking changes only; default results are the
  same as 1.5.0. [`MIGRATION.md`](MIGRATION.md) covers the upgrade.
- **2.1.0** (2026-12-03): waveform overview data, analysis with your own beat grid, and an
  optional `decode` feature with `decode_file` / `analyze_file` (v2 phase 7). Results unchanged.
- **2.2.0** (2026-12-03): about 3.4 times faster analysis with the same results (v2 phase 8);
  input with no rhythm reports no tempo instead of 40 BPM.
- **2.2.1** (2026-12-30): half the peak memory on tracks with an ambiguous tempo. Results
  unchanged.
- **2.3.0** (2026-12-30): waveform overview with your own frequency bands. Results unchanged.

## v2 phases

| # | Phase | Breaking? | Status |
|---|---|---|---|
| 1 | Pipeline split, `analyze_bpm` / `analyze_key` | No | Done (1.2.0) |
| 2 | Public benchmark: GiantSteps Key and GiantSteps Tempo, a reproducible runner, results in the README | No | Done ([`benchmarks/giantsteps/`](benchmarks/giantsteps/README.md)) |
| 3 | Key detection rework: fix the chroma front end, EDM key profiles, a separate development set, calibrated confidence | No | Done in 1.3.0 ([plan](docs/superpowers/plans/2026-12-01-v2-phase3-key-detection.md)) |
| 4 | Beat tracker rework (HMM state model and numerical underflow) | No | Done in 1.4.0 ([plan](docs/superpowers/plans/2026-12-01-v2-phase4-beat-tracker.md), [`benchmarks/beats/`](benchmarks/beats/README.md)) |
| 5 | Half/double-tempo errors (e.g. 174 reported as 87) | No | Done in 1.5.0 ([plan](docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md)) |
| 6 | 2.0 API: nested config with validation, `Option<Key>` instead of defaulting to C major, remove deprecated `numerical()`, drop the stub `ml` feature, real `methods_used` / `onset_method_consensus`, return the computed confidence; the 18 experiment switches that lost on the development sets removed | **Yes** | Done in 2.0.0 ([plan](docs/superpowers/plans/2026-12-02-v2-phase6-api-2.0.md), [`MIGRATION.md`](MIGRATION.md)) |
| 7 | Optional `decode` feature with `analyze_file()`, waveform overview data, analysis with a caller-supplied beat grid | No | Done in 2.1.0 ([plan](docs/superpowers/plans/2026-12-03-v2-phase7-features-2.1.md)). `decode` is off by default |
| 8 | Performance work, then re-measure the README's speed figures | No | Done in 2.2.0 ([plan](docs/superpowers/plans/2026-12-03-v2-phase8-performance-2.2.md)): about 3.4 times faster, same results; input with no rhythm reports no tempo instead of 40 BPM |

The breaking changes are collected in phase 6 so that 2.0 breaks users once. 2.0.0 ships right
after phase 6; phases 7 and 8 are additive and ship later as 2.x releases.

Phase 7 keeps the `decode` feature off by default, so that WebAssembly builds work and the
dependency tree stays small. Turn it on with `features = ["decode"]`.

## Earlier history

Phase-by-phase reports from the v0.x/v1.0 development (phases 1A–1F) are in
[`docs/progress-reports/`](docs/progress-reports/README.md). They are historical.

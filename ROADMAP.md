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

## v2 phases

| # | Phase | Breaking? | Status |
|---|---|---|---|
| 1 | Pipeline split, `analyze_bpm` / `analyze_key` | No | Done (1.2.0) |
| 2 | Public benchmark: GiantSteps Key and GiantSteps Tempo, a reproducible runner, results in the README | No | Done ([`benchmarks/giantsteps/`](benchmarks/giantsteps/README.md)) |
| 3 | Key detection rework: fix the chroma front end, EDM key profiles, a separate development set, calibrated confidence | No | Done in 1.3.0 ([plan](docs/superpowers/plans/2026-12-01-v2-phase3-key-detection.md)) |
| 4 | Beat tracker rework (HMM state model and numerical underflow) | No | Done in 1.4.0 ([plan](docs/superpowers/plans/2026-12-01-v2-phase4-beat-tracker.md), [`benchmarks/beats/`](benchmarks/beats/README.md)) |
| 5 | Half/double-tempo errors (e.g. 174 reported as 87) | No | Done in 1.5.0 ([plan](docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md)) |
| 6 | 2.0 API: nested config with validation, `Option<Key>` instead of defaulting to C major, remove deprecated `numerical()`, drop the stub `ml` feature, real `methods_used` / `onset_method_consensus`, return the computed confidence | **Yes** | Planned |
| 7 | Optional `decode` feature with `analyze_file()`, waveform overview data, analysis with a caller-supplied beat grid | No | Planned |
| 8 | Performance work, then re-measure the README's speed figures | No | Planned |

The breaking changes are collected in phase 6 so that 2.0 breaks users once.

## Earlier history

Phase-by-phase reports from the v0.x/v1.0 development (phases 1A–1F) are in
[`docs/progress-reports/`](docs/progress-reports/README.md). They are historical.

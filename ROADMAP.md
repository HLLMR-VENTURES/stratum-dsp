# Stratum DSP - Roadmap

The detailed plan for v2 is in
[`docs/superpowers/plans/2026-11-30-v2-roadmap.md`](docs/superpowers/plans/2026-11-30-v2-roadmap.md).
This page summarizes it.

## Status

- **1.0.0** (2025-12-18): first stable release. Tempogram BPM, key detection, beat grid.
- **1.1.0** (2026-11-30): correctness release (key mode bias, BPM precision, beat-grid timing).
- **1.2.0** (2026-12-01): `analyze_audio` split into pipeline stages; `analyze_bpm` and
  `analyze_key` added. Results unchanged. This is v2 phase 1.

## v2 phases

| # | Phase | Breaking? | Status |
|---|---|---|---|
| 1 | Pipeline split, `analyze_bpm` / `analyze_key` | No | Done (1.2.0) |
| 2 | Public benchmark: GiantSteps Key and GiantSteps Tempo, a reproducible runner, results in the README | No | Done ([`benchmarks/giantsteps/`](benchmarks/giantsteps/README.md)) |
| 3 | Beat tracker rework (HMM state model and numerical underflow) | No | Planned |
| 4 | Half/double-tempo errors (e.g. 174 reported as 87) | No | Planned |
| 5 | 2.0 API: nested config with validation, `Option<Key>` instead of defaulting to C major, remove deprecated `numerical()`, drop the stub `ml` feature, real `methods_used` / `onset_method_consensus`, return the computed confidence | **Yes** | Planned |
| 6 | Optional `decode` feature with `analyze_file()`, waveform overview data, analysis with a caller-supplied beat grid | No | Planned |
| 7 | Performance work, then re-measure the README's speed figures | No | Planned |

The breaking changes are collected in phase 5 so that 2.0 breaks users once.

## Earlier history

Phase-by-phase reports from the v0.x/v1.0 development (phases 1A–1F) are in
[`docs/progress-reports/`](docs/progress-reports/README.md). They are historical.

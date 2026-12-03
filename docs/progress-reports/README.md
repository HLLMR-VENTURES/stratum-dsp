# Progress reports (historical)

These reports were written during the development of v1.0.0 and earlier (phases 1A–1F, up to
December 2025). They are kept as a record of what was tried, measured and decided, and are not
updated.

Things that have changed since they were written include:

- the pipeline layout (`analyze_audio` was split into stages under `src/pipeline/` in 1.2.0),
- key detection (1.1.0 removed the separate major/minor score normalization),
- BPM precision and beat-grid timing (1.1.0),
- several `AnalysisConfig` defaults,
- the config names: 2.0 grouped `AnalysisConfig` and removed the experiment switches (see
  [`MIGRATION.md`](../../MIGRATION.md)).

For current behaviour see [`PIPELINE.md`](../../PIPELINE.md), the
[`CHANGELOG`](../../CHANGELOG.md) and the [API documentation](https://docs.rs/stratum-dsp).

## Index

| Phase | Topic | Reports |
|---|---|---|
| 1A | Preprocessing and onset detection | [Complete](PHASE_1A_COMPLETE.md), [Literature review](PHASE_1A_LITERATURE_REVIEW.md), [Validation](PHASE_1A_VALIDATION.md) |
| 1B | Period estimation (legacy BPM) | [Complete](PHASE_1B_COMPLETE.md), [Literature review](PHASE_1B_LITERATURE_REVIEW.md), [Validation](PHASE_1B_VALIDATION.md), [Benchmarks](PHASE_1B_BENCHMARKS.md) |
| 1C | Beat tracking | [Complete](PHASE_1C_COMPLETE.md), [Literature review](PHASE_1C_LITERATURE_REVIEW.md), [Validation](PHASE_1C_VALIDATION.md), [Benchmarks](PHASE_1C_BENCHMARKS.md) |
| 1D | Key detection | [Complete](PHASE_1D_COMPLETE.md), [Literature review](PHASE_1D_LITERATURE_REVIEW.md), [Validation](PHASE_1D_VALIDATION.md), [Benchmarks](PHASE_1D_BENCHMARKS.md) |
| 1E | Integration, tuning, confidence | [Complete](PHASE_1E_COMPLETE.md), [Final checklist](PHASE_1E_FINAL_CHECKLIST.md), [Literature review](PHASE_1E_LITERATURE_REVIEW.md), [Validation](PHASE_1E_VALIDATION.md), [Benchmarks](PHASE_1E_BENCHMARKS.md) |
| 1F | Tempogram BPM | [Complete](PHASE_1F_COMPLETE.md), [Literature review](PHASE_1F_LITERATURE_REVIEW.md), [Validation](PHASE_1F_VALIDATION.md), [Benchmarks](PHASE_1F_BENCHMARKS.md) |
| 1F | Tempogram planning | [Pivot evaluation and plan](TEMPOGRAM_PIVOT_EVALUATION.md), [Hybrid approach (proposal)](TEMPOGRAM_HYBRID_APPROACH.md) |

`PHASE_1F_VALIDATION.md` and `PHASE_1F_BENCHMARKS.md` are the sources of the accuracy and
speed figures in the README.

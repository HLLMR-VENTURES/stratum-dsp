# Contributing to Stratum DSP

Contributions are welcome. This page covers setup, checks and how to submit a change.
[`DEVELOPMENT.md`](DEVELOPMENT.md) has the details of building, testing and validating.

## Setup

You need:

- **Rust**, stable toolchain
- **Python 3**, only for the validation scripts and test-fixture generation
- **Git**

```sh
cargo build
cargo test --all-features
```

## Before you open a pull request

Run the same checks as CI:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
cargo doc --no-deps --all-features
```

All four must pass. `cargo doc` must produce no warnings.

## Project structure

- **`src/lib.rs`**: public entry points (`analyze_audio`, `analyze_bpm`, `analyze_key`)
- **`src/pipeline/`**: internal stages the entry points are built from
- **`src/config.rs`**: configuration defaults and tuning knobs
- **`src/features/`**: core algorithms (onset, tempo, beat, chroma, key)
- **`src/preprocessing/`**: normalization and silence trimming
- **`src/analysis/`**: result types and confidence scoring
- **`examples/`**: CLI tools (single-file and batch)
- **`tests/`**: integration, golden-output and regression tests
- **`validation/`**: Python validation harness (FMA Small)
- **`docs/`**: literature notes, historical reports, plans

## Code style

- Format with `cargo fmt`; keep `cargo clippy` clean.
- Document public items with `///` doc comments.
- Use `log::debug!` for diagnostics, not `println!`.

## Changing behaviour

### Algorithm changes

1. **Cite the reference.** Add a summary to `docs/literature/` if you introduce a new algorithm.
2. **Update `PIPELINE.md`** where the change affects the runtime flow.
3. **Add tests**: unit tests for the algorithm, integration tests for end-to-end behaviour.
4. **Golden outputs**: if results change on purpose, regenerate `tests/golden/` on Windows and
   Linux and explain why in the commit message (see `DEVELOPMENT.md`).
5. **Measure**: run the benchmark if speed may change, and the validation scripts if accuracy
   may change.

### Configuration options

- Add new options to `AnalysisConfig` in `src/config.rs`, with the default in the doc comment
  and in `Default::default()`.
- Add a CLI flag in `examples/analyze_file.rs` if it helps experiments.

## Submitting changes

1. Fork the repository (external contributors) and create a branch.
2. Make the change, with tests and docs.
3. Run the checks above.
4. Add a line under `## [Unreleased]` in `CHANGELOG.md` for user-visible changes.
5. Open a pull request against `main` describing what changed and why. `main` only accepts
   changes through pull requests, and CI must pass.

### Commit messages

- Present tense, short first line (under 72 characters), optional body for the "why".
- A type prefix is customary: `feat:`, `fix:`, `docs:`, `refactor:`, `test:`.

Examples:
- `fix: correct minor key template alignment in K-K profiles`
- `docs: update README with validation results table`

## Where the project is going

See [`ROADMAP.md`](ROADMAP.md).

## Questions

- `DEVELOPMENT.md`: build/test/bench workflows
- `PIPELINE.md`: algorithm details and runtime flow
- Open an issue for questions or discussion.

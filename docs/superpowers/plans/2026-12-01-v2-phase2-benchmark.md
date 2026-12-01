# v2 Phase 2: Public Benchmark (GiantSteps) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** a reproducible, public accuracy and speed benchmark for `analyze_bpm` and `analyze_key` on GiantSteps Tempo and GiantSteps Key, with results committed to the repo and shown in the README. These numbers replace the README's figures, which came from a private library and can't be checked.

**Architecture:**
- The runner is a Cargo example, `examples/giantsteps/`. It uses only existing dev-dependencies (`symphonia` for MP3 decoding, `rayon`, `serde_json`), so the library's dependencies don't change.
- Scoring lives in a separate module with unit tests. The example sets `test = true`, so `cargo test` runs those tests in CI.
- A PowerShell script fetches the data into the git-ignored `.bench-data/`.
- The benchmark is a local command; CI does not run it. Its output is `benchmarks/giantsteps/results.json` (summary plus one row per track) and a generated `benchmarks/giantsteps/RESULTS.md`, both committed.

**Tech Stack:** Rust 2021, symphonia 0.5, rayon, serde_json; Windows PowerShell 5.1 for the fetch script.

**Owner decisions (2026-12-01):**
- Download the GiantSteps audio locally: yes.
- Run the benchmark in CI: no. It is a documented local command whose results are committed.

---

## Facts checked before planning (2026-12-01)

| Item | Finding | How checked |
|---|---|---|
| Original audio host | `geo-samples.beatport.com/lofi/<id>.LOFI.mp3` returns **404** | `curl -I` |
| Current audio host | `https://www.cp.jku.at/datasets/giantsteps/backup/<id>.LOFI.mp3`: 200, `audio/mpeg`, about 1.4 MB | `curl -I` on 2 ids; the datasets' own `audio_dl.sh` v0.3 (2025-03-19) uses it as primary |
| GiantSteps Key | 604 tracks; `annotations/key/<id>.LOFI.key`, one line such as `C minor` or `Eb major` (flats, no trailing newline); `md5/<id>.LOFI.md5` | cloned `GiantSteps/giantsteps-key-dataset` |
| GiantSteps Tempo | 664 tracks; v1 `annotations/tempo/<id>.LOFI.bpm` (e.g. `126`); v2 `annotations_v2/tempo/<id>.LOFI.bpm` (e.g. `127.0`, Schreiber & Müller 2018); v2 = `0.0` for 3 tracks without a tempo | cloned `GiantSteps/giantsteps-tempo-dataset`; its README |
| Licence | Annotations CC BY-SA 4.0 (per mirdata; the repos state none). Audio: rights holders'; not redistributed | mirdata quick reference |
| Key scoring | mir_eval `key.weighted_score`: same 1.0; estimate a fifth **above** the reference, same mode 0.5; relative 0.3; parallel 0.2; else 0. `allow_descending_fifths` defaults to False, and mir_eval warns the default will change | `mir_eval/key.py` on `main` |
| Tempo scoring | Accuracy1: \|est − ref\| ≤ 4 % of ref. Accuracy2: the same against ref × {1, 2, 3, ½, ⅓} | Gouyon et al. 2006; standard in the GiantSteps papers |

The annotations are **not** vendored into this repo (CC BY-SA share-alike). The fetch script clones them.

## Files

- Create `scripts/fetch_giantsteps.ps1`: clones both annotation repos into `.bench-data/{key,tempo}` and downloads md5-verified audio. It is idempotent: it skips files that already verify. (`scripts/` is already excluded from the published crate.)
- Modify `.gitignore`: add `.bench-data/`.
- Create `examples/giantsteps/scoring.rs`: `parse_key`, `key_score` (`KeyRelation`), `tempo_accuracy` (`acc1`, `acc2`), with unit tests.
- Create `examples/giantsteps/main.rs`: CLI, data loading, decoding, the parallel run, output.
- Modify `Cargo.toml`: `[[example]] name = "giantsteps"`, `path = "examples/giantsteps/main.rs"`, `test = true`.
- Create `benchmarks/giantsteps/results.json` and `benchmarks/giantsteps/RESULTS.md`, both generated.
- Create `benchmarks/giantsteps/README.md`: how to reproduce, data sources, licence note, metric definitions, references.
- Modify `README.md`: replace the "Validation Results" section and the numbers in "Known Limitations" with GiantSteps numbers and a link.
- Modify `CHANGELOG.md`: add an `## [Unreleased]` entry.

## Task 1: Data fetch

- [ ] Add `.bench-data/` to `.gitignore`.
- [ ] Write `scripts/fetch_giantsteps.ps1` (PowerShell 5.1: no `&&`, no ternary). It takes `-DataDir` (default `.bench-data` next to the repo root). For each of `key` and `tempo`:
  - `git clone --depth 1` the dataset repo if it's missing.
  - For each `md5/*.md5`, if `audio/<id>.mp3` is missing or `Get-FileHash -Algorithm MD5` doesn't match, download it from the JKU mirror with `Invoke-WebRequest -UseBasicParsing`, retrying up to 3 times.
  - Print downloaded, already-present and failed counts. Exit with a non-zero code if any file failed.
- [ ] Test it with `powershell.exe -NoProfile -File scripts/fetch_giantsteps.ps1` on the already-downloaded data. Expected: every file reports already present, 0 failed.
- [ ] Commit: `bench: GiantSteps fetch script (md5-verified, JKU mirror)`.

## Task 2: Scoring (TDD)

`scoring.rs` API:
```rust
pub fn parse_key(s: &str) -> Option<Key>;            // "Eb minor" -> Key::Minor(3); accepts # and b, case-insensitive mode
pub enum KeyRelation { Same, FifthAbove, FifthBelow, Relative, Parallel, Other }
pub fn key_relation(reference: Key, estimate: Key) -> KeyRelation;
impl KeyRelation {
    pub fn mirex_score(self) -> f64;                 // mir_eval default: FifthBelow = 0.0
    pub fn score_allow_descending_fifths(self) -> f64; // FifthBelow = 0.5
}
pub struct TempoHit { pub acc1: bool, pub acc2: bool }
pub fn tempo_accuracy(reference: f64, estimate: f64) -> TempoHit; // 4 % tolerance
```
- [ ] Write the tests first. Each must fail before the implementation exists:
  - `parse_key`: "C minor", "Eb major", "F# minor", "Bb minor", "Db major" and garbage, which gives `None`.
  - `key_relation`, checked against mir_eval semantics:
    - C maj / C maj → Same.
    - C maj / G maj → FifthAbove.
    - C maj / F maj → FifthBelow.
    - C maj / A min → Relative.
    - A min / C maj → Relative.
    - C maj / C min → Parallel.
    - C maj / D maj → Other.
    - A min / E min → FifthAbove.
  - Scores: 1.0, 0.5, 0.0 (default) or 0.5 (descending), 0.3, 0.2, 0.0.
  - `tempo_accuracy`:
    - 120 vs 124.8 → acc1 (4.0 % is the boundary, inclusive).
    - 120 vs 125 → neither.
    - 87 vs 174 → acc2 only.
    - 120 vs 40 → acc2 (⅓).
    - 120 vs 180 → neither (3/2 is not in the set).
- [ ] Implement and run `cargo test --example giantsteps`; all tests must pass.
- [ ] Commit: `bench: GiantSteps scoring (mir_eval key weights, tempo Accuracy1/2)`.

## Task 3: Runner

CLI: `cargo run --release --example giantsteps -- [--data .bench-data] [--dataset key|tempo|all] [--limit N] [--jobs N] [--out benchmarks/giantsteps]`.
- [ ] **Load each dataset.**
  - Key: pair each `annotations/key/<id>.LOFI.key` with its `audio/<id>.LOFI.mp3`.
  - Tempo: pair each `annotations_v2/tempo/<id>.LOFI.bpm` (primary) and `annotations/tempo/<id>.LOFI.bpm` (v1) with its audio. Skip v2 values ≤ 0 and record how many were skipped.
  - Fail with a clear message pointing at `scripts/fetch_giantsteps.ps1` if the data is missing.
- [ ] **Decode.** Decode each MP3 to mono f32 with symphonia, using the same approach as `examples/analyze_batch.rs` (downmix by averaging channels).
- [ ] **Analyze.** Run `analyze_key` (key set) or `analyze_bpm` (tempo set) with `AnalysisConfig::default()`, in parallel across files with rayon (default jobs = CPUs − 1). Time each call. An analysis or decode error counts as wrong and is recorded in its row.
- [ ] **`results.json`.**
  - `meta`: crate version, git commit of this repo (`git rev-parse --short HEAD`, or "unknown"), commit of each dataset clone, date, jobs, OS.
  - `key` summary: n, errors, MIREX weighted score, weighted score with descending fifths, the count and % for each relation.
  - `tempo` summary: for v2 and v1, n, Accuracy1, Accuracy2 and errors.
  - `timing`: decode and analysis seconds, median ms per track, tracks per second.
  - `tracks`: one row per track with id, reference, estimate, confidence, relation or acc1/acc2, and error.
  - Write it with stable ordering (tracks sorted by id) so diffs between runs are readable.
- [ ] **`RESULTS.md`.** Generate it from the same data: the summary tables plus how it was produced.
- [ ] **Try it small.** Run `--limit 20` for each dataset; check the per-track rows by hand against the annotations for 3 tracks.
- [ ] Commit: `bench: GiantSteps runner (examples/giantsteps)`.

## Task 4: Full run

- [ ] Run `cargo run --release --example giantsteps -- --dataset all`. Expected: 604 key tracks and 661 tempo tracks with v2 annotations; decode errors are 0 or explained.
- [ ] Sanity checks:
  - The tempo errors should be dominated by ½× and 2× (the known octave issue), which shows up as Accuracy2 well above Accuracy1.
  - The key relation counts should add up to n.
- [ ] Commit `results.json` and `RESULTS.md`: `bench: GiantSteps results for <version>@<commit>`.

## Task 5: Docs

- [ ] Write `benchmarks/giantsteps/README.md`. It covers:
  - what it measures, and what it doesn't (2-minute previews, EDM only, a single global key/tempo per track);
  - how to reproduce it (PowerShell fetch, the `cargo run` command; on Linux/macOS, the dataset repos' own `audio_dl.sh` uses the same mirror);
  - the metric definitions with references:
    - Knees et al., ISMIR 2015;
    - Schreiber & Müller, ISMIR 2018;
    - mir_eval key scoring;
    - Gouyon et al. 2006;
  - the licence note.
- [ ] Update `README.md`:
  - Replace "Validation Results" with "Accuracy (GiantSteps)". It holds the key table (MIREX score, exact %) and the tempo table (Accuracy1, Accuracy2 on v2, plus v1 for comparison with the literature), and links to the benchmark README.
  - Remove or footnote the private-library numbers ("previous figures came from a private library and are retired").
  - Update the numbers in "Known Limitations" so they agree.
- [ ] Add a `CHANGELOG.md` `[Unreleased]` → Added entry: "Public GiantSteps benchmark (`examples/giantsteps`, `benchmarks/giantsteps/`)".
- [ ] Gate: `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-features` (including the example's tests) and `cargo doc --no-deps --all-features`, on Windows and in WSL Linux.
- [ ] Commit, push and open a PR to `main`.

## Out of scope

- Improving accuracy (phases 3 and 4). The benchmark measures today's behaviour.
- Beat-tracking evaluation. GiantSteps has no beat annotations; that needs a different dataset and a later decision.
- Running the benchmark in CI (owner decision).

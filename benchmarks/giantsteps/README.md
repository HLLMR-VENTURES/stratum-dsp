# GiantSteps benchmark

A public, reproducible measure of stratum-dsp's key and tempo accuracy, using two standard datasets of electronic dance music. Results: [RESULTS.md](RESULTS.md) (generated) and [results.json](results.json) (summary plus one row per track).

## What it measures

| Dataset | Tracks | Function | Reference |
|---|---|---|---|
| [GiantSteps Key](https://github.com/GiantSteps/giantsteps-key-dataset) | 604 | `analyze_key` | One global key per track |
| [GiantSteps Tempo](https://github.com/GiantSteps/giantsteps-tempo-dataset) | 664 | `analyze_bpm` | One global tempo per track: v2 (crowdsourced, primary) and v1 (original) |

Every track is analyzed with `AnalysisConfig::default()`.

### Development sets

Key and tempo defaults are tuned on separate datasets, so the numbers above are not fitted to
the test sets.

**Key: GiantSteps MTG Key.**
- **Dataset:** [GiantSteps MTG Key](https://github.com/GiantSteps/giantsteps-mtg-key-dataset),
  1,486 EDM tracks, none of them in GiantSteps Key.
- **Tracks used:** the 1,159 with a single key and the highest annotator confidence (`C` = 2).
- **Results:** its summary is quoted in the README and the phase 3 plan, but not committed
  here. The annotation repository declares no licence, so per-track results, which repeat its
  labels, stay local.
- **Running it:** `--dataset mtg-key` runs it, after
  `scripts\fetch_giantsteps.ps1 -Datasets mtg-key` (about 2.1 GB).

**Tempo: MTG Tempo** (since phase 5, used to choose the tempo octave rule).
- **Dataset:** a manually tapped tempo (Schreiber & Müller 2018) for the same 1,159 MTG Key
  tracks. Two have tempo 0 and are left out, so 1,157 count. The annotations come from the
  [tempo_eval](https://github.com/tempoeval/tempo_eval) repository (ISC licence) at a pinned
  commit; its README says they were meant for training and have not been verified.
- **Results:** quoted in the README and the
  [phase 5 plan](../../docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md), not
  committed here (per-track rows would repeat MTG Key's labels).
- **Running it:** `--dataset mtg-tempo` runs it, after
  `scripts\fetch_giantsteps.ps1 -Datasets mtg-key,mtg-tempo`. It uses the MTG Key audio.

**Limits of what it shows:**
- All tracks are EDM, so other genres are not covered.
- The audio is 2-minute previews (MP3), not full tracks.
- Each track has a single global key and tempo, so key changes and tempo changes are not scored.
- Beat-grid accuracy is not measured: GiantSteps has no beat annotations.

## Metrics

**Key**, scored like [mir_eval](https://github.com/mir-evaluation/mir_eval) `key.weighted_score` with its default settings:

| Estimate vs reference | Score |
|---|---|
| Same key | 1.0 |
| Same mode, a perfect fifth above | 0.5 |
| Relative major/minor (same key signature) | 0.3 |
| Parallel major/minor (same tonic) | 0.2 |
| Anything else | 0.0 |

The headline number is the mean score as a percentage. A fifth *below* scores 0, as in mir_eval's current default. That is the MIREX rule before 2017. Since 2017 MIREX also gives a fifth below 0.5 ([mir_eval docs](https://mir-eval.readthedocs.io/latest/api/key.html), `allow_descending_fifths`), and mir_eval has announced it will make that its default. `results.json` and `RESULTS.md` give both, plus the exact-match rate and how many tracks fall into each category. In `results.json`, `mirex_weighted_score` uses the default (pre-2017) rule and `weighted_score_with_descending_fifths` the current MIREX rule.

**Tempo** (Gouyon et al. 2006):
- **Accuracy1:** the estimate is within ±4 % of the reference.
- **Accuracy2:** the estimate is within ±4 % of the reference times 1, 2, 3, ½ or ⅓. This forgives picking the wrong metrical level, such as half or double tempo.

The gap between the two is the octave-error rate. RESULTS.md shows which level each wrong estimate landed on.

**Key confidence:** RESULTS.md groups tracks by `key_confidence` and shows how often the key is exactly right in each range. For a calibrated confidence, the two numbers agree.

**Speed:** the median analysis time per track, excluding MP3 decoding. The published run uses one worker thread, so the per-track time isn't inflated by other threads.

## Reproducing

You need git, Rust and about 2 GB of disk space.

**1. Get the data.**

Run in PowerShell, from the repository root:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\fetch_giantsteps.ps1
```

This clones the two annotation repositories into `.bench-data\` (git-ignored) and downloads the audio previews from the dataset authors' mirror at JKU. Every file is checked against the dataset's md5 list. Re-running resumes the download and repairs bad files.

On Linux or macOS, clone the two repositories into `.bench-data/key` and `.bench-data/tempo`, then run `bash audio_dl.sh` inside each one. Their scripts download from the same mirror.

**2. Run the benchmark.**

```powershell
cargo run --release --features decode --example giantsteps -- --jobs 1
```

A full run writes `benchmarks/giantsteps/results.json` and `RESULTS.md`. A run with `--dataset key`, `--dataset tempo` or `--limit N` only prints its results, unless you pass `--out DIR`. Run with `--help` for all options.

**Notes on reproducing:**
- **Linux vs Windows:** results can differ slightly between the two, by a few tracks, because floating-point results aren't identical across platforms. The published numbers come from Linux (Ubuntu 24.04 under WSL2).
- **Parallel runs on Windows:** these are currently much slower than serial ones (see "Known Limitations" in the main README). Use `--jobs 1` on Windows.

## Data and licences

- **Annotations:** CC BY-SA 4.0, by the GiantSteps project. They are not copied into this repository; the fetch script clones them. MTG Tempo: ISC licence (tempo_eval); the fetch script downloads the file at a pinned commit and checks its SHA-256.
- **Audio:** owned by its rights holders, and not redistributed here. Each user downloads it from the dataset's own mirror. The original Beatport preview host stopped serving these files; it was returning 404 as of 2026-12-01.

## References

- P. Knees, Á. Faraldo, P. Herrera, R. Vogl, S. Böck, F. Hörschläger, M. Le Goff. "Two Data Sets for Tempo Estimation and Key Detection in Electronic Dance Music Annotated from User Corrections." ISMIR 2015.
- H. Schreiber, M. Müller. "A Crowdsourced Experiment for Tempo Estimation of Electronic Dance Music." ISMIR 2018. (Tempo annotations v2.)
- H. Schreiber, M. Müller. "A Single-Step Approach to Musical Tempo Estimation Using a Convolutional Neural Network." ISMIR 2018. (MTG Tempo.)
- F. Gouyon, A. Klapuri, S. Dixon, M. Alonso, G. Tzanetakis, C. Uhle, P. Cano. "An Experimental Comparison of Audio Tempo Induction Algorithms." IEEE TASLP, 2006.
- C. Raffel et al. "mir_eval: A Transparent Implementation of Common MIR Metrics." ISMIR 2014.

# Stratum DSP

[![Crates.io](https://img.shields.io/crates/v/stratum-dsp.svg)](https://crates.io/crates/stratum-dsp)
[![Docs.rs](https://docs.rs/stratum-dsp/badge.svg)](https://docs.rs/stratum-dsp)
[![CI](https://github.com/HLLMR-VENTURES/stratum-dsp/actions/workflows/ci.yml/badge.svg)](https://github.com/HLLMR-VENTURES/stratum-dsp/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Audio analysis for DJ software, in Rust: tempo (BPM), musical key and beat grid.

The library works on decoded samples. With default features it has no C dependencies; its
runtime dependencies are `rustfft`, `serde` and `log`.

## Features

- **Tempo (BPM)** with a confidence score. FFT and autocorrelation tempograms (after Grosche et al.
  2010), multi-band and multi-resolution candidate scoring against half/double-tempo errors,
  and a final refinement step for sub-BPM precision.
- **Key** (24 major and minor keys) with a confidence and a tonal-clarity score. Chroma/HPCP
  features matched against Krumhansl-Kessler templates. Keys can be written as note names
  (`Am`), in alphanumeric notation (`8A`) or in Open Key notation (`1m`).
- **Beat grid**: beat, downbeat and bar times in seconds from the start of the input, with a
  stability score.
- **Preprocessing**: peak, RMS or LUFS (ITU-R BS.1770-4) normalization, and leading/trailing
  silence trimming.
- **Confidence scoring**: `compute_confidence` combines the BPM, key and grid scores into an
  overall score with flags.

## Installation

```toml
[dependencies]
stratum-dsp = "1.2"
```

## Usage

`analyze_audio` takes mono `f32` samples in `[-1.0, 1.0]` and a sample rate. Decoding files
and mixing to mono are up to you. [`examples/analyze_file.rs`](examples/analyze_file.rs) shows
one way to do it with [Symphonia](https://crates.io/crates/symphonia).

```rust
use stratum_dsp::{analyze_audio, compute_confidence, AnalysisConfig, AnalysisError};

fn main() -> Result<(), AnalysisError> {
    // A 120 BPM click track stands in for your decoded audio here.
    let sample_rate = 44_100;
    let samples: Vec<f32> = (0..sample_rate as usize * 10)
        .map(|i| if i % 22_050 < 441 { 0.8 } else { 0.0 })
        .collect();

    let result = analyze_audio(&samples, sample_rate, AnalysisConfig::default())?;
    let confidence = compute_confidence(&result);

    println!("BPM: {:.2} (confidence {:.2})", result.bpm, confidence.bpm_confidence);
    println!(
        "Key: {} / {} (confidence {:.2})",
        result.key.name(),
        result.key.alphanumeric(),
        confidence.key_confidence
    );
    println!(
        "Beats: {}, grid stability {:.2}",
        result.beat_grid.beats.len(),
        result.grid_stability
    );
    Ok(())
}
```

If you only need tempo or key, `analyze_bpm` and `analyze_key` run only the stages they need.
They return the same values as the matching fields of `analyze_audio` for the same input and
config.

```rust
use stratum_dsp::{analyze_bpm, analyze_key, AnalysisConfig, AnalysisError};

fn main() -> Result<(), AnalysisError> {
    let sample_rate = 44_100;
    let samples: Vec<f32> = (0..sample_rate as usize * 10)
        .map(|i| if i % 22_050 < 441 { 0.8 } else { 0.0 })
        .collect();

    let tempo = analyze_bpm(&samples, sample_rate, AnalysisConfig::default())?; // TempoResult
    let key = analyze_key(&samples, sample_rate, AnalysisConfig::default())?; // KeyResult
    println!("{:.2} BPM, {} beats, key {}", tempo.bpm, tempo.beat_grid.beats.len(), key.key.name());
    Ok(())
}
```

Things to know about the results:

- `bpm` is `0.0` when no tempo could be estimated. The beat grid is then empty.
- When key detection can't run (for example on very short input), the key is `Key::Major(0)`
  (C major) with `key_confidence` `0.0`. Check the confidence before using the key.
- Beat-grid times are seconds from the start of the samples you passed in, including any
  leading silence. `metadata.duration_seconds` is the length *after* silence trimming.
- `analyze_audio` does not include `compute_confidence`'s output in its result. Call
  `compute_confidence` yourself if you need it.

### Key notation

| Method | C major | A minor |
|---|---|---|
| `Key::name()` | `C` | `Am` |
| `Key::alphanumeric()` | `8B` | `8A` |
| `Key::open_key()` | `1d` | `1m` |

`Key::from_alphanumeric` and `Key::from_open_key` parse those formats. `Key::numerical()` and
`Key::from_numerical()` are deprecated since 1.1.0: their numbering matches no common key
wheel (C major is `1A`).

### Configuration

`AnalysisConfig::default()` is the tuned configuration. Most of its fields are tuning knobs
for tempo and key detection. The ones you are most likely to change are:

| Field | Default | Effect |
|---|---|---|
| `min_bpm`, `max_bpm` | `40.0`, `240.0` | Tempo search range |
| `normalization` | `NormalizationMethod::Peak` | Peak, RMS or LUFS normalization |
| `enable_normalization` | `true` | Set to `false` to skip normalization |
| `enable_silence_trimming` | `true` | Set to `false` to skip silence trimming |
| `min_amplitude_db` | `-40.0` | Level below which a frame counts as silent |
| `emit_tempogram_candidates` | `false` | Put the top tempo candidates in `metadata.tempogram_candidates` |

The full list, with defaults, is in the
[`AnalysisConfig` docs](https://docs.rs/stratum-dsp/latest/stratum_dsp/config/struct.AnalysisConfig.html).
The tuning fields may change in a future major release.

### Cargo features

| Feature | Default | Effect |
|---|---|---|
| `ml` | off | Placeholder for ML refinement; nothing in it works yet. Adds the `ml` module and an `ort` (ONNX Runtime) dependency. Its functions return `AnalysisError::NotImplemented` or an empty result, and `analyze_audio` does not use it. |

## Command-line examples

The repository has two example programs. They decode files with Symphonia, which is a
dev-dependency, so it isn't added to your build when you depend on the crate.

```sh
# One file; --json prints the full result as JSON
cargo run --release --example analyze_file -- --json path/to/track.mp3

# Many files in parallel (default: one worker per CPU core, minus one)
cargo run --release --example analyze_batch -- --jobs 4 track1.mp3 track2.flac
```

`analyze_file` also accepts flags for most `AnalysisConfig` fields. Run it with no arguments
to list them.

## Accuracy and speed

> These numbers were measured on **v1.0.0**, before the 1.1.0 changes to key detection and
> BPM precision, and have not been re-measured since. The accuracy figures come from a
> **private music library** and can't be reproduced by others. A public benchmark
> (GiantSteps Key and GiantSteps Tempo) is in progress for v2 and will replace this section.

**Accuracy** on 155 tracks from a private library (Beatport and ZipDJ purchases), with tempo
and key taken from the vendors' tags:

| Metric | Result |
|---|---|
| BPM within ±2 BPM | 87.7% (136/155) |
| BPM within ±5 BPM | 88.4% (137/155) |
| BPM within ±10 BPM | 89.0% (138/155) |
| BPM mean absolute error | 6.08 BPM |
| Key, exact match | 72.1% (of the 68 tracks with a key tag) |

On the same tracks, Mixed In Key's tags reached 98.1% within ±2 BPM and 72.1% key accuracy.
On 30 tracks of the public FMA Small dataset, used during development, BPM accuracy within
±2 BPM was 56.7%.

**Speed** (v1.0.0; the machine was not recorded):

- 30 s synthetic sine wave, Criterion benchmark (`cargo bench`): about 205 ms.
- 40 tracks from FMA Small, one worker: median 221 ms per track, 2.8 tracks/s.
- The same 40 tracks with CPU−1 parallel workers: 21.3 tracks/s.

Details: [`docs/progress-reports/PHASE_1F_VALIDATION.md`](docs/progress-reports/PHASE_1F_VALIDATION.md)
and [`docs/progress-reports/PHASE_1F_BENCHMARKS.md`](docs/progress-reports/PHASE_1F_BENCHMARKS.md).

## Known limitations

- **Half/double tempo.** In the v1.0.0 measurement about 12% of tracks got a tempo-family
  error (½×, 2×, ⅔×). Fast tracks are sometimes reported at half speed (174 → 87), and tempos
  below 60 BPM can be confused with their double.
- **Key on weak tonality.** Tracks with heavy percussion or little harmonic content get low key
  confidence. Treat a `key_confidence` below about 0.3 as unreliable.
- **Beat tracker.** The HMM beat tracker has known defects that the [roadmap](ROADMAP.md)
  schedules for rework.
- **Sample rate.** Tuned at 44.1 kHz. Other rates work, but their accuracy hasn't been measured.
- **CPU only.** There is no GPU path.

## How it works

[`PIPELINE.md`](PIPELINE.md) describes each stage, what it does and where its code lives. The
main references are:

- Tempo: Grosche, P., Müller, M., & Kurth, F. (2010). *Cyclic Tempogram—A Mid-Level Tempo
  Representation for Music Signals*. ICASSP.
- Key: Krumhansl, C. L., & Kessler, E. J. (1982). *Tracing the Dynamic Changes in Perceived
  Tonal Organization in a Spatial Representation of Musical Keys*. Psychological Review.
- Beat tracking: Ellis, D. P. W. (2007). *Beat Tracking by Dynamic Programming*. Journal of New
  Music Research.
- Loudness: ITU-R BS.1770-4.

Summaries of these and other papers are in [`docs/literature/`](docs/literature/README.md).

## Documentation

- [API documentation](https://docs.rs/stratum-dsp) on docs.rs
- [`PIPELINE.md`](PIPELINE.md): runtime flow and decision points
- [`DEVELOPMENT.md`](DEVELOPMENT.md): build, test, benchmark, validate
- [`CONTRIBUTING.md`](CONTRIBUTING.md): how to contribute
- [`ROADMAP.md`](ROADMAP.md): what is planned
- [`CHANGELOG.md`](CHANGELOG.md): release history
- [`docs/`](docs/README.md): literature notes and historical development reports

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT),
at your option.

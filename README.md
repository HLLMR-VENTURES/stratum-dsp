# Stratum DSP

[![Crates.io](https://img.shields.io/crates/v/stratum-dsp.svg)](https://crates.io/crates/stratum-dsp)
[![Docs.rs](https://docs.rs/stratum-dsp/badge.svg)](https://docs.rs/stratum-dsp)
[![Downloads](https://img.shields.io/crates/d/stratum-dsp.svg)](https://crates.io/crates/stratum-dsp)
[![CI](https://github.com/HLLMR-VENTURES/stratum-dsp/actions/workflows/ci.yml/badge.svg)](https://github.com/HLLMR-VENTURES/stratum-dsp/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Audio analysis for DJ software, in Rust: tempo (BPM), musical key and beat grid.

The analysis works on decoded samples. With default features it has no C dependencies; its
runtime dependencies are `rustfft`, `serde` and `log`. The optional `decode` feature adds file
decoding with [Symphonia](https://crates.io/crates/symphonia).

## Features

- **Tempo (BPM)** with a confidence score. FFT and autocorrelation tempograms (after Grosche et al.
  2010), multi-band and multi-resolution candidate scoring against half/double-tempo errors,
  a check that doubles slow estimates when the snare and hi-hats move at twice the speed
  (174 BPM drum & bass is not reported as 87), and a final refinement step for sub-BPM
  precision.
- **Key** (24 major and minor keys) with a confidence and a tonal-clarity score. HPCP chroma
  features matched by correlation against key profiles measured on electronic dance music
  (Faraldo 2017). The confidence estimates the probability that the key is right. Keys can be
  written as note names (`Am`), in alphanumeric notation (`8A`) or in Open Key notation (`1m`).
- **Beat grid**: beat, downbeat and bar times in seconds from the start of the input, with a
  stability score. A tempo-and-phase state-space tracker (after Krebs et al. 2015) follows tempo
  drift and keeps its phase through breakdowns. Downbeats come from where the kick and bass land.
- **Your own beat grid**: analysis with beat times you already have, for example a grid set by
  hand in DJ software. Downbeats and key come from the audio.
- **Waveform overview**: peak, RMS and low/mid/high band levels per point, for drawing a track.
- **File decoding** (optional `decode` feature): MP3, AAC, ALAC, FLAC, WAV, AIFF and Vorbis to
  mono samples.
- **Preprocessing**: peak, RMS or LUFS (ITU-R BS.1770-4) normalization, and leading/trailing
  silence trimming.
- **Confidence scoring**: every result has an overall score that combines the BPM, key and
  grid scores, with flags for low scores.

## Installation

```toml
[dependencies]
stratum-dsp = "2"
```

Needs Rust 1.87 or later.

Upgrading from 1.x? [`MIGRATION.md`](MIGRATION.md) lists every change, with the 1.x and 2.0
code side by side. Default BPM, key and beat results are the same as in 1.5.0.

## Usage

`analyze_audio` takes mono `f32` samples in `[-1.0, 1.0]` and a sample rate. To decode audio
files as well, turn on the `decode` feature (see [Decoding files](#decoding-files)).

```rust
use stratum_dsp::{analyze_audio, AnalysisConfig, AnalysisError};

fn main() -> Result<(), AnalysisError> {
    // A 120 BPM click track stands in for your decoded audio here.
    let sample_rate = 44_100;
    let samples: Vec<f32> = (0..sample_rate as usize * 10)
        .map(|i| if i % 22_050 < 441 { 0.8 } else { 0.0 })
        .collect();

    let result = analyze_audio(&samples, sample_rate, &AnalysisConfig::default())?;

    println!("BPM: {:.2} (confidence {:.2})", result.bpm, result.bpm_confidence);
    // `key` is an Option: None when key detection could not run.
    match result.key {
        Some(key) => println!(
            "Key: {} / {} (confidence {:.2})",
            key.name(),
            key.alphanumeric(),
            result.key_confidence
        ),
        None => println!("Key: none"),
    }
    println!(
        "Beats: {}, grid stability {:.2}",
        result.beat_grid.beats.len(),
        result.grid_stability
    );
    println!("Overall confidence: {:.2}", result.confidence.overall_confidence);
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

    let tempo = analyze_bpm(&samples, sample_rate, &AnalysisConfig::default())?; // TempoResult
    let key = analyze_key(&samples, sample_rate, &AnalysisConfig::default())?; // KeyResult
    println!("{:.2} BPM, {} beats, key {}", tempo.bpm, tempo.beat_grid.beats.len(), key.key.map_or("none".to_string(), |k| k.name()));
    Ok(())
}
```

Things to know about the results:

- `bpm` is `0.0` when no tempo could be estimated. The beat grid is then empty.
- When key detection can't run (for example on very short input), `key` is `None` and
  `key_confidence` is `0.0`.
- Beat-grid times are seconds from the start of the samples you passed in, including any
  leading silence. `metadata.duration_seconds` is the length *after* silence trimming.
- `result.confidence` holds the overall score and flags (the same values
  `compute_confidence(&result)` returns).
- `metadata.methods_used` names the stages that ran, and
  `metadata.tempo_diagnostics.selected` says which tempo estimator set the BPM.

### Decoding files

The `decode` feature adds `decode_file` and `analyze_file`. It is off by default, so that
WebAssembly builds work and the dependency tree stays small. Turn it on in `Cargo.toml`:

```toml
[dependencies]
stratum-dsp = { version = "2.1", features = ["decode"] }
```

`analyze_file` decodes a file and runs `analyze_audio` on it. `decode_file` returns the mono
samples and the sample rate, for when you need the samples too (for a waveform, say).

```rust,no_run
use stratum_dsp::AnalysisError;

fn main() -> Result<(), AnalysisError> {
    // The `cfg` line only lets this README example build without the feature. Leave it out
    // in your own code.
    #[cfg(feature = "decode")]
    {
        use stratum_dsp::{analyze_file, decode_file, AnalysisConfig};

        let result = analyze_file("track.mp3", &AnalysisConfig::default())?;
        println!("{:.2} BPM", result.bpm);

        let audio = decode_file("track.mp3")?;
        println!("{} samples at {} Hz", audio.samples.len(), audio.sample_rate);
    }
    Ok(())
}
```

Formats:

- MP3.
- AAC-LC in M4A/MP4, or raw ADTS (`.aac`). Not HE-AAC (SBR). At most 2 channels.
- ALAC in M4A.
- FLAC, also in OGG and MKV.
- WAV (PCM and ADPCM).
- AIFF.
- OGG Vorbis.
- MKV/WebM with the codecs above. Not Opus.

The first audio track is decoded and its channels are averaged. The sample rate is kept; there
is no resampling. It is the decoder's rate: if the file's header gives another rate, the
decoder's is used. A stream whose rate changes partway through fails with an error. A packet
that can't be decoded is replaced with silence of the same length, so later times don't shift.
A packet with no length in the file (in an MKV track with no default frame duration, say)
gets the length of a packet that decoded. Encoder delay and padding are not trimmed, so times
include the delay (about 25 ms for MP3 files encoded with LAME). This keeps results identical
to 2.0's benchmark runs.

### Waveform overview

`waveform_overview` splits the samples into a number of points and gives, for each point, the
peak, the RMS and the RMS of three bands: low (below 200 Hz: kick drum, bass), mid, and high
(above 2 kHz: hi-hats, cymbals). The bands are split with 4th-order Linkwitz–Riley crossovers.

```rust
use stratum_dsp::{waveform_overview, AnalysisError};

fn main() -> Result<(), AnalysisError> {
    let sample_rate = 44_100;
    let samples: Vec<f32> = (0..sample_rate as usize * 10)
        .map(|i| if i % 22_050 < 441 { 0.8 } else { 0.0 })
        .collect();

    // One point per pixel of an 800-pixel-wide overview.
    let w = waveform_overview(&samples, sample_rate, 800)?;
    assert_eq!(w.peak.len(), 800);
    println!("{:.4} s per point", w.seconds_per_point);
    for p in 0..3 {
        println!(
            "peak {:.2}, rms {:.2}, low {:.2}, mid {:.2}, high {:.2}",
            w.peak[p], w.rms[p], w.low[p], w.mid[p], w.high[p]
        );
    }
    Ok(())
}
```

For a scrolling view, choose the points from the length: at 150 points per second, pass
`((samples.len() as u64 * 150 / u64::from(sample_rate)) as usize).max(1)`. `points` must be
between 1 and the number of samples, and the sample rate at least 8000 Hz. The band values
can go above 1.0, so clamp them when drawing.

`waveform_overview_with_bands` takes your own frequency limits for the three bands. They can
overlap or leave gaps:

```rust
use stratum_dsp::{waveform_overview_with_bands, AnalysisError, FrequencyBand, WaveformBands};

fn main() -> Result<(), AnalysisError> {
    let samples = vec![0.0f32; 44_100];

    let mut bands = WaveformBands::default(); // below 200 Hz, 200 Hz to 2 kHz, above 2 kHz
    bands.low = FrequencyBand::below(300.0);
    bands.mid = FrequencyBand::between(250.0, 1200.0);
    bands.high = FrequencyBand::between(3000.0, 9000.0);

    let w = waveform_overview_with_bands(&samples, 44_100, 800, &bands)?;
    assert_eq!(w.high.len(), 800);
    Ok(())
}
```

Each limit is a filter that is 6 dB down at the limit and fades out beyond it at 24 dB per octave.
In a narrow band both filters overlap and lower the whole band: one octave wide is about 4 dB down
at its centre. Limits must be at least 1 Hz and below half the sample rate; anything else is an
error.

### Using your own beat grid

If you already have beat times, for example a grid set by hand in DJ software,
`analyze_with_beats` uses them instead of its own tempo estimation and beat tracking. It
finds the downbeats and bars from the audio and runs key detection as `analyze_audio` does.

```rust
use stratum_dsp::{analyze_with_beats, AnalysisConfig, AnalysisError};

fn main() -> Result<(), AnalysisError> {
    let sample_rate = 44_100;
    let samples: Vec<f32> = (0..sample_rate as usize * 10)
        .map(|i| if i % 22_050 < 441 { 0.8 } else { 0.0 })
        .collect();

    // Beat times in seconds from the start of the samples: 120 BPM from 0.0 s.
    let beats: Vec<f32> = (0..20).map(|i| i as f32 * 0.5).collect();

    let result = analyze_with_beats(&samples, sample_rate, &beats, &AnalysisConfig::default())?;
    println!("BPM {:.2}, grid fit {:.2}", result.bpm, result.grid_stability);
    println!("Downbeats: {:?}", result.beat_grid.downbeats);
    Ok(())
}
```

The result keeps your beats as they are. `bpm` is 60 divided by the median beat interval.
`grid_stability` (and `bpm_confidence`, the same value) says how well the beats fit the
audio. It does not tell a grid at half or double the tempo from the right one, and it does
not catch an offset of a few tens of milliseconds. `metadata.tempo_diagnostics.selected` is
`TempoEstimator::CallerBeats`, and `metadata.methods_used` lists `caller_beats`. The
[`analyze_with_beats` docs](https://docs.rs/stratum-dsp/latest/stratum_dsp/fn.analyze_with_beats.html)
list the other limits.

### Key notation

| Method | C major | A minor |
|---|---|---|
| `Key::name()` | `C` | `Am` |
| `Key::alphanumeric()` | `8B` | `8A` |
| `Key::open_key()` | `1d` | `1m` |

`Key::from_alphanumeric` and `Key::from_open_key` parse those formats. 2.0 removed
`Key::numerical()`, whose numbering matched no common key wheel. To convert key strings
stored by 1.x, see [`MIGRATION.md`](MIGRATION.md#4-keynumerical-is-removed).

### Configuration

`AnalysisConfig::default()` is the tuned configuration; the figures below are measured with
it. To change a setting, start from the default and set fields. The config structs are
`#[non_exhaustive]`, so they can't be written as struct literals.

```rust
use stratum_dsp::{AnalysisConfig, AnalysisError, NormalizationMethod};

fn main() -> Result<(), AnalysisError> {
    let mut config = AnalysisConfig::default();
    config.tempo.min_bpm = 70.0;
    config.tempo.max_bpm = 180.0;
    config.preprocess.normalization = NormalizationMethod::Loudness;
    // Optional: every entry point calls validate() first and returns its error.
    config.validate()?;
    Ok(())
}
```

The settings are grouped:

| Field of `AnalysisConfig` | Type | Holds |
|---|---|---|
| `preprocess` | `PreprocessConfig` | normalization and silence trimming |
| `frame_size`, `hop_size` | `usize` | the STFT shared by onsets and tempo (2048 and 512); key uses its own 8192-point STFT unless `key.stft_override` is off |
| `onset` | `OnsetConfig` | onset consensus, used by the legacy tempo estimator |
| `tempo` | `TempoConfig` | BPM range and step |
| `tempo.tempogram` | `TempogramConfig` | tuning of the tempogram estimator |
| `tempo.legacy` | `LegacyTempoConfig` | guardrails of the legacy tempo estimator |
| `key` | `KeyConfig` | key templates, the key STFT and HPCP |
| `diagnostics` | `DiagnosticsConfig` | debug output; changes no result |

Most fields are tuning knobs. The ones you are most likely to change are:

| Field | Default | Effect |
|---|---|---|
| `tempo.min_bpm`, `tempo.max_bpm` | `40.0`, `240.0` | Tempo search range |
| `preprocess.normalization` | `NormalizationMethod::Peak` | Peak, RMS or LUFS normalization |
| `preprocess.normalize` | `true` | Set to `false` to skip normalization |
| `preprocess.trim_silence` | `true` | Set to `false` to skip silence trimming |
| `preprocess.silence_threshold_db` | `-40.0` | Level below which a frame counts as silent |
| `key.templates` | `TemplateSet::FaraldoBraw` | Key profiles: `FaraldoBraw`, `KrumhanslKessler` or `Temperley` |
| `diagnostics.emit_tempo_candidates` | `false` | Put the top tempo candidates in `metadata.tempo_diagnostics.candidates` |

The full list, with defaults, is in the
[`AnalysisConfig` docs](https://docs.rs/stratum-dsp/latest/stratum_dsp/struct.AnalysisConfig.html).
Later 2.x releases may add fields.

### Cargo features

| Feature | Default | Effect |
|---|---|---|
| `decode` | off | Adds `decode_file` and `analyze_file`, which decode audio files with Symphonia. See [Decoding files](#decoding-files). |
| `unstable` | off | Makes the internal `features` (onsets, tempo, beats, chroma, key) and `preprocessing` modules public, to experiment with the individual algorithms. They are outside semver: any 2.x release may change them. |

## Command-line examples

The repository has two example programs. They decode files with `decode_file`, so they need
the `decode` feature.

```sh
# One file; --json prints a flat JSON summary (BPM, key, confidences)
cargo run --release --features decode --example analyze_file -- --json path/to/track.mp3

# Many files in parallel (default: one worker per CPU core, minus one)
cargo run --release --features decode --example analyze_batch -- --jobs 4 track1.mp3 track2.flac
```

`analyze_file` also accepts flags for most `AnalysisConfig` fields. Run it with no arguments
to list them.

## Accuracy and speed

Measured on two public datasets of electronic dance music, [GiantSteps Key and GiantSteps
Tempo](benchmarks/giantsteps/README.md), with `AnalysisConfig::default()`. Anyone can reproduce
these numbers with one script and one `cargo run`; the method, metrics and per-track results
are in [`benchmarks/giantsteps/`](benchmarks/giantsteps/RESULTS.md).

Version 2.0.0. It changes the API, not the analysis: its BPM, key and beat results are the
same as 1.5.0's on every track. 2.1.0 adds features and gives the same results as 2.0.0 on
every track (checked 2026-12-03). The accuracy figures were measured on Linux, one thread,
2026-12-03, at commit `889dc99` (the 2.0 code). 2.2.0 (v2 phase 8) gives the same results on
every track and is faster; the speed row is for it (its code at commit `b8429d6`), run
back to back with 2.1.0 (1.23 s) on the same machine. The 1.4.1 column is the release before
1.5.0, on the same data.

| Task | Tracks | Metric | Result | 1.4.1 |
|---|---|---|---|---|
| Key (`analyze_key`) | 604 | Weighted score, mir_eval default | **63.6 %** | 63.6 % |
| | | Weighted score, MIREX since 2017 | 65.3 % | 65.3 % |
| | | Exact key | 56.3 % | 56.3 % |
| Tempo (`analyze_bpm`) | 661 | Within ±4 % (Accuracy1) | **71.9 %** | 60.2 % |
| | | Within ±4 % allowing ×2, ×3, ×½, ×⅓ (Accuracy2) | 85.9 % | 85.6 % |
| Speed | 1,268 | Median analysis time per 2-minute track | **0.36 s** | 1.22 s |

1.5.0 (v2 phase 5) changes the tempo only: slow estimates are doubled when the snare and hi-hats move at
twice the speed, so drum & bass at 174 BPM is no longer reported as 87. On GiantSteps Tempo
it fixes 94 tracks and breaks 17. The rule was chosen on a separate development set, MTG
Tempo (1,157 tracks), where Accuracy1 rose from 79.1 % to 83.1 %; GiantSteps Tempo was run
once, after the rule was fixed. Details are in the
[phase 5 plan](https://github.com/HLLMR-VENTURES/stratum-dsp/blob/main/docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md). Key scores are
the same as in 1.3.0.

The key settings were chosen on a separate development set, GiantSteps MTG Key, where the
same configuration scores 64.3 % (1,159 tracks). Published systems reach about 69 % (KeyFinder)
to 75 % (Mixed In Key, and a CNN) MIREX on GiantSteps Key. Sources are in the
[phase 3 plan](https://github.com/HLLMR-VENTURES/stratum-dsp/blob/main/docs/superpowers/plans/2026-12-01-v2-phase3-key-detection.md). Those sources do
not all say which fifth rule they use. The mir_eval default gives a fifth below the true key
0 points; the MIREX rule since 2017 gives it 0.5, and stratum's score under that rule is
65.3 %.

The tempo figures use the corrected v2 annotations (Schreiber & Müller 2018). Against the
original v1 annotations, Accuracy1 is 63.4 % and Accuracy2 78.8 % (1.4.1: 53.5 % and 78.6 %).

**Beat grid.** GiantSteps has no beat annotations, so beats are measured on two other public
datasets ([`benchmarks/beats/`](benchmarks/beats/README.md)). Version 2.0.0, measured on
Linux, 2026-12-03, at commit `889dc99`; every beat and downbeat time is the same as 1.5.0's
and 2.1.0's:

| Dataset | Excerpts | Beat F-measure | AMLt | Downbeat F-measure | 1.4.1 beat F |
|---|---|---|---|---|---|
| Ballroom (development) | 698 | **78.8 %** | 84.7 % | 41.6 % | 78.1 % |
| GTZAN, 10 genres (test) | 998 | **77.0 %** | 81.9 % | 35.0 % | 76.9 % |

The F-measure counts a beat within ±70 ms of the annotation. AMLt also accepts a grid at double
or half tempo, or on the off-beat. The tracker's settings were chosen on Ballroom; GTZAN was run
once afterwards. Phase 5 looked at GTZAN's tempo accuracy while choosing its rule, so its GTZAN
figure is not a clean held-out result. On GTZAN's disco tracks, the closest to dance music,
beat F is 94.3 %.

**Where it goes wrong:**
- **Tempo:** of the 186 tempo misses, 58 are half the true tempo, 35 double, and 93 another
  ratio (mostly 5/4, 2/3 and 4/3).
- **Key:** 19 % of estimates are unrelated to the true key, and 14 % are its relative or
  parallel key. Accuracy on major-key tracks (47.7 % weighted score, 93 tracks) is well below minor-key
  tracks (66.5 %).

The [roadmap](ROADMAP.md) lists the work still planned.

Earlier releases quoted higher figures (for example 87.7 % within ±2 BPM and 72.1 % exact key).
Those came from 155 tracks of a private library and can't be checked. They are retired; the
records remain in [`docs/progress-reports/`](https://github.com/HLLMR-VENTURES/stratum-dsp/blob/main/docs/progress-reports/README.md).

## Known limitations

- **Half/double tempo.** On GiantSteps Tempo, 9 % of tracks are still reported at half their
  tempo and 5 % at double. Slow estimates are only ever doubled, never halved, so half-time
  dubstep and hip-hop (70 BPM) are often reported at 140. A slow loop with steady
  eighth-note hi-hats can be reported at double speed.
- **Confidence scores.**
  - `key_confidence` estimates the probability that the key is exactly right. It was
    calibrated on electronic dance music, so for other genres read it as a relative score. On
    GiantSteps Key it matches the observed rate within a few points for most tracks, but it is
    optimistic below 0.4 (see [RESULTS.md](benchmarks/giantsteps/RESULTS.md)).
  - `bpm_confidence` is not calibrated. A high value doesn't mean the right tempo: in 1.4.1,
    tracks scoring 0.4 or more were within ±4 % only half the time, often because the
    estimate was half tempo. It is the tempo stage's score and does not reflect the octave
    choice.
- **Parallel analysis on Windows.** Analyzing several tracks at once on separate threads is
  currently much slower on Windows than analyzing them one at a time. With 4 threads, each track
  took about 10× longer. Linux is not affected. Until this is fixed, use one worker on Windows
  (for example `--jobs 1` in the `analyze_batch` example).
- **Beat grid.**
  - The grid follows the reported BPM, so a half-tempo BPM gives a half-tempo grid.
  - Downbeat F-measure is about 40 % on Ballroom and 35 % on GTZAN. Downbeats are most
    reliable with a steady kick drum.
  - Audio without a clear beat gets no grid (`grid_stability` 0.0), and so does a BPM outside
    20–300.
  - 3/4 is detected only when it fits clearly better than 4/4, so many waltzes are reported in
    4/4.
- **Sample rate.** Tuned at 44.1 kHz. Other rates work, but their accuracy hasn't been measured.
- **CPU only.** There is no GPU path.

## How it works

[`PIPELINE.md`](PIPELINE.md) describes each stage, what it does and where its code lives. The
main references are:

- Tempo: Grosche, P., Müller, M., & Kurth, F. (2010). *Cyclic Tempogram—A Mid-Level Tempo
  Representation for Music Signals*. ICASSP.
- Key: Faraldo, Á. (2017). *Tonality Estimation in Electronic Dance Music*. PhD thesis,
  Universitat Pompeu Fabra (key profiles); Gómez, E. (2006). *Tonal Description of Music Audio
  Signals*. PhD thesis, Universitat Pompeu Fabra (HPCP).
- Beat tracking: Krebs, F., Böck, S., & Widmer, G. (2015). *An Efficient State-Space Model for
  Joint Tempo and Meter Tracking*. ISMIR; Böck, S., & Widmer, G. (2013). *Maximum Filter
  Vibrato Suppression for Onset Detection*. DAFx (SuperFlux onset strength).
- Loudness: ITU-R BS.1770-4.

Summaries of these and other papers are in [`docs/literature/`](https://github.com/HLLMR-VENTURES/stratum-dsp/blob/main/docs/literature/README.md).

## Documentation

- [API documentation](https://docs.rs/stratum-dsp) on docs.rs
- [`PIPELINE.md`](PIPELINE.md): runtime flow and decision points
- [`DEVELOPMENT.md`](DEVELOPMENT.md): build, test, benchmark, validate
- [`benchmarks/giantsteps/`](benchmarks/giantsteps/README.md): the public accuracy benchmark
- [`CONTRIBUTING.md`](CONTRIBUTING.md): how to contribute
- [`ROADMAP.md`](ROADMAP.md): what is planned
- [`CHANGELOG.md`](CHANGELOG.md): release history
- [`MIGRATION.md`](MIGRATION.md): upgrading from 1.x to 2.0
- [`docs/`](https://github.com/HLLMR-VENTURES/stratum-dsp/blob/main/docs/README.md): literature notes and historical development reports

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT),
at your option.

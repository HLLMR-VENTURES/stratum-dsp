# v2 Phase 7: Features (2.1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add three things that every downstream project builds for itself today: file decoding (`decode_file`, `analyze_file`) behind an optional `decode` feature, waveform overview data for drawing a track, and analysis that uses a beat grid the caller already has. All additive; ships as 2.1.0.

**Architecture:** Three new public entry points next to `analyze_audio`, each in its own file. `waveform_overview` (new `src/waveform.rs`) is plain DSP on the samples: peak, RMS and low/mid/high band RMS per point. `analyze_with_beats` (in `src/lib.rs`, with a new stage function in `src/pipeline/beats.rs`) skips tempo estimation and beat tracking, scores the caller's beats against the audio's onsets, finds the downbeats from the audio and runs key detection as `analyze_audio` does. `decode_file` / `analyze_file` (new `src/decode.rs`, compiled only with the `decode` feature) decode with Symphonia 0.6 to mono `f32`. The examples switch to `decode_file`, so their private copies of the decode loop go.

**Tech Stack:** Rust 2021, MSRV 1.87; Symphonia 0.6.1 (optional dependency); existing `rustfft`, `serde`, `log`.

**Branch:** `v2/features`, from `main` at `ea04325` (the 2.0.0 release).

---

## Decisions

- **`decode` is off by default** (the v2 roadmap's recommendation: keeps WebAssembly builds and the dependency footprint small). Owner can flip this before release; it is a one-line change in `Cargo.toml` (`default = ["decode"]`).
- **Symphonia 0.6.1** (current release, 2026-08-13, its `rust-version` is 1.85, below our 1.87). Checked on crates.io 2026-12-03. Formats and codecs enabled: see Task 3.
- **Default results stay identical.** `analyze_audio`, `analyze_bpm` and `analyze_key` do not change. The goldens and the development-set comparison (as in phase 6) check this.
- **Benchmark decoding.** The benchmark runners move from their own Symphonia 0.5 loop to `decode_file` (0.6). With two settings, 0.6 decodes every benchmark file to the same samples as 0.5 (see "Decoder check" below), so published results do not move. Task 4 confirms it end to end.
- **Out of scope:** resampling (the analysis takes any sample rate), in-memory decoding (`decode_bytes`), streaming. Add them only when a user asks.

## Decoder check (Symphonia 0.5.5 against 0.6.1)

Measured 2026-12-03 by a probe that links both versions into one binary
(`symphonia05 = { package = "symphonia", version = "=0.5.5" }` next to `symphonia = "=0.6.1"`)
and compares the mono `f32` output file by file. Scratch files:
`scratchpad/sym06/results_all.tsv`.

With its defaults, 0.6.1 does **not** reproduce 0.5.5:

1. **Gapless trimming is on by default in 0.6** (`AudioDecoderOptions::gapless`, default
   `true`; in 0.5 it was `FormatOptions::enable_gapless`, default off). On GiantSteps MP3s it
   moves every sample 1,105 earlier and shortens the file by 2,592 samples; on MTG Key MP3s it
   removes 1,152 samples. That shifts every beat time by 25 ms.
2. **0.6.1's MPEG-audio and Vorbis decoders no longer clamp to [-1, 1]** (0.5.5:
   `symphonia-bundle-mp3/src/synthesis.rs:329`, `symphonia-codec-vorbis/src/dsp.rs:136`). 47
   of 50 sampled MP3s differ in their clipped passages (largest difference 0.651).

With `gapless(false)` and a [-1, 1] clamp on MP1/MP2/MP3/Vorbis output, 0.6.1 is
**bit-identical** to 0.5.5 on every benchmark file: GiantSteps Key 604/604, Tempo 664/664,
MTG Key 1,486/1,486, Ballroom 698/698, GTZAN 999/1,000. The one GTZAN file is
`jazz.00054.wav`, which has no RIFF header; both versions fail on it. 0.6.1 decodes about 6 %
faster.

**Decision:** `decode_file` uses those two settings. Decoded audio, and so every published
result, stays the same as 2.0.0's benchmark runs. Consequence for callers: MP3 encoder delay
is not trimmed, so times are relative to the start of the decoded stream including the delay
(about 25 ms for LAME files), as in the 2.0 examples. A `gapless` option can be added later
if a user needs times aligned with a gapless player.

## File structure

| File | Change | Responsibility |
|---|---|---|
| `src/waveform.rs` | Create | `WaveformOverview`, `waveform_overview`, the crossover filters |
| `src/pipeline/beats.rs` | Modify | `fit_beats`: score caller beats, choose meter and downbeat phase |
| `src/features/beat_tracking/state_space.rs` | Modify | make `beat_evidence` and `interval_regularity` `pub(crate)` |
| `src/analysis/result.rs` | Modify | `TempoEstimator::CallerBeats`, `method::CALLER_BEATS`, `methods_used` doc row |
| `src/lib.rs` | Modify | `analyze_with_beats`; module declarations and re-exports; crate docs |
| `src/decode.rs` | Create | `DecodedAudio`, `decode_file`, `analyze_file` (feature `decode`) |
| `src/error.rs` | Modify | `DecodingError` doc: now returned by `decode_file` |
| `Cargo.toml` | Modify | optional `symphonia` 0.6 dependency, `decode` feature, examples' `required-features`, drop the 0.5 dev-dependency |
| `examples/*.rs`, `examples/*/main.rs` | Modify | use `stratum_dsp::decode_file` |
| `tests/waveform.rs` | Create | waveform tests |
| `tests/caller_beats.rs` | Create | `analyze_with_beats` tests |
| `tests/decode.rs` | Create | decode tests (feature `decode`) |
| `.github/workflows/ci.yml` | Modify | WebAssembly check of the default features |
| `README.md`, `CHANGELOG.md`, `ROADMAP.md`, v2 roadmap | Modify | docs |

---

## Task 1: Waveform overview

**Files:**
- Create: `src/waveform.rs`
- Modify: `src/lib.rs` (module + re-export)
- Test: `tests/waveform.rs`

- [ ] **Step 1: Write the failing tests**

`tests/waveform.rs`:

```rust
//! `waveform_overview`: per-point peak, RMS and three-band RMS.

use stratum_dsp::{waveform_overview, AnalysisError};

const SR: u32 = 44_100;

fn sine(freq_hz: f32, amplitude: f32, seconds: f32) -> Vec<f32> {
    let n = (SR as f32 * seconds) as usize;
    (0..n)
        .map(|i| amplitude * (2.0 * std::f32::consts::PI * freq_hz * i as f32 / SR as f32).sin())
        .collect()
}

#[test]
fn peak_and_rms_of_a_sine() {
    let w = waveform_overview(&sine(440.0, 0.5, 1.0), SR, 10).unwrap();
    assert_eq!(w.peak.len(), 10);
    assert_eq!(w.rms.len(), 10);
    assert!((w.seconds_per_point - 0.1).abs() < 1e-9);
    for p in 0..10 {
        assert!((w.peak[p] - 0.5).abs() < 0.01, "peak[{p}] = {}", w.peak[p]);
        assert!((w.rms[p] - 0.5 / 2f32.sqrt()).abs() < 0.01, "rms[{p}] = {}", w.rms[p]);
    }
}

#[test]
fn each_band_holds_its_own_frequencies() {
    // Skip point 0: the filters settle during the first few milliseconds.
    for &(freq, band) in &[(60.0f32, 0usize), (900.0, 1), (8000.0, 2)] {
        let w = waveform_overview(&sine(freq, 0.5, 1.0), SR, 10).unwrap();
        let bands = [&w.low, &w.mid, &w.high];
        for p in 1..10 {
            let own = bands[band][p];
            for (other, values) in bands.iter().enumerate() {
                if other != band {
                    assert!(
                        own > 5.0 * values[p],
                        "{freq} Hz, point {p}: band {band} = {own}, band {other} = {}",
                        values[p]
                    );
                }
            }
        }
    }
}

#[test]
fn silence_is_all_zero() {
    let w = waveform_overview(&vec![0.0; 44_100], SR, 100).unwrap();
    for v in [&w.peak, &w.rms, &w.low, &w.mid, &w.high] {
        assert!(v.iter().all(|&x| x == 0.0));
    }
}

#[test]
fn points_cover_every_sample() {
    // 7 samples over 3 points: 2, 2 and 3 samples. The loud sample is the last one.
    let mut x = vec![0.0f32; 7];
    x[6] = 1.0;
    let w = waveform_overview(&x, 8_000, 3).unwrap();
    assert_eq!(w.peak, vec![0.0, 0.0, 1.0]);
    // One point per sample is allowed.
    assert_eq!(waveform_overview(&x, 8_000, 7).unwrap().peak.len(), 7);
}

#[test]
fn invalid_input_is_an_error() {
    let x = vec![0.1f32; 100];
    let invalid = |r: Result<_, AnalysisError>| matches!(r, Err(AnalysisError::InvalidInput(_)));
    assert!(invalid(waveform_overview(&[], SR, 1)));
    assert!(invalid(waveform_overview(&x, SR, 0)));
    assert!(invalid(waveform_overview(&x, SR, 101)));
    assert!(invalid(waveform_overview(&x, 4_000, 10)));
    let mut nan = x.clone();
    nan[50] = f32::NAN;
    assert!(invalid(waveform_overview(&nan, SR, 10)));
}
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test --test waveform`
Expected: compile error, `waveform_overview` not found in `stratum_dsp`.

- [ ] **Step 3: Implement**

`src/waveform.rs`:

```rust
//! Waveform overview data for drawing a track: peak, RMS and three-band RMS per point.

use crate::error::AnalysisError;
use serde::{Deserialize, Serialize};

/// Crossover between the low and mid bands, in Hz.
pub const LOW_MID_CROSSOVER_HZ: f32 = 200.0;

/// Crossover between the mid and high bands, in Hz.
pub const MID_HIGH_CROSSOVER_HZ: f32 = 2000.0;

/// Waveform data for drawing a track, from [`waveform_overview`]. Every vector has one value
/// per point, in time order. For samples in [-1.0, 1.0] every value is in [0.0, 1.0].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WaveformOverview {
    /// Seconds of audio per point (the last point can hold up to one sample more).
    pub seconds_per_point: f64,
    /// Largest absolute sample value in each point.
    pub peak: Vec<f32>,
    /// RMS of each point.
    pub rms: Vec<f32>,
    /// RMS below [`LOW_MID_CROSSOVER_HZ`] (kick drum, bass).
    pub low: Vec<f32>,
    /// RMS between the two crossovers (vocals, most instruments).
    pub mid: Vec<f32>,
    /// RMS above [`MID_HIGH_CROSSOVER_HZ`] (hi-hats, cymbals).
    pub high: Vec<f32>,
}

/// Peak, RMS and low/mid/high band RMS of `samples`, split into `points` equal parts.
///
/// For a fixed-width overview pass the width in pixels; for a scrolling view at, say, 150
/// points per second pass `samples.len() * 150 / sample_rate`. The bands are split with
/// 4th-order Linkwitz–Riley crossovers at 200 Hz and 2 kHz, run once over the whole input.
///
/// ```
/// use stratum_dsp::waveform_overview;
///
/// let samples = vec![0.0f32; 44_100]; // one second of silence
/// let w = waveform_overview(&samples, 44_100, 100)?;
/// assert_eq!(w.peak.len(), 100);
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
///
/// # Errors
///
/// [`AnalysisError::InvalidInput`] when `samples` is empty or has a non-finite value, when
/// `points` is 0 or more than `samples.len()`, or when `sample_rate` is below 8000 Hz (the
/// 2 kHz crossover needs it).
pub fn waveform_overview(
    samples: &[f32],
    sample_rate: u32,
    points: usize,
) -> Result<WaveformOverview, AnalysisError> {
    let invalid = |msg: String| Err(AnalysisError::InvalidInput(msg));
    if samples.is_empty() {
        return invalid("Empty audio samples".to_string());
    }
    if sample_rate < 8_000 {
        return invalid(format!(
            "Sample rate {sample_rate} Hz is below 8000 Hz, the minimum for the waveform bands"
        ));
    }
    if points == 0 || points > samples.len() {
        return invalid(format!(
            "points must be between 1 and the number of samples ({}), got {points}",
            samples.len()
        ));
    }
    if let Some(idx) = samples.iter().position(|s| !s.is_finite()) {
        return invalid(format!(
            "Non-finite sample (NaN or infinity) at index {idx}"
        ));
    }

    let sr = f64::from(sample_rate);
    let mut low = Crossover::new(Pass::Low, LOW_MID_CROSSOVER_HZ, sr);
    let mut mid_high_pass = Crossover::new(Pass::High, LOW_MID_CROSSOVER_HZ, sr);
    let mut mid_low_pass = Crossover::new(Pass::Low, MID_HIGH_CROSSOVER_HZ, sr);
    let mut high = Crossover::new(Pass::High, MID_HIGH_CROSSOVER_HZ, sr);

    let n = samples.len();
    let mut out = WaveformOverview {
        seconds_per_point: n as f64 / points as f64 / sr,
        peak: Vec::with_capacity(points),
        rms: Vec::with_capacity(points),
        low: Vec::with_capacity(points),
        mid: Vec::with_capacity(points),
        high: Vec::with_capacity(points),
    };
    // u64 so the products cannot overflow a 32-bit usize (WebAssembly).
    let bound = |p: usize| ((p as u64 * n as u64) / points as u64) as usize;
    for p in 0..points {
        let part = &samples[bound(p)..bound(p + 1)];
        let (mut peak, mut all, mut l, mut m, mut h) = (0.0f32, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for &x in part {
            let x64 = f64::from(x);
            peak = peak.max(x.abs());
            all += x64 * x64;
            let lo = low.process(x64);
            l += lo * lo;
            let mi = mid_low_pass.process(mid_high_pass.process(x64));
            m += mi * mi;
            let hi = high.process(x64);
            h += hi * hi;
        }
        let rms = |sum: f64| (sum / part.len() as f64).sqrt() as f32;
        out.peak.push(peak);
        out.rms.push(rms(all));
        out.low.push(rms(l));
        out.mid.push(rms(m));
        out.high.push(rms(h));
    }
    Ok(out)
}

#[derive(Clone, Copy)]
enum Pass {
    Low,
    High,
}

/// 2nd-order Butterworth section (RBJ cookbook, Q = 1/√2), transposed direct form II.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn new(pass: Pass, freq_hz: f32, sample_rate: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * f64::from(freq_hz) / sample_rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / std::f64::consts::SQRT_2; // sin(w0) / (2Q) with Q = 1/√2
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = match pass {
            Pass::Low => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0),
            Pass::High => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0),
        };
        Biquad {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// 4th-order Linkwitz–Riley filter: two identical Butterworth sections in series.
struct Crossover([Biquad; 2]);

impl Crossover {
    fn new(pass: Pass, freq_hz: f32, sample_rate: f64) -> Self {
        let section = Biquad::new(pass, freq_hz, sample_rate);
        Crossover([section, section])
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.0[0].process(x);
        self.0[1].process(y)
    }
}
```

In `src/lib.rs`, after `mod pipeline;`:

```rust
mod waveform;
```

and after `pub use error::AnalysisError;`:

```rust
pub use waveform::{
    waveform_overview, WaveformOverview, LOW_MID_CROSSOVER_HZ, MID_HIGH_CROSSOVER_HZ,
};
```

- [ ] **Step 4: Run the tests**

Run: `cargo test --test waveform` then `cargo test --doc waveform`
Expected: 5 passed; doctest passes.

If `each_band_holds_its_own_frequencies` fails on the 5× margin, print the three band values for each point and report them; do not loosen the margin without saying so in the report.

- [ ] **Step 5: Clippy, fmt, commit**

```bash
cargo fmt --all && cargo clippy --all-targets --all-features -- -D warnings
git add src/waveform.rs src/lib.rs tests/waveform.rs
git commit -m "Add waveform_overview: peak, RMS and low/mid/high RMS per point"
```

---

## Task 2: Analysis with a caller-supplied beat grid

`analyze_with_beats(samples, sample_rate, beats, config)` takes beat times (seconds from the start of the input, as `BeatGrid::beats` reports them) and returns an `AnalysisResult` where:

- `beat_grid.beats` are the caller's beats unchanged; `downbeats` and `bars` come from the audio (the same `bar_phase` the tracker uses: 4/4 or 3/4, first downbeat from low-frequency onsets).
- `bpm` = 60 / median beat interval.
- `grid_stability` uses the tracker's formula on the caller's beats: interval regularity × how strongly the beats sit on onsets. A grid that is half a beat off scores low. `bpm_confidence` is set to the same value: here it says how well the audio supports the given tempo.
- Key fields: identical to `analyze_audio` (same stage, same input).
- `metadata.tempo_diagnostics.selected` = `Some(TempoEstimator::CallerBeats)`; `methods_used` = `caller_beats`, then `hpcp`/`chroma` and `key_templates` as in `analyze_audio`; `onset_method_consensus` = `None`.

**Files:**
- Modify: `src/features/beat_tracking/state_space.rs` (two `fn` → `pub(crate) fn`)
- Modify: `src/pipeline/beats.rs` (add `fit_beats`)
- Modify: `src/analysis/result.rs` (`CallerBeats`, `CALLER_BEATS`, doc rows)
- Modify: `src/lib.rs` (`analyze_with_beats`)
- Test: `tests/caller_beats.rs`

- [ ] **Step 1: Write the failing tests**

`tests/caller_beats.rs`:

```rust
//! `analyze_with_beats`: analysis with the caller's beat grid.

use stratum_dsp::{
    analyze_audio, analyze_with_beats, AnalysisConfig, AnalysisError, TempoEstimator,
};

const SR: u32 = 44_100;

/// Clicks at `bpm` from `start_s`, every 4th one twice as loud (a downbeat).
fn click_track(bpm: f32, start_s: f32, total_s: f32) -> Vec<f32> {
    let total = (SR as f32 * total_s) as usize;
    let mut x = vec![0.0f32; total];
    let period = 60.0 / bpm as f64;
    let mut t = start_s as f64;
    let mut n = 0usize;
    while t < total_s as f64 {
        let s0 = (t * SR as f64).round() as usize;
        let gain = if n % 4 == 0 { 0.9 } else { 0.45 };
        for i in 0..2000 {
            if s0 + i < total {
                let env = (-(i as f32) / 300.0).exp();
                // Low-pitched click so the downbeat shows in the low band.
                x[s0 + i] += gain * env * ((i as f32) * 0.02).sin();
            }
        }
        t += period;
        n += 1;
    }
    x
}

fn beats(bpm: f32, start_s: f32, total_s: f32) -> Vec<f32> {
    let period = 60.0 / bpm;
    (0..)
        .map(|i| start_s + i as f32 * period)
        .take_while(|&t| t < total_s)
        .collect()
}

#[test]
fn keeps_the_callers_beats_and_reports_their_tempo() {
    let x = click_track(124.0, 0.5, 30.0);
    let b = beats(124.0, 0.5, 30.0);
    let r = analyze_with_beats(&x, SR, &b, &AnalysisConfig::default()).unwrap();
    assert_eq!(r.beat_grid.beats, b);
    assert!((r.bpm - 124.0).abs() < 0.01, "bpm = {}", r.bpm);
    assert_eq!(
        r.metadata.tempo_diagnostics.selected,
        Some(TempoEstimator::CallerBeats)
    );
    assert_eq!(r.metadata.methods_used.first().map(String::as_str), Some("caller_beats"));
    assert_eq!(r.metadata.onset_method_consensus, None);
    assert_eq!(r.bpm_confidence, r.grid_stability);
}

#[test]
fn finds_the_downbeats_from_the_audio() {
    // The loud click is the first beat: downbeats every 4 beats from beat 0.
    let x = click_track(120.0, 0.5, 30.0);
    let b = beats(120.0, 0.5, 30.0);
    let r = analyze_with_beats(&x, SR, &b, &AnalysisConfig::default()).unwrap();
    let expected: Vec<f32> = b.iter().step_by(4).copied().collect();
    assert_eq!(r.beat_grid.downbeats, expected);
    assert_eq!(r.beat_grid.bars, expected);
}

#[test]
fn a_grid_off_the_beat_scores_lower() {
    let x = click_track(128.0, 0.5, 30.0);
    let on = beats(128.0, 0.5, 30.0);
    let off: Vec<f32> = on.iter().map(|t| t + 30.0 / 128.0).collect(); // half a beat late
    let cfg = AnalysisConfig::default();
    let s_on = analyze_with_beats(&x, SR, &on, &cfg).unwrap().grid_stability;
    let s_off = analyze_with_beats(&x, SR, &off, &cfg).unwrap().grid_stability;
    assert!(s_on > 0.5, "on-beat stability {s_on}");
    assert!(s_off < s_on - 0.3, "off-beat {s_off}, on-beat {s_on}");
}

#[test]
fn key_matches_analyze_audio() {
    let x = click_track(126.0, 0.0, 20.0);
    let cfg = AnalysisConfig::default();
    let full = analyze_audio(&x, SR, &cfg).unwrap();
    let r = analyze_with_beats(&x, SR, &beats(126.0, 0.0, 20.0), &cfg).unwrap();
    assert_eq!(r.key, full.key);
    assert_eq!(r.key_confidence, full.key_confidence);
    assert_eq!(r.key_clarity, full.key_clarity);
}

#[test]
fn invalid_beats_are_invalid_input() {
    let x = click_track(120.0, 0.0, 10.0);
    let cfg = AnalysisConfig::default();
    let invalid = |b: &[f32]| {
        matches!(
            analyze_with_beats(&x, SR, b, &cfg),
            Err(AnalysisError::InvalidInput(_))
        )
    };
    assert!(invalid(&[]));
    assert!(invalid(&[1.0]));
    assert!(invalid(&[1.0, 1.0, 2.0])); // not strictly increasing
    assert!(invalid(&[2.0, 1.0]));
    assert!(invalid(&[-0.5, 0.5]));
    assert!(invalid(&[0.5, f32::NAN]));
}
```

- [ ] **Step 2: Run to see them fail**

Run: `cargo test --test caller_beats`
Expected: compile error, `analyze_with_beats` and `TempoEstimator::CallerBeats` not found.

- [ ] **Step 3: Result types**

In `src/analysis/result.rs`:

1. In `pub(crate) mod method`, add after `KEY_TEMPLATES`:

```rust
    pub(crate) const CALLER_BEATS: &str = "caller_beats";
```

2. In `TempoEstimator`, add the variant after `LegacyTempo`:

```rust
    /// The caller's beat grid, given to [`crate::analyze_with_beats`].
    CallerBeats,
```

and its arm in `as_str`:

```rust
            TempoEstimator::CallerBeats => method::CALLER_BEATS,
```

Update the enum doc's first paragraph: `Serialized as "tempogram" / "legacy_tempo" / "caller_beats", the same names ...`. Leave the `compile_fail` example as it is (it still fails to compile: two arms, no wildcard).

3. In the `methods_used` doc table, add a first row:

```text
    /// | `caller_beats` | the beat grid came from the caller ([`crate::analyze_with_beats`]) |
```

- [ ] **Step 4: Stage function**

In `src/features/beat_tracking/state_space.rs`, change `fn beat_evidence` and `fn interval_regularity` to `pub(crate) fn`. No other change.

In `src/pipeline/beats.rs`, change the imports to:

```rust
use crate::features::beat_tracking::state_space::{
    bar_phase, beat_evidence, interval_regularity, onset_strength, track, Params,
};
```

and add at the end of the file:

```rust
/// What [`fit_beats`] found for a caller's beats.
pub(crate) struct Fitted {
    /// Same formula as the tracker's `Rhythm::stability`.
    pub stability: f32,
    /// Beats per bar (from `METERS`).
    pub meter: usize,
    /// Index, in the caller's full beat list, of the first downbeat (`< meter`).
    pub phase: usize,
}

/// Scores caller-supplied beats against the audio and chooses the meter and downbeat phase,
/// the way `track_beats` does for its own beats. `beats` are in trimmed-audio seconds and
/// may extend past either end of `trimmed`; only those inside it are scored.
pub(crate) fn fit_beats(trimmed: &[f32], sample_rate: u32, beats: &[f64]) -> Fitted {
    let none = Fitted {
        stability: 0.0,
        meter: METERS[0],
        phase: 0,
    };
    if trimmed.is_empty() || sample_rate == 0 {
        return none;
    }
    let duration = trimmed.len() as f64 / sample_rate as f64;
    let first_inside = beats.iter().position(|&b| b >= 0.0).unwrap_or(beats.len());
    let inside: Vec<f64> = beats[first_inside..]
        .iter()
        .copied()
        .take_while(|&b| b < duration)
        .collect();
    if inside.len() < 2 {
        return none;
    }
    let params = Params::default();
    let strength = onset_strength(trimmed, sample_rate, &params);
    // Beat times include the tracker's latency; frame positions do not (see `track`).
    let frames: Vec<f64> = inside
        .iter()
        .map(|&b| (b - params.latency_s as f64) * strength.fps)
        .collect();
    let evidence = beat_evidence(&strength.full, &frames);
    let regularity = interval_regularity(&inside);
    let support = ((evidence - MIN_EVIDENCE) / (FULL_EVIDENCE - MIN_EVIDENCE)).clamp(0.0, 1.0);
    let stability = (regularity * support).clamp(0.0, 1.0);
    let (meter, phase) = bar_phase(
        &inside,
        &strength.low,
        strength.fps,
        &params,
        &METERS,
        METER_MARGIN,
    );
    log::debug!(
        "Caller beats: {} of {} inside the audio, evidence {:.2}, stability {:.3}, {}/4",
        inside.len(),
        beats.len(),
        evidence,
        stability,
        meter
    );
    Fitted {
        stability,
        meter,
        phase: (first_inside + phase) % meter,
    }
}
```

- [ ] **Step 5: Entry point**

In `src/lib.rs`, add after `analyze_key`:

```rust
/// Full analysis with the caller's beat grid instead of the built-in tempo estimation and
/// beat tracking, for when the beats are already known (set by hand in DJ software, or from
/// another analyzer).
///
/// `beats` are beat times in seconds from the start of `samples`, as
/// [`BeatGrid::beats`] reports them. The result keeps them as they are; the downbeats and
/// bars are found from the audio (4/4 or 3/4). `bpm` is 60 / the median beat interval.
/// `grid_stability` says how well the beats fit the audio: steady intervals, and beats that
/// land on onsets. A grid half a beat off scores low. `bpm_confidence` is the same value.
/// Key detection runs as in [`analyze_audio`], with identical results.
/// [`TempoDiagnostics::selected`] is [`TempoEstimator::CallerBeats`].
///
/// ```no_run
/// use stratum_dsp::{analyze_with_beats, AnalysisConfig};
///
/// # let samples: Vec<f32> = vec![];
/// // A 128 BPM grid starting at 0.25 s, for a 3-minute track.
/// let beats: Vec<f32> = (0..384).map(|i| 0.25 + i as f32 * 60.0 / 128.0).collect();
/// let result = analyze_with_beats(&samples, 44100, &beats, &AnalysisConfig::default())?;
/// println!("downbeats: {:?}", &result.beat_grid.downbeats[..4]);
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
///
/// # Errors
///
/// [`AnalysisError::InvalidInput`] when `beats` has fewer than 2 times, or a time that is
/// negative, not finite or not later than the one before it; otherwise as [`analyze_audio`].
pub fn analyze_with_beats(
    samples: &[f32],
    sample_rate: u32,
    beats: &[f32],
    config: &AnalysisConfig,
) -> Result<AnalysisResult, AnalysisError> {
    config.validate()?;
    if beats.len() < 2 {
        return Err(AnalysisError::InvalidInput(format!(
            "At least 2 beats are needed, got {}",
            beats.len()
        )));
    }
    if let Some(i) = beats.iter().position(|b| !b.is_finite() || *b < 0.0) {
        return Err(AnalysisError::InvalidInput(format!(
            "Beat {i} ({}) is negative or not finite",
            beats[i]
        )));
    }
    if let Some(i) = beats.windows(2).position(|w| w[1] <= w[0]) {
        return Err(AnalysisError::InvalidInput(format!(
            "Beat {} ({}) is not later than beat {i} ({})",
            i + 1,
            beats[i + 1],
            beats[i]
        )));
    }
    let start_time = std::time::Instant::now();

    let prepared = pipeline::preprocess::preprocess(samples, sample_rate, config)?;
    let spec = pipeline::spectrogram::magnitude_spectrogram(&prepared.trimmed, config)?;
    let offset = f64::from(prepared.trim_offset_seconds);
    let trimmed_beats: Vec<f64> = beats.iter().map(|&b| f64::from(b) - offset).collect();
    let fitted = pipeline::beats::fit_beats(&prepared.trimmed, sample_rate, &trimmed_beats);

    let mut intervals: Vec<f32> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    intervals.sort_by(f32::total_cmp);
    let bpm = 60.0 / intervals[intervals.len() / 2];

    let pipeline::key::KeyStage {
        key,
        confidence: key_confidence,
        clarity: key_clarity,
        chroma_extracted,
    } = pipeline::key::detect_key(&prepared.trimmed, sample_rate, &spec, config)?;

    let beat_grid = features::beat_tracking::grid_from_beat_times(beats, fitted.meter, fitted.phase)
        .unwrap_or_default();

    use analysis::result::method;
    let methods_used: Vec<String> = [
        (method::CALLER_BEATS, true),
        (
            if config.key.hpcp {
                method::HPCP
            } else {
                method::CHROMA
            },
            chroma_extracted,
        ),
        (method::KEY_TEMPLATES, key.is_some()),
    ]
    .into_iter()
    .filter(|&(_, ran)| ran)
    .map(|(name, _)| name.to_string())
    .collect();

    let (confidence_warnings, flags) = pipeline::report::confidence_warnings(
        bpm,
        fitted.stability,
        key_confidence,
        key_clarity,
    );

    let mut result = AnalysisResult {
        bpm,
        bpm_confidence: fitted.stability,
        key,
        key_confidence,
        key_clarity,
        beat_grid,
        grid_stability: fitted.stability,
        confidence: AnalysisConfidence::none(),
        metadata: AnalysisMetadata {
            duration_seconds: prepared.trimmed.len() as f32 / sample_rate as f32,
            sample_rate,
            processing_time_ms: start_time.elapsed().as_secs_f32() * 1000.0,
            algorithm_version: env!("CARGO_PKG_VERSION").to_string(),
            onset_method_consensus: None,
            methods_used,
            flags,
            confidence_warnings,
            tempo_diagnostics: TempoDiagnostics {
                selected: Some(TempoEstimator::CallerBeats),
                ..TempoDiagnostics::default()
            },
        },
    };
    result.confidence = compute_confidence(&result);
    Ok(result)
}
```

Check before writing: `AnalysisConfidence::none()`, `features::beat_tracking::grid_from_beat_times` (path and visibility from `lib.rs`; it is `pub(crate)`) and the field names of `AnalysisResult` / `AnalysisMetadata` / `KeyStage` match `src/lib.rs`'s `analyze_audio` and `src/pipeline/key.rs`. If `TempoDiagnostics { .., ..Default }` is rejected because the struct is `#[non_exhaustive]` — it is not rejected inside the defining crate — use it as written.

Update the crate docs at the top of `src/lib.rs` if they list the entry points, so `analyze_with_beats` is listed with `analyze_bpm` and `analyze_key`.

- [ ] **Step 6: Run the tests**

Run: `cargo test --test caller_beats`
Expected: 5 passed.

`finds_the_downbeats_from_the_audio` depends on `bar_phase` seeing the loud click in the low band. If it fails, print `r.beat_grid.downbeats[..3]` and the low-band feature means and report; do not change `bar_phase`.

- [ ] **Step 7: Nothing else moved**

Run: `cargo test --all-features`
Expected: all pass, goldens unchanged (`analyze_audio` is untouched).

- [ ] **Step 8: Clippy, fmt, commit**

```bash
cargo fmt --all && cargo clippy --all-targets --all-features -- -D warnings
git add src/ tests/caller_beats.rs
git commit -m "Add analyze_with_beats: analysis with the caller's beat grid"
```

---

## Task 3: The `decode` feature: `decode_file` and `analyze_file`

**Files:**
- Modify: `Cargo.toml`
- Create: `src/decode.rs`
- Modify: `src/lib.rs` (module + re-exports), `src/error.rs` (doc)
- Test: `tests/decode.rs`

- [ ] **Step 1: Dependency and feature**

In `Cargo.toml` `[dependencies]`, add:

```toml
# Optional file decoding (`decode` feature). Default features (WAV, FLAC, OGG/Vorbis, MKV,
# ID3/APE tags, SIMD) plus the formats DJ libraries hold: MP3, AAC/M4A, ALAC, AIFF.
symphonia = { version = "0.6.1", optional = true, features = ["mp3", "aac", "isomp4", "alac", "aiff"] }
```

In `[features]`:

```toml
# `decode_file` and `analyze_file`: decode audio files with Symphonia. Off by default to keep
# WebAssembly builds and the dependency tree small.
decode = ["dep:symphonia"]
```

Leave the `symphonia = "0.5"` dev-dependency for now; Task 4 removes it.

- [ ] **Step 2: Write the failing tests**

`tests/decode.rs`:

```rust
//! `decode_file` and `analyze_file` (feature `decode`).
#![cfg(feature = "decode")]

use std::path::{Path, PathBuf};
use stratum_dsp::{analyze_audio, analyze_file, decode_file, AnalysisConfig, AnalysisError};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// The fixture read with `hound`, downmixed by averaging channels.
fn hound_mono(path: &Path) -> (Vec<f32>, u32) {
    let mut r = hound::WavReader::open(path).unwrap();
    let spec = r.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap()).collect(),
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.unwrap() as f32 / max).collect()
        }
    };
    let ch = spec.channels as usize;
    let mono = raw.chunks(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect();
    (mono, spec.sample_rate)
}

/// A file path in the system temp directory, unique to this test.
fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("stratum-dsp-{}-{name}", std::process::id()))
}

#[test]
fn decodes_a_wav_fixture_like_hound() {
    let path = fixture("120bpm_4bar.wav");
    let audio = decode_file(&path).unwrap();
    let (want, sr) = hound_mono(&path);
    assert_eq!(audio.sample_rate, sr);
    assert_eq!(audio.samples.len(), want.len());
    let max_diff = audio
        .samples
        .iter()
        .zip(&want)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(max_diff < 1e-6, "max difference {max_diff}");
}

#[test]
fn averages_the_channels() {
    let path = temp_path("stereo.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    for _ in 0..4_800 {
        w.write_sample(0.5f32).unwrap();
        w.write_sample(0.25f32).unwrap();
    }
    w.finalize().unwrap();
    let audio = decode_file(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(audio.sample_rate, 48_000);
    assert_eq!(audio.samples.len(), 4_800);
    assert!(audio.samples.iter().all(|&s| (s - 0.375).abs() < 1e-7));
}

#[test]
fn unreadable_files_are_decoding_errors() {
    let missing = temp_path("does-not-exist.mp3");
    assert!(matches!(decode_file(&missing), Err(AnalysisError::DecodingError(_))));

    let text = temp_path("not-audio.mp3");
    std::fs::write(&text, "this is not audio").unwrap();
    let result = decode_file(&text);
    std::fs::remove_file(&text).ok();
    assert!(matches!(result, Err(AnalysisError::DecodingError(_))));
}

#[test]
fn analyze_file_matches_analyze_audio_on_the_decoded_samples() {
    let path = fixture("128bpm_4bar.wav");
    let cfg = AnalysisConfig::default();
    let audio = decode_file(&path).unwrap();
    let direct = analyze_audio(&audio.samples, audio.sample_rate, &cfg).unwrap();
    let from_file = analyze_file(&path, &cfg).unwrap();
    assert_eq!(from_file.bpm, direct.bpm);
    assert_eq!(from_file.key, direct.key);
    assert_eq!(from_file.beat_grid.beats, direct.beat_grid.beats);
    assert_eq!(from_file.grid_stability, direct.grid_stability);
}
```

- [ ] **Step 3: Run to see them fail**

Run: `cargo test --features decode --test decode`
Expected: compile error, `decode_file` / `analyze_file` not found.

- [ ] **Step 4: Implement**

`src/decode.rs`. The decode loop is the one the decoder check verified bit-identical to 0.5.5
(see "Decoder check"); keep its two settings and their comments.

```rust
//! File decoding with Symphonia (feature `decode`).

use std::fs::File;
use std::path::Path;

use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_VORBIS,
};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::{analyze_audio, AnalysisConfig, AnalysisError, AnalysisResult};

/// Decoded audio from [`decode_file`]: mono samples and their sample rate.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DecodedAudio {
    /// Mono samples: each frame is the mean of its channels.
    pub samples: Vec<f32>,
    /// Sample rate in Hz, as stored in the file (no resampling).
    pub sample_rate: u32,
}

/// Decodes an audio file to mono `f32` samples. Needs the `decode` feature.
///
/// Formats: MP3, AAC and ALAC (in M4A/MP4), FLAC, WAV, AIFF, OGG Vorbis, and MKV/WebM with
/// those codecs. The first audio track is decoded; channels are averaged; the sample rate is
/// kept. A corrupt frame is skipped, as players do.
///
/// MP3 encoder delay and padding are not trimmed, so times in an analysis of the result are
/// relative to the start of the decoded stream, including the delay (about 25 ms for files
/// encoded with LAME). This keeps results identical to stratum-dsp 2.0's benchmark runs.
///
/// # Errors
///
/// [`AnalysisError::DecodingError`] when the file cannot be opened, its format or codec is not
/// supported, it has no audio track, or decoding fails.
pub fn decode_file(path: impl AsRef<Path>) -> Result<DecodedAudio, AnalysisError> {
    let path = path.as_ref();
    let fail = |what: &str, e: &dyn std::fmt::Display| {
        AnalysisError::DecodingError(format!("{}: {what}: {e}", path.display()))
    };
    let file = File::open(path).map_err(|e| fail("open", &e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| fail("unsupported or unreadable format", &e))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| fail("no audio track", &"none found"))?;
    let track_id = track.id;
    let params = match &track.codec_params {
        Some(CodecParameters::Audio(p)) => p.clone(),
        _ => return Err(fail("no audio track", &"no audio codec parameters")),
    };
    let mut sample_rate = params.sample_rate;
    // Symphonia 0.5's MPEG-audio and Vorbis decoders clamped every sample to [-1, 1]; 0.6.1's
    // do not. Clamping keeps the decoded audio identical to 0.5 (see the phase 7 plan).
    let clamp = [CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_VORBIS].contains(&params.codec);
    // Gapless trimming is on by default in 0.6 and was off in 0.5; off keeps the encoder delay
    // and padding, so times match 0.5-decoded audio.
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default().gapless(false))
        .map_err(|e| fail("unsupported codec", &e))?;

    let mut samples = Vec::new();
    let mut interleaved: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // A truncated file (a WAV data chunk longer than the file) ends this way.
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break
            }
            Err(e) => return Err(fail("read", &e)),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(e)) => {
                log::debug!("{}: skipping a corrupt frame: {e}", path.display());
                continue;
            }
            Err(e) => return Err(fail("decode", &e)),
        };
        sample_rate.get_or_insert(decoded.spec().rate());
        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut interleaved);
        if clamp {
            interleaved.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
        }
        samples.extend(
            interleaved
                .chunks(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32),
        );
    }
    let sample_rate = sample_rate.ok_or_else(|| fail("no sample rate", &"not in the file"))?;
    Ok(DecodedAudio {
        samples,
        sample_rate,
    })
}

/// Decodes a file with [`decode_file`] and analyzes it with [`analyze_audio`]. Needs the
/// `decode` feature.
///
/// ```no_run
/// use stratum_dsp::{analyze_file, AnalysisConfig};
///
/// let result = analyze_file("track.mp3", &AnalysisConfig::default())?;
/// println!("{:.1} BPM", result.bpm);
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
///
/// # Errors
///
/// As [`decode_file`], then as [`analyze_audio`].
pub fn analyze_file(
    path: impl AsRef<Path>,
    config: &AnalysisConfig,
) -> Result<AnalysisResult, AnalysisError> {
    let audio = decode_file(path)?;
    analyze_audio(&audio.samples, audio.sample_rate, config)
}
```

If a Symphonia 0.6.1 name differs from the above (check against
`~/.cargo/registry/src/*/symphonia-core-0.6.1/src/`; the decoder check compiled exactly these
names), fix the name, not the behaviour, and say so in the report.

In `src/lib.rs`, after `mod waveform;`:

```rust
#[cfg(feature = "decode")]
mod decode;
```

and after the waveform re-export:

```rust
#[cfg(feature = "decode")]
pub use decode::{analyze_file, decode_file, DecodedAudio};
```

docs.rs builds with `all-features`, so these appear there. Add `#[cfg_attr(docsrs, doc(cfg(feature = "decode")))]` only if the crate already uses the `docsrs` cfg; it does not (phase 6 removed it), so do not add it.

In `src/error.rs`, replace the `DecodingError` doc with:

```rust
    /// Audio decoding error, from [`crate::decode_file`] and [`crate::analyze_file`] (feature
    /// `decode`).
```

(Use plain text `decode_file` instead of the intra-doc links if `cargo doc` without
`--all-features` warns about unresolved links; the doc build in CI uses `--all-features`
but `cargo doc` without features must not warn either. Check both.)

- [ ] **Step 5: Run the tests**

Run: `cargo test --features decode --test decode`
Expected: 4 passed.
Run: `cargo test` (default features) — `tests/decode.rs` compiles to nothing; all other tests pass.

- [ ] **Step 6: Clippy, fmt, docs, commit**

```bash
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --all-features -- -D warnings
cargo doc --no-deps
cargo doc --no-deps --all-features
git add Cargo.toml src/decode.rs src/lib.rs src/error.rs tests/decode.rs
git commit -m "Add the decode feature: decode_file and analyze_file (Symphonia 0.6)"
```

`Cargo.lock` is not tracked (library crate); nothing to add for it.

---

## Task 4: Examples use `decode_file`

The four examples each carry their own Symphonia 0.5 decode loop: `examples/analyze_file.rs`,
`examples/analyze_batch.rs`, `examples/giantsteps/main.rs` (`decode_mono`, line 110) and
`examples/beats/main.rs`. Replace each with `stratum_dsp::decode_file`, and drop the 0.5
dev-dependency.

**Files:**
- Modify: the four example files
- Modify: `Cargo.toml`

- [ ] **Step 1: Read each decode function first.** Note anything it does beyond "first audio track, average channels, keep the sample rate, skip `DecodeError` frames" (for example a resample, a different downmix, a sample-format special case such as `i24`, a fixed hint). Report any such difference; if one would change decoded samples, stop and report instead of changing behaviour.

- [ ] **Step 2: Replace.** Keep each example's own function name and signature if callers use it, and make the body delegate:

```rust
fn decode_mono(path: &Path) -> Result<(Vec<f32>, u32), String> {
    stratum_dsp::decode_file(path)
        .map(|a| (a.samples, a.sample_rate))
        .map_err(|e| e.to_string())
}
```

Remove the now-unused `use symphonia::...` lines.

- [ ] **Step 3: Cargo.toml.** Remove `symphonia = { version = "0.5", features = ["all"] }` and its comment from `[dev-dependencies]` (update the comment above the remaining dev-dependencies so it no longer mentions decoding). Give every example `required-features = ["decode"]`:

```toml
[[example]]
name = "giantsteps"
path = "examples/giantsteps/main.rs"
test = true
required-features = ["decode"]

[[example]]
name = "beats"
path = "examples/beats/main.rs"
test = true
required-features = ["decode"]

[[example]]
name = "analyze_file"
path = "examples/analyze_file.rs"
required-features = ["decode"]

[[example]]
name = "analyze_batch"
path = "examples/analyze_batch.rs"
required-features = ["decode"]
```

Update every place that tells people how to run an example (READMEs under `benchmarks/`, `scripts/`, the top-level README, the examples' own doc comments): `cargo run --release --example giantsteps` becomes `cargo run --release --features decode --example giantsteps`. Find them with `grep -rn "\-\-example" --include=*.md --include=*.rs --include=*.ps1 --include=*.sh .`.

- [ ] **Step 4: Build and test**

```bash
cargo test                     # examples skipped (need decode)
cargo test --all-features      # giantsteps and beats scoring tests run
cargo clippy --all-targets --all-features -- -D warnings
```

- [ ] **Step 5: Same results end to end (WSL).** In the WSL clone (`/root/work/beats` style; `source /root/.cargo/env`), build `giantsteps` at this commit with `--features decode` and at `ea04325` (2.0.0, which uses its own 0.5 loop). Run both on `--dataset mtg-key` and `--dataset mtg-tempo` with `--jobs 8`, and compare per-track estimates and confidences: expected 0 differences of 1,159 each. Run `beats --dataset ballroom` on both: every beat time identical. Record the figures for Task 7.

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml examples/ benchmarks/ scripts/ README.md
git commit -m "Examples decode with decode_file; drop the Symphonia 0.5 dev-dependency"
```

---

## Task 5: CI: WebAssembly check of the default features

**Files:**
- Modify: `.github/workflows/ci.yml`

- [ ] **Step 1: Add a job**

After the `msrv` job:

```yaml
  wasm:
    name: WebAssembly
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4

      - name: Install Rust with the WebAssembly target
        uses: dtolnay/rust-toolchain@stable
        with:
          targets: wasm32-unknown-unknown

      # Default features only: `decode` is off by default so that this builds.
      - name: Check the library for wasm32-unknown-unknown
        run: cargo check --lib --target wasm32-unknown-unknown
```

- [ ] **Step 2: Check locally in WSL**

The Windows toolchain has no rustup, so run in WSL (`MSYS_NO_PATHCONV=1 wsl -d Ubuntu-24.04 -- bash <script>`; the script starts with `source /root/.cargo/env`): `rustup target add wasm32-unknown-unknown` (a download; tell the owner), then `cargo check --lib --target wasm32-unknown-unknown` in a clone of the branch.
Expected: `Finished`. If it fails, report the error; do not change library code to fix it in this task.

- [ ] **Step 3: Commit**

```bash
git add .github/workflows/ci.yml
git commit -m "CI: check the default features build for WebAssembly"
```

---

## Task 6: Docs

**Files:** `README.md`, `CHANGELOG.md`, `ROADMAP.md`, `docs/superpowers/plans/2026-11-30-v2-roadmap.md`, `src/lib.rs` crate docs.

- [ ] **Step 1: README.** A short "Decoding files" section (enable `decode`, `analyze_file` example, the formats), a "Waveform overview" section and a "Using your own beat grid" section, each with a compiled code block (the README is doctested via `ReadmeDoctests`; the `decode` block needs `#[cfg(feature = "decode")]` inside or `no_run` with the feature noted). Keep the house style: short sentences, no marketing words.
- [ ] **Step 2: Crate docs.** In `src/lib.rs`'s "Cargo features" list add `decode`, and list the new entry points.
- [ ] **Step 3: CHANGELOG.** `[Unreleased]`: "Added" (the three features, `TempoEstimator::CallerBeats`, the `caller_beats` method name), "Changed" (examples decode with Symphonia 0.6; benchmark figures if the decoder check changed them).
- [ ] **Step 4: ROADMAP and v2 roadmap.** Phase 7 "Done, unreleased; ships as 2.1.0"; record the `decode`-off decision.
- [ ] **Step 5: Commit** `docs: phase 7 features`.

---

## Task 7: Results check

- [ ] Development sets (WSL, as in phase 6): MTG Key and MTG Tempo estimate/confidence diffs against `main` at `ea04325`, using the same decoder on both sides, must be 0 of 1,159.
- [ ] Official benchmark rerun (Linux, `--jobs 1`, `--features decode`) on GiantSteps Key and Tempo, Ballroom and GTZAN: expected identical to 2.0.0's committed results. Any difference is a bug in Task 3 or 4: stop and report.
- [ ] Speed: `analyze_audio` time per track within ±3 % of 2.0.0.
- [ ] Record the figures in a "Task 7 results" section of this plan.

## Task 8: Review and PR

- [ ] Codex review of the branch against `main`, as in phase 6. Confirm each finding before fixing.
- [ ] PR to `main`: summary, the three features, the decoder check, results, review. Not merged before the 2.1.0 release.

## Task 9: Release 2.1.0 (on the owner's word)

The release checklist: release commit (version 2.1.0, dated CHANGELOG with compare links, README/ROADMAP) → CI green → merge → `cargo publish --dry-run`, `cargo publish` → lightweight tag `v2.1.0` on the merge commit → GitHub Release, Latest → docs.rs check (with `all-features`, the `decode` docs build too).

---

## Task 7 results

**Commits.** New: `6607d0e` on `v2/features` (examples decode with `decode_file`, built with
`--features decode`). Baseline: `ea04325` on `main` (2.0.0, examples with their own Symphonia
0.5 loop, built without features). Both built in release mode in WSL worktrees
(`/root/work/t7-new`, `/root/work/t7-old`), WSL Ubuntu 24.04, rustc 1.100.1, 2026-12-03.

**Official run** (`--jobs 1`; 6607d0e first, then ea04325, one after the other on the same
machine; load average 1.00 during every run, that is the one worker):
- GiantSteps Key (604) and GiantSteps Tempo (664), per track against 2.0.0's committed
  `benchmarks/giantsteps/results.json` (`git show ea04325:...`; its meta names commit `889dc99`):
  0 rows differ (estimate, confidence, relation, class, every field), no track missing on either
  side, and both summaries are identical. `RESULTS.md` is identical apart from the "Generated
  by" line and the Speed section. The ea04325 rerun on this machine also matches 6607d0e on
  every track and summary value. Key: weighted score (mir_eval default) 63.642, MIREX since
  2017 65.298, exact 56.291. Tempo: v2 Accuracy1 71.861, Accuracy2 85.930; v1 Accuracy1 63.404,
  Accuracy2 78.765.
- Beats, Ballroom (698) and GTZAN (999 run, 998 scored): the ea04325 build and the 6607d0e
  build give identical per-track rows, every field: 39,572 beat and 10,147 downbeat times on
  Ballroom, 57,582 and 14,410 on GTZAN. Summaries and per-genre figures are identical and match
  `benchmarks/beats/README.md`: Ballroom beat F 78.846 (CMLt 61.087, AMLt 84.717, downbeat F
  41.611), GTZAN beat F 77.006 (CMLt 61.808, AMLt 81.878, downbeat F 35.02). The one difference
  is the error text for `jazz.00054`, the known corrupt file that neither build decodes: "probe:
  end of stream" at ea04325, "unsupported or unreadable format ... no suitable format reader
  found" at 6607d0e.
- Speed (GiantSteps runner, 1,268 tracks): median analysis 1,149 ms per track at 6607d0e
  against 1,163 ms at ea04325 (-1.2 %, inside the ±3 % bar). Median MP3 decode 84 ms against
  91 ms (-7.8 %). 2.0.0's committed run (phase 6, WSL, at `889dc99`) recorded
  1,206 ms and 106 ms. Wall time was 1,514 s against 1,454 s (+4.1 %). Wall time includes
  decoding and reading files, not only the analysis. The runner records no per-track times, so
  this run can't show where the 60 s went.
- Beats runner medians (`analyze_bpm` only): Ballroom 349 against 343 ms (+1.7 %); GTZAN 65
  against 60 ms (+8.3 %, at 1 ms resolution). A GTZAN rerun, ea04325 first this time, gave
  61 ms for both, with identical per-track results again, so the first gap was the machine.

**Development sets** (`--jobs 8`, one run at a time, compared with `task4/compare.py`): MTG Key
0 of 1,159 rows differ, MTG Tempo 0 of 1,159 rows differ (estimates, confidences and every other
non-timing field). MTG Key MIREX 64.349, exact 57.118; MTG Tempo Accuracy1 83.146,
Accuracy2 92.567, on both builds.

**Goldens.** In the 6607d0e worktree, `STRATUM_UPDATE_GOLDEN=1 cargo test --test golden`
passed (1 test), and `git status` afterwards was empty, so `tests/golden/linux` is unchanged.

**Note.** `results.json` at 6607d0e still reports `crate_version` 2.0.0; the version bump
isn't in that commit.

The wall-time difference is not explained. The 6607d0e run went first, so it may have read
the benchmark files from a cold cache (they are read from the Windows drive through WSL); this
was not checked.

**After the review fixes.** The code changes after 6607d0e (`b05f157`, below) are in
`src/decode.rs` only. `decode_file` at `b05f157` decodes all 4,451 decodable benchmark files to
the same samples and sample rate as at `2f68da8` (`jazz.00054.wav` fails on both), and no
benchmark file skips a packet or has a header/decoder sample-rate mismatch. So the figures above
hold for `b05f157`.

## Review

**Codex (codex-cli 0.161.0, 2026-12-03)**, branch against `main` at `2f68da8`. It found three
problems, all in `src/decode.rs`. All three were confirmed against the code (the first also
against Symphonia's MKV reader, `symphonia-format-mkv-0.6.1/src/lacing.rs`) and fixed in
`b05f157`, each with a test that failed first:

| # | Problem | Fix |
|---|---|---|
| 1 | An MKV track with no DefaultDuration gives SimpleBlock packets a duration of 0, so a corrupt one got no silence and later times shifted. | A skipped packet with no length gets the length of the last packet that decoded (or, before any has, of the first one that does). Fixture: `loud_440hz_0.5s_mp3_no_default_duration.mkv`. |
| 2 | The sample rate came from the header even when the decoder's differed. | The first decoded buffer's rate wins; a rate change partway through is a `DecodingError`. Fixture: `vorbis_22050hz_header_44100hz.mkv`. |
| 3 | `analyze_file` decoded before validating the config, against `AnalysisConfig::validate`'s doc. | `config.validate()?` first. |

It found no change to default analysis and no problem in `waveform_overview` or
`analyze_with_beats`.

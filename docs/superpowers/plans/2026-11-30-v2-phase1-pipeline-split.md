# v2 Phase 1: Pipeline Split Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Break the 1,630-line `analyze_audio` (src/lib.rs:86–1715) into one function per stage, with **no change in results**. Then add `analyze_bpm` and `analyze_key` entry points built from those stages.

**Architecture:**
- **Golden test first.** Before any code moves, a golden-output test records `AnalysisResult` for a fixed set of inputs.
- **One stage per task.** Each task moves one stage, verbatim, into a private module `src/pipeline/`, and the golden test must still pass.
- **Thin entry point.** `analyze_audio` ends up as a short sequence of stage calls.
- **New entry points.** `analyze_bpm` and `analyze_key` reuse the same stages, and tests prove they agree with `analyze_audio`.
- **Release.** Nothing public is removed or changed, so this ships as **1.2.0**.

**Tech Stack:** Rust 2021, cargo test, `serde_json` and `hound` (already dev-dependencies).

---

## Ground rules for every task

- **Move code, don't rewrite it.** Cut the line range named in the task and paste it into the new function body unchanged. The only edits allowed are:
  - (a) adding `use` lines the moved code needs;
  - (b) turning the stage's final `let` bindings into a return value;
  - (c) `rustfmt`.
  Any behaviour change in this phase is a bug.
- **Line numbers refer to `src/lib.rs` at commit `e8d43b1`** (v1.1.0). Each task shifts the lines below it, so find each block by its **marker comment** (quoted in each task), not by number.
- **After every task, all of these must pass:**

  ```
  cargo fmt --check
  cargo clippy --all-targets --all-features -- -D warnings
  cargo test --all-features
  ```

- **Branch:** `v2/pipeline-split` (already created from `main` at `e8d43b1`).

## File structure

| File | Responsibility |
|---|---|
| `src/pipeline/mod.rs` | Declares the stage modules and the `shift_grid` helper; private to the crate |
| `src/pipeline/preprocess.rs` | Input validation, normalization, silence trim → `Prepared` |
| `src/pipeline/onsets.rs` | Energy-flux onsets |
| `src/pipeline/spectrogram.rs` | The shared STFT (used by both tempo and key) |
| `src/pipeline/tempo.rs` | Onset consensus, legacy + tempogram BPM, fusion, v1.1 refinement → `TempoStage` |
| `src/pipeline/beats.rs` | HMM beat grid + v1.1 phase alignment |
| `src/pipeline/key.rs` | Key detection (chroma, templates, segment voting) |
| `src/pipeline/report.rs` | Confidence warnings and flags |
| `src/lib.rs` | Public API: `analyze_audio`, `analyze_bpm`, `analyze_key` |
| `tests/golden.rs` + `tests/golden/*.json` | Golden-output test |
| `tests/entry_points.rs` | Agreement tests for the new entry points |

## Stage interfaces (fixed here so all tasks agree)

```rust
// src/pipeline/preprocess.rs
pub(crate) struct Prepared {
    /// Normalized, silence-trimmed samples. All stage times are relative to these.
    pub trimmed: Vec<f32>,
    /// Seconds of leading silence removed; add to every reported time.
    pub trim_offset_seconds: f32,
}
pub(crate) fn preprocess(samples: &[f32], sample_rate: u32, config: &AnalysisConfig)
    -> Result<Prepared, AnalysisError>;

// src/pipeline/onsets.rs
pub(crate) fn detect_onsets(trimmed: &[f32], config: &AnalysisConfig)
    -> Result<Vec<usize>, AnalysisError>;

// src/pipeline/spectrogram.rs
pub(crate) fn magnitude_spectrogram(trimmed: &[f32], config: &AnalysisConfig)
    -> Result<Vec<Vec<f32>>, AnalysisError>;

// src/pipeline/tempo.rs
#[derive(Debug, Default)]
pub(crate) struct TempoDiagnostics {
    pub candidates: Option<Vec<crate::analysis::result::TempoCandidateDebug>>,
    pub multi_res_triggered: Option<bool>,
    pub multi_res_used: Option<bool>,
    pub percussive_triggered: Option<bool>,
    pub percussive_used: Option<bool>,
}
pub(crate) struct TempoStage {
    pub bpm: f32,             // after v1.1 refinement; 0.0 = no estimate
    pub bpm_confidence: f32,
    pub onsets_for_beat_tracking: Vec<usize>,
    pub diagnostics: TempoDiagnostics,
}
pub(crate) fn estimate_tempo(
    trimmed: &[f32],
    sample_rate: u32,
    energy_onsets: &[usize],
    magnitude_spec_frames: &[Vec<f32>],
    config: &AnalysisConfig,
) -> Result<TempoStage, AnalysisError>;

// src/pipeline/beats.rs
pub(crate) fn track_beats(
    trimmed: &[f32],
    sample_rate: u32,
    bpm: f32,
    bpm_confidence: f32,
    onsets_for_beat_tracking: &[usize],
    energy_onset_count: usize,
) -> (BeatGrid, f32); // (phase-aligned grid in trimmed-audio time, stability)

// src/pipeline/key.rs
pub(crate) fn detect_key(
    trimmed: &[f32],
    sample_rate: u32,
    magnitude_spec_frames: &[Vec<f32>],
    beat_grid: &BeatGrid, // trimmed-audio time; used only when enable_key_beat_synchronous
    config: &AnalysisConfig,
) -> Result<(Key, f32, f32), AnalysisError>; // (key, confidence, clarity)

// src/pipeline/report.rs
pub(crate) fn confidence_warnings(bpm: f32, grid_stability: f32, key_confidence: f32, key_clarity: f32)
    -> (Vec<String>, Vec<crate::analysis::result::AnalysisFlag>);

// src/pipeline/mod.rs
pub(crate) fn shift_grid(grid: BeatGrid, offset_seconds: f32) -> BeatGrid;
```

**Why these shapes (from the data-flow audit):**
- **`detect_key` returns `Result`.** Its segment-voting loop propagates errors with `?` (lib.rs:1436, 1438), bypassing the `Key::Major(0)` fallbacks. Returning a plain tuple would change behaviour.
- **`estimate_tempo` returns `Result`.** The legacy estimator's `?` (lib.rs:331, 340) aborts the whole analysis today. That stays as it is in this phase; changing it is the 2.0 API phase (phase 6 since the 2026-12-01 renumbering).
- **The STFT is its own stage.** It is computed at lib.rs:182 but also read by key detection (1070, 1074). Splitting it out lets `analyze_key` skip tempo estimation.
- **`processing_time_ms` keeps its current scope.** Today it is measured after key detection and before warnings/result build (lib.rs:1627), and `analyze_audio` keeps it there.

---

### Task 1: Golden-output test (the safety net)

**Files:**
- Create: `tests/golden.rs`
- Create: `tests/golden/*.json` (generated)

CI runs on `ubuntu-latest`; development is on Windows. Float transcendental functions can differ in the last bits between platforms, so comparisons use a tight tolerance instead of exact equality:
- integers, key and vector lengths must match exactly;
- floats must match to 1e-4 relative or 1e-6 absolute.

A refactor mistake shows up far above that.

- [ ] **Step 1: Write the test**

```rust
//! Golden-output test: `analyze_audio` results for fixed inputs must not change while the
//! pipeline is refactored (v2 phase 1). Regenerate deliberately with
//! `STRATUM_UPDATE_GOLDEN=1 cargo test --test golden`, and say why in the commit message.

use serde_json::Value;
use std::path::PathBuf;
use stratum_dsp::{analyze_audio, AnalysisConfig};

const SR: u32 = 44_100;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load_wav(name: &str) -> (Vec<f32>, u32) {
    let mut r = hound::WavReader::open(root().join("tests/fixtures").join(name)).unwrap();
    let spec = r.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap()).collect(),
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.unwrap() as f32 / max).collect()
        }
    };
    let ch = spec.channels as usize;
    let mono = raw
        .chunks(ch)
        .map(|c| c.iter().sum::<f32>() / ch as f32)
        .collect();
    (mono, spec.sample_rate)
}

fn click_track(bpm: f32, start_s: f32, total_s: f32) -> Vec<f32> {
    let total = (SR as f32 * total_s) as usize;
    let mut x = vec![0.0f32; total];
    let period = 60.0 / bpm as f64;
    let mut t = start_s as f64;
    while t < total_s as f64 {
        let s0 = (t * SR as f64).round() as usize;
        for i in 0..2000 {
            if s0 + i < total {
                let env = (-(i as f32) / 300.0).exp();
                x[s0 + i] += 0.8 * env * ((i as f32) * 0.3).sin();
            }
        }
        t += period;
    }
    x
}

fn cases() -> Vec<(&'static str, Vec<f32>, u32, AnalysisConfig)> {
    let mut v = Vec::new();
    for name in ["120bpm_4bar.wav", "128bpm_4bar.wav", "cmajor_scale.wav", "mixed_silence.wav"] {
        let (x, sr) = load_wav(name);
        v.push((name, x, sr, AnalysisConfig::default()));
    }
    v.push(("click_128_lead3s", click_track(128.0, 3.0, 40.0), SR, AnalysisConfig::default()));
    v.push(("click_174", click_track(174.0, 0.0, 40.0), SR, AnalysisConfig::default()));
    let (x, sr) = load_wav("128bpm_4bar.wav");
    let cfg = AnalysisConfig {
        emit_tempogram_candidates: true,
        ..AnalysisConfig::default()
    };
    v.push(("128bpm_4bar_candidates", x, sr, cfg));
    v
}

fn result_json(samples: &[f32], sr: u32, cfg: AnalysisConfig) -> Value {
    let r = analyze_audio(samples, sr, cfg).unwrap();
    let mut j = serde_json::to_value(&r).unwrap();
    j["metadata"]["processing_time_ms"] = Value::from(0.0); // wall-clock, not a result
    j
}

fn assert_close(path: &str, got: &Value, want: &Value) {
    match (got, want) {
        (Value::Number(g), Value::Number(w)) if g.is_f64() || w.is_f64() => {
            let (g, w) = (g.as_f64().unwrap(), w.as_f64().unwrap());
            let ok = (g - w).abs() <= 1e-6 || (g - w).abs() <= 1e-4 * w.abs();
            assert!(ok, "{path}: got {g}, golden {w}");
        }
        (Value::Array(g), Value::Array(w)) => {
            assert_eq!(g.len(), w.len(), "{path}: length changed");
            for (i, (a, b)) in g.iter().zip(w).enumerate() {
                assert_close(&format!("{path}[{i}]"), a, b);
            }
        }
        (Value::Object(g), Value::Object(w)) => {
            let mut gk: Vec<_> = g.keys().collect();
            let mut wk: Vec<_> = w.keys().collect();
            gk.sort();
            wk.sort();
            assert_eq!(gk, wk, "{path}: fields changed");
            for k in wk {
                assert_close(&format!("{path}.{k}"), &g[k], &w[k]);
            }
        }
        _ => assert_eq!(got, want, "{path}"),
    }
}

#[test]
fn analyze_audio_matches_golden_outputs() {
    let update = std::env::var("STRATUM_UPDATE_GOLDEN").is_ok();
    let dir = root().join("tests/golden");
    for (name, x, sr, cfg) in cases() {
        let got = result_json(&x, sr, cfg);
        let file = dir.join(format!("{name}.json"));
        if update {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&file, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
            continue;
        }
        let want: Value = serde_json::from_str(
            &std::fs::read_to_string(&file)
                .unwrap_or_else(|_| panic!("missing {}; run with STRATUM_UPDATE_GOLDEN=1", file.display())),
        )
        .unwrap();
        assert_close(name, &got, &want);
    }
}
```

- [ ] **Step 2: Run without golden files; confirm it fails for the right reason**

Run: `cargo test --test golden`
Expected: FAIL with `missing ...tests/golden/120bpm_4bar.wav.json; run with STRATUM_UPDATE_GOLDEN=1`

- [ ] **Step 3: Generate the golden files from v1.1.0 behaviour**

Run (PowerShell): `$env:STRATUM_UPDATE_GOLDEN='1'; cargo test --test golden; Remove-Item Env:STRATUM_UPDATE_GOLDEN`
Expected: PASS, with 7 files in `tests/golden/`.

- [ ] **Step 4: Confirm the outputs are deterministic and the test bites**

1. Run `cargo test --test golden` twice. Expected: PASS both times.
2. Temporarily change `0.03` to `0.04` in the `refine_bpm` call in `src/lib.rs` (marker `// v1.1: fine BPM refinement`).
3. Run `cargo test --test golden`. Expected: FAIL on a `bpm` field.
4. Revert the change and check with `git diff src/` (expected: empty).

- [ ] **Step 5: Commit**

```
git add tests/golden.rs tests/golden
git commit -m "test: golden-output safety net for the v2 pipeline split"
```

---

### Task 2: Pipeline module + preprocessing stage

**Files:**
- Create: `src/pipeline/mod.rs`, `src/pipeline/preprocess.rs`
- Modify: `src/lib.rs` (declare `mod pipeline;` after `pub mod preprocessing;`; replace the moved block)

- [ ] **Step 1: Create `src/pipeline/mod.rs`**

```rust
//! Internal analysis stages. `analyze_audio`, `analyze_bpm` and `analyze_key` are compositions
//! of these functions. Times inside the pipeline are relative to the silence-trimmed audio
//! until the public entry point shifts them back (see `Prepared::trim_offset_seconds`).

pub(crate) mod preprocess;

use crate::analysis::result::BeatGrid;

/// Add `offset_seconds` to every time in `grid`, clamping at 0.
pub(crate) fn shift_grid(grid: BeatGrid, offset_seconds: f32) -> BeatGrid {
    let shift = |v: Vec<f32>| -> Vec<f32> {
        v.into_iter().map(|t| (t + offset_seconds).max(0.0)).collect()
    };
    BeatGrid {
        downbeats: shift(grid.downbeats),
        beats: shift(grid.beats),
        bars: shift(grid.bars),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_grid_moves_every_time_and_clamps_at_zero() {
        let g = BeatGrid { downbeats: vec![0.01], beats: vec![0.01, 0.5], bars: vec![1.0] };
        let s = shift_grid(g, -0.02);
        assert_eq!(s.downbeats, vec![0.0]);
        assert_eq!(s.beats, vec![0.0, 0.48]);
        assert_eq!(s.bars, vec![0.98]);
    }
}
```

The `.max(0.0)` clamp matches the phase-alignment shift (lib.rs:1012). The trim-offset shift (lib.rs:1662) does not clamp, but its offset is never negative, so the clamp changes nothing there. The golden test confirms this in Task 6.

- [ ] **Step 2: Create `src/pipeline/preprocess.rs`**

```rust
use crate::config::AnalysisConfig;
use crate::error::AnalysisError;

pub(crate) struct Prepared {
    /// Normalized, silence-trimmed samples. All stage times are relative to these.
    pub trimmed: Vec<f32>,
    /// Seconds of leading silence removed; add to every reported time.
    pub trim_offset_seconds: f32,
}

pub(crate) fn preprocess(
    samples: &[f32],
    sample_rate: u32,
    config: &AnalysisConfig,
) -> Result<Prepared, AnalysisError> {
    // MOVED VERBATIM from lib.rs: from `if samples.is_empty() {` (line 100)
    // through the `let trim_offset_seconds = ...;` statement (line 163).
    // The moved code defines `trimmed_samples` and `trim_offset_seconds`; return them:
    Ok(Prepared {
        trimmed: trimmed_samples,
        trim_offset_seconds,
    })
}
```

Paste the moved block where the comment says. The moved code contains its own `use preprocessing::...` lines. Rewrite those two paths as `use crate::preprocessing::...`; that is the only edit to the block.

- [ ] **Step 3: Replace the block in `analyze_audio`**

In `src/lib.rs`, delete lines 100–163 (the code you moved) and put this in their place:

```rust
    let pipeline::preprocess::Prepared {
        trimmed: trimmed_samples,
        trim_offset_seconds,
    } = pipeline::preprocess::preprocess(samples, sample_rate, &config)?;
```

The rest of `analyze_audio` keeps compiling unchanged, because the two names it uses are re-bound.

- [ ] **Step 4: Verify**

Run the three ground-rule commands. Expected: all PASS, including `analyze_audio_matches_golden_outputs` and `shift_grid_moves_every_time_and_clamps_at_zero`.

- [ ] **Step 5: Commit**

```
git add src/pipeline src/lib.rs
git commit -m "refactor: move input validation and preprocessing into pipeline::preprocess"
```

---

### Task 3: Onset and spectrogram stages

**Files:**
- Create: `src/pipeline/onsets.rs`, `src/pipeline/spectrogram.rs`
- Modify: `src/pipeline/mod.rs`, `src/lib.rs`

- [ ] **Step 1: Create `src/pipeline/onsets.rs`**

```rust
use crate::config::AnalysisConfig;
use crate::error::AnalysisError;
use crate::features::onset::energy_flux::detect_energy_flux_onsets;

/// Energy-flux onsets (sample indices into the trimmed audio).
pub(crate) fn detect_onsets(trimmed: &[f32], config: &AnalysisConfig) -> Result<Vec<usize>, AnalysisError> {
    let energy_onsets = detect_energy_flux_onsets(
        trimmed,
        config.frame_size,
        config.hop_size,
        -20.0, // threshold_db
    )?;
    log::debug!("Detected {} onsets using energy flux", energy_onsets.len());
    Ok(energy_onsets)
}
```

This is the body of lib.rs:168–177 (marker `// Phase 1A: Onset Detection`), with `&trimmed_samples` changed to `trimmed`.

- [ ] **Step 2: Create `src/pipeline/spectrogram.rs`**

```rust
use crate::config::AnalysisConfig;
use crate::error::AnalysisError;
use crate::features::chroma::extractor::compute_stft;

/// Magnitude STFT frames shared by tempo estimation and key detection.
pub(crate) fn magnitude_spectrogram(
    trimmed: &[f32],
    config: &AnalysisConfig,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    compute_stft(trimmed, config.frame_size, config.hop_size)
}
```

This is lib.rs:181–182 (just after the marker `// Phase 1F: Tempogram-based BPM Detection`).

- [ ] **Step 3: Register the modules**

In `src/pipeline/mod.rs`, under `pub(crate) mod preprocess;`, add:

```rust
pub(crate) mod onsets;
pub(crate) mod spectrogram;
```

- [ ] **Step 4: Replace the blocks in `analyze_audio`**

Replace the onset block (from `// Phase 1A: Onset Detection` through the `log::debug!("Detected {} onsets ...` statement) with:

```rust
    let energy_onsets = pipeline::onsets::detect_onsets(&trimmed_samples, &config)?;
```

Replace the two STFT lines after `// Phase 1F: ...` (`use features::chroma::extractor::compute_stft;` and `let magnitude_spec_frames = compute_stft(...)?;`) with:

```rust
    let magnitude_spec_frames = pipeline::spectrogram::magnitude_spectrogram(&trimmed_samples, &config)?;
```

The key-detection block also calls `compute_stft` (lib.rs:1063) and relied on the earlier `use`. Add `use features::chroma::extractor::compute_stft;` at the top of the key block, next to its other `use features::chroma::extractor::{...}` import.

- [ ] **Step 5: Verify**

Run the three ground-rule commands. Expected: all PASS.

- [ ] **Step 6: Commit**

```
git add src/pipeline src/lib.rs
git commit -m "refactor: move onset detection and the shared STFT into pipeline stages"
```

---

### Task 4: Tempo stage

**Files:**
- Create: `src/pipeline/tempo.rs`
- Modify: `src/pipeline/mod.rs`, `src/lib.rs`

This is the largest move: about 770 lines, from just after the STFT line through the end of the v1.1 refinement block.

- [ ] **Step 1: Create `src/pipeline/tempo.rs`**

```rust
use crate::config::AnalysisConfig;
use crate::error::AnalysisError;

#[derive(Debug, Default)]
pub(crate) struct TempoDiagnostics {
    pub candidates: Option<Vec<crate::analysis::result::TempoCandidateDebug>>,
    pub multi_res_triggered: Option<bool>,
    pub multi_res_used: Option<bool>,
    pub percussive_triggered: Option<bool>,
    pub percussive_used: Option<bool>,
}

pub(crate) struct TempoStage {
    /// BPM after v1.1 refinement; 0.0 when no estimate.
    pub bpm: f32,
    pub bpm_confidence: f32,
    /// Onset sample indices chosen for beat tracking.
    pub onsets_for_beat_tracking: Vec<usize>,
    pub diagnostics: TempoDiagnostics,
}

pub(crate) fn estimate_tempo(
    trimmed: &[f32],
    sample_rate: u32,
    energy_onsets: &[usize],
    magnitude_spec_frames: &[Vec<f32>],
    config: &AnalysisConfig,
) -> Result<TempoStage, AnalysisError> {
    // Aliases so the moved block compiles unchanged.
    let trimmed_samples = trimmed;
    let energy_onsets: Vec<usize> = energy_onsets.to_vec();
    let magnitude_spec_frames = magnitude_spec_frames;

    // MOVED VERBATIM from lib.rs: from the comment `// Onset consensus (improves beat tracking`
    // (line 184) through the end of the v1.1 refinement `let bpm = if ... { ... } else { bpm };`
    // (line 943).

    Ok(TempoStage {
        bpm,
        bpm_confidence,
        onsets_for_beat_tracking,
        diagnostics: TempoDiagnostics {
            candidates: tempogram_candidates,
            multi_res_triggered: tempogram_multi_res_triggered,
            multi_res_used: tempogram_multi_res_used,
            percussive_triggered: tempogram_percussive_triggered,
            percussive_used: tempogram_percussive_used,
        },
    })
}
```

Fixing up the moved code:
- **Imports.** Inside the block, every `use features::...` becomes `use crate::features::...`, and `use analysis::...` becomes `use crate::analysis::...`.
- **Borrows.** Wherever the block passed `&trimmed_samples` or `&magnitude_spec_frames`, the aliases are already references, so drop the `&` if the compiler reports `&&[f32]` or `&&[Vec<f32>]`. That is the only other permitted edit.
- **Owned copy of the onsets.** `energy_onsets.to_vec()` is there because the block clones and reassigns onset vectors (lib.rs:189–190, 297–298). Taking an owned copy keeps it verbatim.

The `if bpm == 0.0 { log::warn!... }` logging block after the refinement (lib.rs:945–953) stays in `analyze_audio`, because it logs the final value.

- [ ] **Step 2: Register the module**

Add `pub(crate) mod tempo;` to `src/pipeline/mod.rs`.

- [ ] **Step 3: Replace the block in `analyze_audio`**

Delete the moved range and put this in its place:

```rust
    let pipeline::tempo::TempoStage {
        bpm,
        bpm_confidence,
        onsets_for_beat_tracking,
        diagnostics: tempo_diagnostics,
    } = pipeline::tempo::estimate_tempo(
        &trimmed_samples,
        sample_rate,
        &energy_onsets,
        &magnitude_spec_frames,
        &config,
    )?;
```

In the `AnalysisMetadata { ... }` literal near the end of `analyze_audio`, replace the five `tempogram_*` fields with:

```rust
            tempogram_candidates: tempo_diagnostics.candidates,
            tempogram_multi_res_triggered: tempo_diagnostics.multi_res_triggered,
            tempogram_multi_res_used: tempo_diagnostics.multi_res_used,
            tempogram_percussive_triggered: tempo_diagnostics.percussive_triggered,
            tempogram_percussive_used: tempo_diagnostics.percussive_used,
```

- [ ] **Step 4: Verify**

Run the three ground-rule commands. Expected: all PASS. The `128bpm_4bar_candidates` golden case is the one that exercises the diagnostics.

- [ ] **Step 5: Commit**

```
git add src/pipeline src/lib.rs
git commit -m "refactor: move BPM estimation (consensus, tempogram, fusion, refine) into pipeline::tempo"
```

---

### Task 5: Beat-tracking stage

**Files:**
- Create: `src/pipeline/beats.rs`
- Modify: `src/pipeline/mod.rs`, `src/lib.rs`

- [ ] **Step 1: Create `src/pipeline/beats.rs`**

```rust
use crate::analysis::result::BeatGrid;
use crate::features::beat_tracking::generate_beat_grid;
use crate::features::beat_tracking::phase::estimate_grid_phase_offset;

fn empty_grid() -> BeatGrid {
    BeatGrid { downbeats: vec![], beats: vec![], bars: vec![] }
}

/// HMM beat grid, then v1.1 phase alignment. Times are in trimmed-audio seconds.
/// Returns (grid, stability); an empty grid with stability 0.0 when tracking is impossible.
pub(crate) fn track_beats(
    trimmed: &[f32],
    sample_rate: u32,
    bpm: f32,
    bpm_confidence: f32,
    onsets_for_beat_tracking: &[usize],
    energy_onset_count: usize,
) -> (BeatGrid, f32) {
    let (beat_grid, grid_stability) = if bpm > 0.0 && onsets_for_beat_tracking.len() >= 2 {
        let onsets_seconds: Vec<f32> = onsets_for_beat_tracking
            .iter()
            .map(|&sample_idx| sample_idx as f32 / sample_rate as f32)
            .collect();
        match generate_beat_grid(bpm, bpm_confidence, &onsets_seconds, sample_rate) {
            Ok((grid, stability)) => {
                log::debug!(
                    "Beat grid generated: {} beats, {} downbeats, stability={:.3}",
                    grid.beats.len(),
                    grid.downbeats.len(),
                    stability
                );
                (grid, stability)
            }
            Err(e) => {
                log::warn!("Beat tracking failed: {}, using empty grid", e);
                (empty_grid(), 0.0)
            }
        }
    } else {
        log::debug!(
            "Skipping beat tracking: BPM={:.2}, onsets={}",
            bpm,
            energy_onset_count
        );
        (empty_grid(), 0.0)
    };

    // v1.1: align the grid's phase to the audio's transients (see lib.rs history).
    let beat_grid = if beat_grid.beats.len() >= 8 {
        match estimate_grid_phase_offset(trimmed, sample_rate, &beat_grid.beats, 0.08) {
            Some(off) if off.abs() > 1e-4 => {
                log::debug!("Beat grid phase correction: {:+.1} ms", off * 1000.0);
                super::shift_grid(beat_grid, off)
            }
            _ => beat_grid,
        }
    } else {
        beat_grid
    };

    (beat_grid, grid_stability)
}
```

This is lib.rs:955–1024 (markers `// Phase 1C: Beat Tracking` and `// v1.1: align the grid's phase`). The literal empty grids become `empty_grid()`, and the inline `shift` closure becomes `shift_grid`. `shift_grid` clamps at 0 exactly like the original closure (lib.rs:1012).

- [ ] **Step 2: Register the module**

Add `pub(crate) mod beats;` to `src/pipeline/mod.rs`.

- [ ] **Step 3: Replace the block in `analyze_audio`**

Delete from `// Phase 1C: Beat Tracking` through the end of the phase-alignment `let beat_grid = ...;` and put this in its place:

```rust
    let (beat_grid, grid_stability) = pipeline::beats::track_beats(
        &trimmed_samples,
        sample_rate,
        bpm,
        bpm_confidence,
        &onsets_for_beat_tracking,
        energy_onsets.len(),
    );
```

- [ ] **Step 4: Verify**

Run the three ground-rule commands. Expected: all PASS. `click_128_lead3s` and the regression test `beat_grid_is_phase_aligned_to_transients` cover this stage.

- [ ] **Step 5: Commit**

```
git add src/pipeline src/lib.rs
git commit -m "refactor: move beat tracking and phase alignment into pipeline::beats"
```

---

### Task 6: Key stage, report stage, and the slim `analyze_audio`

**Files:**
- Create: `src/pipeline/key.rs`, `src/pipeline/report.rs`
- Modify: `src/pipeline/mod.rs`, `src/lib.rs`

- [ ] **Step 1: Create `src/pipeline/key.rs`**

```rust
use crate::analysis::result::{BeatGrid, Key};
use crate::config::AnalysisConfig;
use crate::error::AnalysisError;

/// Key detection. Returns (key, confidence, clarity). `beat_grid` (trimmed-audio time) is read
/// only when `config.enable_key_beat_synchronous` is set.
pub(crate) fn detect_key(
    trimmed: &[f32],
    sample_rate: u32,
    magnitude_spec_frames: &[Vec<f32>],
    beat_grid: &BeatGrid,
    config: &AnalysisConfig,
) -> Result<(Key, f32, f32), AnalysisError> {
    let trimmed_samples = trimmed;
    let magnitude_spec_frames = magnitude_spec_frames;

    // MOVED VERBATIM from lib.rs: the whole expression after
    // `let (key, key_confidence, key_clarity) = ` under the marker `// Phase 1D: Key Detection`
    // (lines 1027–1625), i.e. `if trimmed_samples.len() >= config.frame_size { ... } else { ... }`.
    // Bind it: `let (key, key_confidence, key_clarity) = <moved expression>;`
    // The `?` operators inside (lines 1436, 1438) now return from detect_key, which
    // analyze_audio propagates with `?`: same behaviour as before.

    Ok((key, key_confidence, key_clarity))
}
```

Fix up the moved code as in Task 4: change the import paths to `crate::`, and drop redundant `&` on the aliases. The nested helper `fn chroma_tonalness` (lib.rs:1302) moves with the block.

- [ ] **Step 2: Create `src/pipeline/report.rs`**

Move the block between the `processing_time_ms` line and the marker `// Phase 1E: Build result` (lib.rs:1629–1655) into:

```rust
use crate::analysis::result::AnalysisFlag;

/// Human-readable warnings and flags derived from the stage outputs.
pub(crate) fn confidence_warnings(
    bpm: f32,
    grid_stability: f32,
    key_confidence: f32,
    key_clarity: f32,
) -> (Vec<String>, Vec<AnalysisFlag>) {
    // MOVED VERBATIM: from `let mut confidence_warnings = Vec::new();` through the last
    // `flags.push(...)` / closing brace of the key-clarity check.
    // `crate::analysis::result::AnalysisFlag::WeakTonality` may stay fully qualified.
    (confidence_warnings, flags)
}
```

- [ ] **Step 3: Register the modules**

In `src/pipeline/mod.rs`, add:

```rust
pub(crate) mod key;
pub(crate) mod report;
```

- [ ] **Step 4: Rewrite `analyze_audio`'s body**

Keep the doc comment and signature. The full body becomes:

```rust
    use std::time::Instant;
    let start_time = Instant::now();

    log::debug!(
        "Starting audio analysis: {} samples at {} Hz",
        samples.len(),
        sample_rate
    );

    let pipeline::preprocess::Prepared {
        trimmed: trimmed_samples,
        trim_offset_seconds,
    } = pipeline::preprocess::preprocess(samples, sample_rate, &config)?;

    let energy_onsets = pipeline::onsets::detect_onsets(&trimmed_samples, &config)?;
    let magnitude_spec_frames =
        pipeline::spectrogram::magnitude_spectrogram(&trimmed_samples, &config)?;

    let pipeline::tempo::TempoStage {
        bpm,
        bpm_confidence,
        onsets_for_beat_tracking,
        diagnostics: tempo_diagnostics,
    } = pipeline::tempo::estimate_tempo(
        &trimmed_samples,
        sample_rate,
        &energy_onsets,
        &magnitude_spec_frames,
        &config,
    )?;

    if bpm == 0.0 {
        log::warn!("Could not estimate BPM: tempogram and legacy methods both failed");
    } else {
        log::debug!("Estimated BPM: {:.2} (confidence: {:.3})", bpm, bpm_confidence);
    }

    let (beat_grid, grid_stability) = pipeline::beats::track_beats(
        &trimmed_samples,
        sample_rate,
        bpm,
        bpm_confidence,
        &onsets_for_beat_tracking,
        energy_onsets.len(),
    );

    let (key, key_confidence, key_clarity) = pipeline::key::detect_key(
        &trimmed_samples,
        sample_rate,
        &magnitude_spec_frames,
        &beat_grid,
        &config,
    )?;

    let processing_time_ms = start_time.elapsed().as_secs_f32() * 1000.0;

    let (confidence_warnings, flags) =
        pipeline::report::confidence_warnings(bpm, grid_stability, key_confidence, key_clarity);

    // Beat-synchronous chroma used trimmed-audio time; shift the grid back to the caller's
    // audio only now (v1.1 fix).
    let beat_grid = if trim_offset_seconds > 0.0 {
        pipeline::shift_grid(beat_grid, trim_offset_seconds)
    } else {
        beat_grid
    };

    let result = AnalysisResult {
        bpm,
        bpm_confidence,
        key,
        key_confidence,
        key_clarity,
        beat_grid,
        grid_stability,
        metadata: AnalysisMetadata {
            duration_seconds: trimmed_samples.len() as f32 / sample_rate as f32,
            sample_rate,
            processing_time_ms,
            algorithm_version: env!("CARGO_PKG_VERSION").to_string(),
            onset_method_consensus: if energy_onsets.is_empty() { 0.0 } else { 1.0 },
            methods_used: vec![
                "energy_flux".to_string(),
                "chroma_extraction".to_string(),
                "key_detection".to_string(),
            ],
            flags,
            confidence_warnings,
            tempogram_candidates: tempo_diagnostics.candidates,
            tempogram_multi_res_triggered: tempo_diagnostics.multi_res_triggered,
            tempogram_multi_res_used: tempo_diagnostics.multi_res_used,
            tempogram_percussive_triggered: tempo_diagnostics.percussive_triggered,
            tempogram_percussive_used: tempo_diagnostics.percussive_used,
        },
    };

    let confidence = analysis::confidence::compute_confidence(&result);
    log::debug!(
        "Analysis complete: BPM={:.2} (conf={:.3}), Key={:?} (conf={:.3}), Overall confidence={:.3}",
        result.bpm,
        confidence.bpm_confidence,
        result.key,
        confidence.key_confidence,
        confidence.overall_confidence
    );

    Ok(result)
```

The `processing_time_ms` formula is the original one from lib.rs:1627, and it stays in the same position: after key detection, before warnings.

- [ ] **Step 5: Verify**

1. Run the three ground-rule commands. Expected: all PASS.
2. Run `(Get-Content src/lib.rs | Measure-Object -Line).Lines`. Expected: well under 300 (was 1,715).

- [ ] **Step 6: Commit**

```
git add src/pipeline src/lib.rs
git commit -m "refactor: move key detection and warnings into pipeline; analyze_audio is now a stage sequence"
```

---

### Task 7: `analyze_bpm` entry point

**Files:**
- Create: `tests/entry_points.rs`
- Modify: `src/analysis/result.rs` (new `TempoResult`), `src/lib.rs` (new fn + re-export)

- [ ] **Step 1: Write the failing test**

```rust
//! The focused entry points must agree with `analyze_audio` on the same input and config.

use stratum_dsp::{analyze_audio, analyze_bpm, AnalysisConfig};

const SR: u32 = 44_100;

fn click_track(bpm: f32, start_s: f32, total_s: f32) -> Vec<f32> {
    let total = (SR as f32 * total_s) as usize;
    let mut x = vec![0.0f32; total];
    let period = 60.0 / bpm as f64;
    let mut t = start_s as f64;
    while t < total_s as f64 {
        let s0 = (t * SR as f64).round() as usize;
        for i in 0..2000 {
            if s0 + i < total {
                let env = (-(i as f32) / 300.0).exp();
                x[s0 + i] += 0.8 * env * ((i as f32) * 0.3).sin();
            }
        }
        t += period;
    }
    x
}

#[test]
fn analyze_bpm_matches_analyze_audio() {
    for &(bpm, lead) in &[(128.0f32, 0.0f32), (124.5, 2.5), (140.0, 0.0)] {
        let x = click_track(bpm, lead, 30.0);
        let full = analyze_audio(&x, SR, AnalysisConfig::default()).unwrap();
        let tempo = analyze_bpm(&x, SR, AnalysisConfig::default()).unwrap();
        assert_eq!(tempo.bpm, full.bpm);
        assert_eq!(tempo.bpm_confidence, full.bpm_confidence);
        assert_eq!(tempo.beat_grid.beats, full.beat_grid.beats);
        assert_eq!(tempo.beat_grid.downbeats, full.beat_grid.downbeats);
        assert_eq!(tempo.grid_stability, full.grid_stability);
    }
}
```

- [ ] **Step 2: Run it and confirm it fails**

Run: `cargo test --test entry_points`
Expected: compile error `unresolved import stratum_dsp::analyze_bpm`.

- [ ] **Step 3: Add `TempoResult` to `src/analysis/result.rs`**

Put it after the `BeatGrid` struct:

```rust
/// Result of [`crate::analyze_bpm`]: tempo and beat grid without key detection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TempoResult {
    /// BPM (0.0 when no tempo could be estimated).
    pub bpm: f32,
    /// BPM confidence (0.0–1.0).
    pub bpm_confidence: f32,
    /// Beat grid; times are measured from the start of the input audio.
    pub beat_grid: BeatGrid,
    /// Beat-grid stability (0.0–1.0).
    pub grid_stability: f32,
}
```

- [ ] **Step 4: Add `analyze_bpm` to `src/lib.rs`**

Add `TempoResult` to the existing `pub use analysis::result::{...}` line. Put this function after `analyze_audio`:

```rust
/// Tempo and beat grid only: skips key detection, so it is faster than [`analyze_audio`].
/// Results are identical to the corresponding fields of [`analyze_audio`] for the same input
/// and config.
///
/// # Errors
///
/// Same as [`analyze_audio`].
pub fn analyze_bpm(
    samples: &[f32],
    sample_rate: u32,
    config: AnalysisConfig,
) -> Result<TempoResult, AnalysisError> {
    let prepared = pipeline::preprocess::preprocess(samples, sample_rate, &config)?;
    let energy_onsets = pipeline::onsets::detect_onsets(&prepared.trimmed, &config)?;
    let spec = pipeline::spectrogram::magnitude_spectrogram(&prepared.trimmed, &config)?;
    let tempo = pipeline::tempo::estimate_tempo(
        &prepared.trimmed,
        sample_rate,
        &energy_onsets,
        &spec,
        &config,
    )?;
    let (beat_grid, grid_stability) = pipeline::beats::track_beats(
        &prepared.trimmed,
        sample_rate,
        tempo.bpm,
        tempo.bpm_confidence,
        &tempo.onsets_for_beat_tracking,
        energy_onsets.len(),
    );
    Ok(TempoResult {
        bpm: tempo.bpm,
        bpm_confidence: tempo.bpm_confidence,
        beat_grid: pipeline::shift_grid(beat_grid, prepared.trim_offset_seconds),
        grid_stability,
    })
}
```

`shift_grid` with offset 0.0 is the identity (the times are already ≥ 0), so there is no `if` here.

- [ ] **Step 5: Run the test**

Run: `cargo test --test entry_points`
Expected: PASS. Then run the three ground-rule commands; all PASS.

- [ ] **Step 6: Commit**

```
git add tests/entry_points.rs src/analysis/result.rs src/lib.rs
git commit -m "feat: add analyze_bpm (tempo and beat grid without key detection)"
```

---

### Task 8: `analyze_key` entry point

**Files:**
- Modify: `tests/entry_points.rs`, `src/analysis/result.rs`, `src/lib.rs`

- [ ] **Step 1: Add the failing tests to `tests/entry_points.rs`**

Change the import line to `use stratum_dsp::{analyze_audio, analyze_bpm, analyze_key, AnalysisConfig};`, then append:

```rust
fn load_fixture(name: &str) -> (Vec<f32>, u32) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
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

#[test]
fn analyze_key_matches_analyze_audio() {
    for name in ["cmajor_scale.wav", "128bpm_4bar.wav", "120bpm_4bar.wav"] {
        let (x, sr) = load_fixture(name);
        let full = analyze_audio(&x, sr, AnalysisConfig::default()).unwrap();
        let k = analyze_key(&x, sr, AnalysisConfig::default()).unwrap();
        assert_eq!(k.key, full.key, "{name}");
        assert_eq!(k.key_confidence, full.key_confidence, "{name}");
        assert_eq!(k.key_clarity, full.key_clarity, "{name}");
    }
}

#[test]
fn analyze_key_matches_analyze_audio_with_beat_synchronous_chroma() {
    let cfg = || AnalysisConfig {
        enable_key_beat_synchronous: true,
        ..AnalysisConfig::default()
    };
    let (x, sr) = load_fixture("128bpm_4bar.wav");
    let full = analyze_audio(&x, sr, cfg()).unwrap();
    let k = analyze_key(&x, sr, cfg()).unwrap();
    assert_eq!(k.key, full.key);
    assert_eq!(k.key_confidence, full.key_confidence);
    assert_eq!(k.key_clarity, full.key_clarity);
}
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `cargo test --test entry_points`
Expected: compile error `unresolved import stratum_dsp::analyze_key`.

- [ ] **Step 3: Add `KeyResult` to `src/analysis/result.rs`, after `TempoResult`**

```rust
/// Result of [`crate::analyze_key`]: key detection without tempo or beat tracking
/// (unless beat-synchronous chroma is enabled, which needs a beat grid).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct KeyResult {
    /// Detected key.
    pub key: Key,
    /// Key confidence (0.0–1.0).
    pub key_confidence: f32,
    /// Key clarity / tonal strength (0.0–1.0).
    pub key_clarity: f32,
}
```

- [ ] **Step 4: Add `analyze_key` to `src/lib.rs`**

Add `KeyResult` to the `pub use analysis::result::{...}` line, and put this after `analyze_bpm`:

```rust
/// Key only. Skips tempo estimation and beat tracking unless
/// `config.enable_key_beat_synchronous` is set (that mode aligns chroma to beats, so it needs
/// them). Results are identical to the key fields of [`analyze_audio`] for the same input and
/// config.
///
/// # Errors
///
/// Same as [`analyze_audio`].
pub fn analyze_key(
    samples: &[f32],
    sample_rate: u32,
    config: AnalysisConfig,
) -> Result<KeyResult, AnalysisError> {
    let prepared = pipeline::preprocess::preprocess(samples, sample_rate, &config)?;
    let spec = pipeline::spectrogram::magnitude_spectrogram(&prepared.trimmed, &config)?;
    let beat_grid = if config.enable_key_beat_synchronous {
        let energy_onsets = pipeline::onsets::detect_onsets(&prepared.trimmed, &config)?;
        let tempo = pipeline::tempo::estimate_tempo(
            &prepared.trimmed,
            sample_rate,
            &energy_onsets,
            &spec,
            &config,
        )?;
        pipeline::beats::track_beats(
            &prepared.trimmed,
            sample_rate,
            tempo.bpm,
            tempo.bpm_confidence,
            &tempo.onsets_for_beat_tracking,
            energy_onsets.len(),
        )
        .0
    } else {
        BeatGrid { downbeats: vec![], beats: vec![], bars: vec![] }
    };
    let (key, key_confidence, key_clarity) =
        pipeline::key::detect_key(&prepared.trimmed, sample_rate, &spec, &beat_grid, &config)?;
    Ok(KeyResult { key, key_confidence, key_clarity })
}
```

One behaviour difference: with default config, `analyze_key` does not run tempo estimation. Today the legacy BPM estimator's `?` can abort `analyze_audio` (lib.rs:331, 340), so `analyze_key` can succeed on input where `analyze_audio` returns an error. That is acceptable, since it only ever succeeds where the full analysis fails. Document it in the CHANGELOG entry (Task 9).

- [ ] **Step 5: Run the tests**

Run: `cargo test --test entry_points`
Expected: PASS (3 tests). Then run the three ground-rule commands; all PASS.

- [ ] **Step 6: Commit**

```
git add tests/entry_points.rs src/analysis/result.rs src/lib.rs
git commit -m "feat: add analyze_key (key detection without tempo unless beat-synchronous)"
```

---

### Task 9: Docs and version

**Files:**
- Modify: `CHANGELOG.md`, `README.md`, `Cargo.toml`, `src/lib.rs` (crate docs)

- [ ] **Step 1: CHANGELOG**

Add this above `## [1.1.0] - 2026-11-30`:

```markdown
## [1.2.0] - Unreleased

Internal restructuring with no change in results, plus two focused entry points.

### Added
- `analyze_bpm()` → `TempoResult`: tempo and beat grid without key detection.
- `analyze_key()` → `KeyResult`: key without tempo or beat tracking (unless
  `enable_key_beat_synchronous` is set). Both return exactly the values `analyze_audio`
  reports for the same input and config. `analyze_key` can succeed on input where
  `analyze_audio` fails in the BPM stage, since it doesn't run that stage.

### Changed
- `analyze_audio` is now a sequence of internal pipeline stages (`src/pipeline/`) instead of
  one 1,600-line function. Results are unchanged; a golden-output test (`tests/golden.rs`)
  pins them.
```

- [ ] **Step 2: README**

In the usage section, after the existing `analyze_audio` example, add:

```markdown
Only need tempo or key? `analyze_bpm` and `analyze_key` run just the stages they need and
return the same values `analyze_audio` would:

```rust
let tempo = stratum_dsp::analyze_bpm(&samples, 44100, AnalysisConfig::default())?;
let key = stratum_dsp::analyze_key(&samples, 44100, AnalysisConfig::default())?;
println!("{:.2} BPM, {}", tempo.bpm, key.key.alphanumeric());
```
```

- [ ] **Step 3: Version**

In `Cargo.toml`, change `version = "1.1.0"` to `version = "1.2.0"`.

- [ ] **Step 4: Verify**

Run the three ground-rule commands, plus `cargo doc --no-deps --all-features` (expected: no warnings) and `cargo publish --dry-run` (expected: `aborting upload due to dry run`).

- [ ] **Step 5: Commit**

```
git add CHANGELOG.md README.md Cargo.toml Cargo.lock
git commit -m "docs: 1.2.0 changelog, README entry points, version bump"
```

Then open a PR from `v2/pipeline-split` to `main`. Releasing 1.2.0 follows the release checklist: dated changelog → `cargo publish` → tag → GitHub Release → docs.rs check.

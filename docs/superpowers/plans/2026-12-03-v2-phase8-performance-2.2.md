# v2 Phase 8: Performance (2.2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make `analyze_audio` faster without changing any result, fix silent-ish input being reported at 40 BPM, then re-measure the README's speed figures. Ships as 2.2.0.

**Architecture:** Four speed-ups that each give the same floats, bit for bit, as the code they replace (Tasks 1–4), each proven by a test that compares the new code against the old code kept as a test-only reference. Then one deliberate behaviour change (Task 5: no tempo instead of 40 BPM when there is none), a re-profile (Task 6), and the benchmark (Task 7).

**Tech Stack:** Rust 2021, MSRV 1.87; existing `rustfft` 6.2. No new dependencies.

**Branch:** `v2/perf`, from `main` at `6fbdae5` (the 2.1.0 release).

---

## Profile (2026-12-03, before any change)

Linux (WSL Ubuntu 24.04), Ryzen 7 7800X3D, one thread, release build, `analyze_audio` with
`AnalysisConfig::default()` on the first 60 GiantSteps Key tracks (2-minute MP3s). Stage
timers added to a throwaway copy of 6fbdae5; `perf record` on 20 tracks for the function view.
Scratch files: `scratchpad/p8/`.

| Stage | Median per track | Share of analysis time |
|---|---|---|
| Key detection (`pipeline::key`) | 1,295 ms | 58.3 % |
| Tempo (`pipeline::tempo`) | 328 ms | 34.6 % |
| Beat tracking | 81 ms | 3.7 % |
| Shared STFT | 32 ms | 1.5 % |
| Preprocess, onsets | 30 ms | 1.4 % |
| Total `analyze_audio` | 1,788 ms | |

`perf` (share of all samples, including decoding):

- `harmonic_spectrogram_time_mask` 43.6 %, of which `smooth_spectrogram_time` 23.1 % and
  `powf` 8.8 %; the rest is allocation and page faults for full-size copies of the
  spectrogram.
- `compute_stft` 12.1 % (the key stage's 8192-point STFT and the multi-resolution STFTs).
- Multi-resolution tempogram 17.1 %, mostly three STFTs and three band-fused tempograms.
- `superflux_novelty_band` 8.8 %, mostly `ln` over every bin of every frame, once per band.
- HPCP extraction 4.6 %.

## Why the speed-ups are exact

1. **Key detection reads only low bins.** HPCP (the default) looks at peaks between 25 Hz and
   3.5 kHz; plain chroma reads up to 5 kHz. With the key stage's 8192-point FFT at 44.1 kHz
   that is bin 650 of 4,097. The harmonic mask and the time smoothing treat each bin on its
   own, so cutting the spectrogram to the bins the extractor reads gives the same pitch-class
   frames. The magnitudes of the dropped bins are never computed.
2. **The time smoothing walks the spectrogram column by column**, one cache miss per value,
   and allocates a prefix-sum vector per bin. A row-by-row version that keeps the same
   prefix sums (same additions in the same order) in a ring buffer gives the same floats.
3. **Multi-resolution recomputes STFTs it already has.** Its hop-512 STFT is the shared
   spectrogram (same samples, same frame size, same hop). Frame `i` at hop 1024 starts at
   sample `1024 i`, which is frame `2i` at hop 512. Frame `2i` at hop 256 is frame `i` at hop
   512; only the odd hop-256 frames (starting at `512 i + 256`) are new. Each frame's FFT
   depends only on its samples, so reusing frames gives the same values.
4. **`superflux_novelty_band` takes `ln` of the whole frame** for every band, but reads only
   the band's bins. Taking `ln` of the band only gives the same values.

What is **not** done here, because it changes floats: a real-input FFT (`realfft`),
replacing `powf(x, 2.0)` with `x * x`, reordering sums, threads. Each would need the full
benchmark to show the results hold; none is needed to get the big savings.

## File structure

- Modify `src/features/chroma/extractor.rs`: `compute_stft` reuses its buffers; new
  `compute_stft_bins` (first `n_bins` magnitudes only), `chroma_bins_read` and
  `hpcp_bins_read` (how many bins the extractors read); row-order `smooth_spectrogram_time`;
  `harmonic_spectrogram_time_mask` without the extra copies. Tests compare against the old
  code kept in `#[cfg(test)] mod reference`.
- Modify `src/pipeline/key.rs`: compute and condition only the bins the extractor reads.
- Modify `src/features/period/multi_resolution.rs`: new
  `multi_resolution_tempogram_from_spectrogram` that takes the hop-512 spectrogram;
  `multi_resolution_tempogram_from_samples` becomes a wrapper. New `pub(crate)` helper
  `stft_hops_from_512`.
- Modify `src/pipeline/tempo.rs`: pass the shared spectrogram when its hop is 512.
- Modify `src/features/period/novelty.rs`: `superflux_novelty_band` takes `ln` of the band only.
- Task 5 touches `src/pipeline/tempo.rs` or `src/pipeline/beats.rs` (decided by its
  investigation), `tests/golden/{linux,windows}/mixed_silence.wav.json`, and a new test in
  `tests/integration_tests.rs`.
- Docs (Task 8): `README.md`, `CHANGELOG.md`, `ROADMAP.md`, the v2 roadmap, this plan.

## Rules for every task

- Windows: Rust 1.98.1 (no rustup). Run `cargo fmt --all -- --check`,
  `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-features`.
- **The goldens must pass unchanged on Windows** (`cargo test --test golden`) after Tasks
  1–4. Linux goldens are checked in WSL in Task 7 (CI also runs them).
- Equivalence tests compare with `assert_eq!` on `f32` bit patterns (`to_bits()`), never with a
  tolerance.
- Line endings: these `.rs` files and the Markdown docs use CRLF. Keep them.
- Commit after each task. Message trailer:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

---

### Task 1: STFT without per-frame allocation, and a bin-limited STFT

**Files:** Modify `src/features/chroma/extractor.rs`.

- [ ] **Step 1: Keep the current `compute_stft` as a test reference.** Add at the end of the
  file, before `mod tests`:

```rust
/// The pre-2.2 implementations, kept only to prove the new code gives identical floats.
#[cfg(test)]
pub(crate) mod reference {
    use crate::error::AnalysisError;
    use rustfft::num_complex::Complex;
    use rustfft::FftPlanner;

    pub fn compute_stft(
        samples: &[f32],
        frame_size: usize,
        hop_size: usize,
    ) -> Result<Vec<Vec<f32>>, AnalysisError> {
        // (paste the body of today's `compute_stft` unchanged)
    }
}
```

- [ ] **Step 2: Write the failing tests** in `mod tests`:

```rust
    fn noise(n: usize, seed: u32) -> Vec<f32> {
        // xorshift, deterministic, values in [-1, 1)
        let mut s = seed.max(1);
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s as f32 / u32::MAX as f32) * 2.0 - 1.0
            })
            .collect()
    }

    fn assert_frames_bit_equal(a: &[Vec<f32>], b: &[Vec<f32>]) {
        assert_eq!(a.len(), b.len(), "frame count");
        for (i, (fa, fb)) in a.iter().zip(b).enumerate() {
            assert_eq!(fa.len(), fb.len(), "frame {i} length");
            for (j, (x, y)) in fa.iter().zip(fb).enumerate() {
                assert_eq!(x.to_bits(), y.to_bits(), "frame {i} bin {j}: {x} vs {y}");
            }
        }
    }

    #[test]
    fn stft_matches_the_reference_bit_for_bit() {
        let x = noise(44_100, 7);
        for (fs, hop) in [(2048, 512), (8192, 512), (2048, 256), (1024, 1000)] {
            let new = compute_stft(&x, fs, hop).unwrap();
            let old = reference::compute_stft(&x, fs, hop).unwrap();
            assert_frames_bit_equal(&new, &old);
        }
    }

    #[test]
    fn bin_limited_stft_is_the_full_stft_cut_short() {
        let x = noise(30_000, 11);
        let full = compute_stft(&x, 8192, 512).unwrap();
        for n_bins in [1, 650, 4097, 5000] {
            let cut = compute_stft_bins(&x, 8192, 512, n_bins).unwrap();
            let expect: Vec<Vec<f32>> =
                full.iter().map(|f| f[..n_bins.min(f.len())].to_vec()).collect();
            assert_frames_bit_equal(&cut, &expect);
        }
    }
```

- [ ] **Step 3: Run** `cargo test --lib --all-features extractor` and see
  `compute_stft_bins` fail to resolve.
- [ ] **Step 4: Implement.** Replace `compute_stft` with a thin wrapper and add
  `compute_stft_bins`:

```rust
pub fn compute_stft(
    samples: &[f32],
    frame_size: usize,
    hop_size: usize,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    compute_stft_bins(samples, frame_size, hop_size, frame_size / 2 + 1)
}

/// [`compute_stft`], keeping only the first `n_bins` magnitudes of each frame (at most
/// `frame_size / 2 + 1`). The kept values are identical to `compute_stft`'s.
pub fn compute_stft_bins(
    samples: &[f32],
    frame_size: usize,
    hop_size: usize,
    n_bins: usize,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    let n_samples = samples.len();
    if frame_size < 2 || hop_size == 0 {
        return Err(AnalysisError::InvalidInput(format!(
            "STFT needs frame_size >= 2 and hop_size >= 1, got {frame_size} and {hop_size}"
        )));
    }
    if n_samples < frame_size {
        return Ok(vec![]);
    }
    let n_frames = (n_samples - frame_size) / hop_size + 1;
    let n_bins = n_bins.min(frame_size / 2 + 1);

    let window: Vec<f32> = (0..frame_size)
        .map(|i| {
            let x = 2.0 * std::f32::consts::PI * i as f32 / (frame_size - 1) as f32;
            0.5 * (1.0 - x.cos())
        })
        .collect();

    let mut planner = FftPlanner::new();
    let fft = planner.plan_fft_forward(frame_size);
    let mut buf = vec![Complex::new(0.0f32, 0.0); frame_size];
    let mut scratch = vec![Complex::new(0.0f32, 0.0); fft.get_inplace_scratch_len()];

    let mut magnitudes = Vec::with_capacity(n_frames);
    for frame_idx in 0..n_frames {
        let start = frame_idx * hop_size;
        let frame = &samples[start..start + frame_size];
        for ((b, &s), &w) in buf.iter_mut().zip(frame).zip(&window) {
            *b = Complex::new(s * w, 0.0);
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        magnitudes.push(
            buf[..n_bins]
                .iter()
                .map(|x| (x.re * x.re + x.im * x.im).sqrt())
                .collect(),
        );
    }
    Ok(magnitudes)
}
```

  `process_with_scratch` runs the same algorithm as `process` (which allocates its scratch
  internally), so the output is the same; the test proves it.
- [ ] **Step 5: Run** the two tests, then `cargo test --all-features` (goldens included).
- [ ] **Step 6: Commit** `perf: STFT reuses its buffers; bin-limited STFT`.

### Task 2: Row-order time smoothing and a leaner harmonic mask

**Files:** Modify `src/features/chroma/extractor.rs`.

- [ ] **Step 1:** Copy today's `smooth_spectrogram_time` and `harmonic_spectrogram_time_mask`
  into `mod reference` (the mask's reference calls the reference smoothing).
- [ ] **Step 2: Failing tests:**

```rust
    fn random_spec(n_frames: usize, n_bins: usize, seed: u32) -> Vec<Vec<f32>> {
        let flat = noise(n_frames * n_bins, seed);
        flat.chunks(n_bins).map(|c| c.iter().map(|x| x.abs() * 3.0).collect()).collect()
    }

    #[test]
    fn time_smoothing_matches_the_reference_bit_for_bit() {
        for (frames, bins, margin) in [(1, 5, 12), (7, 3, 12), (200, 65, 12), (50, 9, 1), (30, 4, 0)] {
            let s = random_spec(frames, bins, 3);
            assert_frames_bit_equal(
                &smooth_spectrogram_time(&s, margin).unwrap(),
                &reference::smooth_spectrogram_time(&s, margin).unwrap(),
            );
        }
    }

    #[test]
    fn harmonic_mask_matches_the_reference_bit_for_bit() {
        for (frames, bins, margin, p) in [(200, 65, 12, 2.0), (40, 17, 3, 1.5), (5, 4, 12, 1.0)] {
            let s = random_spec(frames, bins, 5);
            assert_frames_bit_equal(
                &harmonic_spectrogram_time_mask(&s, margin, p).unwrap(),
                &reference::harmonic_spectrogram_time_mask(&s, margin, p).unwrap(),
            );
        }
    }
```

  They pass against the unchanged code; that is expected (they guard the rewrite). Run them
  once to see them pass, then make the rewrite and see them still pass.
- [ ] **Step 3: Rewrite `smooth_spectrogram_time`** (validation unchanged). The reference
  computes, per bin, `prefix[t+1] = prefix[t] + x[t][bin]` and
  `out[t][bin] = (prefix[end] - prefix[start]) / denom` with
  `start = t.saturating_sub(margin)`, `end = min(t + margin + 1, n_frames)`. Keep exactly
  those operations, but row by row, holding prefix rows `start..=end` in a ring buffer of
  `2 * margin + 2` rows:

```rust
    let ring_len = 2 * margin + 2;
    let mut ring: Vec<Vec<f32>> = vec![vec![0.0f32; n_bins]; ring_len]; // ring[k % ring_len] = prefix row k
    let mut built = 0usize; // prefix rows 0..=built are in the ring (row 0 is all zeros)
    let mut out = Vec::with_capacity(n_frames);
    for t in 0..n_frames {
        let start = t.saturating_sub(margin);
        let end = (t + margin + 1).min(n_frames);
        while built < end {
            let (prev, next) = (built % ring_len, (built + 1) % ring_len);
            // split borrow of two ring rows
            let (a, b) = if prev < next {
                let (lo, hi) = ring.split_at_mut(next);
                (&lo[prev], &mut hi[0])
            } else {
                let (lo, hi) = ring.split_at_mut(prev);
                (&hi[0], &mut lo[next])
            };
            let x = &magnitude_spec_frames[built];
            for ((dst, &p), &v) in b.iter_mut().zip(a.iter()).zip(x.iter()) {
                *dst = p + v;
            }
            built += 1;
        }
        let denom = (end - start).max(1) as f32;
        let (pe, ps) = (&ring[end % ring_len], &ring[start % ring_len]);
        out.push(pe.iter().zip(ps).map(|(&e, &s)| (e - s) / denom).collect::<Vec<f32>>());
    }
    Ok(out)
```

  Row `start` is still in the ring when needed: rows `start..=end` span at most
  `2 * margin + 2` rows. `margin == 0` keeps today's early return (a copy).
- [ ] **Step 4: Rewrite the mask loop** to build each output row from the input row and
  `h_est` row with iterators (no `vec![vec![0.0; n_bins]; n_frames]` pre-fill), same
  expression per element: `x = v.max(0.0)`, `h = he.max(0.0)`, `r = (x - h).max(0.0)`,
  `m = h.powf(p) / (h.powf(p) + r.powf(p) + eps)`, `x * m`. Reuse `h_est`'s rows in place
  (`for (row_h, row_x) in h_est.iter_mut().zip(...)`) so no second matrix is allocated.
- [ ] **Step 5:** Tests, then `cargo test --all-features`.
- [ ] **Step 6: Commit** `perf: row-order spectrogram time smoothing`.

### Task 3: Key detection computes only the bins it reads

**Files:** Modify `src/features/chroma/extractor.rs`, `src/pipeline/key.rs`.

- [ ] **Step 1: Add the bin counts** in `extractor.rs`, next to the band constants:

```rust
/// How many leading bins of a magnitude frame `frame_to_hpcp` reads: every bin up to the last
/// one at or below the HPCP band's top, plus the next one (the peak test reads `bin + 1`).
pub(crate) fn hpcp_bins_read(sample_rate: u32, fft_size: usize) -> usize {
    let res = sample_rate as f32 / fft_size as f32;
    let fmax = HPCP_FMAX_HZ.min(sample_rate as f32 / 2.0);
    let mut last = 0usize; // last bin with freq <= fmax (same test as frame_to_hpcp)
    while ((last + 1) as f32 * res) <= fmax {
        last += 1;
    }
    last + 2
}

/// How many leading bins `frame_to_chroma` reads: up to the last bin it does not break on.
pub(crate) fn chroma_bins_read(sample_rate: u32, fft_size: usize) -> usize {
    let res = sample_rate as f32 / fft_size as f32;
    let nyq = sample_rate as f32 / 2.0;
    let top = DEFAULT_CHROMA_FMAX_HZ.min(nyq);
    let mut n = 0usize; // bins 0..n are read
    loop {
        let f = n as f32 * res;
        if f > top || f >= nyq {
            break;
        }
        n += 1;
    }
    n + 1
}
```

  Using the same `bin as f32 * freq_resolution` comparisons as the extractors avoids
  rounding disagreements at the band edge. (`+ 1` in `chroma_bins_read` keeps the bin the
  loop breaks on, harmless and safe.)
- [ ] **Step 2: Failing tests** (`extractor.rs` `mod tests`): for `fft_size` in
  {2048, 8192} and `sample_rate` in {22_050, 44_100, 48_000}, on a random frame of
  `fft_size / 2 + 1` bins, `frame_to_hpcp(full)` equals `frame_to_hpcp(&full[..min(n, len)])`
  bit for bit with `n = hpcp_bins_read(..)`, and the same for `frame_to_chroma` with
  `chroma_bins_read` (both soft and hard mapping). Also a frame whose largest peak sits exactly
  at the last bin read.
- [ ] **Step 3: Implement in `pipeline/key.rs`:**
  - `let n_read = if config.key.hpcp { hpcp_bins_read(sr, key_fft_size) } else { chroma_bins_read(sr, key_fft_size) };`
  - With `stft_override`: `compute_stft_bins(trimmed, key_fft_size, key_hop_size, n_read)`.
  - Without it (shared spectrogram): `magnitude_spec_frames.iter().map(|f| f[..n_read.min(f.len())].to_vec()).collect()`
    instead of `to_vec()` of whole frames.
  - Remove the `key_spec_frames.clone()` copies in the branches that only pass the frames on:
    move `key_spec_frames` into `spec_for_key` where no conditioning runs. The fallback on an
    error from the mask or the smoothing stays (it uses `key_spec_frames`, so restructure as
    `match ... { Ok(s) => s, Err(e) => { log::warn!(..); key_spec_frames } }` with the
    conditioning functions taking `&key_spec_frames`).
  - The frame energies returned by the extractors are discarded (`_frame_energies`), so
    computing them on fewer bins changes nothing.
- [ ] **Step 4: Test** `cargo test --all-features` (goldens are the end-to-end check: key,
  key confidence and clarity must not move).
- [ ] **Step 5: Commit** `perf: key detection computes only the bins it reads`.

### Task 4: Multi-resolution reuses the shared spectrogram; band novelty logs only its band

**Files:** Modify `src/features/period/multi_resolution.rs`, `src/pipeline/tempo.rs`,
`src/features/period/novelty.rs`.

- [ ] **Step 1: Failing test** (`multi_resolution.rs` tests): `stft_hops_from_512(samples, fs,
  &compute_stft(samples, fs, 512))` returns `(hop256, hop1024)` bit-equal to
  `compute_stft(samples, fs, 256)` and `compute_stft(samples, fs, 1024)`, for sample counts
  that hit every remainder case: `fs`, `fs + 255`, `fs + 256`, `fs + 511`, `fs + 512`,
  `fs + 1023`, `fs + 1024`, and 10 s of noise; `fs` in {1024, 2048}.
- [ ] **Step 2: Implement:**

```rust
/// Hop-256 and hop-1024 STFTs built from the hop-512 one: hop-1024 frame `i` is hop-512 frame
/// `2i`; hop-256 frame `2i` is hop-512 frame `i`, and only the odd hop-256 frames (starting at
/// `512 i + 256`) are computed. Same values as computing each STFT from scratch.
pub(crate) fn stft_hops_from_512(
    samples: &[f32],
    frame_size: usize,
    hop_512: &[Vec<f32>],
) -> Result<(Vec<Vec<f32>>, Vec<Vec<f32>>), AnalysisError> {
    let hop_1024: Vec<Vec<f32>> = hop_512.iter().step_by(2).cloned().collect();
    let odd = if samples.len() >= 256 {
        compute_stft(&samples[256..], frame_size, 512)?
    } else {
        Vec::new()
    };
    let mut hop_256 = Vec::with_capacity(hop_512.len() + odd.len());
    let mut odd_it = odd.into_iter();
    for even in hop_512 {
        hop_256.push(even.clone());
        if let Some(o) = odd_it.next() {
            hop_256.push(o);
        }
    }
    Ok((hop_256, hop_1024))
}
```

  (Odd frames never outnumber even ones: `(n - 256 - fs) / 512 <= (n - fs) / 512`.)
- [ ] **Step 3:** Split `multi_resolution_tempogram_from_samples`: the body after the three
  `compute_stft` calls moves into a new `pub fn multi_resolution_tempogram_from_spectrogram(
  samples, hop_512: &[Vec<f32>], sample_rate, frame_size, ...same tail args...)`, which calls
  `stft_hops_from_512`. The old function computes `hop_512` with `compute_stft` and calls the
  new one (same results; `features` is `unstable`, so adding a function is allowed).
- [ ] **Step 4: `pipeline/tempo.rs`:** where it calls `multi_resolution_tempogram_from_samples`,
  call `..._from_spectrogram(trimmed_samples, magnitude_spec_frames, ...)` when
  `config.hop_size == 512`, else keep the old call. The shared spectrogram is
  `compute_stft(trimmed, config.frame_size, config.hop_size)` and multi-res uses
  `config.frame_size` and the same `trimmed_samples`, so with hop 512 they are the same frames.
- [ ] **Step 5: `superflux_novelty_band`:** keep a reference copy in a `#[cfg(test)] mod
  reference` in `novelty.rs`; add a test over random spectrograms and bands
  (`[0, n)`, `[0, 1)`, `[3, 9)`, `[n - 2, n + 5)`, `[5, 5)`), `max_filter_bins` in {1, 4},
  bit-equal output. Then compute `ln(1 + max(x, 0))` only for bins `start..end` (the loop
  reads `prev[local_start..local_end]` with `local_start >= start`, `local_end <= end`, and
  `curr[b]` for `b` in `start..end`). Keep two row buffers (`prev`, `curr`) of `end - start`
  values instead of a `Vec<Vec<f32>>` of every frame, swapping them each frame; index with
  `b - start`.
- [ ] **Step 6:** `cargo test --all-features`; goldens unchanged (they include
  `128bpm_4bar_candidates.json`, which records the tempo candidates).
- [ ] **Step 7: Commit** `perf: multi-resolution reuses the shared STFT; band novelty logs its band only`.

### Task 5: No tempo instead of 40 BPM when the audio has none

Today a steady tone (`tests/fixtures/mixed_silence.wav`: 5 s of tone between silences) gets
`bpm = 40.0` (`min_bpm`), with an empty beat grid. `bpm` is documented as "0.0 when no tempo
could be estimated". In the 2.1.0 benchmark runs, 2 of 664 GiantSteps Tempo tracks got exactly
40.0 (`3226171`, reference 160; `4661735`, reference 160), both wrong in both accuracy
measures; no Ballroom, GTZAN or MTG Tempo track got 40.0. Ballroom and GTZAN have 46 tracks
with an empty beat grid **and a real tempo**, so "empty grid means no tempo" is not the rule.

**Root cause (found 2026-12-03):** the tempogram stage (`estimate_bpm_tempogram_impl`)
returns 40.0. After trimming, the tone's conditioned novelty curve is two transients, the tone's
start (frames 0–3) and its end (frames 427–429), 5 s apart, and about 0 in between: no two
events are 0.25–1.5 s apart, so there is no periodicity in the 40–240 BPM range (best
autocorrelation 6e-6, 0.13 % of the curve's energy). Every candidate is scored relative to the
strongest in its own tempogram, so this near-zero tempogram still has a winner: the FFT
tempogram's lowest bin (40.4 BPM, leakage from the slow start/end envelope) scores 1.0, and the
nearest candidate, 40.0, wins with score 0.895. The 1.4.1 guard (`MIN_CANDIDATE_SCORE`) only
catches an all-zero tempogram, and a tempogram error would have fallen back to the legacy
estimator, which finds 90.67 BPM in spurious onsets. The beat stage then finds no grid
(evidence 1.00 < 1.1) and keeps 40.0.

- [ ] **Step 1: Find where 40 comes from.** Add temporary `eprintln!`s (removed before the
  commit) in `pipeline::tempo` and `pipeline::beats`, run `analyze_audio` on
  `mixed_silence.wav` from a scratch test, and trace the tempogram candidates, the legacy
  estimator and the beat stage. Write down in this plan which stage returns `min_bpm` and why
  (a candidate clamped to the range floor, a fallback, an argmax over an all-zero curve).
- [ ] **Step 2: Write the failing test** in `tests/integration_tests.rs`: for
  `mixed_silence.wav`, `analyze_audio(...).bpm == 0.0`, `bpm_confidence == 0.0`, empty
  `beat_grid.beats`, and the key is still detected (`key.is_some()`). Plus the same for
  `analyze_bpm`.
- [ ] **Step 3: Fix at the source found in Step 1** so that an estimate with no evidence is
  reported as no estimate (0.0), not as the floor of the range. Constraints:
  - The rule must use evidence from the audio, not `bpm == min_bpm` alone (a real 40 BPM
    estimate must still be possible).
  - Keep the existing contract: `bpm == 0.0` → `log::warn!("Could not estimate BPM ...")`,
    `bpm_confidence` 0, no beat grid. Add a confidence warning string if one does not exist
    for this case.
- [ ] **Step 4: Regenerate** the `mixed_silence` goldens on Windows
  (`STRATUM_UPDATE_GOLDEN=1 cargo test --test golden`), check with `git diff` that only
  `mixed_silence.wav.json` changed and only in the tempo fields, and say so in the commit
  message. The Linux golden is regenerated in WSL in Task 7.
- [ ] **Step 5: Commit** `fix: report no tempo (0 BPM) instead of 40 BPM when there is none`.

### Task 6: Re-profile and two more tempo speed-ups

Profile after Tasks 1-4 (same 60 tracks, Linux, one thread): median analysis 692 ms (was
1,788); tempo 271 ms (58 %), key 260 ms. `perf`: `superflux_novelty` 20.5 % of samples,
multi-resolution 27.5 %, `superflux_novelty_band` 7.2 %. Two exact speed-ups and one small
fix follow.

- [ ] **A. Multi-resolution reuses the base hop-512 tempogram** (exact). The hop-512 pass in
  multi-resolution repeats the base tempogram on the same spectrogram. The pipeline passes
  the base result when every input matches exactly (hop 512, same band config, same
  min/max/resolution, base candidate count at least `multi_res_top_k`, cut to it);
  otherwise it computes as before. Test: outputs with and without the precomputed result
  are bit-equal. Goldens unchanged.
- [ ] **B. SuperFlux max filter in linear time** (exact). The per-bin max over `2k+1`
  previous bins becomes one sliding-window max per frame. Max does no rounding, so the
  floats are identical (no NaN is involved: all values are `ln(1+max(x,0))`). Reference
  copies in `#[cfg(test)] mod reference`; bit-equality tests. Goldens unchanged.
- [ ] **C. No BPM flags on a result with no tempo** (behaviour). With bpm 0.0 the result got
  `MultimodalBpm` from the low BPM confidence; a flag about the ambiguity of a tempo that
  does not exist is noise. Only the Windows `mixed_silence.wav.json` golden changes.

### Task 7: Benchmark

As in phase 7 (scripts in `scratchpad/p7/`, adapted): WSL worktrees `t8-new` (this branch) and
`t8-old` (`6fbdae5`, 2.1.0), release builds with `--features decode`, run one after the other
with `--jobs 1`.

- [ ] **Step 1:** Linux goldens: `cargo test --test golden` in `t8-new`; regenerate only
  `mixed_silence` (as in Task 5 Step 4) and copy the file into `tests/golden/linux/` on the
  branch.
- [ ] **Step 2:** GiantSteps Key and Tempo, Ballroom and GTZAN, MTG Key and MTG Tempo, new and
  old. Compare per track: every key, key confidence, tempo estimate, tempo confidence, beat
  and downbeat time must be identical, except tracks where the old tempo was 40.0 (expect 2
  GiantSteps Tempo tracks). Summary figures must not change except through those tracks.
- [ ] **Step 3:** Speed: median analysis time per track, new and old, same machine and session.
  Report per set and overall, and the decode time separately.
- [ ] **Step 4:** Record the results in this plan.

### Task 8: Docs and review

- [ ] README "Accuracy and speed": new speed row and the text around it (version, commit,
  date, old figure for comparison). Keep every accuracy figure unless Task 7 moved one.
- [ ] CHANGELOG `[Unreleased]`: "Changed" (speed, with the measured figures) and "Fixed"
  (no tempo instead of 40 BPM).
- [ ] ROADMAP and the v2 roadmap: phase 8 status.
- [x] Codex review of the branch diff; fix confirmed findings with tests; record the review in
  this plan.
- [ ] PR to `main`.

## Results (Task 7, 2026-12-03)

Linux (WSL Ubuntu 24.04), Ryzen 7 7800X3D, rustc 1.100.1, release builds with
`--features decode`. New: `b8429d6` (this branch after Task 6). Old: `6fbdae5` (2.1.0). Official
sets at `--jobs 1`, new then old, back to back; MTG sets at `--jobs 8`. Scratch:
`scratchpad/p8/bench/`, compared with `scratchpad/p8/compare.py`.

**Results: identical.** Per track, every field, new against old:

| Set | Tracks | Rows that differ | Summary differences |
|---|---|---|---|
| GiantSteps Key | 604 | 0 | 0 |
| GiantSteps Tempo | 664 | 0 | 0 |
| Ballroom | 698 | 0 | 0 |
| GTZAN | 999 | 0 | 0 |
| MTG Key | 1,159 | 0 | 0 |
| MTG Tempo | 1,159 | 0 | 0 |

The two GiantSteps Tempo tracks at 40.0 BPM (`3226171`, `4661735`) keep 40.0: their onset
curves do repeat (at the wrong tempo), so the no-tempo check (Task 5) does not fire. It fired on
no benchmark track. Goldens: only `mixed_silence.wav.json` changed, on Windows (Task 5, Task 6
change C) and on Linux (regenerated at `b8429d6`; the other Linux goldens pass unchanged).

**Speed** (median analysis time per track, decode excluded):

| Set | 2.1.0 | Phase 8 | |
|---|---|---|---|
| GiantSteps (1,268 two-minute MP3s, `analyze_key` + `analyze_bpm` runs) | 1,231 ms | **357 ms** | 3.4× |
| Ballroom (698 × 30 s, 44.1 kHz, `analyze_bpm`) | 365 ms | **204 ms** | 1.8× |
| GTZAN (999 × 30 s, 22.05 kHz, `analyze_bpm`) | 63 ms | **51 ms** | 1.2× |
| GiantSteps wall time, all tracks (decode included) | 1,518 s | 763 s | 2.0× |

The 60-track stage profile (`analyze_audio` with timers, so key and tempo in one call) went
from 1,788 ms to 688 ms median: key detection 1,295 → 259 ms, tempo 328 → 247 ms.

## Review (Codex, 2026-12-03)

Codex reviewed the branch at `06b6155` (read-only) and found four problems, all confirmed with
a failing test first. Each fix keeps results the same whenever a tempo is found; goldens
unchanged.

| # | Sev. | File | What | Fix | Commit |
|---|---|---|---|---|---|
| 1 | P2 | `src/features/period/tempogram.rs` (`periodicity`) | The no-tempo check used only the BPM grid's lags: with `bpm_resolution` 100 (lags 129, 36, 21) a pulse every 50 frames scored 0.0 and was "no tempo". | Autocorrelation at every whole-frame lag between the lags of `max_bpm` and `min_bpm`, converted as the autocorrelation tempogram converts them. Repro: 0.0 → 1.0. | `9f102ed` |
| 2 | P2 | `src/features/period/tempogram.rs` (`periodicity`) | One loud transient dominated the whole curve's mean square: a 0.01 pulse every 43 frames plus one 1.0 scored 0.0106 (end to end 0.0083), "no rhythm". | Best over half-overlapping windows (four beats at `min_bpm`, or the whole curve), each against its own mean square. Repro: 0.0106 → 1.0 (end to end 0.0083 → 1.0). `mixed_silence` 0.00128; fixtures 0.98–1.01; lowest test input with onsets 0.64. Threshold stays 0.02. | `63b6ca1` |
| 3 | P2 | `src/features/chroma/extractor.rs` (`smooth_spectrogram_time`) | The prefix-row ring held `2 * margin + 2` rows: overflow at `usize::MAX / 2`, 2,000,002 rows for margin 1,000,000. | Margin clamped to the frame count (the same window), ring capped at `n_frames + 1` rows, saturating arithmetic. Bit-for-bit the reference. | `6bb4751` |
| 4 | P2 | `src/features/period/novelty.rs` (`max_filter_row`) | `2 * k + 1` overflowed for radius `1 << 63` (debug panic; release `[1.0]` instead of `[0.0]`). | Radius clamped to `row.len() - 1` (a wider window is the whole row). Reference comparisons for the full, band and mel versions now include `1 << 63` and `usize::MAX`. | this commit |

Not changed, noted while measuring: a pure sine with no silence around it (5 s, 30 s, 120 s,
synthesized in a scratch test) still gets a tempo (60–120 BPM), the same with the whole-curve
check (after fix 1) and the windowed one, because its conditioned novelty curve is not flat.
`mixed_silence.wav` has no tempo because its curve is only the tone's start and end.

**After the review fixes** (`89a5a3e`, Linux, `--jobs 8`, results only; scratch
`scratchpad/p8/bench2/`): every set compared per track, every field, with the 2.1.0 runs above.
GiantSteps Key 604, GiantSteps Tempo 664, Ballroom 698, GTZAN 999, MTG Key 1,159, MTG Tempo
1,159: 0 rows and 0 summary figures differ. The no-tempo check fires on no benchmark track.
Linux goldens pass unchanged at `89a5a3e`. The speed figures above (measured at `b8429d6`)
stand: the review fixes touch only the gate (a few million multiply-adds per track) and edge
cases.

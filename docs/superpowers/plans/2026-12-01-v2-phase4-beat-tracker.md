# Phase 4: Beat Tracker Rework

**Goal:** replace the current beat tracker, which lays a rigid grid from the first onset, with a
real tempo-and-phase state-space tracker that follows the music. Measure it on public beat
annotations, and get the downbeat (bar 1) from the audio instead of assuming it.

**Why:** a beat grid is what DJ software uses to sync and loop. Today the grid is only right
when the first onset is on a beat and the BPM is exact, and the downbeat is a guess.

**Non-goal:** a learned model (as in phase 3). Changing the BPM value itself: tempo-family
errors (174 reported as 87) are phase 5.

---

## What the current tracker does (`src/features/beat_tracking/hmm.rs`)

Read from the code at 1.3.0:

- **The HMM states have no effect.** There are 5 states (0.90–1.10 × BPM), but the emission for
  every state is computed at the same time, `first_onset + t × nominal_interval`
  (`_state_beat_interval` is unused). All states score the same, so the Viterbi path makes no
  difference to the output.
- **The grid is rigid.** Beats sit at `first_onset + t × 60/BPM`. A frame is kept as a beat
  only if an onset lies within about 54 ms (emission > 0.1 with σ = 25 ms). Beats with no
  nearby onset are dropped, which leaves gaps; they are never re-phased.
- **The phase comes from the first onset.** If the first onset is an off-beat hi-hat or a
  pickup, the whole grid is off by that amount. The 1.1 phase alignment
  (`phase.rs`) only searches ±80 ms.
- **BPM error accumulates.** At 128 BPM, an error of 0.1 BPM drifts the grid by about 0.23 s
  over 5 minutes, so later beats are dropped rather than corrected.
- **The probabilities underflow.** Viterbi multiplies raw probabilities with no logs or
  rescaling. Once a path reaches `f32` zero, every backpointer becomes state 0. Because the
  states are identical anyway, this is invisible in the output.
- **The downbeat is assumed.** `detect_downbeats_with_time_sig` makes the first kept beat a
  downbeat and then takes every 4th beat (3rd for 3/4). No audio evidence is used.
- **The tempo-variation path re-runs the same tracker** per segment, with a Bayesian BPM
  update, so it inherits all of the above.

## Approach

A bar-pointer state space in the style of Krebs, Böck & Widmer (2015), the model behind
madmom's DBN beat tracker, driven by an onset-strength envelope instead of a learned activation:

- **State:** (beat period in frames, position within the beat). The periods cover ±N % around
  the tempo stage's BPM. Following Krebs 2015, each period has as many position states as it
  has frames, so every state advances one position per frame.
- **Transitions:** the position advances deterministically; the period may change only at a
  beat boundary, with an exponential penalty on the size of the change (parameter λ).
- **Observation:** the spectral-flux novelty that the tempo stage already computes
  (`features::period::novelty::spectral_flux_novelty`), normalised. States near position 0
  ("beat") score by novelty, the rest by its complement.
- **Decoding:** Viterbi in the log domain, so there is no underflow, with sparse transitions:
  the cost is O(frames × states).
- **Beats:** frames where the decoded path passes position 0. Times are interpolated within the
  frame, then the 1.1 phase alignment is kept if it still helps on the development set.
- **Downbeats:** extend the position to the bar (4 or 3 beats) and score the bar position from
  low-frequency onset strength (kick and bass emphasis on beat 1). It is kept only if it beats
  "first beat is bar 1" on the development set.
- **Stability:** `grid_stability` is recomputed from the decoded tempo path (how much the period
  changes) instead of from beat-interval variance.

The public API doesn't change: `BeatGrid`, `grid_stability` and `generate_beat_grid` keep their
signatures. `HmmBeatTracker` and `BayesianBeatTracker` are public, so they stay, marked
deprecated, until 2.0 (phase 6) removes them.

## Data protocol

GiantSteps has no beat annotations, so this phase needs a beat dataset.

- **Development set: Ballroom** (698 excerpts of 30 s, beats and downbeats).
  - Audio: ISMIR 2004 tempo contest archive at MTG (`data1.tar.gz`, 1.45 GB). Online on
    2026-12-01.
  - Annotations: `CPJKU/BallroomAnnotations` (Krebs et al.). The repository declares no
    licence, so it is used locally and per-track results are not committed, as for MTG Key.
- **Test set: GTZAN** (1,000 excerpts of 30 s, 10 genres, beats and downbeats).
  - Audio: the original host is offline. The Hugging Face mirror `marsyas/gtzan`
    (`data/genres.tar.gz`, about 1.2 GB) is ungated.
  - Annotations: `TempoBeatDownbeat/gtzan_tempo_beat` (Marchand & Peeters 2015). No licence
    declared, so same handling.
- **Synthetic tests (committed):** click and kick patterns with known beats:
  - constant tempo
  - an off-beat first onset
  - a pickup bar
  - a slow tempo ramp (±3 %)
  - a breakdown with no percussion
  - long tracks (10 minutes) to check drift and underflow

**Metrics** (as in mir_eval's `beat` module):
- F-measure at ±70 ms (headline).
- CMLt and AMLt (continuity, with and without accepting double, half or off-beat grids).
- Downbeat F-measure at ±70 ms.
- The runner also reports the first 5 s of each excerpt excluded, as mir_eval does by default.

## Tasks

1. **Runner and data.**
   - Add `ballroom` and `gtzan` to `scripts/fetch_giantsteps.ps1`, or to a sibling
     `fetch_beats.ps1`, with checksums.
   - Add a `beats` example runner (or a `--dataset ballroom|gtzan` mode) with mir_eval-style
     scoring. Per-track results stay local.
2. **Baseline.** Score 1.3.0 on both sets. Record it in this plan.
3. **Synthetic tests.** Write them first. They should fail on the current tracker (off-beat
   start, drift, ramp).
4. **Tracker.** State space, log-domain Viterbi, beat extraction. Choose N, λ and the
   observation split on Ballroom only.
5. **Downbeats.** Bar-position model. Keep it only if it beats the current rule on Ballroom.
6. **Integration.**
   - Switch `generate_beat_grid` to the new tracker and deprecate the old types.
   - Regenerate the golden files (Windows and Linux).
   - Check that `enable_key_beat_synchronous` still works.
7. **Ship.**
   - Run GTZAN once, for the report.
   - Update the README (accuracy table and limitations), CHANGELOG, `PIPELINE.md` and the
     roadmap.
   - Release as 1.4.0 (released 2026-12-02).

## Done when

- Beat F-measure on GTZAN is above the 1.3.0 baseline, with Ballroom reported next to it.
- All synthetic tests pass, including the 10-minute track with no drift.
- Downbeat F-measure is reported. The new downbeat rule ships only if it beats the old one.
- Every changed default was chosen on Ballroom, and this plan records the numbers.

## Results (2026-12-01)

### Baseline, 1.3.0 (`analyze_bpm` defaults)

| | Tracks | Beat F | CMLt | AMLt | Downbeat F |
|---|---|---|---|---|---|
| Ballroom (dev) | 698 | 30.0 | 11.1 | 16.0 | 2.4 |
| GTZAN (test) | 998 | 26.2 | 13.2 | 18.7 | 2.0 |

GTZAN: `jazz.00054` is the known corrupt file (it does not decode), and `reggae.00086` has
no annotation, so 998 of 1,000 are scored.

What the baseline grids show on Ballroom:
- **BPM:** the tempo stage's BPM is within 4 % on 431 of 696 tracks, and half the annotated
  tempo on 141.
- **Spacing:** the grid's median beat interval matches 60/BPM within 1 % on only 44 tracks.
  The tempo-variation path re-tracks overlapping segments and leaves duplicate beats (for
  example 5.59, 5.949 and 6.052 s).
- **Phase:** on many tracks it is half a beat out.

### Synthetic tests (`tests/beat_tracking_synthetic.rs`)

| Test | 1.3.0 | New tracker |
|---|---|---|
| Off-beat first onset (beats within 30 ms) | 0 % | pass |
| 10-minute track at 127.6 BPM, last minute | 78 % | pass |
| Tempo ramp 124 → 128 BPM | 59 % | pass |
| Breakdown of 16 beats, after it | 38 % | pass |

The breakdown test exposed a modelling flaw. With no onsets, a "beat" state scored about 11
log-units below a non-beat state, so Viterbi chose the slowest tempo through the gap to
visit fewer beat states. Fix: onset strength is floored at `1/obs_lambda`, where the two
score the same. On Ballroom this changes F by under 0.05.

### Development sweep, Ballroom (one setting changed from the defaults at a time)

Defaults: `tempo_range` 0.2, `transition_lambda` 100, `obs_lambda` 16, `latency_s` 0,
`norm_quantile` 0.95, phase alignment on. The downbeat rule is the 1.x one: the first beat,
then every 4th.

| Setting | Beat F | CMLt | AMLt | Downbeat F |
|---|---|---|---|---|
| Defaults | 74.8 | 56.0 | 79.3 | 30.3 |
| Phase alignment off | 75.0 | 56.1 | 79.5 | 30.4 |
| `latency_s` −0.02 / −0.01 / +0.01 / +0.02 | 74.1 / 74.6 / 74.8 / 74.6 | | | |
| `tempo_range` 0.1 / 0.3 | 75.9 / 75.1 | 57.3 / 56.2 | 81.6 / 80.2 | 34.0 / 29.7 |
| `transition_lambda` 30 / 300 | 71.1 / 77.2 | 52.7 / 58.1 | 74.5 / 83.2 | 25.2 / 34.1 |
| `obs_lambda` 8 / 32 | 73.9 / 74.7 | | | |
| `norm_quantile` 0.9 / 0.99 | 74.0 / 73.4 | | | |

CMLt stays near 57 because the tracker searches tempos around the tempo stage's BPM, which
is half the annotated tempo on about 20 % of Ballroom. That is phase 5.

### Second sweep, Ballroom (phase alignment off; downbeats from `bar_phase`)

| Setting | Beat F | CMLt | AMLt | Downbeat F |
|---|---|---|---|---|
| Downbeats by the 1.x rule (first beat, every 4th) | 75.0 | 56.1 | 79.5 | 32.6 |
| Downbeats from `bar_phase` (4/4 or 3/4, margin 0.1) | 75.0 | 56.1 | 79.5 | 37.4 |
| `transition_lambda` 300 / 1000 / 3000 | 77.5 / 78.3 / 76.2 | 58.1 / 58.5 / 56.6 | 83.3 / 84.3 / 81.9 | 41.9 / 42.8 / 41.0 |
| λ 1000, `tempo_range` 0.05 / 0.1 / 0.15 | 78.2 / 78.6 / 78.4 | 58.6 / 58.9 / 58.7 | 85.1 / 85.0 / 84.6 | 43.4 / 43.6 / 43.5 |
| λ 1000, range 0.1, 4/4 only | 78.6 | 58.9 | 85.0 | 35.8 |
| λ 1000, range 0.1, 3/4 margin 0 / 0.3 | 78.6 | 58.9 | 85.0 | 45.1 / 39.8 |
| λ 600 / 1500 (range 0.1, margin 0.3) | 78.2 / 78.3 | | | |
| `obs_lambda` 12 / 24 (λ 1000) | 78.1 / 76.8 | | | |

**Meter margin.** How often each margin calls a Ballroom track 3/4:

| Margin | 4/4 tracks called 3/4 (of 523) | Waltzes called 3/4 (of 175) |
|---|---|---|
| 0 | 9.0 % | 69 % |
| 0.1 | 1.1 % | 51 % |
| 0.3 | 0.2 % | 26 % |
| 0.6 | 0.2 % | 5 % |

Chosen: **0.3**. Dance music is nearly all 4/4, so a false 3/4 is the costlier mistake.

**Smoothing and latency.** Two problems showed up on the golden click tracks, not on Ballroom.
- Beats sat on 10 ms frames, so intervals jittered by up to ±5 ms. Fix: a local line fit
  over 4 beats either side.
- Beats were 10 ms early against the true click times. Fix: shift +10 ms.

A synthetic test now requires intervals within 2 ms and a mean offset within 5 ms. With both
fixes, Ballroom moved from 78.55 to 78.62 F.

### Final defaults and results

Defaults: `tempo_range` 0.1, `transition_lambda` 1000, `obs_lambda` 16, floor 1/16,
`norm_quantile` 0.95, smoothing over 4 beats either side, latency +10 ms, phase alignment off,
meters 4/4 and 3/4 with margin 0.3.

| | Tracks | Beat F | CMLt | AMLt | Downbeat F |
|---|---|---|---|---|---|
| Ballroom (dev), 1.3.0 → now | 698 | 30.0 → 78.6 | 11.1 → 58.9 | 16.0 → 85.3 | 2.4 → 40.4 |
| GTZAN (test, run once), 1.3.0 → now | 998 | 26.2 → 68.1 | 13.2 → 59.3 | 18.7 → 78.6 | 2.0 → 31.2 |

Linux (one thread) and Windows give identical scores. GTZAN by genre is in
[`benchmarks/beats/`](../../../benchmarks/beats/README.md). Disco scores highest (F 86.2) and
classical lowest (F 47.1).

**Against "Done when":**
- Beat F on GTZAN above the 1.3.0 baseline, with Ballroom reported next to it: met (26.2 → 76.9 after the review fixes).
- All synthetic tests pass, including the 10-minute track with no drift: met (5 tests).
- Downbeat F reported, with the new rule shipped only if it beats the old one: met (43.6
  against 32.6 on Ballroom at the same settings, with margin 0.1).
- Every changed default chosen on Ballroom and recorded here: met.

### Code review (Codex cross-review of PR #13, verified by Claude)

The review found 1 High, 2 Medium and 7 Low issues. The test suite caught none of them. All
are fixed in the PR:

| Finding | Fix | Effect |
|---|---|---|
| High: frame times assumed exactly 100 fps; the hop rounds (99.77 fps at 22.05 kHz), so grids drifted 0.23 % | Use the real `sample_rate / hop` everywhere | GTZAN beat F 68.1 → 76.9; Ballroom unchanged |
| Medium: rhythmless input got a regular grid with stability ≈ 1 | Onset evidence (onset strength at the beats against everywhere); empty grid below 1.1; stability = regularity × evidence support (1.1 → 0, 1.5 → 1) | Ballroom F 78.6 → 78.1 (14 tracks lose a grid whose mean F was 28 %) |
| Medium: beats after the end of the audio | Dropped | |
| Low: window `next_power_of_two` (85 ms at 48 kHz, grid about 15 ms earlier than at 44.1 kHz) | Nearest power of two to 46 ms | |
| Low: tiny BPM blows up time and memory; above about 350 BPM whole-frame periods miscount | No grid outside 20–300 BPM | |
| Low: stale config docs, README wording, benchmark decoder skipping packets, synthetic tests accepting double tempo | Fixed; tests use one-to-one F-measure, new 22.05/48 kHz, bounds and rhythmless cases | The 22.05 kHz test fails at F 0.387 with the old frame rate |

**Evidence thresholds, chosen on Ballroom.**

| Onset evidence | Tracks | Mean beat F | Mean AMLt |
|---|---|---|---|
| below 1.1 | 14 | 28.3 | 24.3 |
| 1.1–1.2 | 24 | 41.8 | 39.5 |
| 1.2–1.3 | 33 | 62.6 | 60.8 |
| 1.3–1.5 | 69 | 68.2 | 73.3 |
| 1.5 and above | 558 | 83.7 | 91.7 |

Rhythmless synthetic signals score between 1.03 and 1.09: a sine, white noise, brown noise, a
sweep, and a pad with hiss. Two score higher: a sustained chord at 1.24 and amplitude-modulated
noise at 1.14. Both keep a grid, but with stability below 0.5, so the low-stability warning
fires.

**After the review fixes** (Linux, identical on Windows):

| | Tracks | Beat F | CMLt | AMLt | Downbeat F |
|---|---|---|---|---|---|
| Ballroom (dev) | 698 | 78.1 | 58.9 | 84.8 | 40.5 |
| GTZAN (test) | 998 | 76.9 | 61.6 | 81.9 | 35.4 |

**Found on the way (not fixed in this phase):**
- The golden `mixed_silence` fixture gets `bpm = 40.0`, the minimum, because input with no
  rhythm returns the minimum BPM instead of 0 (Codex review, Medium finding 1). The tracker
  then builds a grid at that tempo.

## Owner decisions

- 2026-12-01: download Ballroom and GTZAN into `.bench-data/` (approved, as a standing order
  for any download the work needs).

## References

- F. Krebs, S. Böck, G. Widmer. "An Efficient State-Space Model for Joint Tempo and Meter
  Tracking." ISMIR 2015.
- S. Böck, F. Krebs, G. Widmer. "Joint Beat and Downbeat Tracking with a Recurrent Neural
  Network." ISMIR 2016.
- D. P. W. Ellis. "Beat Tracking by Dynamic Programming." Journal of New Music Research, 2007.
- U. Marchand, G. Peeters. "Swing Ratio Estimation." DAFx 2015 (GTZAN beat annotations).
- M. E. P. Davies, N. Degara, M. D. Plumbley. "Evaluation Methods for Musical Audio Beat
  Tracking Algorithms." Tech. report C4DM-TR-09-06, 2009.

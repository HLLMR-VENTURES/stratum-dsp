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
   - Release as 1.4.0.

## Done when

- Beat F-measure on GTZAN is above the 1.3.0 baseline, with Ballroom reported next to it.
- All synthetic tests pass, including the 10-minute track with no drift.
- Downbeat F-measure is reported. The new downbeat rule ships only if it beats the old one.
- Every changed default was chosen on Ballroom, and this plan records the numbers.

## Owner decision needed

- Download Ballroom (1.45 GB, MTG) and GTZAN (about 1.2 GB, Hugging Face mirror) into the
  git-ignored `.bench-data/`.

## References

- F. Krebs, S. Böck, G. Widmer. "An Efficient State-Space Model for Joint Tempo and Meter
  Tracking." ISMIR 2015.
- S. Böck, F. Krebs, G. Widmer. "Joint Beat and Downbeat Tracking with a Recurrent Neural
  Network." ISMIR 2016.
- D. P. W. Ellis. "Beat Tracking by Dynamic Programming." Journal of New Music Research, 2007.
- U. Marchand, G. Peeters. "Swing Ratio Estimation." DAFx 2015 (GTZAN beat annotations).
- M. E. P. Davies, N. Degara, M. D. Plumbley. "Evaluation Methods for Musical Audio Beat
  Tracking Algorithms." Tech. report C4DM-TR-09-06, 2009.

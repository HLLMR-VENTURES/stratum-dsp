# Phase 5: Tempo Octave Errors

**Goal:** stop reporting fast music at half speed (drum & bass at 174 BPM reported as 87),
without trading those errors for new ones elsewhere.

**Why:** a DJ library sorts and matches by BPM. A 174 BPM track listed at 87 sits next to the
hip-hop, and its beat grid has half the beats.

**Success criterion (from the v2 roadmap):** GiantSteps Tempo shows whether a fix helps
overall or just moves errors around. So the rule is chosen without looking at GiantSteps
Tempo, and then run on it once.

**Non-goals:** a learned model; the other tempo errors (a tempo 2/3 or 3/4 of the true one);
changing the tempogram itself.

---

## Where the errors come from

At 1.4.1, on GiantSteps Tempo (v2 annotations, 661 tracks), Accuracy1 is 60.2 %. Of the 263
misses, 150 are half the true tempo and 18 double.

Every beat at 87 BPM is also a beat at 174, so the onsets fit both tempos. The tempogram
scores the candidate family (T, T/2, 2T, …) and a soft prior favours 60–180 BPM, so the slower
of two good fits often wins. The existing fold (`tempogram.rs`) only handles the other
direction: it halves a candidate above 180 BPM unless the evidence is clearly for it.
Refinement and the beat tracker keep whatever tempo family they are given.

Deciding between 87 and 174 needs evidence about how the rhythm is built. In drum & bass the
snare and hi-hats repeat every half beat of 87; in slow hip-hop they repeat every beat.

## Data protocol

- **Development set: MTG Tempo.** Schreiber & Müller (2018) tapped a tempo for 1,159 tracks of
  GiantSteps MTG Key, the same tracks phase 3 used for key. The annotations are in the
  `tempoeval/tempo_eval` repository (ISC licence) at commit `57e3eb2`; its README says they
  were meant for training and have not been verified. Two tracks have tempo 0 and are left
  out, so 1,157 count. The audio is MTG Key's. `scripts/fetch_giantsteps.ps1 -Datasets mtg-tempo`
  fetches the annotation file and checks its SHA-256; the runner reads it with
  `--dataset mtg-tempo`.
- **Secondary checks: Ballroom and GTZAN tempo.** Neither is dance music like GiantSteps, so
  they catch a rule that only works for EDM. Ballroom's tempo is 60 / the median interval of
  its beat annotations; GTZAN has tempo annotations of its own. The beat-tracking benchmark
  (`benchmarks/beats/`) runs the whole pipeline on both, so it also shows what a changed tempo
  does to the beat grid.
- **Test set: GiantSteps Tempo,** run once after the rule was fixed.

**Disclosure.** GTZAN is the beat tracker's test set (phase 4). Here its tempo accuracy was
looked at while choosing between candidate rules: it is the main reason halving was rejected
(below). The beat numbers on GTZAN after this phase are therefore not a clean held-out
measurement. GiantSteps Tempo was not looked at until the rule was final.

## Baseline, 1.4.1 (`analyze_bpm` defaults)

| Set | Tracks | Accuracy1 | Correct | Half | Double | Other |
|---|---|---|---|---|---|---|
| MTG Tempo (development) | 1,157 | 79.1 % | 915 | 74 | 81 | 87 |
| GiantSteps Tempo v2 (test) | 661 | 60.2 % | 398 | 150 | 18 | 95 |

On MTG Tempo, drum & bass is right 12.1 % of the time (58 tracks), and 46 of the 74
half-tempo errors are drum & bass. The double-tempo errors are mostly dubstep (29), hip-hop
(25) and chill-out (21) tracks tapped at 70–90 BPM.

## Features

`onset_strength` (the beat tracker's SuperFlux onset envelope, about 100 frames per second)
now also returns one envelope per band group: below 150 Hz, 150–500 Hz, 500–2500 Hz and from
2500 Hz. They come from the same STFT, so they cost little. Beat results are unchanged.

For each envelope and each multiple of the beat (½, 1, 2 and 4 beats) the feature is a
periodicity: remove a 1 s moving average, half-wave rectify, scale to unit RMS, then take the
autocorrelation at that lag (fractional, interpolated), the best within ±2 % of it. An ignored
test, `features::period::octave::dump::dump_octave_features`, writes these 20 features per
track for a list of files, so the analysis below runs on the library's own numbers.

## Exploration (development sets only)

1. **A hand-made backbeat score** (periodicity at two beats minus one beat, per band, pick the
   octave where it is largest) picked a wrong octave for most tracks that were already right.
   Dropped.
2. **Logistic regression on all features,** three classes (keep, double, halve),
   cross-validated on the MTG Tempo tracks whose estimate was right, half or double: 92.0 %
   right against 85.5 % for keeping every estimate. So the features carry the information; the
   rest of the work was finding a rule simple and safe enough to ship.
3. **Two separate decisions** (from here on, two-feature logistic rules): double estimates below a lower limit, halve those above an upper
   limit. Cross-validated on MTG Tempo with two features each, Accuracy1 went from 79.1 % to
   about 85 % for most limit pairs (85.1 % at 95/125).
4. **Halving was rejected.** A halving rule fitted on MTG Tempo, applied unchanged together
   with the doubling rule of the time:

   | Halve when the score exceeds | MTG Tempo | Ballroom | GTZAN |
   |---|---|---|---|
   | 0.5 (as fitted) | 85.4 % (42 halved) | 62.9 % (103 halved) | 61.2 % (202 halved) |
   | 0.7 | 83.8 % | 62.5 % | 62.8 % |
   | never | 83.3 % | 63.2 % | 63.4 % |

   Halving gains about 2 points on the development set and loses about 2 on GTZAN; on
   Ballroom the combined rule broke 45 tracks for 52 fixed. The tracks it halves are mostly hip-hop and
   dubstep, where people disagree: MTG Tempo's annotators tapped dubstep at 70 (27 tracks) and
   at 140 (19). Keeping the faster reading is the cheaper mistake for a DJ, so the rule only
   doubles.
5. **Doubling limit.** Below 90 BPM was best on both development sets; 85, 95 and 100 were
   lower on both.
6. **Which features.** Two-feature rules (periodicity over two beats in the full envelope, plus
   the 500–2500 Hz group at half a beat) scored about 83–84 % on MTG Tempo. Fitted without
   class weights they learn the set's genre mix (most slow estimates there are drum & bass) and
   double almost every steady slow beat: on Ballroom, waltzes right went from 56 to 36 of 110.
   A guard on the low band's periodicity (tried at 1.0, 1.1 and 1.2) only traded waltz losses
   against jive gains. With the two classes weighted equally the waltz loss shrank, but a
   synthetic boom-bap loop at 85 BPM sat on the decision boundary.
7. **Final feature:** the 500–2500 Hz group's periodicity at half a beat alone, with balanced
   class weights. Fitted on the 92 MTG Tempo tracks below 90 BPM whose estimate was right (25)
   or half (67): weight 2.54, bias −1.07, so the threshold is 0.42. MTG Tempo 83.1 %,
   Ballroom 64.2 %, GTZAN 63.8 %. It separates the synthetic patterns clearly: sparse
   hip-hop 0.29, drum & bass 0.72.
8. **No-rhythm gate.** A steady tone (`mixed_silence` golden) was doubled from 40 to 80: in a
   near-empty band the periodicity is noise. The octave choice now runs only when the beat
   tracker found a rhythm (onset evidence at least 1.1, the tracker's own threshold), and a
   doubled tempo is tracked again and kept only if its beats also land on onsets. The
   development results did not change.

## Final rule (`src/features/period/octave.rs`, called from `pipeline::beats::track_beats`)

If the tempo stage's BPM is below 90, double it is within `max_bpm`, the track has a rhythm,
and the 500–2500 Hz onsets repeat every half beat with periodicity above 0.42: report double
the BPM and track the beat grid at that tempo. Otherwise keep the BPM. The result is the same
in `analyze_audio` and `analyze_bpm`. Analysis time is unchanged (the envelopes come from the
beat tracker's STFT).

## Results (2026-12-02)

Accuracy1 is within ±4 % of the annotation.

| Set | Tracks | 1.4.1 | Phase 5 | Fixed | Broken |
|---|---|---|---|---|---|
| MTG Tempo (development) | 1,157 | 79.1 % | **83.1 %** | 52 | 5 |
| Ballroom tempo (secondary) | 698 | 61.9 % | **64.2 %** | 19 | 3 |
| GTZAN tempo (secondary) | 998 | 63.6 % | **63.8 %** | 10 | 8 |
| **GiantSteps Tempo v2 (test)** | 661 | 60.2 % | **71.9 %** | 94 | 17 |
| GiantSteps Tempo v1 (test) | 664 | 53.5 % | 63.4 % | 87 | 21 |

On GiantSteps Tempo v2, half-tempo errors fell from 150 to 58 and double-tempo errors rose
from 18 to 35, so the fix helps overall: 94 tracks fixed for 17 broken. Accuracy2 is
unchanged in meaning (it forgives the octave) and moved from 85.6 % to 85.9 %.

**MTG Tempo by genre** (the genres that changed most):

| Genre | Tracks | 1.4.1 | Phase 5 |
|---|---|---|---|
| Drum & Bass | 58 | 12.1 % | 69.0 % |
| Breaks | 84 | 77.4 % | 83.3 % |
| Hip-Hop | 83 | 55.4 % | 61.4 % (5 fixed, none broken) |
| Psy-Trance | 83 | 96.4 % | 98.8 % |

**Beat grid** (the grid follows the reported tempo, so doubling changes it too):

| Set | Metric | 1.4.1 | Phase 5 |
|---|---|---|---|
| Ballroom | Beat F-measure | 78.1 % | 78.8 % |
| | CMLt | 58.9 % | 61.1 % |
| | Downbeat F-measure | 40.5 % | 41.6 % |
| GTZAN | Beat F-measure | 76.9 % | 77.0 % |
| | CMLt | 61.6 % | 61.8 % |
| | Downbeat F-measure | 35.4 % | 35.0 % |

On Ballroom, jive gains most (tempo right 36.7 % → 63.3 %, beat F 76.5 % → 85.7 %). Waltz
loses a little: 3 of 110 waltzes are now doubled (tempo right 50.9 % → 48.2 %, beat F
67.0 % → 66.1 %). A waltz near 87 BPM with steady off-beat accompaniment looks like a fast
beat to this rule.

## What is left

- **"Other" errors.** 93 GiantSteps tracks are off by a ratio that is not 2 or 3: mostly 5/4
  (34 tracks), 2/3 (23) and 4/3 (13). The octave rule does not touch them.
- **Half-time dubstep, hip-hop and chill-out reported at double** (86 MTG Tempo tracks). Not
  changed, on purpose (exploration step 4).
- **A slow loop with steady eighth-note hi-hats** looks like a fast beat at half speed. A
  synthetic boom-bap loop at 85 BPM with eighth-note hats is reported as 170. On real hip-hop
  (MTG Tempo, 83 tracks) the rule fixes 5 and breaks none.

## Tests

- `tests/tempo_octave.rs`: synthetic drum & bass at 172, 174 and 176 BPM is not reported at
  half speed (172 came out as 86 without the rule); sparse hip-hop at 85 and 87 BPM is not
  doubled; doubling respects `max_bpm`.
- Unit tests in `octave.rs`: the periodicity measure, and `choose` on synthetic onset
  envelopes (doubled, kept, at the limit, above `max_bpm`, empty input).
- Goldens: only `click_174` changed, from 87.08 to 174.16 BPM (117 beats instead of 58).

## References

- Schreiber, H., & Müller, M. (2018). *A Single-Step Approach to Musical Tempo Estimation Using
  a Convolutional Neural Network.* ISMIR. (MTG Tempo annotations.)
- Schreiber, H., & Müller, M. (2018). *A Crowdsourced Experiment for Tempo Estimation of
  Electronic Dance Music.* ISMIR. (GiantSteps Tempo v2 annotations.)
- Gouyon, F., et al. (2006). *An Experimental Comparison of Audio Tempo Induction
  Algorithms.* IEEE TASLP. (Ballroom tempo, Accuracy1 and Accuracy2.)

## Code review (Codex cross-review of the branch, verified by Claude)

- **Fixed: `-Datasets mtg-key,mtg-tempo` failed under `powershell -File`** (Windows PowerShell
  5.1). `-File` passes the list as one string, which `ValidateSet` rejected, so neither
  dataset was fetched; the existing `-Datasets mtg-key` example worked only with one name.
  Reproduced, then fixed: the script splits comma-separated names itself and rejects unknown
  ones with exit code 1.
- No other findings.

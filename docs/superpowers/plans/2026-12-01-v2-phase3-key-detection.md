# Phase 3: Key Detection Rework

**Goal:** raise key accuracy on GiantSteps Key from 45.5 % MIREX weighted (30.5 % exact) to
the level of published template-based methods (about 65–72 %), with a `key_confidence`
that predicts whether the key is right.

**Why now:** the phase 2 benchmark showed key is the weakest result. Tempo is right up to the
metrical level on 86 % of tracks (Accuracy2), but key is wrong outright (relation "other") on
29 % of tracks. This phase was moved ahead of the beat tracker on 2026-12-01.

**Non-goal:** a learned model. Published CNNs reach about 74–76 % on this set, but they need
training data and a model file, which conflicts with the crate having no model or C dependency.
The `ml` feature is a placeholder, and phase 6 drops it. If the template approach plateaus well
below 70 %, reconsider.

---

## What the benchmark says is wrong

Baseline 1.2.0, GiantSteps Key, 604 tracks:

| Relation to reference | Tracks |
|---|---|
| Same | 184 |
| Fifth above | 133 |
| Fifth below | 7 |
| Relative | 36 |
| Parallel | 68 |
| Other | 176 |

- **Too many fifths above (22 %).** The HPCP front end adds each spectral peak's energy at
  its *harmonics* (`f0 · h`), not at the fundamentals it could belong to (`f0 / h`). A note's
  3rd harmonic is an octave and a fifth above it, so every note credits its dominant. This is a
  bug: the HPCP literature, and Essentia's implementation, sum towards candidate fundamentals.
  `src/features/chroma/extractor.rs`, `frame_to_hpcp_tuned_band`.
- **Major bias.** 85 % of references are minor, but only 61 % of estimates are. Two causes:
  - The templates are Krumhansl-Kessler profiles, measured with listeners on Western classical
    music, not EDM.
  - Scores are cosine similarity on uncentred profiles, so a profile's overall shape counts
    alongside its contrasts. Key-profile methods normally use Pearson correlation.
- **Confidence is meaningless.** `key_confidence` stays below 0.2 and barely separates right from
  wrong answers.

## Exploration so far (on the test set, so not used to choose)

These runs were made on GiantSteps Key itself, before a separate development set existed.
They show which levers are worth testing. They are **not** the basis for any default; the choices
are made on the development set (below).

| Change | MIREX | Exact |
|---|---|---|
| Baseline 1.2.0 | 45.5 | 30.5 |
| Harmonic summation off | 49.0 | 34.9 |
| Harmonic summation towards fundamentals (bug fix) | 49.1 | 35.1 |

Offline, on the bug-fixed chroma, global average chroma with no segment voting:

| Profile, scoring | MIREX | Exact | Estimates minor |
|---|---|---|---|
| Krumhansl-Kessler, cosine | 50.9 | 36.8 | 67 % |
| Faraldo `edma`, Pearson | 55.9 | 43.7 | 65 % |
| Faraldo `bgate`, Pearson | 57.7 | 46.9 | 69 % |
| Faraldo `braw`, cosine | 63.4 | 53.5 | 85 % |

Fifths above are still 75–95 tracks in every row. That points at the front end: frequency
range, peak picking, whitening and tuning.

## Published reference points (GiantSteps Key, 604 tracks)

| System | MIREX | Exact | Source |
|---|---|---|---|
| Essentia default | 44.6 | 31.8 | Faraldo PhD thesis (UPF 2017), Table 4.12 |
| KeyFinder | 69.2 | 60.5 | same |
| Mixed In Key | 74.6 | 68.0 | same |
| `edma` + whitening + detuning | 67.3 | 58.1 | Faraldo et al., ECIR 2016, Table 2 |
| `edmm` + whitening + detuning | 72.0 | 64.2 | same |
| CNN (Korzeniowski & Widmer) | 74.6 | 67.9 | ISMIR 2018, Table 2 |

`edmm`'s major profile is flat, so it effectively predicts a minor key for every track. It
scores well on a corpus that is 85 % minor, but that is a genre prior, not key detection. For a
DJ library, a major-key track reported as its relative minor is a real error. This phase reports
accuracy on major-key references separately, so a gain that comes only from saying "minor" more
often is visible.

## Data protocol

- **Development set: GiantSteps MTG Key** (1,486 tracks, no overlap with GiantSteps Key).
  - Use only the single-key tracks with the highest annotator confidence (`C` = 2), as
    Korzeniowski & Widmer did.
  - Every choice of default, threshold or profile is made on this set.
  - The annotations repository declares no licence. It is used locally and not copied into
    this repository.
  - Audio comes from the authors' JKU mirror (`/datasets/giantsteps/mtg_key_backup/`), about
    1.4 MB per file, or about 2.1 GB in total, and is checked against the md5 list.
- **Test set: GiantSteps Key** (604 tracks). Run it to report results, not to choose.

## Tasks

1. **Fix the HPCP harmonic direction.**
   - Unit test first: a synthetic harmonic tone on C must not raise G above what C's own
     partials put there.
   - Then the fix, regenerate the golden files (Windows and Linux) and note it in the changelog.
2. **Development set.**
   - Extend `scripts/fetch_giantsteps.ps1` to fetch GiantSteps MTG Key into `.bench-data/mtg-key`.
   - Add `--dataset mtg-key` to the benchmark runner, scored the same way, with results kept
     out of `benchmarks/giantsteps/`.
3. **EDM profiles and correlation scoring.**
   - Add `TemplateSet` variants for Faraldo's `edma`, `bgate` and `braw` profiles. The numbers
     are taken from the thesis (Figs. 6.5 and 6.12) and cited. No Essentia code is used:
     Essentia is AGPL-3.0, and only the published numbers are reused.
   - Add Pearson-correlation scoring next to the current cosine scoring.
4. **Front end.**
   - Test on the development set, one at a time, the settings Faraldo used: spectral
     whitening, a 25–3500 Hz range, more peaks per frame, and averaged detuning correction with
     36 bins per octave.
   - Keep what helps.
5. **Mode decision.** Test a minor-mode prior on the development set. Report accuracy on
   major-key and minor-key references separately.
6. **Confidence.**
   - Fit `key_confidence` on the development set so it tracks the probability that the key is
     right, for example a monotone map from the margin between the top two key scores.
   - Check it on the test set with a reliability table, and add that table to `RESULTS.md`.
7. **Ship.**
   - New defaults, golden files regenerated on both OSes, and a full benchmark run (Linux,
     1 thread).
   - Update the README accuracy table and known limitations, the CHANGELOG, `PIPELINE.md` and
     the `AnalysisConfig` docs.
   - Release as 1.3.0 (released 2026-12-01). Key results change. The new `TemplateSet` variant
     breaks only code that matches the enum exhaustively; the owner chose 1.3.0 over 2.0.

## Done when

- GiantSteps Key MIREX weighted is at least 65 %, the development-set result is reported next
  to it, and accuracy on major-key references has not dropped below the 1.2.0 figure.
- `key_confidence` has a reliability table showing that higher values are right more often.
- Every default that changed was chosen on the development set, and the plan records the
  development-set numbers behind each choice.

## Results (2026-12-01)

Development set: GiantSteps MTG Key, 1,159 tracks (377 major, 782 minor). Test set:
GiantSteps Key, 604 tracks (93 major, 511 minor).

**Choices, with the development-set MIREX score behind each.** Back end for the front-end
rows: `braw` profiles scored by correlation, from an unweighted chroma sum.

| Step | Dev MIREX | Decision |
|---|---|---|
| 1.2.0 defaults plus the HPCP fix (task 1) | 47.2 | Bug fix, kept |
| `braw` profiles, correlation, unweighted, global decision | 61.4 | Kept |
| `braw`, cosine (no centring) | 65.0 | Rejected: 85 % minor estimates, 40 % on major-key references |
| `bgate` / `edma` profiles, correlation | 57.8 / 54.6 | Rejected |
| HPCP band 25–3500 Hz (was 100–5000) | 64.3 | **Kept**: 64.0 on major, 64.5 on minor |
| Band 40–2000 / 50–3500 / 25–5000 Hz | 64.0 / 64.2 / 64.2 | No better |
| Spectral whitening | 60.9 | Rejected |
| 60 peaks per frame (was 24) | 59.6 | Rejected |
| 8 harmonics (was 4), on top of the band | 64.2 | No better |
| Tuning compensation, on top of the band | 64.2 | No better |
| Linear magnitudes, on top of the band | 58.9 | Rejected |
| Harmonic mask off, on top of the band | 61.9 | Rejected |
| Minor-mode prior (+0.005 to +0.05), measured with band and tuning | 64.7–65.6 (64.2 without) | Rejected: trades major accuracy (61 → 51) for minor |

**Confidence.** The top correlation predicts a correct key better than score margins do (dev
AUC 0.685, against 0.618 for the correlation margin and 0.580 for the 1.2.0 formula). Logistic
fit on dev: `a = -3.6629`, `b = 5.1939`.

**Test set, 1.3.0 defaults** (Linux; per track in `benchmarks/giantsteps/results.json`):

| | 1.2.0 | Now |
|---|---|---|
| MIREX weighted | 45.5 % | 63.6 % |
| Exact | 30.5 % | 56.3 % |
| MIREX on major-key references | 41.3 % | 47.7 % |
| Fifth above | 133 | 44 |
| Parallel | 68 | 37 |
| Other | 176 | 113 |

**Against "Done when":**
- **MIREX target missed:** 63.6 % against 65 %. Dev and test agree (64.3 % against 63.6 %),
  so the shortfall is not overfitting. The template approach has largely plateaued. The
  remaining errors are mostly "other" (19 %) and relative or parallel (14 %).
- **Major-key accuracy:** 47.7 % against the 41.3 % floor. Met.
- **Confidence reliability:** the table is in RESULTS.md. Met.

## References

- Á. Faraldo, E. Gómez, S. Jordà, P. Herrera. "Key Estimation in Electronic Dance Music."
  ECIR 2016.
- Á. Faraldo. *Tonality Estimation in Electronic Dance Music.* PhD thesis, Universitat Pompeu
  Fabra, 2017.
- F. Korzeniowski, G. Widmer. "Genre-Agnostic Key Classification with Convolutional Neural
  Networks." ISMIR 2018.
- E. Gómez. *Tonal Description of Music Audio Signals.* PhD thesis, Universitat Pompeu Fabra,
  2006 (HPCP).

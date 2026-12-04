# Beat-tracking benchmark

How accurately stratum-dsp's beat grid (`analyze_bpm`, `analyze_audio`) lines up with beats and
downbeats marked by people, on two public datasets. GiantSteps, used for key and tempo, has no
beat annotations, so beats are measured here.

## Results

`AnalysisConfig::default()`, Linux, one thread. 1.3.0 is the previous tracker; 1.4.0 the
state-space tracker (measured at commit `6d4c971`, 2026-12-01; 1.4.1 gives the same results);
"Phase 5" is 1.5.0, with the tempo octave choice (measured at commit `5d287a4`,
2026-12-02, which has the same analysis code).

| Dataset | Tracks | Metric | 1.3.0 | 1.4.0 | Phase 5 |
|---|---|---|---|---|---|
| Ballroom (development) | 698 | Beat F-measure | 30.0 % | 78.1 % | **78.8 %** |
| | | CMLt | 11.1 % | 58.9 % | 61.1 % |
| | | AMLt | 16.0 % | 84.8 % | 84.7 % |
| | | Downbeat F-measure | 2.4 % | 40.5 % | 41.6 % |
| GTZAN (test) | 998 | Beat F-measure | 26.2 % | 76.9 % | **77.0 %** |
| | | CMLt | 13.2 % | 61.6 % | 61.8 % |
| | | AMLt | 18.7 % | 81.9 % | 81.9 % |
| | | Downbeat F-measure | 2.0 % | 35.4 % | 35.0 % |

**The tracker's settings were chosen on Ballroom.** GTZAN was run after they were fixed, and
again after the fixes from code review (a frame-rate error at 22.05 kHz had cost GTZAN about
9 points); no setting was chosen on it.
The choices and the numbers behind them are in the
[phase 4 plan](../../docs/superpowers/plans/2026-12-01-v2-phase4-beat-tracker.md).

**Phase 5** doubles slow tempo estimates when the snare and hi-hats move at twice the speed,
and the grid follows the reported tempo. Its rule was chosen on a tempo development set (MTG
Tempo), but GTZAN's *tempo* accuracy was looked at while choosing between candidate rules
(see the [phase 5 plan](../../docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md)),
so the phase 5 GTZAN column is not a clean held-out result.

**GTZAN by genre (phase 5; 1.4.0 beat F in brackets):**

| Genre | Beat F | AMLt |
|---|---|---|
| Disco | 94.3 % (94.3 %) | 95.7 % |
| Reggae | 88.4 % (87.1 %) | 96.2 % |
| Hip-hop | 82.2 % (82.2 %) | 80.8 % |
| Metal | 81.6 % (81.6 %) | 88.2 % |
| Country | 80.4 % (79.4 %) | 91.2 % |
| Rock | 80.1 % (80.4 %) | 83.0 % |
| Pop | 78.2 % (80.2 %) | 84.2 % |
| Blues | 75.3 % (75.0 %) | 78.7 % |
| Jazz | 58.3 % (58.3 %) | 66.9 % |
| Classical | 51.2 % (50.9 %) | 53.9 % |

**Reading the numbers:**
- **AMLt and CMLt.** AMLt counts a grid as right at double or half the annotated tempo, or
  on the off-beat. CMLt doesn't. The gap between them comes mostly from the tempo stage: the
  beat tracker searches within ±10 % of its BPM, which is half the annotated tempo on about
  17 % of Ballroom tracks (20 % before phase 5's octave choice).
- **Downbeats.** Beat 1 is found from where the kick and bass hit hardest. That works on
  dance music with a steady kick and much less well elsewhere. 3/4 is chosen only when it fits
  30 % better than 4/4. On Ballroom that calls 0.2 % of 4/4 tracks 3/4, and finds a quarter of
  the waltzes.
- **Not dance music.** Neither dataset is electronic dance music. Ballroom is ballroom-dance
  recordings and GTZAN is ten genres. GTZAN's disco tracks are the closest to a DJ library.
- **No grid.** When the beats the tracker decodes don't land on onsets more than other frames
  do (onset evidence below 1.1), the grid is empty. That happens on rhythmless audio, and on
  about 2 % of Ballroom tracks, whose grids were mostly wrong anyway (mean beat F 28 %).
- **Speed.** Median analysis time per 30-second excerpt (whole `analyze_bpm`), phase 8 (2.2.0,
  its code at commit `b8429d6`): 204 ms on Ballroom (44.1 kHz) and 51 ms on GTZAN (22.05 kHz).
  2.1.0, run back to back on the same machine: 365 ms and 63 ms. Beats are identical.

## Datasets

| Dataset | Excerpts | Audio | Annotations | Role |
|---|---|---|---|---|
| Ballroom (ISMIR 2004) | 698 × 30 s | [MTG archive](http://mtg.upf.edu/ismir2004/contest/tempoContest/) (1.45 GB) | [CPJKU/BallroomAnnotations](https://github.com/CPJKU/BallroomAnnotations) (Krebs et al. 2013) | Development: settings chosen here |
| GTZAN | 1,000 × 30 s, 10 genres | [Hugging Face mirror](https://huggingface.co/datasets/marsyas/gtzan) (1.23 GB) | [TempoBeatDownbeat/gtzan_tempo_beat](https://github.com/TempoBeatDownbeat/gtzan_tempo_beat) (Marchand & Peeters 2015) | Test: reported only |

GTZAN's `jazz.00054` is a known corrupt file that does not decode, and `reggae.00086` has no
annotation, so 998 of 1,000 are scored.

**Licences.** Neither annotation repository declares a licence, so they are used locally and
only summary results are committed here, not per-track ones. The audio belongs to its rights
holders; each user downloads it from the source above.

## Metrics

As in [mir_eval](https://github.com/mir-evaluation/mir_eval)'s `beat` module (Davies, Degara
& Plumbley 2009). Beats before 5 s are ignored, as mir_eval does by default.

- **F-measure:** an estimated beat counts if it is within ±70 ms of an annotated one.
- **CMLt:** the share of beats that are right in phase and tempo (within 17.5 % of the beat
  interval), at the annotated tempo.
- **AMLt:** the same, also accepting double, half and off-beat versions of the annotation.
- **Downbeat F-measure:** F-measure on the beats annotated as beat 1 of the bar.

`examples/beats/scoring.rs` implements these. Its test checks it against mir_eval 0.8.2 on 24
generated cases, and every metric agrees to 1e-9.

## Reproducing

**1. Get the data.** Run in PowerShell, from the repository root:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\fetch_beats.ps1
```

This clones the annotation repositories at the commits used above. It also downloads the two
audio archives, checks them against SHA-256 hashes and unpacks them into `.bench-data\`, which
is git-ignored.

**2. Run it.**

```powershell
cargo run --release --features decode --example beats -- --dataset all --jobs 1
```

`--out DIR` also writes per-track scores and beat times to `DIR/beats.json`. Keep that outside
the repository. Run with `--help` for all options.

## References

- F. Krebs, S. Böck, G. Widmer. "Rhythmic Pattern Modeling for Beat and Downbeat Tracking in
  Musical Audio." ISMIR 2013. (Ballroom beat and downbeat annotations.)
- U. Marchand, G. Peeters. "Swing Ratio Estimation." DAFx 2015. (GTZAN beat annotations.)
- G. Tzanetakis, P. Cook. "Musical Genre Classification of Audio Signals." IEEE TSAP, 2002.
  (GTZAN.)
- F. Gouyon et al. "An Experimental Comparison of Audio Tempo Induction Algorithms." IEEE
  TASLP, 2006. (Ballroom audio.)
- M. E. P. Davies, N. Degara, M. D. Plumbley. "Evaluation Methods for Musical Audio Beat
  Tracking Algorithms." Tech. report C4DM-TR-09-06, Queen Mary University of London, 2009.

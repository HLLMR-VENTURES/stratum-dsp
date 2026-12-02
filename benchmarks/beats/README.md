# Beat-tracking benchmark

How accurately stratum-dsp's beat grid (`analyze_bpm`, `analyze_audio`) lines up with beats and
downbeats marked by people, on two public datasets. GiantSteps, used for key and tempo, has no
beat annotations, so beats are measured here.

## Results

stratum-dsp 1.4.0 (measured at commit `6d4c971`, which has the same analysis code), `AnalysisConfig::default()`,
Linux, one thread, 2026-12-01. The 1.3.0 column is the previous tracker on the same data.

| Dataset | Tracks | Metric | 1.3.0 | 1.4.0 |
|---|---|---|---|---|
| Ballroom (development) | 698 | Beat F-measure | 30.0 % | **78.1 %** |
| | | CMLt | 11.1 % | 58.9 % |
| | | AMLt | 16.0 % | 84.8 % |
| | | Downbeat F-measure | 2.4 % | 40.5 % |
| GTZAN (test) | 998 | Beat F-measure | 26.2 % | **76.9 %** |
| | | CMLt | 13.2 % | 61.6 % |
| | | AMLt | 18.7 % | 81.9 % |
| | | Downbeat F-measure | 2.0 % | 35.4 % |

**The tracker's settings were chosen on Ballroom.** GTZAN was run after they were fixed, and
again after the fixes from code review (a frame-rate error at 22.05 kHz had cost GTZAN about
9 points); no setting was chosen on it.
The choices and the numbers behind them are in the
[phase 4 plan](../../docs/superpowers/plans/2026-12-01-v2-phase4-beat-tracker.md).

**GTZAN by genre (1.4.0):**

| Genre | Beat F | AMLt |
|---|---|---|
| Disco | 94.3 % | 95.7 % |
| Reggae | 87.1 % | 96.2 % |
| Hip-hop | 82.2 % | 80.8 % |
| Metal | 81.6 % | 88.2 % |
| Rock | 80.4 % | 83.0 % |
| Pop | 80.2 % | 84.3 % |
| Country | 79.4 % | 91.2 % |
| Blues | 75.0 % | 78.7 % |
| Jazz | 58.3 % | 66.9 % |
| Classical | 50.9 % | 53.9 % |

**Reading the numbers:**
- **AMLt and CMLt.** AMLt counts a grid as right at double or half the annotated tempo, or
  on the off-beat. CMLt doesn't. The gap between them comes mostly from the tempo stage: the
  beat tracker searches within ±10 % of its BPM, which is half the annotated tempo on about
  20 % of Ballroom tracks. Phase 5 of the [roadmap](../../ROADMAP.md) addresses that.
- **Downbeats.** Beat 1 is found from where the kick and bass hit hardest. That works on
  dance music with a steady kick and much less well elsewhere. 3/4 is chosen only when it fits
  30 % better than 4/4. On Ballroom that calls 0.2 % of 4/4 tracks 3/4, and finds a quarter of
  the waltzes.
- **Not dance music.** Neither dataset is electronic dance music. Ballroom is ballroom-dance
  recordings and GTZAN is ten genres. GTZAN's disco tracks are the closest to a DJ library.
- **No grid.** When the beats the tracker decodes don't land on onsets more than other frames
  do (onset evidence below 1.1), the grid is empty. That happens on rhythmless audio, and on
  about 2 % of Ballroom tracks, whose grids were mostly wrong anyway (mean beat F 28 %).
- **Speed.** Median analysis time per 30-second excerpt (whole `analyze_bpm`): 331 ms on
  Ballroom (44.1 kHz) and 62 ms on GTZAN (22.05 kHz).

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
cargo run --release --example beats -- --dataset all --jobs 1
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

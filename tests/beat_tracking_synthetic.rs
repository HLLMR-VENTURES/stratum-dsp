//! Beat-grid behaviour on synthetic drum patterns with known beat times (v2 phase 4).
//!
//! Each pattern has a kick on every beat and a hi-hat on every off-beat, so the right grid is
//! unambiguous. The cases cover what the 1.x tracker got wrong (an off-beat first onset, slow
//! drift over a long track, a tempo ramp, a breakdown without drums) plus what review of the
//! new tracker found (sample rates where 100 frames per second is not a whole hop, beats past
//! the end of the audio).
//!
//! Scores are one-to-one F-measures, so a grid at double or half tempo fails.

use stratum_dsp::{analyze_bpm, AnalysisConfig};

/// Deterministic noise in [-1, 1].
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f32 / (1u64 << 31) as f32) * 2.0 - 1.0
    }
}

fn add_kick(out: &mut [f32], sr: u32, at: f64) {
    let start = (at * sr as f64).round() as usize;
    for i in 0..(0.15 * sr as f64) as usize {
        let Some(s) = out.get_mut(start + i) else {
            break;
        };
        let t = i as f32 / sr as f32;
        // Pitch drops from 120 Hz to 50 Hz, with a short click (about 1 ms) at the start.
        let f = 50.0 + 70.0 * (-t * 40.0).exp();
        *s += 0.8 * (2.0 * std::f32::consts::PI * f * t).sin() * (-t * 25.0).exp();
        if t < 0.0009 {
            *s += 0.5 * (1.0 - t / 0.0009);
        }
    }
}

fn add_hat(out: &mut [f32], sr: u32, at: f64, rng: &mut Lcg) {
    let start = (at * sr as f64).round() as usize;
    let mut prev = 0.0;
    for i in 0..(0.04 * sr as f64) as usize {
        let Some(s) = out.get_mut(start + i) else {
            break;
        };
        let n = rng.next();
        let hp = n - prev; // crude high-pass
        prev = n;
        *s += 0.25 * hp * (-(i as f32) / (0.008 * sr as f32)).exp();
    }
}

/// A sustained chord (no transients) so the track is not silent during a breakdown.
fn add_pad(out: &mut [f32], sr: u32) {
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f64 / sr as f64;
        for f in [220.0, 277.18, 329.63] {
            *s += 0.05 * (2.0 * std::f64::consts::PI * f * t).sin() as f32;
        }
    }
}

/// Renders kicks on `beats` and hi-hats halfway between them, at `sr`. `lead_hats` adds
/// hi-hats before the first kick (an off-beat start); `skip` leaves out drums in a time range.
fn render(
    sr: u32,
    beats: &[f64],
    seconds: f64,
    lead_hats: usize,
    skip: Option<(f64, f64)>,
) -> Vec<f32> {
    let mut out = vec![0.0f32; (seconds * sr as f64) as usize];
    let mut rng = Lcg(7);
    let period = beats[1] - beats[0];
    for k in 0..lead_hats {
        add_hat(
            &mut out,
            sr,
            beats[0] - period / 2.0 - k as f64 * period,
            &mut rng,
        );
    }
    for w in beats.windows(2) {
        let in_gap = |t: f64| skip.is_some_and(|(a, b)| t >= a && t < b);
        if !in_gap(w[0]) {
            add_kick(&mut out, sr, w[0]);
            add_hat(&mut out, sr, 0.5 * (w[0] + w[1]), &mut rng);
        }
    }
    add_pad(&mut out, sr);
    out
}

fn grid(first: f64, bpm: f64, until: f64) -> Vec<f64> {
    let p = 60.0 / bpm;
    (0..)
        .map(|k| first + k as f64 * p)
        .take_while(|&t| t < until)
        .collect()
}

/// One-to-one F-measure between reference and estimated beats in `[from, to)`, with
/// tolerance `tol` seconds. Extra beats (a double-tempo grid) lower precision; missing ones
/// (half tempo) lower recall.
fn f_measure(reference: &[f64], estimated: &[f32], from: f64, to: f64, tol: f64) -> f64 {
    let r: Vec<f64> = reference
        .iter()
        .copied()
        .filter(|&t| t >= from && t < to)
        .collect();
    let e: Vec<f64> = estimated
        .iter()
        .map(|&t| t as f64)
        .filter(|&t| t >= from && t < to)
        .collect();
    if r.is_empty() || e.is_empty() {
        return 0.0;
    }
    let (mut i, mut j, mut hits) = (0, 0, 0usize);
    while i < r.len() && j < e.len() {
        let d = e[j] - r[i];
        if d.abs() <= tol {
            hits += 1;
            i += 1;
            j += 1;
        } else if d < 0.0 {
            j += 1;
        } else {
            i += 1;
        }
    }
    let p = hits as f64 / e.len() as f64;
    let q = hits as f64 / r.len() as f64;
    if p + q == 0.0 {
        0.0
    } else {
        2.0 * p * q / (p + q)
    }
}

fn beats_of(audio: &[f32], sr: u32) -> Vec<f32> {
    analyze_bpm(audio, sr, &AnalysisConfig::default())
        .expect("analysis")
        .beat_grid
        .beats
}

#[test]
fn off_beat_first_onset_does_not_shift_the_grid() {
    // Two bars of hi-hats only, then kicks: the first onset is an off-beat.
    let beats = grid(2.0, 128.0, 40.0);
    let audio = render(44_100, &beats, 40.0, 4, None);
    let f = f_measure(&beats, &beats_of(&audio, 44_100), 5.0, 39.0, 0.03);
    assert!(f > 0.95, "F-measure {f:.3} within 30 ms");
}

#[test]
fn ten_minute_track_does_not_drift() {
    // 127.6 BPM: not a whole number, so a grid built from a rounded BPM drifts.
    let beats = grid(0.5, 127.6, 600.0);
    let audio = render(44_100, &beats, 600.0, 0, None);
    let f = f_measure(&beats, &beats_of(&audio, 44_100), 540.0, 599.0, 0.03);
    assert!(f > 0.95, "last minute: F-measure {f:.3} within 30 ms");
}

#[test]
fn no_drift_at_sample_rates_without_a_whole_hop() {
    // At 22.05 kHz the 100 fps hop rounds to 221 samples (99.77 fps); 1.4.0 development builds
    // converted frames at exactly 100 fps and drifted 0.23 %, about 0.5 s after 4 minutes.
    for sr in [22_050, 48_000] {
        let beats = grid(0.5, 127.6, 240.0);
        let audio = render(sr, &beats, 240.0, 0, None);
        let f = f_measure(&beats, &beats_of(&audio, sr), 210.0, 239.0, 0.03);
        assert!(
            f > 0.95,
            "{sr} Hz, last 30 s: F-measure {f:.3} within 30 ms"
        );
    }
}

#[test]
fn follows_a_slow_tempo_ramp() {
    // 124 → 128 BPM over 60 s (a DJ-style tempo change).
    let mut beats = vec![0.5];
    while *beats.last().unwrap() < 60.0 {
        let t = *beats.last().unwrap();
        let bpm = 124.0 + 4.0 * (t / 60.0);
        beats.push(t + 60.0 / bpm);
    }
    let audio = render(44_100, &beats, 61.0, 0, None);
    let f = f_measure(&beats, &beats_of(&audio, 44_100), 5.0, 59.0, 0.03);
    assert!(f > 0.9, "ramp: F-measure {f:.3} within 30 ms");
}

#[test]
fn keeps_the_phase_through_a_breakdown() {
    // Drums stop for 16 beats (7.5 s) and come back on the same grid.
    let beats = grid(0.5, 128.0, 60.0);
    let audio = render(44_100, &beats, 60.0, 0, Some((25.0, 32.5)));
    let est = beats_of(&audio, 44_100);
    let after = f_measure(&beats, &est, 33.0, 59.0, 0.03);
    assert!(after > 0.95, "after the breakdown: F-measure {after:.3}");
    let during = f_measure(&beats, &est, 25.5, 32.0, 0.06);
    assert!(during > 0.8, "during the breakdown: F-measure {during:.3}");
}

#[test]
fn constant_tempo_grid_is_smooth_and_on_time() {
    // DJ software lays loops and sync on the grid, so beat times must not jitter by frame.
    let beats = grid(0.5, 128.0, 60.0);
    let audio = render(44_100, &beats, 60.0, 0, None);
    let est: Vec<f64> = beats_of(&audio, 44_100)
        .iter()
        .map(|&b| b as f64)
        .filter(|&b| (5.0..55.0).contains(&b))
        .collect();
    let intervals: Vec<f64> = est.windows(2).map(|w| w[1] - w[0]).collect();
    let mean = intervals.iter().sum::<f64>() / intervals.len() as f64;
    // At the right tempo (a half- or double-tempo grid would also be smooth).
    assert!(
        (mean - 60.0 / 128.0).abs() < 0.001,
        "mean beat interval {mean:.4} s, expected 0.4688 s"
    );
    let worst = intervals
        .iter()
        .map(|i| (i - mean).abs())
        .fold(0.0, f64::max);
    assert!(
        worst < 0.002,
        "beat intervals vary by up to {:.1} ms",
        worst * 1000.0
    );
    // Signed offset to the nearest kick onset: within 5 ms on average.
    let offsets: Vec<f64> = est
        .iter()
        .map(|&e| {
            let r = beats
                .iter()
                .copied()
                .min_by(|a, b| (a - e).abs().total_cmp(&(b - e).abs()));
            e - r.unwrap()
        })
        .collect();
    let mean_off = offsets.iter().sum::<f64>() / offsets.len() as f64;
    assert!(
        mean_off.abs() < 0.005,
        "grid is {:+.1} ms off the kicks",
        mean_off * 1000.0
    );
}

#[test]
fn beats_stay_inside_the_audio() {
    // Kicks right up to the end: smoothing and the latency shift must not put a beat past it.
    for seconds in [10.0, 10.49] {
        let beats = grid(0.0, 120.0, seconds);
        let audio = render(44_100, &beats, seconds, 0, None);
        let duration = audio.len() as f32 / 44_100.0;
        let est = beats_of(&audio, 44_100);
        assert!(!est.is_empty());
        let last = *est.last().unwrap();
        assert!(
            est.iter().all(|&b| (0.0..duration).contains(&b)),
            "last beat {last:.3} s, audio {duration:.3} s"
        );
    }
}

#[test]
fn no_grid_without_rhythm() {
    // A steady tone and white noise have no beat: no grid, stability 0 (1.4.0 development
    // builds laid a regular grid with stability about 1 over them).
    let sr = 44_100;
    let n = sr as usize * 30;
    let tone: Vec<f32> = (0..n)
        .map(|i| 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin())
        .collect();
    let mut rng = Lcg(3);
    let noise: Vec<f32> = (0..n).map(|_| 0.3 * rng.next()).collect();
    for (name, audio) in [("tone", tone), ("noise", noise)] {
        let r = analyze_bpm(&audio, sr, &AnalysisConfig::default()).expect("analysis");
        assert!(
            r.beat_grid.beats.is_empty() && r.grid_stability == 0.0,
            "{name}: {} beats, stability {:.3}",
            r.beat_grid.beats.len(),
            r.grid_stability
        );
    }
}

//! Beat-grid behaviour on synthetic drum patterns with known beat times (v2 phase 4).
//!
//! Each pattern has a kick on every beat and a hi-hat on every off-beat, so the right grid is
//! unambiguous. The cases cover what the 1.x tracker got wrong: an off-beat first onset, slow
//! drift over a long track, a tempo ramp and a breakdown without drums.

use stratum_dsp::{analyze_bpm, AnalysisConfig};

const SR: u32 = 44_100;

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

fn add_kick(out: &mut [f32], at: f64) {
    let start = (at * SR as f64).round() as usize;
    for i in 0..(0.15 * SR as f64) as usize {
        let Some(s) = out.get_mut(start + i) else {
            break;
        };
        let t = i as f32 / SR as f32;
        // Pitch drops from 120 Hz to 50 Hz, with a short click at the start.
        let f = 50.0 + 70.0 * (-t * 40.0).exp();
        *s += 0.8 * (2.0 * std::f32::consts::PI * f * t).sin() * (-t * 25.0).exp();
        if i < 40 {
            *s += 0.5 * (1.0 - i as f32 / 40.0);
        }
    }
}

fn add_hat(out: &mut [f32], at: f64, rng: &mut Lcg) {
    let start = (at * SR as f64).round() as usize;
    let mut prev = 0.0;
    for i in 0..(0.04 * SR as f64) as usize {
        let Some(s) = out.get_mut(start + i) else {
            break;
        };
        let n = rng.next();
        let hp = n - prev; // crude high-pass
        prev = n;
        *s += 0.25 * hp * (-(i as f32) / (0.008 * SR as f32)).exp();
    }
}

/// A sustained chord (no transients) so the track is not silent during a breakdown.
fn add_pad(out: &mut [f32], from: f64, to: f64) {
    for (i, s) in out.iter_mut().enumerate() {
        let t = i as f64 / SR as f64;
        if t >= from && t < to {
            for f in [220.0, 277.18, 329.63] {
                *s += 0.05 * (2.0 * std::f64::consts::PI * f * t).sin() as f32;
            }
        }
    }
}

/// Renders kicks on `beats` and hi-hats halfway between them. `hats_from` adds hi-hats before
/// the first kick too (an off-beat start).
fn render(beats: &[f64], seconds: f64, lead_hats: usize, skip: Option<(f64, f64)>) -> Vec<f32> {
    let mut out = vec![0.0f32; (seconds * SR as f64) as usize];
    let mut rng = Lcg(7);
    let period = beats[1] - beats[0];
    for k in 0..lead_hats {
        add_hat(
            &mut out,
            beats[0] - period / 2.0 - k as f64 * period,
            &mut rng,
        );
    }
    for w in beats.windows(2) {
        let in_gap = |t: f64| skip.is_some_and(|(a, b)| t >= a && t < b);
        if !in_gap(w[0]) {
            add_kick(&mut out, w[0]);
            add_hat(&mut out, 0.5 * (w[0] + w[1]), &mut rng);
        }
    }
    add_pad(&mut out, 0.0, seconds);
    out
}

fn grid(first: f64, bpm: f64, until: f64) -> Vec<f64> {
    let p = 60.0 / bpm;
    (0..)
        .map(|k| first + k as f64 * p)
        .take_while(|&t| t < until)
        .collect()
}

/// Fraction of reference beats in `[from, to)` that have an estimated beat within `tol` s.
fn hit_rate(reference: &[f64], estimated: &[f32], from: f64, to: f64, tol: f64) -> f64 {
    let refs: Vec<f64> = reference
        .iter()
        .copied()
        .filter(|&t| t >= from && t < to)
        .collect();
    let hits = refs
        .iter()
        .filter(|&&r| estimated.iter().any(|&e| (e as f64 - r).abs() <= tol))
        .count();
    hits as f64 / refs.len().max(1) as f64
}

fn beats_of(audio: &[f32]) -> Vec<f32> {
    analyze_bpm(audio, SR, AnalysisConfig::default())
        .expect("analysis")
        .beat_grid
        .beats
}

#[test]
fn off_beat_first_onset_does_not_shift_the_grid() {
    // Two bars of hi-hats only, then kicks: the first onset is an off-beat.
    let beats = grid(2.0, 128.0, 40.0);
    let audio = render(&beats, 40.0, 4, None);
    let est = beats_of(&audio);
    let rate = hit_rate(&beats, &est, 5.0, 39.0, 0.03);
    assert!(
        rate > 0.95,
        "only {:.0} % of beats found within 30 ms",
        rate * 100.0
    );
}

#[test]
fn ten_minute_track_does_not_drift() {
    // 127.6 BPM: not a whole number, so a grid built from a rounded BPM drifts.
    let beats = grid(0.5, 127.6, 600.0);
    let audio = render(&beats, 600.0, 0, None);
    let est = beats_of(&audio);
    let rate = hit_rate(&beats, &est, 540.0, 599.0, 0.03);
    assert!(
        rate > 0.95,
        "last minute: only {:.0} % of beats within 30 ms",
        rate * 100.0
    );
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
    let audio = render(&beats, 61.0, 0, None);
    let est = beats_of(&audio);
    let rate = hit_rate(&beats, &est, 5.0, 59.0, 0.03);
    assert!(
        rate > 0.9,
        "only {:.0} % of ramp beats within 30 ms",
        rate * 100.0
    );
}

#[test]
fn keeps_the_phase_through_a_breakdown() {
    // Drums stop for 16 beats (7.5 s) and come back on the same grid.
    let beats = grid(0.5, 128.0, 60.0);
    let audio = render(&beats, 60.0, 0, Some((25.0, 32.5)));
    let est = beats_of(&audio);
    let after = hit_rate(&beats, &est, 33.0, 59.0, 0.03);
    assert!(
        after > 0.95,
        "after the breakdown only {:.0} % of beats",
        after * 100.0
    );
    let during = hit_rate(&beats, &est, 25.5, 32.0, 0.06);
    assert!(
        during > 0.8,
        "during the breakdown only {:.0} % of beats",
        during * 100.0
    );
}

#[test]
fn constant_tempo_grid_is_smooth_and_on_time() {
    // DJ software lays loops and sync on the grid, so beat times must not jitter by frame.
    let beats = grid(0.5, 128.0, 60.0);
    let audio = render(&beats, 60.0, 0, None);
    let est: Vec<f64> = beats_of(&audio)
        .iter()
        .map(|&b| b as f64)
        .filter(|&b| (5.0..55.0).contains(&b))
        .collect();
    let intervals: Vec<f64> = est.windows(2).map(|w| w[1] - w[0]).collect();
    let mean = intervals.iter().sum::<f64>() / intervals.len() as f64;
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

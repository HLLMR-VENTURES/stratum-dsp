//! Tempo octave on synthetic drum patterns (v2 phase 5).
//!
//! Drum & bass at 174 BPM was reported at half speed (87) before 1.5.0. The octave rule
//! doubles an estimate below 90 BPM when the 500–2500 Hz onsets (snare and hi-hats) repeat
//! every half beat (see `features::period::octave`), so a slow beat without that layer must
//! stay slow.
//!
//! Known limit, not tested as a requirement: a slow loop with steady eighth-note hi-hats in
//! that band looks like a fast beat at half speed. A synthetic boom-bap loop at 85 BPM with
//! eighth-note hats is reported as 170. On real hip-hop (MTG Tempo, 83 tracks) the rule fixes
//! 5 tracks and breaks none.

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
        let f = 50.0 + 70.0 * (-t * 40.0).exp();
        *s += 0.8 * (2.0 * std::f32::consts::PI * f * t).sin() * (-t * 25.0).exp();
    }
}

/// A snare: a 190 Hz body and a band of noise, 120 ms.
fn add_snare(out: &mut [f32], at: f64, rng: &mut Lcg) {
    let start = (at * SR as f64).round() as usize;
    for i in 0..(0.12 * SR as f64) as usize {
        let Some(s) = out.get_mut(start + i) else {
            break;
        };
        let t = i as f32 / SR as f32;
        let body = (2.0 * std::f32::consts::PI * 190.0 * t).sin() * (-t * 30.0).exp();
        *s += 0.4 * body + 0.35 * rng.next() * (-t * 25.0).exp();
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
        *s += 0.15 * (n - prev) * (-(i as f32) / (0.008 * SR as f32)).exp();
        prev = n;
    }
}

/// One bar of a pattern: positions in beats (of `bpm`) of kicks, snares and hi-hats.
struct Pattern {
    beats_per_bar: f64,
    kicks: &'static [f64],
    snares: &'static [f64],
    hats: &'static [f64],
}

fn render(bpm: f64, p: &Pattern, seconds: f64) -> Vec<f32> {
    let mut out = vec![0.0f32; (seconds * SR as f64) as usize];
    let mut rng = Lcg(11);
    let beat = 60.0 / bpm;
    let bar = p.beats_per_bar * beat;
    let mut t0 = 0.2;
    while t0 + bar < seconds {
        for &k in p.kicks {
            add_kick(&mut out, t0 + k * beat);
        }
        for &s in p.snares {
            add_snare(&mut out, t0 + s * beat, &mut rng);
        }
        for &h in p.hats {
            add_hat(&mut out, t0 + h * beat, &mut rng);
        }
        t0 += bar;
    }
    out
}

fn bpm_of(audio: &[f32]) -> f32 {
    analyze_bpm(audio, SR, AnalysisConfig::default())
        .expect("analysis")
        .bpm
}

fn within(estimate: f32, reference: f32) -> bool {
    (estimate - reference).abs() <= 0.04 * reference
}

/// Two-step drum & bass: kick on 1 and the "and" of 3, snare on 2 and 4, eighth-note hats.
const DRUM_AND_BASS: Pattern = Pattern {
    beats_per_bar: 4.0,
    kicks: &[0.0, 2.5],
    snares: &[1.0, 3.0],
    hats: &[0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5],
};

/// Sparse boom-bap hip-hop: kick on 1, the "and" of 2 and 3, snare on 2 and 4, no hi-hats.
const HIP_HOP: Pattern = Pattern {
    beats_per_bar: 4.0,
    kicks: &[0.0, 1.5, 2.0],
    snares: &[1.0, 3.0],
    hats: &[],
};

#[test]
fn drum_and_bass_is_not_reported_at_half_speed() {
    for bpm in [172.0, 174.0, 176.0] {
        let est = bpm_of(&render(bpm as f64, &DRUM_AND_BASS, 60.0));
        assert!(
            within(est, bpm),
            "{bpm} BPM drum & bass reported as {est:.2}"
        );
    }
}

#[test]
fn sparse_hip_hop_at_87_is_not_doubled() {
    for bpm in [85.0, 87.0] {
        let est = bpm_of(&render(bpm as f64, &HIP_HOP, 60.0));
        assert!(within(est, bpm), "{bpm} BPM hip-hop reported as {est:.2}");
    }
}

#[test]
fn doubling_respects_max_bpm() {
    // Drum & bass whose doubled tempo is above max_bpm stays at the tempo stage's estimate.
    let audio = render(174.0, &DRUM_AND_BASS, 60.0);
    let config = AnalysisConfig {
        max_bpm: 160.0,
        ..AnalysisConfig::default()
    };
    let est = analyze_bpm(&audio, SR, config).expect("analysis").bpm;
    assert!(est <= 160.0, "reported {est:.2} BPM above max_bpm 160");
}

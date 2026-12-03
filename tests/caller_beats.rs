//! `analyze_with_beats`: analysis with the caller's beat grid.

use stratum_dsp::{
    analyze_audio, analyze_with_beats, AnalysisConfig, AnalysisError, TempoEstimator,
};

const SR: u32 = 44_100;

/// Clicks at `bpm` from `start_s`, every 4th one twice as loud (a downbeat).
fn click_track(bpm: f32, start_s: f32, total_s: f32) -> Vec<f32> {
    clicks(bpm, start_s, total_s, 0.45)
}

/// Clicks at `bpm` from `start_s`: gain 0.9 on every 4th beat (a downbeat), `other_gain` on
/// the others.
fn clicks(bpm: f32, start_s: f32, total_s: f32, other_gain: f32) -> Vec<f32> {
    let total = (SR as f32 * total_s) as usize;
    let mut x = vec![0.0f32; total];
    let period = 60.0 / bpm as f64;
    let mut t = start_s as f64;
    let mut n = 0usize;
    while t < total_s as f64 {
        let s0 = (t * SR as f64).round() as usize;
        let gain = if n.is_multiple_of(4) { 0.9 } else { other_gain };
        for i in 0..2000 {
            if s0 + i < total {
                let env = (-(i as f32) / 300.0).exp();
                // Low-pitched click so the downbeat shows in the low band.
                x[s0 + i] += gain * env * ((i as f32) * 0.02).sin();
            }
        }
        t += period;
        n += 1;
    }
    x
}

fn beats(bpm: f32, start_s: f32, total_s: f32) -> Vec<f32> {
    let period = 60.0 / bpm;
    (0..)
        .map(|i| start_s + i as f32 * period)
        .take_while(|&t| t < total_s)
        .collect()
}

#[test]
fn keeps_the_callers_beats_and_reports_their_tempo() {
    let x = click_track(124.0, 0.5, 30.0);
    let b = beats(124.0, 0.5, 30.0);
    let r = analyze_with_beats(&x, SR, &b, &AnalysisConfig::default()).unwrap();
    assert_eq!(r.beat_grid.beats, b);
    assert!((r.bpm - 124.0).abs() < 0.01, "bpm = {}", r.bpm);
    assert_eq!(
        r.metadata.tempo_diagnostics.selected,
        Some(TempoEstimator::CallerBeats)
    );
    assert_eq!(
        r.metadata.methods_used.first().map(String::as_str),
        Some("caller_beats")
    );
    assert_eq!(r.metadata.onset_method_consensus, None);
    assert_eq!(r.bpm_confidence, r.grid_stability);
}

#[test]
fn finds_the_downbeats_from_the_audio() {
    // A click on every 4th beat from beat 0, none on the others: downbeats every 4 beats
    // from beat 0. With a click on every beat, the low band reads 1.0 at every beat (it is
    // normalised to its 95th percentile and clipped, and sparse clicks leave few frames
    // below that), so the phase would be a tie.
    let x = clicks(120.0, 0.5, 30.0, 0.0);
    let b = beats(120.0, 0.5, 30.0);
    let r = analyze_with_beats(&x, SR, &b, &AnalysisConfig::default()).unwrap();
    let expected: Vec<f32> = b.iter().step_by(4).copied().collect();
    assert_eq!(r.beat_grid.downbeats, expected);
    assert_eq!(r.beat_grid.bars, expected);
}

#[test]
fn a_grid_off_the_beat_scores_lower() {
    let x = click_track(128.0, 0.5, 30.0);
    let on = beats(128.0, 0.5, 30.0);
    let off: Vec<f32> = on.iter().map(|t| t + 30.0 / 128.0).collect(); // half a beat late
    let cfg = AnalysisConfig::default();
    let s_on = analyze_with_beats(&x, SR, &on, &cfg)
        .unwrap()
        .grid_stability;
    let s_off = analyze_with_beats(&x, SR, &off, &cfg)
        .unwrap()
        .grid_stability;
    assert!(s_on > 0.5, "on-beat stability {s_on}");
    assert!(s_off < s_on - 0.3, "off-beat {s_off}, on-beat {s_on}");
}

#[test]
fn key_matches_analyze_audio() {
    let x = click_track(126.0, 0.0, 20.0);
    let cfg = AnalysisConfig::default();
    let full = analyze_audio(&x, SR, &cfg).unwrap();
    let r = analyze_with_beats(&x, SR, &beats(126.0, 0.0, 20.0), &cfg).unwrap();
    assert_eq!(r.key, full.key);
    assert_eq!(r.key_confidence, full.key_confidence);
    assert_eq!(r.key_clarity, full.key_clarity);
}

#[test]
fn invalid_beats_are_invalid_input() {
    let x = click_track(120.0, 0.0, 10.0);
    let cfg = AnalysisConfig::default();
    let invalid = |b: &[f32]| {
        matches!(
            analyze_with_beats(&x, SR, b, &cfg),
            Err(AnalysisError::InvalidInput(_))
        )
    };
    assert!(invalid(&[]));
    assert!(invalid(&[1.0]));
    assert!(invalid(&[1.0, 1.0, 2.0])); // not strictly increasing
    assert!(invalid(&[2.0, 1.0]));
    assert!(invalid(&[-0.5, 0.5]));
    assert!(invalid(&[0.5, f32::NAN]));
}

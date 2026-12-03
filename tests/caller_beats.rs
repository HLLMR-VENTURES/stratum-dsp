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
        let gain = if n.is_multiple_of(4) { 0.9 } else { other_gain };
        add_click(&mut x, t, gain);
        t += period;
        n += 1;
    }
    x
}

/// Adds a click with `gain` at `t` seconds.
fn add_click(x: &mut [f32], t: f64, gain: f32) {
    let s0 = (t * SR as f64).round() as usize;
    for i in 0..2000 {
        if let Some(s) = x.get_mut(s0 + i) {
            let env = (-(i as f32) / 300.0).exp();
            // Low-pitched click so the downbeat shows in the low band.
            *s += gain * env * ((i as f32) * 0.02).sin();
        }
    }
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
    // Clicks only on every 4th beat from 0.5 s: 0.5 s, 2.5 s, 4.5 s and so on. The caller's
    // grid starts at 1.5 s, so its beat 2 (2.5 s) is the first downbeat. Phase 2 is neither
    // the fallback (0) nor what a tie gives (3).
    //
    // A click on every beat would not do. Almost every frame of the low band is 0, so its
    // 95th percentile is a small onset value. The low band is divided by that and clipped
    // to 1.0, so every click's peak reads 1.0, loud or soft, and the phase is a tie.
    let x = clicks(120.0, 0.5, 30.0, 0.0);
    let b = beats(120.0, 1.5, 30.0);
    let r = analyze_with_beats(&x, SR, &b, &AnalysisConfig::default()).unwrap();
    let expected: Vec<f32> = b.iter().skip(2).step_by(4).copied().collect();
    assert_eq!(r.beat_grid.downbeats, expected);
    assert_eq!(r.beat_grid.bars, expected);
}

#[test]
fn downbeats_with_leading_silence_and_beats_before_the_audio() {
    // 3 s of digital silence, then a quiet steady tone, so the trimmed audio starts near
    // 3 s. Clicks on beats 7, 11, 15 and so on of a 120 BPM grid from 0 s. Beats 0 to 5 fall
    // before the audio, so the first beat inside is beat 6 and the phase found among the
    // beats inside is 1. Mapped back to the caller's list, the downbeats are beats 3, 7, 11.
    let total_s = 30.0;
    let total = (SR as f32 * total_s) as usize;
    let silence = 3 * SR as usize;
    let mut x = vec![0.0f32; total];
    for (i, s) in x.iter_mut().enumerate().skip(silence) {
        *s = 0.05 * (2.0 * std::f32::consts::PI * 3000.0 * i as f32 / SR as f32).sin();
    }
    let b = beats(120.0, 0.0, total_s);
    for &t in b.iter().skip(7).step_by(4) {
        add_click(&mut x, f64::from(t), 0.9);
    }
    let r = analyze_with_beats(&x, SR, &b, &AnalysisConfig::default()).unwrap();
    let trim_offset = total_s - r.metadata.duration_seconds;
    assert!(
        (2.5..=3.0).contains(&trim_offset),
        "trimmed audio starts at {trim_offset} s; metadata {:?}",
        r.metadata
    );
    let expected: Vec<f32> = b.iter().skip(3).step_by(4).copied().collect();
    assert_eq!(r.beat_grid.beats, b);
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
    assert!(invalid(&[0.0, f32::from_bits(1)])); // infinite BPM
    assert!(invalid(&[1.0, 1.0000001])); // about 5e8 BPM
}

#[test]
fn bpm_is_the_true_median() {
    // Intervals 0.5, 0.5, 0.6, 0.6: the median is 0.55 s, so 60 / 0.55 = 109.09 BPM.
    let x = click_track(120.0, 0.0, 5.0);
    let b = [0.5, 1.0, 1.5, 2.1, 2.7];
    let r = analyze_with_beats(&x, SR, &b, &AnalysisConfig::default()).unwrap();
    assert!((r.bpm - 60.0 / 0.55).abs() < 0.01, "bpm = {}", r.bpm);
}

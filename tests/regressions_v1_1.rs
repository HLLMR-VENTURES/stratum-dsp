//! Regression tests for bugs fixed in v1.1.
//!
//! All signals are synthesized in-process so the tests are deterministic and need no fixtures.

use stratum_dsp::{analyze_audio, AnalysisConfig, AnalysisError};

const SR: u32 = 44_100;

/// Synthesize a click track: short decaying 1.3 kHz bursts at `bpm`, starting at `start_s`.
fn click_track(bpm: f32, start_s: f32, total_s: f32) -> Vec<f32> {
    let total = (SR as f32 * total_s) as usize;
    let mut x = vec![0.0f32; total];
    let period = 60.0 / bpm as f64;
    let mut t = start_s as f64;
    while t < total_s as f64 {
        let s0 = (t * SR as f64).round() as usize;
        for i in 0..2000 {
            if s0 + i < total {
                let env = (-(i as f32) / 300.0).exp();
                x[s0 + i] += 0.8 * env * ((i as f32) * 0.3).sin();
            }
        }
        t += period;
    }
    x
}

/// Regression (issue #1 / v1.1): the autocorrelation tempogram truncated the beat period to a
/// whole number of novelty frames, so a clean 128 BPM click track read as 127.0 and a 140 BPM
/// track as 139.85. BPM must now be precise to a few hundredths on steady material.
#[test]
fn steady_click_tracks_report_precise_bpm() {
    for &bpm in &[120.0f32, 124.5, 128.0, 130.0, 140.0, 150.0] {
        let x = click_track(bpm, 0.0, 40.0);
        let r = analyze_audio(&x, SR, &AnalysisConfig::default()).unwrap();
        assert!(
            (r.bpm - bpm).abs() <= 0.05,
            "true {:.2} BPM, detected {:.3}",
            bpm,
            r.bpm
        );
    }
}

/// Regression (v1.1): leading silence was trimmed before beat tracking, but the beat times were
/// never shifted back, so every beat was early by the length of the trimmed silence.
#[test]
fn beat_grid_times_are_relative_to_original_audio_after_silence_trim() {
    let lead = 3.0f32;
    let bpm = 128.0f32;
    let x = click_track(bpm, lead, 40.0);
    let r = analyze_audio(&x, SR, &AnalysisConfig::default()).unwrap();

    let first = *r
        .beat_grid
        .beats
        .first()
        .expect("beat grid should not be empty");
    assert!(
        first >= lead - 0.05,
        "first beat at {:.3}s, but audio is silent until {:.3}s",
        first,
        lead
    );

    // Every reported beat should sit on a click (within 10 ms).
    let period = 60.0 / bpm;
    for &b in r.beat_grid.beats.iter().take(16) {
        let k = ((b - lead) / period).round();
        let err = (b - (lead + k * period)).abs();
        assert!(
            err <= 0.010,
            "beat at {:.3}s is {:.1} ms off the click grid",
            b,
            err * 1000.0
        );
    }
}

/// Regression (v1.1): onsets were time-stamped at the start of the analysis frame in which the
/// transient first appeared, so every beat was ~35 ms early (frame_size - hop_size samples).
#[test]
fn beat_grid_is_phase_aligned_to_transients() {
    for &(bpm, lead) in &[
        (120.0f32, 0.0f32),
        (128.0, 0.0),
        (140.0, 0.0),
        (126.0, 1.37),
    ] {
        let x = click_track(bpm, lead, 40.0);
        let r = analyze_audio(&x, SR, &AnalysisConfig::default()).unwrap();
        assert!(!r.beat_grid.beats.is_empty());
        let period = 60.0 / bpm;
        for &b in r.beat_grid.beats.iter() {
            let k = ((b - lead) / period).round();
            let err = b - (lead + k * period);
            assert!(
                err.abs() <= 0.010,
                "{} BPM, lead {}s: beat at {:.3}s is {:+.1} ms off the click grid",
                bpm,
                lead,
                b,
                err * 1000.0
            );
        }
    }
}

#[test]
fn non_finite_samples_are_rejected_not_panicking() {
    let mut x = click_track(128.0, 0.0, 20.0);
    x[SR as usize * 5] = f32::NAN;
    x[SR as usize * 6] = f32::INFINITY;
    match analyze_audio(&x, SR, &AnalysisConfig::default()) {
        Err(AnalysisError::InvalidInput(_)) => {}
        other => panic!(
            "expected InvalidInput for non-finite samples, got {:?}",
            other.map(|r| r.bpm)
        ),
    }
}

/// `algorithm_version` was hard-coded to "0.1.0-alpha" in v1.0.0.
#[test]
fn algorithm_version_matches_crate_version() {
    let x = click_track(128.0, 0.0, 10.0);
    let r = analyze_audio(&x, SR, &AnalysisConfig::default()).unwrap();
    assert_eq!(r.metadata.algorithm_version, env!("CARGO_PKG_VERSION"));
}

//! `waveform_overview`: per-point peak, RMS and three-band RMS.

use stratum_dsp::{waveform_overview, AnalysisError};

const SR: u32 = 44_100;

fn sine(freq_hz: f32, amplitude: f32, seconds: f32) -> Vec<f32> {
    let n = (SR as f32 * seconds) as usize;
    (0..n)
        .map(|i| amplitude * (2.0 * std::f32::consts::PI * freq_hz * i as f32 / SR as f32).sin())
        .collect()
}

#[test]
fn peak_and_rms_of_a_sine() {
    let w = waveform_overview(&sine(440.0, 0.5, 1.0), SR, 10).unwrap();
    assert_eq!(w.peak.len(), 10);
    assert_eq!(w.rms.len(), 10);
    assert!((w.seconds_per_point - 0.1).abs() < 1e-9);
    for p in 0..10 {
        assert!((w.peak[p] - 0.5).abs() < 0.01, "peak[{p}] = {}", w.peak[p]);
        assert!(
            (w.rms[p] - 0.5 / 2f32.sqrt()).abs() < 0.01,
            "rms[{p}] = {}",
            w.rms[p]
        );
    }
}

#[test]
fn each_band_holds_its_own_frequencies() {
    // Skip point 0: the filters settle during the first few milliseconds.
    for &(freq, band) in &[(60.0f32, 0usize), (900.0, 1), (8000.0, 2)] {
        let w = waveform_overview(&sine(freq, 0.5, 1.0), SR, 10).unwrap();
        let bands = [&w.low, &w.mid, &w.high];
        for p in 1..10 {
            let own = bands[band][p];
            for (other, values) in bands.iter().enumerate() {
                if other != band {
                    assert!(
                        own > 5.0 * values[p],
                        "{freq} Hz, point {p}: band {band} = {own}, band {other} = {}",
                        values[p]
                    );
                }
            }
        }
    }
}

#[test]
fn silence_is_all_zero() {
    let w = waveform_overview(&vec![0.0; 44_100], SR, 100).unwrap();
    for v in [&w.peak, &w.rms, &w.low, &w.mid, &w.high] {
        assert!(v.iter().all(|&x| x == 0.0));
    }
}

#[test]
fn points_cover_every_sample() {
    // 7 samples over 3 points: 2, 2 and 3 samples. The loud sample is the last one.
    let mut x = vec![0.0f32; 7];
    x[6] = 1.0;
    let w = waveform_overview(&x, 8_000, 3).unwrap();
    assert_eq!(w.peak, vec![0.0, 0.0, 1.0]);
    // One point per sample is allowed.
    assert_eq!(waveform_overview(&x, 8_000, 7).unwrap().peak.len(), 7);
}

#[test]
fn invalid_input_is_an_error() {
    let x = vec![0.1f32; 100];
    let invalid = |r: Result<_, AnalysisError>| matches!(r, Err(AnalysisError::InvalidInput(_)));
    assert!(invalid(waveform_overview(&[], SR, 1)));
    assert!(invalid(waveform_overview(&x, SR, 0)));
    assert!(invalid(waveform_overview(&x, SR, 101)));
    assert!(invalid(waveform_overview(&x, 4_000, 10)));
    let mut nan = x.clone();
    nan[50] = f32::NAN;
    assert!(invalid(waveform_overview(&nan, SR, 10)));
}

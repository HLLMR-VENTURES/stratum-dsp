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
    assert!(invalid(waveform_overview(&x, 7_999, 10)));
    assert!(waveform_overview(&x, 8_000, 10).is_ok());
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut y = x.clone();
        y[50] = bad;
        assert!(invalid(waveform_overview(&y, SR, 10)), "{bad}");
    }
}

#[test]
fn crossovers_are_at_200_hz_and_2_khz() {
    // At a crossover frequency both neighbouring bands are 6 dB down: RMS 0.25 / √2 for a
    // 0.5-amplitude sine. Point 0 is skipped while the filters settle.
    let expected = 0.25 / 2f32.sqrt();
    // The crossover at `freq` sits between bands `below` and `below + 1`.
    for (freq, below) in [(200.0f32, 0usize), (2000.0, 1)] {
        let w = waveform_overview(&sine(freq, 0.5, 1.0), SR, 10).unwrap();
        let bands = [("low", &w.low), ("mid", &w.mid), ("high", &w.high)];
        for (name, values) in &bands[below..below + 2] {
            for p in 1..10 {
                let v = values[p];
                assert!(
                    (v / expected - 1.0).abs() < 0.03,
                    "{freq} Hz, point {p}: {name} = {v}, expected {expected}"
                );
            }
        }
    }
}

#[test]
fn filters_run_across_points() {
    // The filters keep their state from one point to the next, so splitting the input into
    // points must not change the total energy of any band.
    let n = 44_100;
    let mut state = 1u32;
    let noise: Vec<f32> = (0..n)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        })
        .collect();
    let whole = waveform_overview(&noise, SR, 1).unwrap();
    let points = 997;
    let split = waveform_overview(&noise, SR, points).unwrap();
    let combine = |values: &[f32]| {
        let sum: f64 = (0..points)
            .map(|p| {
                let len = (p + 1) * n / points - p * n / points;
                f64::from(values[p]).powi(2) * len as f64
            })
            .sum();
        (sum / n as f64).sqrt()
    };
    for (name, one, many) in [
        ("rms", &whole.rms, &split.rms),
        ("low", &whole.low, &split.low),
        ("mid", &whole.mid, &split.mid),
        ("high", &whole.high, &split.high),
    ] {
        let expected = f64::from(one[0]);
        let got = combine(many);
        assert!(
            (got / expected - 1.0).abs() < 1e-4,
            "{name}: one point {expected}, {points} points combined {got}"
        );
    }
}

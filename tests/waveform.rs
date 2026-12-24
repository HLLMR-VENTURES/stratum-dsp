//! `waveform_overview` and `waveform_overview_with_bands`: per-point peak, RMS and three-band RMS.

use stratum_dsp::{
    waveform_overview, waveform_overview_with_bands, AnalysisError, FrequencyBand, WaveformBands,
};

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
    let noise = noise(n);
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

fn bands(low: FrequencyBand, mid: FrequencyBand, high: FrequencyBand) -> WaveformBands {
    let mut bands = WaveformBands::default();
    bands.low = low;
    bands.mid = mid;
    bands.high = high;
    bands
}

/// Overlapping mid and high bands, and a gap between low and mid.
fn overlapping() -> WaveformBands {
    bands(
        FrequencyBand::below(100.0),
        FrequencyBand::between(300.0, 3000.0),
        FrequencyBand::above(1500.0),
    )
}

/// Overlapping low and mid bands, a gap between mid and high, and an upper limit on high.
fn gapped() -> WaveformBands {
    bands(
        FrequencyBand::below(300.0),
        FrequencyBand::between(250.0, 1200.0),
        FrequencyBand::between(3000.0, 9000.0),
    )
}

/// Uniform noise in [-1.0, 1.0).
fn noise(n: usize) -> Vec<f32> {
    let mut state = 1u32;
    (0..n)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        })
        .collect()
}

#[test]
fn default_bands_give_the_same_overview() {
    let x = noise(20_000);
    let bands = WaveformBands::default();
    assert_eq!(bands.low, FrequencyBand::below(200.0));
    assert_eq!(bands.mid, FrequencyBand::between(200.0, 2000.0));
    assert_eq!(bands.high, FrequencyBand::above(2000.0));
    assert_eq!(
        waveform_overview_with_bands(&x, SR, 100, &bands).unwrap(),
        waveform_overview(&x, SR, 100).unwrap()
    );
}

#[test]
fn default_overview_matches_2_2_0() {
    // Values from stratum-dsp 2.2.0, before the bands could be configured.
    let x = noise(20_000);
    for (sample_rate, low, mid, high) in [
        (
            44_100,
            [0.049883667f32, 0.056030136, 0.0519569],
            [0.14898562f32, 0.14069277, 0.14420606],
            [0.5403887f32, 0.5429126, 0.5420309],
        ),
        (
            192_000,
            [0.022241669, 0.026248747, 0.02303766],
            [0.068231836, 0.06951485, 0.072095945],
            [0.5704393, 0.5706127, 0.5702382],
        ),
    ] {
        let w = waveform_overview(&x, sample_rate, 3).unwrap();
        for (name, got, expected) in [
            ("rms", &w.rms, [0.5790022, 0.57889205, 0.5790307]),
            ("low", &w.low, low),
            ("mid", &w.mid, mid),
            ("high", &w.high, high),
        ] {
            for (g, e) in got.iter().zip(expected) {
                assert!(
                    (g / e - 1.0).abs() < 1e-5,
                    "{sample_rate} Hz, {name}: {got:?}, 2.2.0 gave {expected:?}"
                );
            }
        }
    }
}

#[test]
fn band_gains_match_the_filter_formula() {
    // Gain of a 4th-order Linkwitz-Riley filter made with the bilinear transform:
    // 1 / (1 + r^4) below the limit and r^4 / (1 + r^4) above it, where r is the ratio of the
    // warped frequencies.
    let gain = |band: &FrequencyBand, freq: f32, sample_rate: u32| {
        let warp = |f: f32| (std::f64::consts::PI * f64::from(f) / f64::from(sample_rate)).tan();
        let r4 = |limit: f32| (warp(freq) / warp(limit)).powi(4);
        band.min_hz.map_or(1.0, |f| r4(f) / (1.0 + r4(f)))
            * band.max_hz.map_or(1.0, |f| 1.0 / (1.0 + r4(f)))
    };
    let amplitude_rms = 0.5 / 2f64.sqrt();
    let frequencies = [
        50.0f32, 100.0, 170.0, 200.0, 275.0, 300.0, 700.0, 1200.0, 1900.0, 2000.0, 3000.0, 5000.0,
        9000.0, 15000.0,
    ];
    for sample_rate in [22_050u32, 44_100, 192_000] {
        for freq in frequencies {
            if freq >= sample_rate as f32 / 2.0 {
                continue;
            }
            let x: Vec<f32> = (0..sample_rate)
                .map(|i| {
                    let t = f64::from(i) / f64::from(sample_rate);
                    (0.5 * (2.0 * std::f64::consts::PI * f64::from(freq) * t).sin()) as f32
                })
                .collect();
            for bands in [WaveformBands::default(), overlapping(), gapped()] {
                let w = waveform_overview_with_bands(&x, sample_rate, 10, &bands).unwrap();
                for (name, band, values) in [
                    ("low", &bands.low, &w.low),
                    ("mid", &bands.mid, &w.mid),
                    ("high", &bands.high, &w.high),
                ] {
                    let expected = gain(band, freq, sample_rate);
                    // Point 0 is skipped while the filters settle.
                    for (p, &value) in values.iter().enumerate().skip(1) {
                        let got = f64::from(value) / amplitude_rms;
                        assert!(
                            (got - expected).abs() < 0.005,
                            "{sample_rate} Hz audio, {name} {band:?} at {freq} Hz, point {p}: \
                             gain {got}, expected {expected}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn bands_do_not_affect_peak_rms_or_each_other() {
    let x = noise(20_000);
    let default = waveform_overview(&x, SR, 50).unwrap();
    let mut bands = WaveformBands::default();
    bands.mid = FrequencyBand::between(500.0, 900.0);
    let w = waveform_overview_with_bands(&x, SR, 50, &bands).unwrap();
    assert_eq!(w.seconds_per_point, default.seconds_per_point);
    assert_eq!(w.peak, default.peak);
    assert_eq!(w.rms, default.rms);
    assert_eq!(w.low, default.low);
    assert_eq!(w.high, default.high);
    assert_ne!(w.mid, default.mid);
}

#[test]
fn a_band_without_limits_is_the_rms() {
    let mut open = FrequencyBand::below(100.0);
    open.max_hz = None;
    let mut bands = WaveformBands::default();
    bands.low = open;
    let w = waveform_overview_with_bands(&noise(10_000), SR, 50, &bands).unwrap();
    assert_eq!(w.low, w.rms);
}

#[test]
fn invalid_bands_are_an_error() {
    let x = vec![0.1f32; 100];
    let nyquist = SR as f32 / 2.0;
    for bad in [
        FrequencyBand::below(0.0),
        FrequencyBand::below(-100.0),
        FrequencyBand::below(0.99),
        FrequencyBand::below(nyquist),
        FrequencyBand::below(f32::NAN),
        FrequencyBand::above(0.0),
        FrequencyBand::above(nyquist),
        FrequencyBand::above(f32::INFINITY),
        FrequencyBand::between(0.0, 300.0),
        FrequencyBand::between(300.0, 300.0),
        FrequencyBand::between(3000.0, 300.0),
        FrequencyBand::between(3000.0, 30_000.0),
        FrequencyBand::between(f32::NAN, 300.0),
    ] {
        for (name, set) in [
            (
                "low",
                (|b, v| b.low = v) as fn(&mut WaveformBands, FrequencyBand),
            ),
            ("mid", |b, v| b.mid = v),
            ("high", |b, v| b.high = v),
        ] {
            let mut bands = WaveformBands::default();
            set(&mut bands, bad);
            match waveform_overview_with_bands(&x, SR, 10, &bands) {
                Err(AnalysisError::InvalidInput(msg)) => {
                    assert!(msg.contains(name), "{name} {bad:?}: {msg}");
                }
                other => panic!("{name} {bad:?}: {other:?}"),
            }
        }
    }
    // 9 kHz fits below half of 44.1 kHz, but not below half of 16 kHz.
    assert!(waveform_overview_with_bands(&x, SR, 10, &gapped()).is_ok());
    assert!(waveform_overview_with_bands(&x, 16_000, 10, &gapped()).is_err());
}

#[test]
fn extreme_limits_stay_stable() {
    // The lowest and highest limits allowed put the filter poles closest to the unit circle.
    let x = noise(SR as usize * 20);
    let top = f32::from_bits((SR as f32 / 2.0).to_bits() - 1);
    let w = waveform_overview_with_bands(
        &x,
        SR,
        20,
        &bands(
            FrequencyBand::above(1.0),
            FrequencyBand::below(top),
            FrequencyBand::between(1.0, top),
        ),
    )
    .unwrap();
    for values in [&w.low, &w.mid, &w.high] {
        for (p, (&value, &rms)) in values.iter().zip(&w.rms).enumerate().skip(1) {
            assert!(
                (value / rms - 1.0).abs() < 0.01,
                "point {p}: {value} against RMS {rms}"
            );
        }
    }
}

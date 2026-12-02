//! The focused entry points must agree with `analyze_audio` on the same input and config.

use stratum_dsp::{analyze_audio, analyze_bpm, analyze_key, AnalysisConfig};

const SR: u32 = 44_100;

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

#[test]
fn analyze_bpm_matches_analyze_audio() {
    for &(bpm, lead) in &[(128.0f32, 0.0f32), (124.5, 2.5), (140.0, 0.0)] {
        let x = click_track(bpm, lead, 30.0);
        let full = analyze_audio(&x, SR, AnalysisConfig::default()).unwrap();
        let tempo = analyze_bpm(&x, SR, AnalysisConfig::default()).unwrap();
        assert_eq!(tempo.bpm, full.bpm);
        assert_eq!(tempo.bpm_confidence, full.bpm_confidence);
        assert_eq!(tempo.beat_grid.beats, full.beat_grid.beats);
        assert_eq!(tempo.beat_grid.downbeats, full.beat_grid.downbeats);
        assert_eq!(tempo.beat_grid.bars, full.beat_grid.bars);
        assert_eq!(tempo.grid_stability, full.grid_stability);
    }
}

fn load_fixture(name: &str) -> (Vec<f32>, u32) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let mut r = hound::WavReader::open(path).unwrap();
    let spec = r.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap()).collect(),
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>()
                .map(|s| s.unwrap() as f32 / max)
                .collect()
        }
    };
    let ch = spec.channels as usize;
    let mono = raw
        .chunks(ch)
        .map(|c| c.iter().sum::<f32>() / ch as f32)
        .collect();
    (mono, spec.sample_rate)
}

#[test]
fn analyze_key_matches_analyze_audio() {
    for name in ["cmajor_scale.wav", "128bpm_4bar.wav", "120bpm_4bar.wav"] {
        let (x, sr) = load_fixture(name);
        let full = analyze_audio(&x, sr, AnalysisConfig::default()).unwrap();
        let k = analyze_key(&x, sr, AnalysisConfig::default()).unwrap();
        assert_eq!(k.key, full.key, "{name}");
        assert_eq!(k.key_confidence, full.key_confidence, "{name}");
        assert_eq!(k.key_clarity, full.key_clarity, "{name}");
    }
}

#[test]
fn analyze_key_matches_analyze_audio_with_beat_synchronous_chroma() {
    let cfg = || AnalysisConfig {
        enable_key_beat_synchronous: true,
        ..AnalysisConfig::default()
    };
    let (x, sr) = load_fixture("128bpm_4bar.wav");
    let full = analyze_audio(&x, sr, cfg()).unwrap();
    let k = analyze_key(&x, sr, cfg()).unwrap();
    assert_eq!(k.key, full.key);
    assert_eq!(k.key_confidence, full.key_confidence);
    assert_eq!(k.key_clarity, full.key_clarity);
}

#[test]
fn invalid_hop_size_is_an_error_for_every_entry_point() {
    let cfg = || AnalysisConfig {
        hop_size: 0,
        ..AnalysisConfig::default()
    };
    let x = click_track(128.0, 0.0, 10.0);
    assert!(analyze_audio(&x, SR, cfg()).is_err());
    assert!(analyze_bpm(&x, SR, cfg()).is_err());
    assert!(analyze_key(&x, SR, cfg()).is_err());
}

fn sine(freq_hz: f32, amplitude: f32, seconds: f32, sr: u32) -> Vec<f32> {
    let n = (seconds * sr as f32) as usize;
    (0..n)
        .map(|i| amplitude * (2.0 * std::f32::consts::PI * freq_hz * i as f32 / sr as f32).sin())
        .collect()
}

// 1.3.0 review finding 1: input with no rhythm reported `bpm = min_bpm` (40.0) as a result.
// The documented contract is `bpm = 0.0` with an empty grid. (A long steady tone is not
// covered: its STFT magnitudes beat regularly against the hop size, which the tempogram reads
// as a weak rhythm. That needs an absolute novelty floor; see the 1.4.1 changelog.)
#[test]
fn input_without_rhythm_reports_no_tempo() {
    let inputs: [(&str, Vec<f32>); 2] = [
        ("DC at 0.5 for 10 s", vec![0.5f32; 10 * SR as usize]),
        (
            "440 Hz tone, 5,000 samples",
            sine(440.0, 0.5, 5_000.0 / SR as f32, SR),
        ),
    ];
    for (name, x) in inputs {
        let full = analyze_audio(&x, SR, AnalysisConfig::default()).unwrap();
        assert_eq!(full.bpm, 0.0, "{name}: analyze_audio bpm");
        assert_eq!(
            full.bpm_confidence, 0.0,
            "{name}: analyze_audio bpm_confidence"
        );
        assert!(full.beat_grid.beats.is_empty(), "{name}: beat grid");
        let tempo = analyze_bpm(&x, SR, AnalysisConfig::default()).unwrap();
        assert_eq!(tempo.bpm, 0.0, "{name}: analyze_bpm bpm");
    }
}

// 1.3.0 review findings 3 and 6: these configs hung, aborted on allocation, panicked or
// returned Ok. Each must be `InvalidInput` from every entry point.
#[test]
fn invalid_config_values_are_invalid_input_for_every_entry_point() {
    use stratum_dsp::AnalysisError;
    let bad: Vec<(&str, AnalysisConfig)> = vec![
        (
            "frame_size 0",
            AnalysisConfig {
                frame_size: 0,
                ..AnalysisConfig::default()
            },
        ),
        (
            "frame_size 1",
            AnalysisConfig {
                frame_size: 1,
                ..AnalysisConfig::default()
            },
        ),
        (
            "max_bpm NaN",
            AnalysisConfig {
                max_bpm: f32::NAN,
                ..AnalysisConfig::default()
            },
        ),
        (
            "min_bpm >= max_bpm",
            AnalysisConfig {
                min_bpm: 200.0,
                max_bpm: 100.0,
                ..AnalysisConfig::default()
            },
        ),
        (
            "min_bpm 0",
            AnalysisConfig {
                min_bpm: 0.0,
                ..AnalysisConfig::default()
            },
        ),
        (
            "bpm_resolution 1e-7 (below f32 precision)",
            AnalysisConfig {
                bpm_resolution: 1e-7,
                ..AnalysisConfig::default()
            },
        ),
        (
            "bpm_resolution 1e-4 (absurd candidate count)",
            AnalysisConfig {
                bpm_resolution: 1e-4,
                ..AnalysisConfig::default()
            },
        ),
        (
            "bpm_resolution 0",
            AnalysisConfig {
                bpm_resolution: 0.0,
                ..AnalysisConfig::default()
            },
        ),
    ];
    let x = click_track(128.0, 0.0, 5.0);
    for (name, cfg) in bad {
        let is_invalid =
            |r: Result<(), AnalysisError>| matches!(r, Err(AnalysisError::InvalidInput(_)));
        assert!(
            is_invalid(analyze_audio(&x, SR, cfg.clone()).map(|_| ())),
            "{name}: analyze_audio"
        );
        assert!(
            is_invalid(analyze_bpm(&x, SR, cfg.clone()).map(|_| ())),
            "{name}: analyze_bpm"
        );
        assert!(
            is_invalid(analyze_key(&x, SR, cfg).map(|_| ())),
            "{name}: analyze_key"
        );
    }
}

// 1.3.0 review finding 7: `f32::clamp(min, max)` panicked when a fixed lower cutoff was at or
// above Nyquist. These must return (Ok or Err), not panic.
#[test]
fn low_nyquist_does_not_panic() {
    // Default config, 50 Hz and 60 Hz sample rates (mel novelty fmin 30 Hz).
    for sr in [50u32, 60] {
        let x = sine(5.0, 0.5, 600.0, sr);
        let _ = analyze_bpm(&x, sr, AnalysisConfig::default());
    }
    // Mel novelty lower cutoff above Nyquist at 44.1 kHz.
    let cfg = AnalysisConfig {
        tempogram_mel_fmin_hz: 30_000.0,
        ..AnalysisConfig::default()
    };
    let _ = analyze_bpm(&click_track(128.0, 0.0, 10.0), SR, cfg);
    // Key HPSS (101 Hz floor) and tuning estimation (81 Hz floor) at low sample rates.
    for sr in [100u32, 150] {
        let x = sine(20.0, 0.5, 120.0, sr);
        let hpss = AnalysisConfig {
            enable_key_hpss_harmonic: true,
            ..AnalysisConfig::default()
        };
        let _ = analyze_key(&x, sr, hpss);
        let tuning = AnalysisConfig {
            enable_key_tuning_compensation: true,
            ..AnalysisConfig::default()
        };
        let _ = analyze_key(&x, sr, tuning);
    }
}

// 1.3.0 review finding 10: key detection was skipped when the input was shorter than the
// shared `frame_size`, even though the key STFT uses `key_stft_frame_size`.
#[test]
fn key_detection_is_gated_on_the_key_fft_size() {
    let cfg = AnalysisConfig {
        frame_size: 8192,
        enable_key_stft_override: true,
        key_stft_frame_size: 2048,
        enable_silence_trimming: false,
        ..AnalysisConfig::default()
    };
    let x = sine(440.0, 0.5, 4096.0 / SR as f32, SR);
    let k = analyze_key(&x, SR, cfg).unwrap();
    assert!(
        k.key_confidence > 0.0,
        "key detection was skipped: {:?} at {}",
        k.key,
        k.key_confidence
    );
}

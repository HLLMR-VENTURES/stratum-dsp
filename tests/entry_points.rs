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

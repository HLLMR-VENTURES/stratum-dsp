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
        let full = analyze_audio(&x, SR, &AnalysisConfig::default()).unwrap();
        let tempo = analyze_bpm(&x, SR, &AnalysisConfig::default()).unwrap();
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
        let full = analyze_audio(&x, sr, &AnalysisConfig::default()).unwrap();
        let k = analyze_key(&x, sr, &AnalysisConfig::default()).unwrap();
        assert_eq!(k.key, full.key, "{name}");
        assert_eq!(k.key_confidence, full.key_confidence, "{name}");
        assert_eq!(k.key_clarity, full.key_clarity, "{name}");
    }
}

#[test]
fn invalid_hop_size_is_an_error_for_every_entry_point() {
    let mut cfg = AnalysisConfig::default();
    cfg.hop_size = 0;
    let x = click_track(128.0, 0.0, 10.0);
    assert!(analyze_audio(&x, SR, &cfg).is_err());
    assert!(analyze_bpm(&x, SR, &cfg).is_err());
    assert!(analyze_key(&x, SR, &cfg).is_err());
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
        let full = analyze_audio(&x, SR, &AnalysisConfig::default()).unwrap();
        assert_eq!(full.bpm, 0.0, "{name}: analyze_audio bpm");
        assert_eq!(
            full.bpm_confidence, 0.0,
            "{name}: analyze_audio bpm_confidence"
        );
        assert!(full.beat_grid.beats.is_empty(), "{name}: beat grid");
        let tempo = analyze_bpm(&x, SR, &AnalysisConfig::default()).unwrap();
        assert_eq!(tempo.bpm, 0.0, "{name}: analyze_bpm bpm");
    }
}

// 1.3.0 review findings 3 and 6: these configs hung, aborted on allocation, panicked or
// returned Ok. Each must be `InvalidInput` from every entry point.
#[test]
fn invalid_config_values_are_invalid_input_for_every_entry_point() {
    use stratum_dsp::AnalysisError;
    let with = |f: fn(&mut AnalysisConfig)| {
        let mut c = AnalysisConfig::default();
        f(&mut c);
        c
    };
    let bad: Vec<(&str, AnalysisConfig)> = vec![
        ("frame_size 0", with(|c| c.frame_size = 0)),
        ("frame_size 1", with(|c| c.frame_size = 1)),
        ("max_bpm NaN", with(|c| c.tempo.max_bpm = f32::NAN)),
        (
            "min_bpm >= max_bpm",
            with(|c| {
                c.tempo.min_bpm = 200.0;
                c.tempo.max_bpm = 100.0;
            }),
        ),
        ("min_bpm 0", with(|c| c.tempo.min_bpm = 0.0)),
        (
            "bpm_resolution 1e-7 (below f32 precision)",
            with(|c| c.tempo.bpm_resolution = 1e-7),
        ),
        (
            "bpm_resolution 1e-4 (absurd candidate count)",
            with(|c| c.tempo.bpm_resolution = 1e-4),
        ),
        ("bpm_resolution 0", with(|c| c.tempo.bpm_resolution = 0.0)),
    ];
    let x = click_track(128.0, 0.0, 5.0);
    for (name, cfg) in bad {
        let is_invalid =
            |r: Result<(), AnalysisError>| matches!(r, Err(AnalysisError::InvalidInput(_)));
        assert!(
            is_invalid(analyze_audio(&x, SR, &cfg).map(|_| ())),
            "{name}: analyze_audio"
        );
        assert!(
            is_invalid(analyze_bpm(&x, SR, &cfg).map(|_| ())),
            "{name}: analyze_bpm"
        );
        assert!(
            is_invalid(analyze_key(&x, SR, &cfg).map(|_| ())),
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
        let _ = analyze_bpm(&x, sr, &AnalysisConfig::default());
    }
    // Mel novelty lower cutoff above Nyquist at 44.1 kHz.
    let mut cfg = AnalysisConfig::default();
    cfg.tempo.tempogram.mel_fmin_hz = 30_000.0;
    let _ = analyze_bpm(&click_track(128.0, 0.0, 10.0), SR, &cfg);
    // Key detection through the key spectrogram path at very low sample rates.
    for sr in [100u32, 150] {
        let x = sine(20.0, 0.5, 120.0, sr);
        let _ = analyze_key(&x, sr, &AnalysisConfig::default());
    }
}

// 1.3.0 review finding 10: key detection was skipped when the input was shorter than the
// shared `frame_size`, even though the key STFT uses `key.stft_frame_size`.
#[test]
fn key_detection_is_gated_on_the_key_fft_size() {
    let mut cfg = AnalysisConfig::default();
    cfg.frame_size = 8192;
    cfg.key.stft_override = true;
    cfg.key.stft_frame_size = 2048;
    cfg.preprocess.trim_silence = false;
    let x = sine(440.0, 0.5, 4096.0 / SR as f32, SR);
    let k = analyze_key(&x, SR, &cfg).unwrap();
    assert!(
        k.key_confidence > 0.0,
        "key detection was skipped: {:?} at {}",
        k.key,
        k.key_confidence
    );
}

#[test]
fn no_key_is_none_not_c_major() {
    // 4,000 samples of a 440 Hz tone: not silent, but shorter than the 8,192-sample key FFT.
    // In 1.5.0 this returned Key::Major(0) with confidence 0.0 (checked 2026-12-02).
    let samples: Vec<f32> = (0..4_000)
        .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44_100.0).sin() * 0.5)
        .collect();
    let r = stratum_dsp::analyze_key(&samples, 44_100, &stratum_dsp::AnalysisConfig::default())
        .unwrap();
    assert_eq!(r.key, None);
    assert_eq!(r.key_confidence, 0.0);
}

#[test]
fn a_tonal_signal_has_a_key() {
    // A minor triad (A, C, E) for 10 s.
    let sr = 44_100;
    let samples: Vec<f32> = (0..sr * 10)
        .map(|i| {
            let t = i as f32 / sr as f32;
            [220.0f32, 261.63, 329.63]
                .iter()
                .map(|f| (2.0 * std::f32::consts::PI * f * t).sin() / 3.0)
                .sum()
        })
        .collect();
    let r = stratum_dsp::analyze_key(&samples, sr as u32, &stratum_dsp::AnalysisConfig::default())
        .unwrap();
    assert!(r.key.is_some());
}

fn click(bpm: f32, seconds: usize) -> Vec<f32> {
    let sr = 44_100usize;
    let period = (60.0 / bpm * sr as f32) as usize;
    (0..sr * seconds)
        .map(|i| if i % period < 441 { 0.8 } else { 0.0 })
        .collect()
}

#[test]
fn result_carries_its_confidence_unchanged_from_1_x() {
    use stratum_dsp::AnalysisFlag;
    let r = stratum_dsp::analyze_audio(
        &click(120.0, 20),
        44_100,
        &stratum_dsp::AnalysisConfig::default(),
    )
    .unwrap();
    // 1.5.0: compute_confidence on this result.
    assert!((r.confidence.bpm_confidence - 0.0282).abs() < 1e-3);
    assert!((r.confidence.key_confidence - 0.1781).abs() < 1e-3);
    assert!((r.confidence.grid_stability - 0.9978).abs() < 1e-3);
    assert!((r.confidence.overall_confidence - 0.3640).abs() < 1e-3);
    assert_eq!(
        r.confidence.flags,
        vec![AnalysisFlag::MultimodalBpm, AnalysisFlag::WeakTonality]
    );
    // And it is what compute_confidence returns.
    assert_eq!(r.confidence, stratum_dsp::compute_confidence(&r));
}

#[test]
fn methods_used_names_the_stages_that_ran() {
    let r = stratum_dsp::analyze_audio(
        &click(120.0, 20),
        44_100,
        &stratum_dsp::AnalysisConfig::default(),
    )
    .unwrap();
    let m = &r.metadata.methods_used;
    let has = |name: &str| m.iter().any(|s| s == name);
    // Both tempo estimators run on this input; the tempogram's estimate is the one used.
    assert!(has("legacy_tempo") && has("tempogram"));
    assert_eq!(
        r.metadata.tempo_diagnostics.selected,
        Some(stratum_dsp::TempoEstimator::Tempogram)
    );
    assert!(has("state_space_beats") && has("key_templates"));
    assert!(!has("energy_flux") && !has("chroma_extraction"));
    let c = r
        .metadata
        .onset_method_consensus
        .expect("consensus runs by default");
    assert!((0.0..=1.0).contains(&c));
}

#[test]
fn consensus_is_none_when_switched_off() {
    let mut cfg = stratum_dsp::AnalysisConfig::default();
    cfg.onset.consensus = false;
    let r = stratum_dsp::analyze_audio(&click(120.0, 20), 44_100, &cfg).unwrap();
    assert_eq!(r.metadata.onset_method_consensus, None);
}

#[test]
fn methods_used_names_chroma_when_hpcp_is_off() {
    let mut cfg = stratum_dsp::AnalysisConfig::default();
    cfg.key.hpcp = false;
    let r = stratum_dsp::analyze_audio(&click(120.0, 20), 44_100, &cfg).unwrap();
    let m = &r.metadata.methods_used;
    assert!(m.iter().any(|s| s == "chroma"), "{m:?}");
    assert!(!m.iter().any(|s| s == "hpcp"), "{m:?}");
}

#[test]
fn no_tempo_and_no_key_report_no_estimator_beats_or_key() {
    // 4,000 samples of a 440 Hz tone: no rhythm, and shorter than the 8,192-sample key FFT.
    let samples: Vec<f32> = (0..4_000)
        .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 44_100.0).sin() * 0.5)
        .collect();
    let r = stratum_dsp::analyze_audio(&samples, 44_100, &stratum_dsp::AnalysisConfig::default())
        .unwrap();
    assert_eq!(r.bpm, 0.0);
    assert_eq!(r.key, None);
    assert_eq!(r.metadata.tempo_diagnostics.selected, None);
    let m = &r.metadata.methods_used;
    assert!(!m.iter().any(|s| s == "state_space_beats"), "{m:?}");
    assert!(!m.iter().any(|s| s == "key_templates"), "{m:?}");
}

/// Every public type is reachable from the crate root.
#[test]
fn root_exports() {
    use stratum_dsp::{
        AnalysisConfidence, AnalysisConfig, AnalysisError, AnalysisFlag, AnalysisMetadata,
        AnalysisResult, BeatGrid, DiagnosticsConfig, Key, KeyConfig, KeyResult, KeyType,
        LegacyTempoConfig, NormalizationMethod, OnsetConfig, PreprocessConfig, TemplateSet,
        TempoCandidateDebug, TempoConfig, TempoDiagnostics, TempoEstimator, TempoResult,
        TempogramConfig,
    };
    let _ = std::any::type_name::<(
        AnalysisConfidence,
        AnalysisConfig,
        AnalysisError,
        AnalysisFlag,
        AnalysisMetadata,
        AnalysisResult,
        BeatGrid,
        DiagnosticsConfig,
        Key,
        KeyConfig,
        KeyResult,
        KeyType,
        LegacyTempoConfig,
        NormalizationMethod,
        OnsetConfig,
        PreprocessConfig,
        TempoCandidateDebug,
        TempoConfig,
        TempoDiagnostics,
        TempoEstimator,
        TempoResult,
        TempogramConfig,
        TemplateSet,
    )>();
}

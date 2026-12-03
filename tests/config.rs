use stratum_dsp::{analyze_bpm, AnalysisConfig, AnalysisError};

fn invalid(c: &AnalysisConfig) -> bool {
    matches!(c.validate(), Err(AnalysisError::InvalidInput(_)))
}

#[test]
fn default_config_is_valid() {
    AnalysisConfig::default().validate().unwrap();
}

#[test]
fn groups_hold_the_1_x_defaults() {
    let c = AnalysisConfig::default();
    assert_eq!(c.tempo.min_bpm, 40.0);
    assert_eq!(c.tempo.max_bpm, 240.0);
    assert_eq!(c.frame_size, 2048);
    assert_eq!(c.hop_size, 512);
    assert!(c.preprocess.normalize && c.preprocess.trim_silence);
    assert!(c.tempo.tempogram.multi_resolution && c.key.hpcp);
}

#[test]
fn bad_values_are_rejected() {
    let mut c = AnalysisConfig::default();
    c.frame_size = 1;
    assert!(invalid(&c));

    let mut c = AnalysisConfig::default();
    c.hop_size = 0;
    assert!(invalid(&c));

    let mut c = AnalysisConfig::default();
    c.tempo.min_bpm = 300.0;
    assert!(invalid(&c));

    let mut c = AnalysisConfig::default();
    c.onset.threshold_percentile = 1.5;
    assert!(invalid(&c));

    let mut c = AnalysisConfig::default();
    c.onset.consensus_weights = [f32::NAN, 0.25, 0.25];
    assert!(invalid(&c));

    let mut c = AnalysisConfig::default();
    c.key.stft_frame_size = 1;
    assert!(invalid(&c));

    let mut c = AnalysisConfig::default();
    c.preprocess.silence_threshold_db = f32::INFINITY;
    assert!(invalid(&c));
}

#[test]
fn entry_points_validate_the_config() {
    let mut c = AnalysisConfig::default();
    c.hop_size = 0;
    let samples = vec![0.1f32; 44_100];
    assert!(matches!(
        analyze_bpm(&samples, 44_100, &c),
        Err(AnalysisError::InvalidInput(_))
    ));
}

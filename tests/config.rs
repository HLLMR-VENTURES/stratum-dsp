use stratum_dsp::{analyze_bpm, AnalysisConfig, AnalysisError};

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
fn bad_values_are_rejected_naming_the_field() {
    type Mutate = fn(&mut AnalysisConfig);
    let cases: Vec<(Mutate, &str)> = vec![
        (|c| c.frame_size = 1, "frame_size"),
        (|c| c.hop_size = 0, "hop_size"),
        (|c| c.key.stft_frame_size = 1, "key.stft_frame_size"),
        (|c| c.key.stft_hop_size = 0, "key.stft_hop_size"),
        (|c| c.tempo.min_bpm = 300.0, "tempo.max_bpm"),
        (|c| c.tempo.min_bpm = f32::NAN, "tempo.min_bpm"),
        (|c| c.tempo.max_bpm = c.tempo.min_bpm, "tempo.max_bpm"),
        (|c| c.tempo.bpm_resolution = 0.0, "tempo.bpm_resolution"),
        (
            |c| c.tempo.bpm_resolution = f32::NAN,
            "tempo.bpm_resolution",
        ),
        // More than 200,000 steps over 40-240 BPM.
        (|c| c.tempo.bpm_resolution = 1e-4, "tempo.bpm_resolution"),
        // Too small to change max_bpm (240) in f32.
        (|c| c.tempo.bpm_resolution = 1e-7, "tempo.bpm_resolution"),
        (
            |c| c.onset.threshold_percentile = 1.5,
            "onset.threshold_percentile",
        ),
        (
            |c| c.onset.threshold_percentile = -0.1,
            "onset.threshold_percentile",
        ),
        (
            |c| c.onset.consensus_weights[0] = f32::NAN,
            "onset.consensus_weights[0]",
        ),
        (
            |c| c.onset.consensus_weights[1] = -1.0,
            "onset.consensus_weights[1]",
        ),
        (
            |c| c.tempo.tempogram.band_w_low = f32::NAN,
            "tempo.tempogram.band_w_low",
        ),
        (
            |c| c.preprocess.silence_threshold_db = f32::INFINITY,
            "preprocess.silence_threshold_db",
        ),
        (
            |c| c.preprocess.silence_threshold_db = f32::NAN,
            "preprocess.silence_threshold_db",
        ),
    ];
    for (mutate, path) in cases {
        let mut c = AnalysisConfig::default();
        mutate(&mut c);
        match c.validate() {
            Err(AnalysisError::InvalidInput(msg)) => assert!(
                msg.contains(path),
                "expected the message to name `{path}`, got: {msg}"
            ),
            other => panic!("`{path}`: expected InvalidInput, got {other:?}"),
        }
    }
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

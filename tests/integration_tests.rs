//! Integration tests for audio analysis engine

use std::path::PathBuf;
use stratum_dsp::{analyze_audio, analyze_bpm, AnalysisConfig};

/// Load a WAV file and return (samples, sample_rate)
fn load_wav(path: &str) -> Result<(Vec<f32>, u32), Box<dyn std::error::Error>> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();

    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<Vec<_>, _>>()?,
        hound::SampleFormat::Int => {
            // i64: `1 << 31` overflows i32 and flipped the sign of 32-bit PCM (1.3.0 review
            // finding 20).
            let max_value = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|s| s as f32 / max_value))
                .collect::<Result<Vec<_>, _>>()?
        }
    };

    // Convert to mono if stereo
    let mono_samples = if spec.channels == 2 {
        samples
            .chunks(2)
            .map(|chunk| (chunk[0] + chunk[1]) / 2.0)
            .collect()
    } else {
        samples
    };

    Ok((mono_samples, spec.sample_rate))
}

fn fixture_path(filename: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(filename)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_analyze_120bpm_kick() {
        let path = fixture_path("120bpm_4bar.wav");
        let (samples, sample_rate) =
            load_wav(path.to_str().unwrap()).expect("Failed to load 120bpm_4bar.wav");

        let config = AnalysisConfig::default();
        let result =
            analyze_audio(&samples, sample_rate, &config).expect("Analysis should succeed");

        // Verify basic results
        assert!(result.metadata.duration_seconds > 7.0 && result.metadata.duration_seconds < 9.0);
        assert!(result.metadata.processing_time_ms > 0.0);
        assert_eq!(result.metadata.sample_rate, sample_rate);

        // Phase 1B: BPM detection should work
        // For fixed-tempo test fixtures, we can use tighter tolerance (±2 BPM)
        // Asserted, not just guarded: a failed detection must fail the test.
        assert!(result.bpm > 0.0, "BPM detection failed");
        assert!(!result.beat_grid.beats.is_empty(), "beat grid is empty");
        if result.bpm > 0.0 {
            assert!(
                (result.bpm - 120.0).abs() < 2.0,
                "BPM should be close to 120 (±2 BPM tolerance), got {:.2}",
                result.bpm
            );
            assert!(
                result.bpm_confidence > 0.0,
                "BPM confidence should be positive"
            );

            // Phase 1C: Beat tracking should work
            if !result.beat_grid.beats.is_empty() {
                assert!(
                    result.beat_grid.beats.len() >= 4,
                    "Should detect at least 4 beats for 4-bar track"
                );
                assert!(
                    result.grid_stability >= 0.0 && result.grid_stability <= 1.0,
                    "Grid stability should be in [0, 1]"
                );

                // Validate beat intervals (should be ~0.5s for 120 BPM)
                if result.beat_grid.beats.len() >= 2 {
                    let beat_interval = result.beat_grid.beats[1] - result.beat_grid.beats[0];
                    let expected_interval = 60.0 / 120.0; // 0.5s
                    assert!(
                        (beat_interval - expected_interval).abs() < 0.1,
                        "Beat interval should be ~0.5s for 120 BPM, got {:.3}s",
                        beat_interval
                    );
                }

                // Validate downbeats (should be every N beats depending on time signature)
                // For 4/4: ~2.0s, for 3/4: ~1.5s, for 6/8: ~3.0s
                if result.beat_grid.downbeats.len() >= 2 {
                    let bar_interval =
                        result.beat_grid.downbeats[1] - result.beat_grid.downbeats[0];
                    // Accept any reasonable bar interval (1.0s to 4.0s)
                    assert!(
                        (1.0..=4.0).contains(&bar_interval),
                        "Bar interval should be reasonable (1.0-4.0s), got {:.3}s",
                        bar_interval
                    );
                }

                // Phase 1C Enhanced: Variable tempo and time signature detection
                println!("120 BPM test: BPM={:.2}, confidence={:.3}, {} beats, {} downbeats, stability={:.3}, duration={:.2}s, processing={:.2}ms",
                         result.bpm, result.bpm_confidence, result.beat_grid.beats.len(),
                         result.beat_grid.downbeats.len(), result.grid_stability,
                         result.metadata.duration_seconds, result.metadata.processing_time_ms);
                // Note: Variable tempo and time signature detection are now integrated
            } else {
                println!("120 BPM test: BPM={:.2}, confidence={:.3}, but beat grid is empty, duration={:.2}s, processing={:.2}ms", 
                         result.bpm, result.bpm_confidence, result.metadata.duration_seconds, result.metadata.processing_time_ms);
            }
        } else {
            println!(
                "120 BPM test: BPM detection failed, duration={:.2}s, processing={:.2}ms",
                result.metadata.duration_seconds, result.metadata.processing_time_ms
            );
        }
    }

    #[test]
    fn test_analyze_128bpm_kick() {
        let path = fixture_path("128bpm_4bar.wav");
        let (samples, sample_rate) =
            load_wav(path.to_str().unwrap()).expect("Failed to load 128bpm_4bar.wav");

        let config = AnalysisConfig::default();
        let result =
            analyze_audio(&samples, sample_rate, &config).expect("Analysis should succeed");

        // Verify basic results
        assert!(result.metadata.duration_seconds > 7.0 && result.metadata.duration_seconds < 8.0);
        assert!(result.metadata.processing_time_ms > 0.0);

        // Phase 1B: BPM detection should work
        // For fixed-tempo test fixtures, we can use tighter tolerance (±2 BPM)
        // Asserted, not just guarded: a failed detection must fail the test.
        assert!(result.bpm > 0.0, "BPM detection failed");
        assert!(!result.beat_grid.beats.is_empty(), "beat grid is empty");
        if result.bpm > 0.0 {
            assert!(
                (result.bpm - 128.0).abs() <= 2.0,
                "BPM should be close to 128 (±2 BPM tolerance), got {:.2}",
                result.bpm
            );
            assert!(
                result.bpm_confidence > 0.0,
                "BPM confidence should be positive"
            );

            // Phase 1C: Beat tracking should work
            if !result.beat_grid.beats.is_empty() {
                assert!(
                    result.beat_grid.beats.len() >= 4,
                    "Should detect at least 4 beats for 4-bar track"
                );
                assert!(
                    result.grid_stability >= 0.0 && result.grid_stability <= 1.0,
                    "Grid stability should be in [0, 1]"
                );

                // Validate beat intervals (should be ~0.469s for 128 BPM)
                if result.beat_grid.beats.len() >= 2 {
                    let beat_interval = result.beat_grid.beats[1] - result.beat_grid.beats[0];
                    let expected_interval = 60.0 / 128.0; // ~0.469s
                    assert!(
                        (beat_interval - expected_interval).abs() < 0.1,
                        "Beat interval should be ~{:.3}s for 128 BPM, got {:.3}s",
                        expected_interval,
                        beat_interval
                    );
                }

                println!("128 BPM test: BPM={:.2}, confidence={:.3}, {} beats, {} downbeats, stability={:.3}, duration={:.2}s, processing={:.2}ms", 
                         result.bpm, result.bpm_confidence, result.beat_grid.beats.len(),
                         result.beat_grid.downbeats.len(), result.grid_stability,
                         result.metadata.duration_seconds, result.metadata.processing_time_ms);
            } else {
                println!("128 BPM test: BPM={:.2}, confidence={:.3}, but beat grid is empty, duration={:.2}s, processing={:.2}ms", 
                         result.bpm, result.bpm_confidence, result.metadata.duration_seconds, result.metadata.processing_time_ms);
            }
        } else {
            println!(
                "128 BPM test: BPM detection failed, duration={:.2}s, processing={:.2}ms",
                result.metadata.duration_seconds, result.metadata.processing_time_ms
            );
        }
    }

    #[test]
    fn test_analyze_cmajor_scale() {
        let path = fixture_path("cmajor_scale.wav");
        let (samples, sample_rate) =
            load_wav(path.to_str().unwrap()).expect("Failed to load cmajor_scale.wav");

        let config = AnalysisConfig::default();
        let result =
            analyze_audio(&samples, sample_rate, &config).expect("Analysis should succeed");

        // Verify basic results
        assert!(result.metadata.duration_seconds > 3.0 && result.metadata.duration_seconds < 5.0);

        // Phase 1D: Key detection should work
        // C major scale should be detected as C major (Key::Major(0))
        use stratum_dsp::Key;
        // Asserted, not just guarded: a failed or wrong detection must fail the test.
        assert!(result.key_confidence > 0.0, "key detection failed");
        if result.key_confidence > 0.0 {
            // For a C major scale, we expect C major to be detected
            assert!(
                result.key == Some(Key::Major(0)),
                "C major scale should be detected as C major (Key::Major(0)), got {:?} with confidence {:.3}",
                result.key, result.key_confidence
            );
            assert!(
                result.key_confidence >= 0.0 && result.key_confidence <= 1.0,
                "Key confidence should be in [0, 1], got {:.3}",
                result.key_confidence
            );

            // Key clarity should be reasonable for a tonal scale
            // Note: key_clarity is not in AnalysisResult yet, but we can check if it's computed
            println!("C major scale test: key={:?} ({}), confidence={:.3}, duration={:.2}s, processing={:.2}ms",
                     result.key, result.key.map(|k| k.name()).unwrap_or_default(), result.key_confidence,
                     result.metadata.duration_seconds, result.metadata.processing_time_ms);
        } else {
            println!("C major scale test: Key detection failed or low confidence, duration={:.2}s, processing={:.2}ms",
                     result.metadata.duration_seconds, result.metadata.processing_time_ms);
        }
    }

    #[test]
    fn test_silence_detection_and_trimming() {
        let path = fixture_path("mixed_silence.wav");
        let (samples, sample_rate) =
            load_wav(path.to_str().unwrap()).expect("Failed to load mixed_silence.wav");

        // Original duration should be ~15 seconds (5s silence + 5s audio + 5s silence)
        let original_duration = samples.len() as f32 / sample_rate as f32;
        assert!(original_duration > 14.0 && original_duration < 16.0);

        let config = AnalysisConfig::default();
        let result =
            analyze_audio(&samples, sample_rate, &config).expect("Analysis should succeed");

        // After silence trimming, duration should be ~5 seconds (just the audio content)
        // The analyze_audio function trims silence, so metadata.duration_seconds should reflect trimmed length
        assert!(
            result.metadata.duration_seconds > 4.0 && result.metadata.duration_seconds < 6.0,
            "Expected trimmed duration ~5s, got {:.2}s",
            result.metadata.duration_seconds
        );

        println!(
            "Silence trimming test: original={:.2}s, trimmed={:.2}s",
            original_duration, result.metadata.duration_seconds
        );
    }

    /// A steady tone has no rhythm: no tempo (bpm 0.0), not the lowest BPM in range. Until
    /// 2.2.0 it got 40.0 (`min_bpm`), from a tempogram with no periodicity in it.
    #[test]
    fn test_steady_tone_has_no_tempo() {
        let path = fixture_path("mixed_silence.wav");
        let (samples, sample_rate) =
            load_wav(path.to_str().unwrap()).expect("Failed to load mixed_silence.wav");
        let config = AnalysisConfig::default();

        let result =
            analyze_audio(&samples, sample_rate, &config).expect("Analysis should succeed");
        assert_eq!(result.bpm, 0.0, "a steady tone has no tempo");
        assert_eq!(result.bpm_confidence, 0.0);
        assert!(result.beat_grid.beats.is_empty());
        assert!(result.key.is_some(), "the key is still detected");
        assert!(result
            .metadata
            .confidence_warnings
            .iter()
            .any(|w| w.starts_with("BPM detection failed")));

        let tempo = analyze_bpm(&samples, sample_rate, &config).expect("Analysis should succeed");
        assert_eq!(tempo.bpm, 0.0);
        assert_eq!(tempo.bpm_confidence, 0.0);
        assert!(tempo.beat_grid.beats.is_empty());
    }

    /// The no-tempo rule needs the audio to have no periodicity, not a tempo at the range
    /// floor: a click every 1.5 s is 40 BPM (`min_bpm`), with a beat grid.
    #[test]
    fn test_40_bpm_clicks_are_still_40_bpm() {
        let sample_rate = 44_100u32;
        let period = (sample_rate as f32 * 1.5) as usize;
        let samples: Vec<f32> = (0..sample_rate as usize * 20)
            .map(|i| {
                let k = i % period;
                if k < 2000 {
                    0.8 * (-(k as f32) / 300.0).exp() * (k as f32 * 0.3).sin()
                } else {
                    0.0
                }
            })
            .collect();
        let result = analyze_audio(&samples, sample_rate, &AnalysisConfig::default())
            .expect("Analysis should succeed");
        assert!((result.bpm - 40.0).abs() < 0.5, "got {} BPM", result.bpm);
        assert!(!result.beat_grid.beats.is_empty());
    }

    #[test]
    fn test_analyze_audio_placeholder() {
        // Test with silence (edge case)
        let samples = vec![0.0f32; 44100 * 30]; // 30 seconds of silence
        let config = AnalysisConfig::default();

        // This should fail because audio is entirely silent after trimming
        let result = analyze_audio(&samples, 44100, &config);
        assert!(result.is_err(), "Silent audio should return error");

        if let Err(e) = result {
            assert!(
                e.to_string().contains("silent"),
                "Error should mention silence: {}",
                e
            );
        }
    }
}

// 1.3.0 review finding 20: 32-bit integer PCM decoded with flipped sign.
#[test]
fn load_wav_decodes_32_bit_pcm_with_the_right_sign() {
    let dir = std::env::temp_dir().join(format!("stratum_dsp_it_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pcm32.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 44_100,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    w.write_sample(i32::MAX / 2).unwrap();
    w.write_sample(i32::MIN / 2).unwrap();
    w.finalize().unwrap();
    let (x, _) = load_wav(path.to_str().unwrap()).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert!((x[0] - 0.5).abs() < 1e-6, "{}", x[0]);
    assert!((x[1] + 0.5).abs() < 1e-6, "{}", x[1]);
}

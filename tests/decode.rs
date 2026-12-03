//! `decode_file` and `analyze_file` (feature `decode`).
#![cfg(feature = "decode")]

use std::path::{Path, PathBuf};
use stratum_dsp::{analyze_audio, analyze_file, decode_file, AnalysisConfig, AnalysisError};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// The fixture read with `hound`, downmixed by averaging channels.
fn hound_mono(path: &Path) -> (Vec<f32>, u32) {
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

/// A file path in the system temp directory, unique to this test.
fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("stratum-dsp-{}-{name}", std::process::id()))
}

#[test]
fn decodes_a_wav_fixture_like_hound() {
    let path = fixture("120bpm_4bar.wav");
    let audio = decode_file(&path).unwrap();
    let (want, sr) = hound_mono(&path);
    assert_eq!(audio.sample_rate, sr);
    assert_eq!(audio.samples.len(), want.len());
    let max_diff = audio
        .samples
        .iter()
        .zip(&want)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(max_diff < 1e-6, "max difference {max_diff}");
}

#[test]
fn averages_the_channels() {
    let path = temp_path("stereo.wav");
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    for _ in 0..4_800 {
        w.write_sample(0.5f32).unwrap();
        w.write_sample(0.25f32).unwrap();
    }
    w.finalize().unwrap();
    let audio = decode_file(&path).unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(audio.sample_rate, 48_000);
    assert_eq!(audio.samples.len(), 4_800);
    assert!(audio.samples.iter().all(|&s| (s - 0.375).abs() < 1e-7));
}

#[test]
fn unreadable_files_are_decoding_errors() {
    let missing = temp_path("does-not-exist.mp3");
    assert!(matches!(
        decode_file(&missing),
        Err(AnalysisError::DecodingError(_))
    ));

    let text = temp_path("not-audio.mp3");
    std::fs::write(&text, "this is not audio").unwrap();
    let result = decode_file(&text);
    std::fs::remove_file(&text).ok();
    assert!(matches!(result, Err(AnalysisError::DecodingError(_))));
}

#[test]
fn analyze_file_matches_analyze_audio_on_the_decoded_samples() {
    let path = fixture("128bpm_4bar.wav");
    let cfg = AnalysisConfig::default();
    let audio = decode_file(&path).unwrap();
    let direct = analyze_audio(&audio.samples, audio.sample_rate, &cfg).unwrap();
    let from_file = analyze_file(&path, &cfg).unwrap();
    assert_eq!(from_file.bpm, direct.bpm);
    assert_eq!(from_file.key, direct.key);
    assert_eq!(from_file.beat_grid.beats, direct.beat_grid.beats);
    assert_eq!(from_file.grid_stability, direct.grid_stability);
}

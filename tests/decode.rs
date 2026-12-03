//! `decode_file` and `analyze_file` (feature `decode`).
#![cfg(feature = "decode")]

use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once};
use stratum_dsp::{
    analyze_audio, analyze_file, decode_file, AnalysisConfig, AnalysisError, DecodedAudio,
};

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

/// Keeps the log messages of `decode_file`, to count skipped packets.
struct DecodeLog;

static DECODE_LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl log::Log for DecodeLog {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("stratum_dsp::decode")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DECODE_LOG.lock().unwrap().push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

/// Installs [`DecodeLog`] once. Call it before decoding a file whose skips are counted.
fn keep_decode_log() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        log::set_logger(&DecodeLog).unwrap();
        log::set_max_level(log::LevelFilter::Debug);
    });
}

/// The number of packets `decode_file` skipped in `path`, from its log messages.
fn skipped_packets(path: &Path) -> usize {
    let prefix = format!("{}: skipping", path.display());
    DECODE_LOG
        .lock()
        .unwrap()
        .iter()
        .filter(|m| m.starts_with(&prefix))
        .count()
}

/// The byte offsets of the frames of an MPEG-1 Layer III file at 44.1 kHz with no CRCs and no
/// tags, found by walking the frame headers.
fn mp3_frame_offsets(bytes: &[u8]) -> Vec<usize> {
    const KBPS: [usize; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    let mut offsets = Vec::new();
    let mut pos = 0;
    while pos + 4 <= bytes.len() {
        let header = &bytes[pos..pos + 4];
        assert_eq!(
            header[..2],
            [0xFF, 0xFB],
            "MPEG-1 Layer III header at {pos}"
        );
        assert_eq!((header[2] >> 2) & 3, 0, "44.1 kHz at {pos}");
        let kbps = KBPS[usize::from(header[2] >> 4)];
        let padding = usize::from((header[2] >> 1) & 1);
        offsets.push(pos);
        pos += 144_000 * kbps / 44_100 + padding;
    }
    offsets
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
    match result {
        Err(AnalysisError::DecodingError(msg)) => {
            assert!(msg.starts_with(&format!("{}: ", text.display())), "{msg}");
        }
        other => panic!("expected a decoding error, got {other:?}"),
    }
}

#[test]
fn flac_decodes_exactly_like_the_wav_it_was_made_from() {
    // The FLAC fixture is the first 0.5 s of the WAV fixture.
    let flac = decode_file(fixture("120bpm_4bar_first_0.5s.flac")).unwrap();
    let wav = decode_file(fixture("120bpm_4bar.wav")).unwrap();
    assert_eq!(flac.sample_rate, wav.sample_rate);
    assert_eq!(flac.samples.len(), 22_050);
    let bits = |s: &[f32]| s.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&flac.samples), bits(&wav.samples[..22_050]));
}

#[test]
fn mp3_is_clamped_and_keeps_the_encoder_delay_and_padding() {
    keep_decode_log();
    let path = fixture("loud_440hz_0.5s.mp3");
    let audio = decode_file(&path).unwrap();
    assert_eq!(skipped_packets(&path), 0, "the fixture decodes cleanly");
    assert_eq!(audio.sample_rate, 44_100);
    // The source is 0.5 s (22,050 samples). The decoded stream also holds the encoder delay and
    // padding, in whole frames of 1,152 samples.
    assert!(audio.samples.len() > 22_050, "{}", audio.samples.len());
    assert_eq!(audio.samples.len() % 1_152, 0);
    // The tone is driven past full scale, so the decoder overshoots and the clamp is reached.
    assert!(audio.samples.iter().all(|s| (-1.0..=1.0).contains(s)));
    assert!(audio.samples.iter().any(|s| s.abs() == 1.0));
}

#[test]
fn a_corrupt_mp3_frame_becomes_silence_of_the_same_length() {
    keep_decode_log();
    let clean_path = fixture("loud_440hz_0.5s.mp3");
    let clean = decode_file(&clean_path).unwrap();
    let mut bytes = std::fs::read(&clean_path).unwrap();
    let frames = mp3_frame_offsets(&bytes);
    // A LAME Info frame, then 21 audio frames.
    assert_eq!(frames.len(), 22);
    // Fill the side information of the 10th audio frame (17 bytes after its 4-byte header) with
    // ones. Its `big_values` field then exceeds 288, and the decoder rejects the frame.
    let side_info = frames[10] + 4;
    bytes[side_info..side_info + 17].fill(0xFF);
    let path = temp_path("corrupt.mp3");
    std::fs::write(&path, &bytes).unwrap();
    let result = decode_file(&path);
    std::fs::remove_file(&path).ok();
    let audio = result.unwrap();

    assert_eq!(skipped_packets(&path), 1);
    assert_eq!(audio.samples.len(), clean.samples.len());
    let skipped = 9 * 1_152..10 * 1_152;
    let bits = |s: &[f32]| s.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(
        bits(&audio.samples[..skipped.start]),
        bits(&clean.samples[..skipped.start])
    );
    assert!(audio.samples[skipped].iter().all(|&s| s == 0.0));
}

/// The byte offsets of the MP3 frames in the MKV fixture. Each block's data is the track number
/// (0x81), a 2-byte timecode, the flags, then the frame, whose MPEG-1 Layer III header starts
/// with 0xFF 0xFB. The flags are 0x80 (a keyframe) in the SimpleBlocks and 0x00 in the last
/// frame's Block, which is in a BlockGroup with a DiscardPadding.
fn mkv_mp3_frame_offsets(bytes: &[u8]) -> Vec<usize> {
    bytes
        .windows(6)
        .enumerate()
        .filter(|(_, w)| w[0] == 0x81 && w[3] & 0x7F == 0 && w[4] == 0xFF && w[5] == 0xFB)
        .map(|(i, _)| i + 4)
        .collect()
}

/// Decodes `bytes` from a temp file named `name`, then removes the file.
fn decode_bytes(name: &str, bytes: &[u8]) -> (PathBuf, DecodedAudio) {
    let path = temp_path(name);
    std::fs::write(&path, bytes).unwrap();
    let result = decode_file(&path);
    std::fs::remove_file(&path).ok();
    (path, result.unwrap())
}

#[test]
fn a_corrupt_frame_without_a_duration_becomes_silence_of_the_frame_length() {
    // MP3 in MKV with no DefaultDuration on the track, so Symphonia gives each SimpleBlock's
    // packet a duration of 0. The silence takes the length of the last frame that decoded.
    keep_decode_log();
    let clean_path = fixture("loud_440hz_0.5s_mp3_no_default_duration.mkv");
    let clean = decode_file(&clean_path).unwrap();
    assert_eq!(
        skipped_packets(&clean_path),
        0,
        "the fixture decodes cleanly"
    );
    assert_eq!(clean.samples.len(), 21 * 1_152);
    let bytes = std::fs::read(&clean_path).unwrap();
    let frames = mkv_mp3_frame_offsets(&bytes);
    assert_eq!(frames.len(), 21);

    // As in the MP3 test: ones in the side information of the 10th frame.
    let mut corrupt = bytes.clone();
    corrupt[frames[9] + 4..frames[9] + 4 + 17].fill(0xFF);
    let (path, audio) = decode_bytes("corrupt-no-duration.mkv", &corrupt);
    assert_eq!(skipped_packets(&path), 1);
    assert_eq!(audio.samples.len(), clean.samples.len());
    let skipped = 9 * 1_152..10 * 1_152;
    let bits = |s: &[f32]| s.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(
        bits(&audio.samples[..skipped.start]),
        bits(&clean.samples[..skipped.start])
    );
    assert!(audio.samples[skipped].iter().all(|&s| s == 0.0));
}

#[test]
fn a_corrupt_first_frame_without_a_duration_takes_the_next_frames_length() {
    keep_decode_log();
    let clean_path = fixture("loud_440hz_0.5s_mp3_no_default_duration.mkv");
    let clean = decode_file(&clean_path).unwrap();
    let mut bytes = std::fs::read(&clean_path).unwrap();
    let first = mkv_mp3_frame_offsets(&bytes)[0];
    bytes[first + 4..first + 4 + 17].fill(0xFF);
    let (path, audio) = decode_bytes("corrupt-first-no-duration.mkv", &bytes);
    assert_eq!(skipped_packets(&path), 1);
    assert_eq!(audio.samples.len(), clean.samples.len());
    assert!(audio.samples[..1_152].iter().all(|&s| s == 0.0));
}

#[test]
fn the_sample_rate_is_the_decoders_not_the_headers() {
    // Vorbis at 22,050 Hz in MKV, with the track's SamplingFrequency edited to 44,100 Hz.
    let audio = decode_file(fixture("vorbis_22050hz_header_44100hz.mkv")).unwrap();
    assert_eq!(audio.sample_rate, 22_050);
    // 0.5 s of audio, plus the Vorbis encoder's padding.
    let n = audio.samples.len();
    assert!((11_025..12_000).contains(&n), "{n} samples");
}

#[test]
fn analyze_file_reports_an_invalid_config_before_opening_the_file() {
    let mut cfg = AnalysisConfig::default();
    cfg.frame_size = 0;
    let missing = temp_path("missing-with-bad-config.mp3");
    assert!(matches!(
        analyze_file(&missing, &cfg),
        Err(AnalysisError::InvalidInput(_))
    ));
}

#[test]
fn a_truncated_wav_decodes_to_the_part_that_is_there() {
    let path = temp_path("truncated.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 44_100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    for i in 0..44_100 {
        let s = (i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0).sin();
        w.write_sample((s * 16_000.0) as i16).unwrap();
    }
    w.finalize().unwrap();
    // Cut the file in half. The header still says 44,100 samples.
    let len = std::fs::metadata(&path).unwrap().len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(len / 2)
        .unwrap();
    let result = decode_file(&path);
    std::fs::remove_file(&path).ok();
    let audio = result.unwrap();
    let n = audio.samples.len();
    assert!((20_000..=22_050).contains(&n), "{n} samples");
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

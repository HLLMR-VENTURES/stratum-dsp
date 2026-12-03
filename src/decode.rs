//! File decoding with Symphonia (feature `decode`).

use std::fs::File;
use std::path::Path;

use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_VORBIS,
};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::{analyze_audio, AnalysisConfig, AnalysisError, AnalysisResult};

/// Decoded audio from [`decode_file`]: mono samples and their sample rate.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DecodedAudio {
    /// Mono samples: each frame is the mean of its channels.
    pub samples: Vec<f32>,
    /// Sample rate in Hz, as stored in the file (no resampling).
    pub sample_rate: u32,
}

/// Decodes an audio file to mono `f32` samples. Needs the `decode` feature.
///
/// Formats: MP3, AAC and ALAC (in M4A/MP4), FLAC, WAV, AIFF, OGG Vorbis, and MKV/WebM with
/// those codecs. The first audio track is decoded; channels are averaged; the sample rate is
/// kept. A corrupt frame is skipped, as players do.
///
/// MP3 encoder delay and padding are not trimmed, so times in an analysis of the result are
/// relative to the start of the decoded stream, including the delay (about 25 ms for files
/// encoded with LAME). This keeps results identical to stratum-dsp 2.0's benchmark runs.
///
/// # Errors
///
/// [`AnalysisError::DecodingError`] when the file cannot be opened, its format or codec is not
/// supported, it has no audio track, or decoding fails.
pub fn decode_file(path: impl AsRef<Path>) -> Result<DecodedAudio, AnalysisError> {
    let path = path.as_ref();
    let fail = |what: &str, e: &dyn std::fmt::Display| {
        AnalysisError::DecodingError(format!("{}: {what}: {e}", path.display()))
    };
    let file = File::open(path).map_err(|e| fail("open", &e))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| fail("unsupported or unreadable format", &e))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| fail("no audio track", &"none found"))?;
    let track_id = track.id;
    let params = match &track.codec_params {
        Some(CodecParameters::Audio(p)) => p.clone(),
        _ => return Err(fail("no audio track", &"no audio codec parameters")),
    };
    let mut sample_rate = params.sample_rate;
    // Symphonia 0.5's MPEG-audio and Vorbis decoders clamped every sample to [-1, 1]; 0.6.1's
    // do not. Clamping keeps the decoded audio identical to 0.5 (see the phase 7 plan).
    let clamp = [CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_VORBIS].contains(&params.codec);
    // Gapless trimming is on by default in 0.6 and was off in 0.5; off keeps the encoder delay
    // and padding, so times match 0.5-decoded audio.
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default().gapless(false))
        .map_err(|e| fail("unsupported codec", &e))?;

    let mut samples = Vec::new();
    let mut interleaved: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // A truncated file (a WAV data chunk longer than the file) ends this way.
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break
            }
            Err(e) => return Err(fail("read", &e)),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(e)) => {
                log::debug!("{}: skipping a corrupt frame: {e}", path.display());
                continue;
            }
            Err(e) => return Err(fail("decode", &e)),
        };
        sample_rate.get_or_insert(decoded.spec().rate());
        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut interleaved);
        if clamp {
            interleaved.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
        }
        samples.extend(
            interleaved
                .chunks(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32),
        );
    }
    let sample_rate = sample_rate.ok_or_else(|| fail("no sample rate", &"not in the file"))?;
    Ok(DecodedAudio {
        samples,
        sample_rate,
    })
}

/// Decodes a file with [`decode_file`] and analyzes it with [`analyze_audio`]. Needs the
/// `decode` feature.
///
/// ```no_run
/// use stratum_dsp::{analyze_file, AnalysisConfig};
///
/// let result = analyze_file("track.mp3", &AnalysisConfig::default())?;
/// println!("{:.1} BPM", result.bpm);
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
///
/// # Errors
///
/// As [`decode_file`], then as [`analyze_audio`].
pub fn analyze_file(
    path: impl AsRef<Path>,
    config: &AnalysisConfig,
) -> Result<AnalysisResult, AnalysisError> {
    let audio = decode_file(path)?;
    analyze_audio(&audio.samples, audio.sample_rate, config)
}

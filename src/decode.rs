//! File decoding with Symphonia (feature `decode`).

use std::fmt;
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
use symphonia::core::packet::Packet;
use symphonia::core::units::TimeBase;

use crate::{analyze_audio, AnalysisConfig, AnalysisError, AnalysisResult};

/// The most audio the sample buffer is reserved for up front, from the frame count in the file's
/// header. A longer file still decodes; its buffer grows as it goes.
const MAX_RESERVE_SECONDS: u64 = 6 * 60 * 60;

/// The most silence put in place of one skipped packet, so a corrupt duration cannot ask for an
/// absurd amount of memory. Real packets are far shorter.
const MAX_SKIP_SECONDS: u64 = 10;

/// Decoded audio from [`decode_file`]: mono samples and their sample rate. Needs the `decode`
/// feature.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct DecodedAudio {
    /// Mono samples: each frame is the mean of its channels.
    pub samples: Vec<f32>,
    /// Sample rate in Hz, as stored in the file (no resampling).
    pub sample_rate: u32,
}

/// Shows the sample rate and the number of samples, not the samples themselves.
impl fmt::Debug for DecodedAudio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodedAudio")
            .field("sample_rate", &self.sample_rate)
            .field("num_samples", &self.samples.len())
            .finish()
    }
}

/// Decodes an audio file to mono `f32` samples. Needs the `decode` feature.
///
/// The first audio track is decoded. Channels are averaged. The sample rate is kept.
///
/// # Formats
///
/// - MP3.
/// - AAC-LC in M4A/MP4, or raw ADTS (`.aac`). Not HE-AAC (SBR). At most 2 channels.
/// - ALAC in M4A.
/// - FLAC, also in OGG and MKV.
/// - WAV (PCM and ADPCM).
/// - AIFF.
/// - OGG Vorbis.
/// - MKV/WebM with the codecs above. Not Opus.
///
/// Chained OGG files are not supported. They start a new stream partway through and fail with an
/// error.
///
/// # Corrupt data
///
/// A packet the decoder cannot decode is skipped, as players do. Silence of the same length takes
/// its place, so later times do not shift. MKV/WebM files usually store packet lengths in whole
/// milliseconds, so there each skipped packet may shift later times by up to a millisecond.
///
/// # Encoder delay and padding
///
/// Encoder delay and padding are not trimmed. Times in an analysis of the result are relative to
/// the start of the decoded stream, including the delay. For MP3 files encoded with LAME, the
/// delay is about 25 ms. AAC (M4A) priming is also kept, typically 1,024 to 2,112 samples (about
/// 23 to 48 ms at 44.1 kHz). This keeps results identical to stratum-dsp 2.0's benchmark runs.
///
/// # Errors
///
/// [`AnalysisError::DecodingError`] when the file cannot be opened, its format or codec is not
/// supported, it has no audio track, or reading or decoding fails in a way that cannot be
/// skipped. The message starts with the path.
///
/// A truncated WAV or MP3 file decodes to the part that is there. A truncated FLAC, OGG or M4A
/// file may fail.
pub fn decode_file(path: impl AsRef<Path>) -> Result<DecodedAudio, AnalysisError> {
    decode_path(path.as_ref())
}

fn decode_path(path: &Path) -> Result<DecodedAudio, AnalysisError> {
    let fail = |msg: String| AnalysisError::DecodingError(format!("{}: {msg}", path.display()));
    let file = File::open(path).map_err(|e| fail(format!("cannot open: {e}")))?;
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
        .map_err(|e| fail(format!("unsupported or unreadable format: {e}")))?;
    let track = format
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| fail("no audio track".into()))?;
    let track_id = track.id;
    let time_base = track.time_base;
    let params = match &track.codec_params {
        Some(CodecParameters::Audio(p)) => p.clone(),
        _ => return Err(fail("no audio track".into())),
    };
    let mut sample_rate = params.sample_rate;

    let mut samples: Vec<f32> = Vec::new();
    // Reserve the whole output up front, so a long file does not end up in a buffer up to twice
    // its size. Gapless is off, so the decoder also outputs the delay and padding frames. One
    // second more covers frames the header leaves out of its count (an M4A's AAC priming and the
    // rest of its last packet); `shrink_to_fit` below returns what is left over.
    if let (Some(frames), Some(rate)) = (track.num_frames, sample_rate) {
        let extra = u64::from(track.delay.unwrap_or(0))
            + u64::from(track.padding.unwrap_or(0))
            + u64::from(rate);
        let want = frames
            .saturating_add(extra)
            .min(u64::from(rate) * MAX_RESERVE_SECONDS);
        // On failure the buffer grows as it goes instead.
        if let Ok(want) = usize::try_from(want) {
            if samples.try_reserve_exact(want).is_err() {
                log::debug!("{}: cannot reserve {want} samples", path.display());
            }
        }
    }

    // Symphonia 0.5's MPEG-audio and Vorbis decoders clamped every sample to [-1, 1]; 0.6.1's
    // do not. Clamping keeps the decoded audio identical to 0.5 (see the phase 7 plan).
    let mpeg_audio = [CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3].contains(&params.codec);
    let clamp = mpeg_audio || params.codec == CODEC_ID_VORBIS;
    // Gapless trimming is on by default in 0.6 and was off in 0.5; off keeps the encoder delay
    // and padding, so times match 0.5-decoded audio.
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default().gapless(false))
        .map_err(|e| fail(format!("unsupported codec: {e}")))?;

    let mut interleaved: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // A truncated file (a WAV data chunk longer than the file) ends this way.
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break
            }
            Err(e) => return Err(fail(format!("read error: {e}"))),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            // Symphonia: on these two errors, discard the packet and go on with the next one.
            Err(e @ (SymphoniaError::DecodeError(_) | SymphoniaError::IoError(_))) => {
                let frames = skipped_frames(&packet, mpeg_audio, time_base, sample_rate);
                log::debug!(
                    "{}: skipping a corrupt packet ({e}); {frames} samples of silence instead",
                    path.display()
                );
                samples.resize(samples.len() + frames, 0.0);
                continue;
            }
            Err(e) => return Err(fail(format!("decode error: {e}"))),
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
    samples.shrink_to_fit();
    let sample_rate = sample_rate.ok_or_else(|| fail("no sample rate in the file".into()))?;
    Ok(DecodedAudio {
        samples,
        sample_rate,
    })
}

/// The number of frames a skipped packet would have decoded to with gapless off, converted from
/// the track's time base to frames.
///
/// That is the packet's duration plus its delay and padding trims. Symphonia 0.6.1's MP3 reader
/// already puts the whole frame in the duration and sets the trims on top (only the first and
/// last packets have trims; `PacketBuilder::trimmed_dur` does not subtract them), so for MPEG
/// audio the duration alone is used. MKV durations are usually in milliseconds, so there the
/// length is rounded to the nearest millisecond.
fn skipped_frames(
    packet: &Packet,
    mpeg_audio: bool,
    time_base: Option<TimeBase>,
    sample_rate: Option<u32>,
) -> usize {
    let ticks = u128::from(if mpeg_audio {
        packet.dur.get()
    } else {
        packet.block_dur().get()
    });
    // The rate is unknown only if the header has none and no packet has decoded yet.
    let rate = u128::from(sample_rate.unwrap_or(48_000));
    let frames = match time_base {
        Some(tb) => {
            let num = ticks
                .saturating_mul(u128::from(tb.numer.get()))
                .saturating_mul(rate);
            let den = u128::from(tb.denom.get());
            (num + den / 2) / den
        }
        // Without a time base, take the duration to be in frames.
        None => ticks,
    };
    let max = rate * u128::from(MAX_SKIP_SECONDS);
    usize::try_from(frames.min(max)).unwrap_or(0)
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

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::codecs::audio::well_known::{
        CODEC_ID_AAC, CODEC_ID_ADPCM_IMA_WAV, CODEC_ID_ADPCM_MS, CODEC_ID_ALAC, CODEC_ID_FLAC,
        CODEC_ID_PCM_F32LE, CODEC_ID_PCM_S16LE, CODEC_ID_PCM_S24LE,
    };

    #[test]
    fn the_registry_has_the_documented_decoders() {
        let codecs = symphonia::default::get_codecs();
        for (name, id) in [
            ("MP3", CODEC_ID_MP3),
            ("AAC", CODEC_ID_AAC),
            ("ALAC", CODEC_ID_ALAC),
            ("FLAC", CODEC_ID_FLAC),
            ("Vorbis", CODEC_ID_VORBIS),
            ("PCM s16le", CODEC_ID_PCM_S16LE),
            ("PCM s24le", CODEC_ID_PCM_S24LE),
            ("PCM f32le", CODEC_ID_PCM_F32LE),
            ("ADPCM MS", CODEC_ID_ADPCM_MS),
            ("ADPCM IMA", CODEC_ID_ADPCM_IMA_WAV),
        ] {
            assert!(codecs.get_audio_decoder(id).is_some(), "no {name} decoder");
        }
    }

    #[test]
    fn debug_shows_the_length_not_the_samples() {
        let audio = DecodedAudio {
            samples: vec![0.25; 1000],
            sample_rate: 44_100,
        };
        assert_eq!(
            format!("{audio:?}"),
            "DecodedAudio { sample_rate: 44100, num_samples: 1000 }"
        );
    }
}

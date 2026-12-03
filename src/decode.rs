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
    /// Sample rate in Hz, as the decoder gives it (no resampling). See [`decode_file`].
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
/// # Sample rate
///
/// The sample rate is the decoder's, from the first packet that decodes. If the file's header
/// gives a different rate, the decoder's rate is used, because it is the rate of the samples.
/// A stream whose sample rate changes partway through fails with an error: [`DecodedAudio`]
/// holds one rate.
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
/// Some packets have no length in the file. For example, an MKV/WebM track with no default
/// frame duration gives its SimpleBlocks none. A skipped packet with no length gets the length of
/// the last packet that decoded, or, before any packet has decoded, of the first one that does.
/// Most codecs use one frame size (MP3 1,152 samples, AAC 1,024, ALAC 4,096, FLAC usually
/// fixed), so this is exact for them. Vorbis frame sizes vary, so there it is approximate. If no
/// packet decodes at all, packets with no length get no silence.
///
/// Silence for a packet skipped before the first packet decodes uses the header's sample rate.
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
/// supported, it has no audio track, its sample rate changes partway through, or reading or
/// decoding fails in a way that cannot be skipped. The message starts with the path.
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
    // The header's rate, until the first buffer decodes; the decoder's rate after that.
    let mut sample_rate = params.sample_rate;
    let mut decoder_rate: Option<u32> = None;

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
    // The frame count of the last packet that decoded to any frames, for skipped packets with no
    // duration.
    let mut last_frames: Option<usize> = None;
    // Skipped packets with no duration before any packet decoded. Their silence is put in when
    // the first packet decodes.
    let mut pending_skips: usize = 0;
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
                let frames = match skipped_frames(&packet, mpeg_audio, time_base, sample_rate) {
                    0 => last_frames,
                    n => Some(n),
                };
                match frames {
                    Some(frames) => {
                        log::debug!(
                            "{}: skipping a corrupt packet ({e}); {frames} samples of silence \
                             instead",
                            path.display()
                        );
                        samples.resize(samples.len() + frames, 0.0);
                    }
                    None => {
                        log::debug!(
                            "{}: skipping a corrupt packet ({e}) with no duration; its silence \
                             is put in when a packet decodes",
                            path.display()
                        );
                        pending_skips += 1;
                    }
                }
                continue;
            }
            Err(e) => return Err(fail(format!("decode error: {e}"))),
        };
        let rate = decoded.spec().rate();
        if let (None, Some(header)) = (decoder_rate, sample_rate) {
            if header != rate {
                log::debug!(
                    "{}: the header says {header} Hz, the decoder {rate} Hz; using {rate} Hz",
                    path.display()
                );
            }
        }
        decoder_rate = Some(check_rate(decoder_rate, rate).map_err(fail)?);
        sample_rate = decoder_rate;
        let frames = decoded.frames();
        if frames > 0 {
            if pending_skips > 0 {
                // Only silence comes before the first packet that decodes, so appending here
                // puts the skipped packets' silence in the right place.
                log::debug!(
                    "{}: {frames} samples of silence for each of {pending_skips} skipped packets \
                     with no duration",
                    path.display()
                );
                samples.resize(samples.len() + pending_skips * frames, 0.0);
                pending_skips = 0;
            }
            last_frames = Some(frames);
        }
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
/// length is rounded to the nearest millisecond. 0 for a packet with no duration; the caller
/// then uses the length of a packet that decoded.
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

/// The stream's sample rate once a buffer at `rate` has decoded. `stream_rate` is the rate of
/// the buffers before it, `None` for the first buffer.
///
/// # Errors
///
/// The message for a stream whose rate changes partway through: [`DecodedAudio`] holds one rate.
fn check_rate(stream_rate: Option<u32>, rate: u32) -> Result<u32, String> {
    match stream_rate {
        Some(r) if r != rate => Err(format!(
            "sample rate changes partway through: {r} Hz to {rate} Hz"
        )),
        _ => Ok(rate),
    }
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
/// [`AnalysisError::InvalidInput`] for an invalid config, before the file is opened. Then as
/// [`decode_file`] and [`analyze_audio`].
pub fn analyze_file(
    path: impl AsRef<Path>,
    config: &AnalysisConfig,
) -> Result<AnalysisResult, AnalysisError> {
    // Report a bad config before decoding, as every entry point does.
    config.validate()?;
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
    fn the_first_buffer_sets_the_rate_and_a_change_is_an_error() {
        assert_eq!(check_rate(None, 22_050), Ok(22_050));
        assert_eq!(check_rate(Some(44_100), 44_100), Ok(44_100));
        assert_eq!(
            check_rate(Some(44_100), 48_000),
            Err("sample rate changes partway through: 44100 Hz to 48000 Hz".to_string())
        );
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

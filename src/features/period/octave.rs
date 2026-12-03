//! Tempo octave choice (v2 phase 5): whether the tempo stage's BPM should be doubled.
//!
//! The tempo stage often reports fast music at half speed: drum & bass at 174 BPM comes out
//! as 87. Both octaves fit the onsets (every beat at 87 is also a beat at 174), so the choice
//! needs evidence about how the rhythm is built. This module measures how strongly each
//! band's onsets repeat at fractions and multiples of the beat (`features`), and `choose`
//! doubles a slow estimate when the rhythm looks like a fast one played at half speed.
//!
//! Only doubling is done. The opposite error (half-time dubstep or hip-hop at 70 reported as
//! 140) is real, but people disagree on it: the development set's annotators tapped dubstep at
//! 70 and at 140 about equally often. A halving rule fitted to them gained 2 points on that set
//! and lost about 2 on GTZAN. The choices and the numbers behind them are in
//! `docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md`.

use crate::features::beat_tracking::state_space::OnsetStrength;
#[cfg(test)]
use crate::features::beat_tracking::state_space::N_GROUPS;

/// Beat multiples at which `features` measures periodicity: half a beat, one, two and four
/// beats.
#[cfg(test)]
pub(crate) const MULTIPLES: [f64; 4] = [0.5, 1.0, 2.0, 4.0];

/// Estimates below this BPM may be doubled. Chosen on the development sets (MTG Tempo and
/// Ballroom): 85, 95 and 100 BPM gave lower accuracy on both.
pub(crate) const DOUBLE_BELOW_BPM: f32 = 90.0;

/// A slow estimate is doubled when the 500–2500 Hz onsets (snare and hi-hats) repeat every
/// half beat with at least this periodicity: the half beat is a beat of the faster tempo.
///
/// The threshold is a one-feature logistic regression fitted on the development set's tracks
/// below `DOUBLE_BELOW_BPM` whose estimate was right or half the annotation (92 tracks: 67 at
/// half tempo, 25 right), with the two classes weighted equally. Unweighted, the fit learns
/// that set's genre mix (most slow estimates there are drum & bass) and doubles almost every
/// steady slow beat. Two-feature rules (adding periodicity over two beats) scored the same on
/// the development sets but doubled a sparse synthetic hip-hop loop.
pub(crate) const MID_HALF_BEAT_THRESHOLD: f32 = 0.42;

/// Index of the 500–2500 Hz group in `OnsetStrength::groups`.
const GROUP_MID: usize = 2;

/// The tempo octave to report: `bpm`, or `2 · bpm` when `bpm` is below `DOUBLE_BELOW_BPM`, the
/// doubled tempo is within `max_bpm`, and the 500–2500 Hz onsets repeat every half beat
/// (`MID_HALF_BEAT_THRESHOLD`).
pub(crate) fn choose(strength: &OnsetStrength, bpm: f32, max_bpm: f32) -> f32 {
    if !(bpm > 0.0 && bpm < DOUBLE_BELOW_BPM && 2.0 * bpm <= max_bpm) {
        return bpm;
    }
    let mid = &strength.groups[GROUP_MID];
    if mid.is_empty() {
        return bpm;
    }
    let half_beat_frames = 0.5 * 60.0 / bpm as f64 * strength.fps;
    let p = periodicity(&prepare(mid, strength.fps), half_beat_frames);
    if p > MID_HALF_BEAT_THRESHOLD {
        log::debug!(
            "Tempo octave: {bpm:.2} -> {:.2} BPM (half-beat periodicity {p:.2})",
            2.0 * bpm
        );
        2.0 * bpm
    } else {
        log::debug!("Tempo octave: keeping {bpm:.2} BPM (half-beat periodicity {p:.2})");
        bpm
    }
}

/// Envelopes the features are measured on: the full onset strength, then each band group.
#[cfg(test)]
pub(crate) const N_CURVES: usize = 1 + N_GROUPS;

/// Periodicity of each curve (`N_CURVES`) at each multiple of the beat (`MULTIPLES`).
#[cfg(test)]
pub(crate) type Features = [[f32; MULTIPLES.len()]; N_CURVES];

/// Mean-removed, half-wave rectified curve with unit RMS. The 1 s moving average is removed
/// so slow loudness changes don't count as periodicity.
fn prepare(curve: &[f32], fps: f64) -> Vec<f32> {
    let n = curve.len();
    let w = (fps.round() as usize).max(1);
    let half = w / 2;
    let mut prefix = vec![0.0f64; n + 1];
    for (i, &v) in curve.iter().enumerate() {
        prefix[i + 1] = prefix[i] + v as f64;
    }
    let mut out: Vec<f32> = (0..n)
        .map(|i| {
            let lo = i.saturating_sub(half);
            let hi = (i + w - half).min(n);
            let mean = (prefix[hi] - prefix[lo]) / (hi - lo) as f64;
            (curve[i] as f64 - mean).max(0.0) as f32
        })
        .collect();
    let rms = (out.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / n.max(1) as f64).sqrt();
    if rms > 1e-12 {
        out.iter_mut().for_each(|v| *v = (*v as f64 / rms) as f32);
    }
    out
}

/// Normalised autocorrelation of a prepared curve at a lag of `lag` frames (fractional,
/// linearly interpolated). The best value within ±2 % of the lag is taken, so a tempo
/// estimate that is slightly off still finds its period. 0.0 when the lag doesn't fit.
fn periodicity(d: &[f32], lag: f64) -> f32 {
    let mut best: Option<f64> = None;
    for k in 0..9 {
        let l = lag * (0.98 + 0.005 * k as f64);
        let i = l.floor() as usize;
        let a = l - i as f64;
        if l < 1.0 || i + 2 > d.len() {
            continue;
        }
        let m = d.len() - i - 1;
        let sum: f64 = (0..m)
            .map(|t| d[t] as f64 * ((1.0 - a) * d[t + i] as f64 + a * d[t + i + 1] as f64))
            .sum();
        let v = sum / m as f64;
        best = Some(best.map_or(v, |b: f64| b.max(v)));
    }
    best.unwrap_or(0.0) as f32
}

/// Periodicity features for a beat at `bpm`. All zero when there is no onset strength.
#[cfg(test)]
pub(crate) fn features(strength: &OnsetStrength, bpm: f32) -> Features {
    let mut f = [[0.0f32; MULTIPLES.len()]; N_CURVES];
    if strength.full.is_empty() || !bpm.is_finite() || bpm <= 0.0 {
        return f;
    }
    let beat_frames = 60.0 / bpm as f64 * strength.fps;
    let curves = std::iter::once(&strength.full).chain(strength.groups.iter());
    for (row, curve) in f.iter_mut().zip(curves) {
        let d = prepare(curve, strength.fps);
        for (v, m) in row.iter_mut().zip(MULTIPLES) {
            *v = periodicity(&d, m * beat_frames);
        }
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A click every `period` frames.
    fn clicks(n: usize, period: usize) -> Vec<f32> {
        (0..n)
            .map(|i| if i % period == 0 { 1.0 } else { 0.0 })
            .collect()
    }

    #[test]
    fn periodicity_peaks_at_the_click_period() {
        let d = prepare(&clicks(3000, 50), 100.0);
        assert!(periodicity(&d, 50.0) > 0.9);
        assert!(periodicity(&d, 100.0) > 0.9);
        assert!(periodicity(&d, 25.0) < 0.1);
        assert!(periodicity(&d, 37.0) < 0.1);
    }

    #[test]
    fn periodicity_of_a_lag_longer_than_the_curve_is_zero() {
        let d = prepare(&clicks(100, 10), 100.0);
        assert_eq!(periodicity(&d, 500.0), 0.0);
    }

    const N: usize = 6000;

    /// Onset strength at 100 fps with the given 500–2500 Hz group.
    fn strength(mid: Vec<f32>) -> OnsetStrength {
        let mut groups: [Vec<f32>; 4] = std::array::from_fn(|_| clicks(N, 2 * 69));
        groups[GROUP_MID] = mid;
        OnsetStrength {
            full: clicks(N, 69),
            low: groups[0].clone(),
            groups,
            fps: 100.0,
        }
    }

    // At 87 BPM and 100 fps a beat is 69 frames and half a beat 34.5.

    /// Clicks every half beat of 87 BPM (34.5 frames): a beat of 174 BPM.
    fn half_beat_clicks() -> Vec<f32> {
        (0..N)
            .map(|i| if (i as f64 % 34.5) < 1.0 { 1.0 } else { 0.0 })
            .collect()
    }

    #[test]
    fn slow_estimate_with_half_beat_snares_is_doubled() {
        assert_eq!(choose(&strength(half_beat_clicks()), 87.0, 240.0), 174.0);
    }

    #[test]
    fn slow_estimate_without_half_beat_onsets_is_kept() {
        // Mid-band onsets only every beat (69 frames): nothing at the half beat.
        assert_eq!(choose(&strength(clicks(N, 69)), 87.0, 240.0), 87.0);
    }

    #[test]
    fn estimates_at_or_above_the_limit_are_kept() {
        let s = strength(clicks(N, 25));
        assert_eq!(choose(&s, DOUBLE_BELOW_BPM, 240.0), DOUBLE_BELOW_BPM);
        assert_eq!(choose(&s, 120.0, 240.0), 120.0);
    }

    #[test]
    fn doubling_never_exceeds_max_bpm() {
        assert_eq!(choose(&strength(half_beat_clicks()), 87.0, 170.0), 87.0);
    }

    #[test]
    fn missing_onset_strength_keeps_the_estimate() {
        let s = OnsetStrength {
            full: Vec::new(),
            low: Vec::new(),
            groups: Default::default(),
            fps: 100.0,
        };
        assert_eq!(choose(&s, 87.0, 240.0), 87.0);
    }
}

/// Feature dump for fitting and checking the octave decision on a dataset. Not part of the
/// test suite: run it with `--ignored`. See `docs/superpowers/plans/2026-12-02-v2-phase5-tempo-octave.md`.
///
/// `STRATUM_OCTAVE_DUMP_IN` names a TSV of `id, audio path, bpm estimate, reference bpm`;
/// the features go to `STRATUM_OCTAVE_DUMP_OUT` as a TSV with the same first four columns.
#[cfg(test)]
mod dump {
    use super::*;
    use crate::config::AnalysisConfig;
    use crate::features::beat_tracking::state_space::{onset_strength, Params};
    use rayon::prelude::*;
    use std::fmt::Write as _;
    use symphonia05::core::audio::SampleBuffer;
    use symphonia05::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
    use symphonia05::core::errors::Error as SymError;
    use symphonia05::core::formats::FormatOptions;
    use symphonia05::core::io::MediaSourceStream;
    use symphonia05::core::meta::MetadataOptions;
    use symphonia05::core::probe::Hint;

    fn decode_mono(path: &str) -> Result<(Vec<f32>, u32), String> {
        let file = std::fs::File::open(path).map_err(|e| format!("open {path}: {e}"))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let probed = symphonia05::default::get_probe()
            .format(
                &Hint::new(),
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| format!("probe {path}: {e}"))?;
        let mut format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or("no audio track")?;
        let track_id = track.id;
        let mut sample_rate = track.codec_params.sample_rate;
        let mut decoder = symphonia05::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| format!("codec: {e}"))?;
        let mut mono = Vec::new();
        loop {
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(format!("read: {e}")),
            };
            if packet.track_id() != track_id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymError::DecodeError(_)) => continue,
                Err(e) => return Err(format!("decode: {e}")),
            };
            let spec = *decoded.spec();
            sample_rate.get_or_insert(spec.rate);
            let channels = spec.channels.count().max(1);
            let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            buf.copy_interleaved_ref(decoded);
            mono.extend(
                buf.samples()
                    .chunks(channels)
                    .map(|fr| fr.iter().sum::<f32>() / channels as f32),
            );
        }
        Ok((mono, sample_rate.ok_or("unknown sample rate")?))
    }

    #[test]
    #[ignore = "dataset tool; needs STRATUM_OCTAVE_DUMP_IN and STRATUM_OCTAVE_DUMP_OUT"]
    fn dump_octave_features() {
        let input = std::env::var("STRATUM_OCTAVE_DUMP_IN").expect("STRATUM_OCTAVE_DUMP_IN");
        let output = std::env::var("STRATUM_OCTAVE_DUMP_OUT").expect("STRATUM_OCTAVE_DUMP_OUT");
        let text = std::fs::read_to_string(&input).expect("read input");
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let rows: Vec<String> = lines
            .par_iter()
            .map(|line| {
                let c: Vec<&str> = line.split('\t').collect();
                let (id, path, est) = (c[0], c[1], c[2].parse::<f32>().unwrap_or(0.0));
                let mut row = format!("{id}\t{path}\t{}\t{}", c[2], c[3]);
                let Ok((samples, sr)) = decode_mono(path) else {
                    return row + "\terror";
                };
                let config = AnalysisConfig::default();
                let Ok(prepared) = crate::pipeline::preprocess::preprocess(&samples, sr, &config)
                else {
                    return row + "\terror";
                };
                let strength = onset_strength(&prepared.trimmed, sr, &Params::default());
                for r in features(&strength, est) {
                    for v in r {
                        let _ = write!(row, "\t{v:.5}");
                    }
                }
                row
            })
            .collect();
        std::fs::write(&output, rows.join("\n") + "\n").expect("write output");
    }
}

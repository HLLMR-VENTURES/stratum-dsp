//! State-space beat tracker (v2 phase 4).
//!
//! A bar-pointer style hidden Markov model after Krebs, Böck & Widmer (2015), the model behind
//! madmom's DBN beat tracker, driven by a spectral-flux onset-strength curve instead of a
//! learned activation.
//!
//! - **State:** (beat period in frames, position within the beat). Each period has as many
//!   positions as it has frames, so every state advances one position per frame.
//! - **Transitions:** the position advances deterministically. The period may change only
//!   when a beat starts, with probability falling off as `exp(-λ·|τ'/τ - 1|)`.
//! - **Observation:** the first `1/obs_lambda` of each beat's positions are "beat" states and
//!   score the onset strength `a`; the rest score `(1 - a)/(obs_lambda - 1)`.
//! - **Decoding:** Viterbi in the log domain (no underflow). Only the beat-start states need
//!   backpointers, so memory is `frames × periods`, not `frames × states`.
//!
//! References: F. Krebs, S. Böck, G. Widmer, "An Efficient State-Space Model for Joint Tempo
//! and Meter Tracking", ISMIR 2015; S. Böck, F. Krebs, G. Widmer, "Joint Beat and Downbeat
//! Tracking with a Recurrent Neural Network", ISMIR 2016.

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

/// Tracker settings. The defaults were chosen on the Ballroom development set (see the
/// phase 4 plan).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Params {
    /// Onset-strength frames per second.
    pub fps: f32,
    /// Tempo range searched, as a fraction either side of the tempo stage's BPM.
    pub tempo_range: f32,
    /// Penalty on tempo changes between beats (madmom's `transition_lambda`).
    pub transition_lambda: f32,
    /// Fraction `1/obs_lambda` of each beat counts as "beat" states.
    pub obs_lambda: f32,
    /// Constant added to every beat time, in seconds. Onset strength rises while a transient
    /// is still in the front half of the analysis window, so peaks come about 10 ms early
    /// (measured on synthetic kicks and clicks).
    pub latency_s: f32,
    /// Onset strength is divided by this quantile of itself, then clipped to [0, 1].
    pub norm_quantile: f32,
    /// Onset strength below this counts as this. At `1/obs_lambda` a frame scores the same
    /// as a beat or a non-beat, so stretches without onsets (a breakdown) don't favour slow
    /// tempos, which would put fewer beat states on them.
    pub floor: f32,
    /// Each beat time is replaced by a straight-line fit over this many beats either side
    /// (fewer at the ends). This removes the frame-quantisation jitter (±5 ms at 100 fps)
    /// while still following gradual tempo changes. 0 turns it off.
    pub smooth_half_window: usize,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            fps: 100.0,
            tempo_range: 0.1,
            transition_lambda: 1000.0,
            obs_lambda: 16.0,
            latency_s: 0.01,
            norm_quantile: 0.95,
            floor: 1.0 / 16.0,
            smooth_half_window: 4,
        }
    }
}

/// Upper edges of the band groups in `OnsetStrength::groups`: kick and bass (below 150 Hz),
/// low mids (snare body), mids, and highs (hi-hats) above the last edge. A log band belongs to
/// the group its lowest FFT bin falls in. The first group is `OnsetStrength::low`, which
/// `bar_phase` uses to find beat 1.
const GROUP_EDGES_HZ: [f32; 3] = [150.0, 500.0, 2500.0];

/// Number of band groups in `OnsetStrength::groups`.
pub(crate) const N_GROUPS: usize = GROUP_EDGES_HZ.len() + 1;

/// Tempos the tracker accepts. Below 20 BPM the state space grows as 1/bpm² (time and
/// memory); above 300 BPM a beat is under 20 frames and whole-frame periods can no longer
/// follow a fractional period, so the grid would have the wrong number of beats.
pub(crate) const TRACKABLE_BPM: std::ops::RangeInclusive<f32> = 20.0..=300.0;

/// Onset strength curves, one value per frame.
pub(crate) struct OnsetStrength {
    /// All bands, normalised to [0, 1]. Drives the beat tracker.
    pub full: Vec<f32>,
    /// Bands below 150 Hz only, normalised to [0, 1]. Used for downbeats. The same curve as
    /// `groups[0]`.
    pub low: Vec<f32>,
    /// Onset strength per band group (`GROUP_EDGES_HZ`), each normalised to [0, 1]. Used to
    /// choose between tempo octaves (v2 phase 5).
    pub groups: [Vec<f32>; N_GROUPS],
    /// Actual frames per second, `sample_rate / hop`. Close to `Params::fps` but not equal
    /// when `sample_rate / fps` is not a whole number (99.77 at 22.05 kHz), so every
    /// frame-to-time conversion must use this.
    pub fps: f64,
}

/// Log-magnitude SuperFlux onset strength (Böck & Widmer 2013) at about `params.fps` frames
/// per second. Frame `i` is centred on sample `i · hop`, so its time is `i / fps` seconds with
/// the returned `fps`. Values are normalised to [0, 1] by `norm_quantile`.
pub(crate) fn onset_strength(samples: &[f32], sample_rate: u32, params: &Params) -> OnsetStrength {
    let hop = ((sample_rate as f32 / params.fps).round() as usize).max(1);
    let fps = sample_rate as f64 / hop as f64;
    // The power of two nearest 46 ms, so the window stays 42–48 ms at every common rate
    // (2048 at 44.1 and 48 kHz, 1024 at 22.05 kHz, 4096 at 96 kHz). The onset-strength peak
    // moves with the window length, and `latency_s` is calibrated for this length.
    let target = (sample_rate as f64 * 0.046).max(1.0);
    let up = (target as usize).next_power_of_two();
    let n_fft = if (up as f64 - target) > (target - (up / 2) as f64) {
        up / 2
    } else {
        up
    }
    .max(256);
    if samples.len() < hop * 4 {
        return OnsetStrength {
            full: Vec::new(),
            low: Vec::new(),
            groups: Default::default(),
            fps,
        };
    }
    let n_frames = samples.len() / hop + 1;
    let window: Vec<f32> = (0..n_fft)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n_fft as f32).cos())
        .collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n_fft);

    // Log-spaced bands, 12 per octave from 30 Hz to 16 kHz (or Nyquist), as in madmom's
    // filtered spectrogram. Each FFT bin goes to its nearest band; empty bands are dropped.
    let n_bins = n_fft / 2 + 1;
    let bin_hz = sample_rate as f32 / n_fft as f32;
    let f_max = (sample_rate as f32 / 2.0).min(16_000.0);
    let mut band_of_bin = vec![usize::MAX; n_bins];
    let mut band_group: Vec<usize> = Vec::new();
    let mut n_bands = 0;
    let mut last = usize::MAX;
    for (b, slot) in band_of_bin.iter_mut().enumerate().skip(1) {
        let f = b as f32 * bin_hz;
        if !(30.0..=f_max).contains(&f) {
            continue;
        }
        let band = (12.0 * (f / 30.0).log2()).round() as usize;
        if band != last {
            last = band;
            n_bands += 1;
            band_group.push(GROUP_EDGES_HZ.iter().filter(|&&e| f >= e).count());
        }
        *slot = n_bands - 1;
    }

    let half = n_fft / 2;
    let mut buf = vec![Complex::new(0.0f32, 0.0); n_fft];
    let mut prev = vec![0.0f32; n_bands];
    let mut cur = vec![0.0f32; n_bands];
    let mut flux = Vec::with_capacity(n_frames);
    let mut group_flux: [Vec<f32>; N_GROUPS] =
        std::array::from_fn(|_| Vec::with_capacity(n_frames));
    for i in 0..n_frames {
        let centre = i * hop;
        for (k, c) in buf.iter_mut().enumerate() {
            // Centred frame, zero-padded at both ends.
            let idx = (centre + k).checked_sub(half);
            let x = idx.and_then(|j| samples.get(j)).copied().unwrap_or(0.0);
            *c = Complex::new(x * window[k], 0.0);
        }
        fft.process(&mut buf);
        cur.iter_mut().for_each(|v| *v = 0.0);
        for (b, &band) in band_of_bin.iter().enumerate() {
            if band != usize::MAX {
                cur[band] += buf[b].norm();
            }
        }
        for v in cur.iter_mut() {
            *v = (1.0 + *v).ln();
        }
        // SuperFlux: compare against the maximum of the neighbouring bands in the previous
        // frame, which suppresses vibrato and slow pitch changes.
        let mut sum = 0.0;
        let mut group_sum = [0.0f32; N_GROUPS];
        if i > 0 {
            for b in 0..n_bands {
                let lo = b.saturating_sub(1);
                let hi = (b + 2).min(n_bands);
                let ref_max = prev[lo..hi].iter().copied().fold(0.0f32, f32::max);
                let d = (cur[b] - ref_max).max(0.0);
                sum += d;
                group_sum[band_group[b]] += d;
            }
        }
        flux.push(sum);
        for (g, v) in group_flux.iter_mut().zip(group_sum) {
            g.push(v);
        }
        std::mem::swap(&mut prev, &mut cur);
    }

    normalise(&mut flux, params.norm_quantile);
    for g in group_flux.iter_mut() {
        normalise(g, params.norm_quantile);
    }
    OnsetStrength {
        full: flux,
        low: group_flux[0].clone(),
        groups: group_flux,
        fps,
    }
}

/// Chooses the meter (beats per bar, from `meters`) and the index of the first downbeat
/// among `beats` (seconds), from the low-frequency onset strength at each beat: kick drums
/// and bass notes land on beat 1 more than on other beats. A meter other than the first in
/// `meters` must beat the first one's contrast by `meter_margin` (relative) to be chosen.
pub(crate) fn bar_phase(
    beats: &[f64],
    low: &[f32],
    fps: f64,
    params: &Params,
    meters: &[usize],
    meter_margin: f32,
) -> (usize, usize) {
    let default = (meters.first().copied().unwrap_or(4), 0);
    if beats.len() < 8 || low.is_empty() {
        return default;
    }
    let feature: Vec<f32> = beats
        .iter()
        .map(|&b| {
            let c = ((b - params.latency_s as f64) * fps).round() as isize;
            (c - 2..=c + 2)
                .filter_map(|i| usize::try_from(i).ok().and_then(|i| low.get(i)))
                .copied()
                .fold(0.0f32, f32::max)
        })
        .collect();
    let overall = feature.iter().sum::<f32>() / feature.len() as f32;
    if overall <= 1e-9 {
        return default;
    }
    let mut best: Option<(f32, usize, usize)> = None;
    for (mi, &m) in meters.iter().enumerate() {
        if m == 0 || feature.len() < 2 * m {
            continue;
        }
        let means: Vec<f32> = (0..m)
            .map(|k| {
                let v: Vec<f32> = feature.iter().skip(k).step_by(m).copied().collect();
                v.iter().sum::<f32>() / v.len() as f32
            })
            .collect();
        let (phase, &top) = means
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .expect("m > 0");
        let mut contrast = top / overall;
        if mi > 0 {
            contrast /= 1.0 + meter_margin;
        }
        let better = match best {
            None => true,
            Some((c, _, _)) => contrast > c,
        };
        if better {
            best = Some((contrast, m, phase));
        }
    }
    best.map_or(default, |(_, m, p)| (m, p))
}

fn normalise(v: &mut [f32], quantile: f32) {
    let mut sorted: Vec<f32> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if sorted.is_empty() {
        return;
    }
    sorted.sort_by(f32::total_cmp);
    let q = sorted[((sorted.len() - 1) as f32 * quantile.clamp(0.0, 1.0)) as usize];
    let scale = if q > 1e-9 {
        q
    } else {
        sorted[sorted.len() - 1].max(1e-9)
    };
    for x in v.iter_mut() {
        *x = (*x / scale).clamp(0.0, 1.0);
    }
}

/// What `track` decoded.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tracked {
    /// Beat times in seconds: smoothed, with `latency_s` added, never negative.
    pub beats: Vec<f64>,
    /// How much stronger the onset strength is on the decoded beats than elsewhere: the mean
    /// local maximum (±2 frames) at the beats divided by the mean local maximum over all
    /// frames. About 1 when the beats are not on onsets (no rhythm); clearly above 1 on music.
    pub evidence: f32,
    /// `1 / (1 + coefficient of variation)` of the beat intervals before smoothing.
    pub regularity: f32,
}

/// Decodes beats from an onset-strength curve at `fps` frames per second, searching tempos
/// within `params.tempo_range` of `bpm`. Returns no beats when `bpm` is outside
/// `TRACKABLE_BPM` or the curve is too short.
pub(crate) fn track(activation: &[f32], fps: f64, bpm: f32, params: &Params) -> Tracked {
    if activation.len() < 4 || !bpm.is_finite() || !TRACKABLE_BPM.contains(&bpm) || fps <= 0.0 {
        return Tracked::default();
    }
    let fps32 = fps as f32;
    let lo_bpm = bpm * (1.0 - params.tempo_range);
    let hi_bpm = bpm * (1.0 + params.tempo_range);
    let min_tau = ((60.0 * fps32 / hi_bpm).floor() as usize).max(2);
    let max_tau = ((60.0 * fps32 / lo_bpm).ceil() as usize).max(min_tau);
    let taus: Vec<usize> = (min_tau..=max_tau).collect();
    let n_tau = taus.len();
    // Backpointers are stored as u16; TRACKABLE_BPM keeps n_tau far below that.
    debug_assert!(n_tau <= u16::MAX as usize);
    let mut offset = Vec::with_capacity(n_tau + 1);
    let mut total = 0usize;
    for &tau in &taus {
        offset.push(total);
        total += tau;
    }
    offset.push(total);

    // Tempo-change log-probabilities, from the period ending (i) to the period starting (j).
    let mut log_trans = vec![0.0f32; n_tau * n_tau];
    for i in 0..n_tau {
        let row: Vec<f64> = (0..n_tau)
            .map(|j| {
                let ratio = taus[j] as f64 / taus[i] as f64;
                (-(params.transition_lambda as f64) * (ratio - 1.0).abs()).exp()
            })
            .collect();
        let sum: f64 = row.iter().sum();
        for j in 0..n_tau {
            log_trans[i * n_tau + j] = ((row[j] / sum).max(1e-30)).ln() as f32;
        }
    }

    // Number of "beat" positions per period.
    let beat_len: Vec<usize> = taus
        .iter()
        .map(|&tau| ((tau as f32 / params.obs_lambda).round() as usize).max(1))
        .collect();
    let obs = |a: f32, is_beat: bool| -> f32 {
        let a = a.clamp(params.floor.max(1e-6), 1.0 - 1e-6);
        if is_beat {
            a.ln()
        } else {
            ((1.0 - a) / (params.obs_lambda - 1.0)).ln()
        }
    };

    let n_frames = activation.len();
    let mut delta = vec![0.0f32; total];
    let mut next = vec![0.0f32; total];
    // Uniform start over all states.
    for (ti, &tau) in taus.iter().enumerate() {
        for pos in 0..tau {
            delta[offset[ti] + pos] = obs(activation[0], pos < beat_len[ti]);
        }
    }
    // backptr[t * n_tau + j]: period index that ended when period j started at frame t.
    let mut backptr = vec![0u16; n_frames * n_tau];
    for t in 1..n_frames {
        let a = activation[t];
        let ob = obs(a, true);
        let on = obs(a, false);
        for j in 0..n_tau {
            let mut best = f32::NEG_INFINITY;
            let mut arg = 0usize;
            for i in 0..n_tau {
                let v = delta[offset[i] + taus[i] - 1] + log_trans[i * n_tau + j];
                if v > best {
                    best = v;
                    arg = i;
                }
            }
            backptr[t * n_tau + j] = arg as u16;
            let base = offset[j];
            next[base] = best + ob;
            for pos in 1..taus[j] {
                next[base + pos] = delta[base + pos - 1] + if pos < beat_len[j] { ob } else { on };
            }
        }
        std::mem::swap(&mut delta, &mut next);
        // Keep values near zero; only differences matter.
        let m = delta.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        if m.is_finite() {
            delta.iter_mut().for_each(|v| *v -= m);
        }
    }

    // Backtrack.
    let (mut state, _) =
        delta
            .iter()
            .enumerate()
            .fold((0usize, f32::NEG_INFINITY), |acc, (k, &v)| {
                if v > acc.1 {
                    (k, v)
                } else {
                    acc
                }
            });
    let mut ti = offset.partition_point(|&o| o <= state) - 1;
    let mut pos = state - offset[ti];
    let mut path_beat = vec![false; n_frames];
    for t in (0..n_frames).rev() {
        path_beat[t] = pos < beat_len[ti];
        if t == 0 {
            break;
        }
        if pos > 0 {
            pos -= 1;
        } else {
            ti = backptr[t * n_tau + ti] as usize;
            pos = taus[ti] - 1;
        }
        state = offset[ti] + pos;
    }
    let _ = state;

    // One beat per run of beat states, at the strongest onset in the run, refined to a
    // fraction of a frame by a parabola through the peak and its neighbours.
    let mut peaks: Vec<f64> = Vec::new();
    let mut t = 0;
    while t < n_frames {
        if !path_beat[t] {
            t += 1;
            continue;
        }
        let start = t;
        while t < n_frames && path_beat[t] {
            t += 1;
        }
        let peak = (start..t)
            .max_by(|&x, &y| activation[x].total_cmp(&activation[y]))
            .unwrap_or(start);
        let frac = if peak > 0 && peak + 1 < n_frames {
            let (l, c, r) = (activation[peak - 1], activation[peak], activation[peak + 1]);
            let den = l - 2.0 * c + r;
            if den < 0.0 {
                (0.5 * (l - r) / den).clamp(-0.5, 0.5)
            } else {
                0.0
            }
        } else {
            0.0
        };
        peaks.push(peak as f64 + frac as f64);
    }

    let evidence = beat_evidence(activation, &peaks);
    let regularity = interval_regularity(&peaks);
    let mut beats: Vec<f64> = smooth(&peaks, params.smooth_half_window)
        .into_iter()
        .map(|frame| frame / fps + params.latency_s as f64)
        .collect();
    beats.retain(|&b| b >= 0.0);
    Tracked {
        beats,
        evidence,
        regularity,
    }
}

/// Mean ±2-frame local maximum of `activation` at `peaks` (frame positions), divided by the
/// same quantity averaged over every frame. Taking the local maximum in both places keeps
/// the ratio near 1 when the peaks are unrelated to the onsets.
pub(crate) fn beat_evidence(activation: &[f32], peaks: &[f64]) -> f32 {
    if peaks.is_empty() || activation.is_empty() {
        return 0.0;
    }
    let local_max = |c: isize| -> f32 {
        (c - 2..=c + 2)
            .filter_map(|i| usize::try_from(i).ok().and_then(|i| activation.get(i)))
            .copied()
            .fold(0.0f32, f32::max)
    };
    let at_beats = peaks
        .iter()
        .map(|&p| local_max(p.round() as isize))
        .sum::<f32>()
        / peaks.len() as f32;
    let everywhere =
        (0..activation.len() as isize).map(local_max).sum::<f32>() / activation.len() as f32;
    if everywhere <= 1e-9 {
        0.0
    } else {
        at_beats / everywhere
    }
}

/// `1 / (1 + coefficient of variation)` of the gaps between consecutive `times`.
pub(crate) fn interval_regularity(times: &[f64]) -> f32 {
    if times.len() < 3 {
        return 0.0;
    }
    let gaps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
    if mean <= 0.0 {
        return 0.0;
    }
    let var = gaps.iter().map(|g| (g - mean) * (g - mean)).sum::<f64>() / gaps.len() as f64;
    (1.0 / (1.0 + var.sqrt() / mean)) as f32
}

/// Replaces each beat time by the value at its own index of a least-squares line fitted to
/// the beats within `half_window` indices of it.
fn smooth(beats: &[f64], half_window: usize) -> Vec<f64> {
    if half_window == 0 || beats.len() < 3 {
        return beats.to_vec();
    }
    (0..beats.len())
        .map(|i| {
            let lo = i.saturating_sub(half_window);
            let hi = (i + half_window + 1).min(beats.len());
            let n = (hi - lo) as f64;
            let mean_x = (lo..hi).map(|j| j as f64).sum::<f64>() / n;
            let mean_y = beats[lo..hi].iter().sum::<f64>() / n;
            let (mut sxy, mut sxx) = (0.0, 0.0);
            for (j, &b) in beats.iter().enumerate().take(hi).skip(lo) {
                let dx = j as f64 - mean_x;
                sxy += dx * (b - mean_y);
                sxx += dx * dx;
            }
            let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
            mean_y + slope * (i as f64 - mean_x)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An activation with a spike every `period` frames from `first`, plus a weaker off-beat.
    fn pulses(n: usize, first: usize, period: f32, offbeat: f32) -> Vec<f32> {
        let mut a = vec![0.02f32; n];
        let mut k = 0;
        loop {
            let t = first as f32 + k as f32 * period;
            let i = t.round() as usize;
            if i >= n {
                break;
            }
            a[i] = 1.0;
            let o = (t + period / 2.0).round() as usize;
            if o < n {
                a[o] = offbeat;
            }
            k += 1;
        }
        a
    }

    #[test]
    fn finds_every_beat_of_a_steady_pulse() {
        let p = Params {
            latency_s: 0.0,
            ..Params::default()
        };
        // 120 BPM at 100 fps: a beat every 50 frames.
        let a = pulses(3000, 17, 50.0, 0.4);
        let beats = track(&a, 100.0, 120.0, &p).beats;
        let expected: Vec<f64> = (0..60).map(|k| (17 + 50 * k) as f64 / 100.0).collect();
        assert_eq!(beats.len(), expected.len(), "{beats:?}");
        for (b, e) in beats.iter().zip(&expected) {
            assert!((b - e).abs() < 0.011, "{b} vs {e}");
        }
    }

    #[test]
    fn long_input_does_not_underflow() {
        // 20 minutes at 100 fps: 120,000 frames.
        let p = Params {
            latency_s: 0.0,
            ..Params::default()
        };
        let a = pulses(120_000, 10, 46.875, 0.3); // 128 BPM
        let beats = track(&a, 100.0, 128.0, &p).beats;
        assert!(beats.len() > 2500, "{}", beats.len());
        let last = *beats.last().unwrap();
        let k = ((last * 100.0 - 10.0) / 46.875).round();
        let want = (10.0 + k * 46.875) / 100.0;
        assert!((last - want).abs() < 0.015, "last beat {last} vs {want}");
    }

    #[test]
    fn bridges_a_gap_without_onsets() {
        let p = Params::default();
        let mut a = pulses(3000, 0, 50.0, 0.3);
        for v in &mut a[1000..1600] {
            *v = 0.02;
        }
        let beats = track(&a, 100.0, 120.0, &p).beats;
        let in_gap = beats.iter().filter(|&&b| (10.0..16.0).contains(&b)).count();
        assert!(
            (11..=13).contains(&in_gap),
            "{in_gap} beats in a 6 s gap at 120 BPM"
        );
    }

    #[test]
    fn onset_strength_peaks_at_clicks() {
        let sr = 44_100;
        let mut x = vec![0.0f32; sr as usize * 3];
        for k in 0..6 {
            let at = (0.25 + 0.5 * k as f32) * sr as f32;
            for i in 0..200 {
                x[at as usize + i] = if i % 2 == 0 { 0.8 } else { -0.8 };
            }
        }
        let p = Params::default();
        let a = onset_strength(&x, sr, &p).full;
        for k in 0..6 {
            let t = 0.25 + 0.5 * k as f32;
            let i = (t * p.fps).round() as usize;
            let local = (i.saturating_sub(5)..i + 6)
                .max_by(|&x, &y| a[x].total_cmp(&a[y]))
                .unwrap();
            assert!(
                local.abs_diff(i) <= 2,
                "click {k}: peak at frame {local}, expected {i}"
            );
        }
    }
}

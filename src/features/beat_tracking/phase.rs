//! Beat-grid phase alignment against the audio's transients (added in v1.1).
//!
//! The onset detectors report frame positions, and a transient is first seen by a frame whose
//! window *starts* well before the transient: up to `frame_size - hop_size` samples
//! (about 35 ms at 2048/512). The beat tracker inherits that latency, so v1.0 grids were
//! consistently early.
//!
//! This stage measures the offset directly. It builds a fine-resolution (about 0.7 ms)
//! energy envelope of the audio, and for every beat looks for the steepest energy rise
//! within a small window around the beat. The median offset over all beats is the grid's
//! phase error, and the whole grid is shifted by it. Using the median over hundreds of beats
//! makes the measurement robust to beats that fall on silence or off-beat hits.

/// Envelope hop in samples (≈0.73 ms at 44.1 kHz).
const ENV_HOP: usize = 32;
/// Envelope window in samples (≈2.9 ms at 44.1 kHz); positions refer to the window centre.
const ENV_WIN: usize = 128;
/// Minimum number of beats with a usable transient before a correction is applied.
const MIN_BEATS: usize = 8;

/// Estimate the constant phase offset (in seconds) that best aligns `beats` with the energy
/// transients in `samples`. Add the returned value to every beat time.
///
/// `max_offset_s` bounds the search on each side of every beat (it is also capped at 40 % of
/// the median beat interval so neighbouring beats are never confused).
///
/// Returns `None` if there are too few beats, or too few beats near a clear transient.
pub fn estimate_grid_phase_offset(
    samples: &[f32],
    sample_rate: u32,
    beats: &[f32],
    max_offset_s: f32,
) -> Option<f32> {
    if sample_rate == 0 || beats.len() < MIN_BEATS || samples.len() < ENV_WIN * 4 {
        return None;
    }

    // Median beat interval caps the search window.
    let mut intervals: Vec<f32> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    intervals.retain(|d| d.is_finite() && *d > 0.0);
    if intervals.is_empty() {
        return None;
    }
    intervals.sort_by(|a, b| a.total_cmp(b));
    let median_interval = intervals[intervals.len() / 2];
    let max_off = max_offset_s.min(0.4 * median_interval).max(0.0);

    // Fine log-energy envelope; env[k] describes the window centred at k*ENV_HOP + ENV_WIN/2.
    let n_env = (samples.len() - ENV_WIN) / ENV_HOP + 1;
    let mut env = Vec::with_capacity(n_env);
    for k in 0..n_env {
        let start = k * ENV_HOP;
        let e: f32 = samples[start..start + ENV_WIN].iter().map(|x| x * x).sum();
        env.push((e / ENV_WIN as f32 + 1e-10).ln());
    }
    let sr = sample_rate as f32;
    let env_time = |k: usize| (k * ENV_HOP + ENV_WIN / 2) as f32 / sr;
    let env_index = |t: f32| ((t * sr - (ENV_WIN / 2) as f32) / ENV_HOP as f32).round();

    // For each beat: position of the steepest log-energy rise within ±max_off.
    let mut offsets: Vec<(f32, f32)> = Vec::with_capacity(beats.len()); // (offset, strength)
    for &b in beats {
        let lo = env_index(b - max_off).max(1.0) as usize;
        let hi = (env_index(b + max_off).max(0.0) as usize).min(n_env.saturating_sub(1));
        if lo >= hi {
            continue;
        }
        let mut best_k = lo;
        let mut best_rise = f32::NEG_INFINITY;
        for k in lo..=hi {
            let rise = env[k] - env[k - 1];
            if rise > best_rise {
                best_rise = rise;
                best_k = k;
            }
        }
        // A rise of ln(4) ≈ 6 dB in one envelope hop is a clear transient.
        if best_rise >= 4.0f32.ln() {
            // The rise is between envelope points k-1 and k; use the midpoint.
            let t = 0.5 * (env_time(best_k - 1) + env_time(best_k));
            offsets.push((t - b, best_rise));
        }
    }

    if offsets.len() < MIN_BEATS.max(beats.len() / 4) {
        return None;
    }
    offsets.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(offsets[offsets.len() / 2].0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 44_100;

    fn clicks(period_s: f32, first_s: f32, total_s: f32) -> Vec<f32> {
        let n = (total_s * SR as f32) as usize;
        let mut x = vec![0.0f32; n];
        let mut t = first_s;
        while t < total_s {
            let s0 = (t * SR as f32).round() as usize;
            for i in 0..1500 {
                if s0 + i < n {
                    x[s0 + i] += (-(i as f32) / 250.0).exp() * ((i as f32) * 0.3).sin();
                }
            }
            t += period_s;
        }
        x
    }

    #[test]
    fn measures_early_grid_offset() {
        let period = 0.5;
        let x = clicks(period, 0.25, 20.0);
        // Grid that is 35 ms early.
        let beats: Vec<f32> = (0..39).map(|i| 0.25 + i as f32 * period - 0.035).collect();
        let off = estimate_grid_phase_offset(&x, SR, &beats, 0.08).unwrap();
        assert!((off - 0.035).abs() <= 0.002, "offset {:.4}", off);
    }

    #[test]
    fn measures_late_grid_offset() {
        let period = 60.0 / 128.0;
        let x = clicks(period, 0.1, 20.0);
        let beats: Vec<f32> = (0..40).map(|i| 0.1 + i as f32 * period + 0.020).collect();
        let off = estimate_grid_phase_offset(&x, SR, &beats, 0.08).unwrap();
        assert!((off + 0.020).abs() <= 0.002, "offset {:.4}", off);
    }

    #[test]
    fn aligned_grid_has_near_zero_offset() {
        let period = 0.5;
        let x = clicks(period, 0.25, 20.0);
        let beats: Vec<f32> = (0..39).map(|i| 0.25 + i as f32 * period).collect();
        let off = estimate_grid_phase_offset(&x, SR, &beats, 0.08).unwrap();
        assert!(off.abs() <= 0.002, "offset {:.4}", off);
    }

    #[test]
    fn no_correction_without_transients() {
        let x = vec![0.1f32; SR as usize * 10]; // DC, no transients
        let beats: Vec<f32> = (0..16).map(|i| 0.5 + i as f32 * 0.5).collect();
        assert!(estimate_grid_phase_offset(&x, SR, &beats, 0.08).is_none());
        assert!(estimate_grid_phase_offset(&x, SR, &beats[..4], 0.08).is_none());
    }
}

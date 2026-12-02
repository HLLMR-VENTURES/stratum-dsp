//! Fine BPM refinement by period folding (added in v1.1).
//!
//! The tempogram estimators pick the right tempo *family* but are only precise to roughly the
//! novelty frame period (about 11.6 ms at 44.1 kHz / hop 512), which near 128–175 BPM is
//! worth several BPM. This stage takes the coarse estimate and searches a narrow window
//! around it with sub-frame precision.
//!
//! # Method
//!
//! For a candidate beat period `P` (in novelty frames, fractional), the novelty curve is folded
//! modulo `P` into a fixed number of phase bins (with linear interpolation between bins).
//! When `P` matches the true period, onsets from every beat land in the same phase bin and
//! the folded profile is sharply peaked. A slightly wrong period makes the phase drift by a
//! little on every beat, which smears the peak over the course of the track. The score is the
//! fraction of total novelty that falls in the peak bin.
//!
//! Because drift accumulates over every beat in the track, the precision improves with track
//! length: a 0.01 BPM error on a 6-minute track at 128 BPM drifts by about two novelty frames.
//!
//! The search window is narrow (±3 % by default), so the tempo family chosen upstream
//! (e.g. 87 vs 174 BPM) is never changed here.

/// Result of [`refine_bpm`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RefinedBpm {
    /// Refined BPM.
    pub bpm: f32,
    /// Fold score at the refined BPM (fraction of novelty in the peak phase bin, 0..1).
    pub score: f32,
    /// Fold score at the coarse (input) BPM, for comparison.
    pub coarse_score: f32,
}

/// Number of beat-frequency harmonics combined in the coherence score.
const HARMONICS: usize = 4;

/// If the refined BPM is within this distance of a whole number and the whole number scores
/// essentially as well, report the whole number (most produced dance music is integer BPM).
const INTEGER_SNAP_MAX_DIST: f32 = 0.05;
const INTEGER_SNAP_MIN_SCORE_RATIO: f32 = 0.985;

/// Refine a coarse BPM estimate against a novelty (onset strength) curve.
///
/// # Arguments
///
/// * `novelty` - Onset novelty curve, one value per analysis frame (non-negative)
/// * `frame_rate` - Novelty frames per second (`sample_rate / hop_size`)
/// * `coarse_bpm` - Starting estimate (its tempo family is preserved)
/// * `search_fraction` - Half-width of the search window as a fraction of `coarse_bpm`
///   (0.03 = ±3 %)
///
/// # Returns
///
/// `None` when the inputs are unusable (empty/flat novelty, non-positive tempo, or fewer
/// than 8 beats of material). Otherwise the best-scoring BPM in the window; when nothing
/// beats the coarse estimate, the coarse estimate itself is returned.
pub fn refine_bpm(
    novelty: &[f32],
    frame_rate: f32,
    coarse_bpm: f32,
    search_fraction: f32,
) -> Option<RefinedBpm> {
    refine_bpm_within(
        novelty,
        frame_rate,
        coarse_bpm,
        search_fraction,
        0.0,
        f32::INFINITY,
    )
}

/// [`refine_bpm`] with the search window cut to `[min_bpm, max_bpm]`, so the refined BPM
/// never leaves the configured range (1.3.0 review finding 14).
pub(crate) fn refine_bpm_within(
    novelty: &[f32],
    frame_rate: f32,
    coarse_bpm: f32,
    search_fraction: f32,
    min_bpm: f32,
    max_bpm: f32,
) -> Option<RefinedBpm> {
    if !(coarse_bpm.is_finite() && coarse_bpm > 0.0 && frame_rate.is_finite() && frame_rate > 0.0) {
        return None;
    }
    let duration_s = novelty.len() as f32 / frame_rate;
    if duration_s * coarse_bpm / 60.0 < 8.0 {
        return None; // too few beats to measure drift
    }
    let total: f64 = novelty
        .iter()
        .filter(|v| v.is_finite() && **v > 0.0)
        .map(|&v| v as f64)
        .sum();
    if total <= 1e-12 {
        return None;
    }

    let score_at = |bpm: f32| -> f32 { fold_score(novelty, frame_rate, bpm, total) };

    let frac = search_fraction.clamp(0.001, 0.2);
    let lo = (coarse_bpm * (1.0 - frac)).max(min_bpm);
    let hi = (coarse_bpm * (1.0 + frac)).min(max_bpm);
    if lo.is_nan() || hi.is_nan() || lo > hi {
        return None; // coarse estimate outside the allowed range
    }

    // Stage 1: coarse grid (0.05 BPM).
    let (mut best_bpm, mut best_score) = grid_search(lo, hi, 0.05, &score_at);
    // Stage 2: fine grid (0.005 BPM) around the stage-1 winner.
    let (fine_bpm, fine_score) = grid_search(
        (best_bpm - 0.06).max(min_bpm),
        (best_bpm + 0.06).min(max_bpm),
        0.005,
        &score_at,
    );
    if fine_score > best_score {
        best_bpm = fine_bpm;
        best_score = fine_score;
    }

    let coarse_score = score_at(coarse_bpm);
    if coarse_score >= best_score {
        return Some(RefinedBpm {
            bpm: coarse_bpm,
            score: coarse_score,
            coarse_score,
        });
    }

    // Prefer the nearest whole-number BPM when it explains the data essentially as well.
    let rounded = best_bpm.round();
    if (best_bpm - rounded).abs() <= INTEGER_SNAP_MAX_DIST && (min_bpm..=max_bpm).contains(&rounded)
    {
        let rounded_score = score_at(rounded);
        if rounded_score >= best_score * INTEGER_SNAP_MIN_SCORE_RATIO {
            best_bpm = rounded;
            best_score = rounded_score;
        }
    }

    Some(RefinedBpm {
        bpm: best_bpm,
        score: best_score,
        coarse_score,
    })
}

fn grid_search(lo: f32, hi: f32, step: f32, score_at: &impl Fn(f32) -> f32) -> (f32, f32) {
    let n = ((hi - lo) / step).round().max(0.0) as usize;
    let mut best = (lo, f32::NEG_INFINITY);
    for i in 0..=n {
        let bpm = lo + step * i as f32;
        if bpm <= 0.0 {
            continue;
        }
        let s = score_at(bpm);
        if s > best.1 {
            best = (bpm, s);
        }
    }
    best
}

/// Harmonic phase coherence of the novelty curve at `bpm`, in 0..1.
///
/// For each harmonic `h` of the beat frequency this is the magnitude of the novelty-weighted
/// mean phasor `|Σ v[i]·exp(-j·2π·h·i/P)| / Σ v[i]` (a single DFT bin evaluated at an
/// arbitrary, non-integer frequency). Averaging several harmonics keeps the score meaningful
/// when the coarse estimate is a sub-multiple of the pulse (e.g. 87 for a 174 BPM track,
/// where the fundamental cancels but the 2nd harmonic is strong).
///
/// Unlike binning onsets into a phase histogram, this is a smooth function of the period,
/// so its maximum can be located well below one novelty frame.
fn fold_score(novelty: &[f32], frame_rate: f32, bpm: f32, total: f64) -> f32 {
    let period_frames = frame_rate as f64 * 60.0 / bpm as f64;
    let mut acc = 0.0f64;
    for h in 1..=HARMONICS {
        let w = std::f64::consts::TAU * h as f64 / period_frames;
        // Phasor recurrence instead of sin/cos per sample.
        let (step_im, step_re) = (-w).sin_cos();
        let (mut re, mut im) = (1.0f64, 0.0f64);
        let (mut sum_re, mut sum_im) = (0.0f64, 0.0f64);
        for (i, &v) in novelty.iter().enumerate() {
            if v.is_finite() && v > 0.0 {
                sum_re += v as f64 * re;
                sum_im += v as f64 * im;
            }
            let nre = re * step_re - im * step_im;
            im = re * step_im + im * step_re;
            re = nre;
            // Renormalize occasionally to stop magnitude drift.
            if i % 4096 == 4095 {
                let mag = (re * re + im * im).sqrt();
                re /= mag;
                im /= mag;
            }
        }
        acc += (sum_re * sum_re + sum_im * sum_im).sqrt() / total;
    }
    (acc / HARMONICS as f64) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_RATE: f32 = 44_100.0 / 512.0;

    /// Impulse novelty at an exact (fractional) beat period.
    fn impulses(bpm: f32, seconds: f32) -> Vec<f32> {
        let n = (seconds * FRAME_RATE) as usize;
        let mut v = vec![0.0f32; n];
        let period = FRAME_RATE as f64 * 60.0 / bpm as f64;
        let mut t = 0.0f64;
        while (t as usize) < n {
            // Spread each onset over two frames in proportion, like a real onset would.
            let i = t.floor() as usize;
            let f = (t - t.floor()) as f32;
            v[i] += 1.0 - f;
            if i + 1 < n {
                v[i + 1] += f;
            }
            t += period;
        }
        v
    }

    #[test]
    fn refines_quantized_estimate_to_true_tempo() {
        let nov = impulses(128.0, 60.0);
        let r = refine_bpm(&nov, FRAME_RATE, 127.0, 0.03).unwrap();
        assert!((r.bpm - 128.0).abs() <= 0.02, "got {}", r.bpm);
        assert!(r.score > r.coarse_score);
    }

    #[test]
    fn keeps_non_integer_tempo() {
        let nov = impulses(124.5, 60.0);
        let r = refine_bpm(&nov, FRAME_RATE, 123.0, 0.03).unwrap();
        assert!((r.bpm - 124.5).abs() <= 0.02, "got {}", r.bpm);
    }

    #[test]
    fn preserves_tempo_family() {
        // Half-time coarse estimate must stay half-time (87), not jump to 174.
        let nov = impulses(174.0, 60.0);
        let r = refine_bpm(&nov, FRAME_RATE, 86.0, 0.03).unwrap();
        assert!((r.bpm - 87.0).abs() <= 0.05, "got {}", r.bpm);
    }

    // 1.3.0 review finding 14: the ±3 % window ignored the configured BPM range.
    #[test]
    fn bounded_refinement_stays_in_range() {
        let nov = impulses(243.0, 60.0);
        let free = refine_bpm(&nov, FRAME_RATE, 239.0, 0.03).unwrap();
        assert!(
            free.bpm > 240.0,
            "unbounded refinement should leave the range: {}",
            free.bpm
        );
        let r = refine_bpm_within(&nov, FRAME_RATE, 239.0, 0.03, 40.0, 240.0).unwrap();
        assert!(r.bpm <= 240.0, "got {}", r.bpm);
        let r =
            refine_bpm_within(&impulses(39.0, 120.0), FRAME_RATE, 41.0, 0.03, 40.0, 240.0).unwrap();
        assert!(r.bpm >= 40.0, "got {}", r.bpm);
        // Same result as `refine_bpm` when the range does not bind.
        let nov = impulses(128.0, 60.0);
        assert_eq!(
            refine_bpm_within(&nov, FRAME_RATE, 127.0, 0.03, 40.0, 240.0),
            refine_bpm(&nov, FRAME_RATE, 127.0, 0.03)
        );
    }

    #[test]
    fn rejects_unusable_input() {
        assert!(refine_bpm(&[], FRAME_RATE, 128.0, 0.03).is_none());
        assert!(refine_bpm(&vec![0.0; 5000], FRAME_RATE, 128.0, 0.03).is_none());
        assert!(refine_bpm(&impulses(128.0, 60.0), FRAME_RATE, 0.0, 0.03).is_none());
        assert!(refine_bpm(&impulses(128.0, 2.0), FRAME_RATE, 128.0, 0.03).is_none());
    }
}

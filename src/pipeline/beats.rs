use crate::analysis::result::BeatGrid;
use crate::features::beat_tracking::grid_from_beat_times;
use crate::features::beat_tracking::state_space::{bar_phase, onset_strength, track, Params};

/// Meters `bar_phase` chooses from; the first is the default.
const METERS: [usize; 2] = [4, 3];

/// How much better (relative) 3/4 must fit than 4/4 to be chosen. On Ballroom, 0.3 calls
/// 0.2 % of 4/4 tracks 3/4 and finds a quarter of the waltzes; dance music is nearly all 4/4,
/// so a false 3/4 is the costlier mistake (see the phase 4 plan).
const METER_MARGIN: f32 = 0.3;

/// Below this onset evidence (see `Tracked::evidence`) there is no beat to follow and the grid
/// is empty. Rhythmless signals (a sine, white or brown noise, a sweep, a pad with hiss) score
/// 1.03–1.09; on Ballroom the 14 tracks below 1.1 have a mean beat F-measure of 28 %.
const MIN_EVIDENCE: f32 = 1.1;

/// Onset evidence at which a grid gets full credit in `grid_stability`. On Ballroom, tracks at
/// 1.5 or more have a mean beat F-measure of 84 %, against 42–68 % between 1.1 and 1.5.
const FULL_EVIDENCE: f32 = 1.5;

fn empty_grid() -> BeatGrid {
    BeatGrid {
        downbeats: vec![],
        beats: vec![],
        bars: vec![],
    }
}

/// State-space beat tracking on the trimmed audio (v2 phase 4). Times are in trimmed-audio
/// seconds. Returns (grid, stability); an empty grid with stability 0.0 when tracking is
/// impossible.
///
/// The tracker searches tempos within ±10 % of the tempo stage's `bpm`, so the grid follows
/// the reported tempo family.
pub(crate) fn track_beats(trimmed: &[f32], sample_rate: u32, bpm: f32) -> (BeatGrid, f32) {
    if !bpm.is_finite() || bpm <= 0.0 || trimmed.is_empty() || sample_rate == 0 {
        log::debug!("Skipping beat tracking: BPM={:.2}", bpm);
        return (empty_grid(), 0.0);
    }
    let params = Params::default();
    let strength = onset_strength(trimmed, sample_rate, &params);
    let tracked = track(&strength.full, strength.fps, bpm, &params);
    if tracked.evidence < MIN_EVIDENCE {
        log::debug!(
            "No beat grid: onset evidence {:.2} below {MIN_EVIDENCE} (no clear rhythm)",
            tracked.evidence
        );
        return (empty_grid(), 0.0);
    }
    // Stability: steady intervals (before smoothing) and beats that sit on onsets. Smoothed
    // intervals alone would be near 1 for any grid.
    let support =
        ((tracked.evidence - MIN_EVIDENCE) / (FULL_EVIDENCE - MIN_EVIDENCE)).clamp(0.0, 1.0);
    let stability = (tracked.regularity * support).clamp(0.0, 1.0);
    // Smoothing and the latency shift can push the last beat past the end of the audio.
    let duration = trimmed.len() as f64 / sample_rate as f64;
    let beats_s: Vec<f64> = tracked
        .beats
        .into_iter()
        .filter(|&b| b < duration)
        .collect();
    let (meter, phase) = bar_phase(
        &beats_s,
        &strength.low,
        strength.fps,
        &params,
        &METERS,
        METER_MARGIN,
    );
    let beats: Vec<f32> = beats_s.iter().map(|&t| t as f32).collect();
    match grid_from_beat_times(&beats, meter, phase) {
        Some(grid) => {
            log::debug!(
                "Beat grid: {} beats, {} downbeats ({}/4 time), stability={:.3}",
                grid.beats.len(),
                grid.downbeats.len(),
                meter,
                stability
            );
            (grid, stability)
        }
        None => {
            log::debug!("Beat tracking found no beats");
            (empty_grid(), 0.0)
        }
    }
}

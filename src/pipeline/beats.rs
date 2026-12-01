use crate::analysis::result::BeatGrid;
use crate::features::beat_tracking::generate_beat_grid;
use crate::features::beat_tracking::phase::estimate_grid_phase_offset;

fn empty_grid() -> BeatGrid {
    BeatGrid {
        downbeats: vec![],
        beats: vec![],
        bars: vec![],
    }
}

/// HMM beat grid, then v1.1 phase alignment. Times are in trimmed-audio seconds.
/// Returns (grid, stability); an empty grid with stability 0.0 when tracking is impossible.
pub(crate) fn track_beats(
    trimmed: &[f32],
    sample_rate: u32,
    bpm: f32,
    bpm_confidence: f32,
    onsets_for_beat_tracking: &[usize],
    energy_onset_count: usize,
) -> (BeatGrid, f32) {
    let (beat_grid, grid_stability) = if bpm > 0.0 && onsets_for_beat_tracking.len() >= 2 {
        // Convert onsets from sample indices to seconds
        let onsets_seconds: Vec<f32> = onsets_for_beat_tracking
            .iter()
            .map(|&sample_idx| sample_idx as f32 / sample_rate as f32)
            .collect();

        // Generate beat grid using HMM Viterbi algorithm
        match generate_beat_grid(bpm, bpm_confidence, &onsets_seconds, sample_rate) {
            Ok((grid, stability)) => {
                log::debug!(
                    "Beat grid generated: {} beats, {} downbeats, stability={:.3}",
                    grid.beats.len(),
                    grid.downbeats.len(),
                    stability
                );
                (grid, stability)
            }
            Err(e) => {
                log::warn!("Beat tracking failed: {}, using empty grid", e);
                (empty_grid(), 0.0)
            }
        }
    } else {
        log::debug!(
            "Skipping beat tracking: BPM={:.2}, onsets={}",
            bpm,
            energy_onset_count
        );
        (empty_grid(), 0.0)
    };

    // v1.1: align the grid's phase to the audio's transients. Onset frames are stamped at the
    // start of the analysis window that first contains a transient, which made v1.0 grids
    // ~35 ms early. Measure the constant offset against a fine energy envelope and shift.
    let beat_grid = if beat_grid.beats.len() >= 8 {
        match estimate_grid_phase_offset(trimmed, sample_rate, &beat_grid.beats, 0.08) {
            Some(off) if off.abs() > 1e-4 => {
                log::debug!("Beat grid phase correction: {:+.1} ms", off * 1000.0);
                super::shift_grid(beat_grid, off)
            }
            _ => beat_grid,
        }
    } else {
        beat_grid
    };

    (beat_grid, grid_stability)
}

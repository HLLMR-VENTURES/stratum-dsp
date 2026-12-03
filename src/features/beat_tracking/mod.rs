//! Beat tracking modules
//!
//! The state-space beat tracker and the helpers around it:
//! - [`phase`]: beat phase / downbeat selection
//! - [`tempo_variation`]: tempo variation detection
//! - [`time_signature`]: time signature detection
//!
//! `analyze_audio` and `analyze_bpm` call the tracker through the pipeline; the 1.x
//! onset-list API (`generate_beat_grid`) was removed in 2.0.

pub mod phase;
pub(crate) mod state_space;
pub mod tempo_variation;
pub mod time_signature;

use crate::analysis::result::BeatGrid;

/// Beat grid from beat times decoded by the state-space tracker (v2 phase 4). Every
/// `meter`-th beat from index `phase` is a downbeat and starts a bar.
pub(crate) fn grid_from_beat_times(beats: &[f32], meter: usize, phase: usize) -> Option<BeatGrid> {
    if beats.is_empty() || meter == 0 {
        return None;
    }
    let downbeats: Vec<f32> = beats.iter().skip(phase).step_by(meter).copied().collect();
    Some(BeatGrid {
        bars: downbeats.clone(),
        downbeats,
        beats: beats.to_vec(),
    })
}

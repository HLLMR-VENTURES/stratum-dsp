//! Internal analysis stages. `analyze_audio`, `analyze_bpm` and `analyze_key` are compositions
//! of these functions. Times inside the pipeline are relative to the silence-trimmed audio
//! until the public entry point shifts them back (see `Prepared::trim_offset_seconds`).

pub(crate) mod beats;
pub(crate) mod key;
pub(crate) mod onsets;
pub(crate) mod preprocess;
pub(crate) mod report;
pub(crate) mod spectrogram;
pub(crate) mod tempo;

use crate::analysis::result::BeatGrid;

/// Add `offset_seconds` to every time in `grid`, clamping at 0.
pub(crate) fn shift_grid(grid: BeatGrid, offset_seconds: f32) -> BeatGrid {
    let shift = |v: Vec<f32>| -> Vec<f32> {
        v.into_iter()
            .map(|t| (t + offset_seconds).max(0.0))
            .collect()
    };
    BeatGrid {
        downbeats: shift(grid.downbeats),
        beats: shift(grid.beats),
        bars: shift(grid.bars),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_grid_moves_every_time_and_clamps_at_zero() {
        let g = BeatGrid {
            downbeats: vec![0.01],
            beats: vec![0.01, 0.5],
            bars: vec![1.0],
        };
        let s = shift_grid(g, -0.02);
        assert_eq!(s.downbeats, vec![0.0]);
        assert_eq!(s.beats, vec![0.0, 0.48]);
        assert_eq!(s.bars, vec![0.98]);
    }
}

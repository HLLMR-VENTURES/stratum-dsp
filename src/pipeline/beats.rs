use crate::analysis::result::BeatGrid;
use crate::features::beat_tracking::grid_from_beat_times;
use crate::features::beat_tracking::state_space::{
    bar_phase, beat_evidence, interval_regularity, onset_strength, track, Params,
};
use crate::features::period::octave;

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

/// Result of the rhythm stage: the reported BPM (after the octave choice), the beat grid and
/// its stability.
pub(crate) struct Rhythm {
    pub bpm: f32,
    pub grid: BeatGrid,
    pub stability: f32,
    /// The octave choice doubled the tempo stage's BPM.
    pub doubled: bool,
}

fn empty_grid() -> BeatGrid {
    BeatGrid::default()
}

/// Tempo octave choice (v2 phase 5) and state-space beat tracking (v2 phase 4) on the trimmed
/// audio, sharing one onset-strength computation. `bpm` is the tempo stage's estimate; the
/// returned BPM is that or double it (`octave::choose`, never above `max_bpm`). Beat times are
/// in trimmed-audio seconds; the grid is empty with stability 0.0 when tracking is impossible.
///
/// The tracker searches tempos within ±10 % of the returned BPM, so the grid follows the
/// reported tempo family.
pub(crate) fn track_beats(trimmed: &[f32], sample_rate: u32, bpm: f32, max_bpm: f32) -> Rhythm {
    let empty = |bpm, doubled| Rhythm {
        bpm,
        grid: empty_grid(),
        stability: 0.0,
        doubled,
    };
    if !bpm.is_finite() || bpm <= 0.0 || trimmed.is_empty() || sample_rate == 0 {
        log::debug!("Skipping beat tracking: BPM={:.2}", bpm);
        return empty(bpm, false);
    }
    let params = Params::default();
    let strength = onset_strength(trimmed, sample_rate, &params);
    let tracked = track(&strength.full, strength.fps, bpm, &params);
    if tracked.evidence < MIN_EVIDENCE {
        log::debug!(
            "No beat grid: onset evidence {:.2} below {MIN_EVIDENCE} (no clear rhythm)",
            tracked.evidence
        );
        return empty(bpm, false);
    }
    // The octave choice runs only where there is a beat to follow: on rhythmless input the
    // periodicity of a near-empty band is noise. A doubled tempo is tracked again, and kept
    // only if its beats also land on onsets.
    let (bpm, tracked, doubled) = match octave::choose(&strength, bpm, max_bpm) {
        doubled if doubled != bpm => {
            let retracked = track(&strength.full, strength.fps, doubled, &params);
            if retracked.evidence >= MIN_EVIDENCE {
                (doubled, retracked, true)
            } else {
                (bpm, tracked, false)
            }
        }
        _ => (bpm, tracked, false),
    };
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
            Rhythm {
                bpm,
                grid,
                stability,
                doubled,
            }
        }
        None => {
            log::debug!("Beat tracking found no beats");
            empty(bpm, doubled)
        }
    }
}

/// What [`fit_beats`] found for a caller's beats.
pub(crate) struct Fitted {
    /// Same formula as the tracker's `Rhythm::stability`.
    pub stability: f32,
    /// Beats per bar (from `METERS`).
    pub meter: usize,
    /// Index, in the caller's full beat list, of the first downbeat (`< meter`).
    pub phase: usize,
}

/// Scores caller-supplied beats against the audio and chooses the meter and downbeat phase,
/// the way `track_beats` does for its own beats. `beats` are in trimmed-audio seconds and
/// may extend past either end of `trimmed`; only those inside it are scored.
pub(crate) fn fit_beats(trimmed: &[f32], sample_rate: u32, beats: &[f64]) -> Fitted {
    let none = Fitted {
        stability: 0.0,
        meter: METERS[0],
        phase: 0,
    };
    if trimmed.is_empty() || sample_rate == 0 {
        return none;
    }
    let duration = trimmed.len() as f64 / sample_rate as f64;
    let first_inside = beats.iter().position(|&b| b >= 0.0).unwrap_or(beats.len());
    let inside: Vec<f64> = beats[first_inside..]
        .iter()
        .copied()
        .take_while(|&b| b < duration)
        .collect();
    if inside.len() < 2 {
        return none;
    }
    let params = Params::default();
    let strength = onset_strength(trimmed, sample_rate, &params);
    // Beat times include the tracker's latency; frame positions do not (see `track`).
    let frames: Vec<f64> = inside
        .iter()
        .map(|&b| (b - params.latency_s as f64) * strength.fps)
        .collect();
    let evidence = beat_evidence(&strength.full, &frames);
    let regularity = interval_regularity(&inside);
    let support = ((evidence - MIN_EVIDENCE) / (FULL_EVIDENCE - MIN_EVIDENCE)).clamp(0.0, 1.0);
    let stability = (regularity * support).clamp(0.0, 1.0);
    let (meter, phase) = bar_phase(
        &inside,
        &strength.low,
        strength.fps,
        &params,
        &METERS,
        METER_MARGIN,
    );
    log::debug!(
        "Caller beats: {} of {} inside the audio, evidence {:.2}, stability {:.3}, {}/4",
        inside.len(),
        beats.len(),
        evidence,
        stability,
        meter
    );
    Fitted {
        stability,
        meter,
        phase: (first_inside + phase) % meter,
    }
}

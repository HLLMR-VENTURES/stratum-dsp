//! Beat-tracking metrics, following mir_eval's `beat` module (Davies, Degara & Plumbley 2009).
//!
//! All functions take beat times in seconds, sorted ascending. As in mir_eval, callers trim
//! beats before 5 s first (`trim`), because annotators and trackers both need time to lock on.

/// mir_eval's default `min_beat_time`.
pub const MIN_BEAT_TIME: f64 = 5.0;

/// mir_eval's default F-measure window (±70 ms).
pub const F_MEASURE_WINDOW: f64 = 0.07;

/// mir_eval's default phase and period thresholds for the continuity metrics.
const CONTINUITY_THRESHOLD: f64 = 0.175;

/// Drops beats before `MIN_BEAT_TIME`.
pub fn trim(beats: &[f64]) -> Vec<f64> {
    beats
        .iter()
        .copied()
        .filter(|&b| b >= MIN_BEAT_TIME)
        .collect()
}

/// Size of a maximum one-to-one matching between `reference` and `estimated`, where a pair
/// matches if the two times are within `window`. Both inputs are sorted. When the window is
/// shorter than half the smallest gap between events (always the case for beats at ±70 ms),
/// the greedy two-pointer scan finds a maximum matching, the same size mir_eval's
/// `match_events` finds.
fn match_count(reference: &[f64], estimated: &[f64], window: f64) -> usize {
    let (mut i, mut j, mut n) = (0, 0, 0);
    while i < reference.len() && j < estimated.len() {
        let d = estimated[j] - reference[i];
        if d.abs() <= window {
            n += 1;
            i += 1;
            j += 1;
        } else if d < 0.0 {
            j += 1;
        } else {
            i += 1;
        }
    }
    n
}

/// F-measure with a ±`window` tolerance (mir_eval `beat.f_measure`). 0 when either list is empty.
pub fn f_measure(reference: &[f64], estimated: &[f64], window: f64) -> f64 {
    if reference.is_empty() || estimated.is_empty() {
        return 0.0;
    }
    let matched = match_count(reference, estimated, window) as f64;
    let precision = matched / estimated.len() as f64;
    let recall = matched / reference.len() as f64;
    if precision + recall == 0.0 {
        0.0
    } else {
        2.0 * precision * recall / (precision + recall)
    }
}

/// Continuity scores (mir_eval `beat.continuity`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Continuity {
    /// Longest correct run, at the annotated metrical level.
    pub cml_c: f64,
    /// All correct beats, at the annotated metrical level.
    pub cml_t: f64,
    /// Longest correct run, allowing double, half and off-beat grids.
    pub aml_c: f64,
    /// All correct beats, allowing double, half and off-beat grids.
    pub aml_t: f64,
}

/// The reference at its own level, off-beat, double tempo, half tempo (odd) and half tempo
/// (even), as in mir_eval's `_get_reference_beat_variations`.
fn reference_variations(reference: &[f64]) -> Vec<Vec<f64>> {
    // Linear interpolation at indices 0, 0.5, 1, ..., n-1.
    let mut double = Vec::with_capacity(reference.len() * 2);
    for i in 0..reference.len() {
        double.push(reference[i]);
        if i + 1 < reference.len() {
            double.push(0.5 * (reference[i] + reference[i + 1]));
        }
    }
    let off_beat: Vec<f64> = double.iter().skip(1).step_by(2).copied().collect();
    let half_odd: Vec<f64> = reference.iter().step_by(2).copied().collect();
    let half_even: Vec<f64> = reference.iter().skip(1).step_by(2).copied().collect();
    vec![reference.to_vec(), off_beat, double, half_odd, half_even]
}

/// (longest correct run, total correct) as fractions, for one reference variation.
fn continuity_one(reference: &[f64], estimated: &[f64]) -> (f64, f64) {
    let n = reference.len().max(estimated.len());
    let mut used = vec![false; reference.len()];
    let mut success = vec![false; estimated.len()];
    for m in 0..estimated.len() {
        let (nearest, min_diff) = reference
            .iter()
            .enumerate()
            .map(|(k, &r)| (k, (estimated[m] - r).abs()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("reference is not empty");
        if used[nearest] {
            continue;
        }
        let (phase, period) = if m == 0 || nearest == 0 {
            // First beat or first annotation: look forward.
            let ref_interval = if nearest + 1 < reference.len() {
                reference[nearest + 1] - reference[nearest]
            } else if nearest > 0 {
                reference[nearest] - reference[nearest - 1]
            } else {
                0.0
            };
            let est_interval = if m + 1 < estimated.len() {
                estimated[m + 1] - estimated[m]
            } else if m > 0 {
                estimated[m] - estimated[m - 1]
            } else {
                0.0
            };
            if ref_interval == 0.0 {
                (f64::INFINITY, f64::INFINITY)
            } else {
                (
                    (min_diff / ref_interval).abs(),
                    (1.0 - est_interval / ref_interval).abs(),
                )
            }
        } else {
            let ref_interval = reference[nearest] - reference[nearest - 1];
            let est_interval = estimated[m] - estimated[m - 1];
            if ref_interval == 0.0 {
                (f64::INFINITY, f64::INFINITY)
            } else {
                (
                    (min_diff / ref_interval).abs(),
                    (1.0 - est_interval / ref_interval).abs(),
                )
            }
        };
        if phase < CONTINUITY_THRESHOLD && period < CONTINUITY_THRESHOLD {
            used[nearest] = true;
            success[m] = true;
        }
    }
    let total = success.iter().filter(|&&s| s).count();
    let mut longest = 0;
    let mut run = 0;
    for &s in &success {
        run = if s { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    (longest as f64 / n as f64, total as f64 / n as f64)
}

/// CMLc, CMLt, AMLc and AMLt. All 0 when either list is empty.
pub fn continuity(reference: &[f64], estimated: &[f64]) -> Continuity {
    if reference.is_empty() || estimated.is_empty() {
        return Continuity {
            cml_c: 0.0,
            cml_t: 0.0,
            aml_c: 0.0,
            aml_t: 0.0,
        };
    }
    let scores: Vec<(f64, f64)> = reference_variations(reference)
        .iter()
        .filter(|v| !v.is_empty())
        .map(|v| continuity_one(v, estimated))
        .collect();
    Continuity {
        cml_c: scores[0].0,
        cml_t: scores[0].1,
        aml_c: scores.iter().map(|s| s.0).fold(0.0, f64::max),
        aml_t: scores.iter().map(|s| s.1).fold(0.0, f64::max),
    }
}

/// Parses an annotation file with lines `time [beat_in_bar]`. Returns (beats, downbeats);
/// a downbeat is a beat numbered 1. Files without beat numbers give no downbeats.
pub fn parse_annotation(text: &str) -> Result<(Vec<f64>, Vec<f64>), String> {
    let mut beats = Vec::new();
    let mut downbeats = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let mut fields = line.split_whitespace();
        let Some(time) = fields.next() else { continue };
        let time: f64 = time
            .parse()
            .map_err(|e| format!("line {}: time {time:?}: {e}", n + 1))?;
        beats.push(time);
        if let Some(position) = fields.next() {
            let position: f64 = position
                .parse()
                .map_err(|e| format!("line {}: beat number {position:?}: {e}", n + 1))?;
            if position == 1.0 {
                downbeats.push(time);
            }
        }
    }
    beats.sort_by(f64::total_cmp);
    downbeats.sort_by(f64::total_cmp);
    Ok((beats, downbeats))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(start: f64, period: f64, n: usize) -> Vec<f64> {
        (0..n).map(|i| start + i as f64 * period).collect()
    }

    #[test]
    fn perfect_estimate_scores_one() {
        let r = grid(5.0, 0.5, 40);
        assert_eq!(f_measure(&r, &r, F_MEASURE_WINDOW), 1.0);
        let c = continuity(&r, &r);
        assert_eq!((c.cml_c, c.cml_t, c.aml_c, c.aml_t), (1.0, 1.0, 1.0, 1.0));
    }

    #[test]
    fn f_measure_counts_matches_within_the_window() {
        let r = grid(5.0, 0.5, 10);
        let mut e = r.clone();
        e[3] += 0.069; // still a match
        e[7] += 0.071; // a miss: a false positive and a false negative
        let f = f_measure(&r, &e, F_MEASURE_WINDOW);
        assert!((f - 0.9).abs() < 1e-12, "{f}");
    }

    #[test]
    fn off_beat_grid_fails_cml_but_passes_aml() {
        let r = grid(5.0, 0.5, 40);
        let e = grid(5.25, 0.5, 40);
        assert_eq!(f_measure(&r, &e, F_MEASURE_WINDOW), 0.0);
        let c = continuity(&r, &e);
        assert_eq!(c.cml_t, 0.0);
        assert!(c.aml_t > 0.95, "{c:?}");
    }

    #[test]
    fn double_tempo_estimate_passes_aml_only() {
        let r = grid(5.0, 0.5, 40);
        let e = grid(5.0, 0.25, 79);
        let c = continuity(&r, &e);
        assert!(c.cml_t < 0.1, "{c:?}");
        assert!(c.aml_t > 0.95, "{c:?}");
    }

    #[test]
    fn longest_run_breaks_at_a_wrong_beat() {
        let r = grid(5.0, 0.5, 20);
        let mut e = r.clone();
        e[10] += 0.2; // outside 17.5 % of the 0.5 s interval
        let c = continuity(&r, &e);
        assert!((c.cml_t - 18.0 / 20.0).abs() < 1e-12, "{c:?}"); // beat 10 and 11 (period) fail
        assert!((c.cml_c - 10.0 / 20.0).abs() < 1e-12, "{c:?}");
    }

    #[test]
    fn parses_beat_numbers_into_downbeats() {
        let (b, d) =
            parse_annotation("0.19 4\n0.85 1\n1.47 2\n\n2.08 3\n2.68 4\n3.30 1\n").unwrap();
        assert_eq!(b.len(), 6);
        assert_eq!(d, vec![0.85, 3.30]);
        let (b, d) = parse_annotation("0.5\n1.0\n").unwrap();
        assert_eq!((b.len(), d.len()), (2, 0));
    }

    /// Fixtures generated by mir_eval 0.8.2 (24 cases: jitter, off-beat, double, half, drift,
    /// dropouts). Regenerate with the script described in the phase 4 plan.
    #[test]
    fn matches_mir_eval_on_fixtures() {
        let doc: serde_json::Value =
            serde_json::from_str(include_str!("mir_eval_cases.json")).unwrap();
        let floats = |v: &serde_json::Value| -> Vec<f64> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect()
        };
        for (i, case) in doc["cases"].as_array().unwrap().iter().enumerate() {
            let r = trim(&floats(&case["reference"]));
            let e = trim(&floats(&case["estimated"]));
            let c = continuity(&r, &e);
            let got = [
                f_measure(&r, &e, F_MEASURE_WINDOW),
                c.cml_c,
                c.cml_t,
                c.aml_c,
                c.aml_t,
            ];
            let want = ["f_measure", "cml_c", "cml_t", "aml_c", "aml_t"]
                .map(|k| case[k].as_f64().unwrap());
            for k in 0..5 {
                assert!(
                    (got[k] - want[k]).abs() < 1e-9,
                    "case {i} metric {k}: {got:?} vs {want:?}"
                );
            }
        }
    }
}

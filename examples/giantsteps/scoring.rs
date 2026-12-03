//! Scoring for the GiantSteps benchmark.
//!
//! Key: mir_eval `key.weighted_score`, with its default (a fifth below scores 0) and with
//! `allow_descending_fifths=True`, which mir_eval documents as the MIREX rule since 2017.
//! Tempo: Accuracy1 / Accuracy2 with a 4 % window (Gouyon et al. 2006), as used in the
//! GiantSteps Tempo papers.

use stratum_dsp::Key;

/// Parses a GiantSteps key label such as `"C minor"`, `"Eb major"` or `"F# minor"`.
pub fn parse_key(s: &str) -> Option<Key> {
    let mut parts = s.split_whitespace();
    let (note, mode) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let mut chars = note.chars();
    let natural = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let shift = match chars.as_str() {
        "" => 0,
        "#" => 1,
        "b" => 11, // one semitone down, mod 12
        _ => return None,
    };
    let pc = (natural + shift) % 12;
    match mode.to_ascii_lowercase().as_str() {
        "major" => Some(Key::Major(pc)),
        "minor" => Some(Key::Minor(pc)),
        _ => None,
    }
}

/// How an estimated key relates to the reference key (mir_eval categories).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyRelation {
    Same,
    /// Same mode, estimate a perfect fifth above the reference.
    FifthAbove,
    /// Same mode, estimate a perfect fifth below the reference.
    FifthBelow,
    /// Relative major/minor (same key signature).
    Relative,
    /// Parallel major/minor (same tonic).
    Parallel,
    Other,
    /// No estimate: key detection could not run (`key` is `None`). Scores 0.
    NoKey,
}

fn split(key: Key) -> (u32, bool) {
    match key {
        Key::Major(pc) => (pc % 12, false),
        Key::Minor(pc) => (pc % 12, true),
    }
}

/// Mirrors mir_eval's `weighted_score` decision order.
pub fn key_relation(reference: Key, estimate: Key) -> KeyRelation {
    let (r, r_minor) = split(reference);
    let (e, e_minor) = split(estimate);
    let up = (e + 12 - r) % 12; // semitones from reference up to estimate
    if r_minor == e_minor {
        match up {
            0 => KeyRelation::Same,
            7 => KeyRelation::FifthAbove,
            5 => KeyRelation::FifthBelow,
            _ => KeyRelation::Other,
        }
    } else if (!r_minor && up == 9) || (r_minor && up == 3) {
        KeyRelation::Relative
    } else if up == 0 {
        KeyRelation::Parallel
    } else {
        KeyRelation::Other
    }
}

/// Like [`key_relation`], but an estimate of `None` (detection could not run) is a miss.
pub fn key_relation_opt(reference: Key, estimate: Option<Key>) -> KeyRelation {
    estimate.map_or(KeyRelation::NoKey, |e| key_relation(reference, e))
}

impl KeyRelation {
    /// mir_eval's default weighted score (a fifth below scores 0). This is the pre-2017 MIREX
    /// rule; the name and the `mirex_weighted_score` key in `results.json` are kept for
    /// compatibility.
    pub fn mirex_score(self) -> f64 {
        match self {
            KeyRelation::FifthBelow => 0.0,
            other => other.score_allow_descending_fifths(),
        }
    }

    /// mir_eval's score with `allow_descending_fifths=True` (a fifth below scores 0.5), the MIREX
    /// rule since 2017.
    pub fn score_allow_descending_fifths(self) -> f64 {
        match self {
            KeyRelation::Same => 1.0,
            KeyRelation::FifthAbove | KeyRelation::FifthBelow => 0.5,
            KeyRelation::Relative => 0.3,
            KeyRelation::Parallel => 0.2,
            KeyRelation::Other | KeyRelation::NoKey => 0.0,
        }
    }
}

/// Whether a tempo estimate counts as correct under Accuracy1 and Accuracy2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TempoHit {
    /// Within 4 % of the reference.
    pub acc1: bool,
    /// Within 4 % of the reference times 1, 2, 3, 1/2 or 1/3.
    pub acc2: bool,
}

/// Which metrical level a tempo estimate landed on, relative to the reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TempoClass {
    Correct,
    Double,
    Half,
    Triple,
    Third,
    Other,
}

// The 1e-9 keeps an estimate exactly on the 4 % boundary inside it despite float rounding.
fn within(estimate: f64, target: f64) -> bool {
    (estimate - target).abs() <= 0.04 * target + 1e-9
}

pub fn tempo_class(reference: f64, estimate: f64) -> TempoClass {
    [
        (1.0, TempoClass::Correct),
        (2.0, TempoClass::Double),
        (0.5, TempoClass::Half),
        (3.0, TempoClass::Triple),
        (1.0 / 3.0, TempoClass::Third),
    ]
    .iter()
    .find(|(f, _)| within(estimate, reference * f))
    .map_or(TempoClass::Other, |&(_, class)| class)
}

pub fn tempo_accuracy(reference: f64, estimate: f64) -> TempoHit {
    let within = |target: f64| within(estimate, target);
    let acc1 = within(reference);
    let acc2 = [1.0, 2.0, 3.0, 0.5, 1.0 / 3.0]
        .iter()
        .any(|f| within(reference * f));
    TempoHit { acc1, acc2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_giantsteps_key_labels() {
        assert_eq!(parse_key("C minor"), Some(Key::Minor(0)));
        assert_eq!(parse_key("Eb major"), Some(Key::Major(3)));
        assert_eq!(parse_key("F# minor"), Some(Key::Minor(6)));
        assert_eq!(parse_key("Bb minor"), Some(Key::Minor(10)));
        assert_eq!(parse_key("Db major"), Some(Key::Major(1)));
        assert_eq!(parse_key("B major\n"), Some(Key::Major(11)));
        assert_eq!(parse_key("a Minor"), Some(Key::Minor(9)));
        assert_eq!(parse_key("H minor"), None);
        assert_eq!(parse_key("C"), None);
        assert_eq!(parse_key(""), None);
    }

    #[test]
    fn key_relations_follow_mir_eval() {
        use KeyRelation::*;
        let c = Key::Major(0);
        assert_eq!(key_relation(c, Key::Major(0)), Same);
        assert_eq!(key_relation(c, Key::Major(7)), FifthAbove); // G
        assert_eq!(key_relation(c, Key::Major(5)), FifthBelow); // F
        assert_eq!(key_relation(c, Key::Minor(9)), Relative); // Am
        assert_eq!(key_relation(Key::Minor(9), c), Relative);
        assert_eq!(key_relation(c, Key::Minor(0)), Parallel);
        assert_eq!(key_relation(c, Key::Major(2)), Other);
        assert_eq!(key_relation(Key::Minor(9), Key::Minor(4)), FifthAbove); // Am -> Em
        assert_eq!(key_relation(Key::Minor(9), Key::Major(9)), Parallel);
        // Wraps around the octave: B major -> F# major is a fifth above.
        assert_eq!(key_relation(Key::Major(11), Key::Major(6)), FifthAbove);
        // Relative is directional by mode: C minor's relative is Eb major, not A major.
        assert_eq!(key_relation(Key::Minor(0), Key::Major(3)), Relative);
        assert_eq!(key_relation(Key::Minor(0), Key::Major(9)), Other);
    }

    #[test]
    fn key_scores_match_mir_eval_weights() {
        use KeyRelation::*;
        assert_eq!(Same.mirex_score(), 1.0);
        assert_eq!(FifthAbove.mirex_score(), 0.5);
        assert_eq!(FifthBelow.mirex_score(), 0.0);
        assert_eq!(Relative.mirex_score(), 0.3);
        assert_eq!(Parallel.mirex_score(), 0.2);
        assert_eq!(Other.mirex_score(), 0.0);
        assert_eq!(FifthBelow.score_allow_descending_fifths(), 0.5);
        assert_eq!(FifthAbove.score_allow_descending_fifths(), 0.5);
        assert_eq!(Same.score_allow_descending_fifths(), 1.0);
        assert_eq!(Other.score_allow_descending_fifths(), 0.0);
        assert_eq!(NoKey.mirex_score(), 0.0);
        assert_eq!(NoKey.score_allow_descending_fifths(), 0.0);
        assert_eq!(key_relation_opt(Key::Major(0), None), NoKey);
        assert_eq!(key_relation_opt(Key::Major(0), Some(Key::Major(0))), Same);
    }

    #[test]
    fn tempo_errors_are_classified_by_ratio() {
        assert_eq!(tempo_class(120.0, 121.0), TempoClass::Correct);
        assert_eq!(tempo_class(174.0, 87.0), TempoClass::Half);
        assert_eq!(tempo_class(87.0, 174.0), TempoClass::Double);
        assert_eq!(tempo_class(120.0, 40.0), TempoClass::Third);
        assert_eq!(tempo_class(40.0, 120.0), TempoClass::Triple);
        assert_eq!(tempo_class(120.0, 180.0), TempoClass::Other);
        assert_eq!(tempo_class(120.0, 0.0), TempoClass::Other);
    }

    #[test]
    fn tempo_accuracy_uses_a_four_percent_window() {
        let hit = |a1, a2| TempoHit { acc1: a1, acc2: a2 };
        assert_eq!(tempo_accuracy(120.0, 120.0), hit(true, true));
        assert_eq!(tempo_accuracy(120.0, 124.8), hit(true, true)); // exactly 4 %
        assert_eq!(tempo_accuracy(120.0, 115.2), hit(true, true));
        assert_eq!(tempo_accuracy(120.0, 125.0), hit(false, false));
        assert_eq!(tempo_accuracy(174.0, 87.0), hit(false, true)); // half
        assert_eq!(tempo_accuracy(87.0, 174.0), hit(false, true)); // double
        assert_eq!(tempo_accuracy(120.0, 40.0), hit(false, true)); // third
        assert_eq!(tempo_accuracy(40.0, 120.0), hit(false, true)); // triple
        assert_eq!(tempo_accuracy(120.0, 180.0), hit(false, false)); // 3/2 is not accepted
        assert_eq!(tempo_accuracy(120.0, 0.0), hit(false, false));
    }
}

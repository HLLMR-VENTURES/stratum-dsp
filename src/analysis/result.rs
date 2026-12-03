//! Analysis result types

use serde::{Deserialize, Serialize};

/// Musical key: a tonic pitch class and a mode.
///
/// Format it with [`Key::name`] (`"Am"`), [`Key::alphanumeric`] (`"8A"`) or
/// [`Key::open_key`] (`"1m"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Key {
    /// Major key (0 = C, 1 = C#, ..., 11 = B)
    Major(u32),
    /// Minor key (0 = C, 1 = C#, ..., 11 = B)
    Minor(u32),
}

impl Key {
    /// Get key name in musical notation (e.g., "C", "Am", "F#", "D#m")
    ///
    /// Returns standard musical notation:
    /// - Major keys: note name only (e.g., "C", "C#", "D", "F#")
    /// - Minor keys: note name + "m" (e.g., "Am", "C#m", "Dm", "F#m")
    ///
    /// # Example
    ///
    /// ```
    /// use stratum_dsp::analysis::result::Key;
    ///
    /// assert_eq!(Key::Major(0).name(), "C");
    /// assert_eq!(Key::Major(6).name(), "F#");
    /// assert_eq!(Key::Minor(9).name(), "Am");
    /// assert_eq!(Key::Minor(1).name(), "C#m");
    /// ```
    pub fn name(&self) -> String {
        let note_names = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        match self {
            Key::Major(i) => note_names[*i as usize % 12].to_string(),
            Key::Minor(i) => format!("{}m", note_names[*i as usize % 12]),
        }
    }

    /// Legacy numerical key notation (e.g., "1A", "2B", "12A"). **Deprecated:** this is not
    /// a standard wheel notation (major keys are lettered `A` here); prefer [`Key::alphanumeric`]
    /// or [`Key::open_key`].
    ///
    /// Numbering:
    /// - Major keys: 1A-12A (1A = C, 2A = G, 3A = D, ..., 12A = F)
    /// - Minor keys: 1B-12B (1B = Am, 2B = Em, 3B = Bm, ..., 12B = Dm)
    ///
    /// The numbering follows the circle of fifths (up a fifth each step).
    ///
    /// # Example
    ///
    /// ```
    /// use stratum_dsp::analysis::result::Key;
    ///
    /// assert_eq!(Key::Major(0).numerical(), "1A");   // C
    /// assert_eq!(Key::Major(7).numerical(), "2A");   // G
    /// assert_eq!(Key::Minor(9).numerical(), "1B");   // Am
    /// assert_eq!(Key::Minor(4).numerical(), "2B");   // Em
    /// ```
    #[deprecated(
        since = "1.1.0",
        note = "non-standard key wheel numbering (C major is \"1A\"); use `alphanumeric()` (C major = \"8B\") or `open_key()`"
    )]
    pub fn numerical(&self) -> String {
        // Circle of fifths mapping: C=0, G=7, D=2, A=9, E=4, B=11, F#=6, C#=1, G#=8, D#=3, A#=10, F=5
        // This maps to: 1A, 2A, 3A, 4A, 5A, 6A, 7A, 8A, 9A, 10A, 11A, 12A
        let circle_of_fifths_major = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5]; // C, G, D, A, E, B, F#, C#, G#, D#, A#, F

        match self {
            Key::Major(i) => {
                let key_idx = *i as usize % 12;
                // Find position in circle of fifths
                let position = circle_of_fifths_major
                    .iter()
                    .position(|&x| x == key_idx)
                    .unwrap_or(0);
                format!("{}A", position + 1)
            }
            Key::Minor(i) => {
                let key_idx = *i as usize % 12;
                // Minor keys follow the same circle of fifths pattern
                // Relative minor of 1A (C) is 1B (Am), relative minor of 2A (G) is 2B (Em), etc.
                let circle_of_fifths_minor = [9, 4, 11, 6, 1, 8, 3, 10, 5, 0, 7, 2]; // Am, Em, Bm, F#m, C#m, G#m, D#m, A#m, Fm, Cm, Gm, Dm
                let position = circle_of_fifths_minor
                    .iter()
                    .position(|&x| x == key_idx)
                    .unwrap_or(0);
                format!("{}B", position + 1)
            }
        }
    }

    /// Parse the legacy numerical notation produced by [`Key::numerical`]. **Deprecated:**
    /// prefer [`Key::from_alphanumeric`] or [`Key::from_open_key`].
    ///
    /// Converts numerical notation (e.g., "1A", "2B", "12A") back to a Key.
    ///
    /// # Arguments
    ///
    /// * `notation` - Numerical key notation (e.g., "1A", "2B", "12A")
    ///
    /// # Returns
    ///
    /// `Some(Key)` if valid, `None` if invalid format
    ///
    /// # Example
    ///
    /// ```
    /// use stratum_dsp::analysis::result::Key;
    ///
    /// assert_eq!(Key::from_numerical("1A"), Some(Key::Major(0)));   // C
    /// assert_eq!(Key::from_numerical("2A"), Some(Key::Major(7)));   // G
    /// assert_eq!(Key::from_numerical("1B"), Some(Key::Minor(9)));   // Am
    /// assert_eq!(Key::from_numerical("2B"), Some(Key::Minor(4)));   // Em
    /// assert_eq!(Key::from_numerical("0A"), None);  // Invalid
    /// assert_eq!(Key::from_numerical("13A"), None); // Invalid
    /// ```
    #[deprecated(
        since = "1.1.0",
        note = "non-standard key wheel numbering; use `from_alphanumeric()` or `from_open_key()`"
    )]
    pub fn from_numerical(notation: &str) -> Option<Self> {
        // Split off the last character, not the last byte (1.3.0 review finding 8: a
        // multi-byte last character panicked).
        let (last_idx, _) = notation.char_indices().next_back()?;
        if last_idx == 0 {
            return None;
        }
        let (num_str, suffix) = notation.split_at(last_idx);
        let num: u32 = num_str.parse().ok()?;

        if !(1..=12).contains(&num) {
            return None;
        }

        // Circle of fifths mapping
        let circle_of_fifths_major = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5]; // C, G, D, A, E, B, F#, C#, G#, D#, A#, F
        let circle_of_fifths_minor = [9, 4, 11, 6, 1, 8, 3, 10, 5, 0, 7, 2]; // Am, Em, Bm, F#m, C#m, G#m, D#m, A#m, Fm, Cm, Gm, Dm

        match suffix {
            "A" => {
                let key_idx = circle_of_fifths_major[(num - 1) as usize];
                Some(Key::Major(key_idx))
            }
            "B" => {
                let key_idx = circle_of_fifths_minor[(num - 1) as usize];
                Some(Key::Minor(key_idx))
            }
            _ => None,
        }
    }

    /// Position (0–11) of this key on the circle of fifths, counted from C major / A minor.
    fn fifths_position(&self) -> u32 {
        // Pitch class -> steps of a fifth from C (C=0, G=1, D=2, ..., F=11).
        const FIFTHS_FROM_C: [u32; 12] = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5];
        match *self {
            Key::Major(pc) => FIFTHS_FROM_C[(pc % 12) as usize],
            // Relative major is 3 semitones above the minor tonic.
            Key::Minor(pc) => FIFTHS_FROM_C[((pc + 3) % 12) as usize],
        }
    }

    fn from_fifths_position(pos: u32, major: bool) -> Self {
        // Steps of a fifth from C -> pitch class (inverse of FIFTHS_FROM_C).
        const PC_AT_FIFTHS: [u32; 12] = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5];
        let relative_major_pc = PC_AT_FIFTHS[(pos % 12) as usize];
        if major {
            Key::Major(relative_major_pc)
        } else {
            Key::Minor((relative_major_pc + 9) % 12)
        }
    }

    /// Key in alphanumeric wheel notation: a number 1–12 and a letter, `B` = major,
    /// `A` = minor.
    ///
    /// C major is `8B` and A minor is `8A`. Each step up in number is a fifth up, and keys that
    /// share a number are relative major/minor. This is the format most DJ software uses for
    /// harmonic mixing.
    ///
    /// ```
    /// use stratum_dsp::analysis::result::Key;
    ///
    /// assert_eq!(Key::Major(0).alphanumeric(), "8B"); // C
    /// assert_eq!(Key::Minor(9).alphanumeric(), "8A"); // Am
    /// assert_eq!(Key::Major(7).alphanumeric(), "9B"); // G
    /// assert_eq!(Key::Minor(8).alphanumeric(), "1A"); // G#m / Abm
    /// ```
    pub fn alphanumeric(&self) -> String {
        let n = (self.fifths_position() + 7) % 12 + 1;
        match self {
            Key::Major(_) => format!("{}B", n),
            Key::Minor(_) => format!("{}A", n),
        }
    }

    /// Parse alphanumeric wheel notation (`"8B"` = C major, `"8A"` = A minor).
    ///
    /// Case-insensitive; surrounding whitespace and a leading zero are accepted.
    /// Returns `None` for anything else.
    ///
    /// ```
    /// use stratum_dsp::analysis::result::Key;
    ///
    /// assert_eq!(Key::from_alphanumeric("8B"), Some(Key::Major(0)));
    /// assert_eq!(Key::from_alphanumeric("8a"), Some(Key::Minor(9)));
    /// assert_eq!(Key::from_alphanumeric("13A"), None);
    /// ```
    pub fn from_alphanumeric(notation: &str) -> Option<Self> {
        let (num, letter) = split_wheel_notation(notation)?;
        let pos = (num + 12 - 8) % 12; // 8 -> C major / A minor
        match letter {
            'B' => Some(Self::from_fifths_position(pos, true)),
            'A' => Some(Self::from_fifths_position(pos, false)),
            _ => None,
        }
    }

    /// Key in Open Key notation: `d` = major, `m` = minor.
    ///
    /// C major is `1d` and A minor is `1m`.
    ///
    /// ```
    /// use stratum_dsp::analysis::result::Key;
    ///
    /// assert_eq!(Key::Major(0).open_key(), "1d"); // C
    /// assert_eq!(Key::Minor(9).open_key(), "1m"); // Am
    /// ```
    pub fn open_key(&self) -> String {
        let n = self.fifths_position() + 1;
        match self {
            Key::Major(_) => format!("{}d", n),
            Key::Minor(_) => format!("{}m", n),
        }
    }

    /// Parse Open Key notation (`"1d"`, `"1m"`, case-insensitive, surrounding whitespace ignored).
    ///
    /// ```
    /// use stratum_dsp::analysis::result::Key;
    ///
    /// assert_eq!(Key::from_open_key("1d"), Some(Key::Major(0)));
    /// assert_eq!(Key::from_open_key("1m"), Some(Key::Minor(9)));
    /// assert_eq!(Key::from_open_key("13m"), None);
    /// ```
    pub fn from_open_key(notation: &str) -> Option<Self> {
        let (num, letter) = split_wheel_notation(notation)?;
        let pos = num - 1;
        match letter {
            'D' => Some(Self::from_fifths_position(pos, true)),
            'M' => Some(Self::from_fifths_position(pos, false)),
            _ => None,
        }
    }
}

/// Split `"12A"`-style wheel notation into (1..=12, uppercase letter).
fn split_wheel_notation(notation: &str) -> Option<(u32, char)> {
    let s = notation.trim();
    let letter = s.chars().last()?.to_ascii_uppercase();
    let num: u32 = s[..s.len() - s.chars().last()?.len_utf8()].parse().ok()?;
    if (1..=12).contains(&num) {
        Some((num, letter))
    } else {
        None
    }
}

/// Beat grid: beat, downbeat and bar times. All three lists are empty when no tempo could be
/// estimated.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeatGrid {
    /// Downbeat times (beat 1) in seconds from the start of the input audio
    pub downbeats: Vec<f32>,

    /// All beat times in seconds from the start of the input audio
    pub beats: Vec<f32>,

    /// Bar boundaries in seconds from the start of the input audio
    pub bars: Vec<f32>,
}

/// Result of [`crate::analyze_bpm`]: tempo and beat grid without key detection.
///
/// Fields added in later 1.x releases will carry `#[serde(default)]`, so JSON written by older versions
/// still deserializes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TempoResult {
    /// BPM (0.0 when no tempo could be estimated).
    pub bpm: f32,
    /// BPM confidence (0.0–1.0).
    pub bpm_confidence: f32,
    /// Beat grid; times are measured from the start of the input audio.
    pub beat_grid: BeatGrid,
    /// How well the beat grid is supported (0.0–1.0): steady beat intervals on clear onsets.
    /// Since 1.4.0 it also falls when the beats do not land on onsets; 0.0 with an empty grid.
    pub grid_stability: f32,
}

/// Result of [`crate::analyze_key`]: key detection without tempo or beat tracking.
///
/// Fields added in later 1.x releases will carry `#[serde(default)]`, so JSON written by older versions
/// still deserializes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct KeyResult {
    /// Detected key. `Key::Major(0)` (C major) with `key_confidence` 0.0 when key detection
    /// could not run (for example, input shorter than one STFT frame).
    pub key: Key,
    /// Estimated probability (0.0–1.0) that `key` is exactly right. Since 1.3.0 it is
    /// calibrated on electronic dance music (GiantSteps MTG Key); for other genres treat it as
    /// a relative score. 0.0 when key detection could not run.
    pub key_confidence: f32,
    /// Key clarity / tonal strength (0.0–1.0).
    pub key_clarity: f32,
}

/// Analysis flags.
///
/// [`AnalysisMetadata::flags`] only ever contains [`AnalysisFlag::WeakTonality`]. The other
/// flags are added by [`compute_confidence`](crate::compute_confidence) from its scores.
///
/// Later releases may add variants. Keep a wildcard arm (`_ =>`) when matching. (It will be
/// `#[non_exhaustive]` from 2.0; adding that attribute now would itself be a breaking change.)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AnalysisFlag {
    /// Low BPM confidence. Set by `compute_confidence` when BPM confidence is below 0.3; the
    /// name reflects the usual cause (several competing tempo candidates).
    MultimodalBpm,
    /// Weak tonality: key clarity below 0.2 (in metadata), or key confidence below 0.2 (from
    /// `compute_confidence`). The key is probably unreliable.
    WeakTonality,
    /// Unstable or weakly supported beat grid. Set by `compute_confidence` when grid
    /// stability is below 0.3; weak onsets and tempo drift are common causes.
    TempoVariation,
    /// Multiple onset interpretations. Not currently set anywhere.
    OnsetDetectionAmbiguous,
}

/// Tempogram candidate diagnostics (for validation/tuning)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempoCandidateDebug {
    /// Candidate tempo in BPM.
    pub bpm: f32,
    /// Combined score used for ranking (blended FFT+autocorr, with mild priors).
    pub score: f32,
    /// FFT-method normalized support in [0, 1].
    pub fft_norm: f32,
    /// Autocorrelation-method normalized support in [0, 1].
    pub autocorr_norm: f32,
    /// True if this candidate was selected as the final BPM.
    pub selected: bool,
}

/// Complete analysis result, returned by [`analyze_audio`](crate::analyze_audio).
///
/// Later releases may add fields. Read the fields you need rather than building this type
/// with a struct literal or destructuring it exhaustively. (It will be `#[non_exhaustive]`
/// from 2.0; adding that attribute now would itself be a breaking change.)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisResult {
    /// BPM estimate (0.0 when no tempo could be estimated).
    pub bpm: f32,

    /// BPM confidence (0.0-1.0)
    pub bpm_confidence: f32,

    /// Detected key. `Key::Major(0)` (C major) with `key_confidence` 0.0 when key detection
    /// could not run (for example, input shorter than one STFT frame).
    pub key: Key,

    /// Estimated probability (0.0–1.0) that `key` is exactly right. Since 1.3.0 it is
    /// calibrated on electronic dance music (GiantSteps MTG Key); for other genres treat it as
    /// a relative score. 0.0 when key detection could not run.
    pub key_confidence: f32,

    /// Key clarity (0.0-1.0)
    ///
    /// Measures how "tonal" vs "atonal" the track is:
    /// - High (>0.5): Strong tonality, reliable key detection
    /// - Medium (0.2-0.5): Moderate tonality
    /// - Low (<0.2): Weak tonality, key detection may be unreliable
    pub key_clarity: f32,

    /// Beat grid; times are measured from the start of the input audio.
    pub beat_grid: BeatGrid,

    /// How well the beat grid is supported (0.0–1.0): steady beat intervals on clear onsets.
    /// Since 1.4.0 it also falls when the beats do not land on onsets; 0.0 with an empty grid.
    pub grid_stability: f32,

    /// Analysis metadata
    pub metadata: AnalysisMetadata,
}

/// Analysis metadata, part of [`AnalysisResult`].
///
/// Later releases may add fields. Read the fields you need rather than building this type
/// with a struct literal or destructuring it exhaustively. (It will be `#[non_exhaustive]`
/// from 2.0; adding that attribute now would itself be a breaking change.)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisMetadata {
    /// Duration in seconds of the audio that was analyzed, i.e. *after* leading/trailing
    /// silence trimming when `enable_silence_trimming` is on. Beat-grid times are always
    /// relative to the start of the audio passed in, not to the trimmed audio.
    pub duration_seconds: f32,

    /// Sample rate in Hz
    pub sample_rate: u32,

    /// Processing time in milliseconds
    pub processing_time_ms: f32,

    /// Crate version that produced the result (e.g. `"1.2.0"`).
    pub algorithm_version: String,

    /// 1.0 if energy-flux onset detection found any onsets, otherwise 0.0. Despite the name,
    /// it does not measure agreement between onset detectors.
    pub onset_method_consensus: f32,

    /// Always `["energy_flux", "chroma_extraction", "key_detection"]`. It does not change with
    /// the configuration.
    pub methods_used: Vec<String>,

    /// Analysis flags. Currently only [`AnalysisFlag::WeakTonality`] (key clarity below 0.2).
    pub flags: Vec<AnalysisFlag>,

    /// Human-readable warnings: BPM detection failed, grid stability below 0.5, key confidence
    /// below 0.3, or key clarity below 0.2.
    pub confidence_warnings: Vec<String>,

    /// Tempogram candidate list (top-N) for diagnostics. Set only when
    /// `AnalysisConfig::emit_tempogram_candidates` is true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tempogram_candidates: Option<Vec<TempoCandidateDebug>>,

    /// Tempogram multi-resolution escalation was triggered for this track (ambiguous base estimate).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tempogram_multi_res_triggered: Option<bool>,

    /// Tempogram multi-resolution result was selected over the base single-resolution estimate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tempogram_multi_res_used: Option<bool>,

    /// Legacy trap-zone flag: the estimate was ambiguous and in the low-tempo trap zone. The
    /// percussive fallback it once triggered was removed in 2.0 development, so this records
    /// only that condition. Kept until the tempogram diagnostics are regrouped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tempogram_percussive_triggered: Option<bool>,

    /// Always `None`: the percussive fallback was removed in 2.0 development. Kept until the
    /// tempogram diagnostics are regrouped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tempogram_percussive_used: Option<bool>,
}

/// Alias of [`Key`].
pub use Key as KeyType;

#[cfg(test)]
#[allow(deprecated)] // still tests the legacy numerical() notation
mod tests {
    use super::*;

    // 1.3.0 review finding 8: a multi-byte last character panicked (byte index inside a char).
    #[test]
    #[allow(deprecated)]
    fn from_numerical_handles_multibyte_input() {
        assert_eq!(Key::from_numerical("1é"), None);
        assert_eq!(Key::from_numerical("é"), None);
        assert_eq!(Key::from_numerical("1A"), Some(Key::Major(0)));
    }

    // Reference wheel (pitch class -> Open Key notation): d = major, m = minor,
    // C major = 1d, A minor = 1m.
    const OPEN_KEY_MAJOR: [(u32, &str); 12] = [
        (0, "1d"),
        (7, "2d"),
        (2, "3d"),
        (9, "4d"),
        (4, "5d"),
        (11, "6d"),
        (6, "7d"),
        (1, "8d"),
        (8, "9d"),
        (3, "10d"),
        (10, "11d"),
        (5, "12d"),
    ];
    const OPEN_KEY_MINOR: [(u32, &str); 12] = [
        (9, "1m"),
        (4, "2m"),
        (11, "3m"),
        (6, "4m"),
        (1, "5m"),
        (8, "6m"),
        (3, "7m"),
        (10, "8m"),
        (5, "9m"),
        (0, "10m"),
        (7, "11m"),
        (2, "12m"),
    ];

    // Reference wheel (pitch class -> alphanumeric notation): B = major, A = minor,
    // C major = 8B, A minor = 8A; each step up is a fifth.
    const ALPHANUMERIC_MAJOR: [(u32, &str); 12] = [
        (0, "8B"),
        (7, "9B"),
        (2, "10B"),
        (9, "11B"),
        (4, "12B"),
        (11, "1B"),
        (6, "2B"),
        (1, "3B"),
        (8, "4B"),
        (3, "5B"),
        (10, "6B"),
        (5, "7B"),
    ];
    const ALPHANUMERIC_MINOR: [(u32, &str); 12] = [
        (9, "8A"),
        (4, "9A"),
        (11, "10A"),
        (6, "11A"),
        (1, "12A"),
        (8, "1A"),
        (3, "2A"),
        (10, "3A"),
        (5, "4A"),
        (0, "5A"),
        (7, "6A"),
        (2, "7A"),
    ];

    #[test]
    fn test_alphanumeric_matches_reference_wheel() {
        for (pc, s) in ALPHANUMERIC_MAJOR {
            assert_eq!(Key::Major(pc).alphanumeric(), s);
            assert_eq!(Key::from_alphanumeric(s), Some(Key::Major(pc)));
        }
        for (pc, s) in ALPHANUMERIC_MINOR {
            assert_eq!(Key::Minor(pc).alphanumeric(), s);
            assert_eq!(Key::from_alphanumeric(s), Some(Key::Minor(pc)));
        }
        assert_eq!(Key::from_alphanumeric("8b"), Some(Key::Major(0)));
        assert_eq!(Key::from_alphanumeric(" 08A "), Some(Key::Minor(9)));
        assert_eq!(Key::from_alphanumeric("0A"), None);
        assert_eq!(Key::from_alphanumeric("13B"), None);
        assert_eq!(Key::from_alphanumeric("8C"), None);
        assert_eq!(Key::from_alphanumeric(""), None);
        assert_eq!(Key::from_alphanumeric("A"), None);
    }

    #[test]
    fn test_alphanumeric_roundtrips_all_keys() {
        for pc in 0..12 {
            for k in [Key::Major(pc), Key::Minor(pc)] {
                assert_eq!(Key::from_alphanumeric(&k.alphanumeric()), Some(k));
            }
        }
    }

    #[test]
    fn test_open_key_matches_reference_wheel() {
        for (pc, s) in OPEN_KEY_MAJOR {
            assert_eq!(Key::Major(pc).open_key(), s);
            assert_eq!(Key::from_open_key(s), Some(Key::Major(pc)));
        }
        for (pc, s) in OPEN_KEY_MINOR {
            assert_eq!(Key::Minor(pc).open_key(), s);
            assert_eq!(Key::from_open_key(s), Some(Key::Minor(pc)));
        }
        assert_eq!(Key::from_open_key("1D"), Some(Key::Major(0)));
        assert_eq!(Key::from_open_key("13m"), None);
        assert_eq!(Key::from_open_key("1x"), None);
    }

    #[test]
    fn test_key_name_major() {
        assert_eq!(Key::Major(0).name(), "C");
        assert_eq!(Key::Major(1).name(), "C#");
        assert_eq!(Key::Major(2).name(), "D");
        assert_eq!(Key::Major(6).name(), "F#");
        assert_eq!(Key::Major(11).name(), "B");
    }

    #[test]
    fn test_key_name_minor() {
        assert_eq!(Key::Minor(0).name(), "Cm");
        assert_eq!(Key::Minor(1).name(), "C#m");
        assert_eq!(Key::Minor(2).name(), "Dm");
        assert_eq!(Key::Minor(9).name(), "Am");
        assert_eq!(Key::Minor(11).name(), "Bm");
    }

    #[test]
    fn test_key_numerical_major() {
        // Circle of fifths: C=1A, G=2A, D=3A, A=4A, E=5A, B=6A, F#=7A, C#=8A, G#=9A, D#=10A, A#=11A, F=12A
        assert_eq!(Key::Major(0).numerical(), "1A"); // C
        assert_eq!(Key::Major(7).numerical(), "2A"); // G
        assert_eq!(Key::Major(2).numerical(), "3A"); // D
        assert_eq!(Key::Major(9).numerical(), "4A"); // A
        assert_eq!(Key::Major(4).numerical(), "5A"); // E
        assert_eq!(Key::Major(11).numerical(), "6A"); // B
        assert_eq!(Key::Major(6).numerical(), "7A"); // F#
        assert_eq!(Key::Major(1).numerical(), "8A"); // C#
        assert_eq!(Key::Major(8).numerical(), "9A"); // G#
        assert_eq!(Key::Major(3).numerical(), "10A"); // D#
        assert_eq!(Key::Major(10).numerical(), "11A"); // A#
        assert_eq!(Key::Major(5).numerical(), "12A"); // F
    }

    #[test]
    fn test_key_numerical_minor() {
        // Circle of fifths: Am=1B, Em=2B, Bm=3B, F#m=4B, C#m=5B, G#m=6B, D#m=7B, A#m=8B, Fm=9B, Cm=10B, Gm=11B, Dm=12B
        assert_eq!(Key::Minor(9).numerical(), "1B"); // Am
        assert_eq!(Key::Minor(4).numerical(), "2B"); // Em
        assert_eq!(Key::Minor(11).numerical(), "3B"); // Bm
        assert_eq!(Key::Minor(6).numerical(), "4B"); // F#m
        assert_eq!(Key::Minor(1).numerical(), "5B"); // C#m
        assert_eq!(Key::Minor(8).numerical(), "6B"); // G#m
        assert_eq!(Key::Minor(3).numerical(), "7B"); // D#m
        assert_eq!(Key::Minor(10).numerical(), "8B"); // A#m
        assert_eq!(Key::Minor(5).numerical(), "9B"); // Fm
        assert_eq!(Key::Minor(0).numerical(), "10B"); // Cm
        assert_eq!(Key::Minor(7).numerical(), "11B"); // Gm
        assert_eq!(Key::Minor(2).numerical(), "12B"); // Dm
    }

    #[test]
    fn test_key_from_numerical() {
        // Test major keys
        assert_eq!(Key::from_numerical("1A"), Some(Key::Major(0))); // C
        assert_eq!(Key::from_numerical("2A"), Some(Key::Major(7))); // G
        assert_eq!(Key::from_numerical("7A"), Some(Key::Major(6))); // F#
        assert_eq!(Key::from_numerical("12A"), Some(Key::Major(5))); // F

        // Test minor keys
        assert_eq!(Key::from_numerical("1B"), Some(Key::Minor(9))); // Am
        assert_eq!(Key::from_numerical("2B"), Some(Key::Minor(4))); // Em
        assert_eq!(Key::from_numerical("10B"), Some(Key::Minor(0))); // Cm

        // Test invalid inputs
        assert_eq!(Key::from_numerical("0A"), None);
        assert_eq!(Key::from_numerical("13A"), None);
        assert_eq!(Key::from_numerical("1C"), None);
        assert_eq!(Key::from_numerical(""), None);
        assert_eq!(Key::from_numerical("A"), None);
    }

    #[test]
    fn test_key_numerical_roundtrip() {
        // Test that numerical() and from_numerical() are inverses
        for i in 0..12 {
            let major = Key::Major(i);
            let num = major.numerical();
            assert_eq!(
                Key::from_numerical(&num),
                Some(major),
                "Failed roundtrip for major key {}: {}",
                i,
                num
            );

            let minor = Key::Minor(i);
            let num = minor.numerical();
            assert_eq!(
                Key::from_numerical(&num),
                Some(minor),
                "Failed roundtrip for minor key {}: {}",
                i,
                num
            );
        }
    }
}

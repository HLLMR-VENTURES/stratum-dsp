//! The migration guide's replacement for the removed `Key::numerical()`.
use stratum_dsp::Key;

/// The 1.x `Key::numerical()` string: majors "1A"–"12A" from C, minors "1B"–"12B" from A
/// minor, each step a fifth up. For data stored by 1.x.
fn legacy_numerical(key: Key) -> String {
    let (tonic, start, letter) = match key {
        Key::Major(t) => (t, 0, 'A'),
        Key::Minor(t) => (t, 9, 'B'),
    };
    // Seven semitones is one fifth; 7 is its own inverse mod 12, so this counts fifths.
    let fifths = (tonic % 12 + 12 - start) % 12 * 7 % 12;
    format!("{}{}", fifths + 1, letter)
}

/// `Key::numerical()` in 1.5.0 for tonics 0–11 (C to B), majors then minors. Printed from
/// 1.5.0 on 2026-12-02 (step 2 repeats that check).
const NUMERICAL_1_X: [&str; 24] = [
    "1A", "8A", "3A", "10A", "5A", "12A", "7A", "2A", "9A", "4A", "11A", "6A", "10B", "5B", "12B",
    "7B", "2B", "9B", "4B", "11B", "6B", "1B", "8B", "3B",
];

#[test]
fn legacy_numerical_matches_1_x() {
    for t in 0..12u32 {
        assert_eq!(legacy_numerical(Key::Major(t)), NUMERICAL_1_X[t as usize]);
        assert_eq!(
            legacy_numerical(Key::Minor(t)),
            NUMERICAL_1_X[12 + t as usize]
        );
    }
}

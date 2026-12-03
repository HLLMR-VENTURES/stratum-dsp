//! Key detection algorithm
//!
//! Scores chroma vectors against 24 key templates to detect the musical key of an audio
//! track. The template set comes from the [`KeyTemplates`] passed in: [`KeyTemplates::new`]
//! gives Krumhansl-Kessler profiles, while the analysis pipeline uses
//! the config's `key.templates` (Faraldo's EDM profiles, `TemplateSet::FaraldoBraw`,
//! by default since 1.3.0).
//!
//! # Reference
//!
//! Krumhansl, C. L., & Kessler, E. J. (1982). Tracing the Dynamic Changes in Perceived
//! Tonal Organization in a Spatial Representation of Musical Keys. *Psychological Review*,
//! 89(4), 334-368.

use super::{templates::KeyTemplates, KeyDetectionResult};
use crate::analysis::result::Key;
use crate::error::AnalysisError;

/// Detect musical key from chroma vectors
///
/// Scores each of the 24 key templates as the sum, over all frames, of the dot product of
/// the frame's chroma vector with the template, then picks the highest score.
///
/// # Arguments
///
/// * `chroma_vectors` - Vector of 12-element chroma vectors (one per frame)
/// * `templates` - Key templates (any [`TemplateSet`](super::templates::TemplateSet))
///
/// # Returns
///
/// Key detection result with:
/// - Detected key (major or minor, 0-11)
/// - Confidence score (0.0-1.0)
/// - All 24 key scores (ranked)
///
/// # Errors
///
/// Returns `AnalysisError` if:
/// - Chroma vectors are empty
/// - Chroma vectors have incorrect dimensions
///
/// # Example
///
/// ```no_run
/// # #[cfg(feature = "unstable")] {
/// use stratum_dsp::features::key::{detector::detect_key, templates::KeyTemplates};
/// use stratum_dsp::features::chroma::extractor::extract_chroma;
///
/// let samples = vec![0.0f32; 44100 * 5];
/// let chroma_vectors = extract_chroma(&samples, 44100, 2048, 512)?;
/// let templates = KeyTemplates::new();
/// let result = detect_key(&chroma_vectors, &templates)?;
///
/// println!("Detected key: {:?}, confidence: {:.2}", result.key, result.confidence);
/// # }
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
pub fn detect_key(
    chroma_vectors: &[Vec<f32>],
    templates: &KeyTemplates,
) -> Result<KeyDetectionResult, AnalysisError> {
    log::debug!("Detecting key from {} chroma vectors", chroma_vectors.len());

    if chroma_vectors.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "Empty chroma vectors".to_string(),
        ));
    }

    // Validate chroma vector dimensions
    let n_semitones = chroma_vectors[0].len();
    if n_semitones != 12 {
        return Err(AnalysisError::InvalidInput(format!(
            "Chroma vectors must have 12 elements, got {}",
            n_semitones
        )));
    }

    for (i, chroma) in chroma_vectors.iter().enumerate() {
        if chroma.len() != 12 {
            return Err(AnalysisError::InvalidInput(format!(
                "Chroma vector at index {} has {} elements, expected 12",
                i,
                chroma.len()
            )));
        }
    }

    // Step 1: Score all 24 keys: the sum over frames of each frame's dot product with the
    // key's template.
    let mut scores = Vec::with_capacity(24);

    // Major keys (0-11)
    for key_idx in 0..12 {
        let template = templates.get_major_template(key_idx);
        let score = sum_dot(chroma_vectors, template);
        scores.push((Key::Major(key_idx), score));
    }

    // Minor keys (0-11)
    for key_idx in 0..12 {
        let template = templates.get_minor_template(key_idx);
        let score = sum_dot(chroma_vectors, template);
        scores.push((Key::Minor(key_idx), score));
    }

    // Non-finite scores (NaN/inf from corrupt input) are treated as "no evidence".
    for (_, s) in scores.iter_mut() {
        if !s.is_finite() {
            *s = 0.0;
        }
    }

    // NOTE (v1.1): v1.0 normalized major and minor scores *separately* by their per-mode
    // maximum. That forced the best major and best minor key to tie at exactly 1.0, which
    // discarded the evidence that decides the mode (ties then resolved to major) and
    // collapsed confidence to 0. Templates are already L2-normalized, so raw scores are
    // directly comparable across modes and no per-mode rescaling is applied.

    // Step 1.75: Circle-of-fifths distance weighting (optional refinement)
    // Keys close on the circle of fifths (e.g., C-G, C-F) are harmonically related
    // and often confused. We can boost scores of keys that are close to high-scoring keys.
    // This helps when the true key is a neighbor on the circle of fifths.
    let circle_of_fifths = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5]; // C, G, D, A, E, B, F#, C#, G#, D#, A#, F
    let mut refined_scores = scores.clone();

    // Find the top-scoring key for each mode
    let (top_major_key, top_major_score) = scores
        .iter()
        .filter_map(|(k, s)| {
            if matches!(k, Key::Major(_)) {
                Some((k, s))
            } else {
                None
            }
        })
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or((&Key::Major(0), &0.0));
    let (top_minor_key, top_minor_score) = scores
        .iter()
        .filter_map(|(k, s)| {
            if matches!(k, Key::Minor(_)) {
                Some((k, s))
            } else {
                None
            }
        })
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or((&Key::Minor(0), &0.0));

    // Apply circle-of-fifths bonus to the top-scoring key of each mode and its neighbours
    let circle_bonus_weight = 0.20; // at distance 0; halved per step on the circle
    for (k, s) in refined_scores.iter_mut() {
        let (ref_key, ref_score) = match k {
            Key::Major(_) => (top_major_key, top_major_score),
            Key::Minor(_) => (top_minor_key, top_minor_score),
        };

        if *ref_score > 1e-9 {
            let tonic = match k {
                Key::Major(i) => *i as usize,
                Key::Minor(i) => *i as usize,
            };
            let ref_tonic = match ref_key {
                Key::Major(i) => *i as usize,
                Key::Minor(i) => *i as usize,
            };

            // Find positions on circle of fifths
            let tonic_pos = circle_of_fifths
                .iter()
                .position(|&x| x == tonic)
                .unwrap_or(12);
            let ref_pos = circle_of_fifths
                .iter()
                .position(|&x| x == ref_tonic)
                .unwrap_or(12);

            if tonic_pos < 12 && ref_pos < 12 {
                // Compute circular distance (min of forward and backward)
                let dist = (tonic_pos as i32 - ref_pos as i32)
                    .abs()
                    .min(12 - (tonic_pos as i32 - ref_pos as i32).abs());

                // Bonus: the top key itself (dist 0) gets 20 % of the top score, its
                // neighbours (dist 1) 10 % and dist 2 nothing. The top key always gains most,
                // so this never changes which key wins; it only changes `confidence` and the
                // score table (1.3.0 review finding 17: the comment described other weights).
                if dist <= 2 {
                    let bonus = circle_bonus_weight * (1.0 - (dist as f32) * 0.5);
                    *s += *ref_score * bonus;
                }
            }
        }
    }

    scores = refined_scores;

    // Step 2: Sort by score (highest first). Deterministic and NaN-safe: scores are finite
    // here, and ties keep the fixed enumeration order (majors C..B, then minors C..B).
    //
    // NOTE (v1.1): v1.0 followed this with "top-3 weighted voting" through a HashMap. Since each
    // key appears once in the top 3, the vote could only ever differ from the best key on exact
    // ties, where HashMap iteration order made the result nondeterministic. It is removed.
    sort_scores_desc(&mut scores);

    let (final_key, final_score) = scores[0];
    let best_other = scores.get(1).map(|(_, s)| *s).unwrap_or(0.0);

    let confidence = if final_score > 0.0 {
        ((final_score - best_other) / final_score).clamp(0.0, 1.0)
    } else {
        0.0
    };

    // Step 4: Extract top N keys (default: top 3)
    let top_n = 3;
    let top_keys: Vec<(Key, f32)> = scores.iter().take(top_n).cloned().collect();

    log::debug!(
        "Detected key: {:?}, score: {:.4}, confidence: {:.4}",
        final_key,
        final_score,
        confidence
    );

    Ok(KeyDetectionResult {
        key: final_key,
        confidence,
        all_scores: scores,
        top_keys,
    })
}

/// Compute dot product between two vectors.
fn dot_product(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

/// Sort key scores highest-first. NaN-safe (`total_cmp`) and stable, so equal scores keep
/// their original order and results are deterministic across runs.
pub(crate) fn sort_scores_desc(scores: &mut [(Key, f32)]) {
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
}

/// Sum of the dot products of each frame with `template`.
fn sum_dot(chroma_vectors: &[Vec<f32>], template: &[f32]) -> f32 {
    let mut acc = 0.0f32;
    for chroma in chroma_vectors {
        acc += dot_product(chroma, template);
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_key_empty() {
        let templates = KeyTemplates::new();
        let result = detect_key(&[], &templates);
        assert!(result.is_err());
    }

    #[test]
    fn test_detect_key_basic() {
        let templates = KeyTemplates::new();

        // Create chroma vectors that match C major
        // C major template has high values at indices 0 (C), 4 (E), 7 (G)
        let mut chroma_vectors = Vec::new();
        for _ in 0..10 {
            let mut chroma = vec![0.0f32; 12];
            chroma[0] = 0.3; // C
            chroma[4] = 0.3; // E
            chroma[7] = 0.3; // G
                             // Normalize
            let norm: f32 = chroma.iter().map(|&x| x * x).sum::<f32>().sqrt();
            for x in &mut chroma {
                *x /= norm;
            }
            chroma_vectors.push(chroma);
        }

        let result = detect_key(&chroma_vectors, &templates);
        assert!(result.is_ok());

        let detection = result.unwrap();
        assert!(detection.confidence >= 0.0 && detection.confidence <= 1.0);
        assert_eq!(detection.all_scores.len(), 24);

        // Best key should be C major (index 0)
        assert_eq!(detection.key, Key::Major(0));

        // Check top_keys is populated
        assert!(!detection.top_keys.is_empty());
        assert!(detection.top_keys.len() <= 3);
        assert_eq!(detection.top_keys[0].0, Key::Major(0));
    }

    /// Regression (v1.1): major and minor scores used to be normalized separately, which forced
    /// the best major and best minor key to tie at exactly 1.0. The stable sort then always
    /// preferred the major key, and confidence collapsed to 0.
    #[test]
    fn test_detect_key_minor_profile_detected_as_minor() {
        let templates = KeyTemplates::new();
        for tonic in 0..12u32 {
            let chroma = templates.get_minor_template(tonic).to_vec();
            let chroma_vectors = vec![chroma; 10];
            let detection = detect_key(&chroma_vectors, &templates).unwrap();
            assert_eq!(detection.key, Key::Minor(tonic), "tonic {}", tonic);
            assert!(
                detection.confidence > 0.0,
                "confidence should be > 0 for an exact minor profile (tonic {})",
                tonic
            );
        }
    }

    #[test]
    fn test_detect_key_major_profile_has_nonzero_confidence() {
        let templates = KeyTemplates::new();
        for tonic in 0..12u32 {
            let chroma = templates.get_major_template(tonic).to_vec();
            let chroma_vectors = vec![chroma; 10];
            let detection = detect_key(&chroma_vectors, &templates).unwrap();
            assert_eq!(detection.key, Key::Major(tonic), "tonic {}", tonic);
            assert!(detection.confidence > 0.0, "tonic {}", tonic);
        }
    }

    #[test]
    fn test_detect_key_does_not_panic_on_nan() {
        let templates = KeyTemplates::new();
        let mut chroma = vec![0.1f32; 12];
        chroma[3] = f32::NAN;
        let chroma_vectors = vec![chroma; 4];
        // Must not panic; any Ok/Err result is acceptable.
        let _ = detect_key(&chroma_vectors, &templates);
    }

    #[test]
    fn test_detect_key_wrong_dimensions() {
        let templates = KeyTemplates::new();
        let chroma_vectors = vec![vec![0.0f32; 10]]; // Wrong size
        let result = detect_key(&chroma_vectors, &templates);
        assert!(result.is_err());
    }

    #[test]
    fn test_detect_key_all_zero_chroma() {
        // Silent frames carry no evidence: detection still succeeds, with zero confidence.
        let templates = KeyTemplates::new();
        let chroma_vectors = vec![vec![0.0f32; 12]; 10];
        let result = detect_key(&chroma_vectors, &templates).unwrap();
        assert_eq!(result.confidence, 0.0);
    }

    #[test]
    fn test_dot_product() {
        let a = vec![1.0, 2.0, 3.0];
        let b = vec![4.0, 5.0, 6.0];
        let result = dot_product(&a, &b);
        assert_eq!(result, 32.0); // 1*4 + 2*5 + 3*6 = 4 + 10 + 18 = 32
    }
}

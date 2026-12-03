//! Key templates for template-matching key detection
//!
//! Supports multiple template sets:
//! - Krumhansl-Kessler (1982): Empirical profiles from listening experiments
//! - Temperley (1999): Statistical profiles derived from musical corpus analysis
//! - Faraldo (2017) `braw`: profiles measured on electronic dance music
//!
//! # References
//!
//! - Krumhansl, C. L., & Kessler, E. J. (1982). Tracing the Dynamic Changes in Perceived
//!   Tonal Organization in a Spatial Representation of Musical Keys. *Psychological Review*,
//!   89(4), 334-368.
//! - Temperley, D. (1999). What's key for key? The Krumhansl-Schmuckler key-finding algorithm
//!   reconsidered. *Music Perception*, 17(1), 65-100.
//! - Faraldo, Á. (2017). *Tonality Estimation in Electronic Dance Music: A Computational and
//!   Musically Informed Examination*. PhD thesis, Universitat Pompeu Fabra, Barcelona.
//!   Figure 6.12.

/// Template set type
///
/// Later releases may add sets, so matching needs a wildcard arm (`_ =>`):
///
/// ```compile_fail
/// use stratum_dsp::features::key::templates::TemplateSet;
///
/// fn name(set: TemplateSet) -> &'static str {
///     match set {
///         TemplateSet::KrumhanslKessler => "krumhansl_kessler",
///         TemplateSet::Temperley => "temperley",
///         TemplateSet::FaraldoBraw => "faraldo_braw",
///     }
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TemplateSet {
    /// Krumhansl-Kessler (1982) templates
    KrumhanslKessler,
    /// Temperley (1999) templates
    Temperley,
    /// Faraldo's `braw` profiles (2017), measured on electronic dance music. The templates
    /// are mean-centred, so the dot-product score ranks keys exactly as Pearson correlation
    /// with the chroma does. Added in 1.3.0; the default since then.
    FaraldoBraw,
}

/// Key templates for all 24 keys
#[derive(Debug, Clone)]
pub struct KeyTemplates {
    /// Major key templates (12 keys: C, C#, D, ..., B)
    pub major: [Vec<f32>; 12],

    /// Minor key templates (12 keys: C, C#, D, ..., B)
    pub minor: [Vec<f32>; 12],
}

impl KeyTemplates {
    /// Create new key templates with Krumhansl-Kessler profiles
    ///
    /// Templates are 12-element vectors representing the likelihood of each
    /// semitone class (C, C#, D, ..., B) in that key.
    ///
    /// # Returns
    ///
    /// `KeyTemplates` with all 24 key profiles initialized
    pub fn new() -> Self {
        Self::new_with_template_set(TemplateSet::KrumhanslKessler)
    }

    /// Create new key templates with specified template set
    ///
    /// # Arguments
    ///
    /// * `template_set` - Which template set to use
    ///
    /// # Returns
    ///
    /// `KeyTemplates` with all 24 key profiles initialized
    pub fn new_with_template_set(template_set: TemplateSet) -> Self {
        match template_set {
            // Canonical Krumhansl-Kessler tonal profiles (1982).
            TemplateSet::KrumhanslKessler => Self::from_profiles(
                [
                    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
                ],
                [
                    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
                ],
                false,
            ),
            // Temperley (1999) tonal profiles, derived from corpus analysis.
            TemplateSet::Temperley => Self::from_profiles(
                [5.0, 2.0, 3.5, 2.0, 4.5, 4.0, 2.0, 4.5, 2.0, 3.5, 1.5, 4.0],
                [5.0, 2.0, 3.5, 5.0, 2.0, 3.5, 2.0, 4.5, 3.5, 2.0, 4.0, 3.5],
                false,
            ),
            // Faraldo (2017), thesis Fig. 6.12: `braw` major and minor profiles.
            TemplateSet::FaraldoBraw => Self::from_profiles(
                [
                    1.0000, 0.1573, 0.4200, 0.1570, 0.5296, 0.3669, 0.1632, 0.7711, 0.1676, 0.3827,
                    0.2113, 0.2965,
                ],
                [
                    1.0000, 0.2330, 0.3615, 0.3905, 0.2925, 0.3777, 0.1961, 0.7425, 0.2701, 0.2161,
                    0.4228, 0.2272,
                ],
                true,
            ),
        }
    }

    /// Builds all 24 templates from C-major and C-minor profiles in `[C, C#, ..., B]` order, by
    /// rotation. With `centre`, each template has its mean subtracted first. Templates are then
    /// L2-normalized, so a dot product with L2-normalized chroma is a cosine similarity (or,
    /// centred, ranks keys as Pearson correlation does).
    fn from_profiles(c_major: [f32; 12], c_minor: [f32; 12], centre: bool) -> Self {
        let build = |profile: &[f32; 12], key: usize| -> Vec<f32> {
            let mut t: Vec<f32> = (0..12).map(|pc| profile[(pc + 12 - key) % 12]).collect();
            if centre {
                let mean = t.iter().sum::<f32>() / 12.0;
                t.iter_mut().for_each(|x| *x -= mean);
            }
            let norm = t.iter().map(|&x| x * x).sum::<f32>().sqrt();
            if norm > 1e-12 {
                t.iter_mut().for_each(|x| *x /= norm);
            }
            t
        };
        Self {
            major: std::array::from_fn(|k| build(&c_major, k)),
            minor: std::array::from_fn(|k| build(&c_minor, k)),
        }
    }

    /// Get template for a specific key
    ///
    /// # Arguments
    ///
    /// * `key_idx` - Key index (0-11 for major, 12-23 for minor)
    ///
    /// # Returns
    ///
    /// The 12-element template for the key (major by tonic for 0-11, minor for 12-23), or
    /// `None` when `key_idx` is 24 or more. (1.x panicked there.)
    pub fn get_template(&self, key_idx: u32) -> Option<&[f32]> {
        match key_idx {
            0..=11 => Some(&self.major[key_idx as usize]),
            12..=23 => Some(&self.minor[key_idx as usize - 12]),
            _ => None,
        }
    }

    /// Get template for major key
    ///
    /// # Arguments
    ///
    /// * `key_idx` - Major key index (0-11: C, C#, D, ..., B)
    ///
    /// # Returns
    ///
    /// 12-element template vector for the specified major key
    pub fn get_major_template(&self, key_idx: u32) -> &[f32] {
        &self.major[key_idx as usize % 12]
    }

    /// Get template for minor key
    ///
    /// # Arguments
    ///
    /// * `key_idx` - Minor key index (0-11: C, C#, D, ..., B)
    ///
    /// # Returns
    ///
    /// 12-element template vector for the specified minor key
    pub fn get_minor_template(&self, key_idx: u32) -> &[f32] {
        &self.minor[key_idx as usize % 12]
    }
}

impl Default for KeyTemplates {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_key_templates_creation() {
        let templates = KeyTemplates::new();

        // Check that all templates have 12 elements
        for i in 0..12 {
            assert_eq!(templates.major[i].len(), 12);
            assert_eq!(templates.minor[i].len(), 12);
        }
    }

    #[test]
    fn test_c_major_template() {
        let templates = KeyTemplates::new();
        let c_major = templates.get_major_template(0);

        // C major should strongly emphasize C, E, G (tonic, major third, perfect fifth).
        // With canonical K-K profiles (L2-normalized), absolute values are not tiny, so we test *relative* structure.
        let tonic = c_major[0];
        let third = c_major[4];
        let fifth = c_major[7];

        // Tonic should be the maximum (or tied within float epsilon).
        let max = c_major.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        assert!((tonic - max).abs() < 1e-6);

        // Third and fifth should be among the strongest components.
        let mut sorted = c_major.to_vec();
        sorted.sort_by(|a, b| b.total_cmp(a));
        let top4_threshold = sorted[3];
        assert!(third >= top4_threshold);
        assert!(fifth >= top4_threshold);

        // Strong preference over chromatic tones (e.g., C#, D#, F#, G#, A#)
        let chromatic_avg = (c_major[1] + c_major[3] + c_major[6] + c_major[8] + c_major[10]) / 5.0;
        assert!(tonic > chromatic_avg * 1.4);
        assert!(third > chromatic_avg * 1.1);
        assert!(fifth > chromatic_avg * 1.2);
    }

    #[test]
    fn test_a_minor_template() {
        let templates = KeyTemplates::new();
        let a_minor = templates.get_minor_template(9); // A is index 9

        // A minor should have high values for A, C, E (tonic, minor third, perfect fifth)
        assert!(a_minor[9] > 0.1); // A (tonic)
        assert!(a_minor[0] > 0.1); // C (minor third)
        assert!(a_minor[4] > 0.1); // E (perfect fifth)
    }

    #[test]
    fn get_template_is_none_past_23() {
        let t = KeyTemplates::new_with_template_set(TemplateSet::FaraldoBraw);
        assert_eq!(t.get_template(0), Some(t.get_major_template(0)));
        assert_eq!(t.get_template(12), Some(t.get_minor_template(0)));
        assert_eq!(t.get_template(24), None);
    }

    #[test]
    fn test_get_template() {
        let templates = KeyTemplates::new();

        // Test major keys (0-11)
        let c_major = templates.get_template(0).unwrap();
        assert_eq!(c_major.len(), 12);

        // Test minor keys (12-23)
        let a_minor = templates.get_template(21).unwrap(); // A minor is 12 + 9 = 21
        assert_eq!(a_minor.len(), 12);
    }

    #[test]
    fn test_template_rotation() {
        let templates = KeyTemplates::new();

        // C major and D major should be related by rotation
        let _c_major = templates.get_major_template(0);
        let d_major = templates.get_major_template(2); // D is 2 semitones above C

        // D major should have high value at index 2 (D)
        assert!(d_major[2] > 0.1);

        // The pattern should be rotated
        // C major's tonic (index 0) should correspond to D major's subdominant (index 10)
        // This is a simplified check - the full relationship is more complex
    }

    #[test]
    fn faraldo_braw_templates_are_centred_and_rotate_with_the_tonic() {
        let t = KeyTemplates::new_with_template_set(TemplateSet::FaraldoBraw);
        for k in 0..12u32 {
            for v in [t.get_major_template(k), t.get_minor_template(k)] {
                assert!(v.iter().sum::<f32>().abs() < 1e-5, "not mean-centred");
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                assert!((norm - 1.0).abs() < 1e-5, "not unit length");
                // The tonic is the largest entry.
                let max = v.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
                assert_eq!(v[k as usize], max);
            }
        }
        // A minor's minor third (C) outweighs its major third (C#); C major's is the reverse.
        let a_minor = t.get_minor_template(9);
        assert!(a_minor[0] > a_minor[1]);
        let c_major = t.get_major_template(0);
        assert!(c_major[4] > c_major[3]);
    }

    #[test]
    fn centred_template_scores_rank_keys_like_pearson_correlation() {
        let t = KeyTemplates::new_with_template_set(TemplateSet::FaraldoBraw);
        let chroma = [
            0.9f32, 0.1, 0.4, 0.7, 0.2, 0.5, 0.1, 0.8, 0.3, 0.2, 0.4, 0.2,
        ];
        let pearson = |a: &[f32], b: &[f32]| {
            let (ma, mb) = (a.iter().sum::<f32>() / 12.0, b.iter().sum::<f32>() / 12.0);
            let cov: f32 = a.iter().zip(b).map(|(x, y)| (x - ma) * (y - mb)).sum();
            let va: f32 = a.iter().map(|x| (x - ma).powi(2)).sum();
            let vb: f32 = b.iter().map(|y| (y - mb).powi(2)).sum();
            cov / (va * vb).sqrt()
        };
        let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
        let best = |score: &dyn Fn(&[f32]) -> f32| {
            (0..24u32)
                .max_by(|&a, &b| {
                    score(t.get_template(a).unwrap()).total_cmp(&score(t.get_template(b).unwrap()))
                })
                .unwrap()
        };
        assert_eq!(
            best(&|tpl| dot(&chroma, tpl)),
            best(&|tpl| pearson(&chroma, tpl))
        );
    }
}

//! `diagnostics.tempo_candidates_top_n` limits the emitted tempogram candidate list, and changes
//! no result.

use std::path::PathBuf;
use stratum_dsp::{analyze_audio, AnalysisConfig, AnalysisResult, TempoCandidateDebug};

fn load_wav(name: &str) -> (Vec<f32>, u32) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let mut r = hound::WavReader::open(path).unwrap();
    let spec = r.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap()).collect(),
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>()
                .map(|s| s.unwrap() as f32 / max)
                .collect()
        }
    };
    let ch = spec.channels as usize;
    let mono = raw
        .chunks(ch)
        .map(|c| c.iter().sum::<f32>() / ch as f32)
        .collect();
    (mono, spec.sample_rate)
}

fn analyze_with_top_n(top_n: usize) -> AnalysisResult {
    let (x, sr) = load_wav("128bpm_4bar.wav");
    let mut cfg = AnalysisConfig::default();
    cfg.diagnostics.emit_tempo_candidates = true;
    cfg.diagnostics.tempo_candidates_top_n = top_n;
    analyze_audio(&x, sr, &cfg).unwrap()
}

fn candidates(r: &AnalysisResult) -> &[TempoCandidateDebug] {
    r.metadata
        .tempo_diagnostics
        .candidates
        .as_deref()
        .expect("emit_tempo_candidates is on, so the list is emitted")
}

#[test]
fn emitted_candidates_are_limited_to_top_n() {
    let full = analyze_with_top_n(1000);
    let all = candidates(&full);
    assert!(
        all.len() > 3,
        "the fixture should give more than 3 candidates"
    );

    let r = analyze_with_top_n(3);
    let top = candidates(&r);
    assert_eq!(top.len(), 3, "got {} candidates", top.len());

    // Best first: the 3 kept are the 3 highest-scoring of the full list.
    for (kept, best) in top.iter().zip(all) {
        assert_eq!((kept.bpm, kept.score), (best.bpm, best.score));
    }
    assert!(top.windows(2).all(|w| w[0].score >= w[1].score));

    // On this fixture the candidate the estimator picked is the highest-scoring one.
    if all.iter().any(|c| c.selected) {
        assert!(top.iter().any(|c| c.selected), "selected candidate dropped");
    }
}

#[test]
fn top_n_zero_emits_an_empty_list() {
    let r = analyze_with_top_n(0);
    assert!(candidates(&r).is_empty());
}

#[test]
fn top_n_changes_no_result() {
    let a = analyze_with_top_n(0);
    let b = analyze_with_top_n(3);
    let c = analyze_with_top_n(1000);
    for r in [&b, &c] {
        assert_eq!(r.bpm, a.bpm);
        assert_eq!(r.bpm_confidence, a.bpm_confidence);
        assert_eq!(r.key, a.key);
        assert_eq!(r.key_confidence, a.key_confidence);
        assert_eq!(r.grid_stability, a.grid_stability);
        assert_eq!(r.beat_grid.beats, a.beat_grid.beats);
        assert_eq!(r.beat_grid.downbeats, a.beat_grid.downbeats);
    }
}

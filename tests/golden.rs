//! Golden-output test: `analyze_audio` results for fixed inputs must not change while the
//! pipeline is refactored (v2 phase 1). Regenerate deliberately with
//! `STRATUM_UPDATE_GOLDEN=1 cargo test --test golden`, and say why in the commit message.
//!
//! Outputs are kept per operating system in `tests/golden/<os>/` because the same code gives
//! slightly different floats on Windows and Linux, and on near-silent input
//! (`mixed_silence.wav`) that difference changes the beat grid itself, which no tolerance can
//! absorb. v1.1.0 shows exactly the same Windows/Linux differences. When regenerating, do it on
//! both Windows and Linux (CI runs Linux). An OS with no folder is skipped.

use serde_json::Value;
use std::path::PathBuf;
use stratum_dsp::{analyze_audio, AnalysisConfig};

const SR: u32 = 44_100;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load_wav(name: &str) -> (Vec<f32>, u32) {
    let mut r = hound::WavReader::open(root().join("tests/fixtures").join(name)).unwrap();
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

fn click_track(bpm: f32, start_s: f32, total_s: f32) -> Vec<f32> {
    let total = (SR as f32 * total_s) as usize;
    let mut x = vec![0.0f32; total];
    let period = 60.0 / bpm as f64;
    let mut t = start_s as f64;
    while t < total_s as f64 {
        let s0 = (t * SR as f64).round() as usize;
        for i in 0..2000 {
            if s0 + i < total {
                let env = (-(i as f32) / 300.0).exp();
                x[s0 + i] += 0.8 * env * ((i as f32) * 0.3).sin();
            }
        }
        t += period;
    }
    x
}

fn cases() -> Vec<(&'static str, Vec<f32>, u32, AnalysisConfig)> {
    let mut v = Vec::new();
    for name in [
        "120bpm_4bar.wav",
        "128bpm_4bar.wav",
        "cmajor_scale.wav",
        "mixed_silence.wav",
    ] {
        let (x, sr) = load_wav(name);
        v.push((name, x, sr, AnalysisConfig::default()));
    }
    v.push((
        "click_128_lead3s",
        click_track(128.0, 3.0, 40.0),
        SR,
        AnalysisConfig::default(),
    ));
    v.push((
        "click_174",
        click_track(174.0, 0.0, 40.0),
        SR,
        AnalysisConfig::default(),
    ));
    let (x, sr) = load_wav("128bpm_4bar.wav");
    let cfg = AnalysisConfig {
        emit_tempogram_candidates: true,
        ..AnalysisConfig::default()
    };
    v.push(("128bpm_4bar_candidates", x, sr, cfg));
    v.push((
        "click_128_force_legacy",
        click_track(128.0, 0.0, 30.0),
        SR,
        AnalysisConfig {
            force_legacy_bpm: true,
            ..AnalysisConfig::default()
        },
    ));
    v.push((
        "click_128_bpm_fusion",
        click_track(128.0, 0.0, 30.0),
        SR,
        AnalysisConfig {
            enable_bpm_fusion: true,
            ..AnalysisConfig::default()
        },
    ));
    v.push((
        "click_70_percussive_fallback",
        click_track(70.0, 2.0, 30.0),
        SR,
        AnalysisConfig {
            enable_tempogram_percussive_fallback: true,
            ..AnalysisConfig::default()
        },
    ));
    let (x, sr) = load_wav("128bpm_4bar.wav");
    v.push((
        "128bpm_4bar_beat_sync_key",
        x,
        sr,
        AnalysisConfig {
            enable_key_beat_synchronous: true,
            ..AnalysisConfig::default()
        },
    ));
    v
}

fn result_json(samples: &[f32], sr: u32, cfg: AnalysisConfig) -> Value {
    let r = analyze_audio(samples, sr, cfg).unwrap();
    // Documented ranges; the golden files must never pin a value outside them (1.3.0 review
    // finding 2: `click_128_force_legacy` used to record bpm_confidence 2.73).
    for (field, v) in [
        ("bpm_confidence", r.bpm_confidence),
        ("key_confidence", r.key_confidence),
        ("key_clarity", r.key_clarity),
        ("grid_stability", r.grid_stability),
    ] {
        assert!((0.0..=1.0).contains(&v), "{field} = {v} is outside 0..=1");
    }
    let mut j = serde_json::to_value(&r).unwrap();
    j["metadata"]["processing_time_ms"] = Value::from(0.0); // wall-clock, not a result
    assert_eq!(
        j["metadata"]["algorithm_version"],
        env!("CARGO_PKG_VERSION")
    );
    j["metadata"]["algorithm_version"] = Value::from("<crate version>"); // checked above; not a result
    j
}

// Each OS has its own golden files; the tolerance only absorbs small run-to-run noise such as
// toolchain or CPU differences on the same OS. Collects every mismatch instead of stopping at the first, so one run shows the whole picture.
fn check_close(path: &str, got: &Value, want: &Value, errors: &mut Vec<String>) {
    match (got, want) {
        (Value::Number(g), Value::Number(w)) if g.is_f64() || w.is_f64() => {
            let (g, w) = (g.as_f64().unwrap(), w.as_f64().unwrap());
            let ok = (g - w).abs() <= 1e-6 || (g - w).abs() <= 1e-4 * w.abs();
            if !ok {
                let rel = (g - w).abs() / w.abs().max(f64::MIN_POSITIVE);
                errors.push(format!(
                    "{path}: got {g}, golden {w} (abs {:.3e}, rel {rel:.3e})",
                    (g - w).abs()
                ));
            }
        }
        (Value::Array(g), Value::Array(w)) => {
            if g.len() != w.len() {
                errors.push(format!("{path}: length {} vs golden {}", g.len(), w.len()));
                return;
            }
            for (i, (a, b)) in g.iter().zip(w).enumerate() {
                check_close(&format!("{path}[{i}]"), a, b, errors);
            }
        }
        (Value::Object(g), Value::Object(w)) => {
            let mut gk: Vec<_> = g.keys().collect();
            let mut wk: Vec<_> = w.keys().collect();
            gk.sort();
            wk.sort();
            if gk != wk {
                errors.push(format!("{path}: fields {gk:?} vs golden {wk:?}"));
                return;
            }
            for k in wk {
                check_close(&format!("{path}.{k}"), &g[k], &w[k], errors);
            }
        }
        _ => {
            if got != want {
                errors.push(format!("{path}: got {got}, golden {want}"));
            }
        }
    }
}

#[test]
fn analyze_audio_matches_golden_outputs() {
    let update = std::env::var("STRATUM_UPDATE_GOLDEN")
        .map(|v| v == "1")
        .unwrap_or(false);
    let os = std::env::consts::OS;
    let dir = root().join("tests/golden").join(os);
    if !update && !dir.is_dir() {
        eprintln!(
            "no golden outputs for {os} in {}; skipping (generate with STRATUM_UPDATE_GOLDEN=1)",
            dir.display()
        );
        return;
    }
    let mut errors = Vec::new();
    for (name, x, sr, cfg) in cases() {
        let got = result_json(&x, sr, cfg);
        let file = dir.join(format!("{name}.json"));
        if update {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&file, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
            continue;
        }
        let want: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap_or_else(|_| {
                panic!(
                    "missing {}; run with STRATUM_UPDATE_GOLDEN=1",
                    file.display()
                )
            }))
            .unwrap();
        check_close(name, &got, &want, &mut errors);
    }
    assert!(
        errors.is_empty(),
        "{} golden mismatch(es):\n{}",
        errors.len(),
        errors.join("\n")
    );
}

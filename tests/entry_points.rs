//! The focused entry points must agree with `analyze_audio` on the same input and config.

use stratum_dsp::{analyze_audio, analyze_bpm, AnalysisConfig};

const SR: u32 = 44_100;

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

#[test]
fn analyze_bpm_matches_analyze_audio() {
    for &(bpm, lead) in &[(128.0f32, 0.0f32), (124.5, 2.5), (140.0, 0.0)] {
        let x = click_track(bpm, lead, 30.0);
        let full = analyze_audio(&x, SR, AnalysisConfig::default()).unwrap();
        let tempo = analyze_bpm(&x, SR, AnalysisConfig::default()).unwrap();
        assert_eq!(tempo.bpm, full.bpm);
        assert_eq!(tempo.bpm_confidence, full.bpm_confidence);
        assert_eq!(tempo.beat_grid.beats, full.beat_grid.beats);
        assert_eq!(tempo.beat_grid.downbeats, full.beat_grid.downbeats);
        assert_eq!(tempo.beat_grid.bars, full.beat_grid.bars);
        assert_eq!(tempo.grid_stability, full.grid_stability);
    }
}

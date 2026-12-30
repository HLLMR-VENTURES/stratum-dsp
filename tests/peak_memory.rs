//! Peak heap of the tempo stage, counted by a global allocator. It has its own test binary with
//! a single test, so nothing else allocates while it measures.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use stratum_dsp::{analyze_audio, analyze_bpm, AnalysisConfig};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

// SAFETY: every call goes to `System` unchanged; only counters are added. `realloc` and
// `alloc_zeroed` use the trait's defaults, which call these two.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(live, Relaxed);
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Decaying clicks at `bpm` over quiet noise.
fn clicks(bpm: f32, secs: f32, sample_rate: u32) -> Vec<f32> {
    let n = (secs * sample_rate as f32) as usize;
    let mut state = 3u32;
    let mut x: Vec<f32> = (0..n)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (((state >> 8) as f32 / (1u32 << 24) as f32) * 2.0 - 1.0) * 0.02
        })
        .collect();
    let period = (60.0 / bpm * sample_rate as f32) as usize;
    for start in (0..n).step_by(period) {
        for i in 0..400.min(n - start) {
            x[start + i] += (-(i as f32) / 60.0).exp() * (i as f32 * 0.35).sin();
        }
    }
    x
}

#[test]
fn multi_resolution_tempo_holds_no_spectrogram_copies() {
    let sample_rate = 44_100;
    // A tempogram estimate of 170-200 BPM always escalates to multi-resolution.
    let samples = clicks(172.0, 60.0, sample_rate);
    let config = AnalysisConfig::default();

    // `analyze_bpm` runs the same tempo stage but does not report this. The peak alone cannot
    // tell: without multi-resolution it is nearly the same.
    let diagnostics = analyze_audio(&samples, sample_rate, &config)
        .unwrap()
        .metadata
        .tempo_diagnostics;
    assert_eq!(
        diagnostics.multi_res_triggered,
        Some(true),
        "multi-resolution did not run, so this would measure nothing"
    );

    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let result = analyze_bpm(&samples, sample_rate, &config).unwrap();
    let peak = PEAK.load(Relaxed) - before;

    let frames = (samples.len() - config.frame_size) / config.hop_size + 1;
    let spectrogram = frames * (config.frame_size / 2 + 1) * std::mem::size_of::<f32>();
    let ratio = peak as f64 / spectrogram as f64;
    println!("bpm {} peak/spectrogram {ratio:.2}", result.bpm);

    // In units of the shared hop-512 spectrogram: that one, the odd hop-256 frames (1) and the
    // preprocessed samples (0.5) are needed. Copying the shared rows for the other hops adds
    // 1.5; keeping every log-compressed hop-256 row in SuperFlux adds 2.
    assert!(
        ratio < 3.0,
        "peak heap is {ratio:.2} times the shared spectrogram"
    );
}

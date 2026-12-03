//! Example: Analyze a single audio file
//!
//! This example demonstrates how to analyze an audio file and print the results.
//! Can be used as a CLI tool for validation scripts.
//!
//! ```text
//! cargo run --release --features decode --example analyze_file -- [--json] <audio_file>
//! ```

use std::env;
use stratum_dsp::{analyze_audio, AnalysisConfig};

/// Decodes an audio file to mono `f32` samples with `stratum_dsp::decode_file`.
fn decode_audio_file(path: &str) -> Result<(Vec<f32>, u32), Box<dyn std::error::Error>> {
    let audio = stratum_dsp::decode_file(path)?;
    Ok((audio.samples, audio.sample_rate))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        eprintln!("Usage: {} <audio_file> [--json] [--debug] [--debug-track-id ID] [--debug-gt-bpm X] [--no-preprocess] [--no-normalize] [--no-trim] [--no-onset-consensus] [--no-tempogram-multi-res] [--no-tempogram-band-fusion] [--band-score-fusion] [--no-tempogram-mel-novelty] [--mel-n-mels N] [--mel-fmin-hz X] [--mel-fmax-hz X] [--mel-max-filter-bins N] [--mel-weight X] [--novelty-w-spectral X] [--novelty-w-energy X] [--novelty-w-hfc X] [--novelty-local-mean-window N] [--novelty-smooth-window N] [--band-low-max-hz X] [--band-mid-max-hz X] [--band-high-max-hz X] [--band-w-full X] [--band-w-low X] [--band-w-mid X] [--band-w-high X] [--band-support-threshold X] [--band-consensus-bonus X] [--superflux-max-filter-bins N] [--multi-res-top-k N] [--multi-res-w512 X] [--multi-res-w256 X] [--multi-res-w1024 X] [--multi-res-structural-discount X] [--multi-res-double-time-512-factor X] [--multi-res-margin-threshold X] [--bpm-candidates] [--bpm-candidates-top N] [--legacy-preferred-min X] [--legacy-preferred-max X] [--legacy-soft-min X] [--legacy-soft-max X] [--legacy-mul-preferred X] [--legacy-mul-soft X] [--legacy-mul-extreme X] [--no-key-harmonic-mask] [--key-harmonic-mask-power X] [--key-hpcp] [--key-hpcp-peaks N] [--key-hpcp-harmonics N] [--key-hpcp-harmonic-decay X] [--key-hpcp-mag-power X] [--no-key-spec-smooth] [--key-spec-smooth-margin N]", args[0]);
        std::process::exit(1);
    }

    let audio_file = &args[1];
    let json_output = args.contains(&"--json".to_string());
    let debug_mode = args.contains(&"--debug".to_string());
    let no_preprocess = args.contains(&"--no-preprocess".to_string());
    let no_normalize = args.contains(&"--no-normalize".to_string());
    let no_trim = args.contains(&"--no-trim".to_string());
    let no_onset_consensus = args.contains(&"--no-onset-consensus".to_string());
    let bpm_candidates = args.contains(&"--bpm-candidates".to_string());
    let no_tempogram_multi_res = args.contains(&"--no-tempogram-multi-res".to_string());
    let no_tempogram_band_fusion = args.contains(&"--no-tempogram-band-fusion".to_string());
    let band_score_fusion = args.contains(&"--band-score-fusion".to_string());
    let no_tempogram_mel_novelty = args.contains(&"--no-tempogram-mel-novelty".to_string());
    let no_key_spec_smooth = args.contains(&"--no-key-spec-smooth".to_string());
    let no_key_harmonic_mask = args.contains(&"--no-key-harmonic-mask".to_string());
    let no_key_stft_override = args.contains(&"--no-key-stft-override".to_string());
    let key_hpcp = args.contains(&"--key-hpcp".to_string());

    fn arg_value(args: &[String], name: &str) -> Option<String> {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    }

    fn parse_f32(args: &[String], name: &str) -> Option<f32> {
        arg_value(args, name).and_then(|v| v.parse::<f32>().ok())
    }

    fn parse_usize(args: &[String], name: &str) -> Option<usize> {
        arg_value(args, name).and_then(|v| v.parse::<usize>().ok())
    }

    let debug_track_id = arg_value(&args, "--debug-track-id").and_then(|v| v.parse::<u32>().ok());
    let debug_gt_bpm = arg_value(&args, "--debug-gt-bpm").and_then(|v| v.parse::<f32>().ok());

    // Initialize logger - set debug level if requested or if RUST_LOG is set
    let filter = if debug_mode { "debug" } else { "info" };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(filter)).init();

    // Decode audio file
    let (samples, sample_rate) = decode_audio_file(audio_file)?;

    if samples.is_empty() {
        eprintln!("ERROR: No audio samples decoded from file");
        std::process::exit(1);
    }

    // Configure analysis
    let mut config = AnalysisConfig::default();
    if no_preprocess {
        config.preprocess.normalize = false;
        config.preprocess.trim_silence = false;
    }
    if no_normalize {
        config.preprocess.normalize = false;
    }
    if no_trim {
        config.preprocess.trim_silence = false;
    }
    if no_onset_consensus {
        config.onset.consensus = false;
    }
    if bpm_candidates {
        config.diagnostics.emit_tempo_candidates = true;
    }
    if let Some(n) = parse_usize(&args, "--bpm-candidates-top") {
        config.diagnostics.emit_tempo_candidates = true;
        config.diagnostics.tempo_candidates_top_n = n;
    }

    // Key tuning flags (Phase 1F+ key fixes)
    if no_key_harmonic_mask {
        config.key.harmonic_mask = false;
    }
    if let Some(x) = parse_f32(&args, "--key-harmonic-mask-power") {
        config.key.harmonic_mask_power = x;
    }

    // Key-only STFT override (higher frequency resolution for key detection).
    // Any explicit override parameter implicitly enables the override.
    if no_key_stft_override {
        config.key.stft_override = false;
    }
    if args.contains(&"--key-stft-override".to_string()) {
        config.key.stft_override = true;
    }
    if let Some(n) = parse_usize(&args, "--key-stft-frame-size") {
        config.key.stft_override = true;
        config.key.stft_frame_size = n.max(256);
    }
    if let Some(n) = parse_usize(&args, "--key-stft-hop-size") {
        config.key.stft_override = true;
        config.key.stft_hop_size = n.max(1);
    }

    // Key template set selection
    if args.contains(&"--key-template-temperley".to_string()) {
        config.key.templates = stratum_dsp::TemplateSet::Temperley;
    }
    if args.contains(&"--key-template-kk".to_string()) {
        config.key.templates = stratum_dsp::TemplateSet::KrumhanslKessler;
    }

    // HPCP-style key chroma flags (experimental)
    if key_hpcp {
        config.key.hpcp = true;
    }
    if let Some(n) = parse_usize(&args, "--key-hpcp-peaks") {
        config.key.hpcp = true;
        config.key.hpcp_peaks_per_frame = n;
    }
    if let Some(n) = parse_usize(&args, "--key-hpcp-harmonics") {
        config.key.hpcp = true;
        config.key.hpcp_num_harmonics = n;
    }
    if let Some(x) = parse_f32(&args, "--key-hpcp-harmonic-decay") {
        config.key.hpcp = true;
        config.key.hpcp_harmonic_decay = x;
    }
    if let Some(x) = parse_f32(&args, "--key-hpcp-mag-power") {
        config.key.hpcp = true;
        config.key.hpcp_mag_power = x;
    }

    if no_key_spec_smooth {
        config.key.spectrogram_time_smoothing = false;
    }
    if let Some(n) = parse_usize(&args, "--key-spec-smooth-margin") {
        config.key.spectrogram_smooth_margin = n;
    }

    // Multi-resolution tempogram tuning (Phase 1F)
    if no_tempogram_multi_res {
        config.tempo.tempogram.multi_resolution = false;
    }
    if let Some(n) = parse_usize(&args, "--multi-res-top-k") {
        config.tempo.tempogram.multi_resolution = true;
        config.tempo.tempogram.multi_res_top_k = n;
    }
    if let Some(v) = parse_f32(&args, "--multi-res-w512") {
        config.tempo.tempogram.multi_resolution = true;
        config.tempo.tempogram.multi_res_w512 = v;
    }
    if let Some(v) = parse_f32(&args, "--multi-res-w256") {
        config.tempo.tempogram.multi_resolution = true;
        config.tempo.tempogram.multi_res_w256 = v;
    }
    if let Some(v) = parse_f32(&args, "--multi-res-w1024") {
        config.tempo.tempogram.multi_resolution = true;
        config.tempo.tempogram.multi_res_w1024 = v;
    }
    if let Some(v) = parse_f32(&args, "--multi-res-structural-discount") {
        config.tempo.tempogram.multi_resolution = true;
        config.tempo.tempogram.multi_res_structural_discount = v;
    }
    if let Some(v) = parse_f32(&args, "--multi-res-double-time-512-factor") {
        config.tempo.tempogram.multi_resolution = true;
        config.tempo.tempogram.multi_res_double_time_512_factor = v;
    }
    if let Some(v) = parse_f32(&args, "--multi-res-margin-threshold") {
        config.tempo.tempogram.multi_resolution = true;
        config.tempo.tempogram.multi_res_margin_threshold = v;
    }

    // Band fusion tuning (Phase 1F)
    if no_tempogram_band_fusion {
        config.tempo.tempogram.band_fusion = false;
    }
    if band_score_fusion {
        config.tempo.tempogram.band_seed_only = false;
    }
    if no_tempogram_mel_novelty {
        config.tempo.tempogram.mel_novelty = false;
    }
    if debug_track_id.is_some() {
        config.diagnostics.track_id = debug_track_id;
        config.diagnostics.reference_bpm = debug_gt_bpm;
    }
    if let Some(v) = parse_f32(&args, "--band-low-max-hz") {
        config.tempo.tempogram.band_low_max_hz = v;
    }
    if let Some(v) = parse_f32(&args, "--band-mid-max-hz") {
        config.tempo.tempogram.band_mid_max_hz = v;
    }
    if let Some(v) = parse_f32(&args, "--band-high-max-hz") {
        config.tempo.tempogram.band_high_max_hz = v;
    }
    if let Some(v) = parse_f32(&args, "--band-w-full") {
        config.tempo.tempogram.band_w_full = v;
    }
    if let Some(v) = parse_f32(&args, "--band-w-low") {
        config.tempo.tempogram.band_w_low = v;
    }
    if let Some(v) = parse_f32(&args, "--band-w-mid") {
        config.tempo.tempogram.band_w_mid = v;
    }
    if let Some(v) = parse_f32(&args, "--band-w-high") {
        config.tempo.tempogram.band_w_high = v;
    }
    if let Some(v) = parse_usize(&args, "--superflux-max-filter-bins") {
        config.tempo.tempogram.superflux_max_filter_bins = v;
    }
    if let Some(v) = parse_f32(&args, "--band-support-threshold") {
        config.tempo.tempogram.band_support_threshold = v;
    }
    if let Some(v) = parse_f32(&args, "--band-consensus-bonus") {
        config.tempo.tempogram.band_consensus_bonus = v;
    }
    if let Some(v) = parse_usize(&args, "--mel-n-mels") {
        config.tempo.tempogram.mel_n_mels = v;
    }
    if let Some(v) = parse_f32(&args, "--mel-fmin-hz") {
        config.tempo.tempogram.mel_fmin_hz = v;
    }
    if let Some(v) = parse_f32(&args, "--mel-fmax-hz") {
        config.tempo.tempogram.mel_fmax_hz = v;
    }
    if let Some(v) = parse_usize(&args, "--mel-max-filter-bins") {
        config.tempo.tempogram.mel_max_filter_bins = v;
    }
    if let Some(v) = parse_f32(&args, "--mel-weight") {
        config.tempo.tempogram.mel_weight = v;
    }
    if let Some(v) = parse_f32(&args, "--novelty-w-spectral") {
        config.tempo.tempogram.novelty_w_spectral = v;
    }
    if let Some(v) = parse_f32(&args, "--novelty-w-energy") {
        config.tempo.tempogram.novelty_w_energy = v;
    }
    if let Some(v) = parse_f32(&args, "--novelty-w-hfc") {
        config.tempo.tempogram.novelty_w_hfc = v;
    }
    if let Some(v) = parse_usize(&args, "--novelty-local-mean-window") {
        config.tempo.tempogram.novelty_local_mean_window = v;
    }
    if let Some(v) = parse_usize(&args, "--novelty-smooth-window") {
        config.tempo.tempogram.novelty_smooth_window = v;
    }

    // Optional tuning overrides for legacy BPM guardrails (confidence multipliers by tempo range)
    if let Some(v) = parse_f32(&args, "--legacy-preferred-min") {
        config.tempo.legacy.preferred_min = v;
    }
    if let Some(v) = parse_f32(&args, "--legacy-preferred-max") {
        config.tempo.legacy.preferred_max = v;
    }
    if let Some(v) = parse_f32(&args, "--legacy-soft-min") {
        config.tempo.legacy.soft_min = v;
    }
    if let Some(v) = parse_f32(&args, "--legacy-soft-max") {
        config.tempo.legacy.soft_max = v;
    }
    if let Some(v) = parse_f32(&args, "--legacy-mul-preferred") {
        config.tempo.legacy.conf_mul_preferred = v;
    }
    if let Some(v) = parse_f32(&args, "--legacy-mul-soft") {
        config.tempo.legacy.conf_mul_soft = v;
    }
    if let Some(v) = parse_f32(&args, "--legacy-mul-extreme") {
        config.tempo.legacy.conf_mul_extreme = v;
    }

    if debug_mode {
        println!("=== DEBUG MODE ===");
        println!("Audio file: {}", audio_file);
        println!(
            "Samples: {}, Sample rate: {} Hz",
            samples.len(),
            sample_rate
        );
        println!(
            "Duration: {:.2} seconds",
            samples.len() as f32 / sample_rate as f32
        );
        println!();
    }

    // Analyze
    let result = match analyze_audio(&samples, sample_rate, &config) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("ERROR: Analysis failed: {}", e);
            std::process::exit(1);
        }
    };

    // Confidence scores (computed by analyze_audio)
    let confidence = &result.confidence;

    // Output results
    if json_output {
        // JSON output for parsing by validation scripts
        println!("{{");
        println!("  \"bpm\": {:.2},", result.bpm);
        println!("  \"bpm_confidence\": {:.2},", confidence.bpm_confidence);
        match result.key {
            Some(k) => println!("  \"key\": \"{}\",", k.name()),
            None => println!("  \"key\": null,"),
        }
        println!("  \"key_confidence\": {:.2},", confidence.key_confidence);
        println!("  \"key_clarity\": {:.2},", result.key_clarity);
        println!("  \"grid_stability\": {:.2},", result.grid_stability);
        if let Some(v) = result.metadata.tempo_diagnostics.multi_res_triggered {
            println!(
                "  \"tempogram_multi_res_triggered\": {},",
                if v { "true" } else { "false" }
            );
        }
        if let Some(v) = result.metadata.tempo_diagnostics.multi_res_used {
            println!(
                "  \"tempogram_multi_res_used\": {},",
                if v { "true" } else { "false" }
            );
        }
        if let Some(cands) = result.metadata.tempo_diagnostics.candidates.as_ref() {
            println!("  \"bpm_candidates\": [");
            for (i, c) in cands.iter().enumerate() {
                let comma = if i + 1 == cands.len() { "" } else { "," };
                println!(
                    "    {{ \"bpm\": {:.2}, \"score\": {:.4}, \"fft_norm\": {:.4}, \"autocorr_norm\": {:.4}, \"selected\": {} }}{}",
                    c.bpm,
                    c.score,
                    c.fft_norm,
                    c.autocorr_norm,
                    if c.selected { "true" } else { "false" },
                    comma
                );
            }
            println!("  ],");
        }
        println!(
            "  \"processing_time_ms\": {:.2}",
            result.metadata.processing_time_ms
        );
        println!("}}");
    } else {
        // Human-readable output
        println!("Analysis Results:");
        println!(
            "  BPM: {:.2} (confidence: {:.2})",
            result.bpm, confidence.bpm_confidence
        );
        println!(
            "  Key: {} (confidence: {:.2}, clarity: {:.2})",
            result.key.map_or("none".to_string(), |k| k.name()),
            confidence.key_confidence,
            result.key_clarity
        );
        println!("  Grid stability: {:.2}", result.grid_stability);
        println!(
            "  Processing time: {:.2} ms",
            result.metadata.processing_time_ms
        );
    }

    Ok(())
}

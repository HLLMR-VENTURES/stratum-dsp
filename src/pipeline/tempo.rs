use crate::config::AnalysisConfig;
use crate::error::AnalysisError;

#[derive(Debug, Default)]
pub(crate) struct TempoDiagnostics {
    pub candidates: Option<Vec<crate::analysis::result::TempoCandidateDebug>>,
    pub multi_res_triggered: Option<bool>,
    pub multi_res_used: Option<bool>,
    pub percussive_triggered: Option<bool>,
    pub percussive_used: Option<bool>,
}

pub(crate) struct TempoStage {
    /// BPM after v1.1 refinement; 0.0 when no estimate.
    pub bpm: f32,
    pub bpm_confidence: f32,
    pub diagnostics: TempoDiagnostics,
}

pub(crate) fn estimate_tempo(
    trimmed: &[f32],
    sample_rate: u32,
    energy_onsets: &[usize],
    magnitude_spec_frames: &[Vec<f32>],
    config: &AnalysisConfig,
) -> Result<TempoStage, AnalysisError> {
    // Aliases so the moved block compiles unchanged.
    let trimmed_samples = trimmed;
    let energy_onsets: Vec<usize> = energy_onsets.to_vec();

    // Onset consensus (improves legacy BPM fallback robustness)
    //
    // Important: Tempogram BPM does NOT use these onsets, but the legacy BPM estimator does.
    // The beat tracker computes its own onset strength (since 1.4.0). Since we will compare
    // or integrate legacy and tempogram estimates, we want the best onsets we can get.
    let mut onsets_for_legacy: Vec<usize> = energy_onsets.clone();

    if config.enable_onset_consensus && !magnitude_spec_frames.is_empty() {
        use crate::features::onset::consensus::{vote_onsets, OnsetConsensus};
        use crate::features::onset::hfc::detect_hfc_onsets;
        use crate::features::onset::spectral_flux::detect_spectral_flux_onsets;

        let to_samples = |frames: Vec<usize>, hop_size: usize, n_samples: usize| -> Vec<usize> {
            let mut out: Vec<usize> = frames
                .into_iter()
                .map(|f| f.saturating_mul(hop_size))
                .filter(|&s| s < n_samples)
                .collect();
            out.sort_unstable();
            out.dedup();
            out
        };

        let spectral_onsets_frames = match detect_spectral_flux_onsets(
            magnitude_spec_frames,
            config.onset_threshold_percentile,
        ) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("Spectral flux onset detection failed: {}", e);
                Vec::new()
            }
        };
        let spectral_onsets_samples = to_samples(
            spectral_onsets_frames,
            config.hop_size,
            trimmed_samples.len(),
        );

        let hfc_onsets_frames = match detect_hfc_onsets(
            magnitude_spec_frames,
            sample_rate,
            config.onset_threshold_percentile,
        ) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("HFC onset detection failed: {}", e);
                Vec::new()
            }
        };
        let hfc_onsets_samples =
            to_samples(hfc_onsets_frames, config.hop_size, trimmed_samples.len());

        let hpss_onsets_samples = if config.enable_hpss_onsets {
            use crate::features::onset::hpss::{detect_hpss_onsets, hpss_decompose};
            match hpss_decompose(magnitude_spec_frames, config.hpss_margin)
                .and_then(|(_, p)| detect_hpss_onsets(&p, config.onset_threshold_percentile))
            {
                Ok(hpss_frames) => to_samples(hpss_frames, config.hop_size, trimmed_samples.len()),
                Err(e) => {
                    log::warn!("HPSS onset detection failed: {}", e);
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        log::debug!(
            "Onset detectors: energy_flux(samples)={}, spectral_flux(samples)={}, hfc(samples)={}, hpss(samples)={}",
            energy_onsets.len(),
            spectral_onsets_samples.len(),
            hfc_onsets_samples.len(),
            hpss_onsets_samples.len()
        );

        let consensus = OnsetConsensus {
            energy_flux: energy_onsets.clone(),
            spectral_flux: spectral_onsets_samples,
            hfc: hfc_onsets_samples,
            hpss: hpss_onsets_samples,
        };

        match vote_onsets(
            consensus,
            config.onset_consensus_weights,
            config.onset_consensus_tolerance_ms,
            sample_rate,
        ) {
            Ok(candidates) => {
                // Default policy: prefer onsets confirmed by >=2 methods.
                // If that yields nothing, fall back to the full clustered set (>=1 method).
                let mut strong: Vec<usize> = candidates
                    .iter()
                    .filter(|c| c.voted_by >= 2)
                    .map(|c| c.time_samples)
                    .collect();
                strong.sort_unstable();
                strong.dedup();

                let mut any: Vec<usize> = candidates.iter().map(|c| c.time_samples).collect();
                any.sort_unstable();
                any.dedup();

                let chosen = if !strong.is_empty() { strong } else { any };
                if !chosen.is_empty() {
                    log::debug!(
                        "Onset consensus: chosen {} onsets (strong>=2 methods: {}, total_clusters: {})",
                        chosen.len(),
                        candidates.iter().filter(|c| c.voted_by >= 2).count(),
                        candidates.len()
                    );
                    onsets_for_legacy = chosen;
                } else {
                    log::debug!("Onset consensus produced no candidates; using energy-flux onsets");
                }
            }
            Err(e) => {
                log::warn!("Onset consensus voting failed: {}", e);
            }
        }
    }

    // BPM estimation: tempogram (Phase 1F) + legacy (Phase 1B), optionally fused
    let legacy_estimate = {
        use crate::features::period::{
            estimate_bpm, estimate_bpm_with_guardrails, LegacyBpmGuardrails,
        };
        if onsets_for_legacy.len() >= 2 {
            if config.enable_legacy_bpm_guardrails {
                let guardrails = LegacyBpmGuardrails {
                    preferred_min: config.legacy_bpm_preferred_min,
                    preferred_max: config.legacy_bpm_preferred_max,
                    soft_min: config.legacy_bpm_soft_min,
                    soft_max: config.legacy_bpm_soft_max,
                    mul_preferred: config.legacy_bpm_conf_mul_preferred,
                    mul_soft: config.legacy_bpm_conf_mul_soft,
                    mul_extreme: config.legacy_bpm_conf_mul_extreme,
                };
                estimate_bpm_with_guardrails(
                    &onsets_for_legacy,
                    sample_rate,
                    config.hop_size,
                    config.min_bpm,
                    config.max_bpm,
                    config.bpm_resolution,
                    guardrails,
                )?
            } else {
                estimate_bpm(
                    &onsets_for_legacy,
                    sample_rate,
                    config.hop_size,
                    config.min_bpm,
                    config.max_bpm,
                    config.bpm_resolution,
                )?
            }
        } else {
            None
        }
    };

    let mut tempogram_candidates: Option<Vec<crate::analysis::result::TempoCandidateDebug>> = None;
    let mut tempogram_multi_res_triggered: Option<bool> = None;
    let mut tempogram_multi_res_used: Option<bool> = None;
    let mut tempogram_percussive_triggered: Option<bool> = None;
    let mut tempogram_percussive_used: Option<bool> = None;

    let tempogram_estimate = if !config.force_legacy_bpm && !magnitude_spec_frames.is_empty() {
        use crate::analysis::result::TempoCandidateDebug;
        use crate::features::period::multi_resolution::multi_resolution_tempogram_from_samples;
        use crate::features::period::tempogram::{
            estimate_bpm_tempogram, estimate_bpm_tempogram_band_fusion,
            estimate_bpm_tempogram_with_candidates,
            estimate_bpm_tempogram_with_candidates_band_fusion, TempogramBandFusionConfig,
        };

        let band_cfg = TempogramBandFusionConfig {
            enabled: config.enable_tempogram_band_fusion,
            low_max_hz: config.tempogram_band_low_max_hz,
            mid_max_hz: config.tempogram_band_mid_max_hz,
            high_max_hz: config.tempogram_band_high_max_hz,
            w_full: config.tempogram_band_w_full,
            w_low: config.tempogram_band_w_low,
            w_mid: config.tempogram_band_w_mid,
            w_high: config.tempogram_band_w_high,
            seed_only: config.tempogram_band_seed_only,
            support_threshold: config.tempogram_band_support_threshold,
            consensus_bonus: config.tempogram_band_consensus_bonus,
            enable_mel: config.enable_tempogram_mel_novelty,
            mel_n_mels: config.tempogram_mel_n_mels,
            mel_fmin_hz: config.tempogram_mel_fmin_hz,
            mel_fmax_hz: config.tempogram_mel_fmax_hz,
            mel_max_filter_bins: config.tempogram_mel_max_filter_bins,
            w_mel: config.tempogram_mel_weight,
            novelty_w_spectral: config.tempogram_novelty_w_spectral,
            novelty_w_energy: config.tempogram_novelty_w_energy,
            novelty_w_hfc: config.tempogram_novelty_w_hfc,
            novelty_local_mean_window: config.tempogram_novelty_local_mean_window,
            novelty_smooth_window: config.tempogram_novelty_smooth_window,
            debug_track_id: config.debug_track_id,
            debug_gt_bpm: config.debug_gt_bpm,
            debug_top_n: config.debug_top_n,
            superflux_max_filter_bins: config.tempogram_superflux_max_filter_bins,
        };

        let use_aux_variants = config.enable_tempogram_band_fusion
            || config.enable_tempogram_mel_novelty
            || config.tempogram_band_consensus_bonus > 0.0;

        if config.enable_tempogram_multi_resolution {
            // Run single-resolution tempogram first; only escalate to multi-resolution
            // when the result looks ambiguous (prevents global regressions).
            let base_top_n = config
                .tempogram_candidates_top_n
                .max(config.tempogram_multi_res_top_k)
                .max(10);

            let base_call = if use_aux_variants {
                estimate_bpm_tempogram_with_candidates_band_fusion(
                    magnitude_spec_frames,
                    sample_rate,
                    config.hop_size as u32,
                    config.min_bpm,
                    config.max_bpm,
                    config.bpm_resolution,
                    base_top_n,
                    band_cfg.clone(),
                )
            } else {
                estimate_bpm_tempogram_with_candidates(
                    magnitude_spec_frames,
                    sample_rate,
                    config.hop_size as u32,
                    config.min_bpm,
                    config.max_bpm,
                    config.bpm_resolution,
                    base_top_n,
                )
            };

            match base_call {
                Ok((base_est, base_cands)) => {
                    let trap_low = base_est.bpm >= 55.0 && base_est.bpm <= 80.0;
                    let trap_high = base_est.bpm >= 170.0 && base_est.bpm <= 200.0;

                    // Additional ambiguity detection: if the single-resolution candidate list already
                    // contains strong tempo-family alternatives (2× or 1/2×), escalate to multi-res.
                    //
                    // This catches cases like GT~184 predicted ~92 where base BPM is not in our
                    // original “trap” window but is a classic half-time error.
                    fn cand_support(
                        cands: &[crate::features::period::tempogram::TempogramCandidateDebug],
                        bpm: f32,
                        tol: f32,
                    ) -> f32 {
                        let mut best = 0.0f32;
                        for c in cands {
                            if (c.bpm - bpm).abs() <= tol {
                                best = best.max(c.score);
                            }
                        }
                        best
                    }

                    let tol = 2.0f32.max(config.bpm_resolution);
                    let s_base = cand_support(&base_cands, base_est.bpm, tol);
                    let s_2x = cand_support(&base_cands, base_est.bpm * 2.0, tol);
                    let s_half = cand_support(&base_cands, base_est.bpm * 0.5, tol);
                    let family_competes = (s_2x > 0.0 && s_2x >= s_base * 0.90)
                        || (s_half > 0.0 && s_half >= s_base * 0.90);

                    // IMPORTANT: Our tempogram "confidence" is currently conservative and can be low even
                    // for correct tempos. If we use a generic confidence threshold, we end up escalating
                    // on nearly every track (catastrophic for performance, especially with HPSS).
                    //
                    // For now, only escalate in the known tempo-family trap zones. We'll widen this later
                    // once we have a better uncertainty measure.
                    // Escape hatch: if confidence/agreement is poor and a 2× fold would land in the
                    // high trap zone (or a 1/2× fold would land in the low trap zone), escalate even
                    // if the candidate list didn’t surface it strongly (prevents missing half-time errors).
                    // Only use the "fold_into_trap" escape hatch for the missed half-time case:
                    // base ~90, true ~180. Do NOT trigger on base ~120 (since 120/2=60 is common and
                    // would cause unnecessary multi-res runs / regressions).
                    let fold_into_trap = base_est.bpm * 2.0 >= 170.0 && base_est.bpm * 2.0 <= 200.0;
                    let weak_base = base_est.method_agreement == 0 || base_est.confidence < 0.06;

                    let ambiguous =
                        trap_low || trap_high || family_competes || (weak_base && fold_into_trap);
                    // Instrumentation: "triggered" means we *considered* escalation, not just "base looks ambiguous".
                    tempogram_multi_res_triggered = Some(ambiguous);

                    if let Some(track_id) = config.debug_track_id {
                        eprintln!("\n=== DEBUG base tempogram (track_id={}) ===", track_id);
                        if let Some(gt) = config.debug_gt_bpm {
                            eprintln!("GT bpm: {:.3}", gt);
                        }
                        eprintln!(
                            "base_est: bpm={:.2} conf={:.4} agree={} (trap_low={} trap_high={} ambiguous={})",
                            base_est.bpm,
                            base_est.confidence,
                            base_est.method_agreement,
                            trap_low,
                            trap_high,
                            ambiguous
                        );
                        eprintln!(
                            "ambiguity signals: family_competes={} (s_base={:.4} s_2x={:.4} s_half={:.4}) weak_base={} fold_into_trap={}",
                            family_competes,
                            s_base,
                            s_2x,
                            s_half,
                            weak_base,
                            fold_into_trap
                        );
                        if !ambiguous {
                            eprintln!("NOTE: multi-res not run (outside trap zones).");
                        }
                    }

                    let mut chosen_est = base_est.clone();
                    let mut chosen_cands = base_cands;
                    let mut used_mr = false;

                    if ambiguous {
                        match multi_resolution_tempogram_from_samples(
                            trimmed_samples,
                            sample_rate,
                            config.frame_size,
                            config.min_bpm,
                            config.max_bpm,
                            config.bpm_resolution,
                            config.tempogram_multi_res_top_k,
                            config.tempogram_multi_res_w512,
                            config.tempogram_multi_res_w256,
                            config.tempogram_multi_res_w1024,
                            config.tempogram_multi_res_structural_discount,
                            config.tempogram_multi_res_double_time_512_factor,
                            config.tempogram_multi_res_margin_threshold,
                            config.tempogram_multi_res_use_human_prior,
                            Some(band_cfg.clone()),
                        ) {
                            Ok((mr_est, mr_cands_512)) => {
                                let mr_est_log = mr_est.clone();
                                // Choose multi-res only if it provides stronger evidence or
                                // a safer tempo-family choice in the trap regions.
                                let rel = if base_est.bpm > 1e-6 {
                                    (mr_est.bpm / base_est.bpm).max(base_est.bpm / mr_est.bpm)
                                } else {
                                    1.0
                                };
                                let family_related = (rel - 2.0).abs() < 0.05
                                    || (rel - 1.5).abs() < 0.05
                                    || (rel - (4.0 / 3.0)).abs() < 0.05;

                                // Hard safety rule: do not “promote” a sane in-range tempo into an extreme
                                // high tempo (e.g., 120 -> 240). Multi-res should primarily resolve
                                // octave *folding* errors, not create them.
                                let forbid_promote_high =
                                    base_est.bpm <= 180.0 && mr_est.bpm > 180.0;

                                let mr_better = !forbid_promote_high
                                    && (mr_est.confidence >= (base_est.confidence + 0.05)
                                        || (mr_est.method_agreement > base_est.method_agreement
                                            && mr_est.confidence >= base_est.confidence * 0.90)
                                        || ((trap_low || trap_high)
                                            && family_related
                                            && mr_est.confidence >= base_est.confidence * 0.88
                                            // Additional safety: only accept family moves that land in a
                                            // typical music/DJ tempo band unless base was already extreme.
                                            && ((mr_est.bpm >= 70.0 && mr_est.bpm <= 180.0) || base_est.bpm > 180.0)));

                                if mr_better {
                                    chosen_est = mr_est;
                                    chosen_cands = mr_cands_512;
                                    used_mr = true;
                                }

                                if let Some(track_id) = config.debug_track_id {
                                    eprintln!(
                                        "\n=== DEBUG multi-res decision (track_id={}) ===",
                                        track_id
                                    );
                                    if let Some(gt) = config.debug_gt_bpm {
                                        eprintln!("GT bpm: {:.3}", gt);
                                    }
                                    eprintln!(
                                        "base_est: bpm={:.2} conf={:.4} agree={}",
                                        base_est.bpm,
                                        base_est.confidence,
                                        base_est.method_agreement
                                    );
                                    eprintln!(
                                        "mr_est:   bpm={:.2} conf={:.4} agree={}",
                                        mr_est_log.bpm,
                                        mr_est_log.confidence,
                                        mr_est_log.method_agreement
                                    );
                                    eprintln!("ambiguous(trap_low||trap_high)={}", ambiguous);
                                    eprintln!(
                                        "rel={:.3} family_related={} forbid_promote_high={}",
                                        rel, family_related, forbid_promote_high
                                    );
                                    eprintln!("mr_better={} used_mr={}", mr_better, used_mr);
                                }
                            }
                            Err(e) => {
                                log::debug!("Multi-resolution escalation skipped (failed): {}", e);
                            }
                        }
                    }
                    tempogram_multi_res_used = Some(used_mr);

                    // Percussive-only fallback (HPSS) for ambiguous cases (generation improvement).
                    //
                    // Important: HPSS is expensive. We only run it when we are in the classic
                    // low-tempo ambiguity zone where sustained harmonic content commonly causes
                    // half/double-time traps.
                    let percussive_needed = ambiguous && trap_low;
                    tempogram_percussive_triggered = Some(percussive_needed);

                    if config.enable_tempogram_percussive_fallback && percussive_needed {
                        use crate::features::onset::hpss::hpss_decompose;

                        // Decompose the already computed spectrogram at the base hop_size.
                        match hpss_decompose(magnitude_spec_frames, config.hpss_margin) {
                            Ok((_h, p)) => {
                                // Re-run tempogram on percussive component.
                                let p_call = if use_aux_variants {
                                    estimate_bpm_tempogram_with_candidates_band_fusion(
                                        &p,
                                        sample_rate,
                                        config.hop_size as u32,
                                        config.min_bpm,
                                        config.max_bpm,
                                        config.bpm_resolution,
                                        base_top_n,
                                        band_cfg.clone(),
                                    )
                                } else {
                                    estimate_bpm_tempogram_with_candidates(
                                        &p,
                                        sample_rate,
                                        config.hop_size as u32,
                                        config.min_bpm,
                                        config.max_bpm,
                                        config.bpm_resolution,
                                        base_top_n,
                                    )
                                };

                                match p_call {
                                    Ok((p_est, p_cands)) => {
                                        // Accept percussive estimate only when it is a tempo-family move
                                        // and does not promote sane tempos into extremes.
                                        let rel = if chosen_est.bpm > 1e-6 {
                                            (p_est.bpm / chosen_est.bpm)
                                                .max(chosen_est.bpm / p_est.bpm)
                                        } else {
                                            1.0
                                        };
                                        let family_related = (rel - 2.0).abs() < 0.05
                                            || (rel - 1.5).abs() < 0.05
                                            || (rel - (4.0 / 3.0)).abs() < 0.05
                                            || (rel - (3.0 / 2.0)).abs() < 0.05
                                            || (rel - (2.0 / 3.0)).abs() < 0.05
                                            || (rel - (3.0 / 4.0)).abs() < 0.05;

                                        let forbid_promote_high =
                                            chosen_est.bpm <= 180.0 && p_est.bpm > 180.0;

                                        // Slightly more permissive acceptance in the low-tempo trap region:
                                        // if percussive yields a coherent 2× tempo in a common range, take it
                                        // even if confidence is only marginally better.
                                        let base_low_trap = trap_low || base_est.bpm < 95.0;
                                        let percussive_in_common =
                                            p_est.bpm >= 70.0 && p_est.bpm <= 180.0;

                                        let p_better = !forbid_promote_high
                                            && family_related
                                            && percussive_in_common
                                            && (p_est.confidence >= chosen_est.confidence + 0.04
                                                || (base_low_trap
                                                    && p_est.confidence
                                                        >= chosen_est.confidence * 0.85)
                                                || (p_est.method_agreement
                                                    > chosen_est.method_agreement
                                                    && p_est.confidence
                                                        >= chosen_est.confidence * 0.92));

                                        if p_better {
                                            chosen_est = p_est;
                                            chosen_cands = p_cands;
                                            tempogram_percussive_used = Some(true);
                                        } else {
                                            tempogram_percussive_used = Some(false);
                                        }
                                    }
                                    Err(e) => {
                                        log::debug!("Percussive tempogram fallback failed: {}", e);
                                        tempogram_percussive_used = Some(false);
                                    }
                                }
                            }
                            Err(e) => {
                                log::debug!(
                                    "HPSS decomposition for percussive tempogram failed: {}",
                                    e
                                );
                                tempogram_percussive_used = Some(false);
                            }
                        }
                    } else if config.enable_tempogram_percussive_fallback {
                        tempogram_percussive_used = Some(false);
                    }

                    if config.emit_tempogram_candidates {
                        tempogram_candidates = Some(
                            chosen_cands
                                .into_iter()
                                .map(|c| TempoCandidateDebug {
                                    bpm: c.bpm,
                                    score: c.score,
                                    fft_norm: c.fft_norm,
                                    autocorr_norm: c.autocorr_norm,
                                    selected: c.selected,
                                })
                                .collect(),
                        );
                    }

                    log::debug!(
                        "Tempogram BPM estimate: {:.2} (confidence: {:.3}, method_agreement: {}, multi_res={})",
                        chosen_est.bpm,
                        chosen_est.confidence,
                        chosen_est.method_agreement,
                        ambiguous
                    );

                    Some(chosen_est)
                }
                Err(e) => {
                    log::warn!("Tempogram BPM detection failed: {}", e);
                    None
                }
            }
        } else if config.emit_tempogram_candidates {
            let call = if use_aux_variants {
                estimate_bpm_tempogram_with_candidates_band_fusion(
                    magnitude_spec_frames,
                    sample_rate,
                    config.hop_size as u32,
                    config.min_bpm,
                    config.max_bpm,
                    config.bpm_resolution,
                    config.tempogram_candidates_top_n,
                    band_cfg.clone(),
                )
            } else {
                estimate_bpm_tempogram_with_candidates(
                    magnitude_spec_frames,
                    sample_rate,
                    config.hop_size as u32,
                    config.min_bpm,
                    config.max_bpm,
                    config.bpm_resolution,
                    config.tempogram_candidates_top_n,
                )
            };

            match call {
                Ok((estimate, cands)) => {
                    tempogram_candidates = Some(
                        cands
                            .into_iter()
                            .map(|c| TempoCandidateDebug {
                                bpm: c.bpm,
                                score: c.score,
                                fft_norm: c.fft_norm,
                                autocorr_norm: c.autocorr_norm,
                                selected: c.selected,
                            })
                            .collect(),
                    );
                    log::debug!(
                        "Tempogram BPM estimate: {:.2} (confidence: {:.3}, method_agreement: {}, candidates_emitted={})",
                        estimate.bpm,
                        estimate.confidence,
                        estimate.method_agreement,
                        tempogram_candidates.as_ref().map(|v| v.len()).unwrap_or(0)
                    );
                    Some(estimate)
                }
                Err(e) => {
                    log::warn!("Tempogram BPM detection failed: {}", e);
                    None
                }
            }
        } else {
            let call = if use_aux_variants {
                estimate_bpm_tempogram_band_fusion(
                    magnitude_spec_frames,
                    sample_rate,
                    config.hop_size as u32,
                    config.min_bpm,
                    config.max_bpm,
                    config.bpm_resolution,
                    band_cfg.clone(),
                )
            } else {
                estimate_bpm_tempogram(
                    magnitude_spec_frames,
                    sample_rate,
                    config.hop_size as u32,
                    config.min_bpm,
                    config.max_bpm,
                    config.bpm_resolution,
                )
            };

            match call {
                Ok(estimate) => {
                    log::debug!(
                        "Tempogram BPM estimate: {:.2} (confidence: {:.3}, method_agreement: {})",
                        estimate.bpm,
                        estimate.confidence,
                        estimate.method_agreement
                    );
                    Some(estimate)
                }
                Err(e) => {
                    log::warn!("Tempogram BPM detection failed: {}", e);
                    None
                }
            }
        }
    } else {
        if config.force_legacy_bpm {
            log::debug!("Forcing legacy BPM estimation (force_legacy_bpm=true)");
        } else if magnitude_spec_frames.is_empty() {
            log::warn!("Could not compute STFT for tempogram");
        }
        None
    };

    let (bpm, bpm_confidence) = if config.force_legacy_bpm {
        legacy_estimate
            .as_ref()
            .map(|e| (e.bpm, e.confidence))
            .unwrap_or((0.0, 0.0))
    } else if config.enable_bpm_fusion {
        // Fusion (safe validator mode):
        // - **Never** override the tempogram BPM (so fusion cannot regress BPM accuracy).
        // - Use legacy only to adjust *confidence* and emit diagnostics.
        let (t_bpm, t_conf, t_agree) = tempogram_estimate
            .as_ref()
            .map(|e| (e.bpm, e.confidence, e.method_agreement))
            .unwrap_or((0.0, 0.0, 0));
        let (l_bpm, l_conf_raw) = legacy_estimate
            .as_ref()
            .map(|e| (e.bpm, e.confidence))
            .unwrap_or((0.0, 0.0));
        let l_conf = l_conf_raw.clamp(0.0, 1.0);

        // If tempogram is unavailable, fall back to legacy (guardrailed).
        if t_bpm <= 0.0 {
            legacy_estimate
                .as_ref()
                .map(|e| (e.bpm, e.confidence))
                .unwrap_or((0.0, 0.0))
        } else {
            let tol = 2.0f32;
            let mut conf = t_conf.clamp(0.0, 1.0);

            // Agreement / validation scoring between legacy and tempogram BPMs.
            let agreement = if l_bpm > 0.0 {
                // Allow common metrical ambiguity relations without forcing an override.
                let diffs = [
                    (l_bpm - t_bpm).abs(),
                    (l_bpm - (t_bpm * 0.5)).abs(),
                    (l_bpm - (t_bpm * 2.0)).abs(),
                    (l_bpm - (t_bpm * (2.0 / 3.0))).abs(),
                    (l_bpm - (t_bpm * (3.0 / 2.0))).abs(),
                ];
                diffs.into_iter().any(|d| d <= tol)
            } else {
                false
            };

            if agreement {
                // Modest boost when legacy is consistent (even if it’s at a different metrical level).
                let boost = 0.12 * l_conf;
                conf = (conf + boost).clamp(0.0, 1.0);
                log::debug!(
                    "BPM fusion (validator): tempogram {:.2} kept; legacy {:.2} validates (agree≈true); conf {:.3}->{:.3}; temp_agree={}",
                    t_bpm,
                    l_bpm,
                    t_conf,
                    conf,
                    t_agree
                );
            } else if l_bpm > 0.0 {
                // If legacy strongly disagrees, slightly down-weight confidence.
                // This helps downstream beat-tracking avoid over-trusting borderline tempos,
                // while preserving the tempogram BPM choice.
                conf = (conf * 0.90).clamp(0.0, 1.0);
                log::debug!(
                    "BPM fusion (validator): tempogram {:.2} kept; legacy {:.2} disagrees; conf {:.3}->{:.3}; temp_agree={}",
                    t_bpm,
                    l_bpm,
                    t_conf,
                    conf,
                    t_agree
                );
            } else {
                log::debug!(
                    "BPM fusion (validator): tempogram {:.2} kept; no legacy estimate available; temp_agree={}",
                    t_bpm,
                    t_agree
                );
            }

            (t_bpm, conf)
        }
    } else {
        // Default behavior: tempogram first; legacy fallback only if tempogram fails.
        tempogram_estimate
            .as_ref()
            .map(|e| (e.bpm, e.confidence))
            .or_else(|| legacy_estimate.as_ref().map(|e| (e.bpm, e.confidence)))
            .unwrap_or((0.0, 0.0))
    };

    // v1.1: fine BPM refinement. The estimators above choose the tempo family but are only
    // precise to about one novelty frame (several BPM near 128–175). Refine within ±3 %
    // by period folding; the tempo family is never changed here.
    let bpm = if bpm > 0.0 && magnitude_spec_frames.len() > 2 {
        use crate::features::period::novelty::spectral_flux_novelty;
        use crate::features::period::refine::refine_bpm_within;
        let frame_rate = sample_rate as f32 / config.hop_size as f32;
        match spectral_flux_novelty(magnitude_spec_frames)
            .ok()
            .and_then(|nov| {
                refine_bpm_within(&nov, frame_rate, bpm, 0.03, config.min_bpm, config.max_bpm)
            }) {
            Some(r) => {
                log::debug!(
                    "BPM refinement: {:.3} -> {:.3} (fold score {:.4} -> {:.4})",
                    bpm,
                    r.bpm,
                    r.coarse_score,
                    r.score
                );
                r.bpm
            }
            None => bpm,
        }
    } else {
        bpm
    };

    Ok(TempoStage {
        bpm,
        // Documented as 0.0–1.0; the legacy estimator's boosts used to leak values above 1
        // (1.3.0 review finding 2).
        bpm_confidence: if bpm > 0.0 {
            bpm_confidence.clamp(0.0, 1.0)
        } else {
            0.0
        },
        diagnostics: TempoDiagnostics {
            candidates: tempogram_candidates,
            multi_res_triggered: tempogram_multi_res_triggered,
            multi_res_used: tempogram_multi_res_used,
            percussive_triggered: tempogram_percussive_triggered,
            percussive_used: tempogram_percussive_used,
        },
    })
}

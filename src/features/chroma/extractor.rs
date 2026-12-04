//! Chroma vector extraction
//!
//! Converts FFT magnitude spectrogram to 12-element chroma vectors.
//!
//! Algorithm:
//! 1. Compute STFT (Short-Time Fourier Transform)
//! 2. Convert frequency bins → semitone classes: `semitone = 12 * log2(freq / 440.0) + 57.0`
//! 3. Sum magnitude across octaves for each semitone class
//! 4. Normalize to L2 unit norm
//!
//! # Reference
//!
//! Müller, M., & Ewert, S. (2010). Chroma Toolbox: MATLAB Implementations for Extracting
//! Variants of Chroma-Based Audio Features. *Proceedings of the International Society for
//! Music Information Retrieval Conference*.
//!
//! # Example
//!
//! ```no_run
//! # #[cfg(feature = "unstable")] {
//! use stratum_dsp::features::chroma::extractor::extract_chroma;
//!
//! let samples = vec![0.0f32; 44100 * 5]; // 5 seconds of audio
//! let chroma_vectors = extract_chroma(&samples, 44100, 2048, 512)?;
//! // chroma_vectors is Vec<Vec<f32>> where each inner Vec is a 12-element chroma vector
//! # }
//! # Ok::<(), stratum_dsp::AnalysisError>(())
//! ```

use crate::error::AnalysisError;
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

/// Numerical stability epsilon
const EPSILON: f32 = 1e-10;

/// Reference frequency for semitone calculation (A4)
const A4_FREQ: f32 = 440.0;

/// Semitone offset to map A4 to semitone 57 (middle of piano range)
const SEMITONE_OFFSET: f32 = 57.0;

/// Default band-pass limits for chroma extraction.
///
/// Rationale: Very low frequencies are dominated by bass/kick energy (often weakly pitched),
/// and very high frequencies are dominated by broadband/percussive content. Band-limiting
/// typically improves tonal features like chroma/HPCP in real-world mixes.
const DEFAULT_CHROMA_FMIN_HZ: f32 = 100.0;
const DEFAULT_CHROMA_FMAX_HZ: f32 = 5000.0;

/// Band for HPCP peak picking: 25-3500 Hz, as in Faraldo et al. (ECIR 2016). Unlike the plain
/// chroma band above, it keeps the bass line, which in electronic dance music usually states the
/// tonic. Chosen on the GiantSteps MTG Key development set (see `benchmarks/giantsteps/`).
const HPCP_FMIN_HZ: f32 = 25.0;
const HPCP_FMAX_HZ: f32 = 3500.0;

/// How many leading bins of a magnitude frame `frame_to_hpcp` reads: every bin up to the last
/// one at or below the HPCP band's top, plus the next one (the peak test reads `bin + 1`).
pub(crate) fn hpcp_bins_read(sample_rate: u32, fft_size: usize) -> usize {
    let all = fft_size / 2 + 1;
    let res = sample_rate as f32 / fft_size as f32;
    if !(res > 0.0 && res.is_finite()) {
        return all;
    }
    let fmax = HPCP_FMAX_HZ.min(sample_rate as f32 / 2.0);
    let mut last = 0usize; // last bin with freq <= fmax (same test as frame_to_hpcp)
    while ((last + 1) as f32 * res) <= fmax {
        last += 1;
    }
    last + 2
}

/// How many leading bins `frame_to_chroma` reads: up to the bin it breaks on, inclusive.
pub(crate) fn chroma_bins_read(sample_rate: u32, fft_size: usize) -> usize {
    let all = fft_size / 2 + 1;
    let res = sample_rate as f32 / fft_size as f32;
    if !(res > 0.0 && res.is_finite()) {
        return all;
    }
    let nyq = sample_rate as f32 / 2.0;
    let top = DEFAULT_CHROMA_FMAX_HZ.min(nyq);
    let mut n = 0usize; // bins 0..n are read before the break
    loop {
        let f = n as f32 * res;
        if f > top || f >= nyq {
            break;
        }
        n += 1;
    }
    n + 1
}

/// Extract chroma vectors from audio samples
///
/// Computes STFT, maps frequencies to semitone classes, and sums across octaves
/// to produce 12-element chroma vectors (one per frame).
///
/// # Arguments
///
/// * `samples` - Audio samples (mono, normalized to [-1.0, 1.0])
/// * `sample_rate` - Sample rate in Hz (typically 44100 or 48000)
/// * `frame_size` - FFT frame size (default: 2048)
/// * `hop_size` - Hop size between frames (default: 512)
///
/// # Returns
///
/// Vector of 12-element chroma vectors (one per frame)
/// Each chroma vector represents the pitch-class distribution for that frame
///
/// # Errors
///
/// Returns `AnalysisError` if:
/// - Samples are empty
/// - Invalid parameters (frame_size or hop_size == 0)
/// - STFT computation fails
///
/// # Example
///
/// ```no_run
/// # #[cfg(feature = "unstable")] {
/// use stratum_dsp::features::chroma::extractor::extract_chroma;
///
/// let samples = vec![0.0f32; 44100 * 5]; // 5 seconds
/// let chroma_vectors = extract_chroma(&samples, 44100, 2048, 512)?;
///
/// // Each vector has 12 elements (one per semitone class: C, C#, D, ..., B)
/// assert_eq!(chroma_vectors[0].len(), 12);
/// # }
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
pub fn extract_chroma(
    samples: &[f32],
    sample_rate: u32,
    frame_size: usize,
    hop_size: usize,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    extract_chroma_with_options(samples, sample_rate, frame_size, hop_size, true, 0.5)
}

/// Extract chroma vectors with configurable options
///
/// Same as `extract_chroma` but allows configuration of soft mapping.
pub fn extract_chroma_with_options(
    samples: &[f32],
    sample_rate: u32,
    frame_size: usize,
    hop_size: usize,
    soft_mapping: bool,
    soft_mapping_sigma: f32,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    log::debug!(
        "Extracting chroma: {} samples at {} Hz, frame_size={}, hop_size={}, soft_mapping={}",
        samples.len(),
        sample_rate,
        frame_size,
        hop_size,
        soft_mapping
    );

    if samples.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "Empty audio samples".to_string(),
        ));
    }

    if frame_size == 0 {
        return Err(AnalysisError::InvalidInput(
            "Frame size must be > 0".to_string(),
        ));
    }

    if hop_size == 0 {
        return Err(AnalysisError::InvalidInput(
            "Hop size must be > 0".to_string(),
        ));
    }

    if sample_rate == 0 {
        return Err(AnalysisError::InvalidInput(
            "Sample rate must be > 0".to_string(),
        ));
    }

    // Step 1: Compute STFT
    let stft_magnitudes = compute_stft(samples, frame_size, hop_size)?;

    if stft_magnitudes.is_empty() {
        return Ok(vec![]);
    }

    // Step 2: Convert each frame to chroma vector
    let mut chroma_vectors = Vec::with_capacity(stft_magnitudes.len());

    for frame in &stft_magnitudes {
        let chroma = frame_to_chroma(
            frame,
            sample_rate,
            frame_size,
            soft_mapping,
            soft_mapping_sigma,
        )?;
        chroma_vectors.push(chroma);
    }

    log::debug!("Extracted {} chroma vectors", chroma_vectors.len());

    Ok(chroma_vectors)
}

/// Compute STFT (Short-Time Fourier Transform)
///
/// Computes magnitude spectrogram using windowed FFT.
///
/// # Arguments
///
/// * `samples` - Audio samples
/// * `frame_size` - FFT frame size (window size)
/// * `hop_size` - Hop size between frames
///
/// # Returns
///
/// Vector of magnitude spectra (one per frame)
/// Each inner vector has `frame_size / 2 + 1` frequency bins
pub fn compute_stft(
    samples: &[f32],
    frame_size: usize,
    hop_size: usize,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    compute_stft_bins(samples, frame_size, hop_size, frame_size / 2 + 1)
}

/// [`compute_stft`], keeping only the first `n_bins` magnitudes of each frame (at most
/// `frame_size / 2 + 1`). The kept values are identical to `compute_stft`'s.
pub fn compute_stft_bins(
    samples: &[f32],
    frame_size: usize,
    hop_size: usize,
    n_bins: usize,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    let n_samples = samples.len();
    // 1.3.0 review finding 8: hop 0 divided by zero, and frame size 1 gave a 0/0 Hann window.
    if frame_size < 2 || hop_size == 0 {
        return Err(AnalysisError::InvalidInput(format!(
            "STFT needs frame_size >= 2 and hop_size >= 1, got {frame_size} and {hop_size}"
        )));
    }
    if n_samples < frame_size {
        return Ok(vec![]);
    }
    let n_frames = (n_samples - frame_size) / hop_size + 1;
    let n_bins = n_bins.min(frame_size / 2 + 1);

    let window: Vec<f32> = (0..frame_size)
        .map(|i| {
            let x = 2.0 * std::f32::consts::PI * i as f32 / (frame_size - 1) as f32;
            0.5 * (1.0 - x.cos())
        })
        .collect();

    let mut planner = FftPlanner::new();
    let fft = planner.plan_fft_forward(frame_size);
    let mut buf = vec![Complex::new(0.0f32, 0.0); frame_size];
    let mut scratch = vec![Complex::new(0.0f32, 0.0); fft.get_inplace_scratch_len()];

    let mut magnitudes = Vec::with_capacity(n_frames);
    for frame_idx in 0..n_frames {
        let start = frame_idx * hop_size;
        let frame = &samples[start..start + frame_size];
        for ((b, &s), &w) in buf.iter_mut().zip(frame).zip(&window) {
            *b = Complex::new(s * w, 0.0);
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        magnitudes.push(
            buf[..n_bins]
                .iter()
                .map(|x| (x.re * x.re + x.im * x.im).sqrt())
                .collect(),
        );
    }
    Ok(magnitudes)
}

/// Convert a single FFT magnitude frame to chroma vector
///
/// Maps frequency bins to semitone classes and sums across octaves.
///
/// # Arguments
///
/// * `magnitude_frame` - FFT magnitude spectrum for one frame
/// * `sample_rate` - Sample rate in Hz
/// * `fft_size` - FFT size (same as frame_size)
/// * `soft_mapping` - Enable soft mapping (spread to neighboring semitones)
/// * `soft_mapping_sigma` - Standard deviation for soft mapping (in semitones)
///
/// # Returns
///
/// 12-element chroma vector (one per semitone class)
fn frame_to_chroma(
    magnitude_frame: &[f32],
    sample_rate: u32,
    fft_size: usize,
    soft_mapping: bool,
    soft_mapping_sigma: f32,
) -> Result<Vec<f32>, AnalysisError> {
    // Initialize chroma vector (12 semitone classes)
    let mut chroma = vec![0.0f32; 12];

    // Frequency resolution: sample_rate / fft_size
    let freq_resolution = sample_rate as f32 / fft_size as f32;

    // Process each frequency bin
    for (bin_idx, &magnitude) in magnitude_frame.iter().enumerate() {
        // Convert bin index to frequency
        let freq = bin_idx as f32 * freq_resolution;

        // Band-limit for tonal/chroma extraction.
        if freq < DEFAULT_CHROMA_FMIN_HZ {
            continue;
        }
        if freq > DEFAULT_CHROMA_FMAX_HZ.min(sample_rate as f32 / 2.0) {
            break;
        }

        // Skip Nyquist and above
        if freq >= sample_rate as f32 / 2.0 {
            break;
        }

        // Convert frequency to semitone.
        // Formula: semitone = 12 * log2(freq / 440.0) + 57.0
        let semitone = 12.0 * (freq / A4_FREQ).log2() + SEMITONE_OFFSET;

        // Light magnitude compression to reduce dominance of broadband energy.
        // (Key/chroma benefits from compressing dynamic range in real-world mixes.)
        //
        // Note: We intentionally do **not** apply additional frequency-dependent weighting here.
        // In early real-world tests on DJ tracks, even mild inverse-frequency weighting increased
        // low-frequency bias and reduced key accuracy.
        let magnitude = magnitude.max(0.0).powf(0.6);
        let contrib = magnitude;

        if soft_mapping {
            // Soft mapping: spread magnitude to neighboring semitone classes using a Gaussian kernel
            // in **circular** pitch-class space.
            //
            // NOTE: We must treat distance on the 12-tone circle (wrap-around between 11 and 0).
            // A linear distance would incorrectly zero out energy near the boundary (e.g., B↔C),
            // biasing chroma statistics and downstream key detection.
            let semitone_pc = semitone.rem_euclid(12.0); // [0, 12)
            let primary_pc = semitone_pc.round().rem_euclid(12.0); // [0, 12)
            let primary_class = primary_pc as i32;

            // Compute weights for the nearest pitch class and its immediate neighbors.
            for offset in -1..=1 {
                let target_class = (primary_class + offset).rem_euclid(12);
                let target_pc = target_class as f32; // [0, 11]
                let mut distance = (semitone_pc - target_pc).abs();
                distance = distance.min(12.0 - distance); // circular distance

                // Gaussian weight in semitone units.
                let sigma = soft_mapping_sigma.max(1e-6);
                let weight = (-distance * distance / (2.0 * sigma * sigma)).exp();

                chroma[target_class as usize] += contrib * weight;
            }
        } else {
            // Hard assignment: assign to nearest semitone class
            let semitone_class = (semitone.round() as i32) % 12;
            // Handle negative modulo
            let semitone_class = if semitone_class < 0 {
                semitone_class + 12
            } else {
                semitone_class
            } as usize;

            // Sum magnitude across octaves for this semitone class
            chroma[semitone_class] += contrib;
        }
    }

    // L2 normalize chroma vector
    let norm: f32 = chroma.iter().map(|&x| x * x).sum::<f32>().sqrt();

    if norm > EPSILON {
        for x in &mut chroma {
            *x /= norm;
        }
    }

    Ok(chroma)
}

/// Convert a single FFT magnitude frame to an HPCP-style pitch-class profile (12 bins).
///
/// Compared to raw chroma accumulation, this method:
/// - Uses simple spectral peak picking (local maxima) to reduce broadband/percussive influence.
/// - Spreads each peak across a few harmonics to stabilize tonal cues.
///
/// This is a lightweight approximation intended for real-world mixes (DJ tracks), while still using
/// the existing STFT front-end (no CQT required).
#[allow(clippy::too_many_arguments)]
fn frame_to_hpcp(
    magnitude_frame: &[f32],
    sample_rate: u32,
    fft_size: usize,
    soft_mapping_sigma: f32,
    peaks_per_frame: usize,
    num_harmonics: usize,
    harmonic_decay: f32,
    mag_power: f32,
) -> Result<Vec<f32>, AnalysisError> {
    let mut pc = vec![0.0f32; 12];
    if magnitude_frame.is_empty() || sample_rate == 0 || fft_size == 0 {
        return Ok(pc);
    }

    let freq_resolution = sample_rate as f32 / fft_size as f32;
    let fmin = HPCP_FMIN_HZ.max(20.0);
    let fmax = HPCP_FMAX_HZ.min(sample_rate as f32 / 2.0);
    if fmax <= fmin {
        return Ok(pc);
    }

    // 1) Collect local maxima as peak candidates (in-band).
    let mut peaks: Vec<(usize, f32)> = Vec::new();
    for bin in 1..magnitude_frame.len().saturating_sub(1) {
        let freq = bin as f32 * freq_resolution;
        if freq < fmin {
            continue;
        }
        if freq > fmax {
            break;
        }
        let m = magnitude_frame[bin];
        let m_prev = magnitude_frame[bin - 1];
        let m_next = magnitude_frame[bin + 1];
        if m <= m_prev || m < m_next {
            continue;
        }
        peaks.push((bin, m));
    }

    if peaks.is_empty() {
        return Ok(pc);
    }

    // Keep top-K peaks by magnitude.
    let k = peaks_per_frame.clamp(1, peaks.len());
    peaks.select_nth_unstable_by(k - 1, |a, b| {
        b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)
    });
    peaks.truncate(k);

    let sigma = soft_mapping_sigma.max(1e-6);
    let hmax = num_harmonics.max(1);
    let decay = harmonic_decay.clamp(0.0, 1.0);
    let p = mag_power.clamp(0.05, 1.0);

    // 2) Add each peak's contribution to the fundamentals it could be a harmonic of.
    //
    // A peak at `f0` may be partial `h` of a note at `f0 / h`, so it is credited there with a
    // weight that decays with `h` (HPCP, Gómez 2006). Crediting `f0 * h` instead would add every
    // note's 3rd harmonic, a fifth above, and bias key detection towards the dominant.
    for (bin, _score) in peaks {
        let f0 = bin as f32 * freq_resolution;
        if f0 <= 0.0 {
            continue;
        }
        let w0 = magnitude_frame[bin].max(0.0).powf(p);
        if w0 <= 0.0 {
            continue;
        }

        for h in 1..=hmax {
            // Only the peak has to be in band. Its candidate fundamental may lie below `fmin`:
            // chroma folds octaves, so only its pitch class matters.
            let fh = f0 / (h as f32);

            let semitone = 12.0 * (fh / A4_FREQ).log2() + SEMITONE_OFFSET;
            let semitone_pc = semitone.rem_euclid(12.0);
            let primary_pc = semitone_pc.round().rem_euclid(12.0);
            let primary_class = primary_pc as i32;

            let hw = (decay.powi((h as i32) - 1)) / (h as f32);
            let contrib = w0 * hw;

            for offset in -1..=1 {
                let target_class = (primary_class + offset).rem_euclid(12);
                let target_pc = target_class as f32;
                let mut distance = (semitone_pc - target_pc).abs();
                distance = distance.min(12.0 - distance);
                let weight = (-distance * distance / (2.0 * sigma * sigma)).exp();
                pc[target_class as usize] += contrib * weight;
            }
        }
    }

    // Normalize to unit norm.
    let norm: f32 = pc.iter().map(|&x| x * x).sum::<f32>().sqrt();
    if norm > EPSILON {
        for x in pc.iter_mut() {
            *x /= norm;
        }
    }
    Ok(pc)
}

/// Extract chroma vectors and per-frame energy (sum of squared magnitudes) from a spectrogram.
pub fn extract_chroma_from_spectrogram_with_options_and_energy(
    magnitude_spec_frames: &[Vec<f32>],
    sample_rate: u32,
    fft_size: usize,
    soft_mapping: bool,
    soft_mapping_sigma: f32,
) -> Result<(Vec<Vec<f32>>, Vec<f32>), AnalysisError> {
    if magnitude_spec_frames.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    let n_bins = magnitude_spec_frames[0].len();
    if n_bins == 0 {
        return Err(AnalysisError::InvalidInput(
            "Empty spectrogram frames".to_string(),
        ));
    }
    for (i, f) in magnitude_spec_frames.iter().enumerate() {
        if f.len() != n_bins {
            return Err(AnalysisError::InvalidInput(format!(
                "Inconsistent spectrogram frame lengths: frame 0 has {} bins, frame {} has {} bins",
                n_bins,
                i,
                f.len()
            )));
        }
    }

    let mut chroma_vectors = Vec::with_capacity(magnitude_spec_frames.len());
    let mut energies = Vec::with_capacity(magnitude_spec_frames.len());
    for frame in magnitude_spec_frames {
        let e: f32 = frame.iter().map(|&x| x * x).sum();
        energies.push(e);
        chroma_vectors.push(frame_to_chroma(
            frame,
            sample_rate,
            fft_size,
            soft_mapping,
            soft_mapping_sigma,
        )?);
    }
    Ok((chroma_vectors, energies))
}

/// Extract HPCP-style pitch-class profiles and per-frame energy from a spectrogram.
///
/// This is a key-only feature option (more robust on real-world mixes than raw chroma).
#[allow(clippy::too_many_arguments)]
pub fn extract_hpcp_from_spectrogram_with_options_and_energy(
    magnitude_spec_frames: &[Vec<f32>],
    sample_rate: u32,
    fft_size: usize,
    soft_mapping_sigma: f32,
    peaks_per_frame: usize,
    num_harmonics: usize,
    harmonic_decay: f32,
    mag_power: f32,
) -> Result<(Vec<Vec<f32>>, Vec<f32>), AnalysisError> {
    if magnitude_spec_frames.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let n_bins = magnitude_spec_frames[0].len();
    if n_bins == 0 {
        return Err(AnalysisError::InvalidInput(
            "Empty spectrogram frames".to_string(),
        ));
    }
    for (i, f) in magnitude_spec_frames.iter().enumerate() {
        if f.len() != n_bins {
            return Err(AnalysisError::InvalidInput(format!(
                "Inconsistent spectrogram frame lengths: frame 0 has {} bins, frame {} has {} bins",
                n_bins,
                i,
                f.len()
            )));
        }
    }

    let mut pcs = Vec::with_capacity(magnitude_spec_frames.len());
    let mut energies = Vec::with_capacity(magnitude_spec_frames.len());
    for frame in magnitude_spec_frames {
        let e: f32 = frame.iter().map(|&x| x * x).sum();
        energies.push(e);
        pcs.push(frame_to_hpcp(
            frame,
            sample_rate,
            fft_size,
            soft_mapping_sigma,
            peaks_per_frame,
            num_harmonics,
            harmonic_decay,
            mag_power,
        )?);
    }
    Ok((pcs, energies))
}

/// Time-smooth a magnitude spectrogram (horizontal smoothing) to suppress percussive transients.
///
/// This is a lightweight percussive-suppression step (HPSS-inspired) used for key detection:
/// percussive components are short-lived in time, while harmonic components are sustained.
/// A moving-average across time attenuates transients and emphasizes sustained energy.
pub fn smooth_spectrogram_time(
    magnitude_spec_frames: &[Vec<f32>],
    margin: usize,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    if magnitude_spec_frames.is_empty() || margin == 0 {
        return Ok(magnitude_spec_frames.to_vec());
    }
    let n_frames = magnitude_spec_frames.len();
    let n_bins = magnitude_spec_frames[0].len();
    if n_bins == 0 {
        return Err(AnalysisError::InvalidInput(
            "Empty spectrogram frames".to_string(),
        ));
    }
    for (i, f) in magnitude_spec_frames.iter().enumerate() {
        if f.len() != n_bins {
            return Err(AnalysisError::InvalidInput(format!(
                "Inconsistent spectrogram frame lengths: frame 0 has {} bins, frame {} has {} bins",
                n_bins,
                i,
                f.len()
            )));
        }
    }

    // A margin past the frame count is the whole spectrogram for every frame (`start` 0, `end`
    // `n_frames`), exactly as with margin `n_frames`, so clamp it: no overflow below, and the
    // ring is sized by the frames, not by the margin.
    let margin = margin.min(n_frames);

    // Row by row, with the same prefix sums as a per-bin walk: `prefix[k + 1] = prefix[k] + x[k]`
    // and `out[t] = (prefix[end] - prefix[start]) / denom`. Prefix rows `start..=end` span at most
    // `2 * margin + 2` rows, and there are only `n_frames + 1` prefix rows, so a ring of the
    // smaller size holds everything a frame needs.
    let ring_len = margin
        .saturating_mul(2)
        .saturating_add(2)
        .min(n_frames.saturating_add(1));
    // ring[k % ring_len] = prefix row k (row 0 is all zeros)
    let mut ring: Vec<Vec<f32>> = vec![vec![0.0f32; n_bins]; ring_len];
    let mut built = 0usize; // prefix rows 0..=built are in the ring
    let mut out = Vec::with_capacity(n_frames);
    for t in 0..n_frames {
        let start = t.saturating_sub(margin);
        let end = (t + margin + 1).min(n_frames);
        while built < end {
            let (prev, next) = (built % ring_len, (built + 1) % ring_len);
            // Split borrow of two distinct ring rows.
            let (a, b) = if prev < next {
                let (lo, hi) = ring.split_at_mut(next);
                (&lo[prev], &mut hi[0])
            } else {
                let (lo, hi) = ring.split_at_mut(prev);
                (&hi[0], &mut lo[next])
            };
            let x = &magnitude_spec_frames[built];
            for ((dst, &p), &v) in b.iter_mut().zip(a.iter()).zip(x.iter()) {
                *dst = p + v;
            }
            built += 1;
        }
        let denom = (end - start).max(1) as f32;
        let (pe, ps) = (&ring[end % ring_len], &ring[start % ring_len]);
        out.push(
            pe.iter()
                .zip(ps)
                .map(|(&e, &s)| (e - s) / denom)
                .collect::<Vec<f32>>(),
        );
    }
    Ok(out)
}

/// Compute a harmonic-emphasized spectrogram using a cheap time-smoothing-derived soft mask.
///
/// This is an HPSS-inspired approximation intended specifically for **key detection**:
/// - Harmonic content is relatively sustained across time ⇒ preserved by time-smoothing.
/// - Percussive content is transient ⇒ not supported by time-smoothing.
///
/// Algorithm:
/// 1. Compute a time-smoothed spectrogram \(H\_est\).
/// 2. Estimate percussive residual \(P\_est = max(0, X - H\_est)\).
/// 3. Apply a soft mask \(M = H\_est^p / (H\_est^p + P\_est^p)\).
/// 4. Return \(H = X * M\).
///
/// This avoids the heavy iterative median-filter HPSS while still strongly suppressing
/// broadband transients in real-world mixes.
pub fn harmonic_spectrogram_time_mask(
    magnitude_spec_frames: &[Vec<f32>],
    smooth_margin: usize,
    mask_power: f32,
) -> Result<Vec<Vec<f32>>, AnalysisError> {
    if magnitude_spec_frames.is_empty() {
        return Ok(Vec::new());
    }
    let n_bins = magnitude_spec_frames[0].len();
    if n_bins == 0 {
        return Err(AnalysisError::InvalidInput(
            "Empty spectrogram frames".to_string(),
        ));
    }
    for (i, f) in magnitude_spec_frames.iter().enumerate() {
        if f.len() != n_bins {
            return Err(AnalysisError::InvalidInput(format!(
                "Inconsistent spectrogram frame lengths: frame 0 has {} bins, frame {} has {} bins",
                n_bins,
                i,
                f.len()
            )));
        }
    }

    // The smoothed rows are overwritten in place with the masked output.
    let mut out = smooth_spectrogram_time(magnitude_spec_frames, smooth_margin)?;
    let p = mask_power.max(1.0);
    let eps = 1e-12f32;

    for (row_h, row_x) in out.iter_mut().zip(magnitude_spec_frames) {
        for (h_val, &x_val) in row_h.iter_mut().zip(row_x) {
            let x = x_val.max(0.0);
            let h = h_val.max(0.0);
            let r = (x - h).max(0.0);
            let hp = h.powf(p);
            let rp = r.powf(p);
            let m = hp / (hp + rp + eps);
            *h_val = x * m;
        }
    }
    Ok(out)
}

/// The pre-2.2 implementations, kept only to prove the new code gives identical floats.
#[cfg(test)]
pub(crate) mod reference {
    use crate::error::AnalysisError;
    use rustfft::num_complex::Complex;
    use rustfft::FftPlanner;

    pub fn compute_stft(
        samples: &[f32],
        frame_size: usize,
        hop_size: usize,
    ) -> Result<Vec<Vec<f32>>, AnalysisError> {
        let n_samples = samples.len();

        // 1.3.0 review finding 8: hop 0 divided by zero, and frame size 1 gave a 0/0 Hann window.
        if frame_size < 2 || hop_size == 0 {
            return Err(AnalysisError::InvalidInput(format!(
                "STFT needs frame_size >= 2 and hop_size >= 1, got {frame_size} and {hop_size}"
            )));
        }

        if n_samples < frame_size {
            // Not enough samples for even one frame
            return Ok(vec![]);
        }

        // Compute number of frames
        let n_frames = (n_samples - frame_size) / hop_size + 1;
        let mut magnitudes = Vec::with_capacity(n_frames);

        // Create Hann window
        let window: Vec<f32> = (0..frame_size)
            .map(|i| {
                let x = 2.0 * std::f32::consts::PI * i as f32 / (frame_size - 1) as f32;
                0.5 * (1.0 - x.cos())
            })
            .collect();

        // FFT planner
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(frame_size);

        // Process each frame
        for frame_idx in 0..n_frames {
            let start = frame_idx * hop_size;
            let end = start + frame_size;

            if end > n_samples {
                break;
            }

            // Window the frame
            let mut fft_input: Vec<Complex<f32>> = samples[start..end]
                .iter()
                .zip(window.iter())
                .map(|(&s, &w)| Complex::new(s * w, 0.0))
                .collect();

            // Forward FFT
            fft.process(&mut fft_input);

            // Compute magnitude spectrum (only need first frame_size/2 + 1 bins for real FFT)
            let n_bins = frame_size / 2 + 1;
            let magnitude: Vec<f32> = fft_input[..n_bins]
                .iter()
                .map(|x| (x.re * x.re + x.im * x.im).sqrt())
                .collect();

            magnitudes.push(magnitude);
        }

        Ok(magnitudes)
    }

    pub fn smooth_spectrogram_time(
        magnitude_spec_frames: &[Vec<f32>],
        margin: usize,
    ) -> Result<Vec<Vec<f32>>, AnalysisError> {
        if magnitude_spec_frames.is_empty() || margin == 0 {
            return Ok(magnitude_spec_frames.to_vec());
        }
        let n_frames = magnitude_spec_frames.len();
        let n_bins = magnitude_spec_frames[0].len();
        if n_bins == 0 {
            return Err(AnalysisError::InvalidInput(
                "Empty spectrogram frames".to_string(),
            ));
        }
        for (i, f) in magnitude_spec_frames.iter().enumerate() {
            if f.len() != n_bins {
                return Err(AnalysisError::InvalidInput(format!(
                    "Inconsistent spectrogram frame lengths: frame 0 has {} bins, frame {} has {} bins",
                    n_bins,
                    i,
                    f.len()
                )));
            }
        }

        let mut out = vec![vec![0.0f32; n_bins]; n_frames];

        // For each bin, do a sliding window average over time.
        for bin in 0..n_bins {
            // Prefix sums for O(1) range sum queries.
            let mut prefix = vec![0.0f32; n_frames + 1];
            for t in 0..n_frames {
                prefix[t + 1] = prefix[t] + magnitude_spec_frames[t][bin];
            }
            for (t, out_frame) in out.iter_mut().enumerate().take(n_frames) {
                let start = t.saturating_sub(margin);
                let end = (t + margin + 1).min(n_frames);
                let sum = prefix[end] - prefix[start];
                let denom = (end - start).max(1) as f32;
                out_frame[bin] = sum / denom;
            }
        }

        Ok(out)
    }

    pub fn harmonic_spectrogram_time_mask(
        magnitude_spec_frames: &[Vec<f32>],
        smooth_margin: usize,
        mask_power: f32,
    ) -> Result<Vec<Vec<f32>>, AnalysisError> {
        if magnitude_spec_frames.is_empty() {
            return Ok(Vec::new());
        }
        let n_frames = magnitude_spec_frames.len();
        let n_bins = magnitude_spec_frames[0].len();
        if n_bins == 0 {
            return Err(AnalysisError::InvalidInput(
                "Empty spectrogram frames".to_string(),
            ));
        }
        for (i, f) in magnitude_spec_frames.iter().enumerate() {
            if f.len() != n_bins {
                return Err(AnalysisError::InvalidInput(format!(
                    "Inconsistent spectrogram frame lengths: frame 0 has {} bins, frame {} has {} bins",
                    n_bins,
                    i,
                    f.len()
                )));
            }
        }

        let h_est = smooth_spectrogram_time(magnitude_spec_frames, smooth_margin)?;
        let p = mask_power.max(1.0);
        let eps = 1e-12f32;

        let mut out = vec![vec![0.0f32; n_bins]; n_frames];
        for t in 0..n_frames {
            for b in 0..n_bins {
                let x = magnitude_spec_frames[t][b].max(0.0);
                let h = h_est[t][b].max(0.0);
                let r = (x - h).max(0.0);
                let hp = h.powf(p);
                let rp = r.powf(p);
                let m = hp / (hp + rp + eps);
                out[t][b] = x * m;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        // xorshift, deterministic, values in [-1, 1)
        let mut s = seed.max(1);
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s as f32 / u32::MAX as f32) * 2.0 - 1.0
            })
            .collect()
    }

    fn assert_frames_bit_equal(a: &[Vec<f32>], b: &[Vec<f32>]) {
        assert_eq!(a.len(), b.len(), "frame count");
        for (i, (fa, fb)) in a.iter().zip(b).enumerate() {
            assert_eq!(fa.len(), fb.len(), "frame {i} length");
            for (j, (x, y)) in fa.iter().zip(fb).enumerate() {
                assert_eq!(x.to_bits(), y.to_bits(), "frame {i} bin {j}: {x} vs {y}");
            }
        }
    }

    fn random_spec(n_frames: usize, n_bins: usize, seed: u32) -> Vec<Vec<f32>> {
        let flat = noise(n_frames * n_bins, seed);
        flat.chunks(n_bins)
            .map(|c| c.iter().map(|x| x.abs() * 3.0).collect())
            .collect()
    }

    #[test]
    fn time_smoothing_matches_the_reference_bit_for_bit() {
        for (frames, bins, margin) in [
            (1, 5, 12),
            (7, 3, 12),
            // Around the ring's cap of `n_frames + 1` rows.
            (7, 3, 2),
            (7, 3, 3),
            (7, 3, 4),
            (7, 3, 6),
            (7, 3, 7),
            (7, 3, 8),
            (200, 65, 12),
            (50, 9, 1),
            (30, 4, 0),
        ] {
            let s = random_spec(frames, bins, 3);
            assert_frames_bit_equal(
                &smooth_spectrogram_time(&s, margin).unwrap(),
                &reference::smooth_spectrogram_time(&s, margin).unwrap(),
            );
        }
    }

    // Codex review 2026-12-03, finding 3: the ring of prefix rows was sized by the margin
    // (`2 * margin + 2` rows), so a huge margin overflowed, and margin 1,000,000 allocated
    // 2,000,002 rows for a few frames. A margin past the frame count is the whole spectrogram,
    // as in the reference.
    #[test]
    fn time_smoothing_with_a_margin_past_the_frames_matches_the_reference() {
        let one = vec![vec![1.0f32]];
        assert_frames_bit_equal(
            &smooth_spectrogram_time(&one, usize::MAX / 2).unwrap(),
            &reference::smooth_spectrogram_time(&one, usize::MAX / 2).unwrap(),
        );
        let s = random_spec(4, 64, 11);
        assert_frames_bit_equal(
            &smooth_spectrogram_time(&s, 1_000_000).unwrap(),
            &reference::smooth_spectrogram_time(&s, 1_000_000).unwrap(),
        );
        // The reference itself overflows at `usize::MAX` (`t + margin + 1`); any margin from
        // the frame count up is the same window.
        assert_frames_bit_equal(
            &smooth_spectrogram_time(&s, usize::MAX).unwrap(),
            &reference::smooth_spectrogram_time(&s, s.len()).unwrap(),
        );
        assert_frames_bit_equal(
            &harmonic_spectrogram_time_mask(&s, 1_000_000, 2.0).unwrap(),
            &reference::harmonic_spectrogram_time_mask(&s, 1_000_000, 2.0).unwrap(),
        );
        assert_frames_bit_equal(
            &harmonic_spectrogram_time_mask(&one, usize::MAX / 2, 2.0).unwrap(),
            &reference::harmonic_spectrogram_time_mask(&one, usize::MAX / 2, 2.0).unwrap(),
        );
    }

    #[test]
    fn harmonic_mask_matches_the_reference_bit_for_bit() {
        for (frames, bins, margin, p) in [(200, 65, 12, 2.0), (40, 17, 3, 1.5), (5, 4, 12, 1.0)] {
            let s = random_spec(frames, bins, 5);
            assert_frames_bit_equal(
                &harmonic_spectrogram_time_mask(&s, margin, p).unwrap(),
                &reference::harmonic_spectrogram_time_mask(&s, margin, p).unwrap(),
            );
        }
    }

    #[test]
    fn extractors_read_only_the_bins_they_claim() {
        for fft_size in [2048usize, 8192] {
            for sr in [22_050u32, 44_100, 48_000] {
                let len = fft_size / 2 + 1;
                let n_h = hpcp_bins_read(sr, fft_size).min(len);
                let n_c = chroma_bins_read(sr, fft_size).min(len);
                let mut frames: Vec<Vec<f32>> = (1..4u32)
                    .map(|seed| noise(len, seed).iter().map(|x| x.abs()).collect())
                    .collect();
                // Largest peaks exactly at, and just below, the last bin each extractor reads.
                for n in [n_h, n_c] {
                    for at in [n - 1, n - 2] {
                        let mut f: Vec<f32> = noise(len, 9).iter().map(|x| x.abs() * 0.1).collect();
                        f[at] = 100.0;
                        if at + 1 < len {
                            f[at + 1] = 50.0;
                        }
                        frames.push(f);
                    }
                }
                for full in &frames {
                    let a = frame_to_hpcp(full, sr, fft_size, 0.5, 8, 4, 0.8, 0.5).unwrap();
                    let b = frame_to_hpcp(&full[..n_h], sr, fft_size, 0.5, 8, 4, 0.8, 0.5).unwrap();
                    for (x, y) in a.iter().zip(&b) {
                        assert_eq!(x.to_bits(), y.to_bits(), "hpcp sr {sr} fft {fft_size}");
                    }
                    for soft in [true, false] {
                        let a = frame_to_chroma(full, sr, fft_size, soft, 0.5).unwrap();
                        let b = frame_to_chroma(&full[..n_c], sr, fft_size, soft, 0.5).unwrap();
                        for (x, y) in a.iter().zip(&b) {
                            assert_eq!(x.to_bits(), y.to_bits(), "chroma sr {sr} fft {fft_size}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn bins_read_are_the_expected_size_at_44100_8192() {
        // 3500 Hz / 5.383 Hz per bin = bin 650; HPCP also reads the next bin.
        assert_eq!(hpcp_bins_read(44_100, 8192), 652);
        assert!(chroma_bins_read(44_100, 8192) <= 4097);
    }

    #[test]
    fn stft_matches_the_reference_bit_for_bit() {
        let x = noise(44_100, 7);
        for (fs, hop) in [(2048, 512), (8192, 512), (2048, 256), (1024, 1000)] {
            let new = compute_stft(&x, fs, hop).unwrap();
            let old = reference::compute_stft(&x, fs, hop).unwrap();
            assert_frames_bit_equal(&new, &old);
        }
    }

    #[test]
    fn bin_limited_stft_is_the_full_stft_cut_short() {
        let x = noise(30_000, 11);
        let full = compute_stft(&x, 8192, 512).unwrap();
        for n_bins in [1, 650, 4097, 5000] {
            let cut = compute_stft_bins(&x, 8192, 512, n_bins).unwrap();
            let expect: Vec<Vec<f32>> = full
                .iter()
                .map(|f| f[..n_bins.min(f.len())].to_vec())
                .collect();
            assert_frames_bit_equal(&cut, &expect);
        }
    }

    // 1.3.0 review finding 8: these returned NaN or panicked instead of an error.
    #[test]
    fn stft_rejects_unusable_frame_or_hop_size() {
        assert!(compute_stft(&[0.0; 2048], 2048, 0).is_err());
        assert!(compute_stft(&[0.5; 16], 1, 1).is_err());
        assert!(compute_stft(&[0.5; 16], 0, 1).is_err());
    }

    #[test]
    fn test_extract_chroma_empty() {
        let result = extract_chroma(&[], 44100, 2048, 512);
        assert!(result.is_err());
    }

    #[test]
    fn test_extract_chroma_short() {
        // Very short audio (less than one frame)
        let samples = vec![0.0f32; 1000];
        let result = extract_chroma(&samples, 44100, 2048, 512);
        assert!(result.is_ok());
        let chroma_vectors = result.unwrap();
        assert_eq!(chroma_vectors.len(), 0);
    }

    #[test]
    fn test_extract_chroma_basic() {
        // Generate a simple sine wave at A4 (440 Hz)
        let sample_rate = 44100;
        let duration_samples = sample_rate * 2; // 2 seconds
        let mut samples = Vec::with_capacity(duration_samples);

        for i in 0..duration_samples {
            let t = i as f32 / sample_rate as f32;
            samples.push((2.0 * std::f32::consts::PI * 440.0 * t).sin());
        }

        let result = extract_chroma(&samples, sample_rate as u32, 2048, 512);
        assert!(result.is_ok());

        let chroma_vectors = result.unwrap();
        assert!(!chroma_vectors.is_empty());

        // Check that each chroma vector has 12 elements
        for chroma in &chroma_vectors {
            assert_eq!(chroma.len(), 12);

            // Check normalization (L2 norm should be ~1.0)
            let norm: f32 = chroma.iter().map(|&x| x * x).sum::<f32>().sqrt();
            assert!((norm - 1.0).abs() < 0.01 || norm < EPSILON);
        }

        // A4 should map to semitone class 9 (A)
        // Check that A (index 9) has significant energy
        let avg_chroma: Vec<f32> = (0..12)
            .map(|i| chroma_vectors.iter().map(|v| v[i]).sum::<f32>() / chroma_vectors.len() as f32)
            .collect();

        // A (index 9) should be prominent
        assert!(
            avg_chroma[9] > 0.1,
            "A semitone class should be prominent for A4 tone"
        );
    }

    #[test]
    fn test_frame_to_chroma() {
        let sample_rate = 44100;
        let fft_size = 2048;

        // Create a magnitude spectrum with energy at A4 (440 Hz)
        let mut magnitude = vec![0.0f32; fft_size / 2 + 1];
        let bin_a4 = (440.0 * fft_size as f32 / sample_rate as f32) as usize;
        if bin_a4 < magnitude.len() {
            magnitude[bin_a4] = 1.0;
        }

        let chroma = frame_to_chroma(&magnitude, sample_rate, fft_size, false, 0.5).unwrap();
        assert_eq!(chroma.len(), 12);

        // Check normalization
        let norm: f32 = chroma.iter().map(|&x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 0.01 || norm < EPSILON);
    }

    #[test]
    fn test_invalid_parameters() {
        let samples = vec![0.0f32; 10000];

        // Zero frame size
        assert!(extract_chroma(&samples, 44100, 0, 512).is_err());

        // Zero hop size
        assert!(extract_chroma(&samples, 44100, 2048, 0).is_err());

        // Zero sample rate
        assert!(extract_chroma(&samples, 0, 2048, 512).is_err());
    }

    #[test]
    fn test_soft_chroma_mapping() {
        let sample_rate = 44100;
        let duration_samples = sample_rate * 2; // 2 seconds
        let mut samples = Vec::with_capacity(duration_samples);

        for i in 0..duration_samples {
            let t = i as f32 / sample_rate as f32;
            samples.push((2.0 * std::f32::consts::PI * 440.0 * t).sin());
        }

        // Test with soft mapping enabled
        let result_soft =
            extract_chroma_with_options(&samples, sample_rate as u32, 2048, 512, true, 0.5);
        assert!(result_soft.is_ok());

        // Test with soft mapping disabled
        let result_hard =
            extract_chroma_with_options(&samples, sample_rate as u32, 2048, 512, false, 0.5);
        assert!(result_hard.is_ok());

        // Both should produce valid chroma vectors
        let chroma_soft = result_soft.unwrap();
        let chroma_hard = result_hard.unwrap();

        assert_eq!(chroma_soft.len(), chroma_hard.len());
        assert!(!chroma_soft.is_empty());
    }

    /// Magnitude frame (8192-point FFT at 44.1 kHz) holding the first `n` partials of `f0`,
    /// partial `h` with amplitude `1/h`.
    fn harmonic_tone_frame(f0: f32, n: usize) -> Vec<f32> {
        let (sr, fft) = (44_100.0f32, 8192usize);
        let mut frame = vec![0.0f32; fft / 2 + 1];
        for h in 1..=n {
            let bin = (f0 * h as f32 * fft as f32 / sr).round() as usize;
            frame[bin] += 1.0 / h as f32;
        }
        frame
    }

    fn hpcp(frame: &[f32], num_harmonics: usize) -> Vec<f32> {
        frame_to_hpcp(frame, 44_100, 8192, 0.5, 24, num_harmonics, 0.6, 1.0).unwrap()
    }

    #[test]
    fn hpcp_harmonic_summation_credits_the_fundamental_not_the_fifth() {
        // C3 with six partials: C, C, G, C, E, G. Its 3rd and 6th partials are G, a fifth above.
        let frame = harmonic_tone_frame(130.81, 6);
        let (c, g) = (0, 7);
        let plain = hpcp(&frame, 1);
        let summed = hpcp(&frame, 4);
        // Harmonic summation exists to move overtone energy back to the fundamental, so G
        // relative to C must not grow when it is switched on.
        assert!(
            summed[g] / summed[c] <= plain[g] / plain[c] + 1e-6,
            "G/C rose from {:.3} to {:.3} with harmonic summation",
            plain[g] / plain[c],
            summed[g] / summed[c]
        );
    }
}

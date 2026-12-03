//! Waveform overview data for drawing a track: peak, RMS and three-band RMS per point.

use crate::error::AnalysisError;
use serde::{Deserialize, Serialize};

/// Crossover between the low and mid bands, in Hz.
pub const LOW_MID_CROSSOVER_HZ: f32 = 200.0;

/// Crossover between the mid and high bands, in Hz.
pub const MID_HIGH_CROSSOVER_HZ: f32 = 2000.0;

/// Waveform data for drawing a track, from [`waveform_overview`]. Every vector has one value
/// per point, in time order.
///
/// For samples in [-1.0, 1.0], `peak` and `rms` are in [0.0, 1.0]. The band values can exceed 1
/// slightly because of filter overshoot, and up to about 2 with very few samples per point.
/// Clamp them when drawing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WaveformOverview {
    /// Average seconds of audio per point. Point `p` starts at sample `p * len / points`
    /// (rounded down), so each point holds `len / points` samples rounded down or up.
    pub seconds_per_point: f64,
    /// Largest absolute sample value in each point.
    pub peak: Vec<f32>,
    /// RMS of each point.
    pub rms: Vec<f32>,
    /// RMS below [`LOW_MID_CROSSOVER_HZ`] (kick drum, bass).
    pub low: Vec<f32>,
    /// RMS between the two crossovers (vocals, most instruments).
    pub mid: Vec<f32>,
    /// RMS above [`MID_HIGH_CROSSOVER_HZ`] (hi-hats, cymbals).
    pub high: Vec<f32>,
}

/// Peak, RMS and low/mid/high band RMS of mono `samples`, split into `points` equal parts.
///
/// For a fixed-width overview pass the width in pixels. For a scrolling view at, say, 150
/// points per second pass
/// `((samples.len() as u64 * 150 / u64::from(sample_rate)) as usize).max(1)`.
/// The bands are split with 4th-order Linkwitz–Riley crossovers at 200 Hz and 2 kHz, run once
/// over the whole input.
///
/// ```
/// use stratum_dsp::waveform_overview;
///
/// let samples = vec![0.0f32; 44_100]; // one second of silence
/// let w = waveform_overview(&samples, 44_100, 100)?;
/// assert_eq!(w.peak.len(), 100);
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
///
/// # Errors
///
/// [`AnalysisError::InvalidInput`] when `samples` is empty or has a non-finite value, when
/// `points` is 0 or more than `samples.len()`, or when `sample_rate` is below 8000 Hz (8000 Hz
/// keeps the 2 kHz crossover well below the Nyquist frequency).
pub fn waveform_overview(
    samples: &[f32],
    sample_rate: u32,
    points: usize,
) -> Result<WaveformOverview, AnalysisError> {
    let invalid = |msg: String| Err(AnalysisError::InvalidInput(msg));
    if samples.is_empty() {
        return invalid("Empty audio samples".to_string());
    }
    if sample_rate < 8_000 {
        return invalid(format!(
            "Sample rate {sample_rate} Hz is below 8000 Hz, the minimum for the waveform bands"
        ));
    }
    if points == 0 || points > samples.len() {
        return invalid(format!(
            "points must be between 1 and the number of samples ({}), got {points}",
            samples.len()
        ));
    }
    if let Some(idx) = samples.iter().position(|s| !s.is_finite()) {
        return invalid(format!(
            "Non-finite sample (NaN or infinity) at index {idx}"
        ));
    }

    let sr = f64::from(sample_rate);
    let mut low = Crossover::new(Pass::Low, LOW_MID_CROSSOVER_HZ, sr);
    let mut mid_high_pass = Crossover::new(Pass::High, LOW_MID_CROSSOVER_HZ, sr);
    let mut mid_low_pass = Crossover::new(Pass::Low, MID_HIGH_CROSSOVER_HZ, sr);
    let mut high = Crossover::new(Pass::High, MID_HIGH_CROSSOVER_HZ, sr);

    let n = samples.len();
    let mut out = WaveformOverview {
        seconds_per_point: n as f64 / points as f64 / sr,
        peak: Vec::with_capacity(points),
        rms: Vec::with_capacity(points),
        low: Vec::with_capacity(points),
        mid: Vec::with_capacity(points),
        high: Vec::with_capacity(points),
    };
    // u64 so the products cannot overflow a 32-bit usize (WebAssembly).
    let bound = |p: usize| ((p as u64 * n as u64) / points as u64) as usize;
    for p in 0..points {
        let part = &samples[bound(p)..bound(p + 1)];
        let (mut peak, mut all, mut l, mut m, mut h) = (0.0f32, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for &x in part {
            let x64 = f64::from(x);
            peak = peak.max(x.abs());
            all += x64 * x64;
            let lo = low.process(x64);
            l += lo * lo;
            let mi = mid_low_pass.process(mid_high_pass.process(x64));
            m += mi * mi;
            let hi = high.process(x64);
            h += hi * hi;
        }
        for filter in [&mut low, &mut mid_high_pass, &mut mid_low_pass, &mut high] {
            filter.flush_denormals();
        }
        let rms = |sum: f64| (sum / part.len() as f64).sqrt() as f32;
        out.peak.push(peak);
        out.rms.push(rms(all));
        out.low.push(rms(l));
        out.mid.push(rms(m));
        out.high.push(rms(h));
    }
    Ok(out)
}

#[derive(Clone, Copy)]
enum Pass {
    Low,
    High,
}

/// 2nd-order Butterworth section (RBJ cookbook, Q = 1/√2), transposed direct form II.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn new(pass: Pass, freq_hz: f32, sample_rate: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * f64::from(freq_hz) / sample_rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / std::f64::consts::SQRT_2; // sin(w0) / (2Q) with Q = 1/√2
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = match pass {
            Pass::Low => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0),
            Pass::High => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0),
        };
        Biquad {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    /// After sound followed by digital silence the state decays into subnormal numbers and
    /// stays there, which is slow on many CPUs. Clearing values below 1e-30 (600 dB below full
    /// scale) changes nothing that can be seen.
    fn flush_denormals(&mut self) {
        for z in [&mut self.z1, &mut self.z2] {
            if z.abs() < 1e-30 {
                *z = 0.0;
            }
        }
    }
}

/// 4th-order Linkwitz–Riley filter: two identical Butterworth sections in series.
struct Crossover([Biquad; 2]);

impl Crossover {
    fn new(pass: Pass, freq_hz: f32, sample_rate: f64) -> Self {
        let section = Biquad::new(pass, freq_hz, sample_rate);
        Crossover([section, section])
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.0[0].process(x);
        self.0[1].process(y)
    }

    fn flush_denormals(&mut self) {
        for section in &mut self.0 {
            section.flush_denormals();
        }
    }
}

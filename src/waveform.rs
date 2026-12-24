//! Waveform overview data for drawing a track: peak, RMS and three-band RMS per point.

use crate::error::AnalysisError;
use serde::{Deserialize, Serialize};

/// Default crossover between the low and mid bands, in Hz.
pub const LOW_MID_CROSSOVER_HZ: f32 = 200.0;

/// Default crossover between the mid and high bands, in Hz.
pub const MID_HIGH_CROSSOVER_HZ: f32 = 2000.0;

/// Lowest frequency limit a band can have, in Hz. Far lower limits lose too much precision.
const MIN_LIMIT_HZ: f32 = 1.0;

/// Frequency range of one band of [`WaveformBands`]. Either limit can be open (`None`).
///
/// Each limit is a 4th-order Linkwitz–Riley filter: 6 dB down at the limit, then fading out at
/// 24 dB per octave (faster near half the sample rate). When the two limits are close together,
/// both filters act on the whole band and lower it: a band one octave wide is about 4 dB down at
/// its centre.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct FrequencyBand {
    /// Lower limit in Hz; `None` for no lower limit.
    pub min_hz: Option<f32>,
    /// Upper limit in Hz; `None` for no upper limit.
    pub max_hz: Option<f32>,
}

impl FrequencyBand {
    /// Everything below `max_hz`.
    pub const fn below(max_hz: f32) -> Self {
        Self {
            min_hz: None,
            max_hz: Some(max_hz),
        }
    }

    /// Everything above `min_hz`.
    pub const fn above(min_hz: f32) -> Self {
        Self {
            min_hz: Some(min_hz),
            max_hz: None,
        }
    }

    /// From `min_hz` to `max_hz`.
    pub const fn between(min_hz: f32, max_hz: f32) -> Self {
        Self {
            min_hz: Some(min_hz),
            max_hz: Some(max_hz),
        }
    }

    fn validate(&self, name: &str, sample_rate: u32) -> Result<(), AnalysisError> {
        let nyquist = f64::from(sample_rate) / 2.0;
        for limit in [self.min_hz, self.max_hz].into_iter().flatten() {
            // Written so that NaN fails too.
            if !(limit >= MIN_LIMIT_HZ && f64::from(limit) < nyquist) {
                return Err(AnalysisError::InvalidInput(format!(
                    "Waveform band `{name}`: limit {limit} Hz must be at least {MIN_LIMIT_HZ} Hz \
                     and below half the sample rate ({nyquist} Hz); use None for no limit"
                )));
            }
        }
        match (self.min_hz, self.max_hz) {
            (Some(min), Some(max)) if min >= max => Err(AnalysisError::InvalidInput(format!(
                "Waveform band `{name}`: min_hz ({min}) must be below max_hz ({max})"
            ))),
            _ => Ok(()),
        }
    }
}

/// The three bands of [`waveform_overview_with_bands`]. They are independent: they can overlap
/// or leave gaps.
///
/// The default is the split [`waveform_overview`] uses: below [`LOW_MID_CROSSOVER_HZ`], between
/// the two crossovers, and above [`MID_HIGH_CROSSOVER_HZ`]. Start from it and change fields; the
/// struct is `#[non_exhaustive]`, so it can't be built with a literal.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct WaveformBands {
    /// Band of [`WaveformOverview::low`].
    pub low: FrequencyBand,
    /// Band of [`WaveformOverview::mid`].
    pub mid: FrequencyBand,
    /// Band of [`WaveformOverview::high`].
    pub high: FrequencyBand,
}

impl Default for WaveformBands {
    fn default() -> Self {
        Self {
            low: FrequencyBand::below(LOW_MID_CROSSOVER_HZ),
            mid: FrequencyBand::between(LOW_MID_CROSSOVER_HZ, MID_HIGH_CROSSOVER_HZ),
            high: FrequencyBand::above(MID_HIGH_CROSSOVER_HZ),
        }
    }
}

/// Waveform data for drawing a track, from [`waveform_overview`] or
/// [`waveform_overview_with_bands`]. Every vector has one value per point, in time order.
///
/// For samples in [-1.0, 1.0], `peak` and `rms` are in [0.0, 1.0]. The band values can exceed 1
/// because of filter overshoot: with the default bands slightly, and up to about 2 with very few
/// samples per point; with other bands possibly more. Clamp them when drawing.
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
    /// RMS of the low band. By default below [`LOW_MID_CROSSOVER_HZ`] (kick drum, bass).
    pub low: Vec<f32>,
    /// RMS of the mid band. By default between the two crossovers (vocals, most instruments).
    pub mid: Vec<f32>,
    /// RMS of the high band. By default above [`MID_HIGH_CROSSOVER_HZ`] (hi-hats, cymbals).
    pub high: Vec<f32>,
}

/// Peak, RMS and low/mid/high band RMS of mono `samples`, split into `points` equal parts.
///
/// For a fixed-width overview pass the width in pixels. For a scrolling view at, say, 150
/// points per second pass
/// `((samples.len() as u64 * 150 / u64::from(sample_rate)) as usize).max(1)`.
/// The bands are split with 4th-order Linkwitz–Riley crossovers at 200 Hz and 2 kHz, run once
/// over the whole input. For other bands use [`waveform_overview_with_bands`].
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
    waveform_overview_with_bands(samples, sample_rate, points, &WaveformBands::default())
}

/// [`waveform_overview`] with your own frequency bands, which can overlap or leave gaps.
///
/// `peak`, `rms` and `seconds_per_point` don't depend on the bands.
///
/// ```
/// use stratum_dsp::{waveform_overview_with_bands, FrequencyBand, WaveformBands};
///
/// let mut bands = WaveformBands::default();
/// bands.low = FrequencyBand::below(100.0);
/// bands.mid = FrequencyBand::between(300.0, 3000.0);
/// bands.high = FrequencyBand::above(1500.0); // overlaps mid
///
/// let samples = vec![0.0f32; 44_100]; // one second of silence
/// let w = waveform_overview_with_bands(&samples, 44_100, 100, &bands)?;
/// assert_eq!(w.mid.len(), 100);
/// # Ok::<(), stratum_dsp::AnalysisError>(())
/// ```
///
/// # Errors
///
/// [`AnalysisError::InvalidInput`] in the same cases as [`waveform_overview`], when a limit is
/// below 1 Hz, not finite, or not below half of `sample_rate`, and when a band's `min_hz` is not
/// below its `max_hz`.
pub fn waveform_overview_with_bands(
    samples: &[f32],
    sample_rate: u32,
    points: usize,
    bands: &WaveformBands,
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
    bands.low.validate("low", sample_rate)?;
    bands.mid.validate("mid", sample_rate)?;
    bands.high.validate("high", sample_rate)?;
    if let Some(idx) = samples.iter().position(|s| !s.is_finite()) {
        return invalid(format!(
            "Non-finite sample (NaN or infinity) at index {idx}"
        ));
    }

    let sr = f64::from(sample_rate);
    let mut filters = BandFilters::new([bands.low, bands.mid, bands.high], sr);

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
        let (mut peak, mut all, mut sums) = (0.0f32, 0.0f64, [0.0f64; 3]);
        for &x in part {
            let x64 = f64::from(x);
            peak = peak.max(x.abs());
            all += x64 * x64;
            for (sum, y) in sums.iter_mut().zip(filters.process(x64)) {
                *sum += y * y;
            }
        }
        filters.flush_denormals();
        let rms = |sum: f64| (sum / part.len() as f64).sqrt() as f32;
        out.peak.push(peak);
        out.rms.push(rms(all));
        out.low.push(rms(sums[0]));
        out.mid.push(rms(sums[1]));
        out.high.push(rms(sums[2]));
    }
    Ok(out)
}

#[derive(Clone, Copy)]
enum Pass {
    Low,
    High,
}

/// Coefficients `[b0, b1, b2, a1, a2]` of a filter that returns its input unchanged. Stands in
/// for an open limit.
const PASS_THROUGH: [f64; 5] = [1.0, 0.0, 0.0, 0.0, 0.0];

/// Coefficients `[b0, b1, b2, a1, a2]` of a 2nd-order Butterworth section (RBJ cookbook,
/// Q = 1/√2).
fn butterworth(pass: Pass, freq_hz: f32, sample_rate: f64) -> [f64; 5] {
    let w0 = 2.0 * std::f64::consts::PI * f64::from(freq_hz) / sample_rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / std::f64::consts::SQRT_2; // sin(w0) / (2Q) with Q = 1/√2
    let a0 = 1.0 + alpha;
    let (b0, b1, b2) = match pass {
        Pass::Low => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0),
        Pass::High => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0),
    };
    [
        b0 / a0,
        b1 / a0,
        b2 / a0,
        -2.0 * cos / a0,
        (1.0 - alpha) / a0,
    ]
}

/// One 2nd-order section for each of the three bands, in transposed direct form II.
///
/// Every field holds one value per band. With this layout the compiler runs the bands side by
/// side with SIMD instructions; an array of three separate filters is about 1.5 times slower.
#[derive(Clone, Copy)]
struct Sections {
    b0: [f64; 3],
    b1: [f64; 3],
    b2: [f64; 3],
    a1: [f64; 3],
    a2: [f64; 3],
    z1: [f64; 3],
    z2: [f64; 3],
}

impl Sections {
    fn new(pass: Pass, limits: [Option<f32>; 3], sample_rate: f64) -> Self {
        let bands =
            limits.map(|limit| limit.map_or(PASS_THROUGH, |hz| butterworth(pass, hz, sample_rate)));
        let coefficient = |k: usize| bands.map(|band| band[k]);
        Sections {
            b0: coefficient(0),
            b1: coefficient(1),
            b2: coefficient(2),
            a1: coefficient(3),
            a2: coefficient(4),
            z1: [0.0; 3],
            z2: [0.0; 3],
        }
    }

    fn process(&mut self, x: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| {
            let y = self.b0[i] * x[i] + self.z1[i];
            self.z1[i] = self.b1[i] * x[i] - self.a1[i] * y + self.z2[i];
            self.z2[i] = self.b2[i] * x[i] - self.a2[i] * y;
            y
        })
    }

    /// After sound followed by digital silence the state decays into subnormal numbers and
    /// stays there, which is slow on many CPUs. Clearing values below 1e-30 (600 dB below full
    /// scale) changes nothing that can be seen.
    fn flush_denormals(&mut self) {
        for z in self.z1.iter_mut().chain(&mut self.z2) {
            if z.abs() < 1e-30 {
                *z = 0.0;
            }
        }
    }
}

/// The filters of the three bands: a high-pass at each lower limit, then a low-pass at each
/// upper limit. Each is a 4th-order Linkwitz–Riley filter: two identical Butterworth sections
/// in series.
struct BandFilters([Sections; 4]);

impl BandFilters {
    fn new(bands: [FrequencyBand; 3], sample_rate: f64) -> Self {
        let high_pass = Sections::new(Pass::High, bands.map(|band| band.min_hz), sample_rate);
        let low_pass = Sections::new(Pass::Low, bands.map(|band| band.max_hz), sample_rate);
        BandFilters([high_pass, high_pass, low_pass, low_pass])
    }

    fn process(&mut self, x: f64) -> [f64; 3] {
        let mut y = [x; 3];
        for sections in &mut self.0 {
            y = sections.process(y);
        }
        y
    }

    fn flush_denormals(&mut self) {
        for sections in &mut self.0 {
            sections.flush_denormals();
        }
    }
}

//! FFT of the latest window, mapped to log-spaced bands, plus the log magnitudes the onset
//! detector compares from one hop to the next.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use super::{BAND_COUNT, FFT_SIZE};

/// Band edges: the audible range, capped at the Nyquist frequency.
const LOW_HZ: f32 = 20.0;
const HIGH_HZ: f32 = 20_000.0;
/// Coarse levels: bass below, treble above, mid in between.
const BASS_TOP_HZ: f32 = 250.0;
const TREBLE_BOTTOM_HZ: f32 = 4_000.0;
/// Band values map `DB_FLOOR..0 dB` (0 dB: a full-scale sine) to `0..1`.
const DB_FLOOR: f32 = -60.0;
/// Onset detection ignores the top of the spectrum, mostly noise and lossy-codec artifacts.
const FLUX_TOP_HZ: f32 = 16_000.0;
/// The window falls over its last samples: one hop's worth, so the newest hop is well heard.
const WINDOW_FALL: usize = super::HOP / 2;
/// Log compression of the magnitudes fed to the onset detector: quiet partials still count.
const LOG_COMPRESSION: f32 = 100.0;

/// The FFT bins a band covers; a band narrower than a bin reads the spectrum at its center.
#[derive(Clone, Copy)]
struct Band {
    first: usize,
    /// Exclusive.
    end: usize,
    /// Its center frequency, in bins (fractional).
    center: f32,
}

pub struct Spectrum {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    power: Vec<f32>,
    log_magnitudes: Vec<f32>,
    bands: [Band; BAND_COUNT],
    /// Which bands make up bass, mid and treble.
    bass: std::ops::Range<usize>,
    mid: std::ops::Range<usize>,
    treble: std::ops::Range<usize>,
}

/// The coarse levels, each `0..1`.
#[derive(Clone, Copy, Default, Debug)]
pub struct Levels {
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
}

impl Spectrum {
    pub fn new(sample_rate: f32) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        let bins = FFT_SIZE / 2 + 1;
        let bin_hz = sample_rate / FFT_SIZE as f32;
        let high = HIGH_HZ.min(sample_rate / 2.0);
        let edge = |i: usize| LOW_HZ * (high / LOW_HZ).powf(i as f32 / BAND_COUNT as f32);
        let bands = std::array::from_fn(|b| {
            let (lo, hi) = (edge(b), edge(b + 1));
            let first = (lo / bin_hz).ceil() as usize;
            let end = ((hi / bin_hz).ceil() as usize).clamp(first, bins);
            Band {
                first,
                end,
                center: (lo * hi).sqrt() / bin_hz,
            }
        });
        let below = |hz: f32| (0..BAND_COUNT).take_while(|&b| edge(b + 1) <= hz).count();
        let (bass_end, mid_end) = (below(BASS_TOP_HZ), below(TREBLE_BOTTOM_HZ));
        let flux_bins = ((FLUX_TOP_HZ.min(sample_rate / 2.0) / bin_hz) as usize).min(bins);
        Self {
            window: leaning_window(FFT_SIZE, WINDOW_FALL),
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            power: vec![0.0; bins],
            log_magnitudes: vec![0.0; flux_bins],
            bands,
            bass: 0..bass_end,
            mid: bass_end..mid_end,
            treble: mid_end..BAND_COUNT,
        }
    }

    /// Analyses `frame` (oldest sample first, `FFT_SIZE` long) scaled by `gain`, and writes the
    /// bands (`0..1`) into `out`.
    pub fn process(&mut self, frame: &[f32], gain: f32, out: &mut [f32; BAND_COUNT]) -> Levels {
        for ((input, &sample), &w) in self.input.iter_mut().zip(frame).zip(&self.window) {
            *input = sample * gain * w;
        }
        // The buffers have the planner's sizes, so this cannot fail.
        let _ = self
            .fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch);
        // A Hann-windowed sine of amplitude A peaks at A·N/4: scale so that it reads A.
        let scale = 4.0 / FFT_SIZE as f32;
        for (power, bin) in self.power.iter_mut().zip(&self.output) {
            *power = bin.norm_sqr() * scale * scale;
        }
        for (log, &power) in self.log_magnitudes.iter_mut().zip(&self.power) {
            *log = (1.0 + LOG_COMPRESSION * power.sqrt()).ln();
        }
        for (value, band) in out.iter_mut().zip(&self.bands) {
            let power = if band.end > band.first {
                self.power[band.first..band.end]
                    .iter()
                    .copied()
                    .fold(0.0, f32::max)
            } else {
                interpolate(&self.power, band.center)
            };
            *value = normalize_db(10.0 * (power + 1e-12).log10());
        }
        let mean = |range: &std::ops::Range<usize>| {
            if range.is_empty() {
                0.0
            } else {
                out[range.clone()].iter().sum::<f32>() / range.len() as f32
            }
        };
        Levels {
            bass: mean(&self.bass),
            mid: mean(&self.mid),
            treble: mean(&self.treble),
        }
    }

    /// The analysis window, for another signal analysed alongside (the side signal).
    pub fn window(&self) -> &[f32] {
        &self.window
    }

    /// The last `process`'s bins as they came out of the FFT (unscaled).
    pub fn output(&self) -> &[Complex<f32>] {
        &self.output
    }

    /// The bins band `b` covers: at least the one at its center.
    pub fn band_bins(&self, b: usize) -> std::ops::Range<usize> {
        let band = &self.bands[b];
        if band.end > band.first {
            band.first..band.end
        } else {
            let center = (band.center.round() as usize).min(self.power.len() - 1);
            center..center + 1
        }
    }

    /// Power per bin of the last `process` (after gain).
    pub fn power(&self) -> &[f32] {
        &self.power
    }

    /// Log-compressed magnitudes of the last `process`, up to `FLUX_TOP_HZ`.
    pub fn log_magnitudes(&self) -> &[f32] {
        &self.log_magnitudes
    }
}

/// The analysis window: a Hann window whose peak is `fall` samples before the end instead
/// of in the middle (a slow rise, a quick fall). A plain Hann window all but hides the newest
/// hop (its samples weigh 9% on average), so an attack only showed a hop or two after it
/// started; here the newest hop weighs half. Both halves are half Hann windows, so the sum
/// and the sum of squares, hence the levels and the frequency resolution, are a Hann
/// window's.
fn leaning_window(len: usize, fall: usize) -> Vec<f32> {
    let rise = len - fall;
    (0..len)
        .map(|i| {
            let x = if i < rise {
                i as f32 / rise as f32
            } else {
                1.0 + (i - rise) as f32 / fall as f32
            };
            let s = (std::f32::consts::FRAC_PI_2 * x).sin();
            s * s
        })
        .collect()
}

/// Linear interpolation of `values` at a fractional index.
fn interpolate(values: &[f32], at: f32) -> f32 {
    let i = (at.floor() as usize).min(values.len() - 1);
    let next = (i + 1).min(values.len() - 1);
    let t = at - i as f32;
    values[i] * (1.0 - t) + values[next] * t
}

fn normalize_db(db: f32) -> f32 {
    ((db - DB_FLOOR) / -DB_FLOOR).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn sine(hz: f32, amplitude: f32) -> Vec<f32> {
        (0..FFT_SIZE)
            .map(|i| amplitude * (std::f32::consts::TAU * hz * i as f32 / RATE).sin())
            .collect()
    }

    fn loudest_band(frame: &[f32]) -> (usize, [f32; BAND_COUNT]) {
        let mut spectrum = Spectrum::new(RATE);
        let mut bands = [0.0; BAND_COUNT];
        spectrum.process(frame, 1.0, &mut bands);
        let loudest = (0..BAND_COUNT)
            .max_by(|&a, &b| bands[a].total_cmp(&bands[b]))
            .unwrap();
        (loudest, bands)
    }

    #[test]
    fn a_sine_lights_the_band_holding_its_frequency() {
        for hz in [60.0, 440.0, 1_000.0, 8_000.0] {
            let (band, _) = loudest_band(&sine(hz, 0.5));
            let spectrum = Spectrum::new(RATE);
            let bin_hz = RATE / FFT_SIZE as f32;
            let center = spectrum.bands[band].center * bin_hz;
            // Within a band or so of the sine (bands are ~1/6 octave wide).
            let octaves = (center / hz).log2().abs();
            assert!(octaves < 0.3, "{hz} Hz lit a band centered at {center} Hz");
        }
    }

    #[test]
    fn a_full_scale_sine_reads_full_scale() {
        let (band, bands) = loudest_band(&sine(1_000.0, 1.0));
        assert!(bands[band] > 0.97, "{}", bands[band]);
    }

    #[test]
    fn silence_reads_zero() {
        let (_, bands) = loudest_band(&vec![0.0; FFT_SIZE]);
        assert!(bands.iter().all(|&b| b == 0.0));
    }

    #[test]
    fn coarse_levels_follow_the_spectrum() {
        let mut spectrum = Spectrum::new(RATE);
        let mut bands = [0.0; BAND_COUNT];
        let bass = spectrum.process(&sine(80.0, 0.8), 1.0, &mut bands);
        assert!(bass.bass > bass.mid && bass.bass > bass.treble);
        let treble = spectrum.process(&sine(9_000.0, 0.8), 1.0, &mut bands);
        assert!(treble.treble > treble.mid && treble.treble > treble.bass);
    }
}

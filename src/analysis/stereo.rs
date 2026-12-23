//! Where each band sits between the speakers, and how wide it is.
//!
//! The analysis hears the mid signal (left and right averaged). Given the side signal too
//! (half their difference), one more FFT per hop gives back left and right per band, without
//! analysing each on its own: left is mid plus side, right is mid minus side.
//!
//! - **pan**: -1 all left, 0 centered, 1 all right, by the two sides' power;
//! - **width**: 0 for a point (one sound, wherever it is panned), 1 for two unrelated
//!   channels (a wide reverb, a doubled guitar): the side's share of the power, beyond what
//!   the pan alone explains.
//!
//! A mono source has no side signal: nothing is computed, everything reads centered.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use super::spectrum::Spectrum;
use super::{BAND_COUNT, FFT_SIZE};

/// Powers are followed over this long: a single window's pan jumps about.
const SMOOTH_SECONDS: f32 = 0.15;
/// A band quieter than this (power, after gain: -90 dB) is nowhere.
const MIN_POWER: f32 = 1e-9;

pub struct Stereo {
    fft: Arc<dyn RealToComplex<f32>>,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// Per band, smoothed powers: left, right, mid, side.
    powers: [[f32; 4]; BAND_COUNT],
}

impl Default for Stereo {
    fn default() -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        Self {
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            powers: [[0.0; 4]; BAND_COUNT],
        }
    }
}

impl Stereo {
    /// One hop: `side` is the side signal's latest window (oldest first), `mid` the spectrum
    /// that has just processed the mid signal's with the same `gain`.
    pub fn process(
        &mut self,
        side: &[f32],
        gain: f32,
        mid: &Spectrum,
        dt: f32,
        pan: &mut [f32; BAND_COUNT],
        width: &mut [f32; BAND_COUNT],
    ) {
        if side.iter().all(|&s| s == 0.0) {
            // Mono: centered points, and nothing to compute.
            self.powers = [[0.0; 4]; BAND_COUNT];
            *pan = [0.0; BAND_COUNT];
            *width = [0.0; BAND_COUNT];
            return;
        }
        for ((input, &sample), &w) in self.input.iter_mut().zip(side).zip(mid.window()) {
            *input = sample * gain * w;
        }
        // The buffers have the planner's sizes, so this cannot fail.
        let _ = self
            .fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch);
        let follow = 1.0 - (-dt / SMOOTH_SECONDS).exp();
        let mids = mid.output();
        for (b, powers) in self.powers.iter_mut().enumerate() {
            let mut now = [0.0f32; 4];
            for k in mid.band_bins(b) {
                let (m, s) = (mids[k], self.output[k]);
                now[0] += (m + s).norm_sqr();
                now[1] += (m - s).norm_sqr();
                now[2] += m.norm_sqr();
                now[3] += s.norm_sqr();
            }
            // The same scale as the spectrum's power (a full-scale sine reads 1).
            let scale = (4.0 / FFT_SIZE as f32).powi(2);
            for (power, now) in powers.iter_mut().zip(now) {
                *power += (now * scale - *power) * follow;
            }
            let [left, right, mid, side] = *powers;
            (pan[b], width[b]) = place(left, right, mid, side);
        }
    }
}

/// Pan and width from the smoothed powers of left, right, mid and side.
fn place(left: f32, right: f32, mid: f32, side: f32) -> (f32, f32) {
    // (Left and right as they are heard: twice the mid and side scale; only ratios matter.)
    if left + right < MIN_POWER {
        return (0.0, 0.0);
    }
    let pan = ((right - left) / (right + left)).clamp(-1.0, 1.0);
    // One sound panned there puts this share of its power in the side signal…
    let from_pan = (1.0 - (1.0 - pan * pan).max(0.0).sqrt()) / 2.0;
    // …and two unrelated channels put half. What is in between is the width.
    let share = side / (mid + side);
    let width = ((share - from_pan) / (0.5 - from_pan).max(1e-3)).clamp(0.0, 1.0);
    (pan, width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_has_a_place_and_no_width() {
        // Amplitudes l and r in phase: mid (l + r) / 2, side (l - r) / 2.
        for (l, r, expected) in [
            (1.0f32, 1.0f32, 0.0),
            (1.0, 0.0, -1.0),
            (0.0, 1.0, 1.0),
            (0.5, 1.0, 0.6),
        ] {
            let (mid, side) = ((l + r) / 2.0, (l - r) / 2.0);
            let (pan, width) = place(l * l, r * r, mid * mid, side * side);
            assert!((pan - expected).abs() < 1e-3, "l {l}, r {r}: pan {pan}");
            assert!(width < 1e-3, "l {l}, r {r}: width {width}");
        }
    }

    #[test]
    fn unrelated_channels_are_wide_and_centered() {
        // Two unrelated sounds of the same power: mid and side share it equally.
        let (pan, width) = place(1.0, 1.0, 0.5, 0.5);
        assert_eq!(pan, 0.0);
        assert!((width - 1.0).abs() < 1e-3);
    }

    #[test]
    fn silence_is_nowhere() {
        assert_eq!(place(0.0, 0.0, 0.0, 0.0), (0.0, 0.0));
    }
}

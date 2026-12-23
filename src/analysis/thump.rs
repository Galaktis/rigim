//! A kick heard in the samples themselves: the signal under `CUTOFF_HZ`, and how fast its
//! envelope rises.
//!
//! The spectrum's bins are ~23 Hz wide and its kick needs the beater's click (`voices`): a sub
//! kick with a soft attack, one long sine near 50 Hz, has none and was missed. Its envelope
//! still jumps within a hop, which a bass note fading in does not.

use std::f32::consts::PI;

/// The thump is what is left under this.
const CUTOFF_HZ: f32 = 120.0;
/// The two sections of a fourth-order Butterworth low-pass.
const SECTION_Q: [f32; 2] = [0.541_196, 1.306_563];
/// The envelope follows peaks at once and falls this fast after (it bridges the zero
/// crossings of a 35 Hz sine).
const RELEASE_SECONDS: f32 = 0.02;
/// A thump is a rise, from one hop to the next, of this share of the envelope's recent peak.
const RISE_SHARE: f32 = 0.5;
/// The recent peak falls this fast (the voices' references fall as slowly).
const REFERENCE_FALL_DB_PER_SECOND: f32 = 1.5;
/// The low end must be a real part of the mix: its peak at least this share of the whole
/// signal's.
const MIN_SHARE_OF_MIX: f32 = 0.25;

#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn low_pass(hz: f32, q: f32, rate: f32) -> Self {
        let w = 2.0 * PI * hz / rate;
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        let b1 = (1.0 - w.cos()) / a0;
        Self {
            b: [b1 / 2.0, b1, b1 / 2.0],
            a: [-2.0 * w.cos() / a0, (1.0 - alpha) / a0],
            z: [0.0; 2],
        }
    }

    /// Transposed direct form II.
    fn step(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

pub struct Thump {
    sections: [Biquad; 2],
    release: f32,
    envelope: f32,
    /// The envelope's peak within the hop being filled, and the last hop's.
    peak: f32,
    previous: f32,
    /// The whole signal's peak within the hop being filled.
    mix_peak: f32,
    reference: f32,
    mix_reference: f32,
}

impl Thump {
    pub fn new(rate: f32) -> Self {
        Self {
            sections: SECTION_Q.map(|q| Biquad::low_pass(CUTOFF_HZ, q, rate)),
            release: (-1.0 / (RELEASE_SECONDS * rate)).exp(),
            envelope: 0.0,
            peak: 0.0,
            previous: 0.0,
            mix_peak: 0.0,
            reference: 0.0,
            mix_reference: 0.0,
        }
    }

    /// One sample, at the analysis's rate.
    pub fn push(&mut self, sample: f32) {
        let low = self
            .sections
            .iter_mut()
            .fold(sample, |x, section| section.step(x));
        self.envelope = (self.envelope * self.release).max(low.abs());
        self.peak = self.peak.max(self.envelope);
        self.mix_peak = self.mix_peak.max(sample.abs());
    }

    /// Ends a hop: whether a thump started in it.
    pub fn hop(&mut self, dt: f32, silent: bool) -> bool {
        let fall = 10f32.powf(-REFERENCE_FALL_DB_PER_SECOND * dt / 20.0);
        self.reference = (self.reference * fall).max(self.peak);
        self.mix_reference = (self.mix_reference * fall).max(self.mix_peak);
        let rise = self.peak - self.previous;
        let hit = !silent
            && rise >= RISE_SHARE * self.reference
            && self.reference >= MIN_SHARE_OF_MIX * self.mix_reference;
        self.previous = self.peak;
        self.peak = self.envelope;
        self.mix_peak = 0.0;
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    const HOP: usize = 512;

    /// Thumps counted over a signal.
    fn thumps(signal: impl Iterator<Item = f32>) -> usize {
        let mut thump = Thump::new(RATE);
        let mut count = 0;
        for (i, sample) in signal.enumerate() {
            thump.push(sample);
            if (i + 1) % HOP == 0 {
                count += thump.hop(HOP as f32 / RATE, false) as usize;
            }
        }
        count
    }

    fn sine(hz: f32, t: f32) -> f32 {
        (2.0 * PI * hz * t).sin()
    }

    #[test]
    fn a_soft_sub_kick_is_a_thump() {
        // Twice a second for ten seconds: a 50 Hz sine dying in 0.3 s, no click.
        let kicks = (0..RATE as usize * 10).map(|i| {
            let t = (i as f32 / RATE) % 0.5;
            0.6 * sine(50.0, t) * (-t / 0.3).exp() * (t / 0.002).min(1.0)
        });
        let count = thumps(kicks);
        assert!((19..=20).contains(&count), "{count} thumps for 20 kicks");
    }

    #[test]
    fn a_held_or_fading_in_bass_note_is_not() {
        let held = (0..RATE as usize * 5).map(|i| 0.5 * sine(55.0, i as f32 / RATE));
        // (The very first samples rise from nothing.)
        assert!(thumps(held) <= 1);
        let notes = (0..RATE as usize * 10).map(|i| {
            let t = (i as f32 / RATE) % 1.0;
            0.5 * sine(55.0, t) * (-t / 2.0).exp() * (t / 0.05).min(1.0)
        });
        // (The first note rises from nothing, against no recent peak.)
        let count = thumps(notes);
        assert!(count <= 2, "{count} thumps for 10 notes");
    }

    #[test]
    fn hats_alone_are_not() {
        let hats = (0..RATE as usize * 5).map(|i| {
            let t = (i as f32 / RATE) % 0.25;
            0.5 * sine(7_000.0, t) * (-t / 0.01).exp()
        });
        assert_eq!(thumps(hats), 0);
    }
}

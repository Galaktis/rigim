//! Brings every stream to the rate the analysis is tuned for.
//!
//! The window, the hop and every constant counted in bins or hops assume 44.1–48 kHz. A sound
//! card set to 96 or 192 kHz would halve or quarter the window (11 ms at 192 kHz): the bass
//! loses its resolution, notes look like attacks, and the same song gives three times the
//! hits. A 16 kHz headset microphone would stretch it to 128 ms and the visuals would lag. So
//! faster streams are low-passed and thinned to one sample in `down`, and slower ones get
//! `up` samples for one, on the analysis thread (never in the audio callback).

/// The rate the analysis is tuned for: fast streams are thinned to the nearest whole fraction.
const TARGET_RATE: f32 = 48_000.0;
/// Slow streams are multiplied to the highest whole multiple under this.
const UP_BELOW_RATE: f32 = 52_000.0;
/// Down from 384 kHz at most, up from 8 kHz at least.
const MAX_DOWN: usize = 8;
const MAX_UP: usize = 6;
/// The low-pass keeps what is below this share of the slower rate (its Nyquist frequency is
/// 0.5).
const CUTOFF: f32 = 0.45;
/// Filter length per unit of the factor: the roll-off spans about 0.17 of the slower rate, so
/// what folds back (or the copies that multiplying makes) stays out of what is analysed.
const TAPS_PER_FACTOR: usize = 32;

/// One rate in, another out: `up` samples for each one pushed, or one for every `down` (one
/// of the two is 1), through a windowed-sinc low-pass.
pub struct Resampler {
    up: usize,
    down: usize,
    taps: Vec<f32>,
    /// The latest samples pushed (a ring): as many as the filter spans.
    history: Vec<f32>,
    next: usize,
    /// Samples since the last one kept, when thinning.
    since: usize,
    out: [f32; MAX_UP],
}

impl Resampler {
    pub fn new(sample_rate: f32) -> Self {
        let down = ((sample_rate / TARGET_RATE).round() as usize).clamp(1, MAX_DOWN);
        let up = if down == 1 {
            ((UP_BELOW_RATE / sample_rate) as usize).clamp(1, MAX_UP)
        } else {
            1
        };
        let factor = up.max(down);
        let len = TAPS_PER_FACTOR * factor + 1;
        let middle = (len - 1) as f32 / 2.0;
        // Cycles per sample of the faster rate.
        let cutoff = CUTOFF / factor as f32;
        let mut taps: Vec<f32> = (0..len)
            .map(|n| {
                let x = n as f32 - middle;
                let sinc = if x == 0.0 {
                    2.0 * cutoff
                } else {
                    (std::f32::consts::TAU * cutoff * x).sin() / (std::f32::consts::PI * x)
                };
                let phase = std::f32::consts::TAU * n as f32 / (len - 1) as f32;
                // A Blackman window: side lobes 58 dB down.
                sinc * (0.42 - 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos())
            })
            .collect();
        // Unit gain; multiplying spreads each sample over `up` outputs, hence the factor.
        let sum: f32 = taps.iter().sum();
        for tap in &mut taps {
            *tap *= up as f32 / sum;
        }
        Self {
            up,
            down,
            history: vec![0.0; if up > 1 { TAPS_PER_FACTOR + 1 } else { len }],
            taps,
            next: 0,
            since: 0,
            out: [0.0; MAX_UP],
        }
    }

    /// The rate that comes out for `sample_rate` in.
    pub fn output_rate(&self, sample_rate: f32) -> f32 {
        sample_rate * self.up as f32 / self.down as f32
    }

    /// Takes a sample and returns how many came out (0 to `MAX_UP`): read them with `output`.
    pub fn push(&mut self, sample: f32) -> usize {
        if self.up == 1 && self.down == 1 {
            self.out[0] = sample;
            return 1;
        }
        self.history[self.next] = sample;
        self.next = (self.next + 1) % self.history.len();
        if self.up > 1 {
            // Output `p` of this sample: the taps `p, p + up, …` over the samples, newest first.
            let len = self.history.len();
            for p in 0..self.up {
                let taps = self.taps.iter().skip(p).step_by(self.up);
                self.out[p] = taps
                    .enumerate()
                    .map(|(k, tap)| tap * self.history[(self.next + len - 1 - k) % len])
                    .sum();
            }
            return self.up;
        }
        self.since += 1;
        if self.since < self.down {
            return 0;
        }
        self.since = 0;
        // Oldest first: from `next` to the end, then from the start (the filter is symmetric,
        // so its direction doesn't matter).
        let (newer, older) = self.history.split_at(self.next);
        let (for_older, for_newer) = self.taps.split_at(older.len());
        let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
        self.out[0] = dot(older, for_older) + dot(newer, for_newer);
        1
    }

    /// The `k`-th sample the last `push` gave.
    pub fn output(&self, k: usize) -> f32 {
        self.out[k]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAU: f32 = std::f32::consts::TAU;

    /// A second of a sine of `hz` sampled at `rate`, through the resampler.
    fn resampled(rate: f32, hz: f32) -> (Vec<f32>, f32) {
        let mut resampler = Resampler::new(rate);
        let mut out = Vec::new();
        for i in 0..rate as usize {
            let produced = resampler.push((TAU * hz * i as f32 / rate).sin());
            out.extend((0..produced).map(|k| resampler.output(k)));
        }
        (out, resampler.output_rate(rate))
    }

    /// The amplitude of the `hz` component of `signal` (skipping the filter's fill).
    fn amplitude(signal: &[f32], rate: f32, hz: f32) -> f32 {
        let settled = &signal[signal.len() / 4..];
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, &s) in settled.iter().enumerate() {
            let phase = (TAU * hz * i as f32 / rate) as f64;
            re += s as f64 * phase.cos();
            im += s as f64 * phase.sin();
        }
        (2.0 * (re * re + im * im).sqrt() / settled.len() as f64) as f32
    }

    #[test]
    fn usual_rates_pass_untouched() {
        for rate in [32_000.0, 44_100.0, 48_000.0] {
            let mut resampler = Resampler::new(rate);
            assert_eq!(resampler.output_rate(rate), rate);
            assert_eq!(resampler.push(0.25), 1);
            assert_eq!(resampler.output(0), 0.25);
        }
    }

    #[test]
    fn every_rate_comes_out_near_48_khz() {
        for (rate, expected) in [
            (8_000.0, 48_000.0),
            (11_025.0, 44_100.0),
            (16_000.0, 48_000.0),
            (22_050.0, 44_100.0),
            (24_000.0, 48_000.0),
            (88_200.0, 44_100.0),
            (96_000.0, 48_000.0),
            (176_400.0, 44_100.0),
            (192_000.0, 48_000.0),
            (384_000.0, 48_000.0),
        ] {
            let mut resampler = Resampler::new(rate);
            assert_eq!(resampler.output_rate(rate), expected, "from {rate}");
            let out: usize = (0..rate as usize).map(|_| resampler.push(0.0)).sum();
            assert_eq!(out, expected as usize, "from {rate}");
        }
    }

    #[test]
    fn thinning_keeps_what_is_heard_and_drops_what_would_fold_back() {
        for rate in [96_000.0, 192_000.0] {
            for hz in [50.0, 1_000.0, 10_000.0, 16_000.0] {
                let (out, new_rate) = resampled(rate, hz);
                let level = amplitude(&out, new_rate, hz);
                assert!((level - 1.0).abs() < 0.03, "{hz} Hz at {rate}: {level}");
            }
            // Above the new Nyquist frequency: 30 kHz would come back as 18 kHz.
            for (hz, folded) in [(30_000.0, 18_000.0), (38_000.0, 10_000.0)] {
                let (out, new_rate) = resampled(rate, hz);
                let level = amplitude(&out, new_rate, folded);
                assert!(level < 0.01, "{hz} Hz at {rate}: {level} at {folded} Hz");
            }
        }
    }

    #[test]
    fn multiplying_keeps_the_sound_and_adds_no_copy() {
        // 16 kHz to 48 kHz: a 3 kHz tone stays, its copies at 13 and 19 kHz are filtered out.
        let (out, new_rate) = resampled(16_000.0, 3_000.0);
        assert_eq!(new_rate, 48_000.0);
        let level = amplitude(&out, new_rate, 3_000.0);
        assert!((level - 1.0).abs() < 0.03, "3 kHz: {level}");
        for copy in [13_000.0, 19_000.0] {
            let level = amplitude(&out, new_rate, copy);
            assert!(level < 0.01, "a copy at {copy} Hz: {level}");
        }
    }
}

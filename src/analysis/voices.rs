//! Voices: the mix split into five instruments-ish (kick, snare, hats, bass line, melody), so
//! visuals can show which ones play and when one comes in.
//!
//! A causal harmonic/percussive split (after Fitzgerald, "Harmonic/Percussive Separation using
//! Median Filtering", DAFx 2010): a sustained note is steady over time, so the median of each
//! bin over the last few hops estimates the harmonic part; an attack is spread over frequency,
//! so the median across neighbouring bins estimates the percussive part. Soft masks from those
//! two share each bin out, and each voice sums its share over its frequency range.
//!
//! Each voice's level is normalized against its own recent peak (so a quiet hi-hat still
//! shows), but never against less than the loudest voice minus `RANGE_BELOW_LOUDEST_DB` (so a
//! voice that isn't there doesn't light up from leakage).

/// Hops of history for the harmonic median (~140 ms at 48 kHz): longer is cleaner, but a new
/// note takes half of it to count as harmonic.
const HARMONIC_HOPS: usize = 13;
/// Half-width of the percussive median across bins (±190 Hz at 48 kHz): a kick's swept thump
/// covers that, a bass note's few bins don't.
const PERCUSSIVE_HALF_WIDTH: usize = 8;
/// The voices only look up to here (above is mostly air and codec noise).
const TOP_HZ: f32 = 16_000.0;

/// Levels map the `DYNAMIC_DB` below a voice's reference to `0..1`.
const DYNAMIC_DB: f32 = 24.0;
/// The reference follows a voice's peaks up at once and falls this fast after.
const REFERENCE_FALL_DB_PER_SECOND: f32 = 1.5;
/// A voice this far below the loudest one reads 0.
const RANGE_BELOW_LOUDEST_DB: f32 = 30.0;

/// A hit is a rise of at least `MIN_RISE_DB` over a voice's level a few hops ago (and twice
/// its usual rise), while it is loud enough to matter.
const MIN_RISE_DB: f32 = 6.0;
const RISE_FACTOR: f32 = 2.0;
/// How fast the usual rise is learned (seconds).
const RISE_MEMORY_SECONDS: f32 = 1.0;
const HIT_MIN_LEVEL: f32 = 0.35;
const HIT_MIN_INTERVAL_SECONDS: f32 = 0.08;
/// A drum hit also needs an attack across the whole spectrum (the onset detector's) within
/// this many hops.
const ATTACK_WITHIN_HOPS: u32 = 3;
/// A kick is a thump *and* the beater's click: percussive energy between these rising by
/// `CLICK_RISE_DB` at least. A bass note starting rises in the kick's range, but clicks not.
/// (A kick whose click is too faint is heard in the samples instead: `thump`.)
const CLICK_LOW_HZ: f32 = 1_000.0;
const CLICK_HIGH_HZ: f32 = 8_000.0;
const CLICK_RISE_DB: f32 = 3.0;
/// The longest look-back of a rise, in hops.
const RISE_HISTORY: usize = 8;

pub const VOICE_COUNT: usize = 5;
pub const KICK: usize = 0;
pub const SNARE: usize = 1;
pub const HATS: usize = 2;

/// Kick, snare, hats, bass line, melody.
struct VoiceSpec {
    low_hz: f32,
    high_hz: f32,
    percussive: bool,
    /// A hit rises over this many hops: one hop for drums, more for notes (the harmonic
    /// median takes a while to accept a new note).
    rise_hops: usize,
}

const VOICES: [VoiceSpec; VOICE_COUNT] = [
    // Kick: the thump under 150 Hz.
    VoiceSpec {
        low_hz: 35.0,
        high_hz: 150.0,
        percussive: true,
        rise_hops: 3,
    },
    // Snare, claps, toms: the body and crack.
    VoiceSpec {
        low_hz: 150.0,
        high_hz: 5_000.0,
        percussive: true,
        rise_hops: 3,
    },
    // Hi-hats, cymbals, shakers.
    VoiceSpec {
        low_hz: 5_000.0,
        high_hz: TOP_HZ,
        percussive: true,
        rise_hops: 3,
    },
    // Bass line: sustained notes under 250 Hz.
    VoiceSpec {
        low_hz: 35.0,
        high_hz: 250.0,
        percussive: false,
        rise_hops: 8,
    },
    // Melody: voice, leads, chords.
    VoiceSpec {
        low_hz: 250.0,
        high_hz: 5_000.0,
        percussive: false,
        rise_hops: 8,
    },
];

/// One voice right now.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Voice {
    /// How loud it is, `0..1`.
    pub level: f32,
    /// Hits so far (drum hits, new notes): compare counts to catch each.
    pub hits: u64,
    /// Where its energy sits in its range, `0..1` (low to high, log scale): the pitch of a bass
    /// line or melody, the brightness of a drum.
    pub pitch: f32,
}

struct State {
    /// The bins of its range (`first..end`); none when the stream's rate is too low to hold
    /// it (hi-hats from an 8 kHz microphone): the voice then stays at zero.
    first: usize,
    end: usize,
    reference: f32,
    /// Recent levels in dB (a ring), for the rise.
    recent: [f32; RISE_HISTORY],
    next: usize,
    usual_rise: f32,
    above: bool,
    since_hit: f32,
    voice: Voice,
}

pub struct Voices {
    bins: usize,
    /// `HARMONIC_HOPS × bins` magnitudes (a ring of hops).
    history: Vec<f32>,
    next: usize,
    magnitudes: Vec<f32>,
    harmonic: Vec<f32>,
    percussive: Vec<f32>,
    /// log2 of each bin's frequency (for the pitch).
    octave: Vec<f32>,
    scratch: Vec<f32>,
    states: [State; VOICE_COUNT],
    since_attack: u32,
    /// The same for the snare's and the hats' own ranges.
    since_range_attack: [u32; 2],
    click: std::ops::Range<usize>,
    /// The click's recent levels in dB (a ring).
    click_recent: [f32; RISE_HISTORY],
    click_next: usize,
}

impl Voices {
    /// `bins`: the power spectrum's length; `bin_hz`: its resolution.
    pub fn new(bins: usize, bin_hz: f32) -> Self {
        let bins = bins.min((TOP_HZ / bin_hz).ceil() as usize + 1);
        let bin = |hz: f32| ((hz / bin_hz).round() as usize).clamp(1, bins);
        let states = std::array::from_fn(|i| {
            let spec = &VOICES[i];
            let first = bin(spec.low_hz);
            State {
                first,
                // Nothing of the range under the top bin: an empty range.
                end: if first >= bins {
                    first
                } else {
                    bin(spec.high_hz).max(first + 1)
                },
                reference: f32::NEG_INFINITY,
                recent: [f32::NEG_INFINITY; RISE_HISTORY],
                next: 0,
                usual_rise: 0.0,
                above: false,
                since_hit: f32::INFINITY,
                voice: Voice::default(),
            }
        });
        Self {
            bins,
            history: vec![0.0; HARMONIC_HOPS * bins],
            next: 0,
            magnitudes: vec![0.0; bins],
            harmonic: vec![0.0; bins],
            percussive: vec![0.0; bins],
            octave: (0..bins)
                .map(|k| (k.max(1) as f32 * bin_hz).log2())
                .collect(),
            scratch: vec![0.0; HARMONIC_HOPS.max(2 * PERCUSSIVE_HALF_WIDTH + 1)],
            states,
            since_attack: u32::MAX,
            since_range_attack: [u32::MAX; 2],
            click: bin(CLICK_LOW_HZ)..bin(CLICK_HIGH_HZ),
            click_recent: [f32::NEG_INFINITY; RISE_HISTORY],
            click_next: 0,
        }
    }

    /// The harmonic part of the last hop's spectrum (held notes, not drums): a magnitude per
    /// bin, up to `TOP_HZ`.
    pub fn harmonic(&self) -> &[f32] {
        &self.harmonic
    }

    /// One hop: `power` is the spectrum's power per bin, `attack` whether the onset detector
    /// hears an attack, `range_attacks` whether it hears one in the snare's range and in the
    /// hats', `thump` whether the low end's envelope jumped (`thump`).
    pub fn process(
        &mut self,
        power: &[f32],
        attack: bool,
        range_attacks: [bool; 2],
        thump: bool,
        dt: f32,
        silent: bool,
    ) -> [Voice; VOICE_COUNT] {
        self.since_attack = if attack {
            0
        } else {
            self.since_attack.saturating_add(1)
        };
        // A drum's attack: the whole spectrum's, or for the snare and the hats their own
        // range's (a hat under a loud pad).
        let mut attacked = [self.since_attack <= ATTACK_WITHIN_HOPS; 3];
        for (r, since) in self.since_range_attack.iter_mut().enumerate() {
            *since = if range_attacks[r] {
                0
            } else {
                since.saturating_add(1)
            };
            attacked[SNARE + r] |= *since <= ATTACK_WITHIN_HOPS;
        }
        let bins = self.bins.min(power.len());
        for (m, &p) in self.magnitudes.iter_mut().zip(&power[..bins]) {
            *m = p.sqrt();
        }
        let row = self.next * self.bins;
        self.history[row..row + bins].copy_from_slice(&self.magnitudes[..bins]);
        self.next = (self.next + 1) % HARMONIC_HOPS;
        self.split(bins);

        let mut energies = [0.0f32; VOICE_COUNT];
        let mut pitches = [0.0f32; VOICE_COUNT];
        for (i, state) in self.states.iter().enumerate() {
            let part = if VOICES[i].percussive {
                &self.percussive
            } else {
                &self.harmonic
            };
            let (mut energy, mut weighted) = (0.0, 0.0);
            for k in state.first..state.end.min(bins) {
                let e = part[k] * part[k];
                energy += e;
                weighted += e * self.octave[k];
            }
            energies[i] = energy;
            if state.end <= state.first {
                continue;
            }
            let (lo, hi) = (self.octave[state.first], self.octave[state.end - 1]);
            pitches[i] = if energy > 0.0 && hi > lo {
                ((weighted / energy - lo) / (hi - lo)).clamp(0.0, 1.0)
            } else {
                0.0
            };
        }

        let click: f32 = self.percussive[self.click.clone()]
            .iter()
            .map(|p| p * p)
            .sum();
        let click = 10.0 * (click + 1e-12).log10();
        let before = (1..=3)
            .map(|j| self.click_recent[(self.click_next + RISE_HISTORY - j) % RISE_HISTORY])
            .fold(f32::INFINITY, f32::min);
        self.click_recent[self.click_next] = click;
        self.click_next = (self.click_next + 1) % RISE_HISTORY;

        let db: [f32; VOICE_COUNT] = std::array::from_fn(|i| 10.0 * (energies[i] + 1e-12).log10());
        if !silent {
            for (state, &db) in self.states.iter_mut().zip(&db) {
                state.reference = (state.reference - REFERENCE_FALL_DB_PER_SECOND * dt).max(db);
            }
        }
        let loudest = self
            .states
            .iter()
            .map(|s| s.reference)
            .fold(f32::NEG_INFINITY, f32::max);
        // Loud enough to be a beater, not leakage, and rising.
        let clicked = before.is_finite()
            && click - before >= CLICK_RISE_DB
            && click >= loudest - RANGE_BELOW_LOUDEST_DB;
        let memory = 1.0 - (-dt / RISE_MEMORY_SECONDS).exp();
        for (i, state) in self.states.iter_mut().enumerate() {
            let reference = state.reference.max(loudest - RANGE_BELOW_LOUDEST_DB);
            let level = if silent || !reference.is_finite() {
                0.0
            } else {
                ((db[i] - (reference - DYNAMIC_DB)) / DYNAMIC_DB).clamp(0.0, 1.0)
            };
            // The rise over the last `rise_hops` hops: from their quietest.
            let back = VOICES[i].rise_hops.min(RISE_HISTORY);
            let before = (1..=back)
                .map(|j| state.recent[(state.next + RISE_HISTORY - j) % RISE_HISTORY])
                .fold(f32::INFINITY, f32::min);
            state.recent[state.next] = db[i];
            state.next = (state.next + 1) % RISE_HISTORY;
            let rise = if before.is_finite() {
                (db[i] - before).max(0.0)
            } else {
                0.0
            };
            let threshold = MIN_RISE_DB.max(state.usual_rise * RISE_FACTOR);
            state.usual_rise += (rise - state.usual_rise) * memory;
            state.since_hit += dt;
            let over = rise > threshold
                && level >= HIT_MIN_LEVEL
                && (!VOICES[i].percussive || attacked[i])
                && (clicked || i != KICK)
                // A kick with no click to hear: the low end jumps, on an attack (a bass note
                // coming in jumps too, mostly without one).
                || i == KICK && thump && attacked[KICK];
            if over && !state.above && state.since_hit >= HIT_MIN_INTERVAL_SECONDS {
                state.voice.hits += 1;
                state.since_hit = 0.0;
            }
            state.above = over;
            state.voice.level = level;
            state.voice.pitch = pitches[i];
        }
        std::array::from_fn(|i| self.states[i].voice)
    }

    /// Splits this hop's magnitudes into harmonic and percussive parts (soft masks).
    fn split(&mut self, bins: usize) {
        for k in 0..bins {
            for (h, slot) in self.scratch[..HARMONIC_HOPS].iter_mut().enumerate() {
                *slot = self.history[h * self.bins + k];
            }
            let harmonic = median(&mut self.scratch[..HARMONIC_HOPS]);
            let half = PERCUSSIVE_HALF_WIDTH;
            let (lo, hi) = (k.saturating_sub(half), (k + half + 1).min(bins));
            let width = hi - lo;
            self.scratch[..width].copy_from_slice(&self.magnitudes[lo..hi]);
            let percussive = median(&mut self.scratch[..width]);
            let (h2, p2) = (harmonic * harmonic, percussive * percussive);
            let total = h2 + p2;
            let m = self.magnitudes[k];
            if total > 0.0 {
                self.harmonic[k] = m * h2 / total;
                self.percussive[k] = m * p2 / total;
            } else {
                self.harmonic[k] = 0.0;
                self.percussive[k] = 0.0;
            }
        }
    }
}

fn median(values: &mut [f32]) -> f32 {
    let mid = values.len() / 2;
    *values.select_nth_unstable_by(mid, f32::total_cmp).1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_ranges_are_sane() {
        let voices = Voices::new(1025, 48_000.0 / 2048.0);
        for s in &voices.states {
            assert!(s.first < s.end && s.end <= voices.bins);
        }
    }

    #[test]
    fn a_voice_above_the_streams_reach_stays_silent() {
        // 8 kHz (a telephone-grade microphone): nothing above 4 kHz, so no hi-hats at all.
        let bins = 1025;
        let mut voices = Voices::new(bins, 8_000.0 / 2048.0);
        let hats = &voices.states[2];
        assert_eq!(hats.first, hats.end);
        let loud = vec![1.0; bins];
        let quiet = vec![1e-6; bins];
        let mut last = [Voice::default(); VOICE_COUNT];
        for hop in 0..200 {
            let power = if hop % 20 < 2 { &loud } else { &quiet };
            last = voices.process(power, hop % 20 == 0, [false; 2], false, 0.064, false);
        }
        assert_eq!((last[2].level, last[2].hits), (0.0, 0));
        assert!(last[1].hits > 0, "the snare's range is there: {last:?}");
    }

    #[test]
    fn median_of_odd_and_even() {
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&mut [4.0, 1.0, 3.0, 2.0]), 3.0);
    }
}

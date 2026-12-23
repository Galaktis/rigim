//! Harmony: which of the twelve notes sound, the key, and chord changes.
//!
//! The harmonic part of the spectrum (the voices' split) is folded onto the twelve pitch
//! classes. Averaged over seconds it says the key (the Krumhansl-Kessler profiles: how much
//! each note belongs in a major or a minor key); over a fraction of a second, the chord (the
//! major or minor triad that fits best), whose changes are counted.
//!
//! The analysis's bins are 23 Hz wide: under about 400 Hz a bin holds more than one note, so
//! the low octaves only blur the picture and are left out. Harmonics count as notes (a C
//! also sounds a G): good enough to color by, not to transcribe with.

pub const PITCH_CLASSES: usize = 12;
/// The notes are read between these: a bin is narrower than a semitone from about 400 Hz.
const LOW_HZ: f32 = 250.0;
const HIGH_HZ: f32 = 4_000.0;
/// What sounds now follows the spectrum over this long; the key, over that long.
const NOW_SECONDS: f32 = 0.35;
const KEY_SECONDS: f32 = 15.0;
/// The key and the chord are looked for this often.
const UPDATE_SECONDS: f32 = 0.1;
/// Another key takes over when it fits this much better than the one held (correlation).
const KEY_SWITCH: f32 = 0.05;
/// A chord is called once it has fitted best for this long.
const CHORD_HOLD_SECONDS: f32 = 0.3;
/// No chord in near silence: the notes' energy against its own recent peak.
const CHORD_MIN_SHARE: f32 = 0.02;
const PEAK_FALL_PER_SECOND: f32 = 0.2;

/// How much each note belongs in a major and in a minor key, from the tonic up (Krumhansl
/// and Kessler's probe-tone ratings).
const MAJOR: [f32; PITCH_CLASSES] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR: [f32; PITCH_CLASSES] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// A root (0 = C … 11 = B) and whether the key or chord on it is minor.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Tonality {
    pub root: u8,
    pub minor: bool,
}

/// The harmony right now.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Harmony {
    /// How much each of the twelve notes sounds (C first), the strongest at 1.
    pub chroma: [f32; PITCH_CLASSES],
    /// The key, and how well the notes of the last seconds fit it (`0..1`).
    pub key: Tonality,
    pub key_confidence: f32,
    /// The chord, and chord changes so far (compare counts to catch each).
    pub chord: Tonality,
    pub chords: u64,
}

pub struct Chroma {
    /// Per bin of the range: its two nearest pitch classes and the share going to the second.
    first: usize,
    notes: Vec<(u8, u8, f32)>,
    now: [f32; PITCH_CLASSES],
    long: [f32; PITCH_CLASSES],
    peak: f32,
    since_update: f32,
    /// The chord that fits best, and for how long it has.
    candidate: Option<Tonality>,
    candidate_for: f32,
    has_chord: bool,
    state: Harmony,
}

impl Chroma {
    /// `bins`: the spectrum's length; `bin_hz`: its resolution.
    pub fn new(bins: usize, bin_hz: f32) -> Self {
        let first = (LOW_HZ / bin_hz).ceil() as usize;
        let end = ((HIGH_HZ / bin_hz) as usize).min(bins);
        let notes = (first..end.max(first))
            .map(|k| {
                // Semitones above a C (C4 is 261.63 Hz).
                let semitones = 12.0 * (k as f32 * bin_hz / 261.626).log2();
                let low = semitones.floor();
                let class = |s: f32| s.rem_euclid(12.0) as u8 % 12;
                (class(low), class(low + 1.0), semitones - low)
            })
            .collect();
        Self {
            first,
            notes,
            now: [0.0; PITCH_CLASSES],
            long: [0.0; PITCH_CLASSES],
            peak: 0.0,
            since_update: 0.0,
            candidate: None,
            candidate_for: 0.0,
            has_chord: false,
            state: Harmony::default(),
        }
    }

    /// One hop: `harmonic` is the harmonic part's magnitude per bin.
    pub fn process(&mut self, harmonic: &[f32], dt: f32, silent: bool) -> Harmony {
        if silent {
            return self.state;
        }
        let mut heard = [0.0f32; PITCH_CLASSES];
        let range = harmonic.get(self.first..).unwrap_or(&[]);
        for (&(low, high, share), &magnitude) in self.notes.iter().zip(range) {
            let power = magnitude * magnitude;
            heard[low as usize] += power * (1.0 - share);
            heard[high as usize] += power * share;
        }
        let total: f32 = heard.iter().sum();
        self.peak = (self.peak * (1.0 - PEAK_FALL_PER_SECOND * dt)).max(total);
        let quick = 1.0 - (-dt / NOW_SECONDS).exp();
        let slow = 1.0 - (-dt / KEY_SECONDS).exp();
        for c in 0..PITCH_CLASSES {
            self.now[c] += (heard[c] - self.now[c]) * quick;
            // Each moment weighs the same in the key, loud or quiet.
            if total > 0.0 {
                self.long[c] += (heard[c] / total - self.long[c]) * slow;
            }
        }
        let strongest = self.now.iter().fold(0.0f32, |m, &x| m.max(x));
        if strongest > 0.0 {
            self.state.chroma = self.now.map(|x| x / strongest);
        }

        self.since_update += dt;
        if self.since_update >= UPDATE_SECONDS {
            let elapsed = self.since_update;
            self.since_update = 0.0;
            self.find_key();
            if total >= CHORD_MIN_SHARE * self.peak {
                self.find_chord(elapsed);
            }
        }
        self.state
    }

    fn find_key(&mut self) {
        let mut best = (self.state.key, f32::MIN);
        let mut held = f32::MIN;
        for root in 0..PITCH_CLASSES as u8 {
            for (minor, profile) in [(false, &MAJOR), (true, &MINOR)] {
                let key = Tonality { root, minor };
                let fit = correlation(&self.long, profile, root as usize);
                if key == self.state.key {
                    held = fit;
                }
                if fit > best.1 {
                    best = (key, fit);
                }
            }
        }
        if best.1 > held + KEY_SWITCH {
            self.state.key = best.0;
            held = best.1;
        }
        self.state.key_confidence = held.clamp(0.0, 1.0);
    }

    /// The triad whose three notes hold the most of what sounds now.
    fn find_chord(&mut self, elapsed: f32) {
        let mut best = (Tonality::default(), f32::MIN);
        for root in 0..PITCH_CLASSES {
            for minor in [false, true] {
                let third = root + if minor { 3 } else { 4 };
                let fit = self.now[root]
                    + self.now[third % PITCH_CLASSES]
                    + self.now[(root + 7) % PITCH_CLASSES];
                if fit > best.1 {
                    let root = root as u8;
                    best = (Tonality { root, minor }, fit);
                }
            }
        }
        if self.candidate == Some(best.0) {
            self.candidate_for += elapsed;
        } else {
            self.candidate = Some(best.0);
            self.candidate_for = 0.0;
        }
        let new = !self.has_chord || best.0 != self.state.chord;
        if new && self.candidate_for >= CHORD_HOLD_SECONDS {
            // The first chord heard is not a change.
            self.state.chords += self.has_chord as u64;
            self.has_chord = true;
            self.state.chord = best.0;
        }
    }
}

/// Pearson's correlation of `chroma` with `profile` moved up to start on `root`.
fn correlation(chroma: &[f32; PITCH_CLASSES], profile: &[f32; PITCH_CLASSES], root: usize) -> f32 {
    let n = PITCH_CLASSES as f32;
    let mean_c = chroma.iter().sum::<f32>() / n;
    let mean_p = profile.iter().sum::<f32>() / n;
    let (mut both, mut c2, mut p2) = (0.0, 0.0, 0.0);
    for i in 0..PITCH_CLASSES {
        let c = chroma[(root + i) % PITCH_CLASSES] - mean_c;
        let p = profile[i] - mean_p;
        both += c * p;
        c2 += c * c;
        p2 += p * p;
    }
    if c2 > 0.0 {
        both / (c2 * p2).sqrt()
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIN_HZ: f32 = 48_000.0 / 2048.0;
    const BINS: usize = 1025;
    const DT: f32 = 512.0 / 48_000.0;

    /// The frequency of a note `semitones` above middle C.
    fn hz(semitones: i32) -> f32 {
        261.626 * 2f32.powf(semitones as f32 / 12.0)
    }

    /// A spectrum with these notes (semitones above middle C), each in the octave above too.
    fn spectrum(notes: &[i32]) -> Vec<f32> {
        let mut out = vec![0.0; BINS];
        for &note in notes {
            for octave in [0, 12] {
                out[(hz(note + octave) / BIN_HZ).round() as usize] = 1.0;
            }
        }
        out
    }

    fn play(chroma: &mut Chroma, notes: &[i32], seconds: f32) -> Harmony {
        let spectrum = spectrum(notes);
        let mut harmony = Harmony::default();
        for _ in 0..(seconds / DT) as usize {
            harmony = chroma.process(&spectrum, DT, false);
        }
        harmony
    }

    const C: [i32; 3] = [0, 4, 7];
    const F: [i32; 3] = [5, 9, 12];
    const G: [i32; 3] = [7, 11, 14];
    const A_MINOR: [i32; 3] = [9, 12, 16];

    #[test]
    fn a_chord_shows_its_notes_and_its_name() {
        let mut chroma = Chroma::new(BINS, BIN_HZ);
        let harmony = play(&mut chroma, &C, 2.0);
        for (class, &level) in harmony.chroma.iter().enumerate() {
            let in_chord = [0, 4, 7].contains(&class);
            assert_eq!(level > 0.5, in_chord, "note {class}: {level}");
        }
        let c_major = Tonality {
            root: 0,
            minor: false,
        };
        assert_eq!(harmony.chord, c_major);
        assert_eq!(harmony.chords, 0, "the first chord is not a change");
        let a_minor = play(&mut chroma, &A_MINOR, 2.0);
        assert_eq!(
            a_minor.chord,
            Tonality {
                root: 9,
                minor: true
            }
        );
        assert_eq!(a_minor.chords, 1);
    }

    #[test]
    fn chords_of_a_key_give_the_key_and_each_change_counts() {
        let mut chroma = Chroma::new(BINS, BIN_HZ);
        let mut harmony = Harmony::default();
        // C, F, G, C… for a minute: C major.
        for bar in 0..30 {
            let chord = [&C, &F, &G, &C][bar % 4];
            harmony = play(&mut chroma, chord, 2.0);
        }
        assert_eq!(
            harmony.key,
            Tonality {
                root: 0,
                minor: false
            }
        );
        assert!(harmony.key_confidence > 0.6, "{}", harmony.key_confidence);
        // C to C between bars is no change: three changes every four bars.
        assert_eq!(harmony.chords, 22);
    }

    #[test]
    fn silence_holds_the_harmony() {
        let mut chroma = Chroma::new(BINS, BIN_HZ);
        let before = play(&mut chroma, &C, 2.0);
        let silence = vec![0.0; BINS];
        assert_eq!(chroma.process(&silence, DT, true), before);
    }
}

//! The song's larger shape: build-ups, drops, and changes of section.
//!
//! All three come from half-second blocks of what the rest of the analysis already has (the
//! bands, the bass, the drums' hits), compared over a few seconds:
//!
//! - a **build-up** is drums getting denser, the sound getting brighter, or the bass falling
//!   away, against the seconds before;
//! - a **drop** is the bass and the kick coming back after the bass had fallen away;
//! - a **section** changes when the last second's spectrum is unlike the eight before it.
//!   It is known a second or so after it happens (nothing here looks ahead), and is called on
//!   the next bar line when the bars are known.

use super::BAND_COUNT;

/// Blocks are this long; the memory holds `BLOCKS` of them (12 s).
const BLOCK_SECONDS: f32 = 0.5;
const BLOCKS: usize = 24;
/// A section: the newest `AFTER` blocks against the `BEFORE` blocks preceding them.
const AFTER: usize = 2;
const BEFORE: usize = 16;
/// The spectra differ enough (the share of their sum that is not common to both)…
const SECTION_DISTANCE: f32 = 0.14;
/// …and sections are at least this far apart.
const MIN_SECTION_SECONDS: f32 = 10.0;
/// Wait for a bar line when the bar's first beat stands out at least this much.
const BAR_SURE: f32 = 0.3;
/// A build-up: the newest `RECENT` blocks against the `RECENT` before them.
const RECENT: usize = 8;
/// Drums count as denser from this many times the hits of before, fully at `DENSER_FULL`.
const DENSER_FROM: f32 = 1.25;
const DENSER_FULL: f32 = 2.0;
/// The sound's center moving up by this share of the spectrum counts as fully brighter.
const BRIGHTER_FULL: f32 = 0.08;
/// How much each sign weighs, and how fast `buildup` follows them.
const DENSER_WEIGHT: f32 = 0.4;
const BRIGHTER_WEIGHT: f32 = 0.3;
const BASS_OUT_WEIGHT: f32 = 0.5;
const BUILDUP_SECONDS: f32 = 1.0;
/// A drop needs a build-up at least this strong with the bass this far out, within the
/// last `ARMED_SECONDS`; the bass is back when it reaches this share of its usual level.
const ARMED_BUILDUP: f32 = 0.4;
const ARMED_BASS_OUT: f32 = 0.5;
const ARMED_SECONDS: f32 = 4.0;
/// Drops are at least this far apart: the bars after one are its echo, not another.
const MIN_DROP_SECONDS: f32 = 16.0;
const BASS_BACK: f32 = 0.8;

/// What one hop gives.
pub struct Heard<'a> {
    pub bands: &'a [f32; BAND_COUNT],
    pub bass: f32,
    /// The kick hit on this hop; hits of the snare and hats on this hop.
    pub kick_hit: bool,
    pub drum_hits: u32,
    pub bar_phase: f32,
    pub bar_confidence: f32,
    pub silent: bool,
}

/// Where the song is in its larger shape.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Shape {
    /// How much the music is building up, `0..1`.
    pub buildup: f32,
    /// Drops and section changes so far (compare counts to catch each).
    pub drops: u64,
    pub sections: u64,
}

#[derive(Clone, Copy)]
struct Block {
    bands: [f32; BAND_COUNT],
    bass: f32,
    /// Where the sound's weight sits in the spectrum, `0..1`.
    center: f32,
    drum_hits: f32,
}

const EMPTY: Block = Block {
    bands: [0.0; BAND_COUNT],
    bass: 0.0,
    center: 0.0,
    drum_hits: 0.0,
};

pub struct Structure {
    blocks: [Block; BLOCKS],
    /// Where the next block goes, and how many are filled.
    next: usize,
    filled: usize,
    /// The block being filled: sums, and hops so far.
    sum: Block,
    hops: u32,
    seconds: f32,
    /// What the last block said the build-up is, and how far the bass is out.
    target: f32,
    bass_out: f32,
    /// The bass's usual level (over `BEFORE` blocks).
    usual_bass: f32,
    armed_for: f32,
    since_section: f32,
    since_drop: f32,
    /// A section change waits for the bar line.
    pending: bool,
    last_bar_phase: f32,
    state: Shape,
}

impl Default for Structure {
    fn default() -> Self {
        Self {
            blocks: [EMPTY; BLOCKS],
            next: 0,
            filled: 0,
            sum: EMPTY,
            hops: 0,
            seconds: 0.0,
            target: 0.0,
            bass_out: 0.0,
            usual_bass: 0.0,
            armed_for: 0.0,
            since_section: MIN_SECTION_SECONDS,
            since_drop: MIN_DROP_SECONDS,
            pending: false,
            last_bar_phase: 0.0,
            state: Shape::default(),
        }
    }
}

impl Structure {
    /// Feeds one hop lasting `dt` seconds.
    pub fn push(&mut self, heard: &Heard, dt: f32) -> Shape {
        if heard.silent {
            // Silence is not a section: start over when the music does (the counts stay).
            let state = Shape {
                buildup: 0.0,
                ..self.state
            };
            *self = Self {
                state,
                ..Self::default()
            };
            return self.state;
        }
        self.gather(heard);
        self.seconds += dt;
        if self.seconds >= BLOCK_SECONDS {
            self.seconds -= BLOCK_SECONDS;
            self.close_block();
        }
        self.state.buildup +=
            (self.target - self.state.buildup) * (1.0 - (-dt / BUILDUP_SECONDS).exp());

        // A drop: the bass had fallen away in a build-up, and comes back with a kick.
        self.armed_for = if self.state.buildup >= ARMED_BUILDUP && self.bass_out >= ARMED_BASS_OUT {
            ARMED_SECONDS
        } else {
            (self.armed_for - dt).max(0.0)
        };
        self.since_drop += dt;
        if self.armed_for > 0.0
            && self.since_drop >= MIN_DROP_SECONDS
            && heard.kick_hit
            && heard.bass >= BASS_BACK * self.usual_bass
        {
            self.since_drop = 0.0;
            self.state.drops += 1;
            // The build-up is over: nothing more until the bass falls away again.
            self.armed_for = 0.0;
            self.bass_out = 0.0;
            self.target = 0.0;
        }

        // A section: called on the bar line when there is one to wait for.
        self.since_section += dt;
        let bar_line = heard.bar_phase < self.last_bar_phase;
        self.last_bar_phase = heard.bar_phase;
        if self.pending && (bar_line || heard.bar_confidence < BAR_SURE) {
            self.pending = false;
            self.state.sections += 1;
            self.since_section = 0.0;
        }
        self.state
    }

    fn gather(&mut self, heard: &Heard) {
        let mut weight = 0.0;
        let mut moment = 0.0;
        for (i, (sum, &band)) in self.sum.bands.iter_mut().zip(heard.bands).enumerate() {
            *sum += band;
            weight += band;
            moment += band * i as f32;
        }
        if weight > 0.0 {
            self.sum.center += moment / weight / (BAND_COUNT - 1) as f32;
        }
        self.sum.bass += heard.bass;
        self.sum.drum_hits += heard.drum_hits as f32;
        self.hops += 1;
    }

    /// Stores the block just filled and reads the memory again.
    fn close_block(&mut self) {
        let hops = self.hops.max(1) as f32;
        let mut block = self.sum;
        for band in &mut block.bands {
            *band /= hops;
        }
        block.bass /= hops;
        block.center /= hops;
        self.blocks[self.next] = block;
        self.next = (self.next + 1) % BLOCKS;
        self.filled = (self.filled + 1).min(BLOCKS);
        self.sum = EMPTY;
        self.hops = 0;

        if self.filled >= AFTER + BEFORE {
            self.usual_bass = self.mean(AFTER, BEFORE, |b| b.bass);
            let now = self.mean(0, AFTER, |b| b.bass);
            self.bass_out = if self.usual_bass > 0.0 {
                (1.0 - now / self.usual_bass).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if self.since_section >= MIN_SECTION_SECONDS && self.distance() >= SECTION_DISTANCE {
                self.pending = true;
                // Not again for this change, however long the bar line takes.
                self.since_section = 0.0;
            }
        }
        if self.filled >= 2 * RECENT {
            let hits = self.mean(0, RECENT, |b| b.drum_hits);
            let hits_before = self.mean(RECENT, RECENT, |b| b.drum_hits);
            let denser = if hits_before > 0.0 {
                let ratio = hits / hits_before;
                ((ratio - DENSER_FROM) / (DENSER_FULL - DENSER_FROM)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let center = self.mean(0, RECENT, |b| b.center);
            let center_before = self.mean(RECENT, RECENT, |b| b.center);
            let brighter = ((center - center_before) / BRIGHTER_FULL).clamp(0.0, 1.0);
            self.target = (DENSER_WEIGHT * denser
                + BRIGHTER_WEIGHT * brighter
                + BASS_OUT_WEIGHT * self.bass_out)
                .clamp(0.0, 1.0);
        }
    }

    /// The block `back` blocks ago (0: the newest).
    fn block(&self, back: usize) -> &Block {
        &self.blocks[(self.next + BLOCKS - 1 - back) % BLOCKS]
    }

    /// The mean of `value` over `count` blocks, the newest of them `skip` blocks ago.
    fn mean(&self, skip: usize, count: usize, value: impl Fn(&Block) -> f32) -> f32 {
        (skip..skip + count)
            .map(|back| value(self.block(back)))
            .sum::<f32>()
            / count as f32
    }

    /// How unlike the newest `AFTER` blocks' spectrum is from the `BEFORE` blocks before
    /// them: the share of the two spectra's sum that they do not have in common, `0..1`.
    fn distance(&self) -> f32 {
        let mut apart = 0.0;
        let mut total = 0.0;
        for band in 0..BAND_COUNT {
            let after = self.mean(0, AFTER, |b| b.bands[band]);
            let before = self.mean(AFTER, BEFORE, |b| b.bands[band]);
            apart += (after - before).abs();
            total += after + before;
        }
        if total > 0.0 { apart / total } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.01;

    /// A spectrum with its weight around band `center`.
    fn spectrum(center: usize) -> [f32; BAND_COUNT] {
        std::array::from_fn(|i| if i.abs_diff(center) < 8 { 0.6 } else { 0.05 })
    }

    /// Feeds `seconds` of a steady sound with a kick and a drum hit on every beat (120 BPM).
    fn play(
        structure: &mut Structure,
        seconds: f32,
        bands: &[f32; BAND_COUNT],
        bass: f32,
        hits_per_beat: u32,
    ) -> Shape {
        let mut shape = Shape::default();
        for hop in 0..(seconds / DT) as u32 {
            let slot = hop % 50;
            let every = 50 / hits_per_beat.max(1);
            let heard = Heard {
                bands,
                bass,
                kick_hit: slot == 0 && bass > 0.1,
                drum_hits: (hits_per_beat > 0 && slot % every == 0) as u32,
                bar_phase: 0.0,
                bar_confidence: 0.0,
                silent: false,
            };
            shape = structure.push(&heard, DT);
        }
        shape
    }

    #[test]
    fn a_steady_song_has_no_event() {
        let mut structure = Structure::default();
        let shape = play(&mut structure, 60.0, &spectrum(20), 0.5, 1);
        assert_eq!((shape.drops, shape.sections), (0, 0));
        assert!(shape.buildup < 0.05, "buildup {}", shape.buildup);
    }

    #[test]
    fn another_sound_is_another_section_once() {
        let mut structure = Structure::default();
        play(&mut structure, 20.0, &spectrum(15), 0.5, 1);
        let soon = play(&mut structure, 2.0, &spectrum(40), 0.5, 1);
        assert_eq!(soon.sections, 1, "within two seconds");
        let later = play(&mut structure, 30.0, &spectrum(40), 0.5, 1);
        assert_eq!(later.sections, 1);
    }

    #[test]
    fn a_section_waits_for_the_bar_line() {
        let mut structure = Structure::default();
        let bands = spectrum(40);
        let mut heard = Heard {
            bands: &spectrum(15),
            bass: 0.5,
            kick_hit: false,
            drum_hits: 0,
            bar_phase: 0.2,
            bar_confidence: 1.0,
            silent: false,
        };
        for _ in 0..2000 {
            structure.push(&heard, DT);
        }
        heard.bands = &bands;
        let mut shape = Shape::default();
        for _ in 0..300 {
            shape = structure.push(&heard, DT);
        }
        assert_eq!(shape.sections, 0, "no bar line yet");
        heard.bar_phase = 0.0;
        assert_eq!(structure.push(&heard, DT).sections, 1);
    }

    #[test]
    fn the_bass_falling_away_under_denser_drums_builds_up_then_drops() {
        let mut structure = Structure::default();
        let bands = spectrum(20);
        play(&mut structure, 20.0, &bands, 0.5, 1);
        let built = play(&mut structure, 5.0, &bands, 0.02, 4);
        assert!(built.buildup > 0.6, "buildup {}", built.buildup);
        assert_eq!(built.drops, 0);
        let dropped = play(&mut structure, 1.0, &bands, 0.6, 1);
        assert_eq!(dropped.drops, 1);
        let after = play(&mut structure, 20.0, &bands, 0.6, 1);
        assert_eq!(after.drops, 1);
        assert!(after.buildup < 0.1, "buildup {}", after.buildup);
    }

    #[test]
    fn silence_starts_over_but_keeps_the_counts() {
        let mut structure = Structure::default();
        play(&mut structure, 20.0, &spectrum(15), 0.5, 1);
        let before = play(&mut structure, 3.0, &spectrum(40), 0.5, 1);
        let heard = Heard {
            bands: &[0.0; BAND_COUNT],
            bass: 0.0,
            kick_hit: false,
            drum_hits: 0,
            bar_phase: 0.0,
            bar_confidence: 0.0,
            silent: true,
        };
        let shape = structure.push(&heard, DT);
        assert_eq!(shape.sections, before.sections);
        assert_eq!(shape.buildup, 0.0);
        // The music coming back is not a change of section by itself.
        let back = play(&mut structure, 6.0, &spectrum(15), 0.5, 1);
        assert_eq!(back.sections, before.sections);
    }
}

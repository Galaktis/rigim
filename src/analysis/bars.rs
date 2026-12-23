//! Bars and the kick to come, from the beats and the kick drum.
//!
//! Music in four has a first beat that weighs more than the others, usually by its kick. The
//! kick's level near each beat is remembered per beat of four; the heaviest is taken as the
//! bar's first. Music with the same kick on every beat has no heaviest one: the confidence
//! says so, and bar-driven visuals should fade with it.
//!
//! The same memory says whether a kick is due on the next beat (it fell on the last few, or
//! on this beat of the last two bars), so that a visual can commit before the sound.

use super::tempo::Beat;

/// Beats to a bar. Rigim assumes four: most of what it will hear.
pub const BEATS_PER_BAR: usize = 4;
/// A sound within this share of a beat's period, either side of the beat, belongs to it.
const NEAR_BEAT: f32 = 0.2;
/// Each beat's weight follows its kicks by this share per bar: about five bars of memory.
const BAR_MEMORY: f32 = 0.2;
/// Another beat becomes the first only when this much heavier than the one held.
const SWITCH_RATIO: f32 = 1.15;
/// The first beat is sure when it is this much heavier than the mean of the others (as a
/// share of its own weight), and once this many beats have been weighed.
const FULL_CONTRAST: f32 = 0.35;
const BEATS_TO_KNOW: f32 = 8.0;
/// Kicks remembered: two bars.
const KICK_MEMORY: usize = 2 * BEATS_PER_BAR;
/// A kick is only called due when the beat tracker is at least this sure (as `frame.beat`).
const SURE_FROM: f32 = 0.2;
const SURE_AT: f32 = 0.5;

/// Where the music is in its bar, and whether a kick is coming.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Meter {
    /// Position in the bar: 0 on its first beat, 1 just before the next bar's.
    pub bar_phase: f32,
    /// Bars so far.
    pub bars: u64,
    /// How much the first beat stands out, `0..1` (0: every beat weighs the same).
    pub confidence: f32,
    /// How likely a kick is on the next beat, `0..1`. Settled halfway to that beat.
    pub kick_due: f32,
}

/// With the whole song in hand, the first beat changes only when the bars after the change
/// win back this many mean kicks: a breakdown does not move it, a dropped beat does.
const KNOWN_SWITCH: f32 = 4.0;
/// How much the first beat stands out is read over this many beats either side: two bars.
const KNOWN_WINDOW: usize = 2 * BEATS_PER_BAR;

/// What was heard of the kick around one beat.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct KickAt {
    /// Its highest level near the beat.
    pub level: f32,
    /// Whether it hit there.
    pub hit: bool,
}

/// The kick around each of a song's beats (seconds, rising), from its level and hits so far
/// at the end of each hop (`hop_times`): what `Bars` gathers as the song goes.
pub fn kicks_at(beats: &[f64], hop_times: &[f64], levels: &[f32], hits: &[u64]) -> Vec<KickAt> {
    let period = |i: usize| {
        if i + 1 < beats.len() {
            beats[i + 1] - beats[i]
        } else if i > 0 {
            beats[i] - beats[i - 1]
        } else {
            0.0
        }
    };
    beats
        .iter()
        .enumerate()
        .map(|(i, &beat)| {
            let reach = NEAR_BEAT as f64 * period(i);
            let from = hop_times.partition_point(|&t| t < beat - reach);
            let to = hop_times.partition_point(|&t| t <= beat + reach);
            if from >= to {
                return KickAt::default();
            }
            let before = if from == 0 { 0 } else { hits[from - 1] };
            KickAt {
                level: levels[from..to].iter().copied().fold(0.0, f32::max),
                hit: hits[to - 1] > before,
            }
        })
        .collect()
}

/// A song's bars, found with the whole song in hand: which beat starts the bar, how much it
/// stands out, and which beats have a kick. `Bars` follows it instead of guessing.
#[derive(Clone, Debug, PartialEq)]
pub struct KnownMeter {
    /// Around each beat, the beat count modulo four that starts a bar.
    firsts: Vec<u8>,
    /// Around each beat, how much the first beat stands out, `0..1`.
    confidence: Vec<f32>,
    kicked: Vec<bool>,
}

impl KnownMeter {
    /// From the kick around each beat (the song's first beat is count 1, as `KnownBeats`
    /// counts): the sequence of first beats that gathers the most kick, changing as seldom
    /// as `KNOWN_SWITCH` says (dynamic programming over four candidates). None without beats.
    pub fn find(kicks: &[KickAt]) -> Option<Self> {
        if kicks.is_empty() {
            return None;
        }
        let class = |i: usize| (i + 1) % BEATS_PER_BAR;
        let mean = kicks.iter().map(|k| k.level).sum::<f32>() / kicks.len() as f32;
        let switch = KNOWN_SWITCH * mean;
        let mut score = [0.0f32; BEATS_PER_BAR];
        // For each beat and candidate, the candidate held on the beat before.
        let mut came_from = vec![[0u8; BEATS_PER_BAR]; kicks.len()];
        for (i, kick) in kicks.iter().enumerate() {
            let best = (0..BEATS_PER_BAR)
                .max_by(|&a, &b| score[a].total_cmp(&score[b]).then(b.cmp(&a)))
                .unwrap_or(0);
            let mut next = [0.0f32; BEATS_PER_BAR];
            for s in 0..BEATS_PER_BAR {
                let (held, from) = if score[best] - switch > score[s] {
                    (score[best] - switch, best)
                } else {
                    (score[s], s)
                };
                came_from[i][s] = from as u8;
                next[s] = held + if class(i) == s { kick.level } else { 0.0 };
            }
            score = next;
        }
        let mut state = (0..BEATS_PER_BAR)
            .max_by(|&a, &b| score[a].total_cmp(&score[b]).then(b.cmp(&a)))
            .unwrap_or(0);
        let mut firsts = vec![0u8; kicks.len()];
        for i in (0..kicks.len()).rev() {
            firsts[i] = state as u8;
            state = came_from[i][state] as usize;
        }
        let confidence = (0..kicks.len())
            .map(|i| {
                let from = i.saturating_sub(KNOWN_WINDOW);
                let to = (i + KNOWN_WINDOW + 1).min(kicks.len());
                let (mut own, mut owns, mut others, mut rest) = (0.0, 0u32, 0.0, 0u32);
                for j in from..to {
                    if class(j) == firsts[j] as usize {
                        own += kicks[j].level;
                        owns += 1;
                    } else {
                        others += kicks[j].level;
                        rest += 1;
                    }
                }
                if owns == 0 || rest == 0 || own <= 0.0 {
                    return 0.0;
                }
                let contrast = 1.0 - (others / rest as f32) / (own / owns as f32);
                (contrast / FULL_CONTRAST).clamp(0.0, 1.0)
            })
            .collect();
        Some(Self {
            firsts,
            confidence,
            kicked: kicks.iter().map(|k| k.hit).collect(),
        })
    }

    /// The song's bars: how many, and how much the first beat stands out on average.
    pub fn summary(&self) -> (usize, f32) {
        let bars = (0..self.firsts.len())
            .filter(|&i| (i + 1) % BEATS_PER_BAR == self.firsts[i] as usize)
            .count();
        let sure = self.confidence.iter().sum::<f32>() / self.confidence.len() as f32;
        (bars, sure)
    }

    /// Whether beat `count` (1 for the song's first) starts a bar.
    pub fn starts_bar(&self, count: u64) -> bool {
        let index = (count as usize)
            .saturating_sub(1)
            .min(self.firsts.len() - 1);
        count as usize % BEATS_PER_BAR == self.firsts[index] as usize
    }
}

#[derive(Default)]
pub struct Bars {
    /// The song's bars when they are known in advance: followed, not guessed.
    known: Option<KnownMeter>,
    /// How heavy the kick has been on each beat of four (by beat count modulo four).
    weights: [f32; BEATS_PER_BAR],
    weighed: u32,
    /// Which of the four is taken as the bar's first.
    first: usize,
    /// Around the beat being weighed: the kick's highest level, and whether it hit.
    near: f32,
    hit_near: bool,
    /// Whether a kick hit near each of the last beats (by beat count modulo `KICK_MEMORY`).
    kicked: [bool; KICK_MEMORY],
    last_phase: f32,
    /// The last beat weighed: a phase correction can cross the half-beat twice.
    last_weighed: Option<u64>,
    last_count: u64,
    last_hits: u64,
    state: Meter,
}

impl Bars {
    /// Feeds one hop: the beat as of now, the kick's level and its hits so far.
    pub fn push(&mut self, beat: &Beat, kick_level: f32, kick_hits: u64) -> Meter {
        if self.known.is_some() {
            return self.follow(beat);
        }
        if beat.bpm <= 0.0 {
            *self = Self {
                last_hits: kick_hits,
                ..Self::default()
            };
            return self.state;
        }
        let hit = kick_hits > self.last_hits;
        self.last_hits = kick_hits;
        if beat.phase < NEAR_BEAT || beat.phase > 1.0 - NEAR_BEAT {
            self.near = self.near.max(kick_level);
            self.hit_near |= hit;
        }
        // Halfway to the next beat, the one just passed has been heard in full.
        if beat.phase >= 0.5 && self.last_phase < 0.5 && self.last_weighed != Some(beat.count) {
            self.last_weighed = Some(beat.count);
            self.weigh(beat.count);
            self.state.kick_due = self.kick_due(beat.count + 1) * sure(beat.confidence);
        }
        self.last_phase = beat.phase;
        let position = (beat.count as usize + BEATS_PER_BAR - self.first) % BEATS_PER_BAR;
        if beat.count != self.last_count && position == 0 {
            self.state.bars += 1;
        }
        self.last_count = beat.count;
        self.state.bar_phase = (position as f32 + beat.phase) / BEATS_PER_BAR as f32;
        self.state
    }

    /// Gives the song's bars, found beforehand: they are followed from the first beat on (the
    /// beats given must be the ones they were found on).
    pub fn set_known(&mut self, known: KnownMeter) {
        *self = Self {
            known: Some(known),
            ..Self::default()
        };
    }

    /// The meter read from the known bars: `beat.count` beats of the song have passed.
    fn follow(&mut self, beat: &Beat) -> Meter {
        let Some(known) = &self.known else {
            return self.state;
        };
        let count = beat.count as usize;
        let index = count.saturating_sub(1).min(known.firsts.len() - 1);
        let first = known.firsts[index] as usize;
        let position = (count + BEATS_PER_BAR - first) % BEATS_PER_BAR;
        if beat.count != self.last_count && position == 0 {
            self.state.bars += 1;
        }
        self.last_count = beat.count;
        self.state.bar_phase = (position as f32 + beat.phase) / BEATS_PER_BAR as f32;
        // No bars outside the song's beats (its silent start and end).
        self.state.confidence = known.confidence[index] * beat.confidence;
        // As when guessing, the talk turns to the next beat halfway to it. (Beat `count + 1`
        // is the next; the list starts at the song's first beat, count 1.)
        let about = if beat.phase >= 0.5 { count + 1 } else { count };
        let kicked = about >= 1 && known.kicked.get(about - 1).copied().unwrap_or(false);
        self.state.kick_due = kicked as u8 as f32;
        self.state
    }

    /// Takes what was heard around beat `count` into the memory, and chooses the first beat.
    fn weigh(&mut self, count: u64) {
        let slot = count as usize % BEATS_PER_BAR;
        self.weights[slot] += (self.near - self.weights[slot]) * BAR_MEMORY;
        self.kicked[count as usize % KICK_MEMORY] = self.hit_near;
        self.weighed += 1;
        self.near = 0.0;
        self.hit_near = false;

        let heaviest = (0..BEATS_PER_BAR)
            .max_by(|&a, &b| self.weights[a].total_cmp(&self.weights[b]))
            .unwrap_or(0);
        if self.weights[heaviest] > self.weights[self.first] * SWITCH_RATIO {
            self.first = heaviest;
        }
        let own = self.weights[self.first];
        let others = (self.weights.iter().sum::<f32>() - own) / (BEATS_PER_BAR - 1) as f32;
        let contrast = if own > 0.0 { 1.0 - others / own } else { 0.0 };
        let known = (self.weighed as f32 / BEATS_TO_KNOW).min(1.0);
        self.state.confidence = (contrast / FULL_CONTRAST).clamp(0.0, 1.0) * known;
    }

    /// How likely a kick is on beat `next`: whether one fell on the same beat of the last two
    /// bars (a kick on every beat, or only on some beats of each bar). Before two bars have
    /// been heard: the share of the last four beats that had one, held back.
    fn kick_due(&self, next: u64) -> f32 {
        let at = |back: usize| {
            let beat = next.saturating_sub(back as u64);
            self.kicked[beat as usize % KICK_MEMORY] as u8 as f32
        };
        if self.weighed as usize >= KICK_MEMORY {
            (at(BEATS_PER_BAR) + at(KICK_MEMORY)) / 2.0
        } else {
            let lately = (1..=BEATS_PER_BAR).map(at).sum::<f32>() / BEATS_PER_BAR as f32;
            lately * self.weighed as f32 / KICK_MEMORY as f32
        }
    }
}

fn sure(confidence: f32) -> f32 {
    let t = ((confidence - SURE_FROM) / (SURE_AT - SURE_FROM)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `beats` beats at 120 BPM in 10 ms hops; `kick(beat)` gives the kick's level on
    /// each (0: no kick). Returns the meter at every hop, with the beat's count and phase.
    fn run(beats: u64, kick: impl Fn(u64) -> f32) -> Vec<(u64, f32, Meter)> {
        let mut bars = Bars::default();
        let mut out = Vec::new();
        let mut hits = 0;
        for hop in 0..beats * 50 {
            let count = hop / 50;
            let phase = (hop % 50) as f32 / 50.0;
            let level = kick(count);
            // The kick sounds for 60 ms from the beat.
            let sounding = hop % 50 < 6 && level > 0.0;
            hits += (hop % 50 == 1 && level > 0.0) as u64;
            let beat = Beat {
                bpm: 120.0,
                phase,
                confidence: 1.0,
                count,
            };
            let meter = bars.push(&beat, if sounding { level } else { 0.0 }, hits);
            out.push((count, phase, meter));
        }
        out
    }

    #[test]
    fn the_heaviest_beat_of_four_starts_the_bar() {
        // A loud kick on beats 2, 6, 10… and softer ones between.
        let hops = run(40, |beat| if beat % 4 == 2 { 0.9 } else { 0.4 });
        let settled = &hops[hops.len() / 2..];
        for (count, phase, meter) in settled {
            let expected = (((count + 2) % 4) as f32 + phase) / 4.0;
            assert!((meter.bar_phase - expected).abs() < 1e-5);
            assert!(meter.confidence > 0.9, "confidence {}", meter.confidence);
        }
        let (first, last) = (settled[0].2.bars, settled.last().unwrap().2.bars);
        assert_eq!(last - first, 5, "bars in 20 beats");
    }

    #[test]
    fn the_same_kick_on_every_beat_has_no_first_beat() {
        let hops = run(40, |_| 0.7);
        assert!(hops.last().unwrap().2.confidence < 0.05);
    }

    #[test]
    fn a_kick_on_every_beat_is_due() {
        let hops = run(24, |_| 0.7);
        assert!(hops.last().unwrap().2.kick_due > 0.95);
        // Nothing is promised before a bar or two has been heard.
        assert!(hops[100].2.kick_due < 0.5);
    }

    #[test]
    fn a_kick_on_two_beats_of_four_is_due_on_those() {
        let hops = run(40, |beat| if beat % 2 == 0 { 0.7 } else { 0.0 });
        for (count, phase, meter) in &hops[hops.len() / 2..] {
            if *phase < 0.6 {
                continue;
            }
            // Late in beat `count`, the talk is of beat `count + 1`.
            let expected = if (count + 1) % 2 == 0 { 1.0 } else { 0.0 };
            assert!(
                (meter.kick_due - expected).abs() < 0.05,
                "before beat {}: {}",
                count + 1,
                meter.kick_due
            );
        }
    }

    #[test]
    fn no_kick_is_not_due() {
        let hops = run(24, |_| 0.0);
        assert_eq!(hops.last().unwrap().2.kick_due, 0.0);
    }

    /// The kick around `beats` beats, `level(beat)` on each (the song's first is beat 1).
    fn kicks(beats: u64, level: impl Fn(u64) -> f32) -> Vec<KickAt> {
        (1..=beats)
            .map(|beat| KickAt {
                level: level(beat),
                hit: level(beat) > 0.0,
            })
            .collect()
    }

    /// Follows `known` over its beats at 120 BPM in 10 ms hops, from half a beat before the
    /// first: the meter at every hop, with the beat's count and phase.
    fn follow(known: KnownMeter, beats: u64) -> Vec<(u64, f32, Meter)> {
        let mut bars = Bars::default();
        bars.set_known(known);
        (25..(beats + 1) * 50)
            .map(|hop| {
                let (count, phase) = (hop / 50, (hop % 50) as f32 / 50.0);
                let beat = Beat {
                    bpm: 120.0,
                    phase,
                    confidence: if count >= 1 { 1.0 } else { 0.0 },
                    count,
                };
                (count, phase, bars.push(&beat, 0.0, 0))
            })
            .collect()
    }

    #[test]
    fn known_bars_start_on_the_heaviest_beat_from_the_first_bar() {
        // The song starts on its third beat of four: beats 3, 7, 11… are the heavy ones.
        let known = KnownMeter::find(&kicks(40, |b| if b % 4 == 3 { 0.9 } else { 0.4 })).unwrap();
        assert_eq!(known.summary().0, 10);
        assert!(known.starts_bar(3) && !known.starts_bar(4));
        for (count, phase, meter) in follow(known, 40) {
            if count == 0 {
                assert_eq!(meter.confidence, 0.0, "before the song's first beat");
                continue;
            }
            let expected = (((count + 1) % 4) as f32 + phase) / 4.0;
            assert!((meter.bar_phase - expected).abs() < 1e-5, "beat {count}");
            assert!(meter.confidence > 0.9, "beat {count}: {}", meter.confidence);
            assert_eq!(meter.bars, (count + 1) / 4, "bars at beat {count}");
        }
    }

    #[test]
    fn known_bars_follow_a_dropped_beat_but_not_a_breakdown() {
        // Heavy on beats 1, 5, 9…; eight beats without any kick from 41; from 60 on the bar
        // has lost a beat: heavy on 60, 64…
        let level = |b: u64| match b {
            41..=48 => 0.0,
            b if b < 60 => [0.4, 0.9, 0.4, 0.4][(b % 4) as usize],
            b => [0.9, 0.4, 0.4, 0.4][(b % 4) as usize],
        };
        let known = KnownMeter::find(&kicks(120, level)).unwrap();
        for beat in 1..=120u64 {
            let first = if beat < 60 {
                beat % 4 == 1
            } else {
                beat % 4 == 0
            };
            // (Where the bar changes, either reading of the two bars around it will do.)
            if !(56..64).contains(&beat) {
                assert_eq!(known.starts_bar(beat), first, "beat {beat}");
            }
        }
    }

    #[test]
    fn the_same_known_kick_on_every_beat_has_no_first_beat() {
        let known = KnownMeter::find(&kicks(40, |_| 0.7)).unwrap();
        assert!(known.summary().1 < 0.05);
    }

    #[test]
    fn a_known_kick_is_due_from_the_first_beat() {
        // A kick on every other beat, the first included.
        let known = KnownMeter::find(&kicks(40, |b| if b % 2 == 1 { 0.7 } else { 0.0 })).unwrap();
        for (count, phase, meter) in follow(known, 39) {
            // Late in beat `count`, the talk is of beat `count + 1`.
            let about = if phase >= 0.5 { count + 1 } else { count };
            let expected = if about % 2 == 1 { 1.0 } else { 0.0 };
            assert_eq!(meter.kick_due, expected, "beat {count} at {phase}");
        }
    }

    #[test]
    fn the_kick_around_each_beat_is_gathered() {
        // Hops every 10 ms; beats every 0.5 s from 1 s. A kick sounds for 60 ms from the
        // first and the third beat, and once between beats (at 1.25 s).
        let hop_times: Vec<f64> = (1..=300).map(|h| h as f64 * 0.01).collect();
        let beats = [1.0, 1.5, 2.0, 2.5];
        let sounding = |t: f64, from: f64| t > from && t <= from + 0.06;
        let mut hits = 0;
        let (mut levels, mut hit_counts) = (Vec::new(), Vec::new());
        for (h, &t) in hop_times.iter().enumerate() {
            let on = sounding(t, 1.0) || sounding(t, 2.0) || sounding(t, 1.25);
            let before = h > 0 && {
                let p = hop_times[h - 1];
                sounding(p, 1.0) || sounding(p, 2.0) || sounding(p, 1.25)
            };
            hits += (on && !before) as u64;
            levels.push(if on { 0.8 } else { 0.0 });
            hit_counts.push(hits);
        }
        let found = kicks_at(&beats, &hop_times, &levels, &hit_counts);
        let hit: Vec<bool> = found.iter().map(|k| k.hit).collect();
        assert_eq!(hit, [true, false, true, false]);
        assert_eq!(found[0].level, 0.8);
        assert_eq!(found[1].level, 0.0);
    }

    #[test]
    fn nothing_without_a_tempo() {
        let mut bars = Bars::default();
        assert_eq!(bars.push(&Beat::default(), 0.8, 3), Meter::default());
    }
}

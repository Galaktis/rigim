//! How the analysis held over a whole file, in a few numbers: what `--dump-analysis` prints
//! last. Tuning the beat tracker needs figures that can be compared before and after a change.

use std::fmt;

use super::{AudioFeatures, VOICE_COUNT};

/// An interval between two beats is "regular" within this share of the median interval.
const REGULAR_WITHIN: f64 = 0.08;
/// The tempo is "near" its median within this share of it; a bigger change from one hop to the
/// next is a jump.
const TEMPO_WITHIN: f32 = 0.04;

/// A kick is "called" on a beat when `kick_due` was at least this just before it, and
/// "came" when the kick hit within this share of a beat of it, either side.
const KICK_CALLED: f32 = 0.5;
const KICK_NEAR: f32 = 0.2;

const VOICE_NAMES: [&str; VOICE_COUNT] = ["kick", "snare", "hats", "bass line", "melody"];

#[derive(Default)]
pub struct Summary {
    /// Beats the tempo implies: `bpm / 60` summed over the time a tempo was known.
    expected: f64,
    /// When each counted beat fell, in seconds.
    beat_times: Vec<f64>,
    /// The tempo at each hop where one was known.
    bpms: Vec<f32>,
    beats: u64,
    onsets: u64,
    hits: [u64; VOICE_COUNT],
    /// The kick that was due: `kick_due` as of the last hop; whether a kick hit late in the
    /// beat that is ending; and for the beat being judged, whether it was called and came.
    due: f32,
    early_kick: bool,
    judged: Option<(bool, bool)>,
    /// Beats called, beats called on which the kick came, and beats on which a kick came.
    called: u32,
    called_and_came: u32,
    came: u32,
}

impl Summary {
    /// Feeds one hop's features; `dt` is the hop's duration in seconds.
    pub fn push(&mut self, f: &AudioFeatures, dt: f64) {
        if f.bpm > 0.0 {
            self.expected += f.bpm as f64 / 60.0 * dt;
            self.bpms.push(f.bpm);
        }
        let kick = f.voices[0].hits > self.hits[0];
        if f.beats > self.beats {
            self.beat_times.push(f.time);
            self.tally();
            self.judged = Some((self.due >= KICK_CALLED, self.early_kick));
            self.early_kick = false;
        }
        if let Some((_, came)) = &mut self.judged
            && f.beat_phase < KICK_NEAR
        {
            *came |= kick;
        }
        if f.beat_phase > 1.0 - KICK_NEAR {
            self.early_kick |= kick;
        }
        self.due = f.kick_due;
        self.beats = f.beats;
        self.onsets = f.onsets;
        for (hits, voice) in self.hits.iter_mut().zip(&f.voices) {
            *hits = voice.hits;
        }
    }

    /// Counts the beat that was being judged.
    fn tally(&mut self) {
        if let Some((called, came)) = self.judged.take() {
            self.called += called as u32;
            self.came += came as u32;
            self.called_and_came += (called && came) as u32;
        }
    }

    pub fn counted(&self) -> usize {
        self.beat_times.len()
    }

    /// When each counted beat fell, in seconds.
    pub fn beat_times(&self) -> &[f64] {
        &self.beat_times
    }

    /// Beats counted over beats the tempo implies: 1 when none is lost.
    pub fn counted_share(&self) -> f64 {
        share(self.counted() as f64, self.expected)
    }

    /// The median time between two counted beats, in seconds (0 with fewer than two beats).
    pub fn median_interval(&self) -> f64 {
        let mut intervals: Vec<f64> = self.intervals().collect();
        intervals.sort_unstable_by(f64::total_cmp);
        intervals.get(intervals.len() / 2).copied().unwrap_or(0.0)
    }

    /// The share of intervals between beats that are close to the median one: low when beats
    /// are dropped or counted off the grid.
    pub fn regular_share(&self) -> f64 {
        let median = self.median_interval();
        if median <= 0.0 {
            return 0.0;
        }
        let regular = self
            .intervals()
            .filter(|i| (i / median - 1.0).abs() < REGULAR_WITHIN)
            .count();
        share(regular as f64, self.intervals().count() as f64)
    }

    pub fn median_bpm(&self) -> f32 {
        let mut sorted = self.bpms.clone();
        sorted.sort_unstable_by(f32::total_cmp);
        sorted.get(sorted.len() / 2).copied().unwrap_or(0.0)
    }

    /// The share of the time the tempo stayed near its median.
    pub fn near_share(&self) -> f64 {
        let median = self.median_bpm();
        if median <= 0.0 {
            return 0.0;
        }
        let near = self
            .bpms
            .iter()
            .filter(|&&bpm| (bpm / median - 1.0).abs() < TEMPO_WITHIN)
            .count();
        share(near as f64, self.bpms.len() as f64)
    }

    /// How many times the tempo changed by more than a drift from one hop to the next.
    pub fn jumps(&self) -> usize {
        self.bpms
            .windows(2)
            .filter(|w| (w[1] / w[0] - 1.0).abs() > TEMPO_WITHIN)
            .count()
    }

    fn intervals(&self) -> impl Iterator<Item = f64> + '_ {
        self.beat_times.windows(2).map(|w| w[1] - w[0])
    }
}

fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 { part / whole } else { 0.0 }
}

impl fmt::Display for Summary {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let interval = self.median_interval();
        let interval_bpm = if interval > 0.0 { 60.0 / interval } else { 0.0 };
        writeln!(
            out,
            "beats  {} counted, {:.0} expected from the tempo ({:.0}%)",
            self.counted(),
            self.expected,
            self.counted_share() * 100.0
        )?;
        writeln!(
            out,
            "       median interval {interval:.3} s ({interval_bpm:.1} BPM), {:.0}% of intervals within {:.0}% of it",
            self.regular_share() * 100.0,
            REGULAR_WITHIN * 100.0
        )?;
        writeln!(
            out,
            "tempo  median {:.1} BPM, {:.0}% of the time within {:.0}% of it, {} jumps",
            self.median_bpm(),
            self.near_share() * 100.0,
            TEMPO_WITHIN * 100.0,
            self.jumps()
        )?;
        writeln!(
            out,
            "kicks  {} beats called for a kick, {:.0}% had one; {} beats had a kick, {:.0}% were called",
            self.called,
            share(self.called_and_came as f64, self.called as f64) * 100.0,
            self.came,
            share(self.called_and_came as f64, self.came as f64) * 100.0
        )?;
        write!(out, "hits   ")?;
        for (name, hits) in VOICE_NAMES.iter().zip(&self.hits) {
            write!(out, "{name} {hits}, ")?;
        }
        write!(out, "{} onsets", self.onsets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Features at `time` with this tempo and beat count.
    fn at(time: f64, bpm: f32, beats: u64) -> AudioFeatures {
        AudioFeatures {
            time,
            bpm,
            beats,
            ..AudioFeatures::default()
        }
    }

    #[test]
    fn a_steady_beat_is_fully_counted_and_regular() {
        // 120 BPM for 10 s in 10 ms hops: a beat every 50 hops.
        let mut summary = Summary::default();
        for hop in 1..=1000u64 {
            summary.push(&at(hop as f64 * 0.01, 120.0, hop / 50), 0.01);
        }
        assert_eq!(summary.counted(), 20);
        assert!((summary.counted_share() - 1.0).abs() < 0.01);
        assert!((summary.median_interval() - 0.5).abs() < 1e-9);
        assert_eq!(summary.regular_share(), 1.0);
        assert_eq!((summary.near_share(), summary.jumps()), (1.0, 0));
    }

    #[test]
    fn dropped_beats_and_tempo_jumps_show() {
        // Every other beat is missed in the second half, where the tempo also flips twice.
        let mut summary = Summary::default();
        let mut beats = 0;
        for hop in 1..=1000u64 {
            let late = hop > 500;
            if hop % 50 == 0 && (!late || hop % 100 == 0) {
                beats += 1;
            }
            let bpm = if (600..700).contains(&hop) {
                90.0
            } else {
                120.0
            };
            summary.push(&at(hop as f64 * 0.01, bpm, beats), 0.01);
        }
        assert_eq!(summary.counted(), 15);
        assert!(summary.counted_share() < 0.8);
        assert!(summary.regular_share() < 0.8);
        assert_eq!(summary.jumps(), 2);
        assert!((summary.near_share() - 0.9).abs() < 0.01);
    }

    #[test]
    fn nothing_heard_is_all_zeros() {
        let summary = Summary::default();
        assert_eq!(summary.counted_share(), 0.0);
        assert_eq!(summary.median_interval(), 0.0);
        assert_eq!(summary.regular_share(), 0.0);
        assert_eq!(summary.median_bpm(), 0.0);
        assert!(summary.to_string().contains("0 counted"));
    }
}

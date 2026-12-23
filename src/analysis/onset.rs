//! Onsets (note and drum attacks) by spectral flux with an adaptive threshold. The flux minus
//! its local mean is also the novelty curve the tempo tracker listens to.

/// The threshold is the flux's mean over this window, times a factor, plus a floor.
const THRESHOLD_SECONDS: f32 = 0.5;
const THRESHOLD_FACTOR: f32 = 1.5;
const THRESHOLD_FLOOR: f32 = 0.005;
/// Two onsets at least this far apart (a flam is one hit).
const MIN_INTERVAL_SECONDS: f32 = 0.06;
/// The flux is also read in two ranges, the snare's and the hats' (`voices`), between these
/// edges: a hat under a loud pad hardly moves the whole spectrum's flux, but it moves its own
/// range's. (Not the kick's: under 150 Hz there are a few bins, and a bass note coming in
/// moves them as a kick does; on one song it added a fifth to the kicks, off the beat.)
pub const RANGE_COUNT: usize = 2;
const RANGE_EDGES_HZ: [f32; RANGE_COUNT + 1] = [150.0, 5_000.0, 16_000.0];

/// A flux's recent values (a ring) and their sum: its mean is what it must stand out from.
struct Recent {
    history: Vec<f32>,
    next: usize,
    sum: f32,
}

impl Recent {
    fn new(len: usize) -> Self {
        Self {
            history: vec![0.0; len],
            next: 0,
            sum: 0.0,
        }
    }

    /// The mean and the threshold before `flux`, which is then taken in.
    fn push(&mut self, flux: f32) -> (f32, f32) {
        let mean = self.sum / self.history.len() as f32;
        self.sum += flux - self.history[self.next];
        self.history[self.next] = flux;
        self.next = (self.next + 1) % self.history.len();
        (mean, mean * THRESHOLD_FACTOR + THRESHOLD_FLOOR)
    }
}

pub struct Onset {
    previous: Vec<f32>,
    primed: bool,
    recent: Recent,
    /// The bins where the ranges start and end, and each range's recent flux.
    range_edges: [usize; RANGE_COUNT + 1],
    range_recent: [Recent; RANGE_COUNT],
    /// Above the threshold since the last onset: wait to fall below before firing again.
    above: bool,
    since_last: f32,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct OnsetFrame {
    /// How far above the threshold the flux is, `0..1`.
    pub strength: f32,
    /// An onset starts on this hop.
    pub fired: bool,
    /// Flux minus its local mean, never negative: the tempo tracker's input.
    pub novelty: f32,
    /// Whether each range's own flux is above its own threshold.
    pub ranges: [bool; RANGE_COUNT],
}

impl Onset {
    /// `bins`: the spectrum's length; `bin_hz`: its resolution.
    pub fn new(bins: usize, bin_hz: f32, hops_per_second: f32) -> Self {
        let len = ((THRESHOLD_SECONDS * hops_per_second) as usize).max(1);
        let bin = |hz: f32| ((hz / bin_hz).round() as usize).min(bins);
        Self {
            previous: vec![0.0; bins],
            primed: false,
            recent: Recent::new(len),
            range_edges: RANGE_EDGES_HZ.map(bin),
            range_recent: std::array::from_fn(|_| Recent::new(len)),
            above: false,
            since_last: f32::INFINITY,
        }
    }

    /// Compares this hop's log magnitudes with the previous hop's. It fires as soon as the flux
    /// crosses the threshold (no wait for the peak, which would cost a hop of latency).
    pub fn process(&mut self, log_magnitudes: &[f32], dt: f32) -> OnsetFrame {
        let mut flux = 0.0;
        // Each range's flux; `range` is the one the bin is in or under.
        let mut sums = [0.0f32; RANGE_COUNT];
        let mut range = 0;
        for (k, (previous, &now)) in self.previous.iter_mut().zip(log_magnitudes).enumerate() {
            let rise = (now - *previous).max(0.0);
            flux += rise;
            *previous = now;
            while range < RANGE_COUNT && k >= self.range_edges[range + 1] {
                range += 1;
            }
            if range < RANGE_COUNT && k >= self.range_edges[range] {
                sums[range] += rise;
            }
        }
        flux /= log_magnitudes.len().max(1) as f32;
        self.since_last += dt;
        if !self.primed {
            // The first frame rises from nothing: not an onset.
            self.primed = true;
            return OnsetFrame::default();
        }
        let (mean, threshold) = self.recent.push(flux);
        let mut ranges = [false; RANGE_COUNT];
        for (r, over) in ranges.iter_mut().enumerate() {
            let width = self.range_edges[r + 1].saturating_sub(self.range_edges[r]);
            let flux = sums[r] / width.max(1) as f32;
            *over = flux > self.range_recent[r].push(flux).1;
        }

        let over = flux > threshold;
        let fired = over && !self.above && self.since_last >= MIN_INTERVAL_SECONDS;
        if fired {
            self.since_last = 0.0;
        }
        self.above = over;
        OnsetFrame {
            strength: ((flux - threshold) / threshold).clamp(0.0, 1.0),
            fired,
            novelty: (flux - mean).max(0.0),
            ranges,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOPS_PER_SECOND: f32 = 93.75;
    const DT: f32 = 1.0 / HOPS_PER_SECOND;

    #[test]
    fn a_hit_after_silence_fires_once() {
        let mut onset = Onset::new(4, 1000.0, HOPS_PER_SECOND);
        let quiet = [0.0; 4];
        let loud = [2.0; 4];
        let mut fired = 0;
        for i in 0..200 {
            let frame = if (100..110).contains(&i) {
                &loud
            } else {
                &quiet
            };
            fired += onset.process(frame, DT).fired as usize;
        }
        assert_eq!(fired, 1);
    }

    #[test]
    fn a_steady_sound_does_not_fire() {
        let mut onset = Onset::new(4, 1000.0, HOPS_PER_SECOND);
        let fired = (0..200)
            .filter(|_| onset.process(&[1.0; 4], DT).fired)
            .count();
        assert_eq!(fired, 0);
    }
}

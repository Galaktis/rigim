//! The beats of a whole song, found with the whole song in hand: what an offline run
//! (`--record`, `--dump-analysis`) can know and a live one cannot.
//!
//! After Ellis, "Beat Tracking by Dynamic Programming" (2007): one tempo for the song, from
//! the novelty curve's autocorrelation; then the sequence of beats that lands on the most
//! novelty while staying close to that tempo, found exactly by dynamic programming. A beat
//! placed here has seen the whole song, so the first bar is as good as the last.
//!
//! One tempo per song: a recording that drifts a little is followed (`TIGHTNESS` bends), one
//! that changes tempo for good is not.

/// Candidate tempi, as the live tracker's.
const MIN_BPM: f32 = 60.0;
const MAX_BPM: f32 = 180.0;
/// Between a tempo and its double, which score alike, the one nearer this is picked (a
/// log-normal preference, this many octaves wide).
const PREFERRED_BPM: f32 = 120.0;
const PREFERENCE_OCTAVES: f32 = 0.9;
/// How dearly a beat pays for coming early or late: the cost is this times the squared log
/// of the interval over the period (Ellis uses 680 on his envelope; 100 fits ours, as in the
/// libraries that followed).
const TIGHTNESS: f32 = 100.0;
/// The novelty is smoothed over this share of a beat before beats are placed on it.
const SMOOTHING_OF_PERIOD: f32 = 1.0 / 32.0;
/// A song starts on the first beat whose novelty reaches this share of the largest.
const FIRST_BEAT_SHARE: f32 = 0.01;
/// Beats at either end are dropped while the novelty under them is below this share of the
/// beats' RMS novelty: the silence before and after the music has no beats.
const TRIM_SHARE: f32 = 0.5;

/// The beats of a song.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    /// Hop indices of the beats, rising.
    pub beats: Vec<usize>,
    /// The song's tempo.
    pub bpm: f32,
}

/// The beats in `novelty` (one value per hop, never negative), or none when it is too short
/// or silent to tell a tempo.
pub fn track(novelty: &[f32], hops_per_second: f32) -> Option<Grid> {
    let period = period(novelty, hops_per_second)?;
    let local = smoothed(novelty, period);
    let beats = place(&local, period);
    let beats = trimmed(beats, &local);
    (beats.len() >= 2).then(|| Grid {
        beats,
        bpm: 60.0 * hops_per_second / period,
    })
}

/// The song's beat period in hops: the lag at which the novelty resembles itself most, each
/// lag helped by its double (two beats apart resemble too) and weighed by the preference.
fn period(novelty: &[f32], hops_per_second: f32) -> Option<f32> {
    let shortest = (60.0 * hops_per_second / MAX_BPM).floor() as usize;
    let longest = (60.0 * hops_per_second / MIN_BPM).ceil() as usize;
    if shortest < 2 || novelty.len() < longest * 4 {
        return None;
    }
    let mean = novelty.iter().sum::<f32>() / novelty.len() as f32;
    let correlation = |lag: usize| -> f32 {
        novelty[..novelty.len() - lag]
            .iter()
            .zip(&novelty[lag..])
            .map(|(a, b)| (a - mean) * (b - mean))
            .sum::<f32>()
            / (novelty.len() - lag) as f32
    };
    // Up to twice the longest period and one more, for the doubles.
    let correlations: Vec<f32> = (0..=longest * 2 + 1).map(correlation).collect();
    if correlations[0] <= f32::EPSILON {
        return None;
    }
    let score = |lag: usize| {
        let bpm = 60.0 * hops_per_second / lag as f32;
        let octaves = (bpm / PREFERRED_BPM).log2() / PREFERENCE_OCTAVES;
        let own = correlations[lag].max(0.0);
        let double = 0.5 * correlations[2 * lag].max(0.0)
            + 0.25 * correlations[2 * lag - 1].max(0.0)
            + 0.25 * correlations[2 * lag + 1].max(0.0);
        (own + 0.5 * double) * (-0.5 * octaves * octaves).exp()
    };
    let best = (shortest..=longest).max_by(|&a, &b| score(a).total_cmp(&score(b)))?;
    if score(best) <= 0.0 {
        return None;
    }
    // Between two lags: the top of the parabola through the best and its neighbours.
    let (a, b, c) = (score(best - 1), score(best), score(best + 1));
    let curvature = a - 2.0 * b + c;
    let offset = if curvature < 0.0 {
        (0.5 * (a - c) / curvature).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    Some(best as f32 + offset)
}

/// The novelty over its standard deviation, smoothed by a Gaussian a fraction of a beat wide:
/// a beat a hop off a peak still lands on most of it.
fn smoothed(novelty: &[f32], period: f32) -> Vec<f32> {
    let n = novelty.len() as f32;
    let mean = novelty.iter().sum::<f32>() / n;
    let deviation = (novelty.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / n)
        .sqrt()
        .max(f32::MIN_POSITIVE);
    let sigma = (period * SMOOTHING_OF_PERIOD).max(0.5);
    let reach = (sigma * 3.0).ceil() as isize;
    let kernel: Vec<f32> = (-reach..=reach)
        .map(|k| (-0.5 * (k as f32 / sigma).powi(2)).exp())
        .collect();
    (0..novelty.len() as isize)
        .map(|i| {
            let mut sum = 0.0;
            for (k, weight) in (-reach..=reach).zip(&kernel) {
                if let Some(value) = usize::try_from(i + k).ok().and_then(|j| novelty.get(j)) {
                    sum += value * weight;
                }
            }
            sum / deviation
        })
        .collect()
}

/// The best sequence of beats: each hop's score is its novelty plus the best score of a beat
/// about one period before it, less what that interval costs. Followed back from the last
/// beat, it gives them all.
fn place(local: &[f32], period: f32) -> Vec<usize> {
    let nearest = (period / 2.0).round().max(1.0) as usize;
    let farthest = (period * 2.0).round() as usize;
    let cost: Vec<f32> = (nearest..=farthest)
        .map(|gap| -TIGHTNESS * (gap as f32 / period).ln().powi(2))
        .collect();
    let peak = local.iter().copied().fold(0.0f32, f32::max);
    let mut score = vec![0.0f32; local.len()];
    let mut before: Vec<Option<usize>> = vec![None; local.len()];
    let mut started = false;
    for i in 0..local.len() {
        let mut best: Option<(f32, usize)> = None;
        for (gap, cost) in (nearest..=farthest).zip(&cost) {
            let Some(j) = i.checked_sub(gap) else {
                break;
            };
            let candidate = score[j] + cost;
            if best.is_none_or(|(s, _)| candidate > s) {
                best = Some((candidate, j));
            }
        }
        score[i] = local[i] + best.map_or(0.0, |(s, _)| s);
        // Before the music starts there is nothing to follow back to.
        if !started && local[i] < FIRST_BEAT_SHARE * peak {
            continue;
        }
        started = true;
        before[i] = best.map(|(_, j)| j);
    }
    let Some(mut at) = last_beat(&score) else {
        return Vec::new();
    };
    let mut beats = vec![at];
    while let Some(j) = before[at] {
        beats.push(j);
        at = j;
    }
    beats.reverse();
    beats
}

/// The last beat: the latest local peak of the score that is at least half the median peak
/// (the score only grows, so its very last peak may be a weak beat in the song's tail).
fn last_beat(score: &[f32]) -> Option<usize> {
    let peaks: Vec<usize> = (1..score.len().saturating_sub(1))
        .filter(|&i| score[i] > score[i - 1] && score[i] >= score[i + 1])
        .collect();
    let mut heights: Vec<f32> = peaks.iter().map(|&i| score[i]).collect();
    heights.sort_unstable_by(f32::total_cmp);
    let median = *heights.get(heights.len() / 2)?;
    peaks.into_iter().rev().find(|&i| score[i] * 2.0 > median)
}

/// Without the beats at either end that fall on next to nothing.
fn trimmed(beats: Vec<usize>, local: &[f32]) -> Vec<usize> {
    if beats.is_empty() {
        return beats;
    }
    let rms = (beats.iter().map(|&b| local[b] * local[b]).sum::<f32>() / beats.len() as f32).sqrt();
    let strong = |b: &usize| local[*b] > TRIM_SHARE * rms;
    let first = beats.iter().position(strong).unwrap_or(0);
    let last = beats.iter().rposition(strong).unwrap_or(beats.len() - 1);
    beats[first..=last].to_vec()
}

/// A song's beats, known in advance (seconds, rising), read as the song goes: what the live
/// tracker guesses, given instead.
pub struct KnownBeats {
    times: Vec<f64>,
    /// Beats at or before the last time asked.
    passed: usize,
}

impl KnownBeats {
    /// None with fewer than two beats: no interval to tell a tempo by.
    pub fn new(times: Vec<f64>) -> Option<Self> {
        (times.len() >= 2).then_some(Self { times, passed: 0 })
    }

    /// The beat state at `time` (asked with rising times): the tempo of the interval it falls
    /// in, how far through it, and beats so far. Before the first beat and after the last
    /// the phase runs on at the nearest interval's tempo, with no confidence: nothing flashes
    /// on beats that are not there.
    pub fn at(&mut self, time: f64) -> super::tempo::Beat {
        while self.times.get(self.passed).is_some_and(|&t| t <= time) {
            self.passed += 1;
        }
        let last = self.times.len() - 1;
        // The interval `time` is read against: the one it is in, or the nearest.
        let from = self.passed.saturating_sub(1).min(last - 1);
        let (start, end) = (self.times[from], self.times[from + 1]);
        let interval = end - start;
        let inside = self.passed >= 1 && self.passed <= last;
        super::tempo::Beat {
            bpm: (60.0 / interval) as f32,
            phase: ((time - start) / interval).rem_euclid(1.0) as f32,
            confidence: if inside { 1.0 } else { 0.0 },
            count: self.passed as u64,
        }
    }
}

/// How a list of beats (seconds) sits against a reference list: the share of the reference's
/// beats that have one of the list's within `within` seconds.
pub fn matched_share(reference: &[f64], beats: &[f64], within: f64) -> f64 {
    if reference.is_empty() {
        return 0.0;
    }
    let mut next = 0;
    let matched = reference
        .iter()
        .filter(|&&r| {
            while next < beats.len() && beats[next] < r - within {
                next += 1;
            }
            beats.get(next).is_some_and(|b| (b - r).abs() <= within)
        })
        .count();
    matched as f64 / reference.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOPS_PER_SECOND: f32 = 93.75;

    /// A deterministic noise source.
    struct Noise(u32);

    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 8) as f32 / (1 << 24) as f32
        }
    }

    /// Novelty with a hit every beat at `bpm` from `from` to `to` seconds (`keep` says which
    /// beats sound), on a floor of noise, and where the hits are (hops).
    fn song(
        bpm: f32,
        seconds: f32,
        from: f32,
        to: f32,
        keep: impl Fn(usize) -> bool,
    ) -> (Vec<f32>, Vec<usize>) {
        let mut noise = Noise(11);
        let mut novelty: Vec<f32> = (0..(seconds * HOPS_PER_SECOND) as usize)
            .map(|_| noise.next() * 0.05)
            .collect();
        let period = 60.0 * HOPS_PER_SECOND / bpm;
        let mut hits = Vec::new();
        let mut k = 0;
        loop {
            let at = from * HOPS_PER_SECOND + k as f32 * period;
            if at >= to * HOPS_PER_SECOND {
                break;
            }
            let hop = at.round() as usize;
            hits.push(hop);
            if keep(k) {
                novelty[hop] += 1.0;
                novelty[hop + 1] += 0.4;
            }
            k += 1;
        }
        (novelty, hits)
    }

    fn nearest(beats: &[usize], hop: usize) -> usize {
        beats.iter().map(|&b| b.abs_diff(hop)).min().unwrap()
    }

    #[test]
    fn steady_hits_are_found_from_the_first() {
        for bpm in [72.0, 96.0, 120.0, 128.0, 160.0] {
            let (novelty, hits) = song(bpm, 60.0, 2.0, 58.0, |_| true);
            let grid = track(&novelty, HOPS_PER_SECOND).unwrap();
            assert!(
                (grid.bpm - bpm).abs() < 1.5,
                "{bpm} BPM read as {}",
                grid.bpm
            );
            // Every hit has a beat on it, the very first included, and there are no others.
            for &hit in &hits {
                assert!(
                    nearest(&grid.beats, hit) <= 1,
                    "{bpm} BPM: no beat on the hit at hop {hit}"
                );
            }
            assert_eq!(grid.beats.len(), hits.len(), "{bpm} BPM");
        }
    }

    #[test]
    fn the_grid_goes_on_through_beats_that_do_not_sound() {
        // One beat in four is missing, and a whole bar in the middle.
        let (novelty, hits) = song(120.0, 60.0, 1.0, 59.0, |k| {
            k % 4 != 3 && !(40..44).contains(&k)
        });
        let grid = track(&novelty, HOPS_PER_SECOND).unwrap();
        for (k, &hit) in hits[..hits.len() - 1].iter().enumerate() {
            // Where nothing sounds for a bar and more, the noise decides within a few hops;
            // everywhere else the beat is on the hit.
            let allowed = if (39..44).contains(&k) { 4 } else { 1 };
            let off = nearest(&grid.beats, hit);
            assert!(
                off <= allowed,
                "beat {k}: {off} hops from the hit at hop {hit}"
            );
        }
        assert_eq!(grid.beats.len(), hits.len() - 1);
    }

    #[test]
    fn silence_before_and_after_has_no_beats() {
        let (novelty, hits) = song(100.0, 60.0, 15.0, 40.0, |_| true);
        let grid = track(&novelty, HOPS_PER_SECOND).unwrap();
        let first = *grid.beats.first().unwrap();
        let last = *grid.beats.last().unwrap();
        assert!(first.abs_diff(hits[0]) <= 1, "first beat at hop {first}");
        assert!(
            last.abs_diff(*hits.last().unwrap()) <= 1,
            "last beat at hop {last}"
        );
    }

    #[test]
    fn nothing_to_follow_gives_no_grid() {
        assert_eq!(track(&vec![0.0; 6000], HOPS_PER_SECOND), None);
        assert_eq!(track(&[0.5; 20], HOPS_PER_SECOND), None);
    }

    #[test]
    fn known_beats_are_read_as_the_song_goes() {
        let mut known = KnownBeats::new(vec![1.0, 1.5, 2.0, 2.6]).unwrap();
        // Before the first: its tempo already, no beat counted, no confidence.
        let early = known.at(0.75);
        assert_eq!((early.count, early.confidence), (0, 0.0));
        assert!((early.bpm - 120.0).abs() < 1e-3 && (early.phase - 0.5).abs() < 1e-5);
        // On a beat, and through its interval.
        let on = known.at(1.0);
        assert_eq!((on.count, on.confidence, on.phase), (1, 1.0, 0.0));
        let through = known.at(1.75);
        assert_eq!(through.count, 2);
        assert!((through.phase - 0.5).abs() < 1e-5);
        // The last interval is longer: its own tempo.
        let slower = known.at(2.3);
        assert_eq!(slower.count, 3);
        assert!((slower.bpm - 100.0).abs() < 1e-3 && (slower.phase - 0.5).abs() < 1e-5);
        // After the last beat: counted, then no confidence.
        let after = known.at(2.9);
        assert_eq!((after.count, after.confidence), (4, 0.0));
        assert!(KnownBeats::new(vec![1.0]).is_none());
    }

    #[test]
    fn lists_of_beats_are_compared() {
        let reference = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(
            matched_share(&reference, &[1.01, 2.2, 2.98, 9.0], 0.05),
            0.5
        );
        assert_eq!(matched_share(&reference, &[], 0.05), 0.0);
        assert_eq!(matched_share(&[], &[1.0], 0.05), 0.0);
    }
}

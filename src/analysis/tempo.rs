//! Tempo and beat phase, in the spirit of real-time PLP (predominant local pulse; Meier, Chiu
//! and Müller, TISMIR 2024): fit windowed sinusoids at candidate tempi to the recent novelty
//! curve, keep the best, and extrapolate its phase into the future. The phase says where we
//! are between two beats *now*, so visuals can land on the beat instead of trailing it.

use realfft::num_complex::Complex;

/// The novelty window the sinusoids are fitted to: longer is steadier, shorter follows tempo
/// changes faster (the paper finds 3–6 s works).
const WINDOW_SECONDS: f32 = 6.0;
/// No estimate before this much music: too few beats to tell a tempo.
const MIN_SECONDS: f32 = 2.5;
/// Candidate tempi.
const MIN_BPM: f32 = 60.0;
const MAX_BPM: f32 = 180.0;
const BPM_STEP: f32 = 1.0;
/// A mild preference for tempi near 120 BPM (log-normal, this many octaves wide): between a
/// tempo and its double, which score alike, it picks the one people tap.
const PREFERRED_BPM: f32 = 120.0;
const PREFERENCE_OCTAVES: f32 = 0.7;
/// The fit is redone every this many hops; the phase advances on its own in between.
const UPDATE_HOPS: u32 = 4;
/// A beat is usually divided in two (eighth notes), so a true tempo has a pulse at its double
/// as well; a rival made of the bar's rhythm (three quarters of the tempo, five quarters) hasn't.
/// Each candidate's fit gets this share of the fit at twice its tempo.
const DOUBLE_SUPPORT: f32 = 0.5;
/// Each fit only sees the last few seconds, where close rivals swap places all the time. The
/// choice is made on strengths smoothed over the fits: this share of the way to the new one at
/// each fit (about a quarter of a second of memory).
const STRENGTH_SMOOTHING: f32 = 0.15;
/// A song keeps its tempo through a breakdown, where the bar's rhythm (three quarters of the
/// tempo) can fit the few sounds left better. Each candidate's strength is also remembered
/// over a long time (this share of the way at each fit: about twenty seconds), and the
/// candidate that has been the strongest that long scores this much more, the others in
/// proportion.
const HELD_SMOOTHING: f32 = 0.002;
const HELD_BONUS: f32 = 1.0;
/// The current tempo is kept unless another scores this much better (no flickering).
const SWITCH_RATIO: f32 = 1.25;
/// The best candidate wanders this many steps either way on a steady song: that is drift, which
/// the phase follows smoothly. Further is another tempo, and the phase starts over.
const DRIFT_STEPS: usize = 2;
/// Share of the phase error corrected per update (a phase-locked loop: smooth, yet locks fast).
const PHASE_CORRECTION: f32 = 0.5;
/// Confidence is how much the best tempo stands out: its strength over the mean strength of
/// all candidates. At this ratio (or more) it is 1; at 1 (no tempo stands out) it is 0.
const FULL_CONFIDENCE_RATIO: f32 = 3.0;
/// Beats are counted only above this confidence.
const MIN_CONFIDENCE: f32 = 0.2;
/// The novelty peaks this long after an attack (the analysis window weighs the newest samples
/// less): measured on clicks, and added back so the phase lands on the attack, not on its
/// echo. (17.4 ms with a plain Hann window; 9.9 ms with the leaning one of `spectrum.rs`.
/// Measure it again if the window changes: `beats_land_on_the_hits` fails when it is off.)
pub const NOVELTY_LAG_SECONDS: f32 = 0.0099;
/// Confidence fades this fast (per second) during silence.
const SILENT_FADE_PER_SECOND: f32 = 2.0;

pub struct Tempo {
    hops_per_second: f32,
    /// Recent novelty (a ring), and the same in order for the fit.
    novelty: Vec<f32>,
    ordered: Vec<f32>,
    next: usize,
    filled: usize,
    /// Per candidate tempo, the windowed complex sinusoid over the window: `tempi × window`.
    kernels: Vec<Complex<f32>>,
    /// The same at twice each candidate's tempo.
    doubles: Vec<Complex<f32>>,
    weights: Vec<f32>,
    weight_sum: f32,
    tempi: Vec<f32>,
    preference: Vec<f32>,
    /// How well each candidate fits, its double's support included, smoothed over the fits.
    strengths: Vec<f32>,
    /// The strengths over a long time, and the highest of them at the last fit.
    held: Vec<f32>,
    held_most: f32,
    /// The strengths weighted by the preference: what the choice is made on.
    scores: Vec<f32>,
    since_update: u32,
    current: Option<usize>,
    state: Beat,
    since_beat: f32,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Beat {
    /// 0 when unknown.
    pub bpm: f32,
    /// `0..1`, 0 on the beat.
    pub phase: f32,
    pub confidence: f32,
    /// Beats so far: render code compares counts, so no beat is missed at any frame rate.
    pub count: u64,
}

impl Tempo {
    pub fn new(hops_per_second: f32) -> Self {
        let len = (WINDOW_SECONDS * hops_per_second) as usize;
        let steps = ((MAX_BPM - MIN_BPM) / BPM_STEP) as usize + 1;
        let tempi: Vec<f32> = (0..steps).map(|i| MIN_BPM + i as f32 * BPM_STEP).collect();
        // Rising half of a Hann window: the newest novelty weighs most.
        let weights: Vec<f32> = (0..len)
            .map(|j| {
                let x = std::f32::consts::FRAC_PI_2 * (j + 1) as f32 / len as f32;
                x.sin() * x.sin()
            })
            .collect();
        let mut kernels = Vec::with_capacity(steps * len);
        let mut doubles = Vec::with_capacity(steps * len);
        for &bpm in &tempi {
            for (bpm, kernels) in [(bpm, &mut kernels), (2.0 * bpm, &mut doubles)] {
                let cycles_per_hop = bpm / 60.0 / hops_per_second;
                for (j, &w) in weights.iter().enumerate() {
                    let angle = -std::f64::consts::TAU * (cycles_per_hop as f64 * j as f64);
                    kernels.push(Complex::from_polar(w, angle as f32));
                }
            }
        }
        let preference = tempi
            .iter()
            .map(|&bpm| {
                let octaves = (bpm / PREFERRED_BPM).log2() / PREFERENCE_OCTAVES;
                (-0.5 * octaves * octaves).exp()
            })
            .collect();
        Self {
            hops_per_second,
            novelty: vec![0.0; len],
            ordered: vec![0.0; len],
            next: 0,
            filled: 0,
            strengths: vec![0.0; steps],
            held: vec![0.0; steps],
            held_most: 0.0,
            scores: vec![0.0; steps],
            kernels,
            doubles,
            weight_sum: weights.iter().sum(),
            weights,
            tempi,
            preference,
            since_update: 0,
            current: None,
            state: Beat::default(),
            since_beat: f32::INFINITY,
        }
    }

    /// Feeds one hop of novelty; returns the beat state as of this hop.
    pub fn push(&mut self, novelty: f32, silent: bool) -> Beat {
        let len = self.novelty.len();
        self.novelty[self.next] = novelty;
        self.next = (self.next + 1) % len;
        self.filled = (self.filled + 1).min(len);
        let dt = 1.0 / self.hops_per_second;
        self.since_beat += dt;

        if self.state.bpm > 0.0 {
            self.state.phase += self.state.bpm / 60.0 * dt;
            if self.state.phase >= 1.0 {
                self.state.phase -= 1.0;
                self.count_beat();
            }
        }
        if silent {
            self.state.confidence *= (-SILENT_FADE_PER_SECOND * dt).exp();
        }
        self.since_update += 1;
        let enough = self.filled as f32 >= MIN_SECONDS * self.hops_per_second;
        if self.since_update >= UPDATE_HOPS && enough && !silent {
            self.since_update = 0;
            self.fit();
        }
        self.state
    }

    fn count_beat(&mut self) {
        // A phase correction can bring the same beat round twice: half a period apart at least.
        let period = 60.0 / self.state.bpm;
        if self.state.confidence >= MIN_CONFIDENCE && self.since_beat > 0.5 * period {
            self.state.count += 1;
            self.since_beat = 0.0;
        }
    }

    /// Fits every candidate tempo to the window, keeps the best, and corrects the phase.
    fn fit(&mut self) {
        let len = self.novelty.len();
        // Oldest first. A window not yet full starts with zeros: they weigh nothing.
        let (newer, older) = self.novelty.split_at(self.next);
        self.ordered[..older.len()].copy_from_slice(older);
        self.ordered[older.len()..].copy_from_slice(newer);
        let total: f32 = self
            .ordered
            .iter()
            .zip(&self.weights)
            .map(|(x, w)| x * w)
            .sum();
        if total <= f32::EPSILON {
            return;
        }
        // The novelty is never negative: its mean is a constant that fits every tempo a little
        // (the slow ones most) and blurs both the choice and the confidence. Take it out.
        let mean = total / self.weight_sum;
        for x in &mut self.ordered {
            *x -= mean;
        }
        let mut best = 0;
        let mut held_most = 0.0f32;
        for i in 0..self.tempi.len() {
            // Relative to the window's novelty, so loud and quiet passages weigh alike.
            let own = self.fit_at(i).norm();
            let double = fit(&self.ordered, &self.doubles[i * len..(i + 1) * len]).norm();
            let strength = (own + DOUBLE_SUPPORT * double) / total;
            self.strengths[i] += (strength - self.strengths[i]) * STRENGTH_SMOOTHING;
            self.held[i] += (self.strengths[i] - self.held[i]) * HELD_SMOOTHING;
            held_most = held_most.max(self.held[i]);
            let held = if self.held_most > 0.0 {
                1.0 + HELD_BONUS * (self.held[i] / self.held_most).min(1.0)
            } else {
                1.0
            };
            self.scores[i] = self.strengths[i] * self.preference[i] * held;
            if self.scores[i] > self.scores[best] {
                best = i;
            }
        }
        self.held_most = held_most;
        // Stay on the current tempo (or a neighbour: it drifts) unless clearly beaten.
        if let Some(current) = self.current {
            let near = current.saturating_sub(DRIFT_STEPS)
                ..(current + DRIFT_STEPS + 1).min(self.tempi.len());
            let local = near
                .clone()
                .max_by(|&a, &b| self.scores[a].total_cmp(&self.scores[b]))
                .unwrap_or(current);
            if self.scores[local] * SWITCH_RATIO >= self.scores[best] {
                best = local;
            }
        }
        // The phase comes from this window alone, at the tempo chosen.
        let best_fit = self.fit_at(best);
        // A step to a neighbour is the same tempo drifting, not another one.
        let switched = self
            .current
            .is_none_or(|current| current.abs_diff(best) > DRIFT_STEPS);
        self.current = Some(best);
        let bpm = self.refine(best);
        // The fitted sinusoid cos(2π·f·t + arg) peaks on the beats; at the newest hop (t =
        // len - 1 hops into the window) its phase in cycles is:
        let cycles_per_hop = self.tempi[best] / 60.0 / self.hops_per_second;
        let lag = NOVELTY_LAG_SECONDS * self.tempi[best] / 60.0;
        let measured =
            (cycles_per_hop * (len - 1) as f32 + best_fit.arg() / std::f32::consts::TAU + lag)
                .rem_euclid(1.0);
        let mean_strength = self.strengths.iter().sum::<f32>() / self.tempi.len() as f32;
        let ratio = self.strengths[best] / mean_strength.max(f32::MIN_POSITIVE);
        self.state.confidence = ((ratio - 1.0) / (FULL_CONFIDENCE_RATIO - 1.0)).clamp(0.0, 1.0);
        // How far the measured phase is ahead of ours (behind, if negative): the short way round.
        let error = (measured - self.state.phase + 0.5).rem_euclid(1.0) - 0.5;
        if switched || self.state.bpm == 0.0 {
            // Another tempo: take its phase as it is. Jumping forward over a beat doesn't pass
            // through the wrap that counts it, but the beat happened.
            if self.state.bpm > 0.0 && error > 0.0 && self.state.phase + error >= 1.0 {
                self.count_beat();
            }
            self.state.phase = measured;
        } else {
            self.state.phase += error * PHASE_CORRECTION;
            if self.state.phase >= 1.0 {
                self.state.phase -= 1.0;
                self.count_beat();
            }
            self.state.phase = self.state.phase.rem_euclid(1.0);
        }
        self.state.bpm = bpm;
    }

    /// How the window fits candidate `i`: the size says how well, the angle where the beats are.
    fn fit_at(&self, i: usize) -> Complex<f32> {
        let len = self.novelty.len();
        fit(&self.ordered, &self.kernels[i * len..(i + 1) * len])
    }

    /// The tempo between candidate steps: the peak of a parabola through the neighbours' scores.
    fn refine(&self, i: usize) -> f32 {
        if i == 0 || i + 1 >= self.tempi.len() {
            return self.tempi[i];
        }
        let (a, b, c) = (self.scores[i - 1], self.scores[i], self.scores[i + 1]);
        let curvature = a - 2.0 * b + c;
        let offset = if curvature < 0.0 {
            (0.5 * (a - c) / curvature).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        self.tempi[i] + offset * BPM_STEP
    }
}

/// The novelty window against one windowed sinusoid.
fn fit(novelty: &[f32], kernel: &[Complex<f32>]) -> Complex<f32> {
    novelty.iter().zip(kernel).map(|(&x, &k)| k * x).sum()
}

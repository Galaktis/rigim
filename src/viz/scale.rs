//! The render scale: visualizations are drawn at this share of the window's size, then
//! stretched over it. What a frame costs is mostly per pixel, so on a large window or a 4K
//! screen a modest GPU can hold the display's rate at 0.7 where it could not at 1. `auto`
//! finds the share by itself.

/// The shares `auto` moves between, largest first.
const STEPS: [f32; 5] = [1.0, 0.85, 0.7, 0.6, 0.5];
/// A frame this much longer than the display's period is slow…
const SLOW: f32 = 1.15;
/// …and after this long of slow frames, the scale goes down a step.
const SLOW_SECONDS: f32 = 1.0;
/// Frames within this of the display's period are on time (on a 60 Hz screen they jitter
/// between 16.7 and 17.6 ms). (With vertical sync a frame is
/// never shorter than the period, so being on time says nothing of the room left: the only
/// way to know whether a larger scale would hold is to try it.)
const ON_TIME: f32 = 1.08;
/// On time for this long: try a step up. Doubled each time the try fails, up to
/// `MAX_PATIENCE_SECONDS`, so a machine right at its limit is not disturbed often.
const PATIENCE_SECONDS: f32 = 8.0;
const MAX_PATIENCE_SECONDS: f32 = 120.0;
/// A step up that holds this long is kept, and patience starts over.
const PROVEN_SECONDS: f32 = 10.0;
/// After a step up, frames still on time for this long: the next step up follows at once
/// (a light picture after a heavy one is back at full size in seconds, not half a minute).
const NEXT_STEP_SECONDS: f32 = 3.0;
/// Coming all the way down must shorten the frames to at most this share of what they were,
/// or the picture's size is not what makes them slow (the time goes into what Bevy draws at
/// the window's size, or into the CPU): the scale goes back where it was… (Judged at the
/// bottom, not step by step: with vertical sync frame times move by whole periods, and a
/// step that helps may not show until the next one.)
const WORTH_IT: f32 = 0.93;
/// …and is not lowered again for this long, doubled each time up to the maximum.
const FUTILE_SECONDS: f32 = 120.0;
const MAX_FUTILE_SECONDS: f32 = 1800.0;
/// However fast the display, a picture that holds this rate is not made smaller.
pub const ENOUGH_SECONDS: f32 = 1.0 / 60.0;
/// Frame times are averaged over about this long.
const SMOOTHING_SECONDS: f32 = 0.3;
/// A frame longer than this is a hitch (a window dragged, a file loading), not a rate.
const HITCH_SECONDS: f32 = 0.1;

/// Bounds of a scale given by hand.
pub const MIN_SCALE: f32 = 0.25;
pub const MAX_SCALE: f32 = 1.0;

/// `--scale`: a fixed share, or let Rigim find it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScaleMode {
    Fixed(f32),
    Auto,
}

/// `auto`: lowers the scale when frames are slow, and tries it higher when they have been on
/// time for a while.
#[derive(Debug)]
pub struct AutoScale {
    step: usize,
    /// The frame time, smoothed (0 before the first frame).
    smoothed: f32,
    slow_for: f32,
    on_time_for: f32,
    patience: f32,
    /// The last change was a step up, still to prove itself.
    trying: bool,
    since_change: f32,
    /// While the scale is coming down: the step it started from and the frame time there.
    descent: Option<(usize, f32)>,
    /// Seconds left during which slow frames do not lower the scale (coming down changed
    /// nothing), and how long that is next time.
    futile_for: f32,
    futile_hold: f32,
    /// The frame time that decided the last change (for the log).
    decided_on: f32,
}

impl Default for AutoScale {
    fn default() -> Self {
        Self {
            step: 0,
            smoothed: 0.0,
            slow_for: 0.0,
            on_time_for: 0.0,
            patience: PATIENCE_SECONDS,
            trying: false,
            since_change: 0.0,
            descent: None,
            futile_for: 0.0,
            futile_hold: FUTILE_SECONDS,
            decided_on: 0.0,
        }
    }
}

impl AutoScale {
    pub fn scale(&self) -> f32 {
        STEPS[self.step]
    }

    /// The average frame time, in seconds, that decided the last change.
    pub fn decided_on(&self) -> f32 {
        self.decided_on
    }

    /// Takes a frame's duration and the display's period (both in seconds); `settling` while
    /// slow frames are expected and mean nothing (a visualization compiling). Returns the
    /// scale to draw the next frame at.
    pub fn update(&mut self, frame: f32, period: f32, settling: bool) -> f32 {
        let frame = frame.min(HITCH_SECONDS);
        self.smoothed = if self.smoothed == 0.0 {
            frame
        } else {
            let share = 1.0 - (-frame / SMOOTHING_SECONDS).exp();
            self.smoothed + (frame - self.smoothed) * share
        };
        self.since_change += frame;
        self.futile_for = (self.futile_for - frame).max(0.0);
        if settling {
            self.slow_for = 0.0;
            self.on_time_for = 0.0;
            return self.scale();
        }
        let ratio = self.smoothed / period.max(1e-4);
        self.slow_for = if ratio > SLOW {
            self.slow_for + frame
        } else {
            0.0
        };
        self.on_time_for = if ratio <= ON_TIME {
            self.on_time_for + frame
        } else {
            0.0
        };
        if self.trying && self.since_change >= PROVEN_SECONDS {
            self.trying = false;
            self.patience = PATIENCE_SECONDS;
        }
        if ratio <= SLOW && self.since_change >= SLOW_SECONDS {
            // No longer slow: coming down worked.
            self.descent = None;
        }
        if self.slow_for >= SLOW_SECONDS && self.futile_for == 0.0 {
            if self.step + 1 < STEPS.len() {
                if self.trying {
                    // The step up did not hold: wait longer before the next try.
                    self.patience = (self.patience * 2.0).min(MAX_PATIENCE_SECONDS);
                }
                self.descent.get_or_insert((self.step, self.smoothed));
                self.change(self.step + 1, false);
            } else if let Some((from, before)) = self.descent.take()
                && self.smoothed > before * WORTH_IT
            {
                // At the smallest size and no faster for it: the size is not the cause.
                self.futile_for = self.futile_hold;
                self.futile_hold = (self.futile_hold * 2.0).min(MAX_FUTILE_SECONDS);
                self.change(from, false);
            }
        } else if self.step > 0 {
            let wait = if self.trying {
                NEXT_STEP_SECONDS
            } else {
                self.patience
            };
            if self.on_time_for >= wait {
                self.descent = None;
                self.change(self.step - 1, true);
            }
        }
        self.scale()
    }

    fn change(&mut self, step: usize, trying: bool) {
        self.step = step;
        self.trying = trying;
        self.since_change = 0.0;
        self.slow_for = 0.0;
        self.on_time_for = 0.0;
        // The picture's cost just changed: the average starts over from the next frame.
        self.decided_on = self.smoothed;
        self.smoothed = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: f32 = 1.0 / 60.0;

    /// Runs `auto` for `seconds` against a GPU that takes `cost(scale)` seconds a frame,
    /// with vertical sync (a frame never shorter than the period). Returns the scales it
    /// went through and the share of the time spent on slow frames.
    fn run(auto: &mut AutoScale, seconds: f32, cost: impl Fn(f32) -> f32) -> (Vec<f32>, f32) {
        let mut scales = vec![auto.scale()];
        let (mut elapsed, mut slow) = (0.0, 0.0);
        while elapsed < seconds {
            let frame = cost(auto.scale()).max(PERIOD);
            elapsed += frame;
            if frame > PERIOD * SLOW {
                slow += frame;
            }
            let scale = auto.update(frame, PERIOD, false);
            if scale != *scales.last().unwrap() {
                scales.push(scale);
            }
        }
        (scales, slow / elapsed)
    }

    #[test]
    fn a_fast_machine_stays_at_full_size() {
        let (scales, slow) = run(&mut AutoScale::default(), 300.0, |_| 0.006);
        assert_eq!(scales, [1.0]);
        assert_eq!(slow, 0.0);
    }

    #[test]
    fn a_slow_machine_comes_down_to_what_it_can_hold() {
        // 4 ms whatever the size, 22 ms more for a full-size picture (a 4K window on a small
        // GPU): 26 ms at 1, 20 ms at 0.85, 15 ms at 0.7.
        let cost = |scale: f32| 0.004 + 0.022 * scale * scale;
        let mut auto = AutoScale::default();
        let (scales, _) = run(&mut auto, 5.0, cost);
        // Slow at 1 and 0.85 (20 ms is 1.2 periods), on time at 0.7: there within seconds.
        assert_eq!(scales, [1.0, 0.85, 0.7]);
    }

    #[test]
    fn a_machine_at_its_limit_is_rarely_disturbed() {
        // On time at 0.7, slow at 0.85: every try upward fails. Over an hour, tries get rare
        // (one every two minutes at most) and slow frames stay a small share of the time.
        let cost = |scale: f32| 0.004 + 0.022 * scale * scale;
        let mut auto = AutoScale::default();
        run(&mut auto, 600.0, cost);
        let (scales, slow) = run(&mut auto, 3600.0, cost);
        let tries = scales.iter().filter(|&&s| s == 0.85).count();
        assert!(tries <= 31, "{tries} tries in an hour");
        assert!(
            slow < 0.02,
            "{:.1}% of the hour on slow frames",
            slow * 100.0
        );
        assert!(scales.iter().all(|&s| s == 0.7 || s == 0.85), "{scales:?}");
    }

    #[test]
    fn frames_that_the_size_does_not_shorten_keep_the_full_size() {
        // 25 ms whatever the size (the cost is elsewhere): it comes all the way down, finds
        // the frames no shorter, and goes back to full size for two minutes.
        let mut auto = AutoScale::default();
        let (scales, _) = run(&mut auto, 100.0, |_| 0.025);
        assert_eq!(scales, [1.0, 0.85, 0.7, 0.6, 0.5, 1.0]);
        // It tries again later, more and more rarely: in an hour, a small share of the time
        // is spent below full size.
        let mut auto = AutoScale::default();
        let (scales, _) = run(&mut auto, 3600.0, |_| 0.025);
        let descents = scales.iter().filter(|&&s| s == 0.5).count();
        assert!(
            (2..=6).contains(&descents),
            "{descents} descents in an hour"
        );
    }

    #[test]
    fn whole_periods_do_not_hide_a_step_that_helps() {
        // Strict vertical sync: a frame lasts a whole number of periods. 36 ms of work at
        // full size is three periods; two at 0.85 and 0.7 (no change between them); one at
        // 0.6, on time. The steps that show nothing must not stop the descent.
        let work = |scale: f32| 0.004 + 0.032 * scale * scale;
        let synced = |scale: f32| (work(scale) / PERIOD).ceil() * PERIOD;
        let mut auto = AutoScale::default();
        let (scales, _) = run(&mut auto, 6.0, synced);
        assert_eq!(scales, [1.0, 0.85, 0.7, 0.6]);
    }

    #[test]
    fn it_climbs_back_when_the_load_goes() {
        // A heavy visualization, then a light one.
        let mut auto = AutoScale::default();
        run(&mut auto, 10.0, |scale| 0.004 + 0.03 * scale * scale);
        assert!(auto.scale() < 0.85);
        // The first step up after 8 s on time, the next ones 3 s apart.
        let (scales, _) = run(&mut auto, 20.0, |_| 0.005);
        assert_eq!(*scales.last().unwrap(), 1.0, "{scales:?}");
    }

    #[test]
    fn compiling_and_hitches_do_not_lower_it() {
        let mut auto = AutoScale::default();
        // Two seconds of 50 ms frames while a visualization compiles.
        for _ in 0..40 {
            auto.update(0.05, PERIOD, true);
        }
        assert_eq!(auto.scale(), 1.0);
        // One half-second hitch among good frames.
        for i in 0..600 {
            auto.update(if i == 300 { 0.5 } else { PERIOD }, PERIOD, false);
        }
        assert_eq!(auto.scale(), 1.0);
    }
}

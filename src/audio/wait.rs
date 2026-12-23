//! How long sound waits between entering the ring and the publication of the features it is
//! part of: the part of the sound-to-screen latency that is the analysis's own (the poll, the
//! wait for the hop to fill, the analysis itself).
//!
//! Measured on the analysis thread alone, so the audio callback does nothing more: a batch of
//! frames is stamped when a wake-up first sees it in the ring (it entered at most one wake-up
//! interval before, half of one on average, which the caller adds).

use std::collections::VecDeque;
use std::time::Instant;

/// Batches kept at most: a wake-up adds one and most publications empty them all.
const BATCHES: usize = 64;

pub struct Wait {
    /// Frames seen and not yet part of published features, oldest first.
    batches: VecDeque<(usize, Instant)>,
    held: usize,
}

impl Default for Wait {
    fn default() -> Self {
        Self {
            batches: VecDeque::with_capacity(BATCHES),
            held: 0,
        }
    }
}

impl Wait {
    /// `frames` more were read from the ring, first seen at `seen`.
    pub fn arrived(&mut self, frames: usize, seen: Instant) {
        let full = self.batches.len() == BATCHES;
        match self.batches.back_mut() {
            // (Never in practice. The last batch's older stamp stands for them: no allocation.)
            Some(last) if full => last.0 += frames,
            _ => self.batches.push_back((frames, seen)),
        }
        self.held += frames;
    }

    /// Features were published at `now` with `pending` frames left for the next hop: how long
    /// the frames they cover waited, on average, in milliseconds (none: they cover no frame).
    pub fn published(&mut self, pending: usize, now: Instant) -> Option<f32> {
        let covered = self.held.saturating_sub(pending);
        let mut left = covered;
        let mut frame_seconds = 0.0f64;
        while left > 0 {
            let Some(front) = self.batches.front_mut() else {
                break;
            };
            let taken = front.0.min(left);
            frame_seconds += taken as f64 * now.duration_since(front.1).as_secs_f64();
            front.0 -= taken;
            left -= taken;
            if front.0 == 0 {
                self.batches.pop_front();
            }
        }
        self.held -= covered;
        (covered > 0).then(|| (frame_seconds / covered as f64 * 1000.0) as f32)
    }

    /// Forgets what it holds (another stream).
    pub fn clear(&mut self) {
        self.batches.clear();
        self.held = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn frames_wait_from_being_seen_to_being_published() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut wait = Wait::default();
        // 480 frames at 0 ms and at 10 ms; a hop of 512 is published at 11 ms.
        wait.arrived(480, at(0));
        assert_eq!(wait.published(480, at(1)), None);
        wait.arrived(480, at(10));
        let ms = wait.published(448, at(11)).unwrap();
        // 480 frames waited 11 ms and 32 waited 1 ms.
        let expected = (480.0 * 11.0 + 32.0 * 1.0) / 512.0;
        assert!((ms - expected).abs() < 1e-3, "{ms} ms, not {expected}");
        // The 448 left wait for the next hop.
        wait.arrived(480, at(20));
        let ms = wait.published(416, at(21)).unwrap();
        let expected = (448.0 * 11.0 + 64.0 * 1.0) / 512.0;
        assert!((ms - expected).abs() < 1e-3, "{ms} ms, not {expected}");
    }

    #[test]
    fn more_batches_than_it_keeps_are_still_counted() {
        let start = Instant::now();
        let mut wait = Wait::default();
        for _ in 0..BATCHES + 10 {
            wait.arrived(10, start);
        }
        let ms = wait.published(0, start + Duration::from_millis(4)).unwrap();
        assert!((ms - 4.0).abs() < 1e-3);
        assert_eq!(wait.published(0, start), None);
    }
}

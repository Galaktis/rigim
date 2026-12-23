//! A microphone's noise floor.
//!
//! A room is never silent: a microphone hears its hiss and hum, and the automatic gain lifts
//! them into the picture. The floor is the quietest moment of the last seconds (minimum
//! statistics): music has gaps between its hits where only the room is left, noise has no
//! such gaps. Below a little more than that floor, nothing is taken to be playing.

/// The quietest moment is looked for over this many windows of this length: ten seconds.
const WINDOWS: usize = 10;
const WINDOW_SECONDS: f32 = 1.0;
/// Never more than this (-50 dBFS): a held note has no gaps either, and would otherwise
/// become its own floor and be gated out. Louder rooms than that are not gated in full.
const MAX_FLOOR_RMS: f32 = 3.2e-3;

pub struct NoiseFloor {
    /// The quietest RMS of each of the last windows (a ring), and of the one being heard.
    quietest: [f32; WINDOWS],
    next: usize,
    filled: usize,
    current: f32,
    seconds: f32,
}

impl Default for NoiseFloor {
    fn default() -> Self {
        Self {
            quietest: [0.0; WINDOWS],
            next: 0,
            filled: 0,
            current: f32::MAX,
            seconds: 0.0,
        }
    }
}

impl NoiseFloor {
    /// Feeds one hop's raw RMS; returns the floor (0 until a first window has been heard).
    pub fn push(&mut self, rms: f32, dt: f32) -> f32 {
        self.current = self.current.min(rms);
        self.seconds += dt;
        if self.seconds >= WINDOW_SECONDS {
            self.seconds -= WINDOW_SECONDS;
            self.quietest[self.next] = self.current;
            self.next = (self.next + 1) % WINDOWS;
            self.filled = (self.filled + 1).min(WINDOWS);
            self.current = f32::MAX;
        }
        self.floor()
    }

    pub fn floor(&self) -> f32 {
        let heard = self.quietest[..self.filled].iter().copied();
        let quietest = heard.fold(f32::MAX, f32::min).min(self.current);
        if self.filled == 0 {
            0.0
        } else {
            quietest.min(MAX_FLOOR_RMS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.01;

    #[test]
    fn the_floor_is_the_quietest_moment_of_the_last_seconds() {
        let mut floor = NoiseFloor::default();
        assert_eq!(floor.push(0.001, DT), 0.0, "nothing known yet");
        // Hits over a room's noise: the gaps between them say what the room is.
        let mut last = 0.0;
        for hop in 0..1500 {
            let rms = if hop % 50 < 5 { 0.2 } else { 0.001 };
            last = floor.push(rms, DT);
        }
        assert_eq!(last, 0.001);
        // The room gets quieter: known at once. Louder: after ten seconds.
        assert_eq!(floor.push(0.0005, DT), 0.0005);
        for _ in 0..500 {
            last = floor.push(0.002, DT);
        }
        assert_eq!(last, 0.0005);
        for _ in 0..700 {
            last = floor.push(0.002, DT);
        }
        assert_eq!(last, 0.002);
    }

    #[test]
    fn a_held_sound_does_not_become_its_own_floor() {
        let mut floor = NoiseFloor::default();
        let mut last = 0.0;
        for _ in 0..2000 {
            last = floor.push(0.1, DT);
        }
        assert_eq!(last, MAX_FLOOR_RMS);
    }
}

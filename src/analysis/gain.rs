//! Automatic gain: a slow loudness envelope, so quiet and loud tracks both fill the screen.

/// The loudness (RMS, after gain) the envelope is pulled to.
const TARGET_RMS: f32 = 0.2;
/// The envelope rises within ~this many seconds when the music gets louder…
const ATTACK_SECONDS: f32 = 0.3;
/// …and falls this slowly when it gets quieter: a quiet bridge stays quieter than the chorus,
/// but a quiet track after a loud one is lifted within ~10 s.
const RELEASE_SECONDS: f32 = 5.0;
/// Gain limits: never amplify hiss into a wall of light, never crush a loud master to nothing.
const MIN_GAIN: f32 = 0.25;
const MAX_GAIN: f32 = 30.0;
/// A clean stream (what the computer plays, a file) has no hiss of its own: it can be lifted
/// much further. What the computer plays is captured after the system's volume, so a volume
/// turned down to a few percent arrives 40 to 50 dB down; without this the picture fades
/// with the volume knob.
const CLEAN_MAX_GAIN: f32 = 1000.0;

/// The envelope starts from the stream's first sound, not from a guess (a quiet stream would
/// wait half a minute, at the slow rate, to be lifted), and for its first second it jumps
/// to any louder hop at once (the first hop may be the start of a fade-in). It never drops
/// fast: the quiet between two hits is not the stream's level.
const FINDING_SECONDS: f32 = 1.0;

pub struct Gain {
    envelope: f32,
    max: f32,
    /// Seconds of sound heard so far (up to `FINDING_SECONDS`).
    heard: f32,
}

impl Default for Gain {
    fn default() -> Self {
        Self {
            envelope: TARGET_RMS,
            max: MAX_GAIN,
            heard: 0.0,
        }
    }
}

impl Gain {
    /// Whether the stream is a clean digital one (see `CLEAN_MAX_GAIN`) or may carry noise
    /// (a microphone).
    pub fn set_clean(&mut self, clean: bool) {
        self.max = if clean { CLEAN_MAX_GAIN } else { MAX_GAIN };
    }

    /// Feeds one hop's raw RMS and returns the gain to apply. Silence freezes the envelope, so
    /// the gain doesn't climb while nothing plays and blast the next track's first notes.
    pub fn update(&mut self, rms: f32, dt: f32, silent: bool) -> f32 {
        if !silent {
            let finding = self.heard < FINDING_SECONDS;
            if self.heard == 0.0 || (finding && rms > self.envelope) {
                self.envelope = rms;
            } else {
                let seconds = if rms > self.envelope {
                    ATTACK_SECONDS
                } else {
                    RELEASE_SECONDS
                };
                self.envelope += (rms - self.envelope) * (1.0 - (-dt / seconds).exp());
            }
            self.heard = (self.heard + dt).min(FINDING_SECONDS);
        }
        (TARGET_RMS / self.envelope.max(f32::MIN_POSITIVE)).clamp(MIN_GAIN, self.max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(rms: f32) -> f32 {
        let mut gain = Gain::default();
        (0..10_000).fold(0.0, |_, _| gain.update(rms, 0.01, false))
    }

    #[test]
    fn quiet_and_loud_end_up_alike() {
        let quiet = settle(0.02) * 0.02;
        let loud = settle(0.5) * 0.5;
        assert!((quiet - TARGET_RMS).abs() < 0.01, "{quiet}");
        assert!((loud - TARGET_RMS).abs() < 0.01, "{loud}");
    }

    #[test]
    fn gain_is_bounded() {
        assert_eq!(settle(1e-6), MAX_GAIN);
        assert_eq!(settle(100.0), MIN_GAIN);
    }

    #[test]
    fn a_quiet_stream_is_lifted_within_seconds() {
        // 20 dB under the target: lifted most of the way after 2 s, not after half a minute.
        let mut gain = Gain::default();
        let after = (0..200).fold(0.0, |_, _| gain.update(0.02, 0.01, false));
        assert!(after * 0.02 > TARGET_RMS * 0.7, "{}", after * 0.02);
    }

    #[test]
    fn a_clean_stream_is_lifted_further() {
        // 50 dB under a normal level: the system's volume turned down to a few percent.
        let mut gain = Gain::default();
        gain.set_clean(true);
        let lifted = (0..10_000).fold(0.0, |_, _| gain.update(0.0006, 0.01, false)) * 0.0006;
        assert!((lifted - TARGET_RMS).abs() < 0.01, "{lifted}");
        assert!(settle(0.0006) * 0.0006 < TARGET_RMS * 0.2);
    }

    #[test]
    fn silence_freezes_the_envelope() {
        let mut gain = Gain::default();
        let before = gain.update(0.2, 0.01, false);
        for _ in 0..1_000 {
            gain.update(0.0, 0.01, true);
        }
        assert_eq!(gain.update(0.0, 0.01, true), before);
    }
}

//! Audio analysis: mono samples in, `AudioFeatures` out at a fixed hop, decoupled from the
//! frame rate. It knows nothing of sound cards or Bevy, so tests feed it synthetic signals.
//!
//! Everything is allocated in `Analyzer::new`; `push` never allocates.

pub mod bars;
mod chroma;
mod floor;
mod gain;
pub mod grid;
mod onset;
mod resample;
mod spectrum;
mod stereo;
mod structure;
mod summary;
mod tempo;
mod thump;
mod voices;

use bars::Bars;
use chroma::Chroma;
pub use chroma::{PITCH_CLASSES, Tonality};
use floor::NoiseFloor;
use gain::Gain;
use onset::Onset;
use resample::Resampler;
use spectrum::Spectrum;
use stereo::Stereo;
use structure::{Heard, Structure};
pub use summary::Summary;
pub use tempo::NOVELTY_LAG_SECONDS;
use tempo::Tempo;
use thump::Thump;
use voices::Voices;
pub use voices::{KICK, VOICE_COUNT, Voice};

/// FFT window: 2048 samples (~43 ms at 48 kHz) resolve the bass (~23 Hz per bin). An attack
/// shows from the hop it enters the window, but faintly at first (the window's edge weighs
/// little): the novelty curve lags the sound by ~17 ms, which `tempo` makes up for.
pub const FFT_SIZE: usize = 2048;
/// One analysis every 512 samples: ~94 per second at 48 kHz, ~11 ms apart. Both are counted
/// in samples at the analysis's own rate, 44.1 to 48 kHz: other streams are brought to it
/// first (`resample`).
pub const HOP: usize = 512;
pub const BAND_COUNT: usize = 64;
/// The latest samples, for oscilloscope-style visuals.
pub const WAVEFORM_LEN: usize = 512;

/// Below this raw RMS (-80 dBFS) for `SILENCE_SECONDS`, nothing is playing. A clean stream's
/// silence is exact zeros, so it is only silent 20 dB lower (-100 dBFS): music played with
/// the system's volume at a few percent is not silence.
const SILENCE_RMS: f32 = 1e-4;
const CLEAN_SILENCE_RMS: f32 = 1e-5;
const SILENCE_SECONDS: f32 = 0.5;
/// A stream with noise of its own (a microphone) is silent up to this many times its noise
/// floor (+3.5 dB: a room's noise moves a little), wherever that floor is.
const NOISE_GATE: f32 = 1.5;
/// Loudness reads over the newest samples only, to stay snappy.
const LEVEL_SAMPLES: usize = 1024;
/// `level` reaches 1 at this RMS after gain (the gain aims at 0.2).
const LEVEL_FULL_RMS: f32 = 0.4;

/// What the visuals see of the music at one instant. Plain data, cheap to copy around.
#[derive(Clone, Copy, Debug)]
pub struct AudioFeatures {
    /// Seconds of audio analysed so far (the end of the window).
    pub time: f64,
    /// Log-spaced bands, 20 Hz to 20 kHz, each `0..1`.
    pub bands: [f32; BAND_COUNT],
    /// Coarse levels, `0..1`: below 250 Hz, 250 Hz–4 kHz, above 4 kHz.
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    /// Loudness after automatic gain, `0..1`, and the peak sample.
    pub level: f32,
    pub peak: f32,
    /// Attack strength right now, `0..1`, and attacks so far (compare counts to catch each).
    pub onset: f32,
    pub onsets: u64,
    /// How much new sound this hop brought (the spectral flux over its recent mean, never
    /// negative): what tempo and beats are found in. An offline run keeps it for the whole
    /// song (`grid`).
    pub novelty: f32,
    /// Tempo (0 when unknown), position between beats (`0..1`, 0 on the beat), how sure the
    /// tracker is (`0..1`), and beats so far.
    pub bpm: f32,
    pub beat_phase: f32,
    pub beat_confidence: f32,
    pub beats: u64,
    /// Position in the bar of four beats (`0..1`, 0 on its first beat), bars so far, and how
    /// much the first beat stands out (`0..1`: 0 when every beat weighs the same).
    pub bar_phase: f32,
    pub bars: u64,
    pub bar_confidence: f32,
    /// How likely a kick is on the next beat, `0..1`.
    pub kick_due: f32,
    /// How much the music is building up (`0..1`: denser drums, a brighter sound, the bass
    /// falling away), and drops and changes of section so far (compare counts).
    pub buildup: f32,
    pub drops: u64,
    pub sections: u64,
    /// Harmony: how much each of the twelve notes sounds (C first, the strongest at 1), the
    /// key and how well the last seconds fit it (`0..1`), the chord and chord changes so far.
    pub chroma: [f32; PITCH_CLASSES],
    pub key: Tonality,
    pub key_confidence: f32,
    pub chord: Tonality,
    pub chords: u64,
    /// Per band, where it sits between the speakers (-1 left, 0 centered, 1 right) and how
    /// wide it is (0 a point, 1 two unrelated channels). All 0 for a mono source.
    pub pan: [f32; BAND_COUNT],
    pub width: [f32; BAND_COUNT],
    pub silent: bool,
    /// The raw level coming in and, for a microphone, the room's noise floor under it (RMS,
    /// before any gain; a floor of 0: none, or not known yet).
    pub input_rms: f32,
    pub noise_floor: f32,
    /// The mix split into kick, snare, hats, bass line and melody (see `voices`).
    pub voices: [Voice; VOICE_COUNT],
    /// The latest samples after gain, `-1..1`, oldest first.
    pub waveform: [f32; WAVEFORM_LEN],
}

impl Default for AudioFeatures {
    fn default() -> Self {
        Self {
            time: 0.0,
            bands: [0.0; BAND_COUNT],
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            level: 0.0,
            peak: 0.0,
            onset: 0.0,
            onsets: 0,
            novelty: 0.0,
            bpm: 0.0,
            beat_phase: 0.0,
            beat_confidence: 0.0,
            beats: 0,
            bar_phase: 0.0,
            bars: 0,
            bar_confidence: 0.0,
            kick_due: 0.0,
            buildup: 0.0,
            drops: 0,
            sections: 0,
            chroma: [0.0; PITCH_CLASSES],
            key: Tonality::default(),
            key_confidence: 0.0,
            chord: Tonality::default(),
            chords: 0,
            pan: [0.0; BAND_COUNT],
            width: [0.0; BAND_COUNT],
            silent: true,
            input_rms: 0.0,
            noise_floor: 0.0,
            voices: [Voice::default(); VOICE_COUNT],
            waveform: [0.0; WAVEFORM_LEN],
        }
    }
}

pub struct Analyzer {
    /// The rate of the samples pushed, and the rate the analysis works at (the same, a whole
    /// fraction of it for fast devices, a whole multiple for slow ones).
    input_rate: f32,
    sample_rate: f32,
    resampler: Resampler,
    /// The latest `FFT_SIZE` samples (a ring), and the same in order for the FFT.
    history: Vec<f32>,
    frame: Vec<f32>,
    /// The same for the side signal (half of left minus right; zeros for a mono source).
    side_resampler: Resampler,
    side_history: Vec<f32>,
    side_frame: Vec<f32>,
    stereo: Stereo,
    next: usize,
    since_hop: usize,
    samples: u64,
    silence_rms: f32,
    silent_for: f32,
    /// A stream with noise of its own: its floor is followed, and gated out.
    noisy: bool,
    floor: NoiseFloor,
    spectrum: Spectrum,
    gain: Gain,
    onset: Onset,
    tempo: Tempo,
    /// The song's beats when they are known in advance (a recording): given instead of the
    /// tracker's.
    known_beats: Option<grid::KnownBeats>,
    bars: Bars,
    structure: Structure,
    chroma: Chroma,
    /// Each voice's hits as of the last hop.
    hits: [u64; VOICE_COUNT],
    voices: Voices,
    thump: Thump,
    features: AudioFeatures,
}

impl Analyzer {
    pub fn new(sample_rate: u32) -> Self {
        let input_rate = sample_rate as f32;
        let resampler = Resampler::new(input_rate);
        let rate = resampler.output_rate(input_rate);
        let hops_per_second = rate / HOP as f32;
        let spectrum = Spectrum::new(rate);
        let bins = spectrum.log_magnitudes().len();
        Self {
            input_rate,
            sample_rate: rate,
            resampler,
            history: vec![0.0; FFT_SIZE],
            frame: vec![0.0; FFT_SIZE],
            side_resampler: Resampler::new(input_rate),
            side_history: vec![0.0; FFT_SIZE],
            side_frame: vec![0.0; FFT_SIZE],
            stereo: Stereo::default(),
            next: 0,
            since_hop: 0,
            samples: 0,
            silence_rms: SILENCE_RMS,
            silent_for: SILENCE_SECONDS,
            noisy: true,
            floor: NoiseFloor::default(),
            spectrum,
            gain: Gain::default(),
            onset: Onset::new(bins, rate / FFT_SIZE as f32, hops_per_second),
            tempo: Tempo::new(hops_per_second),
            known_beats: None,
            bars: Bars::default(),
            structure: Structure::default(),
            chroma: Chroma::new(FFT_SIZE / 2 + 1, rate / FFT_SIZE as f32),
            hits: [0; VOICE_COUNT],
            voices: Voices::new(FFT_SIZE / 2 + 1, rate / FFT_SIZE as f32),
            thump: Thump::new(rate),
            features: AudioFeatures::default(),
        }
    }

    /// Tells the analysis whether the stream is a clean digital one (what the computer plays,
    /// a file: it may be very quiet, and is lifted as far as it takes) or one with noise of
    /// its own (a microphone: its quiet is hiss, not music).
    pub fn set_clean(&mut self, clean: bool) {
        self.gain.set_clean(clean);
        self.noisy = !clean;
        self.silence_rms = if clean {
            CLEAN_SILENCE_RMS
        } else {
            SILENCE_RMS
        };
    }

    /// The rate of the samples `push` takes.
    pub fn input_rate(&self) -> f32 {
        self.input_rate
    }

    /// Seconds of audio between two sets of features.
    /// Gives the song's beats (seconds, rising), found beforehand with the whole song in hand
    /// (`grid`): tempo, phase and beat counts then come from them, from the first bar on, and
    /// bars and kicks due are counted on them, or read from the song's bars when those were
    /// found too (`bars::KnownMeter`, on these beats). Fewer than two beats: the tracker stays.
    pub fn set_known_beats(&mut self, beats: Vec<f64>, meter: Option<bars::KnownMeter>) {
        self.known_beats = grid::KnownBeats::new(beats);
        if let (Some(_), Some(meter)) = (&self.known_beats, meter) {
            self.bars.set_known(meter);
        }
    }

    /// Frames taken in (at the input's rate) that the next hop still waits to be filled with.
    pub fn pending_input_frames(&self) -> usize {
        (self.since_hop as f32 * self.input_rate / self.sample_rate) as usize
    }

    pub fn hop_seconds(&self) -> f64 {
        HOP as f64 / self.sample_rate as f64
    }

    /// Feeds mono samples; `on_hop` gets the features after each hop they complete.
    pub fn push(&mut self, samples: &[f32], mut on_hop: impl FnMut(&AudioFeatures)) {
        for &sample in samples {
            self.feed(sample, 0.0, &mut on_hop);
        }
    }

    /// Feeds stereo samples as `[mid, side]`: the mean of the channels, and half of left
    /// minus right. Everything is analysed on the mid signal; the side signal only places
    /// the bands between the speakers.
    pub fn push_stereo(&mut self, frames: &[[f32; 2]], mut on_hop: impl FnMut(&AudioFeatures)) {
        for &[mid, side] in frames {
            self.feed(mid, side, &mut on_hop);
        }
    }

    fn feed(&mut self, mid: f32, side: f32, on_hop: &mut impl FnMut(&AudioFeatures)) {
        // Two resamplers of the same kind, fed alike: they give the same number of samples.
        let count = self.resampler.push(mid);
        self.side_resampler.push(side);
        for k in 0..count {
            self.history[self.next] = self.resampler.output(k);
            self.thump.push(self.history[self.next]);
            self.side_history[self.next] = self.side_resampler.output(k);
            self.next = (self.next + 1) % FFT_SIZE;
            self.samples += 1;
            self.since_hop += 1;
            if self.since_hop == HOP {
                self.since_hop = 0;
                self.analyse();
                on_hop(&self.features);
            }
        }
    }

    fn analyse(&mut self) {
        let dt = HOP as f32 / self.sample_rate;
        let (newer, older) = self.history.split_at(self.next);
        self.frame[..older.len()].copy_from_slice(older);
        self.frame[older.len()..].copy_from_slice(newer);

        let recent = &self.frame[FFT_SIZE - LEVEL_SAMPLES..];
        let rms = (recent.iter().map(|s| s * s).sum::<f32>() / LEVEL_SAMPLES as f32).sqrt();
        let peak = recent.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let floor = if self.noisy {
            self.floor.push(rms, dt)
        } else {
            0.0
        };
        self.silent_for = if rms < self.silence_rms.max(floor * NOISE_GATE) {
            self.silent_for + dt
        } else {
            0.0
        };
        let silent = self.silent_for >= SILENCE_SECONDS;
        let gain = self.gain.update(rms, dt, silent);

        let f = &mut self.features;
        f.time = self.samples as f64 / self.sample_rate as f64;
        f.silent = silent;
        f.input_rms = rms;
        f.noise_floor = floor;
        f.level = (rms * gain / LEVEL_FULL_RMS).clamp(0.0, 1.0);
        f.peak = (peak * gain).clamp(0.0, 1.0);
        for (out, &s) in f
            .waveform
            .iter_mut()
            .zip(&self.frame[FFT_SIZE - WAVEFORM_LEN..])
        {
            *out = (s * gain).clamp(-1.0, 1.0);
        }
        let levels = self.spectrum.process(&self.frame, gain, &mut f.bands);
        (f.bass, f.mid, f.treble) = (levels.bass, levels.mid, levels.treble);
        let (newer, older) = self.side_history.split_at(self.next);
        self.side_frame[..older.len()].copy_from_slice(older);
        self.side_frame[older.len()..].copy_from_slice(newer);
        self.stereo.process(
            &self.side_frame,
            gain,
            &self.spectrum,
            dt,
            &mut f.pan,
            &mut f.width,
        );

        let onset = self.onset.process(self.spectrum.log_magnitudes(), dt);
        let thump = self.thump.hop(dt, silent);
        f.voices = self.voices.process(
            self.spectrum.power(),
            onset.strength > 0.0,
            onset.ranges,
            thump,
            dt,
            silent,
        );
        let harmony = self.chroma.process(self.voices.harmonic(), dt, silent);
        f.chroma = harmony.chroma;
        f.key = harmony.key;
        f.key_confidence = harmony.key_confidence;
        f.chord = harmony.chord;
        f.chords = harmony.chords;
        f.onset = onset.strength;
        f.onsets += onset.fired as u64;
        f.novelty = onset.novelty;
        // (The tracker runs either way: its state costs little, and it stays warm.)
        let tracked = self.tempo.push(onset.novelty, silent);
        let beat = match &mut self.known_beats {
            Some(known) => known.at(f.time),
            None => tracked,
        };
        f.bpm = beat.bpm;
        f.beat_phase = beat.phase;
        f.beat_confidence = beat.confidence;
        f.beats = beat.count;
        let kick = &f.voices[voices::KICK];
        let meter = self.bars.push(&beat, kick.level, kick.hits);
        f.bar_phase = meter.bar_phase;
        f.bars = meter.bars;
        f.bar_confidence = meter.confidence;
        f.kick_due = meter.kick_due;

        let new_hits = |v: usize| f.voices[v].hits.saturating_sub(self.hits[v]) as u32;
        let heard = Heard {
            bands: &f.bands,
            bass: f.bass,
            kick_hit: new_hits(voices::KICK) > 0,
            drum_hits: new_hits(voices::SNARE) + new_hits(voices::HATS),
            bar_phase: meter.bar_phase,
            bar_confidence: meter.confidence,
            silent,
        };
        let shape = self.structure.push(&heard, dt);
        f.buildup = shape.buildup;
        f.drops = shape.drops;
        f.sections = shape.sections;
        for (seen, voice) in self.hits.iter_mut().zip(&f.voices) {
            *seen = voice.hits;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// A deterministic noise source (no `rand` dependency for tests).
    struct Noise(u32);

    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 8) as f32 / (1 << 23) as f32 - 1.0
        }
    }

    /// Short noise bursts (drum-like hits) at `bpm`, for `seconds`, with quiet noise between.
    fn hits(bpm: f32, seconds: f32) -> Vec<f32> {
        let mut noise = Noise(7);
        let period = (60.0 / bpm * RATE as f32) as usize;
        let hit = RATE as usize / 50; // 20 ms
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                let into = i % period;
                let envelope = if into < hit {
                    1.0 - into as f32 / hit as f32
                } else {
                    0.0
                };
                noise.next() * (0.6 * envelope + 0.01)
            })
            .collect()
    }

    fn analyse(samples: &[f32]) -> Vec<AudioFeatures> {
        let mut analyzer = Analyzer::new(RATE);
        let mut out = Vec::new();
        analyzer.push(samples, |f| out.push(*f));
        out
    }

    #[test]
    fn one_set_of_features_per_hop() {
        let frames = analyse(&vec![0.0; HOP * 10 + 100]);
        assert_eq!(frames.len(), 10);
        let last = frames.last().unwrap();
        assert!((last.time - (HOP * 10) as f64 / RATE as f64).abs() < 1e-9);
    }

    #[test]
    fn silence_is_silent() {
        let frames = analyse(&vec![0.0; RATE as usize * 3]);
        let last = frames.last().unwrap();
        assert!(last.silent);
        assert_eq!((last.onsets, last.beats), (0, 0));
        assert_eq!(last.bpm, 0.0);
        assert_eq!(last.level, 0.0);
    }

    #[test]
    fn known_beats_are_on_time_from_the_first() {
        // Hits every half second from the start; the beats are given.
        let samples = hits(120.0, 6.0);
        let mut analyzer = Analyzer::new(RATE);
        analyzer.set_known_beats((0..12).map(|k| k as f64 * 0.5).collect(), None);
        let mut frames = Vec::new();
        analyzer.push(&samples, |f| frames.push(*f));
        let hop = HOP as f64 / RATE as f64;
        for k in 1..11u64 {
            // The first hop at or after beat k: it is counted, and the phase is just past 0.
            let f = frames.iter().find(|f| f.time >= k as f64 * 0.5).unwrap();
            assert_eq!(f.beats, k + 1, "beat {k}");
            assert!(
                f.beat_phase < (hop / 0.5) as f32 + 1e-4,
                "beat {k}: phase {}",
                f.beat_phase
            );
            assert_eq!(f.beat_confidence, 1.0);
            assert!((f.bpm - 120.0).abs() < 0.01);
        }
        // The live tracker alone knows no tempo this early.
        let alone = analyse(&samples);
        assert_eq!(alone.iter().find(|f| f.time >= 0.5).unwrap().bpm, 0.0);
    }

    #[test]
    fn steady_hits_give_their_tempo() {
        for bpm in [90.0, 120.0, 140.0] {
            let frames = analyse(&hits(bpm, 15.0));
            let last = frames.last().unwrap();
            assert!(
                (last.bpm - bpm).abs() < 2.0,
                "{bpm} BPM read as {} BPM",
                last.bpm
            );
            assert!(
                last.beat_confidence > 0.3,
                "confidence {}",
                last.beat_confidence
            );
        }
    }

    #[test]
    fn a_new_tempo_is_followed_after_a_long_one() {
        // Forty seconds at 100 BPM, long enough to be remembered, then 140 BPM.
        let mut samples = hits(100.0, 40.2);
        samples.extend(hits(140.0, 12.0));
        let frames = analyse(&samples);
        let held = frames.iter().find(|f| f.time >= 39.0).unwrap();
        assert!((held.bpm - 100.0).abs() < 2.0, "read as {}", held.bpm);
        // The fit looks at six seconds: once they are all at the new tempo, it is read.
        for f in frames.iter().filter(|f| f.time >= 48.0) {
            assert!(
                (f.bpm - 140.0).abs() < 2.0,
                "{} BPM at {:.1} s",
                f.bpm,
                f.time
            );
        }
    }

    #[test]
    fn beats_land_on_the_hits() {
        let bpm = 120.0;
        let frames = analyse(&hits(bpm, 15.0));
        let period = 60.0 / bpm as f64;
        // Once locked (the last 5 s), the phase on each hit's first hop is near 0.
        let on_hits: Vec<f32> = frames
            .iter()
            .filter(|f| f.time > 10.0)
            .filter(|f| f.time.rem_euclid(period) < HOP as f64 / RATE as f64)
            .map(|f| f.beat_phase)
            .collect();
        assert!(!on_hits.is_empty());
        for phase in on_hits {
            // Within ~10 ms of the hit (the hop itself spans 10.7 ms).
            let off = phase.min(1.0 - phase);
            assert!(off < 0.025, "phase {phase} on a hit");
        }
        // About one beat per hit once a tempo is known (from 2.5 s on).
        let beats = frames.last().unwrap().beats as f64;
        let expected = (15.0 - 2.5) / period;
        assert!(
            (beats - expected).abs() <= 3.0,
            "{beats} beats, {expected} expected"
        );
    }

    /// Hits whose tempo glides from `from` to `to` BPM over `seconds` (a band speeding up, a
    /// DJ's pitch fader), and when each hit starts.
    fn gliding_hits(from: f32, to: f32, seconds: f32) -> (Vec<f32>, Vec<f64>) {
        let mut noise = Noise(7);
        let total = (seconds * RATE as f32) as usize;
        let hit = RATE as usize / 50; // 20 ms
        let mut times = Vec::new();
        let mut next_hit = 0.0f64;
        let mut into = usize::MAX;
        let samples = (0..total)
            .map(|i| {
                if i as f64 >= next_hit {
                    let bpm = from + (to - from) * i as f32 / total as f32;
                    next_hit += 60.0 / bpm as f64 * RATE as f64;
                    times.push(i as f64 / RATE as f64);
                    into = 0;
                }
                let envelope = if into < hit {
                    1.0 - into as f32 / hit as f32
                } else {
                    0.0
                };
                into = into.saturating_add(1);
                noise.next() * (0.6 * envelope + 0.01)
            })
            .collect();
        (samples, times)
    }

    #[test]
    fn a_drifting_tempo_loses_no_beat() {
        // The best candidate tempo changes every few seconds: each beat must still count.
        let (samples, times) = gliding_hits(105.0, 135.0, 40.0);
        let frames = analyse(&samples);
        // Counting starts with the first tempo estimate.
        let known_from = frames.iter().find(|f| f.bpm > 0.0).unwrap().time;
        let expected = times.iter().filter(|&&t| t > known_from).count() as i64;
        let beats = frames.last().unwrap().beats as i64;
        assert!(
            (beats - expected).abs() <= 3,
            "{beats} beats for {expected} hits"
        );
    }

    /// A dance beat at `bpm` for `seconds`: bars of sixteen sixteenth notes with a kick on every
    /// beat, a soft hit on every eighth note, and loud accents at the `accents` positions.
    fn groove(bpm: f32, accents: &[usize], seconds: f32) -> Vec<f32> {
        let mut noise = Noise(11);
        let sixteenth = 60.0 / bpm as f64 / 4.0 * RATE as f64;
        let hit = RATE as usize / 50; // 20 ms
        let mut level = 0.0;
        let mut into = usize::MAX;
        let mut next = 0usize;
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                if i as f64 >= next as f64 * sixteenth {
                    let position = next % 16;
                    next += 1;
                    if accents.contains(&position) {
                        (level, into) = (0.6, 0);
                    } else if position.is_multiple_of(4) {
                        (level, into) = (0.35, 0);
                    } else if position.is_multiple_of(2) {
                        (level, into) = (0.2, 0);
                    }
                }
                let envelope = if into < hit {
                    1.0 - into as f32 / hit as f32
                } else {
                    0.0
                };
                into = into.saturating_add(1);
                noise.next() * (level * envelope + 0.01)
            })
            .collect()
    }

    #[test]
    fn syncopated_accents_keep_the_tempo() {
        // Three accents spread over the bar pull toward 3/4 of the tempo (90 BPM for 120); a
        // tresillo (3 + 3 + 2 sixteenths) toward 3/2 of it (180). The eighth notes under them
        // say which pulse is the beat.
        for accents in [&[0, 5, 11][..], &[0, 3, 6, 8, 11, 14]] {
            let frames = analyse(&groove(120.0, accents, 30.0));
            let settled = &frames[frames.len() / 3..];
            let on_tempo = settled
                .iter()
                .filter(|f| (f.bpm - 120.0).abs() < 3.0)
                .count();
            assert!(
                on_tempo * 10 >= settled.len() * 9,
                "accents {accents:?}: on 120 BPM for {on_tempo} hops of {} (last: {} BPM)",
                settled.len(),
                settled.last().unwrap().bpm
            );
        }
    }

    #[test]
    fn hits_are_onsets() {
        let frames = analyse(&hits(120.0, 10.0));
        let onsets = frames.last().unwrap().onsets;
        assert!((18..=21).contains(&onsets), "{onsets} onsets for 20 hits");
    }

    /// A decaying tone (a drum when short, a note when long) every `every` seconds.
    fn tones(hz: &[f32], decay: f32, every: f32, seconds: f32) -> Vec<f32> {
        let period = (every * RATE as f32) as usize;
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                let n = i / period;
                let t = (i % period) as f32 / RATE as f32;
                let hz = hz[n % hz.len()];
                // A few harmonics, like an instrument.
                let tone: f32 = (1..=4)
                    .map(|h| (std::f32::consts::TAU * hz * h as f32 * t).sin() / h as f32)
                    .sum();
                // A short fade in, as a synth or a bowed note starts (a hard pluck is an attack).
                let fade_in = (t / 0.03).min(1.0);
                0.3 * tone * (-t / decay).exp() * fade_in
            })
            .collect()
    }

    fn voices_after(samples: &[f32]) -> (Vec<AudioFeatures>, [Voice; VOICE_COUNT]) {
        let frames = analyse(samples);
        let last = frames.last().unwrap().voices;
        (frames, last)
    }

    /// Mean level of each voice over the last half.
    fn mean_levels(frames: &[AudioFeatures]) -> [f32; VOICE_COUNT] {
        let tail = &frames[frames.len() / 2..];
        std::array::from_fn(|v| {
            tail.iter().map(|f| f.voices[v].level).sum::<f32>() / tail.len() as f32
        })
    }

    #[test]
    fn a_kick_is_a_kick() {
        // Twice a second, a thump swept from 150 down to 50 Hz, as drum machines make them.
        let period = RATE as usize / 2;
        let mut phase = 0.0f32;
        let mut noise = Noise(5);
        let samples: Vec<f32> = (0..RATE as usize * 10)
            .map(|i| {
                let t = (i % period) as f32 / RATE as f32;
                let hz = 50.0 + 100.0 * (-t / 0.02).exp();
                phase += std::f32::consts::TAU * hz / RATE as f32;
                // And the beater's click: a few milliseconds of noise.
                let click = noise.next() * (-t / 0.003).exp();
                0.8 * phase.sin() * (-t / 0.12).exp() + 0.3 * click
            })
            .collect();
        let (frames, last) = voices_after(&samples);
        assert!(
            (18..=21).contains(&last[0].hits),
            "{} kicks for 20",
            last[0].hits
        );
        // Each thump peaks high on the kick, which reads more than the bass line then.
        let peak = |v: usize| frames.iter().map(|f| f.voices[v].level).fold(0.0, f32::max);
        assert!(peak(0) > 0.8, "kick peaks at {}", peak(0));
        let on_hits = frames
            .iter()
            .filter(|f| f.time > 1.0 && f.time % 0.5 < 0.03);
        let (kick, bass) = on_hits.fold((0.0, 0.0), |(k, b), f| {
            (k + f.voices[0].level, b + f.voices[3].level)
        });
        assert!(
            kick > bass,
            "on the thumps: kick {kick} vs bass line {bass}"
        );
    }

    #[test]
    fn a_held_bass_note_is_a_bass_line() {
        let (frames, last) = voices_after(&tones(&[70.0, 90.0], 4.0, 1.0, 10.0));
        let levels = mean_levels(&frames);
        assert!(levels[3] > 0.5, "bass line {}", levels[3]);
        assert!(
            levels[3] > levels[0],
            "bass line {} vs kick {}",
            levels[3],
            levels[0]
        );
        assert!(last[0].hits <= 2, "{} kicks", last[0].hits);
    }

    #[test]
    fn a_tune_is_a_melody_and_follows_its_notes() {
        let (frames, last) = voices_after(&tones(&[440.0, 660.0], 2.0, 0.5, 10.0));
        let levels = mean_levels(&frames);
        assert!(levels[4] > 0.5, "melody {}", levels[4]);
        assert!(
            levels[4] > levels[1],
            "melody {} vs snare {}",
            levels[4],
            levels[1]
        );
        assert!(
            (15..=21).contains(&last[4].hits),
            "{} notes for 20",
            last[4].hits
        );
        // The pitch reads higher for 660 Hz (from 4.5 s) than for 440 Hz (from 5 s).
        let at = |t: f64| frames.iter().find(|f| f.time >= t).unwrap().voices[4].pitch;
        assert!(at(4.9) > at(5.4) + 0.05, "{} then {}", at(4.9), at(5.4));
    }

    #[test]
    fn noise_bursts_are_hats() {
        let mut noise = Noise(3);
        let period = RATE as usize / 4;
        let mut previous = 0.0;
        let samples: Vec<f32> = (0..RATE as usize * 10)
            .map(|i| {
                // Differenced noise: mostly high frequencies, like a hi-hat.
                let n = noise.next();
                let high = n - previous;
                previous = n;
                let t = (i % period) as f32 / RATE as f32;
                0.3 * high * (-t / 0.015).exp()
            })
            .collect();
        let (frames, last) = voices_after(&samples);
        assert!(
            (36..=41).contains(&last[2].hits),
            "{} hats for 40",
            last[2].hits
        );
        let levels = mean_levels(&frames);
        assert!(
            levels[2] > levels[4],
            "hats {} vs melody {}",
            levels[2],
            levels[4]
        );
    }

    /// A drum machine and two instruments made of sines only, none above 6.5 kHz and all faded
    /// in, so the sound is the same whatever the rate it is sampled at (16 kHz included): a
    /// kick twice a second, a snare between the kicks, hats four times a second, a bass note a
    /// second and a melody note every half second.
    fn sampled_song(rate: u32, seconds: f32) -> Vec<f32> {
        let tau = std::f64::consts::TAU;
        // A burst of `count` partials from `low` Hz, `step` Hz apart (with a stretch, so they
        // are not harmonics of one note), `t` seconds after it started.
        let burst = |t: f64, low: f64, step: f64, count: usize, decay: f64| -> f64 {
            let envelope = (-t / decay).exp() * (t / 0.002).min(1.0);
            if envelope < 1e-4 {
                return 0.0;
            }
            let sum: f64 = (0..count)
                .map(|k| {
                    let hz = low + step * k as f64 * (1.0 + 0.013 * k as f64);
                    (tau * hz * t + 1.7 * k as f64).sin()
                })
                .sum();
            sum / (count as f64).sqrt() * envelope
        };
        let note = |t: f64, hz: f64, decay: f64| -> f64 {
            let tone: f64 = (1..=4)
                .map(|h| (tau * hz * h as f64 * t).sin() / h as f64)
                .sum();
            tone * (-t / decay).exp() * (t / 0.03).min(1.0)
        };
        (0..(seconds * rate as f32) as usize)
            .map(|i| {
                let t = i as f64 / rate as f64;
                // Seconds since each instrument last started.
                let kick = t % 0.5;
                let snare = (t + 0.25) % 0.5;
                let hats = (t + 0.125) % 0.25;
                // The thump sweeps from 150 Hz down to 50 Hz; its click is a short mid burst.
                let swept = tau * (50.0 * kick + 100.0 * 0.02 * (1.0 - (-kick / 0.02).exp()));
                let thump = swept.sin() * (-kick / 0.12).exp() * (kick / 0.002).min(1.0);
                let bass_hz = if (t as usize).is_multiple_of(2) {
                    55.0
                } else {
                    73.0
                };
                let melody_hz = if ((t * 2.0) as usize).is_multiple_of(2) {
                    440.0
                } else {
                    660.0
                };
                (0.6 * thump
                    + 0.25 * burst(kick, 1_300.0, 700.0, 8, 0.003)
                    + 0.3 * burst(snare, 180.0, 310.0, 12, 0.03)
                    + 0.2 * burst(hats, 5_200.0, 80.0, 14, 0.012)
                    + 0.15 * note(t % 1.0, bass_hz, 2.0)
                    + 0.1 * note(t % 0.5, melody_hz, 1.0)) as f32
            })
            .collect()
    }

    #[test]
    fn the_same_sound_reads_the_same_at_any_rate() {
        // A sound card set to 96 or 192 kHz must not change what the visuals do.
        let hits_at = |rate: u32| -> [u64; VOICE_COUNT] {
            let mut analyzer = Analyzer::new(rate);
            let mut last = AudioFeatures::default();
            analyzer.push(&sampled_song(rate, 12.0), |f| last = *f);
            std::array::from_fn(|v| last.voices[v].hits)
        };
        let reference = hits_at(48_000);
        // The drums are heard: 24 kicks and snares, 48 hats.
        assert!(reference[0] >= 20, "kicks at 48 kHz: {reference:?}");
        assert!(reference[1] >= 20, "snares at 48 kHz: {reference:?}");
        assert!(reference[2] >= 40, "hats at 48 kHz: {reference:?}");
        for rate in [16_000, 44_100, 88_200, 96_000, 192_000] {
            let hits = hits_at(rate);
            for v in 0..VOICE_COUNT {
                let allowed = (reference[v] / 10).max(2);
                assert!(
                    hits[v].abs_diff(reference[v]) <= allowed,
                    "voice {v} at {rate} Hz: {hits:?} against {reference:?} at 48 kHz"
                );
            }
        }
    }

    /// How long after each event (its start, in seconds) `count` rises: the mean and the
    /// worst delay in milliseconds, and how many events were caught within 150 ms. A hop's
    /// features are stamped with the end of the hop, so the wait for the hop is counted.
    fn delays(
        frames: &[AudioFeatures],
        events: impl Iterator<Item = f64>,
        count: impl Fn(&AudioFeatures) -> u64,
    ) -> (f32, f32, usize) {
        let (mut sum, mut worst, mut caught) = (0.0f64, 0.0f64, 0usize);
        for event in events {
            let before = frames
                .iter()
                .take_while(|f| f.time < event)
                .last()
                .map_or(0, &count);
            let rise = frames
                .iter()
                .skip_while(|f| f.time < event)
                .take_while(|f| f.time < event + 0.15)
                .find(|f| count(f) > before);
            if let Some(frame) = rise {
                let delay = (frame.time - event) * 1000.0;
                sum += delay;
                worst = worst.max(delay);
                caught += 1;
            }
        }
        ((sum / caught.max(1) as f64) as f32, worst as f32, caught)
    }

    /// A kick every half second: a sine at `hz` (from `from_hz`, falling within 20 ms) that
    /// dies in `decay` seconds, with a click of `click` amplitude, over a held pad.
    fn sub_kicks(hz: f64, from_hz: f64, decay: f64, click: f64, seconds: f32) -> Vec<f32> {
        let tau = std::f64::consts::TAU;
        let mut noise = Noise(11);
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let k = t % 0.5;
                let swept = tau * (hz * k + (from_hz - hz) * 0.02 * (1.0 - (-k / 0.02).exp()));
                let thump = swept.sin() * (-k / decay).exp() * (k / 0.002).min(1.0);
                let tick = noise.next() as f64 * (-k / 0.003).exp();
                let pad = (tau * 220.0 * t).sin() + (tau * 277.0 * t).sin();
                (0.6 * thump + click * tick + 0.05 * pad) as f32
            })
            .collect()
    }

    #[test]
    fn a_kick_with_no_click_is_a_kick() {
        // The spectrum's kick needs the beater's click; these have a faint one or none, and
        // are heard in the samples (`thump`): 0 of 29 before.
        for (name, hz, from, decay, click) in [
            ("a long sine, no click", 50.0, 50.0, 0.3, 0.0),
            ("a short sub, a faint click", 45.0, 90.0, 0.08, 0.03),
            ("a long sine, a click", 50.0, 50.0, 0.3, 0.2),
        ] {
            let frames = analyse(&sub_kicks(hz, from, decay, click, 20.0));
            let events = (10..39).map(|k| k as f64 * 0.5);
            let (mean, worst, caught) = delays(&frames, events, |f| f.voices[0].hits);
            eprintln!("{name}: {caught}/29 kicks, mean {mean:.1} ms, worst {worst:.1} ms");
            // (9.9 ms with a click, 11.4 ms without.)
            assert!(
                caught >= 28 && mean < 16.0,
                "{name}: {caught}/29, {mean:.1} ms"
            );
            // One kick each, not two.
            let kicks = frames.last().unwrap().voices[0].hits;
            assert!((38..=41).contains(&kicks), "{name}: {kicks} kicks for 40");
        }
    }

    /// Hats four times a second (bursts of partials above 5 kHz, `hats` loud) over a held
    /// chord of `pad` amplitude with a slow tremolo.
    fn hats_under_a_pad(hats: f64, pad: f64, seconds: f32) -> Vec<f32> {
        let tau = std::f64::consts::TAU;
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let k = t % 0.25;
                let envelope = (-k / 0.012).exp() * (k / 0.002).min(1.0);
                let hat: f64 = (0..14)
                    .map(|n| {
                        let hz = 5_200.0 + 80.0 * n as f64 * (1.0 + 0.013 * n as f64);
                        (tau * hz * k + 1.7 * n as f64).sin()
                    })
                    .sum::<f64>()
                    / 14f64.sqrt()
                    * envelope;
                let chord: f64 = [220.0, 277.0, 330.0, 440.0, 554.0, 660.0, 880.0, 1320.0]
                    .iter()
                    .map(|hz| (tau * hz * t).sin())
                    .sum::<f64>()
                    / 8f64.sqrt();
                (hats * hat + pad * chord * (1.0 + 0.2 * (tau * 3.0 * t).sin())) as f32
            })
            .collect()
    }

    #[test]
    fn hats_under_a_loud_pad_are_hats() {
        // The pad 20 dB over the hats, then 28 dB: the whole spectrum's flux hardly moves
        // (48 and 7 of 58 with it alone), the hats' own range's does.
        for (hats, pad, at_least) in [(0.05, 0.5, 57), (0.02, 0.5, 45)] {
            let frames = analyse(&hats_under_a_pad(hats, pad, 20.0));
            let events = (20..78).map(|k| k as f64 * 0.25);
            let (mean, worst, caught) = delays(&frames, events, |f| f.voices[2].hits);
            eprintln!(
                "hats {hats}, pad {pad}: {caught}/58, mean {mean:.1} ms, worst {worst:.1} ms"
            );
            assert!(caught >= at_least, "hats {hats}, pad {pad}: {caught}/58");
            // The pad is no drum.
            let last = frames.last().unwrap();
            assert!(last.voices[0].hits == 0 && last.voices[1].hits <= 6);
        }
    }

    #[test]
    fn hits_are_reported_soon_after_they_start() {
        // From a hit's first sample to the features that report it. Bursts of noise every
        // half second, from 5 s on (the detectors have settled).
        let frames = analyse(&hits(120.0, 20.0));
        let events = (10..40).map(|k| k as f64 * 0.5);
        let (mean, worst, caught) = delays(&frames, events, |f| f.onsets);
        eprintln!("onsets on noise bursts: {caught}/30, mean {mean:.1} ms, worst {worst:.1} ms");
        // (9.9 ms with a plain Hann window, 7.1 ms with the leaning one.)
        assert!(
            caught == 30 && mean < 8.5,
            "{caught}/30 bursts, {mean:.1} ms on average"
        );
        // The drum kit made of sines.
        let frames = analyse(&sampled_song(RATE, 20.0));
        for (name, voice, first, every) in [
            ("kick", 0usize, 0.0, 0.5),
            ("snare", 1, 0.25, 0.5),
            ("hats", 2, 0.125, 0.25),
            ("bass line", 3, 0.0, 1.0),
            ("melody", 4, 0.0, 0.5),
        ] {
            let events = (0..200)
                .map(|k| first + k as f64 * every)
                .filter(|t| (5.0..19.5).contains(t));
            let total = ((19.5 - 5.0) / every) as usize;
            let (mean, worst, caught) = delays(&frames, events, |f| f.voices[voice].hits);
            eprintln!("{name}: {caught}/{total}, mean {mean:.1} ms, worst {worst:.1} ms");
            // Drums within a hop and a half on average (10, 10 and 13 ms measured; 17, 15 and
            // 19 ms with a plain Hann window). Notes take 30 ms (bass line) and 75 ms
            // (melody): the harmonic median needs half its history to accept one.
            let limit = if voice <= 2 { 16.0 } else { 90.0 };
            assert!(caught + 1 >= total, "{name}: {caught} of {total} caught");
            assert!(
                mean < limit,
                "{name}: reported {mean:.1} ms after it starts"
            );
        }
    }

    #[test]
    fn what_the_computer_plays_fills_the_picture_at_any_volume() {
        // The same hits 50 dB down (the system's volume at a few percent): a clean stream
        // reads like the loud one; a microphone that quiet stays quiet.
        let quiet: Vec<f32> = hits(120.0, 40.0).iter().map(|s| s * 0.003).collect();
        let level = |clean: bool, samples: &[f32]| {
            let mut analyzer = Analyzer::new(RATE);
            analyzer.set_clean(clean);
            let mut levels = Vec::new();
            analyzer.push(samples, |f| levels.push(f.level));
            let tail = &levels[levels.len() - 200..];
            tail.iter().sum::<f32>() / tail.len() as f32
        };
        let loud = level(true, &hits(120.0, 40.0));
        let clean = level(true, &quiet);
        let noisy = level(false, &quiet);
        assert!(
            (loud - clean).abs() < 0.2 * loud,
            "loud {loud}, quiet {clean}"
        );
        assert!(
            noisy < 0.5 * loud,
            "a microphone that quiet reads {noisy} (loud: {loud})"
        );
    }

    #[test]
    fn a_room_is_silence_to_a_microphone_and_music_in_it_is_not() {
        // A room's noise at -60 dBFS, far above the -80 dBFS that counts as silence.
        let mut noise = Noise(3);
        let room: Vec<f32> = (0..RATE as usize * 15)
            .map(|_| noise.next() * 0.0017)
            .collect();
        let frames = analyse(&room);
        let last = frames.last().unwrap();
        assert!(last.silent, "the room alone");
        assert!((last.noise_floor / last.input_rms - 1.0).abs() < 0.2);
        // Not at once: the floor has to be heard first.
        assert!(!frames[50].silent);
        // Hits in that room: the gaps between them are the room, the hits are music.
        let music: Vec<f32> = hits(120.0, 15.0)
            .iter()
            .zip(&room)
            .map(|(hit, room)| hit * 0.1 + room)
            .collect();
        let frames = analyse(&music);
        let tail = &frames[frames.len() / 2..];
        assert!(tail.iter().all(|f| !f.silent), "music in the room");
        // What the computer plays has no room: nothing is gated.
        let mut analyzer = Analyzer::new(RATE);
        analyzer.set_clean(true);
        let mut silent = true;
        analyzer.push(&room, |f| silent = f.silent);
        assert!(!silent);
    }

    /// A second of a tone at `hz` per channel amplitude, as `[mid, side]` frames.
    fn panned(hz: f32, left: f32, right: f32) -> Vec<[f32; 2]> {
        (0..RATE as usize)
            .map(|i| {
                let tone = (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin() * 0.3;
                let (l, r) = (tone * left, tone * right);
                [(l + r) / 2.0, (l - r) / 2.0]
            })
            .collect()
    }

    /// The band a frequency falls in.
    fn band_of(hz: f32) -> usize {
        ((hz / 20.0).log2() / 1000f32.log2() * BAND_COUNT as f32) as usize
    }

    #[test]
    fn a_sound_is_placed_between_the_speakers() {
        let after = |frames: &[[f32; 2]]| {
            let mut analyzer = Analyzer::new(RATE);
            let mut last = AudioFeatures::default();
            analyzer.push_stereo(frames, |f| last = *f);
            last
        };
        let band = band_of(1000.0);
        for (left, right, pan) in [(1.0, 0.0, -1.0), (0.0, 1.0, 1.0), (1.0, 1.0, 0.0)] {
            let f = after(&panned(1000.0, left, right));
            assert!(
                (f.pan[band] - pan).abs() < 0.05,
                "{left}/{right}: {}",
                f.pan[band]
            );
            assert!(
                f.width[band] < 0.05,
                "{left}/{right}: width {}",
                f.width[band]
            );
        }
        // A tone on the left and another on the right, each in its band.
        let both: Vec<[f32; 2]> = panned(400.0, 1.0, 0.0)
            .iter()
            .zip(&panned(3000.0, 0.0, 1.0))
            .map(|(a, b)| [a[0] + b[0], a[1] + b[1]])
            .collect();
        let f = after(&both);
        assert!(f.pan[band_of(400.0)] < -0.9 && f.pan[band_of(3000.0)] > 0.9);
    }

    #[test]
    fn unrelated_channels_are_wide_and_the_mid_signal_reads_the_same() {
        let (mut a, mut b) = (Noise(1), Noise(2));
        let frames: Vec<[f32; 2]> = (0..RATE as usize)
            .map(|_| {
                let (l, r) = (a.next() * 0.3, b.next() * 0.3);
                [(l + r) / 2.0, (l - r) / 2.0]
            })
            .collect();
        let mut analyzer = Analyzer::new(RATE);
        let mut stereo = AudioFeatures::default();
        analyzer.push_stereo(&frames, |f| stereo = *f);
        let wide = stereo.width.iter().sum::<f32>() / BAND_COUNT as f32;
        assert!(wide > 0.7, "mean width {wide}");
        // Everything else comes from the mid signal alone: the same as fed mono.
        let mono: Vec<f32> = frames.iter().map(|f| f[0]).collect();
        let last = *analyse(&mono).last().unwrap();
        assert_eq!(last.bands, stereo.bands);
        assert_eq!(last.level, stereo.level);
        assert_eq!(last.pan, [0.0; BAND_COUNT]);
        assert_eq!(last.width, [0.0; BAND_COUNT]);
    }

    #[test]
    fn quiet_music_is_lifted() {
        let loud = analyse(&hits(120.0, 40.0));
        // 20 dB quieter: within the gain's range (a 26 dB quieter one would hit its cap).
        let quiet: Vec<f32> = hits(120.0, 40.0).iter().map(|s| s * 0.1).collect();
        let quiet = analyse(&quiet);
        let mean = |f: &[AudioFeatures]| {
            let tail = &f[f.len() - 200..];
            tail.iter().map(|f| f.level).sum::<f32>() / tail.len() as f32
        };
        let (loud, quiet) = (mean(&loud), mean(&quiet));
        assert!(
            (loud - quiet).abs() < 0.2 * loud,
            "loud {loud}, quiet {quiet}"
        );
    }
}

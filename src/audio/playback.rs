//! `--file`: decode, play through the default output, and feed the analysis exactly the
//! samples handed to the sound card, so the visuals follow what is heard. `--mute` paces the
//! decoded samples by the wall clock instead, without opening an output.
//!
//! Playing, the sound follows the default output (headphones plugged in mid-song), and if the
//! card disappears the file goes on silently, paced by the clock, until a card is back: the
//! visuals never stop and the file always ends.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use bevy::log::{info, warn};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Data, ErrorKind, FromSample, Sample, SampleFormat, SizedSample, StreamConfig};

use super::decode::FileDecoder;
use super::{Feed, RING_SECONDS};

/// Decoded audio waiting for the sound card: enough to ride out a slow disk, small enough
/// that nothing lags.
const PLAYBACK_BUFFER_SECONDS: f32 = 0.25;
/// The decoding thread naps this long when the buffer is full (or, muted, between batches).
const NAP: Duration = Duration::from_millis(5);
/// How often the player checks that its card is still where the sound should go.
const CHECK_EVERY: Duration = Duration::from_millis(500);
/// Without a card, how often it tries to open one again.
const RETRY_AFTER: Duration = Duration::from_secs(2);
/// A card that takes nothing for this long is stuck (its buffer holds half as much).
const STUCK_AFTER: Duration = Duration::from_millis(500);
/// After the file's last sample, the card gets this long to play what is still queued.
const DRAIN_TIMEOUT: Duration = Duration::from_millis(1500);

/// Set once the whole file has been heard (or analysed, muted); how far behind the callback
/// the sound card actually plays (microseconds, 0 if unknown), for the overlay; and a way to
/// start a muted file over (the bench measures the same span several times).
#[derive(Clone)]
pub struct Finished {
    done: Arc<AtomicBool>,
    latency_us: Arc<AtomicU32>,
    /// Asks the file thread to start over; `restarting` stays set until it has.
    again: Sender<()>,
    restarting: Arc<AtomicBool>,
}

impl Finished {
    pub fn get(&self) -> bool {
        self.done.load(Ordering::Relaxed) && !self.restarting.load(Ordering::Relaxed)
    }

    /// Feeds the file again from its start, the analysis starting over too. Only a muted file
    /// can: one that plays ignores it.
    pub fn restart(&self) {
        self.restarting.store(true, Ordering::Relaxed);
        if self.again.send(()).is_err() {
            self.restarting.store(false, Ordering::Relaxed);
        }
    }

    pub fn output_latency_ms(&self) -> f32 {
        self.latency_us.load(Ordering::Relaxed) as f32 / 1000.0
    }
}

pub fn spawn(path: PathBuf, mute: bool, feeds: Sender<Feed>) -> Result<Finished, String> {
    let decoder = FileDecoder::open(&path)?;
    info!(
        "{}: {} Hz, {} channels{}",
        path.display(),
        decoder.sample_rate,
        decoder.channels,
        if mute { ", muted" } else { "" }
    );
    let (again, asked_again) = mpsc::channel();
    let finished = Finished {
        done: Arc::default(),
        latency_us: Arc::default(),
        again,
        restarting: Arc::default(),
    };
    let control = finished.clone();
    let latency = finished.latency_us.clone();
    let (ready, started) = mpsc::channel();
    std::thread::Builder::new()
        .name("rigim file".into())
        .spawn(move || {
            if mute {
                let _ = ready.send(Ok(()));
                run_muted(&path, decoder, feeds, &control, asked_again);
            } else {
                // Not listening: `restart` finds the channel closed.
                drop(asked_again);
                run_playing(decoder, feeds, ready, latency);
                control.done.store(true, Ordering::Relaxed);
            }
        })
        .map_err(|e| format!("cannot start the file thread: {e}"))?;
    started
        .recv()
        .map_err(|_| "the file thread stopped".to_string())??;
    Ok(finished)
}

/// Feeds the file to the analysis at real-time speed, and again from its start each time it
/// is asked to (at once, or after the end: the thread then sleeps on the channel).
fn run_muted(
    path: &Path,
    mut decoder: FileDecoder,
    feeds: Sender<Feed>,
    control: &Finished,
    asked_again: Receiver<()>,
) {
    let mut fresh = false;
    loop {
        let Some(interrupted) = feed_muted(&mut decoder, &feeds, &asked_again, fresh) else {
            return;
        };
        if !interrupted {
            control.done.store(true, Ordering::Relaxed);
            if asked_again.recv().is_err() {
                return;
            }
        }
        while asked_again.try_recv().is_ok() {}
        decoder = match FileDecoder::open(path) {
            Ok(decoder) => decoder,
            Err(e) => {
                warn!("{e}");
                control.done.store(true, Ordering::Relaxed);
                control.restarting.store(false, Ordering::Relaxed);
                return;
            }
        };
        control.done.store(false, Ordering::Relaxed);
        control.restarting.store(false, Ordering::Relaxed);
        fresh = true;
    }
}

/// One pass over the file. Returns whether it was asked to start over before the end, or
/// nothing if the analysis is gone.
fn feed_muted(
    decoder: &mut FileDecoder,
    feeds: &Sender<Feed>,
    asked_again: &Receiver<()>,
    fresh: bool,
) -> Option<bool> {
    let rate = decoder.sample_rate;
    let channels = decoder.channels;
    let (mut producer, consumer) = rtrb::RingBuffer::new((rate as f32 * RING_SECONDS) as usize);
    feeds
        .send(Feed {
            samples: consumer,
            sample_rate: rate,
            fresh,
            clean: true,
        })
        .ok()?;
    let start = Instant::now();
    let mut sent: u64 = 0;
    loop {
        if asked_again.try_recv().is_ok() {
            return Some(true);
        }
        let chunk = match decoder.next_chunk() {
            Ok(Some(chunk)) => chunk,
            Ok(None) => return Some(false),
            Err(e) => {
                warn!("{e}");
                return Some(false);
            }
        };
        for frame in chunk.chunks_exact(channels) {
            let heard = super::mid_side(frame);
            while producer.push(heard).is_err() {
                std::thread::sleep(NAP);
            }
            sent += 1;
        }
        // Real-time speed: no further ahead of the wall clock than one nap.
        let due = Duration::from_secs_f64(sent as f64 / rate as f64);
        if let Some(ahead) = due.checked_sub(start.elapsed()) {
            std::thread::sleep(ahead);
        }
    }
}

fn run_playing(
    mut decoder: FileDecoder,
    feeds: Sender<Feed>,
    ready: Sender<Result<(), String>>,
    latency: Arc<AtomicU32>,
) {
    let file_rate = decoder.sample_rate;
    let open = move || open_output(file_rate, latency.clone());
    // No card at the start is an error to tell (`--mute` is the way to go without sound);
    // losing it mid-song is not.
    let (line, feed) = match open() {
        Ok(opened) => opened,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    if feeds.send(feed).is_err() {
        return;
    }
    let _ = ready.send(Ok(()));
    let timing = Timing {
        check_every: CHECK_EVERY,
        retry_after: RETRY_AFTER,
        stuck_after: STUCK_AFTER,
    };
    play(&mut decoder, line, open, &feeds, timing);
}

/// Decoded audio, a chunk at a time (interleaved): a file, or a test's samples.
trait Chunks {
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> usize;
    fn next_chunk(&mut self) -> Result<Option<&[f32]>, String>;
}

impl Chunks for FileDecoder {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> usize {
        self.channels
    }

    fn next_chunk(&mut self) -> Result<Option<&[f32]>, String> {
        FileDecoder::next_chunk(self)
    }
}

/// Where the samples go: a sound card, or nowhere (silence, tests).
trait Line {
    /// The rate and channel count of what `push` takes (interleaved).
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> usize;
    /// Queues a sample; false when the queue is full for now.
    fn push(&mut self, sample: f32) -> bool;
    /// The card is gone, or no longer the one sound should come out of.
    fn lost(&self) -> bool;
    /// Whether everything queued has been played.
    fn drained(&self) -> bool;
    /// Whether this is a real card (not the silent stand-in, which asks to be replaced).
    fn sounds(&self) -> bool;
}

/// The intervals of `play` (short in tests).
#[derive(Clone, Copy)]
struct Timing {
    check_every: Duration,
    retry_after: Duration,
    stuck_after: Duration,
}

/// Sends the whole of `chunks` to `line`, opening another with `open` when it is lost or
/// stuck, and going on silently (the analysis still fed, at real-time speed) while none can
/// be opened. Each line opened comes with the analysis's feed of what it plays.
fn play(
    chunks: &mut impl Chunks,
    mut line: Box<dyn Line>,
    mut open: impl FnMut() -> Result<(Box<dyn Line>, Feed), String>,
    feeds: &Sender<Feed>,
    timing: Timing,
) {
    let (file_rate, file_channels) = (chunks.sample_rate(), chunks.channels());
    let mut resampler = Resampler::new(file_rate, line.sample_rate(), line.channels());
    let mut frame = vec![0.0; line.channels()];
    let mut pending: Vec<f32> = Vec::new();
    let mut checked = Instant::now();
    loop {
        let chunk = match chunks.next_chunk() {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(e) => {
                warn!("{e}");
                break;
            }
        };
        for input in chunk.chunks_exact(file_channels) {
            map_channels(input, &mut frame);
            pending.clear();
            resampler.push(&frame, |out| pending.extend_from_slice(out));
            // Time to look at the line: a card may be lost, silence may end.
            let every = if line.sounds() {
                timing.check_every
            } else {
                timing.retry_after
            };
            let mut replace = false;
            if checked.elapsed() >= every {
                checked = Instant::now();
                replace = !line.sounds() || line.lost();
            }
            let mut waited = Duration::ZERO;
            for &sample in &pending {
                while !replace && !line.push(sample) {
                    std::thread::sleep(NAP);
                    waited += NAP;
                    replace = waited >= timing.stuck_after;
                }
            }
            if !replace {
                continue;
            }
            // (The frame on its way is dropped: a few of them are lost with the old card's
            // buffer anyway.)
            match open() {
                Ok((opened, feed)) => {
                    line = opened;
                    if feeds.send(feed).is_err() {
                        return;
                    }
                }
                Err(e) if line.sounds() => {
                    warn!("{e}: going on without sound");
                    let (silence, feed) = Silence::new(file_rate);
                    line = Box::new(silence);
                    if feeds.send(feed).is_err() {
                        return;
                    }
                }
                // Still no card: the silence goes on.
                Err(_) => continue,
            }
            resampler = Resampler::new(file_rate, line.sample_rate(), line.channels());
            frame = vec![0.0; line.channels()];
            checked = Instant::now();
        }
    }
    // Let the card play what is queued (not forever: it may have died on the last note).
    let ended = Instant::now();
    while !line.drained() && ended.elapsed() < DRAIN_TIMEOUT {
        std::thread::sleep(NAP);
    }
}

/// No card: the samples go to the analysis only, at real-time speed.
struct Silence {
    analysis: rtrb::Producer<super::MidSide>,
    sample_rate: u32,
    start: Instant,
    sent: u64,
}

impl Silence {
    fn new(sample_rate: u32) -> (Self, Feed) {
        let (analysis, samples) =
            rtrb::RingBuffer::new((sample_rate as f32 * RING_SECONDS) as usize);
        let silence = Self {
            analysis,
            sample_rate,
            start: Instant::now(),
            sent: 0,
        };
        let feed = Feed {
            samples,
            sample_rate,
            fresh: false,
            clean: true,
        };
        (silence, feed)
    }
}

impl Line for Silence {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> usize {
        1
    }

    fn push(&mut self, sample: f32) -> bool {
        // Dropped if the analysis stalled: never wait for it.
        let _ = self.analysis.push([sample, 0.0]);
        self.sent += 1;
        // No further ahead of the clock than a nap's worth, looked at once per nap's worth.
        let batch = (self.sample_rate as u64 * NAP.as_millis() as u64 / 1000).max(1);
        if self.sent.is_multiple_of(batch) {
            let due = Duration::from_secs_f64(self.sent as f64 / self.sample_rate as f64);
            if let Some(ahead) = due.checked_sub(self.start.elapsed()) {
                std::thread::sleep(ahead);
            }
        }
        true
    }

    fn lost(&self) -> bool {
        false
    }

    fn drained(&self) -> bool {
        true
    }

    fn sounds(&self) -> bool {
        false
    }
}

/// File channels to output channels: mono is copied to every speaker, extra channels dropped.
fn map_channels(input: &[f32], output: &mut [f32]) {
    for (i, out) in output.iter_mut().enumerate() {
        *out = if input.len() == 1 {
            input[0]
        } else {
            input.get(i).copied().unwrap_or(0.0)
        };
    }
}

/// A sound card playing: the stream, and the queue its callback takes samples from.
struct Card {
    /// Held so the stream lives as long as the card is used.
    _stream: cpal::Stream,
    device: cpal::Device,
    sample_rate: u32,
    channels: usize,
    /// Interleaved samples for the sound card.
    producer: rtrb::Producer<f32>,
    /// Set by the stream's error callback when the device went away.
    broken: Arc<AtomicBool>,
}

impl Line for Card {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> usize {
        self.channels
    }

    fn push(&mut self, sample: f32) -> bool {
        self.producer.push(sample).is_ok()
    }

    fn lost(&self) -> bool {
        // cpal does not reroute a stream when the default output changes: follow it, as the
        // capture does.
        self.broken.load(Ordering::Relaxed)
            || !cpal::default_host()
                .default_output_device()
                .is_some_and(|d| d == self.device)
    }

    fn drained(&self) -> bool {
        self.producer.is_abandoned() || self.producer.slots() == self.producer.buffer().capacity()
    }

    fn sounds(&self) -> bool {
        true
    }
}

/// Opens the default output at the file's sample rate if it takes it, else at its own (the
/// decoding thread then resamples), and starts it: the card, and the analysis's feed of what
/// it plays.
fn open_output(file_rate: u32, latency: Arc<AtomicU32>) -> Result<(Box<dyn Line>, Feed), String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("no audio output device to play the file (try --mute)")?;
    let default = device
        .default_output_config()
        .map_err(|e| format!("{device}: {e}"))?;
    let channels = default.channels();
    let at_file_rate = StreamConfig {
        channels,
        sample_rate: file_rate,
        buffer_size: cpal::BufferSize::Default,
    };
    let attempts = [
        (at_file_rate, SampleFormat::F32),
        (default.config(), default.sample_format()),
    ];
    let mut last_error = String::new();
    for (config, format) in attempts {
        let rate = config.sample_rate;
        let (producer, consumer) = rtrb::RingBuffer::new(
            (rate as f32 * PLAYBACK_BUFFER_SECONDS) as usize * channels as usize,
        );
        let (analysis_in, analysis) = rtrb::RingBuffer::new((rate as f32 * RING_SECONDS) as usize);
        let broken = Arc::new(AtomicBool::new(false));
        let built = build(
            &device,
            config,
            format,
            consumer,
            analysis_in,
            latency.clone(),
            broken.clone(),
        );
        match built.and_then(|stream| stream.play().map(|()| stream)) {
            Ok(stream) => {
                info!("playing on {device} ({rate} Hz)");
                super::set_device_name(device.to_string());
                let card = Card {
                    _stream: stream,
                    device,
                    sample_rate: rate,
                    channels: channels as usize,
                    producer,
                    broken,
                };
                let feed = Feed {
                    samples: analysis,
                    sample_rate: rate,
                    fresh: false,
                    clean: true,
                };
                return Ok((Box::new(card), feed));
            }
            Err(e) => last_error = e.to_string(),
        }
    }
    Err(format!("cannot play on {device}: {last_error}"))
}

fn build(
    device: &cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    mut playback: rtrb::Consumer<f32>,
    mut analysis: rtrb::Producer<super::MidSide>,
    latency: Arc<AtomicU32>,
    broken: Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = config.channels as usize;
    let mut frame = vec![0.0f32; channels];
    device.build_output_stream_raw(
        config,
        format,
        move |data: &mut Data, info: &cpal::OutputCallbackInfo| {
            // How long until this buffer is heard: one atomic store, nothing more.
            let when = info.timestamp();
            let ahead = when.playback.duration_since(when.callback);
            latency.store(
                ahead.as_micros().min(u32::MAX as u128) as u32,
                Ordering::Relaxed,
            );
            let mut fill = |frame: &mut [f32]| next_frame(&mut playback, &mut analysis, frame);
            match format {
                SampleFormat::F32 => write::<f32>(data, &mut frame, &mut fill),
                SampleFormat::I16 => write::<i16>(data, &mut frame, &mut fill),
                SampleFormat::I32 => write::<i32>(data, &mut frame, &mut fill),
                SampleFormat::U16 => write::<u16>(data, &mut frame, &mut fill),
                SampleFormat::F64 => write::<f64>(data, &mut frame, &mut fill),
                _ => {}
            }
        },
        move |e| {
            // The device went away or stopped being ours: the player opens the next one.
            if matches!(
                e.kind(),
                ErrorKind::DeviceChanged
                    | ErrorKind::DeviceNotAvailable
                    | ErrorKind::StreamInvalidated
            ) {
                broken.store(true, Ordering::Relaxed);
            } else {
                warn!("playback: {e}");
            }
        },
        None,
    )
}

/// Takes one frame for the sound card, and sends its mid and side to the analysis. Returns false
/// (silence) when the decoder is behind or done.
fn next_frame(
    playback: &mut rtrb::Consumer<f32>,
    analysis: &mut rtrb::Producer<super::MidSide>,
    frame: &mut [f32],
) -> bool {
    if playback.slots() < frame.len() {
        return false;
    }
    for sample in frame.iter_mut() {
        *sample = playback.pop().unwrap_or(0.0);
    }
    let _ = analysis.push(super::mid_side(frame));
    true
}

/// The output callback's loop, for one sample type. `frame` is preallocated: no allocation here.
fn write<T: SizedSample + FromSample<f32>>(
    data: &mut Data,
    frame: &mut [f32],
    fill: &mut impl FnMut(&mut [f32]) -> bool,
) {
    let Some(out) = data.as_slice_mut::<T>() else {
        return;
    };
    for chunk in out.chunks_exact_mut(frame.len()) {
        if !fill(frame) {
            frame.fill(0.0);
        }
        for (o, &v) in chunk.iter_mut().zip(frame.iter()) {
            *o = v.to_sample::<T>();
        }
    }
}

/// Linear-interpolation resampler: plenty for playing a file whose rate the card refuses.
struct Resampler {
    /// Input frames per output frame.
    step: f64,
    /// Position of the next output frame between `previous` (0) and the next input (1).
    at: f64,
    previous: Vec<f32>,
    out: Vec<f32>,
    passthrough: bool,
}

impl Resampler {
    fn new(from: u32, to: u32, channels: usize) -> Self {
        Self {
            step: from as f64 / to as f64,
            at: 0.0,
            previous: vec![0.0; channels],
            out: vec![0.0; channels],
            passthrough: from == to,
        }
    }

    fn push(&mut self, frame: &[f32], mut emit: impl FnMut(&[f32])) {
        if self.passthrough {
            emit(frame);
            return;
        }
        while self.at < 1.0 {
            let t = self.at as f32;
            for ((o, &a), &b) in self.out.iter_mut().zip(&self.previous).zip(frame) {
                *o = a + (b - a) * t;
            }
            emit(&self.out);
            self.at += self.step;
        }
        self.at -= 1.0;
        self.previous.copy_from_slice(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resample(from: u32, to: u32, input: &[f32]) -> Vec<f32> {
        let mut resampler = Resampler::new(from, to, 1);
        let mut out = Vec::new();
        for &s in input {
            resampler.push(&[s], |f| out.push(f[0]));
        }
        out
    }

    #[test]
    fn resampling_keeps_the_duration() {
        let input = vec![0.5; 44_100];
        let out = resample(44_100, 48_000, &input);
        assert!((out.len() as i64 - 48_000).abs() <= 1, "{}", out.len());
        let out = resample(48_000, 44_100, &vec![0.5; 48_000]);
        assert!((out.len() as i64 - 44_100).abs() <= 1, "{}", out.len());
    }

    #[test]
    fn resampling_interpolates() {
        let ramp: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let out = resample(1, 2, &ramp);
        // Twice the frames, the ramp preserved (shifted by the one-frame delay).
        assert!(
            out.windows(2)
                .skip(2)
                .all(|w| (w[1] - w[0] - 0.5).abs() < 1e-4)
        );
    }

    /// A test's audio: `chunks` chunks of 80 mono samples at 8 kHz (10 ms each).
    struct Tone {
        chunk: Vec<f32>,
        left: usize,
    }

    impl Tone {
        fn new(chunks: usize) -> Self {
            Self {
                chunk: vec![0.5; 80],
                left: chunks,
            }
        }
    }

    impl Chunks for Tone {
        fn sample_rate(&self) -> u32 {
            8_000
        }

        fn channels(&self) -> usize {
            1
        }

        fn next_chunk(&mut self) -> Result<Option<&[f32]>, String> {
            if self.left == 0 {
                return Ok(None);
            }
            self.left -= 1;
            Ok(Some(&self.chunk))
        }
    }

    /// A card that takes samples at real-time speed, counts them, and can be lost or get stuck.
    struct FakeCard {
        taken: Arc<std::sync::atomic::AtomicUsize>,
        /// Lost once it has taken this many samples.
        lost_after: usize,
        /// Takes nothing more once it has taken this many.
        stuck_after: usize,
    }

    impl Line for FakeCard {
        fn sample_rate(&self) -> u32 {
            8_000
        }

        fn channels(&self) -> usize {
            1
        }

        fn push(&mut self, _: f32) -> bool {
            if self.taken.load(Ordering::Relaxed) >= self.stuck_after {
                return false;
            }
            // At real-time speed, as a card's full buffer makes the player wait: 5 ms of
            // sleep for each 5 ms of audio.
            if self.taken.fetch_add(1, Ordering::Relaxed) % 40 == 39 {
                std::thread::sleep(Duration::from_millis(5));
            }
            true
        }

        fn lost(&self) -> bool {
            self.taken.load(Ordering::Relaxed) >= self.lost_after
        }

        fn drained(&self) -> bool {
            true
        }

        fn sounds(&self) -> bool {
            true
        }
    }

    type Count = Arc<std::sync::atomic::AtomicUsize>;

    fn fake_card(lost_after: usize, stuck_after: usize) -> (Box<dyn Line>, Feed, Count) {
        let taken = Count::default();
        let card = FakeCard {
            taken: taken.clone(),
            lost_after,
            stuck_after,
        };
        let (_, samples) = rtrb::RingBuffer::new(8);
        let feed = Feed {
            samples,
            sample_rate: 8_000,
            fresh: false,
            clean: true,
        };
        (Box::new(card), feed, taken)
    }

    const QUICK: Timing = Timing {
        check_every: Duration::from_millis(1),
        retry_after: Duration::from_millis(20),
        stuck_after: Duration::from_millis(20),
    };

    #[test]
    fn the_sound_follows_to_a_new_card() {
        // The first card is lost after 800 samples (headphones plugged in): the rest of the
        // 4 000 goes to the second, and the analysis is told to listen to it.
        let (first, _, heard_first) = fake_card(800, usize::MAX);
        let (second, feed, heard_second) = fake_card(usize::MAX, usize::MAX);
        let mut next = Some((second, feed));
        let (feeds, told) = mpsc::channel();
        play(
            &mut Tone::new(50),
            first,
            || next.take().ok_or_else(|| "no more cards".to_string()),
            &feeds,
            QUICK,
        );
        let (first, second) = (
            heard_first.load(Ordering::Relaxed),
            heard_second.load(Ordering::Relaxed),
        );
        assert!((800..1_200).contains(&first), "{first} to the first card");
        // Everything else, less the frame that was on its way.
        assert!(first + second >= 4_000 - 2, "{first} + {second} of 4000");
        assert_eq!(told.try_iter().count(), 1);
    }

    #[test]
    fn a_stuck_card_does_not_stop_the_file() {
        // The card stops taking samples (it died without saying so) and no other can be
        // opened: the file still ends, the analysis fed at real-time speed (0.5 s of audio).
        let (first, _, heard) = fake_card(usize::MAX, 400);
        let (feeds, told) = mpsc::channel();
        let began = Instant::now();
        play(
            &mut Tone::new(50),
            first,
            || Err("no audio output device".to_string()),
            &feeds,
            QUICK,
        );
        let took = began.elapsed();
        assert_eq!(heard.load(Ordering::Relaxed), 400);
        // One feed: the silence's. It got the rest of the file.
        let feeds: Vec<Feed> = told.try_iter().collect();
        assert_eq!(feeds.len(), 1);
        assert!(
            feeds[0].samples.slots() > 2_000,
            "{}",
            feeds[0].samples.slots()
        );
        // 3 600 samples at 8 kHz are 0.45 s, plus the 20 ms spent finding the card stuck.
        assert!(
            (Duration::from_millis(400)..Duration::from_millis(1_500)).contains(&took),
            "{took:?}"
        );
    }

    #[test]
    fn a_card_that_comes_back_is_used_again() {
        // Lost, nothing to open for a while (silence), then a card again.
        let (first, _, _) = fake_card(400, usize::MAX);
        let (back, feed, heard_back) = fake_card(usize::MAX, usize::MAX);
        let mut later = Some((back, feed));
        let mut tries = 0;
        let (feeds, told) = mpsc::channel();
        play(
            &mut Tone::new(50),
            first,
            || {
                tries += 1;
                if tries < 3 {
                    return Err("no audio output device".to_string());
                }
                later.take().ok_or_else(|| "no more cards".to_string())
            },
            &feeds,
            QUICK,
        );
        assert!(tries >= 3, "{tries} tries");
        assert!(heard_back.load(Ordering::Relaxed) > 1_000);
        // The silence's feed, then the returning card's.
        assert_eq!(told.try_iter().count(), 2);
    }

    #[test]
    fn channels_are_mapped() {
        let mut out = [0.0; 2];
        map_channels(&[0.3], &mut out);
        assert_eq!(out, [0.3, 0.3]);
        map_channels(&[0.1, 0.2, 0.9], &mut out);
        assert_eq!(out, [0.1, 0.2]);
    }
}

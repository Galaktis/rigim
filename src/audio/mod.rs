//! Audio in: a source (system loopback, an input device, a file) fills a lock-free ring; the
//! analysis thread drains it and publishes the latest `AudioFeatures`, which the `AudioPlugin`
//! copies into a Bevy resource once per frame.

mod capture;
mod decode;
mod playback;
mod wait;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::prelude::*;

use crate::analysis::bars::{self, KnownMeter};
use crate::analysis::{Analyzer, AudioFeatures, HOP};
pub use capture::print_devices;
use decode::FileDecoder;
use playback::Finished;

/// Capacity of the rings between sources and the analysis: much more than the analysis ever
/// lags, so samples are only dropped if it stalls badly.
pub const RING_SECONDS: f32 = 0.5;
/// The analysis thread sleeps this long between two looks at the ring (well under a hop,
/// ~11 ms). A sleep, not a wait on the feeds channel: on Windows a channel wait lasts until the
/// next timer tick (~16 ms) whatever it is asked, and returns at once, forever, once the
/// sender is gone (a file that ended).
const POLL: Duration = Duration::from_millis(2);
/// With no samples for this long (device gone, file over), the analysis is fed silence so
/// its clock, and the visuals, keep going.
const STARVED_AFTER: Duration = Duration::from_millis(100);
/// The wake-up interval shown in `F3` is averaged over about this many wake-ups.
const WAKE_SMOOTHING: f32 = 0.02;
/// The wait shown in `F3` is averaged over about this many publications.
const WAIT_SMOOTHING: f32 = 0.02;

/// What the analysis gets of one moment of sound: the channels' mean (all it analyses), and
/// half of left minus right (which only places the bands between the speakers).
pub type MidSide = [f32; 2];

/// One frame of interleaved channels as mid and side. One channel has no side.
pub fn mid_side(frame: &[f32]) -> MidSide {
    let mid = frame.iter().sum::<f32>() / frame.len().max(1) as f32;
    let side = if frame.len() >= 2 {
        (frame[0] - frame[1]) / 2.0
    } else {
        0.0
    };
    [mid, side]
}

/// A new stream's samples and their rate, sent to the analysis thread each time a source
/// (re)opens.
pub struct Feed {
    pub samples: rtrb::Consumer<MidSide>,
    pub sample_rate: u32,
    /// Start the analysis over (tempo, gain, counts): a file fed again from its start. A
    /// device that reopens keeps what the analysis learned.
    pub fresh: bool,
    /// A clean digital stream (what the computer plays, a file), not a microphone: however
    /// quiet, it is music, and is lifted as far as it takes.
    pub clean: bool,
}

/// The device listened to, or played on: its name, as the audio threads last opened it.
static DEVICE: Mutex<String> = Mutex::new(String::new());

/// The sound device in use now (empty before one is open): latencies are kept by device.
pub fn device_name() -> String {
    DEVICE.lock().map(|name| name.clone()).unwrap_or_default()
}

fn set_device_name(name: String) {
    if let Ok(mut device) = DEVICE.lock() {
        *device = name;
    }
}

#[derive(Clone, Debug)]
pub enum Source {
    /// What the computer plays.
    System,
    /// The default input device.
    Microphone,
    /// An input device (part of its name).
    Device(String),
    File {
        path: PathBuf,
        mute: bool,
    },
}

/// The analysis thread's latest output.
#[derive(Clone, Copy)]
pub struct Snapshot {
    pub features: AudioFeatures,
    /// When it was published: visuals extrapolate the beat phase from there.
    pub at: Instant,
    /// Analysis cost per hop, in milliseconds (for the `F3` overlay).
    pub analysis_ms: f32,
    /// How often the analysis thread looks for new samples, in milliseconds (smoothed): what
    /// it adds, at worst, to the time between a sound and its features.
    pub wake_ms: f32,
    /// How long sound waits between entering the ring and its features being published, in
    /// milliseconds (smoothed): the poll, the wait for the hop to fill and the analysis.
    pub wait_ms: f32,
}

type Latest = Arc<Mutex<Snapshot>>;

/// A sound card claiming more than this is misreporting: don't hold the visuals that long.
const MAX_OUTPUT_LATENCY_MS: f32 = 500.0;
/// Snapshots kept for `--latency` (more than a second of them).
const DELAY_HISTORY: usize = 256;

/// `delay` holds the visuals back (`--latency`), for sound that is heard later than analysed.
pub fn start(source: Source, delay: Duration) -> Result<AudioPlugin, String> {
    let (feeds, receiver) = mpsc::channel();
    let mut input = None;
    let finished = match source {
        Source::System | Source::Microphone | Source::Device(_) => {
            // The choices `I` cycles through: what plays, the microphone, and the asked device.
            let mut choices = vec![capture::Target::Loopback, capture::Target::DefaultInput];
            let first = match source {
                Source::Device(name) => {
                    choices.push(capture::Target::Device(name.clone()));
                    capture::Target::Device(name)
                }
                Source::Microphone => capture::Target::DefaultInput,
                _ => capture::Target::Loopback,
            };
            let shared = Arc::new(Mutex::new(first));
            capture::spawn(shared.clone(), feeds)?;
            input = Some(InputChoice { shared, choices });
            None
        }
        Source::File { path, mute } => Some(playback::spawn(path, mute, feeds)?),
    };
    let latest = Arc::new(Mutex::new(Snapshot {
        features: AudioFeatures::default(),
        at: Instant::now(),
        analysis_ms: 0.0,
        wake_ms: 0.0,
        wait_ms: 0.0,
    }));
    let published = latest.clone();
    std::thread::Builder::new()
        .name("rigim analysis".into())
        .spawn(move || analyse(receiver, published))
        .map_err(|e| format!("cannot start the analysis thread: {e}"))?;
    Ok(AudioPlugin {
        latest,
        finished,
        delay,
        input,
    })
}

fn analyse(feeds: Receiver<Feed>, latest: Latest) {
    // Nothing to do before the first stream opens.
    let Ok(mut feed) = feeds.recv() else {
        return;
    };
    let mut analyzer = Analyzer::new(feed.sample_rate);
    analyzer.set_clean(feed.clean);
    let zeros = vec![0.0; HOP];
    let mut last_data = Instant::now();
    let mut zeros_due_from = None;
    let mut zeros_sent: u64 = 0;
    let mut last_wake = Instant::now();
    let mut wake_ms = 0.0f32;
    let mut wait = wait::Wait::default();
    let mut wait_ms = 0.0f32;
    loop {
        std::thread::sleep(POLL);
        // A source (re)opened: listen to its stream from now on.
        if let Ok(next) = feeds.try_recv() {
            if next.fresh || next.sample_rate != feed.sample_rate {
                analyzer = Analyzer::new(next.sample_rate);
            }
            analyzer.set_clean(next.clean);
            feed = next;
            wait.clear();
        }
        let started = Instant::now();
        let since_wake = started.duration_since(last_wake).as_secs_f32() * 1000.0;
        wake_ms += (since_wake - wake_ms) * WAKE_SMOOTHING;
        last_wake = started;
        let mut hops = 0u32;
        let mut latest_features = None;
        let available = feed.samples.slots();
        if available > 0 {
            if let Ok(chunk) = feed.samples.read_chunk(available) {
                let (a, b) = chunk.as_slices();
                analyzer.push_stereo(a, |f| {
                    hops += 1;
                    latest_features = Some(*f);
                });
                analyzer.push_stereo(b, |f| {
                    hops += 1;
                    latest_features = Some(*f);
                });
                chunk.commit_all();
                wait.arrived(available, started);
            }
            last_data = started;
            zeros_due_from = None;
        } else if started.duration_since(last_data) > STARVED_AFTER {
            // Keep the analysis clock running on silence, at real-time speed.
            let since = *zeros_due_from.get_or_insert_with(|| {
                zeros_sent = 0;
                started
            });
            let due =
                (started.duration_since(since).as_secs_f64() * analyzer.input_rate() as f64) as u64;
            while zeros_sent + HOP as u64 <= due {
                analyzer.push(&zeros, |f| {
                    hops += 1;
                    latest_features = Some(*f);
                });
                zeros_sent += HOP as u64;
            }
        }
        if let Some(features) = latest_features {
            let analysis_ms = started.elapsed().as_secs_f32() * 1000.0 / hops.max(1) as f32;
            if let Ok(mut slot) = latest.lock() {
                let at = Instant::now();
                // (Seen at this wake-up, entered half a wake-up before on average.)
                if let Some(ms) = wait.published(analyzer.pending_input_frames(), at) {
                    wait_ms += (ms + wake_ms / 2.0 - wait_ms) * WAIT_SMOOTHING;
                }
                *slot = Snapshot {
                    features,
                    at,
                    analysis_ms,
                    wake_ms,
                    wait_ms,
                };
            }
        }
    }
}

/// Copies the analysis thread's latest snapshot into the `Audio` resource each frame.
pub struct AudioPlugin {
    latest: Latest,
    finished: Option<Finished>,
    delay: Duration,
    input: Option<InputChoice>,
}

/// `I` switches what live capture listens to.
#[derive(Resource, Clone)]
pub struct InputChoice {
    shared: capture::SharedTarget,
    choices: Vec<capture::Target>,
}

impl InputChoice {
    /// `system` or `microphone` (as the settings keep it); none for a device asked by name.
    pub fn name(&self) -> Option<&'static str> {
        match *self.shared.lock().ok()? {
            capture::Target::Loopback => Some("system"),
            capture::Target::DefaultInput => Some("microphone"),
            capture::Target::Device(_) => None,
        }
    }
}

/// How long the visuals are held back, on top of the sound card's own delay: `--latency`,
/// then `[` and `]`.
#[derive(Resource)]
pub struct Latency(pub Duration);

/// What systems read: the freshest features, as of this frame.
#[derive(Resource, Clone, Copy)]
pub struct Audio {
    pub snapshot: Snapshot,
    /// How far ahead of the sound card the analysis runs, when it is known (file playback).
    pub output_latency_ms: Option<f32>,
    /// `--latency`: how long the visuals are held back.
    pub delay_ms: f32,
    /// `--record`: each frame's snapshot is exactly that frame's audio (nothing to make up
    /// for: the same recording comes out every time).
    pub offline: bool,
}

#[derive(Resource)]
struct Link {
    latest: Latest,
    finished: Option<Finished>,
    /// Recent snapshots, oldest first, to show the one from `delay` ago.
    history: std::collections::VecDeque<Snapshot>,
}

/// Set once a `--file` has been played to its end.
#[derive(Resource, Default)]
pub struct FileFinished(pub bool);

/// Set it to feed a muted `--file` again from its start, the analysis starting over (the
/// bench does, before each run); it is taken back once asked.
#[derive(Resource, Default)]
pub struct RestartFile(pub bool);

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        let snapshot = *self.latest.lock().expect("fresh mutex");
        app.insert_resource(Audio {
            snapshot,
            output_latency_ms: None,
            delay_ms: self.delay.as_secs_f32() * 1000.0,
            offline: false,
        })
        .insert_resource(Latency(self.delay))
        .insert_resource(Link {
            latest: self.latest.clone(),
            finished: self.finished.clone(),
            history: std::collections::VecDeque::with_capacity(DELAY_HISTORY),
        })
        .init_resource::<FileFinished>()
        .init_resource::<RestartFile>()
        .add_systems(PreUpdate, refresh)
        .add_systems(Update, switch_input);
        if let Some(input) = &self.input {
            app.insert_resource(input.clone());
        }
    }
}

/// `I`: listen to the next source (what plays, the microphone, the `--device`).
fn switch_input(
    keys: Res<ButtonInput<bevy::input::keyboard::Key>>,
    input: Option<Res<InputChoice>>,
    notice: Option<ResMut<crate::help::Notice>>,
) {
    if !crate::help::letter_pressed(&keys, 'i') {
        return;
    }
    let text = match input {
        None => "Playing a file: the input stays the file".to_string(),
        Some(input) => {
            let Ok(mut target) = input.shared.lock() else {
                return;
            };
            let at = input
                .choices
                .iter()
                .position(|c| *c == *target)
                .unwrap_or(0);
            *target = input.choices[(at + 1) % input.choices.len()].clone();
            info!("input: {}", target.label());
            format!("Listening to {}", target.label())
        }
    };
    if let Some(mut notice) = notice {
        notice.show(text);
    }
}

fn refresh(
    latency: Res<Latency>,
    mut link: ResMut<Link>,
    mut audio: ResMut<Audio>,
    mut finished: ResMut<FileFinished>,
    mut restart: ResMut<RestartFile>,
) {
    let latest = link.latest.lock().ok().map(|slot| *slot);
    // Playing a file, the analysis hears each buffer when it is handed to the sound card, which
    // plays it this much later: wait as long, so the visuals land with the sound.
    let mut output = Duration::ZERO;
    if let Some(f) = &link.finished {
        if restart.0 {
            restart.0 = false;
            f.restart();
        }
        finished.0 = f.get();
        let ms = f.output_latency_ms();
        audio.output_latency_ms = Some(ms);
        output = Duration::from_secs_f32(ms.min(MAX_OUTPUT_LATENCY_MS) / 1000.0);
    }
    let delay = latency.0 + output;
    audio.delay_ms = delay.as_secs_f32() * 1000.0;
    let Some(latest) = latest else {
        return;
    };
    if delay.is_zero() {
        audio.snapshot = latest;
        return;
    }
    // Held back: the newest snapshot at least `delay` old, shifted so the beat phase (which
    // extrapolates from `at`) lands `delay` later too.
    if link.history.back().is_none_or(|s| s.at != latest.at) {
        if link.history.len() == DELAY_HISTORY {
            link.history.pop_front();
        }
        link.history.push_back(latest);
    }
    let cutoff = Instant::now()
        .checked_sub(delay)
        .unwrap_or_else(Instant::now);
    while link.history.len() >= 2 && link.history[1].at <= cutoff {
        link.history.pop_front();
    }
    if let Some(&shown) = link.history.front() {
        audio.snapshot = Snapshot {
            at: shown.at + delay,
            ..shown
        };
    }
}

/// What a whole song's analysis leaves, hop by hop, to find its beats and bars afterwards.
#[derive(Default)]
struct Heard {
    novelty: Vec<f32>,
    /// When each hop ended, in seconds.
    hop_times: Vec<f64>,
    kick_levels: Vec<f32>,
    kick_hits: Vec<u64>,
}

impl Heard {
    fn push(&mut self, f: &AudioFeatures) {
        let kick = &f.voices[crate::analysis::KICK];
        self.novelty.push(f.novelty);
        self.hop_times.push(f.time);
        self.kick_levels.push(kick.level);
        self.kick_hits.push(kick.hits);
    }
}

/// A song's beats (seconds), its tempo, and its bars, found with the whole song in hand.
struct Song {
    beats: Vec<f64>,
    bpm: f32,
    meter: Option<KnownMeter>,
}

/// The beats of a song from its whole novelty curve, and its bars from the kick around them.
fn song_beats(heard: &Heard, hop_seconds: f64) -> Option<Song> {
    use crate::analysis::{NOVELTY_LAG_SECONDS, grid};
    let found = grid::track(&heard.novelty, (1.0 / hop_seconds) as f32)?;
    // The novelty peaks a little after the attack: the beats are that much earlier.
    let beats: Vec<f64> = found
        .beats
        .iter()
        .map(|&hop| heard.hop_times[hop] - NOVELTY_LAG_SECONDS as f64)
        .collect();
    let kicks = bars::kicks_at(
        &beats,
        &heard.hop_times,
        &heard.kick_levels,
        &heard.kick_hits,
    );
    Some(Song {
        meter: KnownMeter::find(&kicks),
        beats,
        bpm: found.bpm,
    })
}

/// A recording's first pass: the whole file through the analysis, for its beats and bars.
fn beats_of_file(path: &std::path::Path) -> Result<Option<Song>, String> {
    let mut decoder = FileDecoder::open(path)?;
    let channels = decoder.channels;
    let mut analyzer = Analyzer::new(decoder.sample_rate);
    analyzer.set_clean(true);
    let hop_seconds = analyzer.hop_seconds();
    let (mut heard, mut frames) = (Heard::default(), Vec::new());
    while let Some(chunk) = decoder.next_chunk()? {
        frames.clear();
        frames.extend(chunk.chunks_exact(channels).map(mid_side));
        analyzer.push_stereo(&frames, |f| heard.push(f));
    }
    Ok(song_beats(&heard, hop_seconds))
}

/// A beat the live tracker counted is "on" a beat of the whole song's grid within this long.
const ON_THE_GRID_SECONDS: f64 = 0.05;

/// The beats and bars found with the whole song in hand (`analysis::grid`, `bars`), and how
/// the live tracker's sit against them (`live`: its beats, `live_bars`: where its bars
/// started): a reference to judge it by, on any song.
fn print_grid(heard: &Heard, hop_seconds: f64, live: &[f64], live_bars: &[f64]) {
    use crate::analysis::grid;
    let Some(Song { beats, bpm, meter }) = song_beats(heard, hop_seconds) else {
        println!("the whole song's beats: none found");
        return;
    };
    println!(
        "the whole song's beats (found afterwards): {} at {:.1} BPM, from {:.1} s to {:.1} s",
        beats.len(),
        bpm,
        beats[0],
        beats[beats.len() - 1],
    );
    println!(
        "  the live tracker has a beat within {:.0} ms of {:.0}% of them; {:.0}% of its {} beats are within {:.0} ms of one",
        ON_THE_GRID_SECONDS * 1000.0,
        grid::matched_share(&beats, live, ON_THE_GRID_SECONDS) * 100.0,
        grid::matched_share(live, &beats, ON_THE_GRID_SECONDS) * 100.0,
        live.len(),
        ON_THE_GRID_SECONDS * 1000.0,
    );
    let Some(meter) = meter else {
        return;
    };
    let starts: Vec<f64> = beats
        .iter()
        .enumerate()
        .filter(|(i, _)| meter.starts_bar(*i as u64 + 1))
        .map(|(_, &beat)| beat)
        .collect();
    let (bars, sure) = meter.summary();
    println!(
        "the whole song's bars: {bars}, the first beat standing out {sure:.2} on average; {:.0}% of the live tracker's {} bars start within {:.0} ms of one",
        grid::matched_share(live_bars, &starts, ON_THE_GRID_SECONDS) * 100.0,
        live_bars.len(),
        ON_THE_GRID_SECONDS * 1000.0,
    );
}

/// `--dump-analysis`: the whole file through the analysis at full speed, one line per second
/// and a summary of how the beat tracker held (for tuning the analysis on real music).
pub fn dump_analysis(path: &std::path::Path) -> Result<(), String> {
    use crate::analysis::{Summary, VOICE_COUNT};
    let mut decoder = FileDecoder::open(path)?;
    let channels = decoder.channels;
    let mut analyzer = Analyzer::new(decoder.sample_rate);
    analyzer.set_clean(true);
    let hop_seconds = analyzer.hop_seconds();
    let mut summary = Summary::default();
    // What the beats and bars are found from afterwards, and where the live bars started.
    let mut heard = Heard::default();
    let mut live_bars = Vec::new();
    let mut bars_before = 0;
    let mut frames = Vec::new();
    let mut next_second = 1.0;
    // Per voice over the last second: summed level, hops, and hits at its start.
    let mut sums = [0.0f32; VOICE_COUNT];
    let mut hops = 0u32;
    let mut hits_before = [0u64; VOICE_COUNT];
    let (mut sections, mut drops) = (0, 0);
    const NOTES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let name = |t: crate::analysis::Tonality| {
        format!(
            "{}{}",
            NOTES[t.root as usize % 12],
            if t.minor { "m" } else { "" }
        )
    };
    let mut chords_before = 0;
    println!(
        "  time    BPM  sure  phase  beats onsets  level   bar  sure  kick due  build  key  sure chords  wide   pan   voices (mean level, hits in the second)"
    );
    println!("{:119}kick      snare     hats      bass      melody", "");
    while let Some(chunk) = decoder.next_chunk()? {
        frames.clear();
        frames.extend(chunk.chunks_exact(channels).map(mid_side));
        analyzer.push_stereo(&frames, |f| {
            hops += 1;
            summary.push(f, hop_seconds);
            heard.push(f);
            if f.bars > bars_before {
                live_bars.push(f.time - f.bar_phase as f64 * 4.0 * 60.0 / f.bpm.max(1.0) as f64);
            }
            bars_before = f.bars;
            for (sum, voice) in sums.iter_mut().zip(&f.voices) {
                *sum += voice.level;
            }
            if f.sections > sections {
                println!("{:6.1} section", f.time);
            }
            if f.drops > drops {
                println!("{:6.1} drop", f.time);
            }
            (sections, drops) = (f.sections, f.drops);
            if f.time >= next_second {
                next_second += 1.0;
                let mut voices = String::new();
                for v in 0..VOICE_COUNT {
                    let hits = f.voices[v].hits - hits_before[v];
                    voices += &format!("{:4.2} {:<4} ", sums[v] / hops as f32, hits);
                    hits_before[v] = f.voices[v].hits;
                }
                println!(
                    "{:6.1} {:6.1} {:5.2} {:6.2} {:6} {:6} {:6.2} {:5} {:5.2} {:9.2} {:6.2}  {:<4} {:4.2} {:6} {:5.2} {:5.2}   {voices}",
                    f.time,
                    f.bpm,
                    f.beat_confidence,
                    f.beat_phase,
                    f.beats,
                    f.onsets,
                    f.level,
                    f.bars,
                    f.bar_confidence,
                    f.kick_due,
                    f.buildup,
                    name(f.key),
                    f.key_confidence,
                    f.chords - chords_before,
                    by_level(&f.width, &f.bands),
                    by_level(&f.pan, &f.bands),
                );
                chords_before = f.chords;
                sums = [0.0; VOICE_COUNT];
                hops = 0;
            }
        });
    }
    println!(
        "
{summary}"
    );
    print_grid(&heard, hop_seconds, summary.beat_times(), &live_bars);
    Ok(())
}

/// The mean of `values` over the bands, each weighing as much as it sounds.
fn by_level(values: &[f32], bands: &[f32]) -> f32 {
    let total: f32 = bands.iter().sum();
    if total > 0.0 {
        values.iter().zip(bands).map(|(v, b)| v * b).sum::<f32>() / total
    } else {
        0.0
    }
}

/// `--record`: no threads, no sound card. Each frame feeds the analysis exactly one frame's
/// worth of the file (1/fps seconds), so the visuals match the audio frame for frame.
pub struct OfflinePlugin {
    decoder: FileDecoder,
    fps: u32,
    /// The song's beats, found in a first pass over the whole file (none: as a live run
    /// would hear it).
    beats: Option<Song>,
}

impl OfflinePlugin {
    /// `two_pass`: analyse the whole file first, so every beat is on time from the first
    /// bar (a recording knows the song; a live run can only guess as it goes).
    pub fn new(path: &std::path::Path, fps: u32, two_pass: bool) -> Result<Self, String> {
        let beats = match two_pass.then(|| beats_of_file(path)).transpose()?.flatten() {
            Some(song) => {
                // (Before the app is built: nothing logs yet.)
                println!(
                    "the whole song's beats: {} at {:.1} BPM",
                    song.beats.len(),
                    song.bpm
                );
                Some(song)
            }
            None => None,
        };
        Ok(Self {
            decoder: FileDecoder::open(path)?,
            fps,
            beats,
        })
    }
}

/// Whether the offline audio advances (the recorder holds it until the visuals are ready).
#[derive(Resource)]
pub struct OfflineClock {
    pub running: bool,
}

#[derive(Resource)]
struct Offline {
    decoder: FileDecoder,
    analyzer: Analyzer,
    /// Decoded samples not yet analysed.
    pending: std::collections::VecDeque<MidSide>,
    frame: Vec<MidSide>,
    /// Samples owed to the analysis (fractional: rates don't divide by fps).
    due: f64,
    per_frame: f64,
    ended: bool,
}

impl OfflinePlugin {
    /// Not a Bevy `Plugin` (plugins are built by reference): the decoder moves into the app.
    pub fn install(self, app: &mut App) {
        let rate = self.decoder.sample_rate;
        let mut analyzer = Analyzer::new(rate);
        analyzer.set_clean(true);
        if let Some(song) = self.beats {
            analyzer.set_known_beats(song.beats, song.meter);
        }
        app.insert_resource(Audio {
            snapshot: Snapshot {
                features: AudioFeatures::default(),
                at: Instant::now(),
                analysis_ms: 0.0,
                wake_ms: 0.0,
                wait_ms: 0.0,
            },
            output_latency_ms: None,
            delay_ms: 0.0,
            offline: true,
        })
        .insert_resource(OfflineClock { running: true })
        .init_resource::<FileFinished>()
        .insert_resource(Offline {
            per_frame: rate as f64 / self.fps as f64,
            decoder: self.decoder,
            analyzer,
            pending: std::collections::VecDeque::new(),
            frame: Vec::new(),
            due: 0.0,
            ended: false,
        })
        .add_systems(PreUpdate, step_offline);
    }
}

fn step_offline(
    clock: Res<OfflineClock>,
    mut offline: ResMut<Offline>,
    mut audio: ResMut<Audio>,
    mut finished: ResMut<FileFinished>,
) {
    if !clock.running {
        return;
    }
    let offline = &mut *offline;
    offline.due += offline.per_frame;
    let wanted = offline.due.floor() as usize;
    offline.due -= wanted as f64;
    let channels = offline.decoder.channels;
    while offline.pending.len() < wanted && !offline.ended {
        match offline.decoder.next_chunk() {
            Ok(Some(chunk)) => offline
                .pending
                .extend(chunk.chunks_exact(channels).map(mid_side)),
            Ok(None) => offline.ended = true,
            Err(e) => {
                warn!("{e}");
                offline.ended = true;
            }
        }
    }
    let take = wanted.min(offline.pending.len());
    offline.frame.clear();
    offline.frame.extend(offline.pending.drain(..take));
    if offline.ended && offline.pending.is_empty() {
        finished.0 = true;
    }
    let started = Instant::now();
    let mut latest = None;
    offline
        .analyzer
        .push_stereo(&offline.frame, |f| latest = Some(*f));
    if let Some(features) = latest {
        audio.snapshot = Snapshot {
            features,
            // Analysed this very frame: no phase extrapolation.
            at: Instant::now(),
            analysis_ms: started.elapsed().as_secs_f32() * 1000.0,
            // Stepped by the frames themselves: no thread, no wait.
            wake_ms: 0.0,
            wait_ms: 0.0,
        };
    }
}

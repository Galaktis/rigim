//! Visualizations: folders holding a `visualization.toml` and WGSL files, found on disk,
//! switched with the arrow keys and reloaded as soon as a file changes. This side (the main
//! world) loads them, shapes the audio into each one's parameters, moves the camera, and
//! hands it all to `render`, which draws on the GPU.

mod render;
mod scale;
mod shader;
mod spec;
pub mod starter;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bytemuck::{Pod, Zeroable};

use crate::analysis::{
    AudioFeatures, BAND_COUNT, PITCH_CLASSES, Tonality, VOICE_COUNT, WAVEFORM_LEN,
};
use crate::audio::Audio;
pub use scale::{MAX_SCALE, MIN_SCALE, ScaleMode};
use shader::Stage;
use spec::{MAX_CLOCKS, MAX_PARAMS, Pass, Signal, Spec};

/// Blends the outgoing and incoming visualizations while switching.
const CROSSFADE_SHADER: &str = include_str!("crossfade.wgsl");

/// The file that makes a folder a visualization.
pub const SPEC_FILE: &str = "visualization.toml";
/// How often files are checked for changes.
const WATCH_SECONDS: f32 = 0.3;
/// The visualization's name shows this long after switching.
const NAME_SECONDS: f32 = 3.0;
/// After a switch, the previous visualization keeps getting its uniforms this long, so the
/// render world can crossfade from it (compiling the new one can take a moment).
const KEEP_PREVIOUS_SECONDS: f32 = 10.0;
/// The beat shape (`frame.beat`) only shows when the tracker is at least this sure…
const BEAT_SURE_FROM: f32 = 0.2;
const BEAT_SURE_AT: f32 = 0.5;
/// …and falls as `(1 - phase)^BEAT_SHARPNESS` between beats.
const BEAT_SHARPNESS: f32 = 3.0;
/// `frame.windup` rises from 0 to 1 over this long before each beat: long enough to be seen
/// gathering (a dozen frames), short enough to read as part of the hit.
const WINDUP_SECONDS: f32 = 0.18;
/// `frame.beat_in` while no tempo is known.
const NO_BEAT_SECONDS: f32 = 1000.0;
/// Beats to a bar, and bars to a phrase: the camera's `phrase_drift` takes a new place every
/// phrase.
const BEATS_PER_BAR: f32 = 4.0;
const BARS_PER_PHRASE: u64 = 4;
/// The camera reaches a new drift, or follows a correction of the bar count, this smoothly.
const DRIFT_SECONDS: f32 = 1.5;
/// The `drop` signal (1 on a drop) falls by e every this many seconds: a drop is a moment
/// to dwell on, not a hit.
const DROP_FALL_SECONDS: f32 = 0.8;
/// The `chord` signal (1 on a chord change) falls by e every this many seconds.
const CHORD_FALL_SECONDS: f32 = 0.4;
/// `frame.key_hue` follows a change of key over this long: a palette turns, it does not jump.
const KEY_HUE_SECONDS: f32 = 3.0;
/// Seconds since an event that has not happened yet.
const NEVER_SECONDS: f32 = 1000.0;
/// `--cycle music`: a visualization stays at least this long, and at most that long when
/// the music gives no reason to move on.
const DIRECTOR_MIN_SECONDS: f32 = 20.0;
const DIRECTOR_MAX_SECONDS: f32 = 90.0;
/// A voice's hit pulse (1 on the hit) falls by e every this many seconds.
const HIT_FALL_SECONDS: f32 = 0.12;
/// `Up`/`Down` change the sensitivity by this factor, within these bounds.
const SENSITIVITY_STEP: f32 = 1.25;
const SENSITIVITY_RANGE: (f32, f32) = (MIN_SENSITIVITY, MAX_SENSITIVITY);
pub const MIN_SENSITIVITY: f32 = 0.33;
pub const MAX_SENSITIVITY: f32 = 4.0;
/// The pulses a param can follow: one per voice (1 on its hits), then the chord changes.
const PULSE_COUNT: usize = VOICE_COUNT + 1;
const CHORD_PULSE: usize = VOICE_COUNT;
type Pulses = [f32; PULSE_COUNT];
/// Room for more voices in the GPU layout without breaking it.
const GPU_VOICES: usize = 8;
/// The history the shaders can read back (`band_ago`, `voice_ago`): a row of the spectrum
/// and the voices' levels this many times a second, this many rows kept (17 s). The row
/// count divides 2^32, so the wrapping row counter stays in step with the ring.
pub const HISTORY_RATE: f64 = 60.0;
pub const HISTORY_ROWS: u32 = 1024;
/// A row: the bands, then the voices' levels.
pub const HISTORY_WIDTH: usize = BAND_COUNT + GPU_VOICES;
/// The shaders get the ages of this many hits per voice (a `vec4` each).
const HITS_KEPT: usize = 4;

pub struct VizPlugin {
    /// Where visualizations are looked for, in order.
    pub dirs: Vec<PathBuf>,
    /// The one to start with (folder name or `name` in its file).
    pub start: Option<String>,
    pub cycle: Option<Cycle>,
    pub tier: Tier,
    /// `--scale`: the share of the window's size visualizations are drawn at.
    pub scale: ScaleMode,
    /// `--start-time`: the first visualization starts as if it had been shown this long.
    pub start_time: f64,
    /// Start with the flash guard on (`G` toggles it).
    pub guard: bool,
    /// The sensitivity to start with (1: as the analysis gives it).
    pub sensitivity: f32,
    /// Write a visualization's name when it comes (not in a video that has its own title).
    pub names: bool,
}

/// Whether a visualization's name is written when it comes.
#[derive(Resource)]
struct ShowNames(bool);

/// `--cycle`: when to move on to the next visualization by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cycle {
    /// Every this many seconds.
    Every(f32),
    /// When the music moves on: a new section, a drop (the director).
    Music,
}

/// The size visualizations are drawn at for a window (or video) of `size`, at render scale
/// `scale`. One formula for both worlds: the shaders' `frame.resolution` and the images'.
pub fn scaled(size: UVec2, scale: f32) -> UVec2 {
    (size.as_vec2() * scale).round().as_uvec2().max(UVec2::ONE)
}

/// GPU quality tiers: particle counts and buffer resolutions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tier {
    Low,
    #[default]
    High,
    Ultra,
}

impl Tier {
    /// `low`, `high` or `ultra` (as `--tier` takes it).
    pub fn parse(name: &str) -> Option<Self> {
        [Tier::Low, Tier::High, Tier::Ultra]
            .into_iter()
            .find(|tier| tier.name() == name)
    }

    /// As the shaders get it (`frame.tier`): 0, 1, 2.
    fn index(self) -> f32 {
        match self {
            Tier::Low => 0.0,
            Tier::High => 1.0,
            Tier::Ultra => 2.0,
        }
    }

    fn next(self) -> Self {
        match self {
            Tier::Low => Tier::High,
            Tier::High => Tier::Ultra,
            Tier::Ultra => Tier::Low,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Tier::Low => "low",
            Tier::High => "high",
            Tier::Ultra => "ultra",
        }
    }

    /// Offscreen buffers are this much smaller than asked on the tier.
    pub fn buffer_scale(self) -> f32 {
        match self {
            Tier::Low => 0.5,
            Tier::High | Tier::Ultra => 1.0,
        }
    }
}

/// A loaded visualization, as the render world needs it.
pub struct Loaded {
    /// A new one each time the folder is read from disk: the render world builds pipelines
    /// once per version, and finds them again when the same version comes back.
    pub version: u64,
    /// Its folder: switching to another folder crossfades, reloading the same one doesn't.
    pub dir: PathBuf,
    pub spec: Spec,
    pub passes: Vec<PassShaders>,
}

pub struct Compiled {
    pub shader: Handle<Shader>,
    /// Where the creator's lines are, to map error line numbers back to their files.
    pub lines: shader::Lines,
    pub file: String,
}

pub enum PassShaders {
    Fullscreen(Compiled),
    Particles { simulate: Compiled, draw: Compiled },
}

/// The per-frame uniform; its layout matches `Frame` in `prelude.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct FrameData {
    pub time: f32,
    pub delta: f32,
    pub resolution: [f32; 2],
    pub level: f32,
    pub peak: f32,
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    pub onset: f32,
    pub beat: f32,
    pub beat_phase: f32,
    pub bpm: f32,
    pub confidence: f32,
    pub silence: f32,
    pub beats: f32,
    /// The quality tier: 0 low, 1 high, 2 ultra.
    pub tier: f32,
    /// Seconds to the next beat, and the rise before it (0 to 1 over `WINDUP_SECONDS`).
    pub beat_in: f32,
    pub windup: f32,
    /// The bar: like `beat` and `beat_phase` over four beats, bars so far, how sure.
    pub bar: f32,
    pub bar_phase: f32,
    pub bars: f32,
    pub bar_confidence: f32,
    /// How likely a kick is on the next beat.
    /// The song's larger shape: how much it is building up, drops and sections so far,
    /// seconds since the last drop.
    pub buildup: f32,
    pub drops: f32,
    pub sections: f32,
    pub since_drop: f32,
    /// The key: its root (0 = C … 11 = B), 1 if minor, how well the music fits it, and its
    /// place on the circle of fifths as a hue (`0..1`, following a change smoothly).
    pub key: f32,
    pub key_minor: f32,
    pub key_confidence: f32,
    pub key_hue: f32,
    /// (The matrices start on a multiple of 16 bytes: scalars come in fours.)
    pub kick_due: f32,
    pub view_proj: [[f32; 4]; 4],
    pub inverse_view_proj: [[f32; 4]; 4],
    pub camera_position: [f32; 4],
    pub camera_right: [f32; 4],
    pub camera_up: [f32; 4],
}

/// One clock as the shaders get it; matches `Clock` in the generated WGSL.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default, Debug, PartialEq)]
pub struct ClockData {
    /// Ticks so far (wrapping after 2^32), and how many of them began this frame.
    pub tick: u32,
    pub started: u32,
    /// How far into the tick, `0..1`.
    pub fract: f32,
    pub rate: f32,
}

/// The audio storage buffer; matches `Audio` in `prelude.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct AudioData {
    pub bands: [f32; BAND_COUNT],
    pub waveform: [f32; WAVEFORM_LEN],
    /// Per voice: level, hit pulse, pitch, seconds since its last hit.
    pub voices: [[f32; 4]; GPU_VOICES],
    /// Per voice: hits so far (wrapping), so a shader can tell one hit from the next.
    pub hits: [u32; GPU_VOICES],
    /// How much each of the twelve notes sounds, C first.
    pub chroma: [f32; PITCH_CLASSES],
    /// The chord: its root (0 = C), 1 if minor, seconds since it changed, changes so far.
    pub chord: [f32; 4],
    /// Per band: where it sits between the speakers (-1 left, 1 right), how wide it is.
    pub pan: [f32; BAND_COUNT],
    pub width: [f32; BAND_COUNT],
    /// Per voice: seconds since each of its last `HITS_KEPT` hits, the latest first.
    pub hit_ages: [[f32; HITS_KEPT]; GPU_VOICES],
    /// The history texture: its newest row, how far toward the next one (`0..1`), rows per
    /// second, rows kept.
    pub history: [f32; 4],
}

/// What the render world gets each frame.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct VizFrame {
    pub tier: Tier,
    /// The render scale, `MIN_SCALE..=1`: visualizations are drawn at this share of the
    /// window's size and stretched over it.
    pub scale: f32,
    pub audio: AudioData,
    /// The history's newest row (the bands, then the voices' levels), and rows made so far
    /// (wrapping): the render world writes the ones it has not into the history texture.
    pub history_row: [f32; HISTORY_WIDTH],
    pub history_total: u32,
    /// The visualization shown, and the one it replaces while they crossfade.
    pub current: Option<Slot>,
    pub previous: Option<Slot>,
    /// Draw only this color this frame: the recorder's warmup and its marker frame.
    pub hold: Option<LinearRgba>,
    /// The flash guard: dim flashes that come more than a few times a second
    /// (`crossfade.wgsl`).
    pub guard: bool,
}

/// One visualization's uniforms for this frame.
#[derive(Clone)]
pub struct Slot {
    pub loaded: Arc<Loaded>,
    pub frame: FrameData,
    pub params: [f32; MAX_PARAMS],
    pub clocks: [ClockData; MAX_CLOCKS],
}

impl VizFrame {
    /// The uniforms for a given loaded version, if it is still current or previous.
    pub fn slot(&self, version: u64) -> Option<&Slot> {
        [&self.current, &self.previous]
            .into_iter()
            .flatten()
            .find(|s| s.loaded.version == version)
    }
}

/// Shader compile errors found by the render world, shown on screen; and whether a
/// visualization is drawing yet (the recorder waits for it).
#[derive(Resource, Clone, Default)]
pub struct GpuErrors(
    pub Arc<Mutex<Option<String>>>,
    pub Arc<std::sync::atomic::AtomicBool>,
);

impl GpuErrors {
    pub fn is_ready(&self) -> bool {
        self.1.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[derive(Resource)]
struct Library {
    dirs: Vec<PathBuf>,
    /// Visualization folders found, sorted by name.
    entries: Vec<PathBuf>,
    /// `--viz a,b,c`: `entries` is that sequence, not to be looked for again.
    sequence: bool,
    current: usize,
    loaded: Option<Arc<Loaded>>,
    /// Files of the current visualization and when they last changed.
    stamps: Stamps,
    /// Every folder loaded so far, with its files as they were then. Coming back to an
    /// unchanged folder reuses it: Bevy never frees a shader or a pipeline once compiled, so
    /// loading again on every switch only grew the memory (and compiled the same code again).
    visited: HashMap<PathBuf, (Arc<Loaded>, Stamps)>,
    since_check: f32,
    version: u64,
    /// Why the last load failed (the previous visualization keeps running).
    error: Option<String>,
    /// Time since the last switch, for showing the name.
    since_switch: f32,
    /// The current visualization's clock and parameters.
    run: Run,
    /// The visualization switched away from, its clock and parameters, and how long ago.
    previous: Option<(Arc<Loaded>, Run, f32)>,
    cycle: Option<Cycle>,
    /// `--cycle music`: the song's sections and drops as of the last frame, and whether the
    /// director says to move on now.
    events: u64,
    directed: bool,
    /// `--start-time`, until the first visualization has taken it.
    start_time: f64,
}

/// What a visualization carries from frame to frame: how long it has been shown, and its
/// parameters in the spec's (sorted) order. Seconds and sums are f64: an f32 holds 4.5 hours
/// to 2 ms only, and stops taking a frame's small step once a sum has grown large.
#[derive(Default)]
struct Run {
    /// Seconds it has been shown: `frame.time`. It starts over on each switch.
    clock: f64,
    smoothed: Vec<f32>,
    /// For `integrate` params: the value summed over time.
    sums: Vec<f64>,
    /// Per clock: the tick the last frame shown was in (-1 before the first).
    ticks: Vec<i64>,
    /// The last frame was shaped while the recorder held the picture.
    held: bool,
    /// Where the camera's `phrase_drift` has it now, in degrees.
    drift: f32,
}

/// The level a signal is taken to have had, to give `--start-time` its sums.
const TYPICAL_SIGNAL: f32 = 0.3;

impl Run {
    /// A run that has already lasted `seconds` (`--start-time`): its clock there, and its
    /// integrated params about where a song would have taken them.
    fn begun(spec: &Spec, seconds: f64) -> Self {
        let sums = spec.params.values().map(|param| {
            let speed = match param.from {
                Some(_) => TYPICAL_SIGNAL * param.scale + param.offset,
                None => param.value,
            };
            let sum = speed as f64 * seconds;
            match param.wrap {
                Some(period) => sum.rem_euclid(period),
                None => sum,
            }
        });
        Self {
            clock: seconds,
            smoothed: vec![0.0; spec.params.len()],
            sums: sums.collect(),
            ..default()
        }
    }
}

/// `--scale auto`: the controller that finds the render scale (none when it is fixed).
#[derive(Resource)]
struct RenderScale {
    auto: Option<scale::AutoScale>,
}

/// What `S` goes through.
const SCALE_CHOICES: [ScaleMode; 4] = [
    ScaleMode::Auto,
    ScaleMode::Fixed(1.0),
    ScaleMode::Fixed(0.7),
    ScaleMode::Fixed(0.5),
];

/// What is on screen, for those outside who keep it (the settings): the visualization's
/// folder (empty while there is none) and the render scale's mode.
#[derive(Resource)]
pub struct Shown {
    pub folder: String,
    pub scale: ScaleMode,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            folder: String::new(),
            scale: ScaleMode::Auto,
        }
    }
}

fn note_shown(
    library: Res<Library>,
    scale: Res<RenderScale>,
    frame: Res<VizFrame>,
    mut shown: ResMut<Shown>,
) {
    let folder = library
        .entries
        .get(library.current)
        .and_then(|dir| dir.file_name())
        .map(|name| name.to_string_lossy());
    let mode = match &scale.auto {
        Some(_) => ScaleMode::Auto,
        None => ScaleMode::Fixed(frame.scale),
    };
    // (Compared first: writing would mark it changed every frame.)
    if folder.as_deref().unwrap_or("") != shown.folder || mode != shown.scale {
        shown.folder = folder.map(|name| name.into_owned()).unwrap_or_default();
        shown.scale = mode;
    }
}

/// `G`: the flash guard on or off.
fn switch_guard(
    keys: Res<ButtonInput<bevy::input::keyboard::Key>>,
    mut frame: ResMut<VizFrame>,
    notice: Option<ResMut<crate::help::Notice>>,
) {
    if !crate::help::letter_pressed(&keys, 'g') {
        return;
    }
    frame.guard = !frame.guard;
    let text = if frame.guard {
        "Flash guard on: flashes are limited to a few a second"
    } else {
        "Flash guard off: the picture may flash fast"
    };
    info!("{text}");
    if let Some(mut notice) = notice {
        notice.show(text);
    }
}

/// `S`: the next render scale (auto, then fixed ones).
fn switch_scale(
    keys: Res<ButtonInput<bevy::input::keyboard::Key>>,
    mut scale: ResMut<RenderScale>,
    mut frame: ResMut<VizFrame>,
    notice: Option<ResMut<crate::help::Notice>>,
) {
    if !crate::help::letter_pressed(&keys, 's') {
        return;
    }
    let now = match &scale.auto {
        Some(_) => ScaleMode::Auto,
        None => ScaleMode::Fixed(frame.scale),
    };
    let at = SCALE_CHOICES.iter().position(|c| *c == now);
    let next = SCALE_CHOICES[at.map_or(0, |at| (at + 1) % SCALE_CHOICES.len())];
    let text = match next {
        ScaleMode::Auto => {
            scale.auto = Some(scale::AutoScale::default());
            frame.scale = 1.0;
            "Drawn at the size that holds the display's rate (auto)".to_string()
        }
        ScaleMode::Fixed(share) => {
            scale.auto = None;
            frame.scale = share;
            format!("Drawn at {:.0}% of the window", share * 100.0)
        }
    };
    info!("render scale: {text}");
    if let Some(mut notice) = notice {
        notice.show(text);
    }
}

/// The display's period when no monitor says its rate.
const DEFAULT_REFRESH_SECONDS: f32 = 1.0 / 60.0;
/// After a switch, slow frames are a visualization compiling, not the picture's cost.
const SETTLE_SECONDS: f32 = 2.0;

/// `--scale auto`: lowers the render scale when frames are slow, tries it higher when they
/// have been on time for a while.
fn adapt_scale(
    time: Res<Time<Real>>,
    monitors: Query<&bevy::window::Monitor>,
    library: Res<Library>,
    errors: Res<GpuErrors>,
    mut scale: ResMut<RenderScale>,
    mut frame: ResMut<VizFrame>,
) {
    let Some(auto) = &mut scale.auto else {
        return;
    };
    // The slowest display's period (the window may be on any of them), and never less than
    // 60 frames a second's: a fast screen is no reason to blur a picture that is smooth.
    let period = monitors
        .iter()
        .filter_map(|m| m.refresh_rate_millihertz)
        .min()
        .map_or(DEFAULT_REFRESH_SECONDS, |mhz| 1000.0 / mhz as f32)
        .max(scale::ENOUGH_SECONDS);
    let settling = !errors.is_ready() || library.since_switch < SETTLE_SECONDS;
    let wanted = auto.update(time.delta_secs(), period, settling);
    if frame.scale != wanted {
        info!(
            "render scale: {:.0}% (frames took {:.1} ms)",
            wanted * 100.0,
            auto.decided_on() * 1000.0
        );
        frame.scale = wanted;
    }
}

/// Voice hits and drops as the visuals count them.
#[derive(Resource)]
struct ParamState {
    /// Per voice: hits counted so far, seconds since the last one, and since each of the
    /// last few (the latest first).
    hits: [u64; VOICE_COUNT],
    since_hit: [f32; VOICE_COUNT],
    hit_ages: [[f32; HITS_KEPT]; VOICE_COUNT],
    /// Drops counted so far, seconds since the last one.
    drops: u64,
    since_drop: f32,
    /// The same for chord changes.
    chords: u64,
    since_chord: f32,
    /// `frame.key_hue`, and whether a key has given it a first value.
    key_hue: f32,
    has_key: bool,
    /// Seconds the history has run (its rows are counted from it, in f64: never one
    /// skipped or doubled).
    history_time: f64,
}

impl Default for ParamState {
    fn default() -> Self {
        Self {
            hits: [0; VOICE_COUNT],
            since_hit: [0.0; VOICE_COUNT],
            hit_ages: [[NEVER_SECONDS; HITS_KEPT]; VOICE_COUNT],
            drops: 0,
            since_drop: NEVER_SECONDS,
            chords: 0,
            since_chord: NEVER_SECONDS,
            key_hue: 0.0,
            has_key: false,
            history_time: 0.0,
        }
    }
}

impl Plugin for VizPlugin {
    fn build(&self, app: &mut App) {
        let found = discover(&self.dirs);
        let (entries, current) = chosen(found.clone(), self.start.as_deref());
        let sequence = entries != found;
        if entries.is_empty() {
            warn!(
                "no visualization found (looked in {})",
                self.dirs
                    .iter()
                    .map(|d| d.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        let errors = GpuErrors::default();
        let crossfade = app
            .world_mut()
            .resource_mut::<Assets<Shader>>()
            .add(Shader::from_wgsl(CROSSFADE_SHADER, "rigim/crossfade.wgsl"));
        app.add_plugins((
            ExtractResourcePlugin::<VizFrame>::default(),
            render::VizRenderPlugin {
                errors: errors.clone(),
                crossfade,
            },
        ))
        .insert_resource(errors)
        .insert_resource(ShowNames(self.names))
        .insert_resource(Library {
            dirs: self.dirs.clone(),
            entries,
            sequence,
            current,
            loaded: None,
            stamps: Vec::new(),
            visited: HashMap::new(),
            since_check: WATCH_SECONDS,
            version: 0,
            error: None,
            since_switch: 0.0,
            run: Run::default(),
            previous: None,
            cycle: self.cycle,
            events: 0,
            directed: false,
            start_time: self.start_time,
        })
        .insert_resource(RenderScale {
            auto: matches!(self.scale, ScaleMode::Auto).then(scale::AutoScale::default),
        })
        .insert_resource(VizFrame {
            tier: self.tier,
            scale: match self.scale {
                ScaleMode::Fixed(scale) => scale.clamp(MIN_SCALE, MAX_SCALE),
                ScaleMode::Auto => 1.0,
            },
            audio: AudioData::zeroed(),
            history_row: [0.0; HISTORY_WIDTH],
            history_total: 0,
            current: None,
            previous: None,
            hold: None,
            guard: self.guard,
        })
        .init_resource::<ParamState>()
        .insert_resource(Sensitivity(self.sensitivity))
        .init_resource::<Shown>()
        .add_systems(Update, note_shown)
        .add_systems(
            Update,
            (
                adjust_sensitivity,
                switch_guard,
                (switch_scale, adapt_scale).chain(),
            )
                .before(update_frame),
        )
        .add_systems(Startup, (load_current, spawn_label))
        .add_systems(
            Update,
            (direct, switch, watch, update_frame, update_label).chain(),
        );
    }
}

/// Visualization folders under each directory (and the directories themselves, if they are
/// one), sorted by folder name.
fn discover(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in dirs {
        if dir.join(SPEC_FILE).is_file() {
            found.push(dir.clone());
            continue;
        }
        let Ok(read) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut here: Vec<PathBuf> = read
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.join(SPEC_FILE).is_file())
            .collect();
        here.sort();
        found.extend(here);
    }
    // One folder can be reached twice under two names (`./visualizations` is also the one
    // next to the executable when started from there): keep the first.
    let mut seen = HashSet::new();
    found.retain(|dir| seen.insert(std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone())));
    found
}

/// What `--viz` leaves of the visualizations found, and the one to start with. One name: all
/// of them, starting there. Several, with commas: only those, in that order, so the arrows
/// and `--cycle` go through a chosen sequence (a video's). A name that is not found is said
/// and left out; none found: all of them.
fn chosen(all: Vec<PathBuf>, wanted: Option<&str>) -> (Vec<PathBuf>, usize) {
    let Some(wanted) = wanted else {
        return (all, 0);
    };
    if !wanted.contains(',') {
        let current = find(&all, wanted).unwrap_or(0);
        return (all, current);
    }
    let mut list = Vec::new();
    for name in wanted.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        match find(&all, name) {
            Some(index) => list.push(all[index].clone()),
            None => warn!("--viz: no visualization named \"{name}\""),
        }
    }
    if list.is_empty() { (all, 0) } else { (list, 0) }
}

fn find(entries: &[PathBuf], wanted: &str) -> Option<usize> {
    let wanted = wanted.to_lowercase();
    entries.iter().position(|dir| {
        let folder = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let name = std::fs::read_to_string(dir.join(SPEC_FILE))
            .ok()
            .and_then(|t| Spec::parse(&t).ok())
            .map(|s| s.name.to_lowercase())
            .unwrap_or_default();
        folder == wanted || name == wanted
    })
}

fn load_current(
    mut library: ResMut<Library>,
    mut shaders: ResMut<Assets<Shader>>,
    errors: Res<GpuErrors>,
) {
    let Some(dir) = library.entries.get(library.current).cloned() else {
        return;
    };
    let visited = library
        .visited
        .get(&dir)
        .filter(|(_, stamps)| unchanged(stamps))
        .cloned();
    let result = match visited {
        Some(known) => Ok(known),
        None => {
            library.version += 1;
            load(&dir, library.version, &mut shaders).map(|(loaded, stamps)| {
                let known = (Arc::new(loaded), stamps);
                library.visited.insert(dir.clone(), known.clone());
                known
            })
        }
    };
    match result {
        Ok((loaded, stamps)) => {
            info!("visualization: {} ({})", loaded.spec.name, dir.display());
            let same_folder = library.loaded.as_ref().is_some_and(|l| l.dir == dir);
            // An edit keeps its clock and values (no jump; `shape` sizes them to the new
            // params). Another folder starts from zero.
            if !same_folder {
                let start = std::mem::take(&mut library.start_time);
                let run = std::mem::replace(&mut library.run, Run::begun(&loaded.spec, start));
                library.previous = library.loaded.take().map(|l| (l, run, 0.0));
            }
            library.loaded = Some(loaded);
            library.error = None;
            library.stamps = stamps;
            if let Ok(mut e) = errors.0.lock() {
                *e = None;
            }
        }
        Err((message, stamps)) => {
            warn!("{message}");
            library.error = Some(message);
            // Watch the broken files too: fixing them reloads.
            library.stamps = stamps;
        }
    }
}

type Stamps = Vec<(PathBuf, Option<SystemTime>)>;

fn stamp(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Whether these files are still as they were when stamped.
fn unchanged(stamps: &Stamps) -> bool {
    stamps.iter().all(|(path, when)| stamp(path) == *when)
}

/// Reads and compiles a visualization folder. On failure, still returns the files to watch.
fn load(
    dir: &Path,
    version: u64,
    shaders: &mut Assets<Shader>,
) -> Result<(Loaded, Stamps), (String, Stamps)> {
    let spec_path = dir.join(SPEC_FILE);
    let mut stamps = vec![(spec_path.clone(), stamp(&spec_path))];
    let folder = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let text = std::fs::read_to_string(&spec_path)
        .map_err(|e| (format!("{}: {e}", spec_path.display()), stamps.clone()))?;
    let spec =
        Spec::parse(&text).map_err(|e| (format!("{folder}/{SPEC_FILE}: {e}"), stamps.clone()))?;
    for file in spec.shader_files() {
        let path = dir.join(file);
        stamps.push((path.clone(), stamp(&path)));
    }
    // The folder's shared code, if it has some (watched like the rest).
    let common_path = dir.join(shader::COMMON_FILE);
    stamps.push((common_path.clone(), stamp(&common_path)));
    let common = std::fs::read_to_string(&common_path).ok();
    let particles_path = dir.join(shader::PARTICLES_FILE);
    stamps.push((particles_path.clone(), stamp(&particles_path)));
    let particles = std::fs::read_to_string(&particles_path).ok();
    let shared = shader::Shared {
        common: common.as_deref(),
        particles: particles.as_deref(),
    };
    let param_names: Vec<&str> = spec.params.keys().map(String::as_str).collect();
    let clock_names: Vec<&str> = spec.clocks.keys().map(String::as_str).collect();
    let mut compile = |file: &str, stage: Stage, inputs: &[&str]| {
        let (full, lines) = source(dir, file, stage, shared, &param_names, &clock_names, inputs)?;
        let shader = shaders.add(Shader::from_wgsl(full, format!("{folder}/{file}")));
        Ok::<_, String>(Compiled {
            shader,
            lines,
            file: format!("{folder}/{file}"),
        })
    };
    let mut passes = Vec::new();
    for pass in &spec.passes {
        let compiled: Result<Vec<Compiled>, String> = pass_files(pass)
            .into_iter()
            .map(|(file, stage, inputs)| compile(file, stage, &inputs))
            .collect();
        let mut compiled = compiled.map_err(|e| (e, stamps.clone()))?.into_iter();
        // One file is a fullscreen pass; two are a particle pass's simulation and drawing.
        passes.push(match (compiled.next(), compiled.next()) {
            (Some(simulate), Some(draw)) => PassShaders::Particles { simulate, draw },
            (Some(shader), None) => PassShaders::Fullscreen(shader),
            _ => unreachable!("a pass has one or two shader files"),
        });
    }
    Ok((
        Loaded {
            version,
            dir: dir.to_path_buf(),
            spec,
            passes,
        },
        stamps,
    ))
}

/// A pass's shader files in the order they are compiled, what each is for, and the buffers a
/// fullscreen one reads.
fn pass_files(pass: &Pass) -> Vec<(&str, Stage, Vec<&str>)> {
    match pass {
        Pass::Fullscreen {
            shader,
            inputs,
            particles,
            ..
        } => vec![(
            shader.as_str(),
            match particles {
                Some(_) => Stage::FullscreenParticles,
                None => Stage::Fullscreen,
            },
            inputs.iter().map(String::as_str).collect(),
        )],
        Pass::Particles {
            simulate,
            draw,
            shape,
            segments,
            inputs,
            ..
        } => {
            let inputs: Vec<&str> = inputs.iter().map(String::as_str).collect();
            let stage = match shape {
                spec::Shape::Sprite => Stage::Draw,
                spec::Shape::Streak => Stage::DrawStreak {
                    segments: *segments,
                },
                spec::Shape::Box => Stage::DrawBox,
            };
            vec![
                (simulate.as_str(), Stage::Simulate, inputs.clone()),
                (draw.as_str(), stage, inputs),
            ]
        }
    }
}

/// The full WGSL the GPU gets for one shader file of a folder, and where the creator's lines
/// are in it.
fn source(
    dir: &Path,
    file: &str,
    stage: Stage,
    shared: shader::Shared,
    params: &[&str],
    clocks: &[&str],
    inputs: &[&str],
) -> Result<(String, shader::Lines), String> {
    let text = std::fs::read_to_string(dir.join(file)).map_err(|e| {
        let folder = dir.file_name().unwrap_or_default().to_string_lossy();
        format!("{folder}/{file}: {e}")
    })?;
    Ok(shader::build(
        stage, file, &text, shared, params, clocks, inputs,
    ))
}

/// How strongly the visuals react: `Up`/`Down`. Levels go through `1 - (1 - x)^s`, so 1 leaves
/// them alone, more lifts quiet sounds toward full (never past it), less calms them.
#[derive(Resource)]
pub struct Sensitivity(pub f32);

impl Default for Sensitivity {
    fn default() -> Self {
        Self(1.0)
    }
}

fn sensitize(x: f32, s: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powf(s)
}

/// The features as the visuals see them at this sensitivity: levels, bands and voices lifted
/// or calmed (hits, tempo and pitch untouched).
fn sensitized(f: &AudioFeatures, s: f32) -> AudioFeatures {
    let mut out = *f;
    if (s - 1.0).abs() < 1e-3 {
        return out;
    }
    for value in [
        &mut out.level,
        &mut out.peak,
        &mut out.bass,
        &mut out.mid,
        &mut out.treble,
        &mut out.onset,
    ] {
        *value = sensitize(*value, s);
    }
    for band in &mut out.bands {
        *band = sensitize(*band, s);
    }
    for voice in &mut out.voices {
        voice.level = sensitize(voice.level, s);
    }
    out
}

/// `Up`/`Down`: more or less sensitive.
fn adjust_sensitivity(
    keys: Res<ButtonInput<KeyCode>>,
    mut sensitivity: ResMut<Sensitivity>,
    notice: Option<ResMut<crate::help::Notice>>,
) {
    let factor = if keys.just_pressed(KeyCode::ArrowUp) {
        SENSITIVITY_STEP
    } else if keys.just_pressed(KeyCode::ArrowDown) {
        1.0 / SENSITIVITY_STEP
    } else {
        return;
    };
    let (low, high) = SENSITIVITY_RANGE;
    sensitivity.0 = (sensitivity.0 * factor).clamp(low, high);
    // Snap back to exactly 1 when passing it, so "normal" is reachable.
    if (sensitivity.0 - 1.0).abs() < 0.05 {
        sensitivity.0 = 1.0;
    }
    if let Some(mut notice) = notice {
        notice.show(format!("Sensitivity ×{:.2}", sensitivity.0));
    }
}

/// `--cycle music`, the director: move on when the music does (a new section, a drop), not
/// more often than every so long, and at last without a reason.
fn direct(audio: Res<Audio>, mut library: ResMut<Library>) {
    let f = &audio.snapshot.features;
    let events = f.sections + f.drops;
    let moved = events != library.events;
    library.events = events;
    library.directed = (moved && library.since_switch >= DIRECTOR_MIN_SECONDS)
        || library.since_switch >= DIRECTOR_MAX_SECONDS;
}

/// Arrow keys switch visualizations; `Q` cycles the quality tier.
fn switch(
    keys: Res<ButtonInput<KeyCode>>,
    letters: Res<ButtonInput<bevy::input::keyboard::Key>>,
    mut library: ResMut<Library>,
    mut frame: ResMut<VizFrame>,
    shaders: ResMut<Assets<Shader>>,
    errors: Res<GpuErrors>,
    notice: Option<ResMut<crate::help::Notice>>,
) {
    if crate::help::letter_pressed(&letters, 'q') {
        frame.tier = frame.tier.next();
        info!("quality: {}", frame.tier.name());
        if let Some(mut notice) = notice {
            notice.show(format!("Quality: {}", frame.tier.name()));
        }
    }
    let due = match library.cycle {
        Some(Cycle::Every(seconds)) => library.since_switch >= seconds,
        Some(Cycle::Music) => std::mem::take(&mut library.directed),
        None => false,
    };
    let step: isize = if keys.just_pressed(KeyCode::ArrowRight) || due {
        1
    } else if keys.just_pressed(KeyCode::ArrowLeft) {
        -1
    } else {
        return;
    };
    // New folders may have appeared (a chosen sequence stays as it was asked).
    let current = library.entries.get(library.current).cloned();
    if !library.sequence {
        library.entries = discover(&library.dirs);
    }
    let count = library.entries.len() as isize;
    if count == 0 {
        return;
    }
    // (A sequence may name one twice: its place is the count, not the folder.)
    let at = match library.sequence {
        true => library.current,
        false => current
            .and_then(|c| library.entries.iter().position(|e| *e == c))
            .unwrap_or(0),
    } as isize;
    library.current = (at + step).rem_euclid(count) as usize;
    library.since_switch = 0.0;
    load_current(library, shaders, errors);
}

/// Reloads the visualization when one of its files changed.
fn watch(
    time: Res<Time<Real>>,
    mut library: ResMut<Library>,
    shaders: ResMut<Assets<Shader>>,
    errors: Res<GpuErrors>,
) {
    library.since_check += time.delta_secs();
    if library.since_check < WATCH_SECONDS {
        return;
    }
    library.since_check = 0.0;
    if !unchanged(&library.stamps) {
        load_current(library, shaders, errors);
    }
}

/// Builds this frame's uniforms: audio shaped into parameters, the camera, the spectrum, for
/// the current visualization and (while they crossfade) the previous one.
fn update_frame(
    time: Res<Time>,
    audio: Res<Audio>,
    mut library: ResMut<Library>,
    camera: Single<&Camera, With<Camera3d>>,
    mut params: ResMut<ParamState>,
    mut out: ResMut<VizFrame>,
    sensitivity: Res<Sensitivity>,
) {
    // While the recorder holds the picture (its warm-up lasts a different time on each run),
    // nothing moves: a recording starts from the same state every time.
    let held = out.hold.is_some();
    let step = if held { 0.0 } else { time.delta_secs_f64() };
    let dt = step as f32;
    library.since_switch += dt;
    let snapshot = &audio.snapshot;
    let boosted = sensitized(&snapshot.features, sensitivity.0);
    let f = &boosted;
    // The phase as of now, not as of the last analysis: the beat lands on time. (Offline, the
    // snapshot is this very frame's.)
    let age = if audio.offline {
        0.0
    } else {
        snapshot.at.elapsed().as_secs_f32()
    };
    let phase = if f.bpm > 0.0 {
        (f.beat_phase + age * f.bpm / 60.0).rem_euclid(1.0)
    } else {
        0.0
    };
    // Hit pulses: 1 on each voice's hit, falling after (counts compared, so none is missed).
    let mut pulses = [0.0; PULSE_COUNT];
    for (v, voice) in f.voices.iter().enumerate() {
        if voice.hits < params.hits[v] {
            // A new source: start over.
            params.hits[v] = voice.hits;
        }
        if voice.hits > params.hits[v] {
            params.hits[v] = voice.hits;
            params.since_hit[v] = 0.0;
            params.hit_ages[v].rotate_right(1);
            params.hit_ages[v][0] = 0.0;
        } else {
            params.since_hit[v] += dt;
        }
        // (The latest ages with `since_hit`, which starts over on the hit's frame.)
        let latest = params.since_hit[v].min(NEVER_SECONDS);
        for (k, age) in params.hit_ages[v].iter_mut().enumerate() {
            *age = if k == 0 && voice.hits > 0 {
                latest
            } else {
                (*age + dt).min(NEVER_SECONDS)
            };
        }
        if voice.hits > 0 {
            pulses[v] = (-params.since_hit[v] / HIT_FALL_SECONDS).exp();
        }
    }
    if f.drops > params.drops {
        params.since_drop = 0.0;
    } else {
        params.since_drop = (params.since_drop + dt).min(NEVER_SECONDS);
    }
    // (Fewer than before: a new source, which starts over.)
    params.drops = f.drops;
    if f.chords > params.chords {
        params.since_chord = 0.0;
    } else {
        params.since_chord = (params.since_chord + dt).min(NEVER_SECONDS);
    }
    params.chords = f.chords;
    pulses[CHORD_PULSE] = (-params.since_chord / CHORD_FALL_SECONDS).exp();
    let hue = key_hue(f.key);
    if params.has_key {
        // The short way round the circle.
        let away = (hue - params.key_hue + 0.5).rem_euclid(1.0) - 0.5;
        let step = away * (1.0 - (-dt / KEY_HUE_SECONDS).exp());
        params.key_hue = (params.key_hue + step).rem_euclid(1.0);
    } else if f.key_confidence > 0.0 {
        params.key_hue = hue;
        params.has_key = true;
    }
    let sure =
        smoothstep(BEAT_SURE_FROM, BEAT_SURE_AT, f.beat_confidence) * (!f.silent as u8 as f32);
    let beat = (1.0 - phase).powf(BEAT_SHARPNESS) * sure;
    let (beat_in, bar_phase) = if f.bpm > 0.0 {
        let ahead = age * f.bpm / 60.0 / BEATS_PER_BAR;
        (
            (1.0 - phase) * 60.0 / f.bpm,
            (f.bar_phase + ahead).rem_euclid(1.0),
        )
    } else {
        (NO_BEAT_SECONDS, 0.0)
    };
    let windup = smoothstep(WINDUP_SECONDS, 0.0, beat_in) * sure;
    let bar = (1.0 - bar_phase).powf(BEAT_SHARPNESS) * sure * f.bar_confidence;
    let base = FrameData {
        delta: dt,
        // What is drawn into: the camera's target (the window, or the video being recorded)
        // at the render scale.
        resolution: scaled(
            camera.physical_target_size().unwrap_or(UVec2::ONE),
            out.scale,
        )
        .as_vec2()
        .to_array(),
        level: f.level,
        peak: f.peak,
        bass: f.bass,
        mid: f.mid,
        treble: f.treble,
        onset: f.onset,
        beat,
        beat_phase: phase,
        bpm: f.bpm,
        confidence: f.beat_confidence,
        silence: f.silent as u8 as f32,
        beats: f.beats as f32,
        tier: out.tier.index(),
        beat_in,
        windup,
        bar,
        bar_phase,
        bars: f.bars as f32,
        bar_confidence: f.bar_confidence,
        kick_due: f.kick_due,
        buildup: f.buildup,
        drops: f.drops as f32,
        sections: f.sections as f32,
        since_drop: params.since_drop,
        key: f.key.root as f32,
        key_minor: f.key.minor as u8 as f32,
        key_confidence: f.key_confidence,
        key_hue: params.key_hue,
        ..default()
    };
    let library = &mut *library;
    out.current = library
        .loaded
        .clone()
        .map(|loaded| shape(loaded, &mut library.run, f, &pulses, &base, step, held));
    if let Some((_, _, since)) = &mut library.previous {
        *since += dt;
        if *since > KEEP_PREVIOUS_SECONDS {
            library.previous = None;
        }
    }
    out.previous = library
        .previous
        .as_mut()
        .map(|(loaded, run, _)| shape(loaded.clone(), run, f, &pulses, &base, step, held));
    out.audio.bands = f.bands;
    out.audio.waveform = f.waveform;
    out.audio.chroma = f.chroma;
    out.audio.pan = f.pan;
    out.audio.width = f.width;
    out.audio.chord = [
        f.chord.root as f32,
        f.chord.minor as u8 as f32,
        params.since_chord,
        f.chords as f32,
    ];
    for (v, voice) in f.voices.iter().enumerate() {
        let since = if voice.hits > 0 {
            params.since_hit[v].min(1000.0)
        } else {
            1000.0
        };
        out.audio.voices[v] = [voice.level, pulses[v], voice.pitch, since];
        out.audio.hits[v] = voice.hits as u32;
        out.audio.hit_ages[v] = params.hit_ages[v];
        out.history_row[BAND_COUNT + v] = voice.level;
    }
    // The history: a row whenever its clock ticks, holding what sounds now.
    out.history_row[..BAND_COUNT].copy_from_slice(&f.bands);
    params.history_time += step;
    let rows = params.history_time * HISTORY_RATE;
    out.history_total = rows as u64 as u32;
    out.audio.history = [
        (out.history_total % HISTORY_ROWS) as f32,
        rows.fract() as f32,
        HISTORY_RATE as f32,
        HISTORY_ROWS as f32,
    ];
}

/// One visualization's uniforms after `step` more seconds: its time, its camera, its clocks,
/// and its parameters shaped from the audio. `held`: the recorder holds the picture (this
/// frame is not shown, except the one on which the hold ends).
fn shape(
    loaded: Arc<Loaded>,
    run: &mut Run,
    f: &AudioFeatures,
    pulses: &Pulses,
    base: &FrameData,
    step: f64,
    held: bool,
) -> Slot {
    let dt = step as f32;
    let spec = &loaded.spec;
    run.ticks.resize(spec.clocks.len(), -1);
    if run.held && !held {
        // The frame shown as the hold ended was shaped while it lasted: its ticks are spent.
        for (seen, clock) in run.ticks.iter_mut().zip(spec.clocks.values()) {
            *seen = (run.clock * clock.rate as f64).floor() as i64;
        }
    }
    run.held = held;
    run.clock += step;
    let mut clocks = [ClockData::default(); MAX_CLOCKS];
    for ((out, seen), clock) in clocks
        .iter_mut()
        .zip(&mut run.ticks)
        .zip(spec.clocks.values())
    {
        let position = run.clock * clock.rate as f64;
        let tick = position.floor();
        *out = ClockData {
            tick: (tick as u64 % (1 << 32)) as u32,
            started: (tick as i64 - *seen).clamp(0, u32::MAX as i64) as u32,
            // Rounded to f32, the last instant of a tick must not read as 1.
            fract: ((position - tick) as f32).min(1.0 - f32::EPSILON / 2.0),
            rate: clock.rate,
        };
        if !held {
            *seen = tick as i64;
        }
    }
    let mut frame = *base;
    frame.time = run.clock as f32;
    let wanted = drift(&loaded.spec.camera, f.bars, frame.bar_phase);
    run.drift = approach(run.drift, wanted, DRIFT_SECONDS, dt);
    let mut params = [0.0; MAX_PARAMS];
    let count = loaded.spec.params.len();
    run.smoothed.resize(count, 0.0);
    run.sums.resize(count, 0.0);
    for (i, param) in loaded.spec.params.values().enumerate() {
        let value = &mut run.smoothed[i];
        *value = match param.from {
            Some(signal) => {
                let target = read(signal, f, pulses, &frame);
                let seconds = if target > *value {
                    param.attack
                } else {
                    param.release
                };
                approach(*value, target, seconds, dt)
            }
            None => param.value,
        };
        let shaped = match param.from {
            Some(_) => *value * param.scale + param.offset,
            None => *value,
        };
        params[i] = if param.integrate {
            let sum = &mut run.sums[i];
            *sum += shaped as f64 * step;
            if let Some(period) = param.wrap {
                *sum = sum.rem_euclid(period);
            }
            *sum as f32
        } else {
            shaped
        };
    }
    // The camera last: it may follow the params just shaped.
    let followed = Followed::read(&loaded.spec, &params);
    camera(
        &loaded.spec.camera,
        run.clock,
        run.drift,
        followed,
        &mut frame,
    );
    Slot {
        loaded,
        frame,
        params,
        clocks,
    }
}

fn read(signal: Signal, f: &AudioFeatures, pulses: &Pulses, frame: &FrameData) -> f32 {
    match signal {
        Signal::Kick => f.voices[0].level,
        Signal::Snare => f.voices[1].level,
        Signal::Hats => f.voices[2].level,
        Signal::BassLine => f.voices[3].level,
        Signal::Melody => f.voices[4].level,
        Signal::KickHit => pulses[0],
        Signal::SnareHit => pulses[1],
        Signal::HatsHit => pulses[2],
        Signal::BassLineHit => pulses[3],
        Signal::MelodyHit => pulses[4],
        Signal::MelodyPitch => f.voices[4].pitch,
        Signal::BassLinePitch => f.voices[3].pitch,
        Signal::Level => f.level,
        Signal::Peak => f.peak,
        Signal::Bass => f.bass,
        Signal::Mid => f.mid,
        Signal::Treble => f.treble,
        Signal::Onset => f.onset,
        Signal::Beat => frame.beat,
        Signal::BeatPhase => frame.beat_phase,
        Signal::Confidence => f.beat_confidence,
        Signal::Windup => frame.windup,
        Signal::Bar => frame.bar,
        Signal::BarPhase => frame.bar_phase,
        Signal::BarConfidence => frame.bar_confidence,
        Signal::KickDue => frame.kick_due,
        Signal::Buildup => frame.buildup,
        Signal::Drop => (-frame.since_drop / DROP_FALL_SECONDS).exp(),
        Signal::Chord => pulses[CHORD_PULSE],
        Signal::KeyConfidence => frame.key_confidence,
        Signal::Silence => frame.silence,
    }
}

/// A key's place on the circle of fifths, `0..1`: keys a fifth apart are neighbours, and a
/// minor key sits with its relative major (A minor with C major: the same notes).
fn key_hue(key: Tonality) -> f32 {
    let major = if key.minor { key.root + 3 } else { key.root };
    (major as u32 * 7 % 12) as f32 / 12.0
}

/// Moves `value` toward `target`, reaching ~63% of the way in `seconds` (0: at once).
fn approach(value: f32, target: f32, seconds: f32, dt: f32) -> f32 {
    if seconds <= 0.0 {
        return target;
    }
    value + (target - value) * (1.0 - (-dt / seconds).exp())
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where `phrase_drift` wants the camera, in degrees, at this point of the music: each phrase
/// has a place of its own within the drift either way, and the camera glides from the last
/// phrase's to this one's over the phrase.
fn drift(spec: &spec::Camera, bars: u64, bar_phase: f32) -> f32 {
    if spec.phrase_drift == 0.0 {
        return 0.0;
    }
    let phrase = bars / BARS_PER_PHRASE;
    let place = |phrase: u64| (unit(phrase) * 2.0 - 1.0) * spec.phrase_drift;
    let into = ((bars % BARS_PER_PHRASE) as f32 + bar_phase) / BARS_PER_PHRASE as f32;
    let from = place(phrase.wrapping_sub(1));
    from + (place(phrase) - from) * smoothstep(0.0, 1.0, into)
}

/// A number in 0..1 for each integer, the same on every run.
fn unit(n: u64) -> f32 {
    let mixed = (n.wrapping_add(1)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (mixed >> 40) as f32 / (1u64 << 24) as f32
}

/// What `[camera.follow]` asks of the camera this frame: the values of the params it names.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Followed {
    /// Degrees added to the orbit's angle.
    orbit: f32,
    /// Multiplies the distance.
    distance: f32,
    /// Added to the height, to the field of view (degrees), to the point looked at.
    height: f32,
    fov: f32,
    look: Vec3,
}

impl Default for Followed {
    fn default() -> Self {
        Self {
            orbit: 0.0,
            distance: 1.0,
            height: 0.0,
            fov: 0.0,
            look: Vec3::ZERO,
        }
    }
}

impl Followed {
    /// From a visualization's params as the shaders get them this frame.
    fn read(spec: &Spec, params: &[f32; MAX_PARAMS]) -> Self {
        let follow = &spec.camera.follow;
        // (Params sit in the uniform in the map's order: a name's place is its index.)
        let value = |name: &Option<String>, unset: f32| {
            name.as_ref()
                .and_then(|name| spec.params.keys().position(|key| key == name))
                .and_then(|at| params.get(at).copied())
                .filter(|value| value.is_finite())
                .unwrap_or(unset)
        };
        Self {
            orbit: value(&follow.orbit, 0.0),
            distance: value(&follow.distance, 1.0),
            height: value(&follow.height, 0.0),
            fov: value(&follow.fov, 0.0),
            look: Vec3::new(
                value(&follow.look_x, 0.0),
                value(&follow.look_y, 0.0),
                value(&follow.look_z, 0.0),
            ),
        }
    }
}

/// The field of view stays within these, in degrees, whatever a followed param asks.
const FOV_RANGE: (f32, f32) = (5.0, 150.0);

/// The orbit camera `seconds` into the visualization: turning slowly, pushed in on beats and
/// bars, `drift` degrees off its orbit, moved by the params it follows.
fn camera(
    spec: &spec::Camera,
    seconds: f64,
    drift: f32,
    followed: Followed,
    frame: &mut FrameData,
) {
    let tau = std::f64::consts::TAU;
    let swing =
        spec.sway.to_radians() as f64 * (seconds * tau / spec.sway_period.max(1.0) as f64).sin();
    // Turns taken in f64 and wrapped: the angle stays exact however long it has turned.
    let angle = ((seconds * spec.spin as f64 / 60.0).fract() * tau + swing) as f32
        + (drift + followed.orbit).to_radians();
    let push = spec.beat_push * frame.beat + spec.bar_push * frame.bar;
    let aspect = frame.resolution[0] / frame.resolution[1].max(1.0);
    let distance = spec.distance
        * (1.0 - push)
        * followed.distance
        * stand_back(spec.upright_distance, aspect);
    let target = Vec3::from_array(spec.look_at) + followed.look;
    let height = spec.height + followed.height;
    let eye = target + Vec3::new(angle.sin(), height, angle.cos()) * distance;
    let forward = (target - eye).normalize_or(Vec3::NEG_Z);
    let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = right.cross(forward);
    let view = look_at(eye, forward, right, up);
    let fov = (spec.fov + followed.fov).clamp(FOV_RANGE.0, FOV_RANGE.1);
    let projection = perspective(upright(fov.to_radians(), aspect), aspect, NEAR, FAR);
    let view_proj = projection * view;
    frame.view_proj = view_proj.to_cols_array_2d();
    frame.inverse_view_proj = view_proj.inverse().to_cols_array_2d();
    frame.camera_position = eye.extend(1.0).to_array();
    frame.camera_right = right.extend(0.0).to_array();
    frame.camera_up = up.extend(0.0).to_array();
}

/// The vertical field of view for a picture of this shape. `fov` is the vertical one on a
/// picture at least as wide as high; on a taller one it becomes the horizontal one (as on a
/// square), so a scene framed for a wide screen is seen whole on an upright one, smaller,
/// instead of losing its sides.
fn upright(fov: f32, aspect: f32) -> f32 {
    if aspect >= 1.0 {
        return fov;
    }
    2.0 * ((fov / 2.0).tan() / aspect.max(0.1)).atan()
}

/// The picture's shape at which `upright_distance` is reached in full: 9:16.
const UPRIGHT_ASPECT: f32 = 9.0 / 16.0;

/// How many times further the camera stands on a picture of this shape: 1 on a square or a
/// wider one, `upright_distance` at 9:16 and on anything narrower.
fn stand_back(upright_distance: f32, aspect: f32) -> f32 {
    let upright = ((1.0 - aspect) / (1.0 - UPRIGHT_ASPECT)).clamp(0.0, 1.0);
    1.0 + (upright_distance - 1.0) * upright
}

/// Clip planes of the visualization camera.
const NEAR: f32 = 0.05;
const FAR: f32 = 500.0;

/// World to view (right-handed, looking down -Z), from the camera's basis.
fn look_at(eye: Vec3, forward: Vec3, right: Vec3, up: Vec3) -> Mat4 {
    Mat4::from_cols(
        Vec4::new(right.x, up.x, -forward.x, 0.0),
        Vec4::new(right.y, up.y, -forward.y, 0.0),
        Vec4::new(right.z, up.z, -forward.z, 0.0),
        Vec4::new(-right.dot(eye), -up.dot(eye), forward.dot(eye), 1.0),
    )
}

/// Right-handed perspective with depth in 0..1 (wgpu's convention).
fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov_y / 2.0).tan();
    let range = far / (near - far);
    Mat4::from_cols(
        Vec4::new(f / aspect, 0.0, 0.0, 0.0),
        Vec4::new(0.0, f, 0.0, 0.0),
        Vec4::new(0.0, 0.0, range, -1.0),
        Vec4::new(0.0, 0.0, range * near, 0.0),
    )
}

#[derive(Component)]
struct Label;

fn spawn_label(mut commands: Commands) {
    commands.spawn((
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(18.0),
            ..default()
        },
        TextColor(Color::srgb(0.85, 0.8, 0.7)),
        Node {
            position_type: PositionType::Absolute,
            bottom: px(16),
            left: px(16),
            max_width: percent(90),
            ..default()
        },
        Label,
    ));
}

/// The visualization's name after a switch, and errors for as long as they last.
fn update_label(
    library: Res<Library>,
    errors: Res<GpuErrors>,
    names: Res<ShowNames>,
    mut label: Single<(&mut Text, &mut TextColor, &mut TextFont), With<Label>>,
) {
    let gpu = errors.0.lock().ok().and_then(|e| e.clone());
    let (text, color, font) = &mut *label;
    // Each is written only when it changes: a write makes Bevy lay the text out again.
    let (wanted, wanted_font, wanted_color);
    if let Some(error) = library.error.as_ref().or(gpu.as_ref()) {
        // Monospace: errors point at columns.
        wanted = error.clone();
        wanted_font = FontSource::default();
        wanted_color = Color::srgb(1.0, 0.45, 0.4);
    } else if names.0
        && library.since_switch < NAME_SECONDS
        && let Some(loaded) = &library.loaded
    {
        let fade = 1.0 - (library.since_switch / NAME_SECONDS).powi(4);
        let spec = &loaded.spec;
        let mut lines = vec![spec.name.clone()];
        match (spec.description.is_empty(), spec.author.is_empty()) {
            (true, true) => {}
            (false, true) => lines.push(spec.description.clone()),
            (true, false) => lines.push(format!("by {}", spec.author)),
            (false, false) => lines.push(format!("{}, by {}", spec.description, spec.author)),
        }
        if !spec.credit.is_empty() {
            lines.push(spec.credit.clone());
        }
        wanted = lines.join("\n");
        // A system font: names may have accents the built-in font lacks.
        wanted_font = FontSource::Generic(GenericFontFamily::SansSerif);
        wanted_color = Color::srgba(0.85, 0.8, 0.7, fade);
    } else {
        if !text.0.is_empty() {
            text.0.clear();
        }
        return;
    }
    if text.0 != wanted {
        text.0 = wanted;
    }
    if font.font != wanted_font {
        font.font = wanted_font;
    }
    if color.0 != wanted_color {
        color.0 = wanted_color;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_of_names_is_the_sequence() {
        let shipped = || discover(&[Path::new(env!("CARGO_MANIFEST_DIR")).join("visualizations")]);
        let folders = |entries: &[PathBuf]| -> Vec<String> {
            entries
                .iter()
                .map(|dir| dir.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        let all = shipped();
        // No name, one name: every visualization, starting at the first or the named one.
        assert_eq!(chosen(shipped(), None), (all.clone(), 0));
        let (entries, current) = chosen(shipped(), Some("Lapis"));
        assert_eq!(entries, all);
        assert_eq!(folders(&entries)[current], "lapis");
        // Several: those, in the order given (not the folders'), by folder or by name.
        let (entries, current) = chosen(shipped(), Some("tigris, Apsû,nowhere,lapis"));
        assert_eq!(folders(&entries), ["tigris", "apsu", "lapis"]);
        assert_eq!(current, 0);
        // Nothing found: all of them rather than none.
        assert_eq!(chosen(shipped(), Some("nowhere,neither")), (all, 0));
    }

    #[test]
    fn frame_data_matches_the_prelude_layout() {
        // 32 scalars, 2 matrices, 3 vectors.
        assert_eq!(std::mem::size_of::<FrameData>(), 32 * 4 + 2 * 64 + 3 * 16);
        assert_eq!(
            std::mem::size_of::<AudioData>(),
            (3 * BAND_COUNT + WAVEFORM_LEN) * 4 + GPU_VOICES * 36 + 12 * 4 + 16 + 16
        );
    }

    #[test]
    fn the_camera_follows_the_params_it_names() {
        let spec = Spec::parse(
            r#"
            name = "Followed"
            [camera]
            distance = 4.0
            spin = 0.0
            [camera.follow]
            distance = "zoom"
            look_y = "lift"
            [params.lift]
            value = 0.5
            [params.zoom]
            value = 2.0
            [[pass]]
            kind = "fullscreen"
            shader = "a.wgsl"
            "#,
        )
        .unwrap();
        // As the shaders get them: in the names' order (lift, zoom).
        let mut params = [0.0; MAX_PARAMS];
        params[..2].copy_from_slice(&[0.5, 2.0]);
        let followed = Followed::read(&spec, &params);
        assert_eq!(
            followed,
            Followed {
                distance: 2.0,
                look: Vec3::new(0.0, 0.5, 0.0),
                ..default()
            }
        );
        let eye = |followed: Followed| {
            let mut frame = FrameData {
                resolution: [1600.0, 900.0],
                ..default()
            };
            camera(&spec.camera, 3.0, 0.0, followed, &mut frame);
            Vec3::from_slice(&frame.camera_position[..3])
        };
        let (plain, moved) = (eye(Followed::default()), eye(followed));
        // Twice as far from a point half a unit higher.
        let target = Vec3::new(0.0, 0.5, 0.0);
        assert!(((moved - target).length() - 2.0 * plain.length()).abs() < 1e-4);
        // A wide picture keeps its field of view; an upright one sees as wide as a square.
        assert_eq!(upright(1.0, 16.0 / 9.0), 1.0);
        let tall = upright(1.0, 0.5);
        assert!(((tall / 2.0).tan() * 0.5 - 0.5f32.tan()).abs() < 1e-5);
        // A value that is not a number leaves the camera where it was.
        params[1] = f32::NAN;
        assert_eq!(Followed::read(&spec, &params).distance, 1.0);
    }

    #[test]
    fn sensitivity_lifts_or_calms_but_keeps_the_range() {
        assert_eq!(sensitize(0.3, 1.0), 0.3);
        assert!(sensitize(0.3, 2.0) > 0.3 && sensitize(0.3, 0.5) < 0.3);
        for s in [0.33, 1.0, 4.0] {
            assert_eq!(sensitize(0.0, s), 0.0);
            assert_eq!(sensitize(1.0, s), 1.0);
        }
    }

    #[test]
    fn the_camera_sees_the_origin() {
        let eye = Vec3::new(0.0, 2.0, 6.0);
        let forward = (-eye).normalize();
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward);
        let view_proj = perspective(1.0, 1.5, NEAR, FAR) * look_at(eye, forward, right, up);
        let clip = view_proj * Vec4::new(0.0, 0.0, 0.0, 1.0);
        let ndc = clip.truncate() / clip.w;
        assert!(ndc.x.abs() < 1e-5 && ndc.y.abs() < 1e-5, "{ndc}");
        assert!((0.0..1.0).contains(&ndc.z), "{ndc}");
        // Up in the world is up on screen.
        let above = view_proj * Vec4::new(0.0, 1.0, 0.0, 1.0);
        assert!(above.y / above.w > 0.0);
    }

    #[test]
    fn the_camera_stands_back_only_on_an_upright_picture() {
        assert_eq!(stand_back(1.5, 16.0 / 9.0), 1.0);
        assert_eq!(stand_back(1.5, 1.0), 1.0);
        assert!((stand_back(1.5, 9.0 / 16.0) - 1.5).abs() < 1e-6);
        assert!((stand_back(1.5, 0.4) - 1.5).abs() < 1e-6);
        // Halfway between a square and 9:16, half of it.
        assert!((stand_back(1.5, (1.0 + 9.0 / 16.0) / 2.0) - 1.25).abs() < 1e-6);
        assert_eq!(stand_back(1.0, 0.5), 1.0);
    }

    #[test]
    fn approach_is_smooth_and_bounded() {
        assert_eq!(approach(0.0, 1.0, 0.0, 0.016), 1.0);
        let v = approach(0.0, 1.0, 0.1, 0.1);
        assert!((v - 0.632).abs() < 0.01);
        assert!(approach(0.5, 1.0, 1.0, 1000.0) <= 1.0);
    }

    /// A loaded visualization with these params (no shader needed to shape them).
    fn loaded_with(params: &str) -> Arc<Loaded> {
        let text = format!(
            "name = \"Test\"\n{params}\n[[pass]]\nkind = \"fullscreen\"\nshader = \"a.wgsl\"\n"
        );
        Arc::new(Loaded {
            version: 1,
            dir: PathBuf::new(),
            spec: Spec::parse(&text).unwrap(),
            passes: Vec::new(),
        })
    }

    /// Shapes `frames` frames of 1/144 s and returns the last frame's uniforms.
    fn shape_for(loaded: &Arc<Loaded>, run: &mut Run, frames: usize) -> Slot {
        let features = AudioFeatures::default();
        let base = FrameData {
            resolution: [1600.0, 900.0],
            ..default()
        };
        let step = 1.0 / 144.0;
        let mut slot = None;
        for _ in 0..frames {
            slot = Some(shape(
                loaded.clone(),
                run,
                &features,
                &[0.0; PULSE_COUNT],
                &base,
                step,
                false,
            ));
        }
        slot.unwrap()
    }

    #[test]
    fn a_sum_still_advances_after_hours() {
        // A slow journey that has already gone far: in f32, 200 000 + 0.1 / 144 is 200 000.
        let loaded = loaded_with("[params.travel]\nvalue = 0.1\nintegrate = true");
        let mut run = Run {
            sums: vec![200_000.0],
            ..default()
        };
        let slot = shape_for(&loaded, &mut run, 144);
        assert!((run.sums[0] - 200_000.1).abs() < 1e-6, "{}", run.sums[0]);
        assert!(slot.params[0] > 200_000.05, "{}", slot.params[0]);
        // And the time, four hours in, still moves by a frame.
        let mut run = Run::begun(&loaded.spec, 14_400.0);
        assert!((run.sums[0] - 1_440.0).abs() < 1e-3);
        shape_for(&loaded, &mut run, 1);
        assert!((run.clock - 14_400.0 - 1.0 / 144.0).abs() < 1e-9);
    }

    #[test]
    fn a_wrapped_sum_stays_small() {
        let loaded = loaded_with("[params.angle]\nvalue = 5.0\nintegrate = true\nwrap = 2.0");
        let mut run = Run::default();
        let slot = shape_for(&loaded, &mut run, 144 * 10);
        // 50 turned in all: 0 left after whole periods of 2.
        assert!((0.0..2.0).contains(&slot.params[0]));
        let off = slot.params[0].min(2.0 - slot.params[0]);
        assert!(off < 1e-3, "{}", slot.params[0]);
    }

    #[test]
    fn time_is_the_visualizations_own() {
        let loaded = loaded_with("");
        let mut run = Run::default();
        let slot = shape_for(&loaded, &mut run, 144);
        assert!((slot.frame.time - 1.0).abs() < 1e-4, "{}", slot.frame.time);
        // Held (a recording's warm-up): nothing moves.
        let before = run.clock;
        shape(
            loaded.clone(),
            &mut run,
            &AudioFeatures::default(),
            &[0.0; PULSE_COUNT],
            &FrameData::default(),
            0.0,
            true,
        );
        assert_eq!(run.clock, before);
    }

    #[test]
    fn a_clock_never_skips_or_doubles_a_tick() {
        let loaded = loaded_with("[clocks.row]\nrate = 30.0");
        let features = AudioFeatures::default();
        let mut run = Run::default();
        let shape_one = |run: &mut Run, step: f64, held: bool| {
            shape(
                loaded.clone(),
                run,
                &features,
                &[0.0; PULSE_COUNT],
                &FrameData::default(),
                step,
                held,
            )
            .clocks[0]
        };
        // The first frame begins tick 0.
        let first = shape_one(&mut run, 0.0, false);
        assert_eq!((first.tick, first.started), (0, 1));
        // Frames of every length, a long hitch among them: each tick begins exactly once.
        let mut begun = first.started as u64;
        let mut seconds = 0.0;
        for i in 0..5_000 {
            let step = match i % 7 {
                0 => 0.001,
                3 => 0.05,
                _ => 0.0123,
            } + if i == 2_500 { 0.9 } else { 0.0 };
            seconds += step;
            let clock = shape_one(&mut run, step, false);
            begun += clock.started as u64;
            assert_eq!(clock.tick as f64, (seconds * 30.0).floor(), "frame {i}");
            assert_eq!(begun, clock.tick as u64 + 1, "frame {i}");
            assert!((0.0..1.0).contains(&clock.fract));
        }
        // Four hours in, a frame at 144 fps still moves the clock.
        let mut late = Run::begun(&loaded.spec, 14_400.0);
        let a = shape_one(&mut late, 1.0 / 144.0, false);
        let b = shape_one(&mut late, 1.0 / 144.0, false);
        assert_eq!(a.tick, 432_000);
        assert!(b.fract > a.fract && b.started == 0, "{a:?} then {b:?}");
    }

    #[test]
    fn a_recording_begins_each_tick_once() {
        // The recorder holds the picture, then shows the frame shaped under the hold.
        let loaded = loaded_with("[clocks.row]\nrate = 30.0");
        let features = AudioFeatures::default();
        let mut run = Run::default();
        let shape_one = |run: &mut Run, step: f64, held: bool| {
            shape(
                loaded.clone(),
                run,
                &features,
                &[0.0; PULSE_COUNT],
                &FrameData::default(),
                step,
                held,
            )
            .clocks[0]
        };
        for _ in 0..10 {
            // Whichever held frame ends up shown, it begins tick 0.
            assert_eq!(shape_one(&mut run, 0.0, true).started, 1);
        }
        let next = shape_one(&mut run, 1.0 / 60.0, false);
        assert_eq!((next.tick, next.started), (0, 0));
        let later = shape_one(&mut run, 1.0 / 60.0, false);
        assert_eq!((later.tick, later.started), (1, 1));
    }

    #[test]
    fn a_folder_reached_twice_is_listed_once() {
        // Tests run from the package root: the same folder, relative and absolute.
        let relative = PathBuf::from("visualizations");
        let absolute = Path::new(env!("CARGO_MANIFEST_DIR")).join("visualizations");
        let once = discover(std::slice::from_ref(&relative));
        assert!(!once.is_empty());
        assert_eq!(discover(&[relative, absolute]), once);
    }

    /// Parses and validates a full shader source with naga, the compiler wgpu uses.
    fn validate(source: &str) -> Result<(), String> {
        let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .map(|_| ())
        .map_err(|e| e.emit_to_string(source))
    }

    /// Every shader file of every shipped visualization, as the GPU gets it, with its place
    /// in the generated source.
    fn shipped_sources() -> Vec<(String, String, shader::Lines)> {
        sources_in(Path::new(env!("CARGO_MANIFEST_DIR")).join("visualizations"))
    }

    /// The same for the visualizations of any folder.
    fn sources_in(dir: PathBuf) -> Vec<(String, String, shader::Lines)> {
        let mut sources = Vec::new();
        for entry in discover(&[dir]) {
            let folder = entry.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(entry.join(SPEC_FILE)).unwrap();
            let spec = Spec::parse(&text).unwrap_or_else(|e| panic!("{folder}: {e}"));
            let common = std::fs::read_to_string(entry.join(shader::COMMON_FILE)).ok();
            let particles = std::fs::read_to_string(entry.join(shader::PARTICLES_FILE)).ok();
            let shared = shader::Shared {
                common: common.as_deref(),
                particles: particles.as_deref(),
            };
            let params: Vec<&str> = spec.params.keys().map(String::as_str).collect();
            let clocks: Vec<&str> = spec.clocks.keys().map(String::as_str).collect();
            for pass in &spec.passes {
                for (file, stage, inputs) in pass_files(pass) {
                    let (full, lines) =
                        source(&entry, file, stage, shared, &params, &clocks, &inputs).unwrap();
                    sources.push((format!("{folder}/{file}"), full, lines));
                }
            }
        }
        sources
    }

    #[test]
    fn the_shipped_shaders_compile() {
        // Without this, a mistake in a shipped shader is only found on screen.
        let sources = shipped_sources();
        assert!(sources.len() > 30, "only {} shaders found", sources.len());
        let failures: Vec<String> = sources
            .iter()
            .filter_map(|(file, full, lines)| {
                validate(full)
                    .err()
                    .map(|message| shader::clean_error(&message, *lines, file))
            })
            .collect();
        assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    }

    #[test]
    fn the_starter_loads_and_compiles() {
        // What `--new` writes must work as it is: it is a creator's first sight of Rigim.
        let dir = std::env::temp_dir().join(format!("rigim-starter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = starter::create(&dir, "nanna").unwrap();
        assert!(
            starter::create(&dir, "nanna").is_err(),
            "never written over"
        );
        let text = std::fs::read_to_string(folder.join(SPEC_FILE)).unwrap();
        assert_eq!(Spec::parse(&text).unwrap().name, "Nanna");
        let sources = sources_in(dir.clone());
        assert_eq!(sources.len(), 1);
        for (file, full, lines) in &sources {
            if let Err(message) = validate(full) {
                panic!("{}", shader::clean_error(&message, *lines, file));
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_last_passes_compile() {
        // The crossfade and the flash guard: the engine's own shader, never seen by the test
        // above.
        if let Err(message) = validate(CROSSFADE_SHADER) {
            panic!("crossfade.wgsl: {message}");
        }
    }

    /// The exponents of every `pow(base, exponent)` call in `source`.
    fn pow_exponents(source: &str) -> Vec<&str> {
        let mut exponents = Vec::new();
        for (at, _) in source.match_indices("pow(") {
            let before = source[..at].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            // The last top-level argument, up to the call's closing parenthesis.
            let (mut depth, mut last) = (0, at + 4);
            for (i, c) in source[at + 3..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    ',' if depth == 1 => last = at + 3 + i + 1,
                    _ => {}
                }
                if depth == 0 {
                    exponents.push(source[last..at + 3 + i].trim());
                    break;
                }
            }
        }
        exponents
    }

    #[test]
    fn shipped_shaders_square_with_sq() {
        // `pow(x, 2.0)` is NaN for a negative `x` on drivers that don't fold it into `x * x`:
        // the prelude has `sq(x)`.
        assert_eq!(
            pow_exponents("a + pow(f(x, y), 2.0) * pow(b, n)"),
            ["2.0", "n"]
        );
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("visualizations");
        let mut found = Vec::new();
        for entry in discover(&[dir]) {
            for file in std::fs::read_dir(&entry).unwrap().flatten() {
                let path = file.path();
                if path.extension().is_none_or(|e| e != "wgsl") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for (n, line) in text.lines().enumerate() {
                    if pow_exponents(line).iter().any(|e| ["2.0", "2"].contains(e)) {
                        found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                    }
                }
            }
        }
        assert!(found.is_empty(), "use sq(x):\n{}", found.join("\n"));
    }

    #[test]
    fn every_param_declared_is_read() {
        // A param nobody reads is still shaped every frame, and misleads whoever copies the
        // folder.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("visualizations");
        let mut unread = Vec::new();
        for entry in discover(&[dir]) {
            let text = std::fs::read_to_string(entry.join(SPEC_FILE)).unwrap();
            let spec = Spec::parse(&text).unwrap();
            let mut code = String::new();
            for file in std::fs::read_dir(&entry).unwrap().flatten() {
                if file.path().extension().is_some_and(|e| e == "wgsl") {
                    code.push_str(&std::fs::read_to_string(file.path()).unwrap());
                }
            }
            for name in spec.params.keys() {
                let read = code
                    .match_indices(&format!("params.{name}"))
                    .any(|(at, m)| {
                        let after = code[at + m.len()..].chars().next();
                        !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
                    });
                if !read {
                    unread.push(format!("{}: {name}", entry.display()));
                }
            }
        }
        assert!(
            unread.is_empty(),
            "declared, never read:\n{}",
            unread.join("\n")
        );
    }

    #[test]
    fn a_broken_shader_is_caught() {
        let (full, _) = shader::build(
            Stage::Fullscreen,
            "a.wgsl",
            "fn image(uv: vec2<f32>) -> vec4<f32> { return vec4<f32>(oops); }",
            shader::Shared::default(),
            &[],
            &[],
            &[],
        );
        assert!(validate(&full).unwrap_err().contains("oops"));
        let (full, _) = shader::build(
            Stage::Fullscreen,
            "a.wgsl",
            "fn image(uv: vec2<f32>) -> vec4<f32> { return vec4<f32>(uv, 0.0, 1.0); }",
            shader::Shared::default(),
            &[],
            &[],
            &[],
        );
        assert_eq!(validate(&full), Ok(()));
    }

    #[test]
    fn a_box_shader_compiles_with_and_without_its_own_shade() {
        let solid = "fn solid(p: Particle, i: u32) -> Solid { \
            return Solid(p.position.xyz, vec3<f32>(0.5), turn_about(vec3<f32>(0.0, 1.0, 0.0), \
            frame.time), p.color); }";
        let shade = "fn shade(f: SolidFragment) -> vec4<f32> { \
            return vec4<f32>(f.color.rgb * f.uv.x * f.normal.y * f.local.z + f.position, 1.0); }";
        for user in [solid.to_string(), format!("{solid}\n{shade}")] {
            let (full, _) = shader::build(
                Stage::DrawBox,
                "box.wgsl",
                &user,
                shader::Shared::default(),
                &[],
                &[],
                &[],
            );
            assert_eq!(validate(&full), Ok(()));
        }
    }

    #[test]
    fn the_shipped_visualizations_load() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("visualizations");
        let entries = discover(&[dir]);
        assert!(!entries.is_empty());
        for entry in entries {
            let text = std::fs::read_to_string(entry.join(SPEC_FILE)).unwrap();
            let spec = Spec::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", entry.display()));
            for file in spec.shader_files() {
                assert!(
                    entry.join(file).is_file(),
                    "{}: missing {file}",
                    entry.display()
                );
            }
        }
    }
}

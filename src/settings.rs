//! Settings that persist: what the keys change while Rigim runs (the visualization, the
//! sensitivity, the quality, the drawing size, full screen, the flash guard, the input, the
//! latency of each sound device) and where the window is are written to `settings.toml` in the user's config folder and
//! found again at the next start. Options on the command line win over it. A bench, a
//! screenshot and a recording neither read nor write it: they must not depend on yesterday.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bevy::ecs::system::NonSendMarker;
use bevy::input::keyboard::Key;
use bevy::prelude::*;
use bevy::window::{Monitor, MonitorSelection, PrimaryWindow, WindowMode, WindowPosition};
use bevy::winit::WINIT_WINDOWS;
use serde::{Deserialize, Serialize};

use crate::audio::{self, InputChoice, Latency};
use crate::config::Options;
use crate::help::Notice;
use crate::viz::{self, ScaleMode, Sensitivity, Tier, VizFrame};

const FILE: &str = "settings.toml";
/// Written this long after the last change: a key held down writes once.
const SAVE_AFTER_SECONDS: f32 = 1.0;
/// `[` and `]` move the latency by this much, within `--latency`'s range.
const LATENCY_STEP_MS: f32 = 10.0;
const MAX_LATENCY_MS: f32 = 1000.0;
/// The first start's note shows once the window is up.
const WELCOME_AFTER_SECONDS: f32 = 1.5;
/// A window is within reach when this much of its top edge, in real pixels, is on a screen.
const REACHABLE_PIXELS: i32 = 64;

/// Where the window is, in real pixels: its top left corner (frame included) and what it
/// draws in.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Place {
    /// Whether enough of the top edge (the title bar, to drag it by) is on one of the
    /// screens, each given by its corner and its size. A screen unplugged since, or a
    /// minimized window (Windows parks it far off every screen), fails this.
    fn within_reach(&self, screens: impl IntoIterator<Item = (IVec2, UVec2)>) -> bool {
        let right = self
            .x
            .saturating_add(self.width.min(i32::MAX as u32) as i32);
        self.width > 0
            && self.height > 0
            && screens.into_iter().any(|(corner, size)| {
                let end = corner.saturating_add(size.min(UVec2::MAX / 2).as_ivec2());
                let shown = right.min(end.x).saturating_sub(self.x.max(corner.x));
                shown >= REACHABLE_PIXELS.min(self.width as i32)
                    && self.y >= corner.y
                    && self.y <= end.y - REACHABLE_PIXELS
            })
    }
}

fn screens(monitors: &Query<&Monitor>) -> impl Iterator<Item = (IVec2, UVec2)> {
    monitors.iter().map(|monitor| {
        (
            monitor.physical_position,
            UVec2::new(monitor.physical_width, monitor.physical_height),
        )
    })
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// The last visualization shown (its folder).
    pub visualization: String,
    pub sensitivity: f32,
    /// `low`, `high` or `ultra`.
    pub tier: String,
    /// `auto`, or a share of the window's size.
    pub scale: String,
    pub fullscreen: bool,
    pub flash_guard: bool,
    /// `system` (what the computer plays) or `microphone`.
    pub input: String,
    /// Milliseconds the visuals are held back, by sound device (a Bluetooth headset needs
    /// its own).
    pub latency_ms: BTreeMap<String, f32>,
    /// Where the window was, when not full screen (none before it was ever placed).
    pub window: Option<Place>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            visualization: String::new(),
            sensitivity: 1.0,
            tier: Tier::default().name().into(),
            scale: "auto".into(),
            fullscreen: false,
            flash_guard: false,
            input: "system".into(),
            latency_ms: BTreeMap::new(),
            window: None,
        }
    }
}

impl Settings {
    /// Fills in what the command line left unsaid.
    pub fn fill(&self, options: &mut Options) {
        if options.viz.is_none() && !self.visualization.is_empty() {
            options.viz = Some(self.visualization.clone());
        }
        if options.tier.is_none() {
            options.tier = Tier::parse(&self.tier);
        }
        if options.scale.is_none() {
            options.scale = parse_scale(&self.scale);
        }
        options.fullscreen |= self.fullscreen;
        options.flash_guard.get_or_insert(self.flash_guard);
        options.sensitivity = self
            .sensitivity
            .clamp(viz::MIN_SENSITIVITY, viz::MAX_SENSITIVITY);
        options.microphone = self.input == "microphone";
        options.place = self.window;
    }
}

fn parse_scale(text: &str) -> Option<ScaleMode> {
    if text == "auto" {
        return Some(ScaleMode::Auto);
    }
    text.parse()
        .ok()
        .filter(|share| (viz::MIN_SCALE..=viz::MAX_SCALE).contains(share))
        .map(ScaleMode::Fixed)
}

fn scale_name(mode: ScaleMode) -> String {
    match mode {
        ScaleMode::Auto => "auto".into(),
        ScaleMode::Fixed(share) => format!("{share}"),
    }
}

/// The user's config folder for Rigim, by the system's convention.
fn folder() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        var("APPDATA").map(|dir| dir.join("Rigim"))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|home| home.join("Library/Application Support/Rigim"))
    } else {
        var("XDG_CONFIG_HOME")
            .or_else(|| var("HOME").map(|home| home.join(".config")))
            .map(|dir| dir.join("rigim"))
    }
}

/// Where the settings are kept: the given file (`--settings`), else the config folder's.
pub fn path(given: Option<&Path>) -> Option<PathBuf> {
    given
        .map(Path::to_path_buf)
        .or_else(|| folder().map(|dir| dir.join(FILE)))
}

/// The settings in `path`, and whether this is a first start (no file yet). A file that
/// cannot be read is said and left alone: defaults are used, and saved over it only when
/// something changes.
pub fn load(path: &Path) -> (Settings, bool) {
    match std::fs::read_to_string(path) {
        Ok(text) => match toml::from_str(&text) {
            Ok(settings) => (settings, false),
            Err(e) => {
                eprintln!("rigim: {}: {e} (using the defaults)", path.display());
                (Settings::default(), false)
            }
        },
        Err(_) => (Settings::default(), true),
    }
}

fn save(path: &Path, settings: &Settings) -> Result<(), String> {
    let text = toml::to_string_pretty(settings).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Written beside, then moved over: a crash mid-write leaves the old file whole.
    let beside = path.with_extension("toml.new");
    std::fs::write(&beside, text).map_err(|e| format!("{}: {e}", beside.display()))?;
    std::fs::rename(&beside, path).map_err(|e| format!("{}: {e}", path.display()))
}

pub struct SettingsPlugin {
    pub path: PathBuf,
    pub settings: Settings,
    pub first_start: bool,
    /// `--latency` was given: it holds whatever the device, until `[` or `]` change it.
    pub latency_given: bool,
}

#[derive(Resource)]
struct Stored {
    path: PathBuf,
    settings: Settings,
    /// Seconds since a change not yet written.
    unsaved: Option<f32>,
    /// The device whose latency is applied, and whether one from the file may replace the
    /// current one.
    device: String,
    follow_device: bool,
    welcome: bool,
}

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Stored {
            path: self.path.clone(),
            settings: self.settings.clone(),
            unsaved: None,
            device: String::new(),
            follow_device: !self.latency_given,
            welcome: self.first_start,
        })
        .add_systems(
            Update,
            (
                latency_keys,
                follow_device,
                keep_within_reach,
                track,
                write,
                welcome,
            )
                .chain(),
        )
        .add_systems(Last, write_on_exit);
    }
}

/// `[` and `]`: hold the visuals back less or more, for the device that sounds now.
fn latency_keys(
    keys: Res<ButtonInput<Key>>,
    mut stored: ResMut<Stored>,
    latency: Option<ResMut<Latency>>,
    mut notice: ResMut<Notice>,
) {
    let step = if crate::help::letter_pressed(&keys, ']') {
        LATENCY_STEP_MS
    } else if crate::help::letter_pressed(&keys, '[') {
        -LATENCY_STEP_MS
    } else {
        return;
    };
    let Some(mut latency) = latency else {
        return;
    };
    let ms = (latency.0.as_secs_f32() * 1000.0 + step)
        .round()
        .clamp(0.0, MAX_LATENCY_MS);
    latency.0 = Duration::from_secs_f32(ms / 1000.0);
    let device = audio::device_name();
    notice.show(if device.is_empty() {
        format!("Visuals held back {ms:.0} ms")
    } else {
        format!("Visuals held back {ms:.0} ms on {device}")
    });
    if !device.is_empty() {
        stored.settings.latency_ms.insert(device, ms);
        stored.unsaved.get_or_insert(0.0);
    }
}

/// When the sound goes to another device (headphones plugged in), its own latency applies.
fn follow_device(mut stored: ResMut<Stored>, latency: Option<ResMut<Latency>>) {
    let device = audio::device_name();
    if device == stored.device {
        return;
    }
    stored.device = device;
    let (true, Some(mut latency)) = (stored.follow_device, latency) else {
        return;
    };
    let ms = stored.settings.latency_ms.get(&stored.device).copied();
    latency.0 = Duration::from_secs_f32(ms.unwrap_or(0.0).clamp(0.0, MAX_LATENCY_MS) / 1000.0);
}

/// Last time's place may be on a screen that is gone: the window comes back to the main one.
/// Once, as soon as the screens and the window are known. Bevy only learns where the system
/// put a window when it moves, so a window never moved is asked for its place here, or
/// neither it nor its size would be kept. (Winit windows live on the main thread, hence the
/// marker.)
fn keep_within_reach(
    _main_thread: NonSendMarker,
    mut checked: Local<bool>,
    monitors: Query<&Monitor>,
    window: Single<(Entity, &mut Window), With<PrimaryWindow>>,
) {
    if *checked || monitors.is_empty() {
        return;
    }
    let (entity, mut window) = window.into_inner();
    let Some(opened) = WINIT_WINDOWS.with_borrow(|winit| {
        winit
            .get_window(entity)
            .map(|opened| opened.outer_position().ok())
    }) else {
        return;
    };
    *checked = true;
    if let (WindowMode::Windowed, Some(corner)) = (window.mode, opened)
        && window.position == WindowPosition::Automatic
    {
        // (Where it already is: nothing moves.)
        window.position = WindowPosition::At(IVec2::new(corner.x, corner.y));
    }
    if let Some(place) = place_of(&window)
        && !place.within_reach(screens(&monitors))
    {
        window.position = WindowPosition::Centered(MonitorSelection::Primary);
    }
}

/// Where a window that is not full screen stands, once the system has said so.
fn place_of(window: &Window) -> Option<Place> {
    match (window.mode, window.position) {
        (WindowMode::Windowed, WindowPosition::At(corner)) => Some(Place {
            x: corner.x,
            y: corner.y,
            width: window.physical_width(),
            height: window.physical_height(),
        }),
        _ => None,
    }
}

/// Notes what the keys changed, and where the window was moved.
fn track(
    time: Res<Time<Real>>,
    mut stored: ResMut<Stored>,
    frame: Res<VizFrame>,
    sensitivity: Res<Sensitivity>,
    shown: Res<viz::Shown>,
    input: Option<Res<InputChoice>>,
    (window, monitors): (Single<&Window, With<PrimaryWindow>>, Query<&Monitor>),
) {
    let mut now = stored.settings.clone();
    if !shown.folder.is_empty() {
        now.visualization = shown.folder.clone();
    }
    now.sensitivity = sensitivity.0;
    now.tier = frame.tier.name().into();
    now.scale = scale_name(shown.scale);
    now.fullscreen = !matches!(window.mode, WindowMode::Windowed);
    now.flash_guard = frame.guard;
    if let Some(place) = place_of(&window).filter(|p| p.within_reach(screens(&monitors))) {
        now.window = Some(place);
    }
    // (A device asked by name is the command line's business: the file keeps its choice.)
    if let Some(name) = input.as_deref().and_then(InputChoice::name) {
        now.input = name.into();
    }
    if now != stored.settings {
        stored.settings = now;
        stored.unsaved = Some(0.0);
    } else if let Some(unsaved) = &mut stored.unsaved {
        *unsaved += time.delta_secs();
    }
}

/// Writes the file a moment after the last change, off the frame (a slow disk must not show).
fn write(mut stored: ResMut<Stored>) {
    if stored.unsaved.is_some_and(|s| s >= SAVE_AFTER_SECONDS) {
        stored.unsaved = None;
        let (path, settings) = (stored.path.clone(), stored.settings.clone());
        std::thread::spawn(move || report(save(&path, &settings)));
    }
}

/// A change made just before quitting is written before the process ends.
fn write_on_exit(mut exits: MessageReader<AppExit>, mut stored: ResMut<Stored>) {
    if exits.read().next().is_some() && stored.unsaved.take().is_some() {
        report(save(&stored.path, &stored.settings));
    }
}

fn report(result: Result<(), String>) {
    if let Err(e) = result {
        warn!("settings not saved: {e}");
    }
}

/// The first start says the two things worth knowing.
fn welcome(time: Res<Time<Real>>, mut stored: ResMut<Stored>, mut notice: ResMut<Notice>) {
    if stored.welcome && time.elapsed_secs() >= WELCOME_AFTER_SECONDS {
        stored.welcome = false;
        notice.show("H shows the keys. G dims fast flashes");
        // The file exists from now on: this note shows once.
        stored.unsaved.get_or_insert(SAVE_AFTER_SECONDS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_the_file() {
        let mut settings = Settings {
            visualization: "lapis".into(),
            sensitivity: 1.5625,
            tier: "ultra".into(),
            scale: "0.7".into(),
            fullscreen: true,
            flash_guard: true,
            input: "microphone".into(),
            window: Some(Place {
                x: -1900,
                y: 40,
                width: 1600,
                height: 900,
            }),
            ..default()
        };
        settings
            .latency_ms
            .insert("Headphones (Some Brand)".into(), 180.0);
        let dir = std::env::temp_dir().join(format!("rigim-settings-{}", std::process::id()));
        let file = dir.join("deeper").join(FILE);
        save(&file, &settings).unwrap();
        assert_eq!(load(&file), (settings, false));
        std::fs::remove_dir_all(&dir).unwrap();
        // No file: a first start, with the defaults.
        assert_eq!(load(&file), (Settings::default(), true));
    }

    #[test]
    fn a_partial_or_older_file_is_read() {
        let settings: Settings = toml::from_str("sensitivity = 2.0\n").unwrap();
        assert_eq!(settings.sensitivity, 2.0);
        assert!(!settings.flash_guard);
        assert_eq!(settings.tier, "high");
        assert_eq!(settings.window, None);
    }

    #[test]
    fn a_window_off_every_screen_is_not_within_reach() {
        let main = (IVec2::ZERO, UVec2::new(1920, 1080));
        let left = (IVec2::new(-2560, 0), UVec2::new(2560, 1440));
        let place = |x, y| Place {
            x,
            y,
            width: 1280,
            height: 720,
        };
        assert!(place(100, 100).within_reach([main]));
        // On the second screen: fine while it is there, lost once it is unplugged.
        assert!(place(-2000, 300).within_reach([main, left]));
        assert!(!place(-2000, 300).within_reach([main]));
        // A corner still showing is enough to drag it back; a few pixels are not.
        assert!(place(1800, 500).within_reach([main]));
        assert!(!place(1900, 500).within_reach([main]));
        // The title bar above or below the screen cannot be caught.
        assert!(!place(100, -50).within_reach([main]));
        assert!(!place(100, 1070).within_reach([main]));
        // Minimized on Windows, and no screen at all.
        assert!(!place(-32000, -32000).within_reach([main, left]));
        assert!(!place(100, 100).within_reach([]));
    }

    #[test]
    fn the_command_line_wins() {
        let settings = Settings {
            visualization: "lapis".into(),
            tier: "low".into(),
            scale: "0.5".into(),
            flash_guard: true,
            sensitivity: 2.0,
            input: "microphone".into(),
            ..default()
        };
        let mut options = Options::default();
        settings.fill(&mut options);
        assert_eq!(options.viz.as_deref(), Some("lapis"));
        assert_eq!(options.tier, Some(Tier::Low));
        assert_eq!(options.scale, Some(ScaleMode::Fixed(0.5)));
        assert_eq!(options.flash_guard, Some(true));
        assert_eq!(options.sensitivity, 2.0);
        assert!(options.microphone);
        assert_eq!(options.place, None);

        let mut options = Options {
            viz: Some("apsu".into()),
            tier: Some(Tier::Ultra),
            scale: Some(ScaleMode::Auto),
            flash_guard: Some(false),
            ..default()
        };
        settings.fill(&mut options);
        assert_eq!(options.viz.as_deref(), Some("apsu"));
        assert_eq!(options.tier, Some(Tier::Ultra));
        assert_eq!(options.scale, Some(ScaleMode::Auto));
        assert_eq!(options.flash_guard, Some(false));
    }

    #[test]
    fn nonsense_in_the_file_falls_back() {
        let settings = Settings {
            tier: "enormous".into(),
            scale: "9".into(),
            sensitivity: 400.0,
            ..default()
        };
        let mut options = Options::default();
        settings.fill(&mut options);
        assert_eq!(options.tier, None);
        assert_eq!(options.scale, None);
        assert_eq!(options.sensitivity, viz::MAX_SENSITIVITY);
    }
}

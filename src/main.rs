//! Rigim: a real-time 3D music visualizer.
//!
//! Pipeline: capture (audio thread) → ring buffer → analysis (thread) → `AudioFeatures`
//! (Bevy resource) → visualizations (render). See AGENTS.md for the design.

mod analysis;
mod audio;
mod awake;
mod config;
mod help;
mod icon;
mod perf;
mod record;
mod settings;
mod shots;
mod viz;

use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::pipelined_rendering::PipelinedRenderingPlugin;
use bevy::window::{
    Monitor, MonitorSelection, PresentMode, PrimaryWindow, WindowMode, WindowPosition,
};

use config::Command;

/// Almost black, slightly blue: glows read better on it than on pure black.
pub const BACKGROUND: Color = Color::srgb(0.004, 0.005, 0.012);

fn main() -> AppExit {
    let mut options = match config::load() {
        Ok(Command::Run(options)) => options,
        Ok(Command::Help) => {
            println!("{}", config::usage());
            return AppExit::Success;
        }
        Err(e) => {
            eprintln!("rigim: {e}");
            return AppExit::from_code(2);
        }
    };
    if let (true, Some(path)) = (options.dump_analysis, &options.file) {
        return match audio::dump_analysis(path) {
            Ok(()) => AppExit::Success,
            Err(e) => {
                eprintln!("rigim: {e}");
                AppExit::from_code(1)
            }
        };
    }
    if options.list_devices {
        audio::print_devices();
        return AppExit::Success;
    }
    if let Some(name) = &options.new {
        // Where a creator's own go: the folder given, else the one here.
        let dir = options
            .visualizations
            .clone()
            .unwrap_or_else(|| "visualizations".into());
        return match viz::starter::create(&dir, name) {
            Ok(folder) => {
                println!(
                    "{} is ready: run `rigim --viz {name}`, edit its files, save, and look",
                    folder.display()
                );
                AppExit::Success
            }
            Err(e) => {
                eprintln!("rigim: {e}");
                AppExit::from_code(1)
            }
        };
    }
    // What the keys changed last time, unless this run is a measure: those start the same
    // whatever was done before.
    let measured = options.bench || options.record.is_some() || options.screenshot.is_some();
    let kept = (!measured)
        .then(|| settings::path(options.settings.as_deref()))
        .flatten()
        .map(|path| {
            let (settings, first_start) = settings::load(&path);
            settings.fill(&mut options);
            settings::SettingsPlugin {
                path,
                settings,
                first_start,
                latency_given: options.latency_ms.is_some(),
            }
        });
    let logo = match options.logo.as_deref().map(record::read_logo).transpose() {
        Ok(logo) => logo,
        Err(e) => {
            eprintln!("rigim: {e}");
            return AppExit::from_code(1);
        }
    };
    let recording = match (&options.record, &options.file) {
        (Some(path), Some(audio)) => {
            match audio::OfflinePlugin::new(audio, options.fps, !options.one_pass) {
                Ok(offline) => Some((
                    record::Record {
                        path: path.clone(),
                        audio: audio.clone(),
                        fps: options.fps,
                        width: options.size.0,
                        height: options.size.1,
                        seconds: options.seconds,
                        title: options.title.clone(),
                        logo: logo.clone(),
                    },
                    offline,
                )),
                Err(e) => {
                    eprintln!("rigim: {e}");
                    return AppExit::from_code(1);
                }
            }
        }
        _ => None,
    };
    let source = match (&options.file, &options.device) {
        (Some(path), _) => audio::Source::File {
            path: path.clone(),
            mute: options.mute || options.bench,
        },
        (None, Some(name)) => audio::Source::Device(name.clone()),
        (None, None) if options.microphone => audio::Source::Microphone,
        (None, None) => audio::Source::System,
    };
    let live = if recording.is_some() {
        None
    } else {
        match audio::start(
            source,
            std::time::Duration::from_secs_f32(options.latency_ms.unwrap_or(0.0) / 1000.0),
        ) {
            Ok(plugin) => Some(plugin),
            Err(e) => {
                eprintln!("rigim: {e}");
                return AppExit::from_code(1);
            }
        }
    };
    let vsync = options
        .vsync
        .unwrap_or(!options.bench && recording.is_none());
    let present_mode = if vsync {
        PresentMode::AutoVsync
    } else {
        PresentMode::AutoNoVsync
    };
    // Where the window was last time, unless a screen is asked for: Bevy does not know the
    // screens yet, so the window opens where the system puts it and `open_on_monitor` moves it.
    let mode = if options.fullscreen && options.monitor.is_none() {
        WindowMode::BorderlessFullscreen(MonitorSelection::Current)
    } else {
        WindowMode::Windowed
    };
    let position = match options.place.filter(|_| options.monitor.is_none()) {
        Some(place) => WindowPosition::At(IVec2::new(place.x, place.y)),
        None => WindowPosition::Automatic,
    };
    // Last time's size is a window's: starting full screen, the screen decides.
    let size = options.window.or(options
        .place
        .filter(|_| !options.fullscreen)
        .map(|place| (place.width, place.height)));
    let mut app = App::new();
    let mut plugins = DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Rigim".into(),
            present_mode,
            mode,
            position,
            ..default()
        }),
        ..default()
    });
    // Drawn before the next frame is prepared: one frame less between the sound and the
    // screen, for a millisecond a frame at most. A recording has no sound to
    // keep up with and takes the faster way.
    if !options.pipelined.unwrap_or(recording.is_some()) {
        plugins = plugins.disable::<PipelinedRenderingPlugin>();
    }
    app.add_plugins(plugins)
        .add_plugins((
            awake::AwakePlugin,
            help::HelpPlugin {
                hint: recording.is_none() && options.screenshot.is_none(),
            },
            perf::PerfPlugin {
                bench: options.bench.then_some(options.bench_runs),
                // A recording stops on its own, once its frames are written.
                seconds: options.seconds.filter(|_| options.record.is_none()),
            },
            viz::VizPlugin {
                dirs: visualization_dirs(options.visualizations.clone()),
                start: options.viz.clone(),
                cycle: options.cycle,
                // A measure draws at full size unless told otherwise; a viewer gets `auto`.
                scale: options.scale.unwrap_or(
                    if options.bench || recording.is_some() || options.screenshot.is_some() {
                        viz::ScaleMode::Fixed(1.0)
                    } else {
                        viz::ScaleMode::Auto
                    },
                ),
                start_time: options.start_time,
                guard: options.flash_guard.unwrap_or(false),
                sensitivity: options.sensitivity,
                names: options.title.is_none(),
                // A video takes its time: the best tier, unless one is asked for.
                tier: options.tier.unwrap_or(if recording.is_some() {
                    viz::Tier::Ultra
                } else {
                    viz::Tier::default()
                }),
            },
        ))
        .insert_resource(ClearColor(BACKGROUND))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (toggle_fullscreen, quit_on_escape, icon::set_window_icon),
        );
    match (live, recording) {
        (Some(live), _) => {
            app.add_plugins(live);
        }
        (None, Some((record, offline))) => {
            offline.install(&mut app);
            app.add_plugins(record::RecordPlugin(record));
        }
        (None, None) => {}
    }
    if let (Some((width, height)), None) = (size, &options.record) {
        // In real pixels, whatever the display's scale (a recording sizes its own window).
        app.add_systems(
            Startup,
            move |mut window: Single<&mut Window, With<PrimaryWindow>>| {
                window.resolution.set_physical_resolution(width, height);
            },
        );
    }
    if let Some(number) = options.monitor {
        let fullscreen = options.fullscreen;
        app.add_systems(
            Update,
            move |done: Local<bool>,
                  monitors: Query<(), With<Monitor>>,
                  window: Single<&mut Window, With<PrimaryWindow>>| {
                open_on_monitor(number, fullscreen, done, monitors.iter().len(), window)
            },
        );
    }
    if let Some(kept) = kept {
        app.add_plugins(kept);
    }
    if let Some(path) = options.screenshot.clone() {
        app.add_plugins(shots::ShotsPlugin {
            path,
            at: options.at.clone(),
        });
    }
    app.run()
}

fn setup(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        // A tonemapper that desaturates to white makes bright glows look natural.
        Tonemapping::TonyMcMapface,
        Bloom::NATURAL,
        // Visualizations draw soft sprites and full-screen passes: no geometry to antialias.
        Msaa::Off,
        Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

/// `--monitor`: once the screens are known, the window goes to the middle of the one asked
/// for (counted from 1), or fills it. A number past the last screen is said, and the window
/// stays where it opened.
fn open_on_monitor(
    number: usize,
    fullscreen: bool,
    mut done: Local<bool>,
    monitors: usize,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    if *done || monitors == 0 {
        return;
    }
    *done = true;
    let monitor = if number <= monitors {
        MonitorSelection::Index(number - 1)
    } else {
        warn!("--monitor {number}: there are {monitors} screens; staying on this one");
        MonitorSelection::Current
    };
    if fullscreen {
        window.mode = WindowMode::BorderlessFullscreen(monitor);
    } else if number <= monitors {
        window.position = WindowPosition::Centered(monitor);
    }
}

fn toggle_fullscreen(keys: Res<ButtonInput<KeyCode>>, mut window: Single<&mut Window>) {
    if keys.just_pressed(KeyCode::F11) {
        window.mode = match window.mode {
            WindowMode::Windowed => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
            _ => WindowMode::Windowed,
        };
    }
}

fn quit_on_escape(keys: Res<ButtonInput<KeyCode>>, mut exit: MessageWriter<AppExit>) {
    if keys.just_pressed(KeyCode::Escape) {
        exit.write(AppExit::Success);
    }
}

/// A cargo build sits in `target/release` or `target/<triple>/release`: its source tree is at
/// most this many folders above the executable's.
const SOURCE_TREE_DEPTH: usize = 3;

/// Where visualizations are looked for: the given folder, else `./visualizations`, next to
/// the executable, and the source tree's when the executable is a cargo build inside it (so
/// `target/release/rigim` finds them wherever it is started from). The tree is found from
/// the executable, not from `CARGO_MANIFEST_DIR`: the build machine's path stays out of the
/// binary.
fn visualization_dirs(given: Option<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    if let Some(dir) = given {
        return vec![dir];
    }
    let mut dirs = vec![std::path::PathBuf::from("visualizations")];
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
    {
        dirs.push(exe_dir.join("visualizations"));
        let source_tree = exe_dir
            .ancestors()
            .skip(1)
            .take(SOURCE_TREE_DEPTH)
            .find(|dir| dir.join("Cargo.toml").is_file());
        if let Some(root) = source_tree {
            dirs.push(root.join("visualizations"));
        }
    }
    dirs
}

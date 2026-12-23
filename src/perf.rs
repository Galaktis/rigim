//! Performance tools: the `F3` overlay and the `--bench` run.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::{Render, RenderApp, RenderSystems};

use crate::audio::{Audio, FileFinished, RestartFile};
use crate::viz::{GpuErrors, VizFrame};

/// The overlay refreshes this often, so updating its text costs nothing noticeable.
const OVERLAY_REFRESH_SECONDS: f32 = 0.25;
/// A bench run leaves its first seconds out: the file starts over, the analysis finds its
/// levels, buffers fill. (Compiling is over by then: runs only start once a visualization
/// draws.)
const BENCH_WARMUP_SECONDS: f32 = 3.0;
/// The bench starts anyway if no visualization draws after this long (none found, or broken).
const BENCH_START_TIMEOUT_SECONDS: f32 = 20.0;
/// The time to the screen is averaged over about this many frames.
const SHOWN_SMOOTHING: f32 = 0.02;

/// From the publication of the features a frame draws with to that frame being handed to the
/// screen (`present` returning: with vsync the screen shows it at its next refresh or the one
/// after, which nothing here can see).
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
struct Shown {
    /// When the features of the frame being prepared were published.
    published: Instant,
    /// The smoothed time in milliseconds, as an `f32`'s bits: written by the render world.
    ms: Arc<AtomicU32>,
}

impl Shown {
    fn ms(&self) -> f32 {
        f32::from_bits(self.ms.load(Ordering::Relaxed))
    }
}

/// Main world, each frame: what the frame draws with.
fn stamp_frame(audio: Res<Audio>, mut shown: ResMut<Shown>) {
    // (Held-back features carry a later time: `Audio::delay_ms` is taken off again.)
    let held = Duration::from_secs_f32(audio.delay_ms.max(0.0) / 1000.0);
    shown.published = audio
        .snapshot
        .at
        .checked_sub(held)
        .unwrap_or(audio.snapshot.at);
}

/// Render world, once the frame is presented.
fn frame_presented(shown: Res<Shown>) {
    let ms = shown.published.elapsed().as_secs_f32() * 1000.0;
    let smoothed = shown.ms();
    let next = if smoothed == 0.0 {
        ms
    } else {
        smoothed + (ms - smoothed) * SHOWN_SMOOTHING
    };
    shown.ms.store(next.to_bits(), Ordering::Relaxed);
}

pub struct PerfPlugin {
    /// `--bench`: how many runs to measure.
    pub bench: Option<u32>,
    /// Stop after this long (a bench: how long each run lasts, from the file's start).
    pub seconds: Option<f32>,
}

impl Plugin for PerfPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            FrameTimeDiagnosticsPlugin::default(),
            ExtractResourcePlugin::<Shown>::default(),
        ))
        .insert_resource(Shown {
            published: Instant::now(),
            ms: Arc::default(),
        })
        .add_systems(Startup, spawn_overlay)
        .add_systems(Update, (toggle_overlay, update_overlay))
        .add_systems(Last, stamp_frame);
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(Render, frame_presented.in_set(RenderSystems::Cleanup));
        }
        if let Some(runs) = self.bench {
            app.insert_resource(Bench {
                runs,
                seconds: self.seconds,
                started: None,
                frames: Vec::new(),
                done: Vec::new(),
            })
            .add_systems(Last, record_bench);
        } else if let Some(seconds) = self.seconds {
            app.add_systems(
                Last,
                move |time: Res<Time<Real>>, mut exit: MessageWriter<AppExit>| {
                    if time.elapsed_secs() >= seconds {
                        exit.write(AppExit::Success);
                    }
                },
            );
        }
    }
}

#[derive(Component)]
struct Overlay;

fn spawn_overlay(mut commands: Commands) {
    commands.spawn((
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..default()
        },
        TextColor(Color::srgb(0.5, 0.9, 0.6)),
        Node {
            position_type: PositionType::Absolute,
            top: px(16),
            right: px(16),
            ..default()
        },
        Visibility::Hidden,
        Overlay,
    ));
}

fn toggle_overlay(
    keys: Res<ButtonInput<KeyCode>>,
    mut overlay: Single<&mut Visibility, With<Overlay>>,
) {
    if keys.just_pressed(KeyCode::F3) {
        **overlay = match **overlay {
            Visibility::Hidden => Visibility::Inherited,
            _ => Visibility::Hidden,
        };
    }
}

fn update_overlay(
    time: Res<Time<Real>>,
    diagnostics: Res<DiagnosticsStore>,
    audio: Res<Audio>,
    shown: Res<Shown>,
    viz: Res<VizFrame>,
    mut since: Local<f32>,
    overlay: Single<(&mut Text, &Visibility), With<Overlay>>,
) {
    let (mut text, visibility) = overlay.into_inner();
    *since += time.delta_secs();
    if *visibility == Visibility::Hidden || *since < OVERLAY_REFRESH_SECONDS {
        return;
    }
    *since = 0.0;
    let value = |path| {
        diagnostics
            .get(path)
            .and_then(|d| d.smoothed())
            .unwrap_or(0.0)
    };
    let snapshot = &audio.snapshot;
    let f = &snapshot.features;
    let tempo = if f.bpm > 0.0 {
        format!("{:.1} BPM ({:.0}% sure)", f.bpm, f.beat_confidence * 100.0)
    } else {
        "no tempo yet".into()
    };
    let latency = match (audio.output_latency_ms, audio.delay_ms) {
        (Some(out), delay) => format!("sound card +{out:.0} ms, visuals held {delay:.0} ms"),
        (None, delay) if delay > 0.0 => format!("visuals held {delay:.0} ms"),
        _ => String::new(),
    };
    text.0 = format!(
        "{:.0} fps   {:.2} ms   drawn at {:.0}% of the window\n\
         analysis {:.3} ms/hop, every {:.1} ms, sound waits {:.1} ms, on screen {:.0} ms later   {latency}\n\
         input {}   level {:.2}   bass {:.2}   mid {:.2}   treble {:.2}\n\
         {tempo}   {} beats   {} onsets{}",
        value(&FrameTimeDiagnosticsPlugin::FPS),
        value(&FrameTimeDiagnosticsPlugin::FRAME_TIME),
        viz.scale * 100.0,
        snapshot.analysis_ms,
        snapshot.wake_ms,
        snapshot.wait_ms,
        shown.ms(),
        input_level(f.input_rms, f.noise_floor),
        f.level,
        f.bass,
        f.mid,
        f.treble,
        f.beats,
        f.onsets,
        if f.silent { "   (silence)" } else { "" },
    );
}

/// What comes in, before any gain, in dB below full scale, and a microphone's noise floor.
fn input_level(rms: f32, floor: f32) -> String {
    let db = |x: f32| 20.0 * x.max(1e-6).log10();
    if floor > 0.0 {
        format!("{:.0} dB (room {:.0} dB)", db(rms), db(floor))
    } else {
        format!("{:.0} dB", db(rms))
    }
}

#[derive(Resource)]
struct Bench {
    runs: u32,
    seconds: Option<f32>,
    /// When the run being measured started (app time): none until the first one does.
    started: Option<f32>,
    /// Its frame times after the warm-up, in milliseconds.
    frames: Vec<f32>,
    /// The runs measured so far.
    done: Vec<Run>,
}

/// One run's frame times, in milliseconds.
#[derive(Clone, Copy)]
struct Run {
    frames: usize,
    seconds: f32,
    p50: f32,
    p95: f32,
    p99: f32,
    max: f32,
}

impl Run {
    /// Sorts the frame times; nothing if there are none.
    fn of(frames: &mut [f32]) -> Option<Self> {
        if frames.is_empty() {
            return None;
        }
        frames.sort_unstable_by(f32::total_cmp);
        Some(Self {
            frames: frames.len(),
            seconds: frames.iter().sum::<f32>() / 1000.0,
            p50: percentile(frames, 0.5),
            p95: percentile(frames, 0.95),
            p99: percentile(frames, 0.99),
            max: percentile(frames, 1.0),
        })
    }
}

/// The `q` quantile (0 to 1) of sorted, non-empty frame times: the nearest rank below.
fn percentile(sorted: &[f32], q: f32) -> f32 {
    sorted[((sorted.len() - 1) as f32 * q) as usize]
}

/// The median of a few values (the middle one, or the mean of the middle two), then the
/// lowest and the highest.
fn spread(values: impl Iterator<Item = f32>) -> (f32, f32, f32) {
    let mut values: Vec<f32> = values.collect();
    values.sort_unstable_by(f32::total_cmp);
    let (Some(&low), Some(&high)) = (values.first(), values.last()) else {
        return (0.0, 0.0, 0.0);
    };
    let middle = values.len() / 2;
    let median = if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    };
    (median, low, high)
}

/// Measures `runs` runs of the same span of the file, then prints the statistics and quits.
/// A run starts by feeding the file again from its start (the first one once a visualization
/// draws, so nothing compiles while measuring), leaves the warm-up out, and ends with the
/// file or after `--seconds`.
#[allow(clippy::too_many_arguments)]
fn record_bench(
    time: Res<Time<Real>>,
    finished: Res<FileFinished>,
    audio: Res<Audio>,
    shown: Res<Shown>,
    gpu: Res<GpuErrors>,
    viz: Res<VizFrame>,
    window: Single<&Window>,
    mut restart: ResMut<RestartFile>,
    mut bench: ResMut<Bench>,
    mut exit: MessageWriter<AppExit>,
) {
    let now = time.elapsed_secs();
    let Some(started) = bench.started else {
        if gpu.is_ready() || now >= BENCH_START_TIMEOUT_SECONDS {
            let name = viz
                .current
                .as_ref()
                .map(|slot| slot.loaded.spec.name.as_str());
            println!(
                "bench: {}x{} pixels drawn at {:.0}%, {} quality, {}",
                window.physical_width(),
                window.physical_height(),
                viz.scale * 100.0,
                viz.tier.name(),
                name.unwrap_or("no visualization")
            );
            bench.started = Some(now);
            restart.0 = true;
        }
        return;
    };
    let since = now - started;
    if since >= BENCH_WARMUP_SECONDS {
        bench.frames.push(time.delta_secs() * 1000.0);
    }
    let out_of_time = bench.seconds.is_some_and(|s| since >= s);
    if !finished.0 && !out_of_time {
        return;
    }
    let bench = &mut *bench;
    let Some(run) = Run::of(&mut bench.frames) else {
        println!(
            "bench: nothing measured: a run must last longer than its {BENCH_WARMUP_SECONDS} s warm-up"
        );
        exit.write(AppExit::Success);
        return;
    };
    bench.frames.clear();
    bench.done.push(run);
    let label = if bench.runs > 1 {
        format!("run {} of {}: ", bench.done.len(), bench.runs)
    } else {
        String::new()
    };
    println!(
        "bench: {label}{} frames in {:.1} s ({:.0} fps)   \
         frame time p50 {:.2} ms   p95 {:.2} ms   p99 {:.2} ms   max {:.2} ms",
        run.frames,
        run.seconds,
        run.frames as f32 / run.seconds,
        run.p50,
        run.p95,
        run.p99,
        run.max
    );
    if (bench.done.len() as u32) < bench.runs {
        bench.started = Some(now);
        restart.0 = true;
        return;
    }
    if bench.runs > 1 {
        let of = |value: fn(&Run) -> f32| {
            let (median, low, high) = spread(bench.done.iter().map(value));
            format!("{median:.2} ms ({low:.2} to {high:.2})")
        };
        println!(
            "bench: median of {} runs (lowest to highest): p50 {}   p95 {}   p99 {}",
            bench.runs,
            of(|r| r.p50),
            of(|r| r.p95),
            of(|r| r.p99)
        );
    }
    let f = &audio.snapshot.features;
    println!(
        "bench: analysis {:.3} ms per hop, waking every {:.1} ms, sound waits {:.1} ms for its features, presented {:.1} ms later; {:.1} BPM, {} beats, {} onsets",
        audio.snapshot.analysis_ms,
        audio.snapshot.wake_ms,
        audio.snapshot.wait_ms,
        shown.ms(),
        f.bpm,
        f.beats,
        f.onsets
    );
    exit.write(AppExit::Success);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_take_the_nearest_rank_below() {
        let frames: Vec<f32> = (1..=100).map(|i| i as f32).collect();
        assert_eq!(percentile(&frames, 0.0), 1.0);
        assert_eq!(percentile(&frames, 0.5), 50.0);
        assert_eq!(percentile(&frames, 0.99), 99.0);
        assert_eq!(percentile(&[7.0], 0.99), 7.0);
    }

    #[test]
    fn a_run_is_summed_up_whatever_the_order() {
        let mut frames = vec![9.0, 1.0, 5.0];
        let run = Run::of(&mut frames).unwrap();
        assert_eq!((run.frames, run.p50, run.max), (3, 5.0, 9.0));
        assert!((run.seconds - 0.015).abs() < 1e-6);
        assert!(Run::of(&mut []).is_none());
    }

    #[test]
    fn the_spread_is_the_median_and_the_extremes() {
        assert_eq!(spread([3.0, 1.0, 2.0].into_iter()), (2.0, 1.0, 3.0));
        assert_eq!(spread([4.0, 1.0, 2.0, 3.0].into_iter()), (2.5, 1.0, 4.0));
        assert_eq!(spread([7.0].into_iter()), (7.0, 7.0, 7.0));
    }
}

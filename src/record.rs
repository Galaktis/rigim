//! `--record out.mp4 --file song.mp3`: renders the song's visuals to a video. Nothing plays:
//! time advances by exactly one frame per frame (`TimeUpdateStrategy::ManualDuration`) and
//! the analysis by exactly that much audio, so the video is frame-exact however slow the
//! render. The scene renders offscreen at the video's size; each frame is read back from the
//! GPU and handed to a writer thread: `ffmpeg` (raw frames on its stdin, the song's own audio
//! muxed back in) when it's on the `PATH`, else a PNG sequence. The window shows a preview.
//! Adapted from Eridu's `record.rs`.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bevy::asset::RenderAssetUsages;
use bevy::camera::RenderTarget;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::time::TimeUpdateStrategy;
use bevy::ui::IsDefaultUiCamera;
use bevy::window::PrimaryWindow;

use bevy::prelude::*;

use crate::audio::{FileFinished, OfflineClock};
use crate::viz::{GpuErrors, VizFrame};

/// Frames waiting for the writer; when it's behind, rendering waits (each 1080p frame is 8 MB).
const QUEUE_FRAMES: usize = 4;
/// Readbacks arrive a few frames late: after the last frame, wait at most this many for them.
const DRAIN_FRAMES: u32 = 30;
/// Readbacks arrive several frames after their frame is rendered, and the first ones are
/// empty while Bevy's own pipelines (bloom, tonemapping) compile. To start the video exactly
/// on the song's first frame, the warmup holds the audio and draws black until a rendered
/// frame comes back, then one white marker frame: the frames between it and its arrival are
/// the latency, and that many late arrivals after the start are skipped.
/// If that never happens (it always should), start anyway after this many frames.
const MAX_WARMUP_FRAMES: u32 = 600;
/// The window title shows the progress, refreshed this often (in frames).
const TITLE_REFRESH_FRAMES: u32 = 30;
/// Containers that get H.264 + AAC, which every player reads; other extensions get ffmpeg's
/// own choice.
const H264_CONTAINERS: &[&str] = &["mp4", "mov", "mkv"];
/// x264's quality (lower is better, 18 looks lossless) and speed/size trade-off.
const H264_CRF: &str = "18";
const H264_PRESET: &str = "medium";
/// x264 spends its bits where the eye is said to look and flattens dark, smooth parts: the
/// frames' dither goes and a dark gradient comes out in bands. This gives those parts their
/// share back (measured on Lapis and Tigris), for a file 1.1 to 2 times larger.
const H264_PARAMS: &str = "aq-mode=3:aq-strength=1.6";
const AAC_BITRATE: &str = "256k";
/// How far apart (in seconds) `-shortest` lets the picture and the sound get. ffmpeg keeps the
/// raw frames of that time in memory: its own default, 10 s, is over 7 GB in 4K at 60 fps.
const SHORTEST_BUFFER_SECONDS: &str = "1";

/// `--record`, `--fps`, `--size`, and the song (its audio goes into the video).
#[derive(Clone, Debug)]
pub struct Record {
    pub path: PathBuf,
    pub audio: PathBuf,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    /// Stop after this much video (`--seconds`), else at the end of the song.
    pub seconds: Option<f32>,
    /// `--title`: written in a corner of the video (the song, the artist).
    pub title: Option<String>,
    /// `--logo`: drawn in the opposite corner.
    pub logo: Option<Image>,
}

/// Reads `--logo`'s picture, before anything is rendered: a wrong path stops a recording at
/// once, not after the first pass.
pub fn read_logo(path: &Path) -> Result<Image, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("--logo {}: {e}", path.display()))?;
    crate::icon::png(&bytes)
        .map_err(|e| format!("--logo {}: not a PNG picture ({e})", path.display()))
}

/// The title's letters are this share of the video's shorter side, and it sits this share of
/// that side from the left and the bottom: inside what a phone's rounded corners leave.
const TITLE_SIZE: f32 = 0.036;
const TITLE_MARGIN: f32 = 0.045;
/// The logo is this share of the video's shorter side high, at the same margin from the
/// right and the bottom; a wide one is no wider than this share of the video.
const LOGO_HEIGHT: f32 = 0.09;
const LOGO_MAX_WIDTH: f32 = 0.3;

/// The logo's size in the video, in pixels: `LOGO_HEIGHT` high, less if that makes it too
/// wide, its proportions kept.
fn logo_size(picture: Vec2, video: Vec2) -> Vec2 {
    let height = video.min_element() * LOGO_HEIGHT;
    let shape = picture.x / picture.y.max(1.0);
    let width = (height * shape).min(video.x * LOGO_MAX_WIDTH);
    Vec2::new(width, width / shape.max(f32::EPSILON))
}

pub struct RecordPlugin(pub Record);

impl Plugin for RecordPlugin {
    fn build(&self, app: &mut App) {
        let record = self.0.clone();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / record.fps as f64,
        )))
        .insert_resource(Recorder::new(record))
        .add_systems(PostStartup, capture)
        .add_systems(Last, finish);
    }
}

/// The video being written.
#[derive(Resource)]
pub struct Recorder {
    record: Record,
    frames: Option<SyncSender<Vec<u8>>>,
    writer: Option<JoinHandle<Result<String, String>>>,
    /// Frames rendered since recording started, and frames sent to the writer (a few behind).
    rendered: u32,
    written: u32,
    started: bool,
    /// The frame count to stop at, once the song is over.
    stop_at: Option<u32>,
    /// Frames rendered since `stop_at` was set, waiting for the late readbacks.
    draining: u32,
    warmup: u32,
    /// A rendered frame came back: the pipelines are all compiled.
    live: bool,
    /// The warmup frame drawn white, and the readback latency once it came back.
    marker: Option<u32>,
    latency: Option<u32>,
    /// Late warmup arrivals still to skip after the start.
    skip: u32,
    began: Instant,
}

impl Recorder {
    fn new(record: Record) -> Self {
        let (tx, rx) = sync_channel::<Vec<u8>>(QUEUE_FRAMES);
        let writer = {
            let record = record.clone();
            std::thread::spawn(move || write_frames(&record, rx))
        };
        Self {
            record,
            frames: Some(tx),
            writer: Some(writer),
            rendered: 0,
            written: 0,
            started: false,
            stop_at: None,
            draining: 0,
            warmup: 0,
            live: false,
            marker: None,
            latency: None,
            skip: 0,
            began: Instant::now(),
        }
    }
}

/// Points the camera at an offscreen image of the video's size, reads it back every frame,
/// and shows it in the window.
fn capture(
    recorder: Res<Recorder>,
    camera: Single<Entity, With<Camera3d>>,
    mut clear: ResMut<ClearColor>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    mut images: ResMut<Assets<Image>>,
    mut commands: Commands,
) {
    let Record { width, height, .. } = recorder.record;
    let mut image = Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    let image = images.add(image);
    commands
        .entity(*camera)
        .insert(RenderTarget::from(image.clone()));
    // The warmup is pure black; the real background comes back at the start.
    clear.0 = Color::BLACK;
    commands
        .spawn(Readback::texture(image.clone()))
        .observe(receive_frame);
    let preview = commands
        .spawn((
            Camera2d,
            Camera {
                order: 1,
                ..default()
            },
        ))
        .id();
    commands.spawn((
        ImageNode::new(image),
        Node {
            width: percent(100),
            height: percent(100),
            ..default()
        },
        UiTargetCamera(preview),
    ));
    window
        .resolution
        .set(width as f32 / 2.0, height as f32 / 2.0);
    info!(
        "recording {}x{} at {} fps to {}",
        width,
        height,
        recorder.record.fps,
        recorder.record.path.display()
    );
}

/// A frame came back from the GPU: hand it to the writer (waiting if it's behind).
fn receive_frame(frame: On<ReadbackComplete>, mut recorder: ResMut<Recorder>) {
    if !recorder.started {
        // An empty image (alpha 0 too) is one Bevy didn't render into yet.
        recorder.live |= frame.data.get(3).is_some_and(|&a| a > 0);
        if let (Some(at), None) = (recorder.marker, recorder.latency)
            && bright(&frame.data)
        {
            recorder.latency = Some(recorder.warmup - at);
        }
        return;
    }
    if recorder.skip > 0 {
        recorder.skip -= 1;
        return;
    }
    if recorder
        .stop_at
        .is_some_and(|stop| recorder.written >= stop)
    {
        return;
    }
    let Some(frames) = &recorder.frames else {
        return;
    };
    if frames.send(frame.data.clone()).is_ok() {
        recorder.written += 1;
    } else {
        // The writer gave up (ffmpeg failed): stop now, `finish` reports why.
        recorder.stop_at = Some(recorder.written);
    }
}

/// Starts once the visualization is on the GPU, stops at the end of the song, then waits for
/// the writer and quits.
/// The marker frame: white (bloom and tonemapping keep it bright). Sampled, frames are big.
fn bright(data: &[u8]) -> bool {
    let samples = data.as_chunks::<4>().0.iter().step_by(997).take(64);
    let (sum, n) = samples.fold((0u32, 0u32), |(s, n), p| (s + p[0] as u32, n + 1));
    n > 0 && sum / n > 128
}

#[allow(clippy::too_many_arguments)]
fn finish(
    gpu: Res<GpuErrors>,
    mut viz: ResMut<VizFrame>,
    mut clear: ResMut<ClearColor>,
    camera: Single<Entity, With<Camera3d>>,
    finished: Res<FileFinished>,
    mut clock: ResMut<OfflineClock>,
    mut recorder: ResMut<Recorder>,
    mut images: ResMut<Assets<Image>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    readbacks: Query<Entity, With<Readback>>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    if !recorder.started {
        // Hold the audio at its start, and draw nothing, until the visualization is ready
        // and the readback latency is known.
        clock.running = false;
        viz.hold = Some(LinearRgba::BLACK);
        if !gpu.is_ready() {
            window.title = "Rigim — compiling the visualization".into();
            return;
        }
        let measured = recorder.latency.is_some();
        if !measured && recorder.warmup < MAX_WARMUP_FRAMES {
            if recorder.live && recorder.marker.is_none() {
                recorder.marker = Some(recorder.warmup);
                viz.hold = Some(LinearRgba::WHITE);
            }
            recorder.warmup += 1;
            return;
        }
        if !measured {
            warn!("the readback latency could not be measured: the video may lag the audio");
        }
        recorder.skip = recorder.latency.unwrap_or(0);
        info!("readback latency: {} frames", recorder.skip);
        clock.running = true;
        viz.hold = None;
        clear.0 = crate::BACKGROUND;
        // The visualization's name goes into the video from here, as on screen.
        commands.entity(*camera).insert(IsDefaultUiCamera);
        let width = recorder.record.width as f32;
        let side = width.min(recorder.record.height as f32);
        let margin = side * TITLE_MARGIN;
        // What the logo takes of the bottom line, its margin included.
        let mut taken = 0.0;
        if let Some(logo) = recorder.record.logo.take() {
            let video = Vec2::new(width, recorder.record.height as f32);
            let size = logo_size(logo.size().as_vec2(), video);
            taken = size.x + margin;
            commands.spawn((
                ImageNode::new(images.add(logo)),
                Node {
                    position_type: PositionType::Absolute,
                    right: px(margin),
                    bottom: px(margin),
                    width: px(size.x),
                    height: px(size.y),
                    ..default()
                },
            ));
        }
        if let Some(title) = &recorder.record.title {
            commands.spawn((
                Text::new(title.clone()),
                crate::help::font(side * TITLE_SIZE),
                TextColor(Color::srgba(0.9, 0.86, 0.76, 0.85)),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(margin),
                    bottom: px(margin),
                    // A long title goes on to a second line.
                    max_width: px(width - 2.0 * margin - taken),
                    ..default()
                },
            ));
        }
        recorder.started = true;
    }
    recorder.rendered += 1;
    let long_enough = recorder
        .record
        .seconds
        .is_some_and(|s| recorder.rendered as f32 >= s * recorder.record.fps as f32);
    if recorder.stop_at.is_none() && (finished.0 || long_enough) {
        // Every frame rendered so far, including those still on their way back.
        recorder.stop_at = Some(recorder.rendered);
    }
    if recorder.rendered.is_multiple_of(TITLE_REFRESH_FRAMES) {
        let seconds = recorder.written / recorder.record.fps;
        window.title = format!(
            "Rigim — recording ({}:{:02} of video)",
            seconds / 60,
            seconds % 60
        );
    }
    let Some(stop) = recorder.stop_at else {
        return;
    };
    recorder.draining += 1;
    if recorder.written < stop && recorder.draining < DRAIN_FRAMES {
        return;
    }
    // Closing the channel ends the writer, which finishes the file; no more readbacks.
    recorder.frames = None;
    readbacks.iter().for_each(|e| commands.entity(e).despawn());
    let result = recorder.writer.take().map(|w| {
        w.join()
            .unwrap_or_else(|_| Err("the writer crashed".into()))
    });
    let written = recorder.written;
    let rendering = recorder.began.elapsed().as_secs_f32();
    match result {
        Some(Ok(output)) => {
            println!(
                "recorded {written} frames ({:.1} s of video) in {rendering:.0} s to {output}",
                written as f32 / recorder.record.fps as f32
            );
            exit.write(AppExit::Success);
        }
        Some(Err(e)) => {
            eprintln!("rigim: recording failed: {e}");
            exit.write(AppExit::from_code(1));
        }
        None => {}
    }
}

/// The writer thread: frames to ffmpeg, or to PNG files when there's no ffmpeg.
fn write_frames(
    record: &Record,
    frames: std::sync::mpsc::Receiver<Vec<u8>>,
) -> Result<String, String> {
    let row = record.width as usize * 4;
    // Rows are padded to the GPU's copy alignment.
    let padded = row.next_multiple_of(256);
    let unpad = |data: Vec<u8>| -> Vec<u8> {
        if padded == row {
            return data;
        }
        data.chunks(padded)
            .flat_map(|r| &r[..row])
            .copied()
            .collect()
    };
    let video = record.path.extension().is_some();
    match if video { ffmpeg(record)? } else { None } {
        Some(mut child) => {
            let mut stdin = child.stdin.take().ok_or("no stdin for ffmpeg")?;
            for frame in frames {
                if stdin.write_all(&unpad(frame)).is_err() {
                    break;
                }
            }
            drop(stdin);
            let status = child.wait().map_err(|e| e.to_string())?;
            if !status.success() {
                return Err(format!("ffmpeg exited with {status}"));
            }
            Ok(record.path.display().to_string())
        }
        None => {
            let dir = if video {
                record.path.with_extension("")
            } else {
                record.path.clone()
            };
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            for (i, frame) in frames.into_iter().enumerate() {
                let file = dir.join(format!("frame_{:06}.png", i + 1));
                save_png(&file, record, unpad(frame))?;
            }
            Ok(format!(
                "{} (PNG frames; the audio is {})",
                dir.display(),
                record.audio.display()
            ))
        }
    }
}

/// Starts ffmpeg reading raw RGBA frames on its stdin and the song from its file; `None`
/// (PNGs instead) when there's no ffmpeg.
fn ffmpeg(record: &Record) -> Result<Option<Child>, String> {
    let extension = record
        .path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let mut command = Command::new("ffmpeg");
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
    ]);
    command.args([
        "-s",
        &format!("{}x{}", record.width, record.height),
        "-r",
        &record.fps.to_string(),
        "-i",
        "-",
    ]);
    command.arg("-i").arg(&record.audio);
    command.args(["-map", "0:v", "-map", "1:a", "-shortest"]);
    command.args(["-shortest_buf_duration", SHORTEST_BUFFER_SECONDS]);
    if H264_CONTAINERS.contains(&extension.as_str()) {
        command.args(["-c:v", "libx264", "-preset", H264_PRESET, "-crf", H264_CRF]);
        command.args(["-x264-params", H264_PARAMS]);
        // HD video is BT.709; say so, or players guess and shift the colors.
        command.args(["-vf", "scale=out_color_matrix=bt709", "-pix_fmt", "yuv420p"]);
        command.args([
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
        ]);
        command.args(["-c:a", "aac", "-b:a", AAC_BITRATE]);
        command.args(["-movflags", "+faststart"]);
    }
    command.arg(&record.path).stdin(Stdio::piped());
    match command.spawn() {
        Ok(child) => Ok(Some(child)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            warn!("ffmpeg isn't on the PATH: writing PNG frames instead");
            Ok(None)
        }
        Err(e) => Err(format!("cannot start ffmpeg: {e}")),
    }
}

fn save_png(file: &Path, record: &Record, data: Vec<u8>) -> Result<(), String> {
    let image = Image::new(
        bevy::render::render_resource::Extent3d {
            width: record.width,
            height: record.height,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD,
    );
    let image = image.try_into_dynamic().map_err(|e| e.to_string())?;
    image
        .save(file)
        .map_err(|e| format!("cannot write {}: {e}", file.display()))
}

/// Parses `--size`: `1920x1080`, both even (the video's chroma is subsampled by two).
pub fn parse_size(text: &str) -> Result<(u32, u32), String> {
    let error = || format!("size must look like 1920x1080, not `{text}`");
    let (w, h) = text.trim().split_once(['x', 'X']).ok_or_else(error)?;
    let (w, h): (u32, u32) = (
        w.parse().map_err(|_| error())?,
        h.parse().map_err(|_| error())?,
    );
    if w < 16 || h < 16 || w > 8192 || h > 8192 || w % 2 == 1 || h % 2 == 1 {
        return Err(format!(
            "size must be even and between 16 and 8192 pixels a side, not `{text}`"
        ));
    }
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logo_keeps_its_shape_and_its_place() {
        let wide = Vec2::new(1920.0, 1080.0);
        // A square one: 9% of the shorter side, on a wide video and an upright one.
        let square = Vec2::splat(97.2);
        assert!(logo_size(Vec2::splat(256.0), wide).abs_diff_eq(square, 1e-3));
        assert!(logo_size(Vec2::splat(256.0), wide.yx()).abs_diff_eq(square, 1e-3));
        // A banner is held to 30% of the width, and stays a banner.
        let banner = logo_size(Vec2::new(2000.0, 100.0), wide);
        assert!((banner.x - 576.0).abs() < 1e-3);
        assert!((banner.x / banner.y - 20.0).abs() < 1e-3);
        // A file that is no picture is said, with its name.
        let error = read_logo(Path::new("no-such-logo.png")).unwrap_err();
        assert!(error.contains("no-such-logo.png"), "{error}");
    }

    #[test]
    fn sizes_parse() {
        assert_eq!(parse_size("1920x1080"), Ok((1920, 1080)));
        assert_eq!(parse_size(" 1280X720 "), Ok((1280, 720)));
        assert!(parse_size("1921x1080").is_err());
        assert!(parse_size("1920").is_err());
        assert!(parse_size("ax720").is_err());
    }
}

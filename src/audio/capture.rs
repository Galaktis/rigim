//! Capture: what the computer plays (loopback on the default output) or an input device. A
//! supervisor thread owns the stream, rebuilds it when the device changes or disappears, and
//! hands each new stream's ring to the analysis thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::log::{info, warn};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Data, ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig};

use super::{Feed, RING_SECONDS};

/// How often the supervisor checks that the default output is still the one captured.
const CHECK_EVERY: Duration = Duration::from_millis(500);
/// How long to wait before retrying when no stream could be opened.
const RETRY_AFTER: Duration = Duration::from_secs(2);

/// How often a failing supervisor looks whether it was asked to listen elsewhere.
const RETRY_STEP: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// What the default output device plays.
    Loopback,
    /// The default input device (the microphone, usually).
    DefaultInput,
    /// An input device whose name contains this (case-insensitive).
    Device(String),
}

impl Target {
    /// For the on-screen notice.
    pub fn label(&self) -> String {
        match self {
            Target::Loopback => "what the computer plays".into(),
            Target::DefaultInput => "the microphone".into(),
            Target::Device(name) => format!("input \"{name}\""),
        }
    }
}

/// What the capture listens to; the app changes it (key `I`) and the supervisor follows.
pub type SharedTarget = Arc<Mutex<Target>>;

pub fn spawn(target: SharedTarget, feeds: Sender<Feed>) -> Result<(), String> {
    std::thread::Builder::new()
        .name("rigim capture".into())
        .spawn(move || supervise(target, feeds))
        .map(|_| ())
        .map_err(|e| format!("cannot start the capture thread: {e}"))
}

fn current(shared: &SharedTarget) -> Target {
    shared.lock().map(|t| t.clone()).unwrap_or(Target::Loopback)
}

fn supervise(shared: SharedTarget, feeds: Sender<Feed>) {
    let host = cpal::default_host();
    let mut reported = false;
    loop {
        let target = current(&shared);
        match open(&host, &target) {
            Ok((stream, device, feed, broken)) => {
                info!(
                    "listening to {device} ({} Hz, {})",
                    feed.sample_rate,
                    match target {
                        Target::Loopback => "what it plays",
                        Target::DefaultInput | Target::Device(_) => "input",
                    }
                );
                reported = false;
                super::set_device_name(device.to_string());
                if feeds.send(feed).is_err() {
                    return; // The analysis thread is gone: the app is quitting.
                }
                if let Err(e) = stream.play() {
                    warn!("cannot start capture on {device}: {e}");
                }
                while !broken.load(Ordering::Relaxed)
                    && still_default(&host, &target, &device)
                    && current(&shared) == target
                {
                    std::thread::sleep(CHECK_EVERY);
                }
                drop(stream);
            }
            Err(e) => {
                if !reported {
                    warn!("{e}; retrying every {} s", RETRY_AFTER.as_secs());
                    reported = true;
                }
                // Wait, but switch at once if asked to listen elsewhere.
                let mut waited = Duration::ZERO;
                while waited < RETRY_AFTER && current(&shared) == target {
                    std::thread::sleep(RETRY_STEP);
                    waited += RETRY_STEP;
                }
                if current(&shared) != target {
                    reported = false;
                }
            }
        }
    }
}

/// False once the default output changed (headphones plugged in): time to follow it.
fn still_default(host: &cpal::Host, target: &Target, device: &cpal::Device) -> bool {
    match target {
        Target::Loopback => host.default_output_device().is_some_and(|d| d == *device),
        Target::DefaultInput => host.default_input_device().is_some_and(|d| d == *device),
        Target::Device(_) => true,
    }
}

type Opened = (cpal::Stream, cpal::Device, Feed, Arc<AtomicBool>);

fn open(host: &cpal::Host, target: &Target) -> Result<Opened, String> {
    let (device, supported) = match target {
        Target::Loopback => {
            let device = host
                .default_output_device()
                .ok_or("no audio output device")?;
            let config = device
                .default_output_config()
                .map_err(|e| format!("{device}: {e}"))?;
            (device, config)
        }
        Target::DefaultInput => {
            let device = host.default_input_device().ok_or("no audio input device")?;
            let config = device
                .default_input_config()
                .map_err(|e| format!("{device}: {e}"))?;
            (device, config)
        }
        Target::Device(name) => {
            let device = find_input(host, name)?;
            let config = device
                .default_input_config()
                .map_err(|e| format!("{device}: {e}"))?;
            (device, config)
        }
    };
    let config: StreamConfig = supported.config();
    let capacity = (config.sample_rate as f32 * RING_SECONDS) as usize;
    let (producer, consumer) = rtrb::RingBuffer::new(capacity);
    let broken = Arc::new(AtomicBool::new(false));
    let flag = broken.clone();
    let on_error = move |e: cpal::Error| {
        if matches!(
            e.kind(),
            ErrorKind::DeviceChanged | ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated
        ) {
            flag.store(true, Ordering::Relaxed);
        }
    };
    let channels = config.channels as usize;
    let format = supported.sample_format();
    let stream = build(&device, config, format, channels, producer, on_error).map_err(|e| {
        let hint = if cfg!(target_os = "macos") && matches!(target, Target::Loopback) {
            " (capturing what plays needs macOS 14.6 or later; on older systems, install a \
             virtual device such as BlackHole and use --device)"
        } else {
            ""
        };
        format!("cannot capture {device}: {e}{hint}")
    })?;
    let feed = Feed {
        samples: consumer,
        sample_rate: supported.sample_rate(),
        fresh: false,
        clean: matches!(target, Target::Loopback),
    };
    Ok((stream, device, feed, broken))
}

fn find_input(host: &cpal::Host, name: &str) -> Result<cpal::Device, String> {
    let wanted = name.to_lowercase();
    host.input_devices()
        .map_err(|e| e.to_string())?
        .find(|d| d.to_string().to_lowercase().contains(&wanted))
        .ok_or_else(|| format!("no input device matches \"{name}\" (see --list-devices)"))
}

/// Builds the stream for the device's own sample format; the callback mixes the channels.
fn build(
    device: &cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    channels: usize,
    mut producer: rtrb::Producer<super::MidSide>,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error> {
    device.build_input_stream_raw(
        config,
        format,
        move |data: &Data, _: &_| match format {
            SampleFormat::F32 => push_mono::<f32>(data, channels, &mut producer),
            SampleFormat::I16 => push_mono::<i16>(data, channels, &mut producer),
            SampleFormat::I32 => push_mono::<i32>(data, channels, &mut producer),
            SampleFormat::U16 => push_mono::<u16>(data, channels, &mut producer),
            SampleFormat::F64 => push_mono::<f64>(data, channels, &mut producer),
            SampleFormat::U8 => push_mono::<u8>(data, channels, &mut producer),
            SampleFormat::I8 => push_mono::<i8>(data, channels, &mut producer),
            _ => {}
        },
        on_error,
        None,
    )
}

/// The audio callback's whole job: average the channels (and take half of left minus right,
/// see `MidSide`), push. When the ring is full (the analysis stalled), samples are dropped:
/// the callback never waits.
fn push_mono<T>(data: &Data, channels: usize, producer: &mut rtrb::Producer<super::MidSide>)
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let Some(samples) = data.as_slice::<T>() else {
        return;
    };
    let scale = 1.0 / channels.max(1) as f32;
    for frame in samples.chunks_exact(channels.max(1)) {
        let mono: f32 = frame.iter().map(|&s| s.to_sample::<f32>()).sum::<f32>() * scale;
        let side = match frame {
            [left, right, ..] => (left.to_sample::<f32>() - right.to_sample::<f32>()) / 2.0,
            _ => 0.0,
        };
        if producer.push([mono, side]).is_err() {
            return;
        }
    }
}

/// `--list-devices`.
pub fn print_devices() {
    let host = cpal::default_host();
    let default_out = host.default_output_device().map(|d| d.to_string());
    let default_in = host.default_input_device().map(|d| d.to_string());
    let list =
        |devices: Result<Vec<cpal::Device>, cpal::Error>, default: &Option<String>| match devices {
            Ok(devices) => {
                for d in devices {
                    let name = d.to_string();
                    let mark = if Some(&name) == default.as_ref() {
                        " (default)"
                    } else {
                        ""
                    };
                    println!("  {name}{mark}");
                }
            }
            Err(e) => println!("  ({e})"),
        };
    println!("Outputs (rigim listens to the default one):");
    list(host.output_devices().map(|d| d.collect()), &default_out);
    println!("Inputs (--device <part of the name>):");
    list(host.input_devices().map(|d| d.collect()), &default_in);
}

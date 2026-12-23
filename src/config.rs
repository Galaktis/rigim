//! Command-line options.

use std::path::PathBuf;

const USAGE: &str = "\
Usage: rigim [options]

Listens to what the computer plays (or a microphone) and turns it into visuals.

Keys: arrows switch visualizations, Q cycles the quality, S the drawing size, F3 shows
performance, F11 toggles full screen, Esc quits. Visualization files reload as soon as they are saved.

Options:
  --file <path>      Play an audio file (mp3, flac, ogg, wav) and show its visuals
  --mute             With --file: analyse at real-time speed without playing
  --device <name>    Listen to this input device (part of its name) instead of the system output
  --latency <ms>     Hold the visuals back this much more, if they look ahead of the sound
                     (playing a file, the sound card's own delay is already made up for)
  --list-devices     Print the audio devices and quit
  --new <name>       Make a small visualization to start from, in the visualizations folder
                     (--visualizations, else ./visualizations), and quit
  --viz <name>       Start with this visualization (its folder or its name)
  --viz <a,b,c>      Show only these, in this order (the arrows and --cycle go through them)
  --cycle <seconds>  Move on to the next visualization every so often, or
  --cycle music      when the music moves on (a new section, a drop: 20 to 90 s apart)
  --visualizations <dir>
                     Look for visualizations there (default: ./visualizations, then next
                     to the executable)
  --fullscreen       Start full screen (F11 toggles)
  --window <WxH>     The window's size in real pixels (default: where and as large as it
                     was last time; 1280x720 times the display's scale the first time)
  --monitor <n>      Open on this screen (1 is the first), in its middle or full screen
  --tier <name>      Start on this quality: low, high (default) or ultra (Q cycles them)
  --scale <share>    Draw at this share of the window's size, 0.25 to 1, and stretch it
                     (a 4K screen on a small GPU), or auto: Rigim lowers the share when
                     frames get slow and raises it back when they are on time. Default:
                     auto; 1 for a bench, a screenshot or a recording. S cycles through
                     auto, 100%, 70% and 50%
  --flash-guard      Dim flashes that come more than a few times a second, where they
                     happen: fast flashing is a risk for photosensitive viewers (G toggles).
                     Off by default: it takes some punch off fast kicks
  --no-flash-guard   Let the picture flash as the music hits, whatever the settings say
  --settings <file>  Keep the settings in this file (default: settings.toml in your config
                     folder). What the keys change is found again at the next start; options
                     given here win; a bench, a screenshot and a recording ignore the file
  --vsync <on|off>   Wait for the screen before showing a frame (default: on; off for a
                     bench or a recording). Off shows frames sooner, with tearing, and
                     draws as many as the GPU can
  --pipelined <on|off>
                     Draw a frame while the next one is prepared. Default: off, so each
                     frame is shown about one frame sooner after the sound (on for a
                     recording, which only wants frames fast). On draws more frames per
                     second where the machine is the limit
  --bench            Run with --file (muted), print frame-time statistics and quit
  --bench-runs <n>   With --bench: measure the same span of the file n times and print the
                     medians too (single runs vary)
  --seconds <n>      Stop after n seconds (with --bench: how long each run lasts, its
                     3 s warm-up included)
  --dump-analysis    With --file: analyse it at full speed, print one line per second and a
                     summary of how the beat tracker held, quit
  --record <out.mp4> With --file: render the song's visuals to a video (frame-exact, the
                     song's audio included; needs ffmpeg on the PATH, else PNG frames).
                     The song is analysed whole first, so its beats are on time from the
                     first bar
  --one-pass         With --record: no first pass; the beats are guessed as the song goes,
                     as when Rigim listens live
  --title <text>     With --record: written in the video's bottom left corner (the song and
                     the artist, for instance), in place of the visualizations' names
  --logo <file.png>  With --record: this picture in the video's bottom right corner (a PNG;
                     its transparent parts stay clear)
  --fps <n>          Video frame rate (default 60)
  --size <WxH>       Video size (default 1920x1080)
  --screenshot <path.png>
                     Save screenshots at the --at times (seconds, default 10), then quit;
                     several times give path-<seconds>.png
  --at <seconds,...> When to take the screenshots
  --start-time <seconds>
                     For testing long sessions: start as if the first visualization had
                     already been shown this long
  -h, --help         Show this help";

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub file: Option<PathBuf>,
    pub mute: bool,
    /// None: as the settings say (on, without them).
    pub flash_guard: Option<bool>,
    pub settings: Option<PathBuf>,
    /// From the settings (no option): the sensitivity to start with, and whether to listen
    /// to the microphone when neither `--file` nor `--device` says what to listen to.
    pub sensitivity: f32,
    pub microphone: bool,
    pub device: Option<String>,
    pub list_devices: bool,
    pub new: Option<String>,
    /// None: each device's own, from the settings (0 without them).
    pub latency_ms: Option<f32>,
    pub fullscreen: bool,
    pub window: Option<(u32, u32)>,
    /// The screen to open on, counted from 1.
    pub monitor: Option<usize>,
    /// From the settings (no option): where the window was last time.
    pub place: Option<crate::settings::Place>,
    pub tier: Option<crate::viz::Tier>,
    pub scale: Option<crate::viz::ScaleMode>,
    pub viz: Option<String>,
    pub cycle: Option<crate::viz::Cycle>,
    pub visualizations: Option<PathBuf>,
    /// None: on, except for a bench or a recording.
    pub vsync: Option<bool>,
    /// None: off, except for a recording.
    pub pipelined: Option<bool>,
    pub bench: bool,
    pub bench_runs: u32,
    pub seconds: Option<f32>,
    pub dump_analysis: bool,
    pub record: Option<PathBuf>,
    pub one_pass: bool,
    pub title: Option<String>,
    pub logo: Option<PathBuf>,
    pub fps: u32,
    pub size: (u32, u32),
    pub screenshot: Option<PathBuf>,
    pub at: Vec<f32>,
    pub start_time: f64,
}

/// More bench runs than anyone waits for.
const MAX_BENCH_RUNS: u32 = 100;
/// More screens than a computer drives.
const MAX_MONITORS: usize = 64;
/// Video defaults: Full HD at 60 fps.
const DEFAULT_FPS: u32 = 60;
const DEFAULT_SIZE: (u32, u32) = (1920, 1080);

impl Default for Options {
    fn default() -> Self {
        Self {
            file: None,
            mute: false,
            flash_guard: None,
            settings: None,
            sensitivity: 1.0,
            microphone: false,
            device: None,
            list_devices: false,
            new: None,
            latency_ms: None,
            fullscreen: false,
            window: None,
            monitor: None,
            place: None,
            tier: None,
            scale: None,
            viz: None,
            cycle: None,
            visualizations: None,
            vsync: None,
            pipelined: None,
            bench: false,
            bench_runs: 1,
            seconds: None,
            dump_analysis: false,
            record: None,
            one_pass: false,
            title: None,
            logo: None,
            fps: DEFAULT_FPS,
            size: DEFAULT_SIZE,
            screenshot: None,
            at: Vec::new(),
            start_time: 0.0,
        }
    }
}

/// What the command line asks for: run, or print something and quit.
#[derive(Debug, PartialEq)]
pub enum Command {
    Run(Box<Options>),
    Help,
}

pub fn load() -> Result<Command, String> {
    parse(std::env::args().skip(1))
}

pub fn usage() -> &'static str {
    USAGE
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut options = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .ok_or_else(|| format!("{name} needs a value (see --help)"))
        };
        match arg.as_str() {
            "--file" => options.file = Some(PathBuf::from(value("--file")?)),
            "--mute" => options.mute = true,
            "--no-flash-guard" => options.flash_guard = Some(false),
            "--flash-guard" => options.flash_guard = Some(true),
            "--settings" => options.settings = Some(PathBuf::from(value("--settings")?)),
            "--device" => options.device = Some(value("--device")?),
            "--list-devices" => options.list_devices = true,
            "--new" => options.new = Some(value("--new")?),
            "--latency" => {
                let text = value("--latency")?;
                options.latency_ms = Some(
                    text.parse()
                        .ok()
                        .filter(|ms: &f32| (0.0..=1000.0).contains(ms))
                        .ok_or_else(|| {
                            format!("--latency: milliseconds from 0 to 1000, not \"{text}\"")
                        })?,
                )
            }
            "--fullscreen" => options.fullscreen = true,
            "--window" => options.window = Some(crate::record::parse_size(&value("--window")?)?),
            "--monitor" => {
                let text = value("--monitor")?;
                options.monitor = Some(
                    text.parse()
                        .ok()
                        .filter(|n| (1..=MAX_MONITORS).contains(n))
                        .ok_or_else(|| {
                            format!("--monitor: a screen's number, from 1, not \"{text}\"")
                        })?,
                )
            }
            "--tier" => {
                let text = value("--tier")?;
                options.tier = Some(
                    crate::viz::Tier::parse(&text)
                        .ok_or_else(|| format!("--tier: low, high or ultra, not \"{text}\""))?,
                )
            }
            "--scale" => {
                use crate::viz::{MAX_SCALE, MIN_SCALE, ScaleMode};
                let text = value("--scale")?;
                options.scale = Some(if text == "auto" {
                    ScaleMode::Auto
                } else {
                    text.parse()
                        .ok()
                        .filter(|s| (MIN_SCALE..=MAX_SCALE).contains(s))
                        .map(ScaleMode::Fixed)
                        .ok_or_else(|| {
                            format!(
                                "--scale: \"auto\" or a share from {MIN_SCALE} to {MAX_SCALE}, \
                                 not \"{text}\""
                            )
                        })?
                })
            }
            "--viz" => options.viz = Some(value("--viz")?),
            "--cycle" => {
                let text = value("--cycle")?;
                options.cycle = Some(if text == "music" {
                    crate::viz::Cycle::Music
                } else {
                    crate::viz::Cycle::Every(seconds("--cycle", &text)?)
                })
            }
            "--visualizations" => {
                options.visualizations = Some(PathBuf::from(value("--visualizations")?))
            }
            "--vsync" => options.vsync = Some(on_off("--vsync", &value("--vsync")?)?),
            "--pipelined" => {
                options.pipelined = Some(on_off("--pipelined", &value("--pipelined")?)?)
            }
            "--bench" => options.bench = true,
            "--bench-runs" => {
                let text = value("--bench-runs")?;
                options.bench_runs = text
                    .parse()
                    .ok()
                    .filter(|n| (1..=MAX_BENCH_RUNS).contains(n))
                    .ok_or_else(|| {
                        format!("--bench-runs: a count from 1 to {MAX_BENCH_RUNS}, not \"{text}\"")
                    })?
            }
            "--seconds" => options.seconds = Some(seconds("--seconds", &value("--seconds")?)?),
            "--dump-analysis" => options.dump_analysis = true,
            "--record" => options.record = Some(PathBuf::from(value("--record")?)),
            "--one-pass" => options.one_pass = true,
            "--title" => options.title = Some(value("--title")?),
            "--logo" => options.logo = Some(PathBuf::from(value("--logo")?)),
            "--fps" => {
                let text = value("--fps")?;
                options.fps = text
                    .parse()
                    .ok()
                    .filter(|f| (1..=240).contains(f))
                    .ok_or_else(|| format!("--fps: bad frame rate \"{text}\""))?
            }
            "--size" => options.size = crate::record::parse_size(&value("--size")?)?,
            "--screenshot" => options.screenshot = Some(PathBuf::from(value("--screenshot")?)),
            "--at" => {
                options.at = value("--at")?
                    .split(',')
                    .map(|t| {
                        t.trim()
                            .parse::<f32>()
                            .map_err(|_| format!("--at: bad time \"{t}\""))
                    })
                    .collect::<Result<_, _>>()?
            }
            "--start-time" => {
                options.start_time = seconds("--start-time", &value("--start-time")?)? as f64
            }
            "-h" | "--help" => return Ok(Command::Help),
            other => return Err(format!("unknown option {other} (see --help)")),
        }
    }
    if options.mute && options.file.is_none() {
        return Err("--mute only makes sense with --file".into());
    }
    if options.bench && options.file.is_none() {
        return Err("--bench needs --file, so runs are repeatable".into());
    }
    if options.bench_runs > 1 && !options.bench {
        return Err("--bench-runs goes with --bench".into());
    }
    let measured = options.bench || options.record.is_some() || options.screenshot.is_some();
    if measured && options.scale == Some(crate::viz::ScaleMode::Auto) {
        return Err(
            "--scale auto changes the picture's size as it goes: give a bench, a screenshot \
             or a recording a fixed share"
                .into(),
        );
    }
    if options.one_pass && options.record.is_none() {
        return Err("--one-pass goes with --record".into());
    }
    if options.title.is_some() && options.record.is_none() {
        return Err("--title goes with --record".into());
    }
    if options.logo.is_some() && options.record.is_none() {
        return Err("--logo goes with --record".into());
    }
    if options.record.is_some() {
        if options.file.is_none() {
            return Err("--record needs --file: a video of a song".into());
        }
        if options.bench || options.screenshot.is_some() || options.mute {
            return Err(
                "--record already renders offline: no --bench, --screenshot or --mute".into(),
            );
        }
    }
    if !options.at.is_empty() && options.screenshot.is_none() {
        return Err("--at goes with --screenshot".into());
    }
    if options.screenshot.is_some() && options.at.is_empty() {
        options.at = vec![10.0];
    }
    if options.dump_analysis && options.file.is_none() {
        return Err("--dump-analysis needs --file".into());
    }
    if options.file.is_some() && options.device.is_some() {
        return Err("--file and --device are two different inputs: pick one".into());
    }
    Ok(Command::Run(Box::new(options)))
}

/// `on` or `off`.
fn on_off(option: &str, text: &str) -> Result<bool, String> {
    match text {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("{option}: on or off, not \"{text}\"")),
    }
}

/// A positive number of seconds.
fn seconds(option: &str, text: &str) -> Result<f32, String> {
    text.parse()
        .ok()
        .filter(|s: &f32| *s > 0.0 && s.is_finite())
        .ok_or_else(|| format!("{option}: bad duration \"{text}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<Options, String> {
        match parse(args.iter().map(|a| a.to_string()))? {
            Command::Run(options) => Ok(*options),
            Command::Help => Err("help".into()),
        }
    }

    #[test]
    fn no_arguments_listen_to_the_system() {
        assert_eq!(run(&[]), Ok(Options::default()));
    }

    #[test]
    fn options_are_read() {
        let options = run(&["--file", "song.mp3", "--mute", "--fullscreen"]).unwrap();
        assert_eq!(options.file, Some(PathBuf::from("song.mp3")));
        assert!(options.mute && options.fullscreen);
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(run(&["--file"]).is_err());
        assert!(run(&["--mute"]).is_err());
        assert!(run(&["--bench"]).is_err());
        assert!(run(&["--wat"]).is_err());
        assert!(run(&["--file", "a.mp3", "--device", "mic"]).is_err());
    }

    #[test]
    fn screenshot_times_are_read() {
        let options = run(&["--screenshot", "a.png", "--at", "2, 5.5"]).unwrap();
        assert_eq!(options.at, vec![2.0, 5.5]);
        assert_eq!(run(&["--screenshot", "a.png"]).unwrap().at, vec![10.0]);
        assert!(run(&["--at", "3"]).is_err());
        assert!(run(&["--screenshot", "a.png", "--at", "x"]).is_err());
    }

    #[test]
    fn recording_needs_a_song() {
        let options = run(&["--file", "a.mp3", "--record", "a.mp4", "--size", "1280x720"]).unwrap();
        assert_eq!(options.size, (1280, 720));
        assert_eq!(options.fps, 60);
        assert!(run(&["--record", "a.mp4"]).is_err());
        assert!(run(&["--file", "a.mp3", "--one-pass"]).is_err());
        assert!(
            run(&["--file", "a.mp3", "--record", "a.mp4", "--one-pass"])
                .unwrap()
                .one_pass
        );
        assert!(run(&["--file", "a.mp3", "--title", "A song"]).is_err());
        assert_eq!(
            run(&["--file", "a.mp3", "--record", "a.mp4", "--title", "A song"])
                .unwrap()
                .title
                .as_deref(),
            Some("A song")
        );
        assert!(run(&["--file", "a.mp3", "--logo", "a.png"]).is_err());
        assert_eq!(
            run(&["--file", "a.mp3", "--record", "a.mp4", "--logo", "a.png"])
                .unwrap()
                .logo,
            Some(PathBuf::from("a.png"))
        );
        assert!(run(&["--file", "a.mp3", "--record", "a.mp4", "--bench"]).is_err());
        assert!(run(&["--fps", "0"]).is_err());
    }

    #[test]
    fn bench_runs_go_with_a_bench() {
        let options = run(&["--file", "a.mp3", "--bench", "--bench-runs", "5"]).unwrap();
        assert_eq!(options.bench_runs, 5);
        assert_eq!(run(&["--file", "a.mp3", "--bench"]).unwrap().bench_runs, 1);
        assert!(run(&["--file", "a.mp3", "--bench-runs", "5"]).is_err());
        assert!(run(&["--file", "a.mp3", "--bench", "--bench-runs", "0"]).is_err());
    }

    #[test]
    fn the_window_and_the_tier_are_read() {
        let options = run(&["--window", "1600x900", "--tier", "low"]).unwrap();
        assert_eq!(options.window, Some((1600, 900)));
        assert_eq!(options.tier, Some(crate::viz::Tier::Low));
        assert!(run(&["--tier", "best"]).is_err());
        assert!(run(&["--window", "big"]).is_err());
        assert_eq!(run(&["--monitor", "2"]).unwrap().monitor, Some(2));
        assert!(run(&["--monitor", "0"]).is_err());
        assert!(run(&["--monitor", "left"]).is_err());
    }

    #[test]
    fn the_render_scale_is_read() {
        use crate::viz::ScaleMode;
        assert_eq!(
            run(&["--scale", "0.7"]).unwrap().scale,
            Some(ScaleMode::Fixed(0.7))
        );
        assert_eq!(
            run(&["--scale", "auto"]).unwrap().scale,
            Some(ScaleMode::Auto)
        );
        assert_eq!(run(&[]).unwrap().scale, None);
        assert!(run(&["--scale", "0.1"]).is_err());
        assert!(run(&["--scale", "2"]).is_err());
        // A measure needs a size that stays put.
        assert!(run(&["--file", "a.mp3", "--bench", "--scale", "auto"]).is_err());
        assert!(run(&["--file", "a.mp3", "--bench", "--scale", "0.5"]).is_ok());
    }

    #[test]
    fn how_frames_reach_the_screen_is_read() {
        let options = run(&[]).unwrap();
        assert_eq!((options.vsync, options.pipelined), (None, None));
        let options = run(&["--vsync", "off", "--pipelined", "off"]).unwrap();
        assert_eq!(
            (options.vsync, options.pipelined),
            (Some(false), Some(false))
        );
        assert_eq!(run(&["--vsync", "on"]).unwrap().vsync, Some(true));
        assert!(run(&["--vsync", "maybe"]).is_err());
        assert!(run(&["--pipelined"]).is_err());
    }

    #[test]
    fn help_wins() {
        assert_eq!(parse(["--help".to_string()]), Ok(Command::Help));
    }
}

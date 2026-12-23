//! A visualizer gets no key or mouse input for hours: without this the system dims the
//! screen, starts its screensaver or goes to sleep in the middle of a song. So the display is
//! kept awake while music plays (and let go after a while of silence, so a paused player
//! still lets the machine sleep), and the pointer hides when it rests over the picture.

use bevy::prelude::*;
use bevy::window::{CursorOptions, PrimaryWindow};

use crate::audio::Audio;

/// After this much silence the system may sleep again.
const LET_GO_AFTER_SILENCE_SECONDS: f32 = 120.0;
/// The pointer hides after resting this long, and comes back as soon as it moves.
const POINTER_REST_SECONDS: f32 = 2.0;

pub struct AwakePlugin;

impl Plugin for AwakePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Awake {
            silent_for: 0.0,
            keeper: Keeper::new(),
        })
        .add_systems(Update, (keep_awake, hide_resting_pointer));
    }
}

#[derive(Resource)]
struct Awake {
    silent_for: f32,
    keeper: Keeper,
}

/// Whether the display should be kept awake after `silent_for` seconds of silence.
fn wanted(silent_for: f32) -> bool {
    silent_for < LET_GO_AFTER_SILENCE_SECONDS
}

fn keep_awake(time: Res<Time<Real>>, audio: Res<Audio>, mut awake: ResMut<Awake>) {
    let awake = &mut *awake;
    awake.silent_for = if audio.snapshot.features.silent {
        awake.silent_for + time.delta_secs()
    } else {
        0.0
    };
    // An offline render must not be put to sleep either, however quiet the song.
    awake.keeper.set(audio.offline || wanted(awake.silent_for));
}

fn hide_resting_pointer(
    time: Res<Time<Real>>,
    mut moved: MessageReader<bevy::window::CursorMoved>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut rest: Local<f32>,
    mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>,
) {
    let active = moved.read().count() > 0 || buttons.get_pressed().next().is_some();
    *rest = if active {
        0.0
    } else {
        *rest + time.delta_secs()
    };
    let visible = *rest < POINTER_REST_SECONDS;
    // Written only on a change: a write is sent to the window system.
    if cursor.visible != visible {
        cursor.visible = visible;
    }
}

/// Asks the system to keep the display on, or lets it go. Each system has its own way; none
/// needs a dependency.
struct Keeper {
    awake: bool,
    #[cfg(windows)]
    requests: std::sync::mpsc::Sender<bool>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    helper: Option<std::process::Child>,
}

impl Keeper {
    fn set(&mut self, awake: bool) {
        if self.awake != awake {
            self.awake = awake;
            self.apply(awake);
            info!(
                "{}",
                if awake {
                    "keeping the display awake"
                } else {
                    "silence: the display may sleep"
                }
            );
        }
    }
}

#[cfg(windows)]
mod windows {
    /// Keep what was asked until the next call.
    pub const ES_CONTINUOUS: u32 = 0x8000_0000;
    /// The display stays on (and so the system stays awake).
    pub const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn SetThreadExecutionState(flags: u32) -> u32;
    }
}

#[cfg(windows)]
impl Keeper {
    /// Windows keeps the request per thread, and Bevy's systems hop between threads: one
    /// thread of our own makes every call. The request ends with it.
    fn new() -> Self {
        let (requests, wanted) = std::sync::mpsc::channel::<bool>();
        let spawned = std::thread::Builder::new()
            .name("rigim awake".into())
            .spawn(move || {
                for awake in wanted {
                    let display = if awake {
                        windows::ES_DISPLAY_REQUIRED
                    } else {
                        0
                    };
                    let flags = windows::ES_CONTINUOUS | display;
                    // SAFETY: a plain system call taking flags; no pointer, no invariant.
                    // It returns the previous state, or 0 when it fails.
                    if unsafe { windows::SetThreadExecutionState(flags) } == 0 {
                        warn!("the system refused to keep the display awake");
                    }
                }
            });
        if let Err(e) = spawned {
            warn!("cannot keep the display awake: {e}");
        }
        Self {
            awake: false,
            requests,
        }
    }

    fn apply(&mut self, awake: bool) {
        let _ = self.requests.send(awake);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl Keeper {
    fn new() -> Self {
        Self {
            awake: false,
            helper: None,
        }
    }

    /// A helper process holds the request for as long as it lives: `caffeinate` on macOS
    /// (it quits with us: `-w`), `systemd-inhibit` on Linux.
    fn apply(&mut self, awake: bool) {
        if let Some(mut helper) = self.helper.take() {
            let _ = helper.kill();
            let _ = helper.wait();
        }
        if !awake {
            return;
        }
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = std::process::Command::new("caffeinate");
            command.args(["-d", "-w", &std::process::id().to_string()]);
            command
        };
        #[cfg(target_os = "linux")]
        let mut command = {
            let mut command = std::process::Command::new("systemd-inhibit");
            command.args([
                "--what=idle",
                "--who=Rigim",
                "--why=Music is playing",
                "sleep",
                "infinity",
            ]);
            command
        };
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        match command.spawn() {
            Ok(helper) => self.helper = Some(helper),
            Err(e) => warn!("cannot keep the display awake: {e}"),
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl Drop for Keeper {
    fn drop(&mut self) {
        self.apply(false);
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
impl Keeper {
    fn new() -> Self {
        Self { awake: false }
    }

    fn apply(&mut self, _awake: bool) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_display_is_let_go_after_two_minutes_of_silence() {
        assert!(wanted(0.0));
        assert!(wanted(119.0));
        assert!(!wanted(120.0));
    }
}

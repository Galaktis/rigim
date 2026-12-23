//! `--screenshot`: saves the window at given times, then quits (for checking visuals without
//! looking at the screen, and for docs).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};

pub struct ShotsPlugin {
    pub path: PathBuf,
    pub at: Vec<f32>,
}

#[derive(Resource)]
struct Shots {
    files: Vec<(f32, PathBuf)>,
    next: usize,
    /// Screenshots saved so far (they are written asynchronously).
    saved: Arc<AtomicUsize>,
}

impl Plugin for ShotsPlugin {
    fn build(&self, app: &mut App) {
        let mut at = self.at.clone();
        at.sort_by(f32::total_cmp);
        let files = at
            .iter()
            .map(|&t| {
                let path = if at.len() == 1 {
                    self.path.clone()
                } else {
                    let stem = self.path.file_stem().unwrap_or_default().to_string_lossy();
                    self.path.with_file_name(format!("{stem}-{t}.png"))
                };
                (t, path)
            })
            .collect();
        app.insert_resource(Shots {
            files,
            next: 0,
            saved: Arc::default(),
        })
        .add_systems(Update, take);
    }
}

fn take(
    time: Res<Time<Real>>,
    mut shots: ResMut<Shots>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    if shots.saved.load(Ordering::Relaxed) == shots.files.len() {
        exit.write(AppExit::Success);
        return;
    }
    let Some((at, path)) = shots.files.get(shots.next).cloned() else {
        return;
    };
    if time.elapsed_secs() < at {
        return;
    }
    shots.next += 1;
    let saved = shots.saved.clone();
    let printed = path.display().to_string();
    commands
        .spawn(Screenshot::primary_window())
        .observe(save_to_disk(path))
        .observe(move |_: On<ScreenshotCaptured>| {
            println!("screenshot: {printed}");
            saved.fetch_add(1, Ordering::Relaxed);
        });
}

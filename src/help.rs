//! `H`: the keys, in a panel over the visuals; a hint says so for a few seconds at start.

use bevy::input::keyboard::Key;
use bevy::prelude::*;
use bevy::text::{FontCx, GenericFontFamily};

/// Whether the key that types `letter` was just pressed. Letters go by what the key says,
/// not by where it sits: `KeyCode` is a place on the keyboard, and on an AZERTY layout the
/// place of Q types A (pressing "Q" for the quality did nothing there).
pub fn letter_pressed(keys: &ButtonInput<Key>, letter: char) -> bool {
    keys.get_just_pressed().any(|key| match key {
        Key::Character(typed) => {
            let mut typed = typed.chars();
            typed
                .next()
                .is_some_and(|c| c.eq_ignore_ascii_case(&letter))
                && typed.next().is_none()
        }
        _ => false,
    })
}

/// The hint fades out over this long.
const HINT_SECONDS: f32 = 6.0;

const KEYS: &[(&str, &str)] = &[
    ("← →", "previous / next visualization"),
    ("F11", "full screen"),
    ("↑ ↓", "more / less sensitive to the music"),
    ("I", "input: what the computer plays, the microphone"),
    (
        "[ ]",
        "hold the visuals back less / more (sound that comes late: Bluetooth)",
    ),
    ("Q", "quality: low, high, ultra"),
    ("S", "drawing size: auto, 100%, 70%, 50% of the window"),
    (
        "G",
        "flash guard: on (flashes limited to a few a second), off",
    ),
    ("F3", "performance and beat tracking"),
    ("H", "this help"),
    ("Esc", "quit"),
];

/// A short message at the top of the screen (a setting just changed), fading out.
#[derive(Resource, Default)]
pub struct Notice {
    text: String,
    since: f32,
    changed: bool,
}

impl Notice {
    pub fn show(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.since = 0.0;
        self.changed = true;
    }
}

/// A notice shows this long, fading at the end.
const NOTICE_SECONDS: f32 = 2.5;

pub struct HelpPlugin {
    /// Show the "H: keys" hint at start. Not in a recording or a screenshot: everything on
    /// screen goes into the picture.
    pub hint: bool,
}

impl Plugin for HelpPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Notice>()
            .insert_resource(ShowHint(self.hint))
            .add_systems(Last, keep_the_system_font)
            .add_systems(Startup, spawn)
            .add_systems(Update, (toggle, fade_hint, show_notice));
    }
}

#[derive(Resource)]
struct ShowHint(bool);

/// Rigim's texts (names, notices, the keys) use the system's sans-serif font, for the
/// accents the built-in one lacks. Bevy forgets a system font's file two frames after it was
/// last used, loads it again the next time a text changes, and takes the reloaded file for a
/// new font: a new glyph atlas each time, never freed (a megabyte per switch of
/// visualization, seen while cycling). Asking for the file every frame keeps it loaded, so
/// it stays the one font it is.
fn keep_the_system_font(mut fonts: ResMut<FontCx>) {
    let context = &mut fonts.context;
    // (A generic family names a few families at most; no allocation here.)
    let mut families = [None; 4];
    let named = context
        .collection
        .generic_families(GenericFontFamily::SansSerif.into());
    for (slot, family) in families.iter_mut().zip(named) {
        *slot = Some(family);
    }
    for family in families.into_iter().flatten() {
        if let Some(family) = context.collection.family(family)
            && let Some(font) = family.default_font()
        {
            let _ = font.load(Some(&mut context.source_cache));
        }
    }
}

#[derive(Component)]
struct NoticeText;

fn show_notice(
    time: Res<Time<Real>>,
    mut notice: ResMut<Notice>,
    mut text: Single<(&mut Text, &mut TextColor), With<NoticeText>>,
) {
    notice.since += time.delta_secs();
    let (label, color) = &mut *text;
    if notice.changed {
        notice.changed = false;
        label.0 = notice.text.clone();
    }
    let left = if notice.text.is_empty() {
        0.0
    } else {
        (NOTICE_SECONDS - notice.since).clamp(0.0, 1.0)
    };
    color.0.set_alpha(left * 0.9);
}

#[derive(Component)]
struct Panel;

#[derive(Component)]
struct Hint;

pub fn font(size: f32) -> TextFont {
    TextFont {
        font: FontSource::Generic(GenericFontFamily::SansSerif),
        font_size: FontSize::Px(size),
        ..default()
    }
}

fn spawn(mut commands: Commands, hint: Res<ShowHint>) {
    let text = KEYS
        .iter()
        .map(|(key, what)| format!("{key}  —  {what}"))
        .collect::<Vec<_>>()
        .join("\n");
    commands.spawn((
        Text::new(format!("Rigim\n\n{text}")),
        font(20.0),
        TextColor(Color::srgb(0.9, 0.86, 0.76)),
        // Under the `F3` overlay, which sits in the same corner.
        Node {
            position_type: PositionType::Absolute,
            top: px(110),
            right: px(32),
            padding: px(24).all(),
            ..default()
        },
        BackgroundColor(Color::srgba(0.02, 0.02, 0.05, 0.8)),
        Visibility::Hidden,
        Panel,
    ));
    commands.spawn((
        Text::new(""),
        font(20.0),
        TextColor(Color::srgba(0.9, 0.86, 0.76, 0.0)),
        Node {
            position_type: PositionType::Absolute,
            top: px(24),
            left: px(24),
            ..default()
        },
        NoticeText,
    ));
    commands.spawn((
        Text::new(if hint.0 { "H: keys" } else { "" }),
        font(16.0),
        TextColor(Color::srgba(0.85, 0.8, 0.7, 0.0)),
        Node {
            position_type: PositionType::Absolute,
            bottom: px(16),
            right: px(16),
            ..default()
        },
        Hint,
    ));
}

fn toggle(keys: Res<ButtonInput<Key>>, mut panel: Single<&mut Visibility, With<Panel>>) {
    if letter_pressed(&keys, 'h') {
        **panel = match **panel {
            Visibility::Hidden => Visibility::Visible,
            _ => Visibility::Hidden,
        };
    }
}

fn fade_hint(time: Res<Time<Real>>, mut hint: Single<&mut TextColor, With<Hint>>) {
    let t = time.elapsed_secs() / HINT_SECONDS;
    let alpha = if t < 1.0 {
        0.8 * (1.0 - t.powi(4))
    } else {
        0.0
    };
    // Written only while it changes: a write makes Bevy lay the text out again.
    if hint.0.alpha() != alpha {
        hint.0.set_alpha(alpha);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_go_by_what_the_key_types() {
        let mut keys = ButtonInput::<Key>::default();
        keys.press(Key::Character("Q".into()));
        assert!(letter_pressed(&keys, 'q'));
        assert!(!letter_pressed(&keys, 'a'));
        keys.clear();
        // Held, not just pressed; and other keys are not letters.
        assert!(!letter_pressed(&keys, 'q'));
        keys.press(Key::Enter);
        assert!(!letter_pressed(&keys, 'e'));
    }
}

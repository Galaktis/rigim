// Shared by the simulation and the draw: which figure a grain belongs to, the regions, the
// turn of the figures, the snare's ring and the drifting colors.

const GROUP_CRYSTAL: u32 = 0u;
const GROUP_SHELL: u32 = 1u;
const GROUP_SKIN: u32 = 2u;

const R_CRYSTAL: f32 = 1.35;
const R_SHELL_IN: f32 = 1.6;
const R_SHELL_OUT: f32 = 2.55;
const R_SKIN: f32 = 2.9;

// Tilt of the inner crystal's spin axis, and how it turns against the shell.
const CRYSTAL_TILT: f32 = 0.45;
const CRYSTAL_TURN: f32 = -0.7;

// The snare's ring: speed outward (units/s), thickness, and how fast it fades (1/s).
const RING_SPEED: f32 = 5.0;
const RING_WIDTH: f32 = 0.3;
const RING_FADE: f32 = 2.0;

// How far each figure's hue wanders from its voice's color (radians): with the voice's pitch,
// with the slow drift of the song, and from the center outward.
const HUE_PITCH: f32 = 1.2;
const HUE_DRIFT: f32 = 0.8;
const HUE_DEPTH: f32 = 0.6;

/// Which figure grain `i` belongs to: 40% crystal, 35% shell, 25% skin.
fn group_of(i: u32) -> u32 {
    let h = hash(i * 2654435761u + 17u);
    if h < 0.4 {
        return GROUP_CRYSTAL;
    }
    return select(GROUP_SKIN, GROUP_SHELL, h < 0.75);
}

/// From the crystal's frame to the world: the shell and skin turn about the vertical with the
/// bass line, the inner crystal the other way about a tilted axis.
fn to_world(v: vec3<f32>, group: u32) -> vec3<f32> {
    let angle = params.spin;
    if group == GROUP_CRYSTAL {
        return turn_x(turn_y(turn_x(v, -CRYSTAL_TILT), angle * CRYSTAL_TURN), CRYSTAL_TILT);
    }
    return turn_y(v, angle);
}

/// The snare's ring at distance `r` from the center: 1 on its crest, fading as it travels.
fn snare_ring(r: f32) -> f32 {
    let s = voice(SNARE);
    let off = (r - s.w * RING_SPEED) / RING_WIDTH;
    return exp(-off * off) * exp(-s.w * RING_FADE);
}

/// Turns a color's hue by `angle` (about the grey axis), keeping its brightness.
fn hue_turn(c: vec3<f32>, angle: f32) -> vec3<f32> {
    let k = vec3<f32>(0.57735);
    let cs = cos(angle);
    return max(c * cs + cross(k, c) * sin(angle) + k * dot(k, c) * (1.0 - cs), vec3<f32>(0.0));
}

/// A figure's color: its voice's color, its hue moved by the voice's pitch, the song's slow
/// drift and the depth in the crystal (`depth` 0 at the center, 1 at the skin).
fn figure_color(v: u32, pitch: f32, phase: f32, depth: f32) -> vec3<f32> {
    let turn = (pitch - 0.5) * HUE_PITCH
        + sin(params.hue_drift + phase) * HUE_DRIFT
        + (depth - 0.5) * HUE_DEPTH;
    return hue_turn(voice_color(v), turn);
}

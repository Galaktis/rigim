// Shared by every shader of Gilgamesh: the tablet's geometry.

// (Moments are carved `clocks.moment.rate` times a second: see visualization.toml.)
// Wall length carved per second, the radius of the first turn, the gap between turns.
const SPEED: f32 = 0.4;
const R0: f32 = 1.6;
const GAP: f32 = 1.3;
// Wall height: a voice sits at `voice_x * HEIGHT`.
const HEIGHT: f32 = 3.0;
// After the ring of moments: the present blade's points, one star per voice, the director.
const BLADE: u32 = 64u;
const STARS: u32 = 5u;
const EXTRA: u32 = BLADE + STARS + 1u;

// The angle `s` along the spiral (constant speed along an Archimedean spiral).
fn theta_at(s: f32) -> f32 {
    return (-R0 + sqrt(R0 * R0 + 2.0 * GAP * max(s, 0.0) / TAU)) * TAU / GAP;
}

// The point of the wall's foot `s` along the spiral.
fn spiral(s: f32) -> vec3<f32> {
    let th = theta_at(s);
    let r = R0 + GAP * th / TAU;
    return vec3<f32>(cos(th) * r, 0.0, sin(th) * r);
}

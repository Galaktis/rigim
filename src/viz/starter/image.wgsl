// A ring that takes the shape of the spectrum and swells on the beat. Change a number, save,
// and look: a mistake is shown on screen with its line, and the last version keeps running.

// The color of the picture at `uv` (0..1 across and up).
fn image(uv: vec2<f32>) -> vec4<f32> {
    // From the middle, as round on a wide picture as on a square one.
    let p = (uv - 0.5) * vec2<f32>(aspect(), 1.0);
    // Round the ring from the right: the bass, then up to the treble on the left, the same
    // above and below.
    let x = abs(atan2(p.y, p.x)) / PI;
    let radius = 0.22 + 0.16 * band(x) + 0.03 * params.pulse;
    let distance = abs(length(p) - radius);
    // A thin bright line with a little light round it.
    let near = 0.006 / (distance + 0.006);
    let glow = near * near * 1.5 + near * 0.15;
    let color = mix(vec3<f32>(1.0, 0.55, 0.2), vec3<f32>(0.3, 0.6, 1.0), x);
    let night = vec3<f32>(0.01, 0.012, 0.03);
    return vec4<f32>(night + color * glow * (0.4 + frame.level), 1.0);
}

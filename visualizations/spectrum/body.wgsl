// Each bar's body: dark glass in its color, hiding the bars behind it; brighter toward its
// top, its roof lit. The outlines of bars.wgsl are drawn after, in front of or behind the
// bodies by their depth. Same particles as bars.wgsl (the same simulation runs for both).

const COLOR_TURN_SECONDS: f32 = 150.0;
// The body sits just inside its outline, so the outline's lines are never behind it.
const INSIDE: f32 = 0.97;

fn solid(p: Particle, i: u32) -> Solid {
    let h = p.data.x;
    if p.data.z > 0.5 || h < 0.01 {
        return Solid(vec3<f32>(0.0), vec3<f32>(0.0), NO_TURN, vec4<f32>(0.0));
    }
    let age = p.velocity.x;
    let half = p.velocity.y * 0.36 * INSIDE;
    let level = p.color.w;
    let fade = exp(-age * 0.08) * (1.0 - smoothstep(f32(ROWS) - 6.0, f32(ROWS), age));
    let now = exp(-age * 0.8);
    let light = (0.22 + level * level * 1.3) * fade * (1.0 + now * (1.2 + params.pulse * 2.0 - frame.windup * 0.6))
        * (1.0 + params.rise * 0.5 + params.drop * 1.5 + params.chord * 0.25);
    let color = hue_shift(p.color.rgb, frame.time / COLOR_TURN_SECONDS + frame.key_hue) * light;
    return Solid(p.position.xyz + vec3<f32>(0.0, h * 0.495, 0.0), vec3<f32>(half, h * 0.495, half),
        NO_TURN, vec4<f32>(color, 1.0));
}

fn shade(f: SolidFragment) -> vec4<f32> {
    if f.normal.y > 0.5 {
        // The roof: the bar's own light.
        return vec4<f32>(f.color.rgb * 0.45, 1.0);
    }
    // The walls: dark at the foot, glowing toward the top; the two directions lit differently
    // so the boxes read as boxes.
    let side = 0.55 + 0.45 * abs(f.normal.x);
    let up = f.local.y * 0.5 + 0.5;
    return vec4<f32>(f.color.rgb * (0.03 + 0.22 * up * up) * side, 1.0);
}

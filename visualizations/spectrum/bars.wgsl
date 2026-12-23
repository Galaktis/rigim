// Each bar in outline: its four vertical edges (k = 0..3) and the four edges of its top
// (k = 4..7). Glass: only the edges glow, so the bars behind show through.

// Line half-width: thin enough that the engine draws one-pixel lines.
const LINE: f32 = 0.001;
// A full turn of the color wheel takes this long.
const COLOR_TURN_SECONDS: f32 = 150.0;

fn streak(p: Particle, i: u32, k: u32) -> Streak {
    let h = p.data.x;
    if p.data.z > 0.5 || h < 0.01 {
        return NO_STREAK;
    }
    let age = p.velocity.x;
    let half = p.velocity.y * 0.36;
    let base = p.position.xyz;
    let level = p.color.w;
    // Fades back in time, and in at the very back so rows don't pop.
    let fade = exp(-age * 0.08) * (1.0 - smoothstep(f32(ROWS) - 6.0, f32(ROWS), age));
    // The front row is now: brighter, and flaring on beats.
    let now = exp(-age * 0.8);
    // Kept mostly under the bloom's threshold: crisp lines, not haze. Only the front row and the
    // loudest bars glow.
    // (The front row dims over the instants before each beat, so the flare is seen coming.)
    let light = (0.22 + level * level * 1.3) * fade * (1.0 + now * (1.2 + params.pulse * 2.0 - frame.windup * 0.6))
        * (1.0 + params.rise * 0.5 + params.drop * 1.5 + params.chord * 0.25);
    // The colors turn slowly round the wheel, so the field never looks the same for long,
    // and with the key: a change of key turns the whole palette (a fifth away, a little).
    let color = hue_shift(p.color.rgb, frame.time / COLOR_TURN_SECONDS + frame.key_hue) * light;
    if k < 4u {
        let c = box_corner(k) * half;
        let bottom = base + vec3<f32>(c.x, 0.0, c.y);
        // Vertical edges: dark at the foot, lit toward the top (flag 2: `shade` ramps them).
        return Streak(bottom, bottom + vec3<f32>(0.0, h, 0.0), LINE, vec4<f32>(color * 0.8, 2.0));
    }
    let a = box_corner(k - 4u) * half;
    let b = box_corner((k - 3u) % 4u) * half;
    let top = base + vec3<f32>(0.0, h, 0.0);
    return Streak(top + vec3<f32>(a.x, 0.0, a.y), top + vec3<f32>(b.x, 0.0, b.y), LINE, vec4<f32>(color * 1.6, 1.0));
}

fn shade(f: StreakFragment) -> vec4<f32> {
    // A hard-edged line, antialiased over its last pixel only.
    let edge = 1.0 - smoothstep(0.5, 1.0, abs(f.uv.y));
    var ramp = 1.0;
    if f.flag > 1.5 {
        ramp = f.uv.x * f.uv.x;
    }
    return vec4<f32>(f.color.rgb * edge * ramp, 1.0);
}

// Three marks per moment: the thread back to the voice's moment before (k = 0), a rung to the
// voice below on beats (k = 1), and a star as big as the voice is loud, flaring on hits
// (k = 2). Everything fades within seconds.

const FADE_SECONDS: f32 = 1.8;
// A voice quieter than this draws no thread.
const QUIET: f32 = 0.12;

fn alive(p: Particle) -> bool {
    return p.position.w > 0.0 && p.data.z < 0.5;
}

fn streak(p: Particle, i: u32, k: u32) -> Streak {
    if !alive(p) {
        return NO_STREAK;
    }
    let moments = arrayLength(&particles) / VOICE_COUNT;
    let ring = moments * VOICE_COUNT;
    if i >= ring {
        return NO_STREAK;
    }
    let v = u32(p.color.x);
    let level = p.color.y;
    let hit = p.color.z;
    // How long ago this moment was dropped: its place in the ring says it exactly.
    let ticks = ring_age(clocks.moment, i / VOICE_COUNT, moments);
    let age = (f32(ticks) + clocks.moment.fract) / clocks.moment.rate;
    let fade = exp(-age / FADE_SECONDS);
    let color = voice_color(v);
    if k == 2u {
        // A star as big as the voice is loud, flaring on its hits; flag 2 = round.
        if level < QUIET && hit < 0.3 {
            return NO_STREAK;
        }
        let size = 0.004 + level * level * 0.04 + hit * 0.035;
        let light = (0.25 + level * 0.8 + hit * 2.5) * fade;
        return Streak(p.position.xyz, p.position.xyz, size, vec4<f32>(color * light, 2.0));
    }
    // The other end: this voice's previous moment, or the voice below at this moment.
    var j = (i + ring - VOICE_COUNT) % ring;
    if k == 1u {
        if v == 0u {
            return NO_STREAK;
        }
        j = i - 1u;
    }
    let q = particles[j];
    // Only to a living moment of the same instant (rung) or the one just before (thread): the
    // ring's oldest moment has the newest as its neighbour, not its predecessor.
    if !alive(q) || (k == 0u && ticks + 1u >= moments) {
        return NO_STREAK;
    }
    let other = q.color.y;
    if min(level, other) < QUIET {
        return NO_STREAK;
    }
    if k == 1u {
        // Rungs: voices sounding together are tied, faintly all the time, brightly on beats
        // (a web, as the song's structure in space).
        let beat = p.color.w;
        let both = min(level, other);
        if both < 0.35 && beat < 0.7 {
            return NO_STREAK;
        }
        let mixed = mix(color, voice_color(v - 1u), 0.5);
        let light = 0.12 * both + beat * 0.35;
        return Streak(p.position.xyz, q.position.xyz, 0.0015, vec4<f32>(mixed * light * fade, 1.0));
    }
    let strength = 0.25 + min(level, other) * 1.1;
    return Streak(p.position.xyz, q.position.xyz, 0.004, vec4<f32>(color * strength * fade, 1.0));
}

fn shade(f: StreakFragment) -> vec4<f32> {
    if f.flag > 1.5 {
        let d = vec2<f32>(f.uv.x * 2.0 - 1.0, f.uv.y);
        let r = dot(d, d);
        if r >= 1.0 {
            discard;
        }
        let core = exp(-r * 6.0);
        return vec4<f32>(f.color.rgb * (core * 2.0 + (1.0 - r) * 0.3), 1.0);
    }
    let edge = 1.0 - f.uv.y * f.uv.y;
    return vec4<f32>(f.color.rgb * edge * edge, 1.0);
}

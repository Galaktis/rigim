// Each point draws two lines: round its ring, to the next point (k = 0), and down the
// tunnel, to the same point of the ring before (k = 1). The rings are the wave; the threads
// between them only hint at the tube.

// The rings fade with distance; the last ones fade out so they don't pop.
const FADE: f32 = 0.03;
// How fast the beat's wave of light runs down the tunnel, in rings per second.
const PULSE_SPEED: f32 = 60.0;

fn streak(p: Particle, i: u32, k: u32) -> Streak {
    if p.position.w < 0.5 || p.data.w > 0.5 {
        return NO_STREAK;
    }
    let point = i % AROUND;
    let ring = i / AROUND;
    var j = ring * AROUND + (point + 1u) % AROUND;
    if k == 1u {
        j = ((ring + RINGS - 1u) % RINGS) * AROUND + point;
    }
    let q = particles[j];
    let age = p.velocity.x;
    // Not across the seam between the newest ring and the oldest, nor to a silent ring.
    if q.position.w < 0.5 || q.data.w > 0.5 || (k == 1u && q.velocity.x < age) {
        return NO_STREAK;
    }
    let fade = exp(-age * FADE) * (1.0 - smoothstep(f32(RINGS) - 12.0, f32(RINGS), age));
    // The mouth ring is the wave now: the brightest, flaring on the kick.
    let now = exp(-age * 0.6);
    // The beat's light runs down the tunnel from the mouth.
    let travelled = frame.beat_phase * 60.0 / max(frame.bpm, 60.0) * PULSE_SPEED;
    let off = age - travelled;
    let sure = smoothstep(0.2, 0.5, frame.confidence);
    let wave_light = exp(-off * off * 0.02) * (1.0 - frame.beat_phase) * sure + params.pulse * now;
    let loud = p.data.y;
    let light = (0.08 + loud * 0.45 + p.data.z * 0.9) * fade
        + now * (0.3 + params.kick * 2.5)
        + wave_light * 0.5 * fade;
    let color = mix(p.color.rgb, vec3<f32>(1.0, 0.95, 0.9), now * 0.15 + params.kick * now * 0.4);
    if k == 0u {
        return Streak(p.position.xyz, q.position.xyz, 0.006, vec4<f32>(color * light, 1.0));
    }
    return Streak(p.position.xyz, q.position.xyz, 0.002, vec4<f32>(color * light * 0.14, 1.0));
}

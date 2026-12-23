// One particle per point of a ring; the rings are a ring buffer through time. The ring whose
// turn it is takes the waveform now, bent round a circle; every ring's distance down the
// tunnel comes from its age, so the tube flows away without moving data.

// A ring's radius for a silent wave, how much the song's loudness widens it, and how far a
// full-scale sample pushes a point in or out.
const RADIUS: f32 = 1.4;
const SWELL: f32 = 0.55;
const REACH: f32 = 0.85;
// Just before a kick that is due, the mouth draws in by this much.
const GATHER: f32 = 0.12;

// The color of the voices sounding now: mostly the loudest one's (a mix of all five is
// grey), a little of the others; a quiet moment is a dim grey-blue.
fn sounding() -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    var most = 0.0;
    var leader = vec3<f32>(0.0);
    for (var v = 0u; v < VOICE_COUNT; v++) {
        let s = voice(v);
        let w = s.x * s.x + s.y * 1.5;
        sum += voice_color(v) * w;
        weight += w;
        if w > most {
            most = w;
            leader = voice_color(v);
        }
    }
    let quiet = vec3<f32>(0.25, 0.3, 0.45);
    let color = mix(sum / max(weight, 1e-4), leader, 0.75);
    return mix(quiet, color, smoothstep(0.0, 0.25, weight));
}

// The waveform at `x`, a little smoothed: sample to sample it is a zigzag, not a wave.
fn smooth_wave(x: f32) -> f32 {
    let step = 1.5 / 512.0;
    return 0.25 * wave(x - step) + 0.5 * wave(x) + 0.25 * wave(x + step);
}

fn simulate(i: u32) {
    var p = particles[i];
    let point = i % AROUND;
    let ring = i / AROUND;
    let behind = ring_age(clocks.ring, ring, RINGS);
    let due = ring_due(clocks.ring, ring, RINGS);
    if due {
        // Round the circle the waveform runs there and back, so the ring closes on itself.
        let u = f32(point) / f32(AROUND);
        let sample = smooth_wave(0.04 + 0.92 * (1.0 - abs(2.0 * u - 1.0)));
        let radius = RADIUS + SWELL * params.swell + REACH * sample;
        // The ring as it left: its radius at this point, its color, how loud it was, and the
        // kick's flash if it left on one.
        p.data = vec4<f32>(radius, frame.level, voice(KICK).y, frame.silence);
        p.color = vec4<f32>(sounding(), 1.0);
    }
    // The mouth ring keeps breathing until the next one leaves: it draws in before a kick.
    var radius = p.data.x;
    let age = f32(behind) + clocks.ring.fract;
    radius *= 1.0 - GATHER * frame.windup * frame.kick_due * exp(-age * 0.5);
    let angle = f32(point) / f32(AROUND) * TAU + params.turn + age * 0.012;
    p.position = vec4<f32>(cos(angle) * radius, sin(angle) * radius, -age * SPACING, 1.0);
    p.velocity = vec4<f32>(age, 0.0, 0.0, 0.0);
    particles[i] = p;
}

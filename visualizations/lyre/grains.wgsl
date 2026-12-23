// Each grain is a short stroke laid along its nodal surface, across the line of sight (so
// surfaces seen edge-on draw bright wires, their silhouettes), and stretched by its motion
// when the kick throws it. Settled grains shine, grains still flowing to their node are dim,
// so the figure is what glows. Gold the melody's crystal, violet the bass line's shell, both
// on the chord's skin, their hues drifting (common.wgsl); the whole breathes with loudness;
// blown grains glow ember, a snare's ring passes ivory and lifts the sand, hats make it
// tremble and sparkle.

// Half-length and half-width of a grain's stroke.
const HATCH: f32 = 0.015;
const WIDTH: f32 = 0.0045;
// How close to its node a grain must be to shine (world units).
const SETTLED: f32 = 0.05;
// How far the kick's motion stretches a stroke (seconds of motion).
const TAIL: f32 = 0.05;
// The whole structure breathes with loudness and swells on each kick (fractions of its size).
const BREATH: f32 = 0.16;
const KICK_SWELL: f32 = 0.08;
// Just before a kick that is due, it draws in by this much: the swell starts from smaller.
const KICK_GATHER: f32 = 0.03;
// Hats: how far the sand trembles, and the share of grains that sparkle at full hats.
const TREMBLE: f32 = 0.07;
const SPARKLE: f32 = 0.06;
// How far the snare's ring lifts the sand as it passes.
const RING_LIFT: f32 = 0.18;

fn streak(p: Particle, i: u32, k: u32) -> Streak {
    if p.position.w == 0.0 {
        return NO_STREAK;
    }
    let group = group_of(i);
    var local = p.position.xyz;
    let depth = clamp(length(local) / R_SKIN, 0.0, 1.0);
    // Hats: the sand trembles.
    let tremble = (hash3(i * 9u + u32(frame.time * 90.0)) - 0.5) * params.shimmer * TREMBLE;
    local += tremble;
    // The snare's ring lifts the sand outward as it passes.
    let r0 = length(p.position.xyz);
    let ring = snare_ring(r0) * (0.3 + 0.7 * voice(SNARE).x);
    local += p.position.xyz / max(r0, 1e-3) * ring * RING_LIFT;
    let kick = voice(KICK);
    let gather = KICK_GATHER * frame.windup * frame.kick_due;
    let size = 1.0 + params.swell * BREATH + kick.y * KICK_SWELL - gather;
    let world = to_world(local, group) * size;
    let normal = to_world(p.color.xyz, group);
    // Laid along the surface across the line of sight: where a surface turns edge-on, the
    // strokes join into one bright wire (its silhouette); seen face-on they shrink to dots.
    let view = normalize(world - frame.camera_position.xyz);
    let across = cross(normal, view);
    let edge_on = length(across);
    let along = across / max(edge_on, 1e-4);
    let motion = to_world(p.velocity.xyz, group);
    let speed = length(motion);

    // The voice's color, its hue drifting with its pitch, the song and the depth.
    let gold = figure_color(MELODY, params.melody_mode, 0.0, depth);
    let violet = figure_color(BASS_LINE, params.bass_mode, 2.1, depth);
    var color = gold;
    var loud = params.melody;
    var note = params.melody_note;
    if group == GROUP_SHELL {
        color = violet;
        loud = params.bass;
        note = params.bass_note;
    } else if group == GROUP_SKIN {
        let share = p.velocity.w;
        color = mix(violet, gold, share);
        loud = mix(params.bass, params.melody, share);
        note = mix(params.bass_note, params.melody_note, share);
    }
    // Settled grains shine; migrating ones barely show.
    let d = p.color.w / SETTLED;
    let settled = exp(-d * d);
    let e2 = edge_on * edge_on;
    let silhouette = mix(0.2, 1.4, e2 * e2);
    var light = (0.006 + settled * silhouette * (0.2 + loud * 0.45 + note * 1.0)) * (0.35 + 0.65 * params.glow);
    // The kick: the whole crystal flashes ember at once, and grains blown off their nodes
    // stay ember while they fly.
    let thrown = smoothstep(0.5, 2.5, speed);
    let flash = kick.y * kick.y * (0.3 + 0.7 * kick.x);
    color = mix(color, voice_color(KICK), clamp(thrown * 0.8 + flash * 0.35, 0.0, 1.0));
    light += thrown * 0.15 + flash * (0.03 + settled * 0.3);
    // The snare's ring, passing outward through the crystal: a bright ivory shell.
    color = mix(color, voice_color(SNARE), clamp(ring * 1.5, 0.0, 1.0));
    light += ring * (0.25 + settled * 1.2);
    // Hats: grains catch the light.
    let spark = step(1.0 - SPARKLE * params.shimmer, hash(i * 13u + u32(frame.time * 30.0)));
    color = mix(color, voice_color(HATS), spark);
    light += spark * 1.2;
    // Fades in at birth, out before rebirth.
    let life = smoothstep(0.0, 0.6, p.data.x) * (1.0 - smoothstep(p.data.y - 0.6, p.data.y, p.data.x));
    let hatch = along * HATCH * edge_on * settled;
    let start = world + hatch;
    let end = world - hatch - motion * TAIL;
    return Streak(start, end, WIDTH, vec4<f32>(color * light * life, 1.0));
}

// Sand on a ringing crystal. Each grain belongs to one of three figures: the inner crystal
// (the melody's mode), the outer shell (the bass line's mode) or the skin (their sum). A mode
// is a 3D standing wave in a cube, a Chladni-like pair of cosine products; grains take Newton
// steps toward its zero set, so they gather on the nodal surfaces, and wander along them so
// the surfaces fill evenly. Pitch picks the mode from a table ordered by wave number, and
// between two entries the field morphs, so figures melt into each other. Grains live a few
// seconds and are reborn anywhere in their region: there is always sand flowing in.
//
// Grains live in the crystal's own frame; the draw turns that frame (the bass line's spin).
// Regions and groups are in common.wgsl.

// How fast grains find the nodes (1/s), for a quiet and a loud voice.
const SETTLE_QUIET: f32 = 2.0;
const SETTLE_LOUD: f32 = 14.0;
// Longest Newton step, so grains near an antinode don't fly off.
const MAX_STEP: f32 = 0.25;
// Wandering along the nodal surfaces (units/s).
const DRIFT: f32 = 0.10;
// Velocity damping (1/s): how fast a blown grain comes to rest.
const DAMPING: f32 = 6.0;
// Each kick blows the figure apart: the speed it gives a grain (units/s), outward and off
// its node, for a quiet and a loud kick.
const KICK_BLAST: f32 = 0.8;
const KICK_BLAST_LOUD: f32 = 2.6;
// Each new note of a figure's voice shakes that figure lightly, so it visibly re-forms.
// Seconds between kicks for a full blast.
const KICK_REST: f32 = 0.7;
const NOTE_JOLT: f32 = 0.35;
// How fast grains come back to their region after being blown out of it (1/s).
const CONTAIN_RATE: f32 = 6.0;
// Seconds of drift between modes in silence.
const CALM_PERIOD: f32 = 40.0;

const MODE_COUNT: u32 = 16u;
// Mode numbers, ordered by wave number: higher notes ring finer figures.
const MODES = array<vec3<f32>, 16>(
    vec3<f32>(1.0, 2.0, 0.0),
    vec3<f32>(2.0, 1.0, 1.0),
    vec3<f32>(1.0, 3.0, 0.0),
    vec3<f32>(2.0, 2.0, 1.0),
    vec3<f32>(3.0, 2.0, 0.0),
    vec3<f32>(3.0, 1.0, 1.0),
    vec3<f32>(1.0, 3.0, 2.0),
    vec3<f32>(4.0, 1.0, 0.0),
    vec3<f32>(3.0, 3.0, 1.0),
    vec3<f32>(2.0, 4.0, 1.0),
    vec3<f32>(4.0, 3.0, 0.0),
    vec3<f32>(4.0, 2.0, 2.0),
    vec3<f32>(5.0, 2.0, 1.0),
    vec3<f32>(3.0, 4.0, 2.0),
    vec3<f32>(5.0, 3.0, 1.0),
    vec3<f32>(5.0, 4.0, 2.0),
);
// The part of the table each voice uses: the bass line the big figures, the melody the rest.
const BASS_MODES: vec2<f32> = vec2<f32>(0.0, 7.0);
const MELODY_MODES: vec2<f32> = vec2<f32>(2.0, 12.0);


/// A Chladni-like mode at `q` (cube -1..1): T(a,b,c) - T(b,c,a), with T a product of cosines.
/// Returns (value, gradient wrt q).
fn mode(n: vec3<f32>, q: vec3<f32>) -> vec4<f32> {
    let k = n * (PI * 0.5);
    let u = q + 1.0;
    // T1 = cos(a ux) cos(b uy) cos(c uz); T2 = cos(b ux) cos(c uy) cos(a uz).
    let a1 = k * u;
    let a2 = k.yzx * u;
    let c1 = cos(a1);
    let s1 = sin(a1);
    let c2 = cos(a2);
    let s2 = sin(a2);
    let t1 = c1.x * c1.y * c1.z;
    let t2 = c2.x * c2.y * c2.z;
    let g1 = -k * vec3<f32>(s1.x * c1.y * c1.z, c1.x * s1.y * c1.z, c1.x * c1.y * s1.z);
    let g2 = -k.yzx * vec3<f32>(s2.x * c2.y * c2.z, c2.x * s2.y * c2.z, c2.x * c2.y * s2.z);
    return vec4<f32>(t1 - t2, g1 - g2);
}

/// The mode at table position `at` (fractional: between two entries the field morphs, quickly,
/// so most of the time one pure figure shows, and costs one evaluation).
fn mode_at(at: f32, q: vec3<f32>) -> vec4<f32> {
    var modes = MODES;
    let i = u32(clamp(floor(at), 0.0, f32(MODE_COUNT - 1u)));
    let j = min(i + 1u, MODE_COUNT - 1u);
    let blend = smoothstep(0.3, 0.7, fract(at));
    if blend <= 0.0 {
        return mode(modes[i], q);
    }
    if blend >= 1.0 {
        return mode(modes[j], q);
    }
    return mix(mode(modes[i], q), mode(modes[j], q), blend);
}

/// Where in the table a voice rings: its pitch across its range, drifting slowly in silence.
fn table_position(pitch: f32, range: vec2<f32>, phase: f32) -> f32 {
    let drift = (0.5 + 0.5 * sin(frame.time * TAU / CALM_PERIOD + phase)) * 3.0 * params.calm;
    return clamp(mix(range.x, range.y, pitch) + drift, range.x, range.y);
}

/// The field a grain of `group` settles in, at its position `p`: (value, gradient wrt p). On
/// the skin, `share` says how much of the figure there is the melody's (0 = all bass line).
fn field(group: u32, p: vec3<f32>, share: ptr<function, f32>) -> vec4<f32> {
    let melody_at = table_position(params.melody_mode, MELODY_MODES, 0.0);
    let bass_at = table_position(params.bass_mode, BASS_MODES, 2.0);
    if group == GROUP_CRYSTAL {
        let f = mode_at(melody_at, p / R_CRYSTAL);
        return vec4<f32>(f.x, f.yzw / R_CRYSTAL);
    }
    if group == GROUP_SHELL {
        let f = mode_at(bass_at, p / R_SHELL_OUT);
        return vec4<f32>(f.x, f.yzw / R_SHELL_OUT);
    }
    // The skin: the chord, both figures summed, each as loud as its voice.
    let q = p / R_SKIN;
    let m = mode_at(melody_at, q) * (0.25 + params.melody);
    let b = mode_at(bass_at, q) * (0.25 + params.bass);
    let gm = length(m.yzw);
    let gb = length(b.yzw);
    *share = smoothstep(0.35, 0.65, gm / max(gm + gb, 1e-4));
    let f = m + b;
    return vec4<f32>(f.x, f.yzw / R_SKIN);
}

/// A slow swirl, cheaper than noise: enough to keep grains wandering along their surfaces.
fn swirl(p: vec3<f32>) -> vec3<f32> {
    let t = frame.time * 0.3;
    return vec3<f32>(sin(p.y * 1.7 + t), sin(p.z * 1.9 - t * 1.1), sin(p.x * 2.3 + t * 0.9));
}

/// The voice whose notes reshape a group's figure.
fn note_voice(group: u32) -> u32 {
    return select(MELODY, BASS_LINE, group == GROUP_SHELL);
}

/// A random point of the grain's region.
fn birthplace(group: u32, seed: u32) -> vec3<f32> {
    let r = hash3(seed);
    let theta = r.x * TAU;
    let z = r.y * 2.0 - 1.0;
    let s = sqrt(1.0 - z * z);
    let dir = vec3<f32>(s * cos(theta), z, s * sin(theta));
    if group == GROUP_CRYSTAL {
        return dir * R_CRYSTAL * pow(r.z, 1.0 / 3.0);
    }
    if group == GROUP_SHELL {
        return dir * mix(R_SHELL_IN, R_SHELL_OUT, pow(r.z, 0.6));
    }
    return dir * R_SKIN;
}

/// Keeps a grain in its region: inside the crystal, within the shell, on the skin.
fn contain(group: u32, p: vec3<f32>, dt: f32) -> vec3<f32> {
    let r = max(length(p), 1e-4);
    let n = p / r;
    var want = r;
    if group == GROUP_CRYSTAL {
        want = min(r, R_CRYSTAL);
    } else if group == GROUP_SHELL {
        want = clamp(r, R_SHELL_IN, R_SHELL_OUT);
    } else {
        want = R_SKIN;
    }
    return p + n * (want - r) * (1.0 - exp(-CONTAIN_RATE * dt));
}

fn simulate(i: u32) {
    var p = particles[i];
    let dt = min(frame.delta, 0.05);
    let group = group_of(i);
    // A grain gone wrong (NaN) starts over rather than staying lost forever.
    let sane = is_finite(p.position.x + p.position.y + p.position.z + p.velocity.x + p.velocity.y + p.velocity.z);
    if p.position.w == 0.0 || !sane {
        // First frame: at a random point of its life, so rebirths don't come in waves.
        p.position = vec4<f32>(birthplace(group, i * 7919u + 1u), 1.0);
        p.velocity = vec4<f32>(0.0);
        // position.w: alive, then when the last kick blew it (time + 1). data: x age, y
        // lifetime, z the kick hits seen, w its voice's notes seen.
        p.data = vec4<f32>(hash(i * 31u) * 8.0, 5.0 + hash(i * 13u + 5u) * 9.0, 0.0, 0.0);
        p.data.z = f32(voice_hits(KICK));
        p.data.w = f32(voice_hits(note_voice(group)));
    } else if p.data.x > p.data.y {
        let seed = i ^ (u32(frame.time * 60.0) * 2654435761u);
        p.position = vec4<f32>(birthplace(group, seed), 1.0);
        p.velocity = vec4<f32>(0.0);
        p.data.x = 0.0;
    }
    var pos = p.position.xyz;
    var share = 0.0;
    let f = field(group, pos, &share);
    var g = f.yzw;
    if group == GROUP_SKIN {
        // On the skin, only the tangential part of the slope counts.
        let n = normalize(pos);
        g -= n * dot(g, n);
    }
    let g2 = dot(g, g);
    // Newton step to the nearest node, frame-rate independent.
    var step = -f.x * g / (g2 + 0.3);
    let len = length(step);
    if len > MAX_STEP {
        step *= MAX_STEP / len;
    }
    var loud = params.melody;
    if group == GROUP_SHELL {
        loud = params.bass;
    } else if group == GROUP_SKIN {
        loud = max(params.melody, params.bass);
    }
    // Flying grains (blown by a kick) settle only once they slow down.
    let rate = mix(SETTLE_QUIET, SETTLE_LOUD, loud) / (1.0 + dot(p.velocity.xyz, p.velocity.xyz));
    pos += step * (1.0 - exp(-rate * dt));
    // Wander along the surface (across the slope), so grains spread over the whole figure.
    let unit = g / sqrt(g2 + 1e-6);
    let w = swirl(pos + vec3<f32>(f32(group) * 1.3));
    pos += (w - unit * dot(w, unit)) * DRIFT * dt;
    var v = p.velocity.xyz * exp(-DAMPING * dt);
    // Each kick, exactly once: the figure blows apart, outward and off the nodes, and the
    // Newton steps gather it back.
    let kick_hits = f32(voice_hits(KICK));
    let r = max(length(pos), 1e-3);
    let out = pos / r;
    let side = select(-1.0, 1.0, hash(i * 3u + 7u) > 0.5);
    if kick_hits != p.data.z {
        p.data.z = kick_hits;
        let kick = voice(KICK);
        // Kicks close together blow softer, so fast beats leave the figure time to re-form.
        let rest = smoothstep(0.1, KICK_REST, frame.time + 1.0 - p.position.w);
        p.position.w = frame.time + 1.0;
        let strength = mix(KICK_BLAST, KICK_BLAST_LOUD, kick.x) * rest * (0.5 + hash(i * 17u + u32(kick_hits)));
        v += normalize(out + unit * side * 0.8 + (hash3(i * 5u + u32(kick_hits)) - 0.5)) * strength;
    }
    // Each new note of its voice: a light shake, the figure re-forms.
    let note_hits = f32(voice_hits(note_voice(group)));
    if note_hits != p.data.w {
        p.data.w = note_hits;
        v += unit * side * NOTE_JOLT;
    }
    pos += v * dt;
    pos = contain(group, pos, dt);
    // Saved for the draw: the surface normal, the distance to the node (how settled the grain
    // is), and on the skin how much of the figure there is the melody's.
    p.position = vec4<f32>(pos, max(p.position.w, 1e-3));
    p.velocity = vec4<f32>(v, share);
    p.color = vec4<f32>(unit, abs(f.x) / sqrt(g2 + 1e-4));
    p.data.x += dt;
    particles[i] = p;
}

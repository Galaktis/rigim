// Shared by Apsû's shaders: the drop's body and how tall each spike stands, as the frame
// decides them. The metal pass marches them; the reach pass measures how far they go.

// Everything stays inside this sphere around the origin, at its loudest (the reach pass
// measures a smaller one each frame; rays skip the rest at once).
const BOUND: f32 = 2.7;

// The body: a core and lobes, smooth-min'ed so they flow into each other.
const CORE: f32 = 1.05;
const LOBE_BLEND: f32 = 0.55;
const BREATH: f32 = 0.035;
// The kick: how much the drop swells, and its shock ripple (chord units on the unit sphere).
const PULSE: f32 = 0.12;
// Just before a kick that is due, the drop draws in by this much: it gathers, then swells.
const GATHER: f32 = 0.05;
const RIPPLE_SPEED: f32 = 3.2;
const RIPPLE_FREQ: f32 = 18.0;
const RIPPLE_WIDTH: f32 = 0.35;
const RIPPLE_HEIGHT: f32 = 0.06;
const RIPPLE_DECAY: f32 = 2.5;
// The bass line: lobes rolling round the waist, and the skin undulating.
const BASS_LOBE: f32 = 0.55;
const BASS_REACH: f32 = 0.4;
const UNDULATE: f32 = 0.09;
// The melody's lobe: how high a top note pulls it, and its size.
const MELODY_LOBE: f32 = 0.5;
const MELODY_REACH: f32 = 0.85;

// Spikes: how many over the sphere, how tall at most.
const SPIKE_GRID: f32 = 5.0;
// A spike's footprint radius, in cells, and how far it may sit off the cell's middle (in
// cells, whole range): together at most half a cell, so footprints never cross cell edges.
const SPIKE_FOOT: f32 = 0.3;
// How round the join between a spike and the skin is.
const SPIKE_FILLET: f32 = 0.07;
// Stepping is cut at the cell's edge plus this (more than the normals' reach, or seams show).
const EDGE_MARGIN: f32 = 0.06;
const SPIKE_JITTER: f32 = 0.3;
const SPIKE_HEIGHT: f32 = 0.72;
const SPIKE_SNAP: f32 = 0.3;
// The spectrum read from bottom to top of the drop.
const SPECTRUM_LOW: f32 = 0.06;
const SPECTRUM_HIGH: f32 = 0.8;
const HIGH_LIFT: f32 = 1.0;
// Bands below this stay flat: spikes only rise where something really sounds.
const SPIKE_FLOOR: f32 = 0.2;
// Upper bound of everything that pushes the skin out past the body (spikes, ripples, snap).
const SPIKE_MAX: f32 = 1.15;

// The spikes' table (the reach pass writes it, the metal pass reads it): a row per face of the
// lattice, a texel per spike (jitter in its cell, how oblique the face is there, how tall it
// stands), then one texel more for the drop's reach.
const SPIKE_COLUMNS: u32 = 25u;

// Where the spike of `cell` on `face` stands: off its cell's middle by `jitter` (in cells), on
// `axis` (body frame); `squash` is how much the grid's angles shrink there.
struct Spike {
    id: f32,
    jitter: vec2<f32>,
    squash: f32,
    axis: vec3<f32>,
}

fn spike_at(face: u32, cell: vec2<f32>) -> Spike {
    let g = SPIKE_GRID;
    let id = f32(face) * g * g + cell.y * g + cell.x;
    let jitter = (vec2<f32>(hash(u32(id) * 3u + 101u), hash(u32(id) * 3u + 202u)) - 0.5) * SPIKE_JITTER;
    let center = (cell + 0.5 + jitter) / g * 2.0 - 1.0;
    let cu = vec2<f32>(tan(center.x * PI * 0.25), tan(center.y * PI * 0.25));
    let major = select(-1.0, 1.0, face % 2u == 0u);
    var q: vec3<f32>;
    if face < 2u {
        q = vec3<f32>(major, cu.x, cu.y);
    } else if face < 4u {
        q = vec3<f32>(cu.y, major, cu.x);
    } else {
        q = vec3<f32>(cu.x, cu.y, major);
    }
    return Spike(id, jitter, 1.0 / (1.0 + dot(cu, cu)), normalize(q));
}

// What a frame decides once, read by every distance evaluation.
var<private> body_rot: mat3x3<f32>;
var<private> core_radius: f32;
var<private> melody_lobe: vec4<f32>;
var<private> bass_lobe_a: vec4<f32>;
var<private> bass_lobe_b: vec4<f32>;
var<private> idle_lobe: vec4<f32>;
var<private> ripple_pole: vec3<f32>;
var<private> ripple_front: f32;
var<private> ripple_amp: f32;
var<private> spike_gain: f32;
var<private> snap: f32;

fn rot_y(a: f32) -> mat3x3<f32> {
    let c = cos(a);
    let s = sin(a);
    return mat3x3<f32>(vec3<f32>(c, 0.0, -s), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(s, 0.0, c));
}

fn rot_x(a: f32) -> mat3x3<f32> {
    let c = cos(a);
    let s = sin(a);
    return mat3x3<f32>(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, c, s), vec3<f32>(0.0, -s, c));
}

fn setup() {
    let t = frame.time;
    let quiet = 1.0 - frame.silence;
    // A tumble round a tilted axis, so the spike lattice wanders through the bands.
    body_rot = rot_y(params.turn) * rot_x(0.5 * sin(params.turn * 0.37));
    let gather = GATHER * frame.windup * frame.kick_due;
    core_radius = CORE * (1.0 + PULSE * params.pulse - gather + BREATH * sin(t * 0.9));

    let pitch = clamp(params.pitch, 0.0, 1.0);
    let mel = clamp(params.melody, 0.0, 1.0);
    melody_lobe = vec4<f32>(0.0, (0.2 + MELODY_REACH * pitch) * mel, 0.0, MELODY_LOBE * (0.35 + 0.65 * mel));

    let bass = clamp(params.bass, 0.0, 1.0);
    let reach = BASS_REACH * (0.3 + 0.7 * bass);
    let ca = cos(params.roll);
    let sa = sin(params.roll);
    bass_lobe_a = vec4<f32>(ca * reach, -0.3, sa * reach, BASS_LOBE * (0.5 + 0.5 * bass));
    bass_lobe_b = vec4<f32>(-ca * reach, -0.2, -sa * reach, BASS_LOBE * (0.45 + 0.4 * bass));
    // A small lobe always drifting round, so the drop is alive in silence.
    idle_lobe = vec4<f32>(0.45 * sin(t * 0.23), 0.3 * sin(t * 0.31 + 1.0), 0.45 * cos(t * 0.19), 0.55);

    let kick = voice(KICK);
    let seed = voice_hits(KICK);
    ripple_pole = normalize(hash3(seed * 7919u + 13u) * 2.0 - 1.0 + vec3<f32>(0.0, -0.3, 0.0));
    ripple_front = kick.w * RIPPLE_SPEED;
    ripple_amp = RIPPLE_HEIGHT * exp(-kick.w * RIPPLE_DECAY) * quiet;
    // No kick yet: no ripple (seconds-since-hit means nothing before the first one).
    if seed == 0u {
        ripple_amp = 0.0;
    }
    spike_gain = quiet;
    snap = params.snap;
}

fn sphere(p: vec3<f32>, s: vec4<f32>) -> f32 {
    return length(p - s.xyz) - s.w;
}

// The body without its spikes, in world space.
fn body(p: vec3<f32>) -> f32 {
    var d = length(p) - core_radius;
    d = smin(d, sphere(p, bass_lobe_a), LOBE_BLEND);
    d = smin(d, sphere(p, bass_lobe_b), LOBE_BLEND);
    d = smin(d, sphere(p, melody_lobe), LOBE_BLEND);
    d = smin(d, sphere(p, idle_lobe), LOBE_BLEND);
    let dir = p / max(length(p), 1e-4);
    // The bass line's slow swell rolling over the skin.
    let q = p * body_rot;
    d -= UNDULATE * params.bass * sin(2.6 * q.x + params.roll * 1.7) * sin(2.2 * q.z - params.roll + 1.3 * q.y);
    // The kick's shock: a ring running away from where it struck.
    let c = length(dir - ripple_pole);
    let off = c - ripple_front;
    d -= ripple_amp * sin(off * RIPPLE_FREQ) * exp(-off * off / (RIPPLE_WIDTH * RIPPLE_WIDTH));
    return d;
}

// How tall the spike `id` stands, whose base looks at world height `y` (-1 bottom, 1 top).
fn spike_height(id: f32, y: f32) -> f32 {
    let jitter = hash(u32(id) * 2654435761u + 17u);
    let x = mix(SPECTRUM_LOW, SPECTRUM_HIGH, clamp(0.5 + 0.5 * y + (jitter - 0.5) * 0.14, 0.0, 1.0));
    // Highs are weaker than lows in most mixes: lift them so the top of the drop answers too.
    let b = smoothstep(SPIKE_FLOOR, 1.0, band(x) * (1.0 + HIGH_LIFT * x));
    return spike_gain * (SPIKE_HEIGHT * b * (0.55 + 0.45 * jitter) + SPIKE_SNAP * snap * (0.6 + 0.4 * jitter));
}

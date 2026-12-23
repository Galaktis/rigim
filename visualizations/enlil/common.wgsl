// Shared by every Enlil shader: the drop, how the music deforms it, the kick's fragments, the
// spring that brings every particle home, and the colors. Two layers use it, a fine dust and
// a skin of glass shards, so both move as one body.

const RADIUS: f32 = 1.5;
// How deep the dust goes into the skin, as a fraction of the radius.
const THICKNESS: f32 = 0.18;
// Resting breath: depth and rate (radians per second).
const BREATH_DEPTH: f32 = 0.05;
const BREATH_RATE: f32 = 0.9;
// Swelling with loudness.
const SWELL: f32 = 0.22;
// The drop: how much narrower its crown is, and how much taller.
const CROWN_PINCH: f32 = 0.42;
const CROWN_LIFT: f32 = 0.2;
// Slow organic undulation of the surface, deeper with the mids.
const UNDULATE: f32 = 0.06;
const UNDULATE_MID: f32 = 0.12;
// Bass line: a twist (radians per unit of height) changing side slowly, and three lobes
// rolling round the waist.
const TWIST: f32 = 1.8;
const TWIST_RATE: f32 = 0.23;
const LOBES: f32 = 0.22;
const LOBE_SPEED: f32 = 1.6;
// Melody: how far a high note stretches (and a low note flattens) the drop.
const STRETCH: f32 = 0.5;
// Snare: a ring running from the crown to the base, its width and push.
const RIPPLE_SECONDS: f32 = 0.42;
const RIPPLE_WIDTH: f32 = 0.13;
const RIPPLE_PUSH: f32 = 0.28;
// Kick: how many fragments the skin breaks into, how hard they fly, and which stay home
// (fragments rolling under BREAKING stay: about 40 % fly on each kick).
const FRAGMENTS: u32 = 40u;
const KICK_PUSH: f32 = 62.0;
// Before a kick that is due, the fragments about to fly are drawn in, this hard.
const KICK_DRAW: f32 = 8.0;
const BREAKING: f32 = 0.6;
// The spring back home and its damping (per second): underdamped, so it bounces.
const STIFFNESS: f32 = 60.0;
const DAMPING: f32 = 6.5;
// The key light (world space), how dim the far side gets, the rim's strength.
const KEY: vec3<f32> = vec3<f32>(-0.45, 0.8, 0.4);
const FAR_SIDE: f32 = 0.3;
const RIM: f32 = 1.3;

// The resting drop: round below, a narrower, taller crown.
fn drop_shape(d: vec3<f32>) -> vec3<f32> {
    let up = max(d.y, 0.0);
    let pinch = 1.0 - CROWN_PINCH * up * up;
    return vec3<f32>(d.x * pinch, d.y * (1.0 + CROWN_LIFT * up), d.z * pinch);
}

// How much of the snare ring is at this height of the sphere now (0..1).
fn snare_ring(d: vec3<f32>) -> f32 {
    let snare = voice(SNARE);
    let run = snare.w / RIPPLE_SECONDS;
    if run > 1.2 {
        return 0.0;
    }
    let height = 1.0 - 2.0 * run;
    let x = (d.y - height) / RIPPLE_WIDTH;
    return exp(-x * x) * exp(-run * 1.2) * (0.5 + snare.x);
}

// The bass line's lobes at this point (-1..1, scaled by how loud it is).
fn lobes(d: vec3<f32>) -> f32 {
    let around = atan2(d.z, d.x);
    let waist = 1.0 - d.y * d.y;
    return cos(3.0 * around + frame.time * LOBE_SPEED) * waist * params.twist;
}

// Where home is right now: the drop, breathing, undulating, sculpted by the melody, rippled
// by the snare, twisted and lobed by the bass line, turning faster when the music is loud.
fn home(d: vec3<f32>, depth: f32) -> vec3<f32> {
    let t = frame.time;
    var p = drop_shape(d);
    let breathe = 1.0 + BREATH_DEPTH * sin(t * BREATH_RATE) + SWELL * params.breath;
    // A few crossing sines: smooth like noise, much cheaper for this many particles.
    let wave = sin(d.x * 3.1 + t * 0.5) * sin(d.y * 2.3 - t * 0.37) + sin(d.z * 2.7 + t * 0.29) * 0.5;
    let undulate = UNDULATE + UNDULATE_MID * params.stir;
    p *= RADIUS * breathe * (1.0 + undulate * wave + LOBES * lobes(d)) * (1.0 - THICKNESS * depth);
    // Melody: a high note pulls the drop upward and thin, a low note squats it.
    let s = 1.0 + STRETCH * params.sing * (params.pitch * 2.0 - 1.0);
    p = vec3<f32>(p.x / sqrt(s), p.y * s, p.z / sqrt(s));
    // Snare: a ridge running down from the crown.
    p += normalize(p) * RIPPLE_PUSH * snare_ring(d);
    // Bass line twist, plus the sculpture's own turn.
    let angle = TWIST * params.twist * sin(t * TWIST_RATE) * p.y + params.turn;
    let xz = rotate2(p.xz, angle);
    return vec3<f32>(xz.x, p.y, xz.y);
}

// Which fragment of the skin direction `d` belongs to: the nearest of a few scattered seeds
// (a Voronoi tiling of the sphere). Found once, at birth.
fn fragment_of(d: vec3<f32>) -> u32 {
    var best = 0u;
    var closest = -2.0;
    for (var c = 0u; c < FRAGMENTS; c++) {
        let seed = normalize(fibonacci_sphere(c, FRAGMENTS) + (hash3(c * 911u + 7u) - 0.5) * 0.5);
        let near = dot(d, seed);
        if near > closest {
            closest = near;
            best = c;
        }
    }
    return best;
}

// How a fragment flies on this kick: some far, the rest barely, each its own way. Reseeded by
// each kick (its hit count), so every kick breaks the drop differently.
fn fragment_push(d: vec3<f32>, fragment: u32) -> vec3<f32> {
    let id = fragment * 2654435761u + voice_hits(KICK) * 40503u;
    let scatter = hash3(id) - 0.5;
    let roll = hash(id ^ 0x51ed27u);
    let strength = select(0.03, 0.6 + (roll - BREAKING) / (1.0 - BREAKING) * 1.8, roll > BREAKING);
    return normalize(d + scatter * 0.9) * strength;
}

// The skin's own color, drifting slowly through deep blues, teals and plums, so the drop is
// never the same twice even in a quiet passage.
fn tint(d: vec3<f32>) -> vec3<f32> {
    let t = frame.time * 0.025 + d.y * 0.12;
    return palette(t, vec3<f32>(0.035, 0.04, 0.07), vec3<f32>(0.025, 0.025, 0.035),
        vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.0, 0.33, 0.6));
}

// A particle's light: the drifting skin veined with slow light (the veins take the color of
// the voices sounding at that height), ember when flung, violet on the bass lobes, gold where
// the melody sings (the crown), ivory in the snare ring.
fn light(d: vec3<f32>, depth: f32, speed: f32, away: f32) -> vec3<f32> {
    let skin = 1.0 - depth;
    let t = frame.time;
    let field = sin(d.x * 4.0 + t * 0.11) + sin(d.y * 5.0 + d.z * 2.0 - t * 0.07)
        + sin(d.z * 4.5 + d.x * 2.0 + t * 0.05);
    let veins = exp(-field * field * 18.0);
    let vein_color = spectrum_color(0.15 + 0.6 * (d.y * 0.5 + 0.5));
    let glow = 0.35 + params.breath * 0.9;
    let rest = (tint(d) * (0.4 + skin * 0.6) + vein_color * veins * 0.12 * skin) * glow;
    let flung = smoothstep(0.1, 0.6, away) + smoothstep(1.0, 4.0, speed) * 0.3;
    let ember = voice_color(KICK) * flung * 0.7;
    let bass = voice_color(BASS_LINE) * max(lobes(d), 0.0) * params.twist * 0.35;
    let high = smoothstep(-0.3, 0.95, d.y);
    let melody = voice_color(MELODY) * params.sing * params.sing * high * (0.12 + veins * 0.3);
    let ring = voice_color(SNARE) * snare_ring(d) * 0.9 * skin;
    return rest + ember + bass + melody + ring;
}

// A particle's fields, as this file sees them. (Written when the background shader, which
// this file is also added to, had no `Particle`; it has one now, so this could go.)
struct Grain {
    position: vec4<f32>,
    velocity: vec4<f32>,
    color: vec4<f32>,
    data: vec4<f32>,
}

// One frame of a particle's life: born on its home, pushed by the kick, sprung back home,
// lit. `depth_at_birth` says how deep in the skin it lives (0 = on the surface).
fn breathe(p_in: Grain, i: u32, n: u32, depth_at_birth: f32) -> Grain {
    var p = p_in;
    let d = fibonacci_sphere(i, n);
    let dt = min(frame.delta, 0.05);
    if p.position.w == 0.0 {
        // data.x: depth; y: its own random; z: its fragment; w: free for the layer.
        p.data = vec4<f32>(depth_at_birth, hash(i * 13u + 5u), f32(fragment_of(d)), 0.0);
        p.position = vec4<f32>(home(d, depth_at_birth), 1.0);
        p.velocity = vec4<f32>(0.0);
    }
    let depth = p.data.x;
    let goal = home(d, depth);
    let pos = p.position.xyz;
    var v = p.velocity.xyz;
    let kick = voice(KICK);
    v += fragment_push(d, u32(p.data.z)) * kick.y * (0.4 + kick.x) * KICK_PUSH * (1.0 - depth * 0.6) * dt;
    v -= fragment_push(d, u32(p.data.z)) * frame.windup * frame.kick_due * KICK_DRAW * (1.0 - depth * 0.6) * dt;
    // Spring home, damped the same at any frame rate.
    v = v * exp(-DAMPING * dt) + (goal - pos) * STIFFNESS * dt;
    let next = pos + v * dt;
    p.velocity = vec4<f32>(v, p.velocity.w);
    p.position = vec4<f32>(next, 1.0);
    p.color = vec4<f32>(light(d, depth, length(v), length(next - goal)), 1.0);
    return p;
}

// Statue lighting for a point of the skin: key light from above, a rim toward the edges, the
// far side dimmer, so the drop reads as a solid in space.
fn statue(pos: vec3<f32>) -> f32 {
    let normal = normalize(pos);
    let eye = normalize(frame.camera_position.xyz - pos);
    let facing = dot(normal, eye);
    let key = max(dot(normal, normalize(KEY)), 0.0);
    let rim = pow(max(1.0 - abs(facing), 0.0), 3.0);
    return mix(FAR_SIDE, 1.0, smoothstep(-0.4, 0.5, facing)) * (0.45 + key * 1.1) + rim * RIM;
}

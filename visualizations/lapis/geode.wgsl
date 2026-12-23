// The geode: a fixed set of crystal shards grown from the center, traced exactly. Each shard
// is a convex solid (a hexagonal prism, six side facets, six tip facets and a base), so a ray
// meets it by clipping against its 13 planes: no marching, exact facets and normals, and the
// path length through it for free. One bounce of refraction through the shard the eye meets
// (with what lies behind it, or another shard's soft light), reflections of a dark studio with two soft
// windows, sharp glints, rainbow edges, and cracks painted on the facets after each hit.
//
// The shards themselves are worked out once per frame by the table pass (table.wgsl) and read
// back here. The whole cluster turns (params.turn); rays are carried into its frame, the
// backdrop stays put.

// Cracks: how fast they spread (shard lengths per second), how fast they fade, how many run
// out from each hit, their width, how bright.
const CRACK_SPEED: f32 = 5.0;
const CRACKS: u32 = 6u;
const CRACK_WIDTH: f32 = 0.014;
const CRACK_GLOW: f32 = 10.0;

// Glass: index of refraction, how strongly thickness deepens the color, the light inside.
const IOR: f32 = 1.55;
const ABSORB: f32 = 1.6;
const BASE_GLOW: f32 = 0.05;
const INNER_GLOW: f32 = 0.8;
// Edges: width (in shard radii, along the ray) and brightness of the rainbow fringe.
const EDGE: f32 = 0.12;
const EDGE_GLOW: f32 = 0.9;
// Dispersion: how far apart red and blue bend behind a crystal.
const DISPERSE: f32 = 0.09;

// The core: its size, halo, breathing in silence, and how much it lights the crystals.
const CORE_RADIUS: f32 = 0.32;
const CORE_HALO: f32 = 5.0;
const CORE_BREATH: f32 = 0.08;
const CORE_KICK: f32 = 1.6;
const CORE_FLARE: f32 = 4.0;
const CORE_LIGHT: f32 = 0.6;

// The studio: two soft windows the facets reflect, and glints from the same directions.
const KEY_DIR: vec3<f32> = vec3<f32>(0.45, 0.75, 0.48);
const KEY_COLOR: vec3<f32> = vec3<f32>(0.75, 0.82, 1.0);
const RIM_DIR: vec3<f32> = vec3<f32>(-0.6, 0.25, -0.75);
const RIM_COLOR: vec3<f32> = vec3<f32>(0.45, 0.4, 1.0);
const GLINT_SHARP: f32 = 180.0;
const GLINT: f32 = 10.0;
const SHEEN_SHARP: f32 = 40.0;
const SHEEN: f32 = 0.6;
// Lapis: deep ultramarine with flecks of gold pyrite.
const DEEP: vec3<f32> = vec3<f32>(0.003, 0.006, 0.025);
const ULTRAMARINE: vec3<f32> = vec3<f32>(0.01, 0.022, 0.1);
const PYRITE: vec3<f32> = vec3<f32>(1.0, 0.72, 0.3);
const FLECKS: f32 = 70.0;

struct Hit {
    t: f32,
    second: f32,
    t_out: f32,
    facet: u32,
    facet_out: u32,
}

struct Trace {
    t: f32,
    shard: u32,
    facet: u32,
    gap: f32,
}

// The core's brightness this frame.
var<private> core_energy: f32;

// The shard table, as the table pass wrote it this frame.
// Read at each cell's center texel: exact, no filtering.
// The size of one cell in texels, worked out once per pixel.
var<private> cell: vec2<f32>;

fn row(k: u32, r: u32) -> vec4<f32> {
    let at = vec2<f32>(f32(k) + 0.5, f32(r) + 0.5) * cell;
    return textureLoad(table, vec2<i32>(at), 0);
}

// Shard `k`'s shape only (what tracing needs), given its first row.
fn load_shape(k: u32, a: vec4<f32>) -> Shard {
    let b = row(k, 1u).xyz;
    let c = row(k, 2u);
    var s: Shard;
    s.len = length(a.xyz);
    s.w = a.xyz / max(s.len, 1e-5);
    s.u = normalize(b - s.w * dot(b, s.w));
    s.v = cross(s.w, s.u);
    s.rad = a.w;
    s.tip = c.x;
    s.thin = c.y;
    s.glow = c.z;
    s.crack = c.w;
    return s;
}

// Shard `k`, read back from the table in full.
fn load(k: u32) -> Shard {
    var s = load_shape(k, row(k, 0u));
    let d = row(k, 3u);
    s.since = d.x;
    s.voice = u32(d.y + 0.5);
    s.impact_angle = d.z;
    s.impact_height = d.w;
    s.seed = row(k, 4u).x;
    return s;
}

// A world point or direction in shard `s`'s frame, squashed so its section is a regular hexagon.
fn to_local(s: Shard, q: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(q, s.u), dot(q, s.v) / s.thin, dot(q, s.w));
}

// Clips the ray against one plane (inside where dot(n, q) <= c).
fn cut(n: vec3<f32>, c: f32, index: u32, o: vec3<f32>, d: vec3<f32>, h: ptr<function, Hit>) {
    let den = dot(n, d);
    let num = c - dot(n, o);
    if abs(den) < 1e-7 {
        if num < 0.0 {
            (*h).t_out = -1e9;
        }
        return;
    }
    let t = num / den;
    if den < 0.0 {
        if t > (*h).t {
            (*h).second = (*h).t;
            (*h).t = t;
            (*h).facet = index;
        } else {
            (*h).second = max((*h).second, t);
        }
    } else if t < (*h).t_out {
        (*h).t_out = t;
        (*h).facet_out = index;
    }
}

// The ray against shard `s`: where it enters and leaves, through which facets.
fn intersect(s: Shard, o: vec3<f32>, d: vec3<f32>) -> Hit {
    let lo = to_local(s, o);
    let ld = to_local(s, d);
    var h = Hit(-1e9, -1e9, 1e9, 12u, 12u);
    var side = vec2<f32>(1.0, 0.0);
    for (var i = 0u; i < 6u; i++) {
        cut(vec3<f32>(side, 0.0), s.rad, i, lo, ld, &h);
        cut(vec3<f32>(side * s.tip, s.rad), s.len * s.rad, i + 6u, lo, ld, &h);
        // Turn by 60 degrees to the next face.
        side = vec2<f32>(0.5 * side.x - 0.8660254 * side.y, 0.8660254 * side.x + 0.5 * side.y);
    }
    cut(vec3<f32>(0.0, 0.0, -1.0), 0.0, 12u, lo, ld, &h);
    return h;
}

// Facet `i`'s outward normal, in the cluster's frame.
fn facet_normal(s: Shard, i: u32) -> vec3<f32> {
    var n = vec3<f32>(0.0, 0.0, -1.0);
    if i < 12u {
        let a = f32(i % 6u) * PI / 3.0;
        let side = vec2<f32>(cos(a), sin(a));
        n = select(vec3<f32>(side * s.tip, s.rad), vec3<f32>(side, 0.0), i < 6u);
    }
    n = vec3<f32>(n.x, n.y / s.thin, n.z);
    return normalize(s.u * n.x + s.v * n.y + s.w * n.z);
}

// The nearest shard along a ray (skipping one). Each shard is first bounded by a capsule
// round its axis (the closest the ray passes to it), which culls thin needles cheaply.
fn trace(o: vec3<f32>, d: vec3<f32>, skip: u32) -> Trace {
    var best = Trace(1e9, NONE, 0u, 0.0);
    // A ray that passes outside the whole cluster (a sphere round its center, worked out by
    // the table pass) meets no shard: about half the frame, while the shards are short.
    let nearest = o + d * max(-dot(o, d), 0.0);
    let cluster = row(0u, 4u).y + 1e-3;
    if dot(nearest, nearest) > cluster * cluster {
        return best;
    }
    for (var k = 0u; k < SHARDS; k++) {
        if k == skip {
            continue;
        }
        let a = row(k, 0u);
        let len = length(a.xyz);
        let w = a.xyz / max(len, 1e-5);
        let reach = a.w * CAPSULE;
        let b = dot(d, w);
        let dd = dot(d, o);
        let e = dot(w, o);
        let tc = clamp((e - b * dd) / max(1.0 - b * b, 1e-5), 0.0, len);
        let sc = max(b * tc - dd, 0.0);
        let gap = o + d * sc - w * tc;
        if dot(gap, gap) > reach * reach || sc - reach * 2.0 > best.t {
            continue;
        }
        let h = intersect(load_shape(k, a), o, d);
        if h.t < h.t_out && h.t > 1e-4 && h.t < best.t {
            best = Trace(h.t, k, h.facet, h.t - h.second);
        }
    }
    return best;
}

// The backdrop: dark lapis, brighter overhead, flecked with gold. `windows` adds the studio's
// soft lights (seen only in reflections, so the backdrop itself stays dark).
fn studio(d: vec3<f32>, windows: bool) -> vec3<f32> {
    var c = mix(DEEP, ULTRAMARINE, smoothstep(-0.7, 0.9, d.y));
    if !windows {
        c *= 0.75 + 0.5 * noise(d * 2.5 + vec3<f32>(0.0, frame.time * 0.01, 0.0));
    }
    let cell = floor(d * FLECKS);
    let n = hash_vec3(cell);
    if n > 0.992 {
        let center = (cell + 0.5) / FLECKS;
        let r = length(d - center) * FLECKS;
        let twinkle = 0.5 + 0.5 * sin(frame.time * (1.0 + 3.0 * n) + n * 60.0);
        c += PYRITE * (1.0 - smoothstep(0.05, 0.3, r)) * twinkle * 0.3;
    }
    if windows {
        // A round softbox overhead, a smaller one behind, and a ring light round the
        // horizon: as the cluster turns, facets catch them one after another.
        c += KEY_COLOR * smoothstep(0.88, 0.92, dot(d, normalize(KEY_DIR))) * 3.0;
        c += RIM_COLOR * smoothstep(0.94, 0.97, dot(d, normalize(RIM_DIR))) * 2.5;
        c += vec3<f32>(0.5, 0.6, 1.0) * (1.0 - smoothstep(0.03, 0.06, abs(d.y - 0.15))) * 0.8;
    }
    return c;
}

// The core's light along a ray up to `t_max`: a white-hot center in an ember halo.
fn core_glow(o: vec3<f32>, d: vec3<f32>, t_max: f32) -> vec3<f32> {
    let tc = clamp(-dot(o, d), 0.0, t_max);
    let p = o + d * tc;
    let r2 = dot(p, p);
    let ember = voice_color(KICK);
    let hot = exp(-r2 / (CORE_RADIUS * CORE_RADIUS));
    let halo = exp(-r2 * CORE_HALO) + 0.04 / (1.0 + r2 * 4.0);
    return (ember * halo * 0.35 + mix(ember, vec3<f32>(1.0, 0.85, 0.6), 0.6) * hot * 2.0) * core_energy;
}

// The core lighting a point inside the crystal.
fn core_light(p: vec3<f32>) -> vec3<f32> {
    return voice_color(KICK) * core_energy * CORE_LIGHT / (1.0 + dot(p, p) * 6.0);
}

// Glints: the studio's lights mirrored sharply by a facet.
fn glints(r: vec3<f32>, spin_t: mat3x3<f32>) -> vec3<f32> {
    let key = spin_t * normalize(KEY_DIR);
    let rim = spin_t * normalize(RIM_DIR);
    let k = max(dot(r, key), 0.0);
    let m = max(dot(r, rim), 0.0);
    return KEY_COLOR * (pow(k, GLINT_SHARP) * GLINT + pow(k, SHEEN_SHARP) * SHEEN)
        + RIM_COLOR * (pow(m, GLINT_SHARP) * GLINT * 0.6 + pow(m, SHEEN_SHARP) * SHEEN);
}

// A voice's body color: deeper than its own (light filtered by stone gets richer), except
// the snare's ivory, which would turn orange.
fn body(v: u32) -> vec3<f32> {
    let c = voice_color(v);
    if v == SNARE {
        return vec3<f32>(0.92, 0.9, 0.84);
    }
    return c * c;
}

// A rainbow, for edges and dispersion.
fn rainbow(t: f32) -> vec3<f32> {
    return palette(t, vec3<f32>(0.5), vec3<f32>(0.5), vec3<f32>(1.0), vec3<f32>(0.0, 0.33, 0.67));
}

// The nearest shard beyond a crystal, cheaply: seen through the glass it is blurred anyway,
// so only its capsule is tested (no facets) and it shows as its own soft light. Returns its
// index, how far along the ray, and how squarely the ray meets it (1 on its axis, 0 at its rim).
fn trace_soft(o: vec3<f32>, d: vec3<f32>, skip: u32) -> vec3<f32> {
    var best = vec3<f32>(f32(NONE), 1e9, 0.0);
    for (var k = 0u; k < SHARDS; k++) {
        if k == skip {
            continue;
        }
        let a = row(k, 0u);
        let len = length(a.xyz);
        let w = a.xyz / max(len, 1e-5);
        let reach = a.w * 1.05;
        let b = dot(d, w);
        let dd = dot(d, o);
        let e = dot(w, o);
        let tc = clamp((e - b * dd) / max(1.0 - b * b, 1e-5), 0.0, len * 0.92);
        let sc = b * tc - dd;
        let gap = o + d * max(sc, 0.0) - w * tc;
        let r2 = dot(gap, gap);
        if sc > 1e-3 && r2 < reach * reach && sc < best.y {
            best = vec3<f32>(f32(k), sc, 1.0 - sqrt(r2) / reach);
        }
    }
    return best;
}

// What the eye sees leaving a crystal at `p` along `d` (skipping that crystal): the next one,
// or the backdrop and the core, bent apart into colors.
fn beyond(p: vec3<f32>, d: vec3<f32>, bend: vec3<f32>, skip: u32, spin: mat3x3<f32>) -> vec3<f32> {
    let dr = normalize(d + bend * DISPERSE);
    let db = normalize(d - bend * DISPERSE);
    let h = trace_soft(p, d, skip);
    if u32(h.x) != NONE {
        let k = u32(h.x);
        let c = row(k, 2u);
        let v = u32(row(k, 3u).y + 0.5);
        let q = p + d * h.y;
        let inner = body(v) * (BASE_GLOW + c.z * INNER_GLOW) * 0.8 + core_light(q) * voice_color(v);
        let back = studio(spin * d, false);
        return mix(back, inner, smoothstep(0.0, 0.35, h.z)) + core_glow(p, d, h.y);
    }
    let back = studio(spin * d, false);
    let glow = vec3<f32>(core_glow(p, dr, 1e9).r, core_glow(p, d, 1e9).g, core_glow(p, db, 1e9).b);
    return back + glow;
}

// Bright fracture lines running out from where the hit struck, then fading: a few straight,
// kinked cracks with a branch each, drawn on the shard's surface unrolled flat (angle round
// the axis times the radius, and height along it), so they wrap round its facets.
fn cracks(s: Shard, p: vec3<f32>) -> f32 {
    if s.crack < 0.01 {
        return 0.0;
    }
    let q = vec3<f32>(dot(p, s.u), dot(p, s.v), dot(p, s.w));
    let flat_q = vec2<f32>(atan2(q.y / s.thin, q.x) * s.rad, q.z);
    let start = vec2<f32>(s.impact_angle * s.rad, s.impact_height);
    var at = flat_q - start;
    // Unrolled, the surface wraps: take the nearest copy of the impact round the shard.
    let girth = TAU * s.rad;
    at.x -= girth * floor(at.x / girth + 0.5);
    let front = s.since * CRACK_SPEED * max(s.len, 0.5);
    let seed = u32(s.seed * 1000.0);
    var d = 1e3;
    for (var k = 0u; k < CRACKS; k++) {
        let h = hash3(seed + k * 17u);
        let a = (f32(k) + h.x * 0.8) * TAU / f32(CRACKS);
        let dir = vec2<f32>(cos(a), sin(a));
        let len = s.len * (0.25 + 0.5 * h.y);
        // A kink halfway, and a branch off it.
        let kink = dir * len * 0.5 + vec2<f32>(-dir.y, dir.x) * (h.z - 0.5) * len * 0.4;
        let end = kink + rotate2(dir, (h.y - 0.5) * 0.9) * len * 0.5;
        let fork = kink + rotate2(dir, select(-0.8, 0.8, h.z > 0.5)) * len * 0.35;
        // Grown only as far as the front has reached.
        let grown = clamp(front / len, 0.0, 1.0);
        let reach_kink = mix(vec2<f32>(0.0), kink, clamp(grown * 2.0, 0.0, 1.0));
        let reach_end = mix(kink, end, clamp(grown * 2.0 - 1.0, 0.0, 1.0));
        let reach_fork = mix(kink, fork, clamp(grown * 2.0 - 1.0, 0.0, 1.0));
        d = min(d, segment_distance(at, vec2<f32>(0.0), reach_kink));
        if grown > 0.5 {
            d = min(d, segment_distance(at, kink, reach_end));
            d = min(d, segment_distance(at, kink, reach_fork) * 1.4);
        }
    }
    let line = 1.0 - smoothstep(CRACK_WIDTH * 0.3, CRACK_WIDTH, d);
    let halo = exp(-d / (CRACK_WIDTH * 4.0)) * 0.25;
    let flash = exp(-dot(at, at) / (s.rad * s.rad * 0.8)) * smoothstep(0.12, 0.0, s.since);
    return (line + halo + flash) * s.crack;
}

fn image(uv: vec2<f32>) -> vec4<f32> {
    cell = vec2<f32>(textureDimensions(table)) / vec2<f32>(f32(SHARDS), f32(ROWS));
    core_energy = CORE_BREATH * (1.0 + 0.4 * sin(frame.time * 1.3)) + CORE_KICK * params.kick + CORE_FLARE * params.flare;
    // The core dims just before a kick that is due: the flare comes out of the dark.
    core_energy *= 1.0 - 0.5 * frame.windup * frame.kick_due;
    // The cluster's turn (and a slow nod), cluster frame to world.
    let a = params.turn;
    let tilt = 0.22 * sin(frame.time * 0.07);
    let yaw = mat3x3<f32>(vec3<f32>(cos(a), 0.0, -sin(a)), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(sin(a), 0.0, cos(a)));
    let nod = mat3x3<f32>(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, cos(tilt), sin(tilt)), vec3<f32>(0.0, -sin(tilt), cos(tilt)));
    let spin = nod * yaw;
    let spin_t = transpose(spin);
    let rd_w = ray(uv);
    let ro = spin_t * frame.camera_position.xyz;
    let rd = spin_t * rd_w;

    let hit = trace(ro, rd, NONE);
    if hit.shard == NONE {
        return vec4<f32>(studio(rd_w, false) + core_glow(ro, rd, 1e9), 1.0);
    }
    let s = load(hit.shard);
    let p = ro + rd * hit.t;
    let n = facet_normal(s, hit.facet);
    let vc = voice_color(s.voice);
    let f = fresnel(dot(-rd, n), 0.04);

    // The facet's mirror: the studio and its glints.
    let r = reflect(rd, n);
    let surface = studio(spin * r, true) + glints(r, spin_t);

    // Into the crystal and out again: its thickness tints what shows through.
    let inward = refract(rd, n, 1.0 / IOR);
    let inside = intersect(s, p + inward * 1e-3, inward);
    let thick = max(inside.t_out, 0.0);
    let exit_p = p + inward * (thick + 1e-3);
    let exit_n = facet_normal(s, inside.facet_out);
    var out = refract(inward, -exit_n, IOR);
    // Light trapped inside (total internal reflection) bounces back out bright: brilliance.
    var trapped = 0.0;
    if dot(out, out) < 0.5 {
        out = reflect(inward, -exit_n);
        trapped = 1.0;
    }
    // Each facet the light leaves by shows a different patch of the world: a kaleidoscope of
    // brighter and darker cells inside the stone.
    let shimmer = 0.35 + 1.3 * hash(inside.facet_out * 31u + hit.facet * 7u + hit.shard * 131u);
    // The body color, deeper than the voice's own (light filtered by the stone gets richer).
    let deep = body(s.voice);
    let tint = exp(-thick * ABSORB * (vec3<f32>(1.0) - deep));
    let through = beyond(exit_p, out, out - rd, hit.shard, spin);
    // Its own light, as thick as the shard (relative to its size, so needles glow too), and
    // strongest near the heart of the cluster.
    let heart = 0.45 + 0.9 * exp(-dot(p, p) * 0.35);
    let own = deep * (BASE_GLOW + s.glow * INNER_GLOW) * (1.0 - exp(-thick / s.rad * 0.8)) * heart * shimmer
        + mix(deep, vec3<f32>(1.0), 0.3) * trapped * (0.08 + s.glow * 0.5);
    let lit = core_light(p) * tint;
    var color = surface * f + (through * tint + own + lit) * (1.0 - f);

    // Edges catch the light in rainbow fringes.
    let edge = 1.0 - smoothstep(0.0, EDGE * s.rad, hit.gap);
    let fringe = rainbow(dot(n, rd) * 2.0 + frame.time * 0.05 + s.seed);
    color += edge * (fringe * 0.5 + vc) * EDGE_GLOW * (0.12 + s.glow);

    color += mix(vc, vec3<f32>(1.0), 0.6) * cracks(s, p) * CRACK_GLOW;
    return vec4<f32>(color, 1.0);
}

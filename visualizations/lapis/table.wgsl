// The shard table: each texel of the tiny `table` buffer works out one field group of one
// shard (column = shard, row = field group, see common.wgsl): where its voice has grown it,
// how it is jolted and lit, whether a hit has cracked it.

// Shard shapes: radius, length at rest, growth at full voice, tip length (in radii).
const BASS_RADIUS: f32 = 0.3;
const BASS_REST: f32 = 0.9;
const BASS_GROW: f32 = 1.1;
const BASS_TIP: f32 = 1.4;
const MELODY_RADIUS: f32 = 0.16;
const MELODY_REST: f32 = 1.0;
const MELODY_GROW: f32 = 0.9;
// Extra growth of the spire nearest the melody's pitch, and how wide that pick is.
const MELODY_PICK: f32 = 0.9;
const MELODY_PICK_WIDTH: f32 = 0.06;
const MELODY_TIP: f32 = 2.6;
// Snare plates: wide hexagons squashed across (THIN), short.
const SNARE_RADIUS: f32 = 0.36;
const SNARE_THIN: f32 = 0.22;
const SNARE_REST: f32 = 0.65;
const SNARE_GROW: f32 = 1.1;
const SNARE_TIP: f32 = 0.9;
const HATS_RADIUS: f32 = 0.045;
const HATS_REST: f32 = 0.9;
const HATS_GROW: f32 = 1.8;
const HATS_TIP: f32 = 5.0;
const HATS_GAIN: f32 = 2.5;

// A hit jolts the shard it strikes (one per hit, in turn), its neighbours a little.
const JOLT: f32 = 0.35;
const JOLT_OTHERS: f32 = 0.07;
const JOLT_LENGTH: f32 = 0.35;
// How fast a crack fades, per second.
const CRACK_FADE: f32 = 2.2;

fn direction(elevation: f32, azimuth: f32) -> vec3<f32> {
    return vec3<f32>(cos(elevation) * cos(azimuth), sin(elevation), cos(elevation) * sin(azimuth));
}

// Shard `j` of `n` for voice `v`: its axis, length and look this frame.
fn grow(k: u32, v: u32, j: u32, n: u32, axis: vec3<f32>, len: f32, rad: f32, tip: f32, thin: f32, level: f32) -> Shard {
    let s = heard(v);
    let hits = voice_hits(v);
    let struck = hits % n == j;
    // The jolt: the struck shard kicks aside along a direction new for each hit.
    let kick_dir = (hash3(hits * 97u + k * 13u) - 0.5) * 2.0;
    let jolt = s.y * select(JOLT_OTHERS, JOLT, struck);
    // A slow drift so nothing is ever quite still.
    let drift = vec3<f32>(sin(frame.time * 0.31 + f32(k) * 1.7), cos(frame.time * 0.23 + f32(k) * 2.3), 0.0) * 0.03;
    let w = normalize(axis + kick_dir * jolt + drift);
    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(w.y) > 0.9);
    // A turn of its own about its axis, so the facets don't all face alike.
    let u0 = normalize(cross(up, w));
    let v0 = cross(w, u0);
    let a = hash(k * 7u + 3u) * TAU;
    var sh: Shard;
    sh.u = u0 * cos(a) + v0 * sin(a);
    sh.w = w;
    sh.len = len + s.y * select(JOLT_LENGTH * 0.3, JOLT_LENGTH, struck) * len;
    sh.rad = rad;
    sh.tip = min(tip * rad, sh.len * 0.6);
    sh.thin = thin;
    sh.voice = v;
    // Needles are thin: they need more light to read.
    let gain = select(1.0, HATS_GAIN, v == HATS);
    sh.glow = (level + s.y * select(0.3, 1.0, struck)) * gain;
    sh.crack = select(0.0, exp(-s.w * CRACK_FADE), struck);
    sh.since = s.w;
    let h = hash3(hits * 31u + k);
    sh.impact_angle = h.x * TAU;
    sh.impact_height = sh.len * (0.25 + 0.5 * h.y);
    sh.seed = h.z * 50.0;
    return sh;
}

// Shard `k` of the table: bass line first, then melody, snare, hats.
fn shard_at(k: u32) -> Shard {
    if k < BASS_N {
        let j = k;
        let e = -0.5 - 0.4 * hash(j * 7u + 1u);
        let a = f32(j) * TAU / f32(BASS_N) + 0.5 * (hash(j * 5u + 2u) - 0.5);
        let len = BASS_REST + BASS_GROW * params.bass * (0.8 + 0.4 * hash(j + 40u));
        return grow(k, BASS_LINE, j, BASS_N, direction(e, a), len, BASS_RADIUS * (0.8 + 0.4 * hash(j + 9u)), BASS_TIP, 1.0, params.bass);
    }
    if k < BASS_N + MELODY_N {
        // The crown: the spire nearest the pitch stands tallest, and all rise as it sings higher.
        let j = k - BASS_N;
        let pitch = clamp(params.pitch, 0.0, 1.0);
        let place = f32(j) / f32(MELODY_N - 1u);
        let e = select(0.95 + 0.25 * hash(j + 60u), 1.45, j == 2u);
        let a = f32(j) * TAU / f32(MELODY_N) + 0.3;
        let pick = exp(-(place - pitch) * (place - pitch) / MELODY_PICK_WIDTH);
        let len = (MELODY_REST + params.melody * (MELODY_GROW + MELODY_PICK * pick)) * (0.8 + 0.4 * pitch);
        return grow(k, MELODY, j, MELODY_N, direction(e, a), len, MELODY_RADIUS, MELODY_TIP, 1.0, params.melody * (0.6 + 0.6 * pick));
    }
    if k < BASS_N + MELODY_N + SNARE_N {
        let j = k - BASS_N - MELODY_N;
        let e = -0.1 + 0.35 * hash(j + 80u);
        let a = f32(j) * TAU / f32(SNARE_N) + 0.785;
        let len = SNARE_REST + SNARE_GROW * params.snare;
        return grow(k, SNARE, j, SNARE_N, direction(e, a), len, SNARE_RADIUS, SNARE_TIP, SNARE_THIN, params.snare);
    }
    let j = k - BASS_N - MELODY_N - SNARE_N;
    let e = -0.35 + 1.2 * hash(j + 100u);
    let a = f32(j) * TAU / f32(HATS_N) + 0.39 + 0.4 * (hash(j + 120u) - 0.5);
    let len = HATS_REST + HATS_GROW * params.hats * (0.7 + 0.6 * hash(j + 140u));
    return grow(k, HATS, j, HATS_N, direction(e, a), len, HATS_RADIUS, HATS_TIP, 1.0, params.hats);
}

fn image(uv: vec2<f32>) -> vec4<f32> {
    // The table spans the whole buffer: a texel per cell (`size` in visualization.toml).
    let col = min(u32(uv.x * f32(SHARDS)), SHARDS - 1u);
    let row = min(u32((1.0 - uv.y) * f32(ROWS)), ROWS - 1u);
    let s = shard_at(col);
    switch row {
        case 0u: { return vec4<f32>(s.w * s.len, s.rad); }
        case 1u: { return vec4<f32>(s.u, 0.0); }
        case 2u: { return vec4<f32>(s.tip, s.thin, s.glow, s.crack); }
        case 3u: { return vec4<f32>(s.since, f32(s.voice), s.impact_angle, s.impact_height); }
        default: {
            // The first shard's cell also holds how far the cluster reaches from its center:
            // the geode pass skips every shard for a ray that passes further out.
            var reach = 0.0;
            if col == 0u {
                for (var k = 0u; k < SHARDS; k++) {
                    let other = shard_at(k);
                    reach = max(reach, other.len + other.rad * CAPSULE);
                }
            }
            return vec4<f32>(s.seed, reach, 0.0, 0.0);
        }
    }
}

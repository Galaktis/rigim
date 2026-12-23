// ---- Rigim prelude ---------------------------------------------------------------------
// Prepended to every visualization shader: what the music is doing, the camera, the
// visualization's own `params`, and a few helpers. Visualization code starts after it.

struct Frame {
    // Seconds since the visualization was switched to (it starts over each time), and since
    // the last frame.
    time: f32,
    delta: f32,
    // Size of the picture, in pixels: the window's (times the render scale), also in a pass
    // that draws into a smaller buffer. `target_size()` is the size a pass draws into.
    resolution: vec2<f32>,
    // Loudness after automatic gain, the peak sample, coarse levels: all 0..1.
    level: f32,
    peak: f32,
    bass: f32,
    mid: f32,
    treble: f32,
    // Attack strength right now (drums, plucked notes), 0..1.
    onset: f32,
    // 1 on each beat, falling to 0 before the next.
    beat: f32,
    // Position between beats: 0 on the beat, rising to 1 just before the next.
    beat_phase: f32,
    // Tempo (0 while unknown) and how sure the tracker is (0..1).
    bpm: f32,
    confidence: f32,
    // 1 while nothing plays.
    silence: f32,
    // Beats so far.
    beats: f32,
    // The quality the viewer chose: TIER_LOW, TIER_HIGH or TIER_ULTRA. Buffers and particle
    // counts follow it by themselves; use it to do less per pixel on `low` (fewer steps).
    tier: f32,
    // Seconds to the next beat (1000 while no tempo is known), and the rise before it: 0,
    // then 0 to 1 over the last 0.18 s, 0 again on the beat. For gestures that gather before
    // the hit. See also `beat_ahead(t)`.
    beat_in: f32,
    windup: f32,
    // The bar of four beats: `bar` is 1 on its first beat, falling to 0 before the next
    // bar's (and 0 while no beat of the four stands out); `bar_phase` is 0 on the first
    // beat, rising to 1; bars so far; how much the first beat stands out (0..1).
    bar: f32,
    bar_phase: f32,
    bars: f32,
    bar_confidence: f32,
    // How likely a kick is on the next beat (0..1): it fell there in the last two bars.
    kick_due: f32,
    // The song's larger shape: how much it is building up (0..1: denser drums, a brighter
    // sound, the bass falling away); drops so far (the bass and the kick back after a
    // build-up) and changes of section so far; seconds since the last drop (1000 before the
    // first).
    buildup: f32,
    drops: f32,
    sections: f32,
    since_drop: f32,
    // The key: its root (0 = C, 1 = C sharp … 11 = B), 1 if minor, how well the music of the
    // last seconds fits it (0..1), and its place on the circle of fifths (0..1: related keys
    // are neighbours, a minor key sits with its relative major; it turns smoothly when the
    // key changes). See `key_color()`.
    key: f32,
    key_minor: f32,
    key_confidence: f32,
    key_hue: f32,
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    camera_position: vec4<f32>,
    // The camera's right and up directions, for camera-facing sprites.
    camera_right: vec4<f32>,
    camera_up: vec4<f32>,
}

struct Audio {
    // 64 log-spaced bands, 20 Hz to 20 kHz, each 0..1. Prefer `band(x)`.
    bands: array<f32, 64>,
    // The latest 512 samples, -1..1, oldest first. Prefer `wave(x)`.
    waveform: array<f32, 512>,
    // The mix split into voices (KICK, SNARE, HATS, BASS_LINE, MELODY). Prefer `voice(i)`.
    voices: array<vec4<f32>, 8>,
    // Hits so far per voice. Prefer `voice_hits(i)`.
    hits: array<u32, 8>,
    // How much each of the twelve notes sounds, C first, the strongest at 1. Prefer
    // `chroma(i)`.
    chroma: array<f32, 12>,
    // The chord: x its root (0 = C), y 1 if minor, z seconds since it changed (1000 before
    // the first change), w changes so far.
    chord: vec4<f32>,
    // Per band, in stereo: where it sits between the speakers (-1 left, 0 centered, 1
    // right) and how wide it is (0 a point, 1 two unrelated channels). All 0 for a mono
    // source. Prefer `pan(x)` and `width(x)`.
    pan: array<f32, 64>,
    width: array<f32, 64>,
    // Per voice, seconds since each of its last four hits, the latest first (1000 where
    // there was none). Prefer `voice_hit_age(i, k)`.
    hit_ages: array<vec4<f32>, 8>,
    // The history texture: x its newest row, y how far toward the next one (0..1), z rows
    // per second, w rows kept. Prefer `band_ago(x, seconds)` and `voice_ago(v, seconds)`.
    history: vec4<f32>,
}

// What this pass draws into.
struct RigimTarget {
    size: vec2<f32>,
    texel: vec2<f32>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read> audio: Audio;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var rigim_sampler: sampler;
// The visualization's `[clocks.<name>]`: `clocks.<name>.tick`, `.fract`, `.started`.
@group(0) @binding(4) var<uniform> clocks: Clocks;
@group(0) @binding(5) var<uniform> rigim_target: RigimTarget;
// The spectrum and the voices' levels over the last seconds: a row per tick, as a ring.
@group(0) @binding(6) var rigim_history: texture_2d<f32>;
// Random values on a lattice that repeats every NOISE_SIDE cells, four to a cell.
@group(0) @binding(7) var rigim_noise: texture_3d<f32>;
@group(0) @binding(8) var rigim_wrapping: sampler;

// How far back the history goes, in seconds.
const HISTORY_SECONDS: f32 = 17.0;

// Column `column` of the history as it was `seconds` ago, smooth between rows.
fn rigim_history_at(column: u32, seconds: f32) -> f32 {
    let rows = u32(audio.history.w);
    // The newest row is already `history.y` of a tick old.
    let back = clamp(seconds * audio.history.z - audio.history.y, 0.0, f32(rows - 2u));
    let whole = u32(floor(back));
    let newest = u32(audio.history.x) + rows;
    let a = textureLoad(rigim_history, vec2<u32>(column, (newest - whole) % rows), 0).x;
    let b = textureLoad(rigim_history, vec2<u32>(column, (newest - whole - 1u) % rows), 0).x;
    return mix(a, b, fract(back));
}

// The spectrum at `x` as `band(x)` gave it `seconds` ago (up to HISTORY_SECONDS; 0 before
// Rigim started): a spectrogram, a landscape of the last seconds, an echo of the sound.
// Kept by the engine, the same for every visualization: no particles or buffers to spend.
fn band_ago(x: f32, seconds: f32) -> f32 {
    let at = clamp(x, 0.0, 1.0) * 63.0;
    let i = u32(floor(at));
    let j = min(i + 1u, 63u);
    return mix(rigim_history_at(i, seconds), rigim_history_at(j, seconds), fract(at));
}

// How loud voice `v` was `seconds` ago (`voice(v).x` then).
fn voice_ago(v: u32, seconds: f32) -> f32 {
    return rigim_history_at(64u + min(v, 7u), seconds);
}

// The size in pixels of what this pass draws into: the buffer it targets (as large as it
// really is, after the render scale and the tier), or the picture. For a simulation's pass
// (a compute shader draws nothing), its particles' target.
fn target_size() -> vec2<f32> {
    return rigim_target.size;
}

// One pixel of that target, in `uv` units: the step to a neighbouring pixel.
fn target_texel() -> vec2<f32> {
    return rigim_target.texel;
}

// Voices: the mix split into instruments, roughly.
const KICK: u32 = 0u;
const SNARE: u32 = 1u;
const HATS: u32 = 2u;
const BASS_LINE: u32 = 3u;
const MELODY: u32 = 4u;
const VOICE_COUNT: u32 = 5u;

const TIER_LOW: f32 = 0.0;
const TIER_HIGH: f32 = 1.0;
const TIER_ULTRA: f32 = 2.0;

// One of three counts by the quality tier (steps of a march, taps of a blur).
fn by_tier(low: i32, high: i32, ultra: i32) -> i32 {
    if frame.tier < 0.5 {
        return low;
    }
    return select(ultra, high, frame.tier < 1.5);
}

// How much note `i` sounds right now (0 = C, 1 = C sharp … 11 = B), 0..1.
fn chroma(i: u32) -> f32 {
    return audio.chroma[i % 12u];
}

// A color for the key the music is in: the hue walks the circle of fifths, so related keys
// have neighbouring colors and a modulation turns the palette a little, slowly. Minor keys
// are cooler and darker. Fades to a neutral grey while the key is unsure.
fn key_color() -> vec3<f32> {
    let hue = frame.key_hue + 0.04 * frame.key_minor;
    let color = 0.5 + 0.5 * cos(TAU * (hue + vec3<f32>(0.0, 0.33, 0.67)));
    let shaded = color * (1.0 - 0.25 * frame.key_minor);
    return mix(vec3<f32>(0.5), shaded, smoothstep(0.2, 0.6, frame.key_confidence));
}

// `frame.beat` as it will be `seconds` from now (or was, if negative), at this tempo: what
// to draw now for something that takes that long to arrive.
fn beat_ahead(seconds: f32) -> f32 {
    if frame.bpm <= 0.0 {
        return 0.0;
    }
    let phase = fract(frame.beat_phase + seconds * frame.bpm / 60.0);
    let sure = smoothstep(0.2, 0.5, frame.confidence) * (1.0 - frame.silence);
    let fall = 1.0 - phase;
    return fall * fall * fall * sure;
}

const PI: f32 = 3.14159265358979;
const TAU: f32 = 6.28318530717959;

// The spectrum at `x` (0 = 20 Hz, 1 = 20 kHz, log scale), smoothly interpolated.
fn band(x: f32) -> f32 {
    let at = clamp(x, 0.0, 1.0) * 63.0;
    let i = u32(floor(at));
    let j = min(i + 1u, 63u);
    return mix(audio.bands[i], audio.bands[j], fract(at));
}

// Where the sound at `x` of the spectrum sits between the speakers: -1 left, 0 centered,
// 1 right (0 for a mono source). `pan(voice_x(KICK))` places a voice.
fn pan(x: f32) -> f32 {
    let at = clamp(x, 0.0, 1.0) * 63.0;
    let i = u32(floor(at));
    let j = min(i + 1u, 63u);
    return mix(audio.pan[i], audio.pan[j], fract(at));
}

// How wide the sound at `x` of the spectrum is: 0 a point (wherever it is panned), 1 two
// unrelated channels (a wide reverb, doubled guitars).
fn width(x: f32) -> f32 {
    let at = clamp(x, 0.0, 1.0) * 63.0;
    let i = u32(floor(at));
    let j = min(i + 1u, 63u);
    return mix(audio.width[i], audio.width[j], fract(at));
}

// The waveform at `x` (0 = oldest, 1 = newest sample).
fn wave(x: f32) -> f32 {
    let at = clamp(x, 0.0, 1.0) * 511.0;
    let i = u32(floor(at));
    let j = min(i + 1u, 511u);
    return mix(audio.waveform[i], audio.waveform[j], fract(at));
}

// One voice: x its level (0..1), y a pulse (1 on each hit, falling over ~0.1 s), z its pitch
// (0..1, low to high in its range; for drums, how bright), w seconds since its last hit.
fn voice(i: u32) -> vec4<f32> {
    return audio.voices[min(i, 7u)];
}

// Each voice's color, so every shipped visualization speaks the same language: kick ember,
// snare ivory, hats sky blue, bass line violet, melody gold.
fn voice_color(v: u32) -> vec3<f32> {
    switch v {
        case 0u: { return vec3<f32>(1.0, 0.3, 0.08); }
        case 1u: { return vec3<f32>(1.0, 0.86, 0.68); }
        case 2u: { return vec3<f32>(0.25, 0.8, 1.0); }
        case 3u: { return vec3<f32>(0.5, 0.25, 1.0); }
        default: { return vec3<f32>(1.0, 0.66, 0.15); }
    }
}

// A frequency in Hz as a spectrum position, as `band(x)` reads it (0 = 20 Hz, 1 = 20 kHz).
fn spectrum_x(hz: f32) -> f32 {
    return log2(hz / 20.0) / log2(1000.0);
}

// The part of the spectrum a voice covers, as spectrum positions.
fn voice_range(v: u32) -> vec2<f32> {
    switch v {
        case 0u: { return vec2<f32>(spectrum_x(35.0), spectrum_x(150.0)); }
        case 1u: { return vec2<f32>(spectrum_x(150.0), spectrum_x(5000.0)); }
        case 2u: { return vec2<f32>(spectrum_x(5000.0), spectrum_x(16000.0)); }
        case 3u: { return vec2<f32>(spectrum_x(35.0), spectrum_x(250.0)); }
        default: { return vec2<f32>(spectrum_x(250.0), spectrum_x(5000.0)); }
    }
}

// Where voice `v` is in the spectrum right now: its pitch, placed in its range.
fn voice_x(v: u32) -> f32 {
    let r = voice_range(v);
    return mix(r.x, r.y, voice(v).z);
}

// The color of the spectrum at `x`: the voices playing there, each in its color, weighted by
// how loud it is (and flaring on its hits). Quiet, it falls back to a plain low-to-high hue.
fn spectrum_color(x: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    var weight = 0.0;
    for (var v = 0u; v < VOICE_COUNT; v++) {
        let r = voice_range(v);
        let inside = smoothstep(r.x - 0.04, r.x + 0.02, x) * (1.0 - smoothstep(r.y - 0.02, r.y + 0.04, x));
        let s = voice(v);
        let w = inside * (s.x * s.x + s.y);
        sum += voice_color(v) * w;
        weight += w;
    }
    let plain = mix(vec3<f32>(0.2, 0.35, 1.0), vec3<f32>(0.9, 0.55, 0.3), x);
    return mix(plain, sum / max(weight, 1e-4), smoothstep(0.0, 0.3, weight));
}

// Hits of voice `i` so far: changes exactly once per hit, the same in every pass and particle
// (a seed for "this hit", or an index to append at).
fn voice_hits(i: u32) -> u32 {
    return audio.hits[min(i, 7u)];
}

// Seconds since voice `i`'s hit number `k` counting back (0 the latest, as `voice(i).w`; up
// to 3), 1000 where there was none: echoes, ripples that overlap, a rhythm drawn as marks.
fn voice_hit_age(i: u32, k: u32) -> f32 {
    return audio.hit_ages[min(i, 7u)][min(k, 3u)];
}

// A ring of `count` slots filled one per tick of clock `c` (slot `c.tick % count` now): how
// many ticks ago `slot` was filled...
fn ring_age(c: Clock, slot: u32, count: u32) -> u32 {
    return (c.tick % count + count - slot % count) % count;
}

// ...and whether it is to be filled this frame: true once per lap for each slot, also for
// the slots a slow frame went past, so a ring never keeps a stale entry.
fn ring_due(c: Clock, slot: u32, count: u32) -> bool {
    return ring_age(c, slot, count) < c.started;
}

// Width over height of the target.
fn aspect() -> f32 {
    return frame.resolution.x / max(frame.resolution.y, 1.0);
}

// A pseudo-random number in 0..1 from an integer (PCG hash).
fn hash(n: u32) -> f32 {
    var x = n * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    x = (x >> 22u) ^ x;
    return f32(x) / 4294967295.0;
}

// Three pseudo-random numbers in 0..1.
fn hash3(n: u32) -> vec3<f32> {
    return vec3<f32>(hash(n), hash(n ^ 0x9e3779b9u), hash(n ^ 0x7f4a7c15u));
}

fn hash_vec3(p: vec3<f32>) -> f32 {
    let q = vec3<u32>(bitcast<u32>(p.x), bitcast<u32>(p.y), bitcast<u32>(p.z));
    return hash(q.x ^ hash_u(q.y ^ hash_u(q.z)));
}

fn hash_u(n: u32) -> u32 {
    var x = n * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return (x >> 22u) ^ x;
}

// Smooth 3D value noise, -1..1.
fn noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let c = vec2<f32>(0.0, 1.0);
    let n000 = hash_vec3(i);
    let n100 = hash_vec3(i + c.yxx);
    let n010 = hash_vec3(i + c.xyx);
    let n110 = hash_vec3(i + c.yyx);
    let n001 = hash_vec3(i + c.xxy);
    let n101 = hash_vec3(i + c.yxy);
    let n011 = hash_vec3(i + c.xyy);
    let n111 = hash_vec3(i + c.yyy);
    let x00 = mix(n000, n100, u.x);
    let x10 = mix(n010, n110, u.x);
    let x01 = mix(n001, n101, u.x);
    let x11 = mix(n011, n111, u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z) * 2.0 - 1.0;
}

// How many cells the noise volume has a side (as NOISE_SIDE in render.rs).
const NOISE_SIDE: f32 = 64.0;

// The noise volume at `p`: four smooth noises in 0..1, in one filtered fetch.
fn noise_fetch(p: vec3<f32>) -> vec4<f32> {
    let i = floor(p);
    let f = p - i;
    // The same smooth step between lattice points as `noise`.
    let u = f * f * (3.0 - 2.0 * f);
    let wrapped = i - NOISE_SIDE * floor(i / NOISE_SIDE);
    return textureSampleLevel(rigim_noise, rigim_wrapping, (wrapped + u + 0.5) / NOISE_SIDE, 0.0);
}

// Smooth 3D value noise, -1..1, from a volume: one fetch where `noise` works out eight
// hashes, so several times cheaper where it is used per pixel. It looks like `noise` but is
// not the same field, it repeats every 64 units, and it is coarser (steps of about 0.01):
// use it for soft things (patches, glows, grain), and `noise` for thin lines and thresholds.
fn soft_noise(p: vec3<f32>) -> f32 {
    return noise_fetch(p).x * 2.0 - 1.0;
}

// `flow`, from the noise volume: one fetch for the three directions (see `soft_noise`).
fn soft_flow(p: vec3<f32>) -> vec3<f32> {
    return noise_fetch(p).yzw * 2.0 - 1.0;
}

// A smooth flow direction at `p` (curl-like, built from three noises).
fn flow(p: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        noise(p + vec3<f32>(17.1, 0.0, 0.0)),
        noise(p + vec3<f32>(0.0, 31.7, 0.0)),
        noise(p + vec3<f32>(0.0, 0.0, 47.3)),
    );
}

// A cosine palette (Iñigo Quilez's formula): `t` in 0..1 walks through colors.
fn palette(t: f32, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    return a + b * cos(TAU * (c * t + d));
}

// `x` squared. Not `pow(x, 2.0)`: WGSL's `pow` of a negative base is undefined (NaN on some
// drivers), and a square is where negative bases turn up.
fn sq(x: f32) -> f32 {
    return x * x;
}

fn rotate2(p: vec2<f32>, angle: f32) -> vec2<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

// `v` turned by `angle` about the x axis, and about the y axis.
fn turn_x(v: vec3<f32>, angle: f32) -> vec3<f32> {
    let yz = rotate2(v.yz, angle);
    return vec3<f32>(v.x, yz.x, yz.y);
}

fn turn_y(v: vec3<f32>, angle: f32) -> vec3<f32> {
    let xz = rotate2(v.xz, angle);
    return vec3<f32>(xz.x, v.y, xz.y);
}

// `rgb` turned round the color wheel by `turns` (keeps its brightness).
fn hue_shift(rgb: vec3<f32>, turns: f32) -> vec3<f32> {
    let k = vec3<f32>(0.57735);
    let a = turns * TAU;
    let c = cos(a);
    return max(rgb * c + cross(k, rgb) * sin(a) + k * dot(k, rgb) * (1.0 - c), vec3<f32>(0.0));
}

// A voice as `voice(v)` gives it, its `w` (seconds since its last hit) capped at a minute:
// safe to multiply and to keep in a half-float buffer, where 1000 is not.
fn heard(v: u32) -> vec4<f32> {
    let s = voice(v);
    return vec4<f32>(s.xyz, min(s.w, 60.0));
}

// Whether all four are real numbers: check a particle's state before keeping it.
fn finite4(v: vec4<f32>) -> bool {
    return is_finite(v.x) && is_finite(v.y) && is_finite(v.z) && is_finite(v.w);
}

// A random direction (a point of the unit sphere) from an integer.
fn random_direction(n: u32) -> vec3<f32> {
    let r = hash3(n);
    let z = r.x * 2.0 - 1.0;
    let a = r.y * TAU;
    let s = sqrt(max(1.0 - z * z, 0.0));
    return vec3<f32>(s * cos(a), z, s * sin(a));
}

// Point `i` of `n` spread evenly over the unit sphere (a golden-ratio spiral; the fraction
// is done in integers, so it stays exact for millions of points).
fn fibonacci_sphere(i: u32, n: u32) -> vec3<f32> {
    let y = 1.0 - 2.0 * (f32(i) + 0.5) / f32(n);
    let s = sqrt(max(1.0 - y * y, 0.0));
    let turn = f32(i * 2654435769u) / 4294967296.0 * TAU;
    return vec3<f32>(s * cos(turn), y, s * sin(turn));
}

// Corner `c` (0..3, going round) of a square: -1 or 1 each way. For boxes drawn as outlines.
fn box_corner(c: u32) -> vec2<f32> {
    let sx = select(-1.0, 1.0, c == 1u || c == 2u);
    let sz = select(-1.0, 1.0, c >= 2u);
    return vec2<f32>(sx, sz);
}

// A cheap hash of a position, 0..1 (after Dave Hoskins), and a smooth noise built on it,
// 0..1: far fewer operations than `hash_vec3` and `noise`, for a march that reads the noise
// many times per pixel. Coarser: it repeats and shows patterns sooner.
fn fast_hash(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
}

fn fast_noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = mix(fast_hash(i), fast_hash(i + vec3<f32>(1.0, 0.0, 0.0)), u.x);
    let b = mix(fast_hash(i + vec3<f32>(0.0, 1.0, 0.0)), fast_hash(i + vec3<f32>(1.0, 1.0, 0.0)), u.x);
    let c = mix(fast_hash(i + vec3<f32>(0.0, 0.0, 1.0)), fast_hash(i + vec3<f32>(1.0, 0.0, 1.0)), u.x);
    let d = mix(fast_hash(i + vec3<f32>(0.0, 1.0, 1.0)), fast_hash(i + vec3<f32>(1.0, 1.0, 1.0)), u.x);
    return mix(mix(a, b, u.y), mix(c, d, u.y), u.z);
}

// ---- Distances, for raymarched shapes ----

// The smaller of two distances, blended over `k` where they meet: shapes melt together.
fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

// From `p` to the segment `a`–`b`, in 2D.
fn segment_distance(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let ab = b - a;
    let t = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-6), 0.0, 1.0);
    return length(p - a - ab * t);
}

// To a rectangle of half-size `b` around the origin, in 2D (negative inside).
fn box2(p: vec2<f32>, b: vec2<f32>) -> f32 {
    let d = abs(p) - b;
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0);
}

// To a 2D shape (its distance `d2`) extruded `half` either way along z.
fn extrude(d2: f32, z: f32, half: f32) -> f32 {
    let w = vec2<f32>(d2, abs(z) - half);
    return min(max(w.x, w.y), 0.0) + length(max(w, vec2<f32>(0.0)));
}

// To a capsule from `a` to `b` of radius `r`.
fn capsule(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

// How much a surface mirrors at this angle (Schlick): `cos_i` the cosine between the view
// and the normal, `f0` what it mirrors seen straight on (0.04 for glass and water).
fn fresnel(cos_i: f32, f0: f32) -> f32 {
    let x = 1.0 - clamp(cos_i, 0.0, 1.0);
    return f0 + (1.0 - f0) * x * x * x * x * x;
}

// A darkening toward the corners, to multiply a color by: 1 within `inner` of the center,
// `1 - amount` beyond `outer` (distances in picture heights; 0.5 is the top edge). On a screen
// wider than 16:9 the sides are not darkened more than a 16:9 screen's corners.
fn vignette(uv: vec2<f32>, inner: f32, outer: f32, amount: f32) -> f32 {
    let p = (uv - 0.5) * vec2<f32>(min(aspect(), 16.0 / 9.0), 1.0);
    return 1.0 - amount * smoothstep(inner, outer, length(p));
}

// Reads a buffer at `uv` (0..1, y up), filtered. (A fullscreen pass names its buffers in
// `inputs`; code shared with particle shaders can hold a function that takes one.)
fn look(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(t, rigim_sampler, vec2<f32>(uv.x, 1.0 - uv.y), 0.0);
}

// Projects a world position to the target: xy in 0..1 (y up), z the depth, w the clip w.
fn project(world: vec3<f32>) -> vec4<f32> {
    let clip = frame.view_proj * vec4<f32>(world, 1.0);
    let ndc = clip.xyz / clip.w;
    return vec4<f32>(ndc.xy * 0.5 + 0.5, ndc.z, clip.w);
}

// The direction of the camera ray through `uv` (0..1, y up).
fn ray(uv: vec2<f32>) -> vec3<f32> {
    let ndc = vec4<f32>(uv * 2.0 - 1.0, 1.0, 1.0);
    let world = frame.inverse_view_proj * ndc;
    return normalize(world.xyz / world.w - frame.camera_position.xyz);
}
// Whether `x` is a real number (not NaN or infinite), by its bits: compilers may fold `x != x`.
fn is_finite(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7f800000u) != 0x7f800000u;
}

// Every pixel a visualization outputs goes through this: a NaN would spread through the bloom
// into a black screen (and stay forever in a feedback buffer). Also within half floats' range.
fn rigim_clean(c: vec4<f32>) -> vec4<f32> {
    var out = vec4<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        if is_finite(c[k]) {
            out[k] = clamp(c[k], -60000.0, 60000.0);
        }
    }
    return out;
}
// ---- End of the prelude ------------------------------------------------------------------

// Shared by Lapis's shaders: the shard table's layout and what a shard is.
//
// The table pass works out every shard once per frame (table.wgsl) and writes it into a tiny
// buffer, one column per shard and one row per field group; the geode pass reads it back for
// each pixel instead of working all 23 out again.

// How many shards each voice grows, in this order in the shard table.
const BASS_N: u32 = 6u;
const MELODY_N: u32 = 5u;
const SNARE_N: u32 = 4u;
const HATS_N: u32 = 8u;
const SHARDS: u32 = 23u;
const NONE: u32 = 99u;

// Rows per shard in the table: (axis times length, radius), (facing), (tip, thinness, glow,
// crack), (seconds since the crack, voice, impact angle, impact height), (seed).
const ROWS: u32 = 5u;

// The capsule that bounds a shard for a ray: this many radii round its axis.
const CAPSULE: f32 = 1.16;

struct Shard {
    u: vec3<f32>,
    v: vec3<f32>,
    w: vec3<f32>,
    len: f32,
    rad: f32,
    tip: f32,
    thin: f32,
    voice: u32,
    // How lit it is (its voice's level and hit), and its crack: strength, age, where it began.
    glow: f32,
    crack: f32,
    since: f32,
    // Where the crack began: round the axis, and how far up it.
    impact_angle: f32,
    impact_height: f32,
    seed: f32,
}


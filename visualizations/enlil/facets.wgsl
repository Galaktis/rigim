// A shard is a glass triangle drawn in outline (one streak per edge), lying on the surface
// and turning in its plane. Flung, it tips over and tumbles; the snare ring swells the shards
// it passes, the hats make them flicker sky blue.

const SIZE: f32 = 0.06;
const EDGE: f32 = 0.0028;
const SHARD_LIGHT: f32 = 1.7;
// How much the snare ring and the hats grow a shard.
const RING_GROW: f32 = 1.4;
const HATS_GROW: f32 = 0.6;

// The shard's corner `k` (0, 1 or 2).
fn corner(p: Particle, k: u32, size: f32) -> vec3<f32> {
    let n = normalize(p.position.xyz);
    var side = cross(n, vec3<f32>(0.0, 1.0, 0.0));
    if dot(side, side) < 1e-4 {
        side = vec3<f32>(1.0, 0.0, 0.0);
    }
    side = normalize(side);
    let other = cross(n, side);
    // Tipped over by velocity.w about its own side axis.
    let tipped = other * cos(p.velocity.w) + n * sin(p.velocity.w);
    let a = p.data.w + f32(k) * TAU / 3.0;
    return p.position.xyz + (side * cos(a) + tipped * sin(a)) * size;
}

fn streak(p: Particle, i: u32, k: u32) -> Streak {
    if p.position.w == 0.0 {
        return Streak(vec3<f32>(0.0), vec3<f32>(0.0), 0.0, vec4<f32>(0.0));
    }
    let d = normalize(p.position.xyz);
    let hats = voice(HATS);
    let flicker = step(0.6, fract(p.data.y * 37.0 + frame.time * 7.0)) * (hats.x * hats.x + hats.y);
    let ring = snare_ring(d);
    let size = SIZE * (0.75 + p.data.y * 0.5) * (1.0 + ring * RING_GROW + flicker * HATS_GROW);
    let a = corner(p, k, size);
    let b = corner(p, (k + 1u) % 3u, size);
    let sky = voice_color(HATS) * flicker * 0.25;
    let color = (p.color.rgb * statue(p.position.xyz) + sky) * SHARD_LIGHT;
    return Streak(a, b, EDGE, vec4<f32>(color, 1.0));
}

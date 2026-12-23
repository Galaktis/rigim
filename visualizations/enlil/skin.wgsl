// The dust: each grain a fine point, stretched into a stroke along its motion when the kick
// throws it, lit like a statue. The hats make grains jump off the surface for a frame, like
// sand on a speaker cone, and catch sky-blue light as they do.

const WIDTH: f32 = 0.0045;
// Seconds of motion the stroke shows.
const TAIL: f32 = 0.014;
// How far the hats throw a grain, at full level and on a hit.
const HOP: f32 = 0.05;
const HOP_HIT: f32 = 0.12;
// Fraction of the grains the hats touch.
const SAND: f32 = 0.35;
// How much a stroke dims per unit of length.
const SPREAD: f32 = 10.0;
// The dust is the body, dimmer than the shards.
const DUST_LIGHT: f32 = 0.65;

fn streak(p: Particle, i: u32, k: u32) -> Streak {
    if p.position.w == 0.0 {
        return Streak(vec3<f32>(0.0), vec3<f32>(0.0), 0.0, vec4<f32>(0.0));
    }
    let pos = p.position.xyz;
    let hats = voice(HATS);
    // A new random hop every frame, only for the outer skin's grains.
    let tick = u32(frame.time * 60.0);
    let r = hash((i * 2246822519u) ^ (tick * 3266489917u));
    let grain = step(1.0 - SAND, p.data.y) * (1.0 - p.data.x);
    let hop = r * r * r * (hats.x * hats.x * HOP + hats.y * HOP_HIT) * grain;
    let start = pos + normalize(pos) * hop;
    // Only flung grains draw a tail: the body's own turning and rolling would smear it all.
    let v = p.velocity.xyz;
    let end = start - v * TAIL * smoothstep(2.5, 6.0, length(v));
    let sky = voice_color(HATS) * hop * 12.0;
    // A long stroke spreads its light over more pixels: keep its total light about the same.
    let spread = 1.0 / (1.0 + distance(start, end) * SPREAD);
    let color = (p.color.rgb * statue(pos) * DUST_LIGHT + sky) * spread;
    return Streak(start, end, WIDTH, vec4<f32>(color, 1.0));
}

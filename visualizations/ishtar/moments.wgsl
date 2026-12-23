// Moments: twenty times a second (`clocks.moment`), each voice drops one where it is. Particle
// `i` belongs to voice `i % VOICE_COUNT`; the particles of a voice are a ring, the oldest
// reborn as now.

// How much of the way each new moment goes to where its voice is now (the rest is where the
// thread already was): drums flicker, notes glide.
const DRUM_FOLLOW: f32 = 0.45;
const NOTE_FOLLOW: f32 = 0.2;

// Where voice `v` sits now: round the circle with time; as high as where it sounds in the
// spectrum (kick at the bottom, hats at the top, the melody climbing and falling between);
// the louder, the farther out.
fn place(v: u32, s: vec4<f32>, t: f32) -> vec3<f32> {
    let angle = params.swirl + f32(v) * 0.05;
    let out = vec3<f32>(cos(angle), 0.0, sin(angle));
    // Louder: farther out, and the whole figure stretches taller.
    // (Before each beat the threads draw in a little: the rungs tie them as they open.)
    let radius = (0.9 + s.x * 2.2) * (1.0 - 0.08 * frame.windup);
    let height = (voice_x(v) - 0.5) * 6.0 * (0.7 + 0.6 * params.breath);
    let base = out * radius + vec3<f32>(0.0, height, 0.0);
    // The volume itself breathes: threads billow in and out of the circle with the music.
    let billow = flow(base * 0.5 + vec3<f32>(t * 0.25, f32(v), 0.0)) * (0.2 + params.breath * 1.1);
    return base + billow;
}

fn simulate(i: u32) {
    let moments = arrayLength(&particles) / VOICE_COUNT;
    let v = i % VOICE_COUNT;
    var p = particles[i];
    // Its turn comes once a lap (a slow frame gives several moments their turn at once).
    if i / VOICE_COUNT >= moments || !ring_due(clocks.moment, i / VOICE_COUNT, moments) {
        return;
    }
    let s = voice(v);
    let t = frame.time;
    // The thread's path (velocity.xyz) glides toward the voice; a hit kicks the star outward.
    let ring = moments * VOICE_COUNT;
    let before = particles[(i + ring - VOICE_COUNT) % ring];
    let aim = place(v, s, t);
    let follow = select(NOTE_FOLLOW, DRUM_FOLLOW, v <= HATS);
    var path = aim;
    if before.position.w > 0.0 {
        // Keep the angle (time) exact: glide only in height and distance.
        let r_before = length(before.velocity.xz);
        let r = mix(r_before, length(aim.xz), follow);
        path = vec3<f32>(normalize(aim.xz).x * r, mix(before.velocity.y, aim.y, follow), normalize(aim.xz).y * r);
    }
    p.velocity = vec4<f32>(path, 0.0);
    let out = vec3<f32>(normalize(path.xz).x, 0.0, normalize(path.xz).y);
    p.position = vec4<f32>(path + out * s.y * 0.8, 1.0);
    // Voice, level, hit pulse, and whether this moment is on a beat.
    p.color = vec4<f32>(f32(v), s.x, s.y, frame.beat);
    p.data = vec4<f32>(0.0, 0.0, frame.silence, 0.0);
    particles[i] = p;
}

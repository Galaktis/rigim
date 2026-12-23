// The tablet: eight times a second, each voice carves one moment of itself into a wall that
// coils outward (an Archimedean spiral: the past inside, the present at the outer end). The
// moments of a voice are a ring; nothing moves once carved. After the ring come the present
// blade (the spectrum now), one star per voice, and the director, which chooses the view.
// The geometry is in common.wgsl.

// How much of the way each moment goes to where its voice is now: notes glide, drums hold.
const NOTE_FOLLOW: f32 = 0.35;
const DRUM_FOLLOW: f32 = 0.25;
// The same for a moment's level, so ribbons swell instead of jittering.
const LEVEL_FOLLOW: f32 = 0.45;

// The view's cycle: following the present, rising over the whole sculpture, then looking
// back at the loudest stretch of the past (at least MEMORY_MIN_AGE seconds old) from beside
// the present, so the present never leaves the screen.
const CYCLE: f32 = 64.0;
const MEMORY_MIN_AGE: f32 = 25.0;
// The present sits right of center: the view aims this far back along the wall.
const LEAD: f32 = 1.4;
// Where in the cycle the look back begins.
const MEMORY_START: f32 = 0.6;

// Where voice `v` wants to be on the wall now. Drums keep to their own band of the wall (kick
// low, snare high, hats on the crest), only their brightness nudging them; notes follow pitch.
fn target_height(v: u32) -> f32 {
    let s = voice(v);
    let r = voice_range(v);
    switch v {
        case 0u: { return mix(r.x, r.y, 0.3 + s.z * 0.2) * HEIGHT; }
        case 1u: { return mix(r.x, r.y, 0.68 + s.z * 0.12) * HEIGHT; }
        case 2u: { return mix(r.x, r.y, 0.45 + s.z * 0.3) * HEIGHT; }
        default: { return voice_x(v) * HEIGHT; }
    }
}

fn simulate(i: u32) {
    let n = ring();
    if i < n {
        carve(i, n);
    } else if i < n + BLADE {
        blade(i - n);
    } else if i < n + BLADE + STARS {
        star(i - n - BLADE, n);
    } else if i == n + EXTRA - 1u {
        direct(n);
    }
}

// A moment of one voice. The moment whose slot it is keeps listening for its whole slot:
// the loudest level, any hit, the height gliding from the moment before.
fn carve(i: u32, n: u32) {
    let moments = n / VOICE_COUNT;
    // The newest slot listens; a slot a slow frame went past is carved too (once), so the
    // wall has no gap.
    let behind = ring_age(clocks.moment, i / VOICE_COUNT, moments);
    let due = ring_due(clocks.moment, i / VOICE_COUNT, moments);
    if behind != 0u && !due {
        return;
    }
    let v = i % VOICE_COUNT;
    var p = particles[i];
    // The tick this slot stands for, and when it began.
    let tick = f32(clocks.moment.tick - behind);
    let start = tick / clocks.moment.rate;
    let before = particles[(i + n - VOICE_COUNT) % n];
    let linked = before.position.w > 0.0 && before.data.y == tick - 1.0;
    if due || p.position.w == 0.0 || p.data.y != tick {
        p.color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        p.data = vec4<f32>(start, tick, 0.0, params.energy);
        // velocity.z: the voice's hit count when the slot began.
        p.velocity = vec4<f32>(SPEED * start, 0.0, f32(voice_hits(v)), 0.0);
    }
    let s = voice(v);
    // Running means over the slot (frames counted in velocity.w): the level (color.z) and
    // the height the voice wants (color.w). Means, not peaks, so ribbons don't jitter.
    let count = p.velocity.w + 1.0;
    p.velocity.w = count;
    p.color.z += (s.x - p.color.z) / count;
    p.color.w += (target_height(v) - p.color.w) / count;
    // A hit in this slot: the voice's hit count moved since the slot began.
    if f32(voice_hits(v)) != p.velocity.z {
        p.color.y = max(p.color.y, max(s.x, 0.3));
    }
    // Eased from the moment before: ribbons swell and glide.
    let follow = select(NOTE_FOLLOW, DRUM_FOLLOW, v <= HATS);
    p.color.x = p.color.z;
    var y = p.color.w;
    if linked {
        p.color.x = mix(before.color.x, p.color.z, LEVEL_FOLLOW);
        y = mix(before.velocity.y, p.color.w, follow);
    }
    p.velocity.y = y;
    p.position = vec4<f32>(spiral(p.velocity.x) + vec3<f32>(0.0, y, 0.0), 1.0);
    particles[i] = p;
}

// The present blade: the spectrum now, standing at the end of the wall.
fn blade(j: u32) {
    let x = (f32(j) + 0.5) / f32(BLADE);
    let s = SPEED * frame.time;
    var p: Particle;
    p.position = vec4<f32>(spiral(s) + vec3<f32>(0.0, x * HEIGHT, 0.0), 1.0);
    p.color = vec4<f32>(spectrum_color(x), band(x));
    particles[j + ring()] = p;
}

// One star per voice at the present, as high as the moment being carved.
fn star(v: u32, n: u32) {
    let moments = n / VOICE_COUNT;
    let head = particles[(clocks.moment.tick % moments) * VOICE_COUNT + v];
    let s = voice(v);
    var p: Particle;
    let now = SPEED * frame.time;
    let th = theta_at(now);
    let at = spiral(now) + vec3<f32>(0.0, head.velocity.y, 0.0);
    // A hit flings the star out of the wall; it springs back as the pulse falls.
    p.position = vec4<f32>(at + vec3<f32>(cos(th), 0.0, sin(th)) * s.y * 0.5, 1.0);
    // The ripple's center (on the spine) and the seconds since the voice's last hit.
    p.velocity = vec4<f32>(at, 0.0);
    p.color = vec4<f32>(s.x, s.y, s.w, 0.0);
    p.data = vec4<f32>(f32(v), 0.0, 0.0, 0.0);
    particles[n + BLADE + v] = p;
}

// 0 outside [a, d], 1 inside [b, c], smooth between.
fn window(u: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    return smoothstep(a, b, u) * (1.0 - smoothstep(c, d, u));
}

// The shortest way from angle `a` toward `b`, a fraction `t` of it.
fn turn_toward(a: f32, b: f32, t: f32) -> f32 {
    var d = (b - a) % TAU;
    if d > PI {
        d -= TAU;
    } else if d < -PI {
        d += TAU;
    }
    return a + d * t;
}

// The view: a point of the sculpture to look at, the wall's angle there, a yaw, a tilt and
// how far back. The draw shader moves the whole sculpture by it (the engine's camera stays
// put), so the view can travel along the song.
fn direct(n: u32) {
    let index = n + EXTRA - 1u;
    var d = particles[index];
    let t = frame.time;
    // Counted from just before each revisit, so the past searched is as long as it can be.
    let cycle = floor(t / CYCLE - MEMORY_START);
    if d.position.w == 0.0 || d.data.y != cycle {
        // Find the loudest stretch of the past, kept until the next revisit.
        var best = -1.0;
        var when = 0.0;
        let moments = n / VOICE_COUNT;
        for (var m = 0u; m < moments; m++) {
            let q = particles[m * VOICE_COUNT];
            let age = t - q.data.x;
            if q.position.w > 0.0 && age > MEMORY_MIN_AGE {
                let score = q.data.w + hash(m + u32(cycle + 1.0) * 7919u) * 0.08;
                if score > best {
                    best = score;
                    when = q.data.x;
                }
            }
        }
        d.data = vec4<f32>(when, cycle, select(0.0, 1.0, best > 0.05), 0.0);
    }
    let u = fract(t / CYCLE);
    let s_now = SPEED * t;
    let grown = smoothstep(20.0, 60.0, t);
    let w_over = window(u, 0.4, 0.46, 0.52, 0.58) * grown;
    let w_mem = window(u, MEMORY_START, 0.68, 0.86, 0.94) * d.data.z;
    let present = spiral(s_now) + vec3<f32>(0.0, HEIGHT * 0.5, 0.0);

    // Following the present: the wall seen from outside, swinging along it faster as the
    // music gets louder (params.drift is the level summed over time), bobbing gently.
    let s_focus = max(s_now - LEAD, 0.0);
    var focus = spiral(s_focus) + vec3<f32>(0.0, HEIGHT * 0.5 + 0.15 * sin(t * 0.9), 0.0);
    var angle = theta_at(s_focus);
    var yaw = 0.5 + 0.5 * sin(params.drift + t * 0.05);
    var tilt = 0.14 + 0.12 * sin(t * TAU / 23.0) + params.jolt * 0.03;
    var back = 0.0;

    // Over the whole sculpture, the present in front at the bottom of the screen.
    let r_now = length(spiral(s_now).xz);
    focus = mix(focus, mix(vec3<f32>(0.0, 0.0, 0.0), present, 0.15), w_over);
    yaw = mix(yaw, 0.0, w_over);
    tilt = mix(tilt, 0.8, w_over);
    back = mix(back, r_now * 1.5 - 1.0, w_over);

    // Looking back: framed so the present is on the right, the loudest stretch on the left,
    // seen from a little above, both in view.
    let s_mem = SPEED * d.data.x;
    let mem = spiral(s_mem) + vec3<f32>(0.0, HEIGHT * 0.45, 0.0);
    let span = present - mem;
    let side = normalize(vec2<f32>(span.x, span.z) + vec2<f32>(1e-4, 0.0));
    let look = atan2(-side.x, side.y);
    focus = mix(focus, mix(mem, present, 0.55), w_mem);
    angle = turn_toward(angle, look, w_mem);
    yaw = mix(yaw, 0.2 + 0.15 * sin(t * 0.3), w_mem);
    tilt = mix(tilt, 0.5, w_mem);
    back = mix(back, length(span) * 0.75 - 1.5, w_mem);

    d.position = vec4<f32>(focus, 1.0);
    d.velocity = vec4<f32>(angle, yaw, tilt, back);
    d.data.w = w_over;
    particles[index] = d;
}

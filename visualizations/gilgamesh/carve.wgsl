// What the tablet shows. Every point is moved by the director's view first, so the whole
// sculpture turns and travels while what was carved stays where it was.
//   notes (bass line, melody): a ribbon of four edges back to the moment before (k = 0..3),
//     as thick as the voice was loud; a rib across it on each strong new note (k = 4..7).
//   drums (kick, snare, hats): a faint thread (k = 0) and, on each hit, a wedge pressed into
//     the wall (k = 1..6), as big as the hit.
//   the present: the spectrum turned round a spine of light, the voices as stars sending
//     out a ripple on each hit; what is being carved swells, then settles.
// The geometry is in common.wgsl.

// Ribbon half-thickness, out of the wall and up it: at rest, and added at full level.
const RIBBON_OUT: vec2<f32> = vec2<f32>(0.015, 0.38);
const RIBBON_UP: vec2<f32> = vec2<f32>(0.012, 0.28);
// Just carved, a moment swells this much more (with its loudness and hit), settling over
// SWELL_SECONDS into its frozen size.
const SWELL: f32 = 1.0;
const SWELL_SECONDS: f32 = 0.35;
// Notes softer than this leave no rib.
const RIB_HIT: f32 = 0.45;
// A voice quieter than this leaves only a thread.
const QUIET: f32 = 0.1;
// Just carved is hot: this much brighter, cooling over HOT_SECONDS into glass.
const HOT: f32 = 6.0;
const HOT_SECONDS: f32 = 0.7;
// Cooled glass leans toward this tint, keeping most of the voice's color.
const GLASS: vec3<f32> = vec3<f32>(0.55, 0.65, 0.85);
// How far the present blade reaches out of the wall at a full band.
const BLADE_REACH: f32 = 1.0;
// The blade turns this fast, in radians per second, plus faster with the music.
const BLADE_SPIN: f32 = 0.3;
// How far a hit's ripple spreads from the spine in a second.
const RIPPLE_SPEED: f32 = 2.6;

// How far the sculpture is moved left on screen (vanishing in the overview).
const SHIFT: f32 = 0.9;

// The sculpture's point `p` as the camera sees it: relative to the director's focus, in the
// wall's frame there (along it, up, out of it), turned and tilted, pushed back.
fn view(p: vec3<f32>) -> vec3<f32> {
    let d = particles[ring() + EXTRA - 1u];
    let th = d.velocity.x;
    let out = vec3<f32>(cos(th), 0.0, sin(th));
    let along = vec3<f32>(-sin(th), 0.0, cos(th));
    let rel = p - d.position.xyz;
    var l = vec3<f32>(dot(rel, along), rel.y, dot(rel, out));
    let xz = rotate2(l.xz, d.velocity.y);
    l = vec3<f32>(xz.x, l.y, xz.y);
    let yz = rotate2(l.yz, d.velocity.z);
    l = vec3<f32>(l.x, yz.x, yz.y);
    // Shifted left a little: the coil behind the present fills the middle of the screen.
    let shift = vec3<f32>(SHIFT * (1.0 - d.data.w), 0.0, 0.0);
    return l - normalize(frame.camera_position.xyz) * d.velocity.w - shift;
}

// A segment in the sculpture's own space; `streak` moves it into view (once, at one place,
// which keeps the shader small).
fn line(a: vec3<f32>, b: vec3<f32>, width: f32, color: vec3<f32>) -> Streak {
    return Streak(a, b, width, vec4<f32>(color, 1.0));
}

// The wall's outward direction at a moment.
fn outward(p: Particle) -> vec3<f32> {
    let th = theta_at(p.velocity.x);
    return vec3<f32>(cos(th), 0.0, sin(th));
}

fn along(p: Particle) -> vec3<f32> {
    let th = theta_at(p.velocity.x);
    return vec3<f32>(-sin(th), 0.0, cos(th));
}

// How much bigger a moment is drawn than its frozen size: a lot while it is being carved.
fn swell(p: Particle) -> f32 {
    let age = max(frame.time - p.data.x, 0.0);
    return 1.0 + SWELL * exp(-age / SWELL_SECONDS) * (0.3 + p.color.x + p.color.y * 0.7);
}

// A corner of a ribbon's cross-section (c = 0..3, round it).
fn corner(p: Particle, c: u32) -> vec3<f32> {
    let level = pow(clamp(p.color.x, 0.0, 1.0), 0.8) * swell(p);
    let so = select(-1.0, 1.0, c == 1u || c == 2u);
    let su = select(-1.0, 1.0, c >= 2u);
    let o = RIBBON_OUT.x + RIBBON_OUT.y * level;
    let h = RIBBON_UP.x + RIBBON_UP.y * level;
    return p.position.xyz + outward(p) * so * o + vec3<f32>(0.0, su * h, 0.0);
}

// The light of a moment: hot when just carved, then glass that stays.
fn moment_color(p: Particle, v: u32) -> vec3<f32> {
    let age = max(frame.time - p.data.x, 0.0);
    let cool = smoothstep(0.5, 8.0, age);
    let tint = mix(voice_color(v), GLASS * length(voice_color(v)) * 0.75, cool * 0.3);
    let hot = HOT * exp(-age / HOT_SECONDS);
    let white = mix(tint, vec3<f32>(1.0, 0.95, 0.85), clamp(hot / HOT, 0.0, 1.0) * 0.4);
    return white * (1.0 + hot);
}

fn streak(p: Particle, i: u32, k: u32) -> Streak {
    var s = NO_STREAK;
    let n = ring();
    if i >= n {
        s = present(p, i - n, k);
    } else if p.position.w > 0.0 {
        let v = i % VOICE_COUNT;
        if v <= HATS {
            s = drum(p, i, k, v, n);
        } else {
            s = note(p, i, k, v, n);
        }
    }
    if s.width <= 0.0 {
        return NO_STREAK;
    }
    return Streak(view(s.start), view(s.end), s.width, s.color);
}

fn before(p: Particle, i: u32, n: u32) -> Particle {
    let q = particles[(i + n - VOICE_COUNT) % n];
    if q.position.w == 0.0 || q.data.y != p.data.y - 1.0 {
        var none: Particle;
        return none;
    }
    return q;
}

fn note(p: Particle, i: u32, k: u32, v: u32, n: u32) -> Streak {
    let level = p.color.x;
    let color = moment_color(p, v);
    if k < 4u {
        let q = before(p, i, n);
        if q.position.w == 0.0 {
            return NO_STREAK;
        }
        let loud = max(level, q.color.x);
        if loud < QUIET {
            // Silent or nearly: one dim thread holds the voice's place.
            if k > 0u {
                return NO_STREAK;
            }
            return line(p.position.xyz, q.position.xyz, 0.002, color * 0.05);
        }
        let light = 0.07 + loud * 0.4;
        return line(corner(p, k), corner(q, k), 0.003, color * light);
    }
    // A rib across the ribbon: on new notes, and on whatever is being carved right now.
    let age = frame.time - p.data.x;
    let hit = p.color.y;
    if (hit < RIB_HIT && age > 0.4) || level < QUIET {
        return NO_STREAK;
    }
    let light = 0.12 + hit * 0.6 + level * 0.2;
    return line(corner(p, k - 4u), corner(p, (k - 3u) % 4u), 0.003, color * light);
}

// Drums: a thread, and a wedge for each hit, pressed into the wall like a stylus into clay:
// its head stands out of the wall, its point runs forward in time and its root goes in.
fn drum(p: Particle, i: u32, k: u32, v: u32, n: u32) -> Streak {
    let color = moment_color(p, v);
    let level = p.color.x;
    if k == 0u {
        let q = before(p, i, n);
        if q.position.w == 0.0 {
            return NO_STREAK;
        }
        return line(p.position.xyz, q.position.xyz, 0.002, color * (0.025 + level * 0.06));
    }
    let hit = p.color.y;
    if hit <= 0.0 || k > 6u {
        return NO_STREAK;
    }
    // Size per drum: kicks big, hats small.
    var scale = 1.0;
    if v == SNARE {
        scale = 0.8;
    } else if v == HATS {
        scale = 0.45;
    }
    scale *= swell(p);
    let half = (0.06 + hit * 0.26) * scale;
    let reach = half * 1.6;
    let o = outward(p);
    let f = along(p);
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let c = p.position.xyz + o * (0.03 + hit * 0.14) * scale;
    let top = c + up * half;
    let bottom = c - up * half;
    let tip = c + f * reach - o * 0.02;
    let root = p.position.xyz + f * reach * 0.35 - o * half * 0.5;
    let light = color * (0.25 + hit * 0.8);
    switch k {
        case 1u: { return line(top, bottom, 0.003, light * 1.3); }
        case 2u: { return line(top, tip, 0.0025, light); }
        case 3u: { return line(bottom, tip, 0.0025, light); }
        case 4u: { return line(top, root, 0.002, light * 0.5); }
        case 5u: { return line(bottom, root, 0.002, light * 0.5); }
        default: { return line(root, tip, 0.002, light * 0.5); }
    }
}

// The present: the blade (the spectrum now), the stars, the spine.
fn present(p: Particle, j: u32, k: u32) -> Streak {
    let glow = 1.0 + params.pulse * 2.0;
    // The whole blade throbs with the kick and swells with the bass line.
    // (Before a kick that is due it thins a little: the throb starts from less.)
    let throb = 1.0 + voice(KICK).y * 0.45 + voice(BASS_LINE).x * 0.2 - frame.windup * frame.kick_due * 0.12;
    if j < BLADE {
        // The spectrum turned round the spine, like clay on a wheel: its outline seen from
        // four sides (k = 0..3), and every fourth band a ring round it (k = 4..7).
        let reach = (0.05 + pow(p.color.w, 1.5) * BLADE_REACH) * throb;
        let light = p.color.rgb * (0.5 + p.color.w * 3.5) * glow;
        let spin = frame.time * BLADE_SPIN + params.drift * 2.0;
        if k < 4u {
            if j + 1u >= BLADE {
                return NO_STREAK;
            }
            let q = particles[ring() + j + 1u];
            let q_reach = (0.05 + pow(q.color.w, 1.5) * BLADE_REACH) * throb;
            let a = spin + f32(k) * PI * 0.5;
            let dir = vec3<f32>(cos(a), 0.0, sin(a));
            return line(p.position.xyz + dir * reach, q.position.xyz + dir * q_reach, 0.004, light);
        }
        if j % 4u != 2u {
            return NO_STREAK;
        }
        let a = spin + f32(k - 4u) * PI * 0.5;
        let b = a + PI * 0.5;
        let rim_a = p.position.xyz + vec3<f32>(cos(a), 0.0, sin(a)) * reach;
        let rim_b = p.position.xyz + vec3<f32>(cos(b), 0.0, sin(b)) * reach;
        return line(rim_a, rim_b, 0.002, light * 0.3);
    }
    if j < BLADE + STARS {
        let v = u32(p.data.x);
        let level = p.color.x;
        let hit = p.color.y;
        if k > 0u {
            // A ripple round the spine on each hit, spreading at the voice's height: seven
            // segments of a ring (k = 1..7).
            let since = p.color.z;
            let fade = exp(-since * 5.0);
            if fade < 0.02 {
                return NO_STREAK;
            }
            let r = 0.15 + since * RIPPLE_SPEED;
            let a = f32(k - 1u) * TAU / 7.0 + f32(v);
            let b = a + TAU / 7.0;
            let center = p.velocity.xyz;
            let rim_a = center + vec3<f32>(cos(a), 0.0, sin(a)) * r;
            let rim_b = center + vec3<f32>(cos(b), 0.0, sin(b)) * r;
            return line(rim_a, rim_b, 0.004, voice_color(v) * fade * 1.8);
        }
        let size = 0.02 + level * 0.05 + hit * 0.08;
        let light = voice_color(v) * (0.7 + level * 2.5 + hit * 6.0);
        // Flag 2: drawn round.
        return Streak(p.position.xyz, p.position.xyz, size, vec4<f32>(light, 2.0));
    }
    // The director's own mark: the spine of the present, from the foot of the wall to its top.
    if k > 0u {
        return NO_STREAK;
    }
    let s = SPEED * frame.time;
    let th = theta_at(s);
    let r = R0 + GAP * th / TAU;
    let foot = vec3<f32>(cos(th) * r, 0.0, sin(th) * r);
    let light = vec3<f32>(1.0, 0.9, 0.75) * (0.25 + params.pulse * 1.0) * (1.0 - frame.silence * 0.5);
    return line(foot, foot + vec3<f32>(0.0, HEIGHT, 0.0), 0.003, light);
}

fn shade(f: StreakFragment) -> vec4<f32> {
    if f.flag > 1.5 {
        let d = vec2<f32>(f.uv.x * 2.0 - 1.0, f.uv.y);
        let r = dot(d, d);
        if r >= 1.0 {
            discard;
        }
        let core = exp(-r * 6.0);
        return vec4<f32>(f.color.rgb * (core * 2.0 + (1.0 - r) * 0.3), 1.0);
    }
    let edge = 1.0 - f.uv.y * f.uv.y;
    return vec4<f32>(f.color.rgb * edge * edge, 1.0);
}

// Apsû: a drop of liquid chrome raymarched inside a bounding sphere. The body is a few
// smooth-min'ed lobes; ferrofluid spikes are laid on a cube-sphere grid (the
// nearest one found in constant time), each as tall as its band of the spectrum. Chrome has
// no color of its own: it shows a procedural studio whose panels are the voices' colors.

// March steps: fewer on the low tier (the march gives up cleanly when it runs out).
const STEPS: i32 = 64;
const STEPS_LOW: i32 = 44;
const HIT_EPS: f32 = 0.0015;
// The displaced skin is not an exact distance: step a little short.
const RELAX: f32 = 0.85;
// Out of steps this close to the skin still counts as a hit.
const GIVE_UP: f32 = 0.03;
// The lattice is skipped this far over the tallest spike: the distance left there must stay
// clear of the hit test (a tenth of SPIKE_MAX, as when the tallest was assumed).
const FAR_CLEAR: f32 = 0.115;

// This frame's bounding sphere (x) and tallest spike (y), from the reach pass.
var<private> reach: vec2<f32>;

// Chrome: reflectance head-on (a warm silver) and the hats' shimmer on the skin.
const CHROME: vec3<f32> = vec3<f32>(0.78, 0.76, 0.72);
const SHIMMER_FREQ: f32 = 110.0;
const SHIMMER: f32 = 0.022;
const SHIMMER_HIT: f32 = 0.02;

// The studio: five tall panels round the horizon (one per voice), a softbox above, a key light.
const PANEL_WIDTH: f32 = 0.11;
const PANEL_LOW: f32 = -0.1;
const PANEL_HIGH: f32 = 0.85;
const PANEL_REST: f32 = 0.35;
const PANEL_GAIN: f32 = 3.2;
const PANEL_FLASH: f32 = 5.0;
const SOFTBOX: vec3<f32> = vec3<f32>(0.75, 0.8, 0.9);
const KEY_DIR: vec3<f32> = vec3<f32>(-0.45, 0.8, 0.4);
const KEY: f32 = 9.0;
const HORIZON: vec3<f32> = vec3<f32>(0.22, 0.26, 0.32);

const DARK: vec3<f32> = vec3<f32>(0.004, 0.005, 0.008);


// The spike lattice: a cube-sphere grid (equal-angle faces, SPIKE_GRID cells a side), so the
// nearest spike is one cell lookup instead of a search. Gives how far `d` (a unit vector, body
// frame) is from it, in radians, roughly, and how tall it stands.
struct Nearest {
    // 0 on the spike's axis, 1 at the edge of its footprint (which always stays in its cell,
    // so neighbouring spikes never cut each other).
    foot: f32,
    // The footprint's radius in radians.
    width: f32,
    // How far to the cell's edge, in radians: no other spike is nearer than that.
    edge: f32,
    // How tall it stands this frame.
    height: f32,
}

fn nearest_spike(d: vec3<f32>) -> Nearest {
    let a = abs(d);
    var face: f32;
    var uv: vec2<f32>;
    if a.x >= a.y && a.x >= a.z {
        face = select(1.0, 0.0, d.x > 0.0);
        uv = d.yz / a.x;
    } else if a.y >= a.z {
        face = select(3.0, 2.0, d.y > 0.0);
        uv = d.zx / a.y;
    } else {
        face = select(5.0, 4.0, d.z > 0.0);
        uv = d.xy / a.z;
    }
    // Equal-angle warp: cells the same size in the middle of a face and at its corners.
    let w = vec2<f32>(atan(uv.x), atan(uv.y)) * (4.0 / PI);
    let g = SPIKE_GRID;
    let cell = min(floor((w * 0.5 + 0.5) * g), vec2<f32>(g - 1.0));
    // Each spike sits a little off its cell's middle, so the grid doesn't read as rows: where,
    // and how tall it stands, the reach pass worked out once for the frame (x, y its jitter,
    // z how oblique the face is there, w its height). A distance is asked dozens of times a
    // pixel: three hashes, two tangents and the spectrum each time were a tenth of the frame.
    let spike = textureLoad(extent, vec2<i32>(i32(cell.y * g + cell.x), i32(face)), 0);
    let in_cell0 = (w * 0.5 + 0.5) * g - cell - 0.5;
    let in_cell = in_cell0 - spike.xy;
    let cell_angle = PI * 0.5 / g * spike.z;
    let edge = (0.5 - max(abs(in_cell0.x), abs(in_cell0.y))) * cell_angle;
    return Nearest(length(in_cell) / SPIKE_FOOT, SPIKE_FOOT * cell_angle, edge, spike.w);
}

fn map(p: vec3<f32>) -> f32 {
    return map_within(p, SPIKE_MAX * 0.9);
}

// The distance, knowing that nothing stands more than `tallest` over the body: clear of
// that it is only a lower bound (what a march needs), and the lattice is skipped.
fn map_within(p: vec3<f32>, tallest: f32) -> f32 {
    let d0 = body(p);
    // Far from the skin: no spike can reach, skip the lattice.
    if d0 > tallest + FAR_CLEAR {
        return d0 - tallest;
    }
    let r = length(p);
    let local = (p * body_rot) / max(r, 1e-4);
    let nearest = nearest_spike(local);
    let h = nearest.height;
    // The spike: a sharp cone standing on the skin (across: distance from its axis, up: height
    // over the body), filleted into the body like a ferrofluid's concave flanks.
    let across = nearest.foot * nearest.width * r;
    let base = nearest.width * r;
    let cone = cone_distance(vec2<f32>(across, d0), base, h);
    // Small spikes get a small fillet (else they leave a quilt of bumps on the skin).
    var d = smin(d0, cone, SPIKE_FILLET * smoothstep(0.0, 0.3, h) + 1e-3);
    // Past the cell's edge lies another spike this lookup doesn't see: never step beyond it.
    d = min(d, max(d0, 0.0) + nearest.edge * r + EDGE_MARGIN);
    return d;
}

// Distance to a cone of base half-width `w` and height `h` (tip at (0, h)), in its plane;
// negative inside. Below the base it is the body's business: the body's distance wins there.
fn cone_distance(q: vec2<f32>, w: f32, h: f32) -> f32 {
    if h < 1e-3 {
        return 1e3;
    }
    let k = vec2<f32>(w, -h);
    let p = q - vec2<f32>(0.0, h);
    let t = clamp(dot(p, k) / dot(k, k), 0.0, 1.0);
    let dist = length(p - k * t);
    let inside = q.y > 0.0 && q.y < h * (1.0 - q.x / w);
    return select(dist, -dist, inside);
}

fn normal_at(p: vec3<f32>, eps: f32) -> vec3<f32> {
    let e = vec2<f32>(1.0, -1.0) * eps;
    return normalize(
        e.xyy * map(p + e.xyy) + e.yyx * map(p + e.yyx) + e.yxy * map(p + e.yxy) + e.xxx * map(p + e.xxx)
    );
}

// Where the ray enters and leaves the bounding sphere (no hit: enter > leave).
fn bound(ro: vec3<f32>, rd: vec3<f32>) -> vec2<f32> {
    let b = dot(ro, rd);
    let c = dot(ro, ro) - reach.x * reach.x;
    let h = b * b - c;
    if h < 0.0 {
        return vec2<f32>(1.0, -1.0);
    }
    let sq = sqrt(h);
    return vec2<f32>(max(-b - sq, 0.0), -b - sq + 2.0 * sq);
}

// Marches from `ro` along `rd`; returns the hit distance, or -1.
fn march(ro: vec3<f32>, rd: vec3<f32>, steps: i32) -> f32 {
    let span = bound(ro, rd);
    if span.x > span.y {
        return -1.0;
    }
    var t = span.x;
    var d = 1.0;
    for (var i = 0; i < steps; i++) {
        d = map_within(ro + rd * t, reach.y);
        if d < HIT_EPS * (1.0 + t) {
            return t;
        }
        t += d * RELAX;
        if t > span.y {
            return -1.0;
        }
    }
    // Out of steps: only call it a hit if the skin is really close (else a speckle of noise).
    return select(-1.0, t, d < GIVE_UP);
}

// How far apart two directions round the room are, in radians (0 to PI), the short way.
// (It was `abs(atan2(sin(a - b), cos(a - b)))`: three transcendentals, seven times a pixel.)
fn apart(a: f32, b: f32) -> f32 {
    let turns = (a - b) / TAU;
    return abs(turns - round(turns)) * TAU;
}

fn panel(az: f32, el: f32, center: f32) -> f32 {
    let da = apart(az, center);
    let across = 1.0 - smoothstep(PANEL_WIDTH * 0.7, PANEL_WIDTH, da);
    let up = smoothstep(PANEL_LOW, PANEL_LOW + 0.04, el) * (1.0 - smoothstep(PANEL_HIGH - 0.04, PANEL_HIGH, el));
    let mid = (el - PANEL_LOW) / (PANEL_HIGH - PANEL_LOW);
    return across * up * (0.45 + 0.55 * sin(PI * clamp(mid, 0.0, 1.0)));
}

// The studio as seen in the chrome: dark, with the voices' panels and a few white lights.
fn studio(d: vec3<f32>) -> vec3<f32> {
    let az = atan2(d.z, d.x);
    let el = asin(clamp(d.y, -1.0, 1.0));
    let glow = clamp(params.glow, 0.0, 1.0);
    var c = mix(DARK, vec3<f32>(0.02, 0.022, 0.03), smoothstep(-0.4, 0.7, d.y));
    // The horizon: the thin line that makes chrome read as chrome.
    c += HORIZON * exp(-abs(d.y + 0.08) * 45.0) * (0.4 + 0.8 * glow);
    // The softbox overhead: a ring of light with a darker heart, and strip lights across it.
    let top = smoothstep(0.86, 0.89, d.y) * (1.0 - 0.7 * smoothstep(0.95, 0.985, d.y));
    let strips = 0.6 + 0.4 * smoothstep(0.2, 0.6, abs(sin(az * 3.0)));
    c += SOFTBOX * top * strips * (0.8 + 1.4 * glow);
    // A faint dome of light, so the dark side of the drop still has a shape.
    c += vec3<f32>(0.035, 0.04, 0.05) * smoothstep(-0.1, 1.0, d.y);
    // Two thin white strips between the panels: the long highlights of a product shot.
    for (var k = 0; k < 2; k++) {
        let center = f32(k) * PI + 0.4 + TAU / 10.0;
        let da = apart(az, center);
        let strip = (1.0 - smoothstep(0.025, 0.04, da)) * smoothstep(-0.05, 0.1, el) * (1.0 - smoothstep(0.9, 1.0, el));
        c += vec3<f32>(0.9, 0.92, 1.0) * strip * (0.9 + 1.5 * glow);
    }
    // The voices' panels, spaced round the room.
    let levels = array<f32, 5>(params.kick, params.snare, params.hats, params.bass_light, params.melody_light);
    for (var v = 0u; v < VOICE_COUNT; v++) {
        let center = f32(v) * TAU / 5.0 + 0.4;
        let s = voice(v);
        let power = PANEL_REST * (1.0 - glow * 0.5) + PANEL_GAIN * levels[v] * levels[v] + PANEL_FLASH * s.y;
        c += voice_color(v) * panel(az, el, center) * power;
    }
    // The kick's ember: a wide lamp below the drop, flashing on each kick.
    c += voice_color(KICK) * smoothstep(-0.75, -1.0, d.y) * (0.9 * params.pulse + 0.05 * params.kick);
    // The key light: one small hard sun for sharp highlights.
    let key = max(dot(d, normalize(KEY_DIR)), 0.0);
    c += vec3<f32>(1.0, 0.97, 0.92) * KEY * smoothstep(0.9965, 0.999, key);
    return c;
}

// The chrome at the hit point `p`, seen along `rd`.
fn chrome(p: vec3<f32>, rd: vec3<f32>, t: f32) -> vec3<f32> {
    var n = normal_at(p, 0.0012 * (1.0 + t));
    // The hats' shimmer: fine ripples crawling over the skin, only bending the reflection.
    let q = p * body_rot;
    let ph = frame.time * 11.0;
    let wobble = vec3<f32>(
        sin(q.y * SHIMMER_FREQ + ph + 3.0 * sin(q.z * 9.0)),
        sin(q.z * SHIMMER_FREQ - ph * 1.3 + 3.0 * sin(q.x * 8.0)),
        sin(q.x * SHIMMER_FREQ + ph * 0.7 + 3.0 * sin(q.y * 7.0)),
    );
    let hats = clamp(params.hats, 0.0, 1.0);
    n = normalize(n + wobble * (SHIMMER * hats * hats + SHIMMER_HIT * voice(HATS).y));
    let r = reflect(rd, n);
    let cos_v = clamp(dot(-rd, n), 0.0, 1.0);
    let fresnel = CHROME + (1.0 - CHROME) * pow(max(1.0 - cos_v, 0.0), 5.0);
    var c = studio(r) * fresnel;
    // Creases and the valleys between spikes see less of the room.
    let ao = clamp(0.3 + 0.7 * map(p + n * 0.12) / 0.12, 0.0, 1.0);
    c *= ao * ao;
    return c;
}

// The room's darkness behind the drop: a faint halo in the music's colors.
fn backdrop(ro: vec3<f32>, rd: vec3<f32>) -> vec3<f32> {
    let closest = length(ro - rd * dot(ro, rd));
    let glow = clamp(params.glow, 0.0, 1.0);
    let tint = mix(vec3<f32>(0.25, 0.35, 0.5), spectrum_color(0.45), 0.6 * glow);
    var c = DARK + tint * exp(-closest * 0.8) * (0.015 + 0.05 * glow);
    // The ember lamp below, faintly lighting the haze on each kick.
    c += voice_color(KICK) * smoothstep(-0.2, -0.6, rd.y) * 0.02 * params.pulse;
    return c;
}

fn image(uv: vec2<f32>) -> vec4<f32> {
    setup();
    // How far the drop goes this frame and how tall its tallest spike stands (reach.wgsl):
    // rays that pass outside are the backdrop's at once, and the march strides up to the
    // spikes instead of creeping through the room they could fill at their loudest.
    let measured = textureLoad(extent, vec2<i32>(i32(SPIKE_COLUMNS), 0), 0).xy;
    reach = vec2<f32>(clamp(measured.x, 0.5, BOUND), clamp(measured.y, 0.0, SPIKE_MAX * 0.9));
    let ro = frame.camera_position.xyz;
    let rd = ray(uv);
    let t = march(ro, rd, by_tier(STEPS_LOW, STEPS, STEPS));
    if t > 0.0 {
        return vec4<f32>(chrome(ro + rd * t, rd, t), 1.0);
    }
    return vec4<f32>(backdrop(ro, rd), 1.0);
}

// The last passes when visualizations draw into stages. `fragment` stretches `incoming` over
// the screen (`amount` 1, a render scale under 1), or blends two while switching (`amount` 0
// shows `outgoing`, 1 shows `incoming`). Before it, `cells` and `meter` measure how bright
// each part of the picture is and decide where the flash guard dims it, which `fragment` does.

@group(0) @binding(0) var outgoing: texture_2d<f32>;
@group(0) @binding(1) var incoming: texture_2d<f32>;
@group(0) @binding(2) var blend_sampler: sampler;
// x: the blend amount, y: seconds since the last frame, z: 1 while the flash guard is on.
@group(0) @binding(3) var<uniform> amount: vec4<f32>;
// The flash guard's state, one pixel: x 1 while flashes are dimmed, y seconds since the last
// flash let through began, z 0 before the first frame, then 1, 2 while the picture is in a
// flash that is let through, 3 in one that is not. `meter` reads last frame's and writes
// this frame's, which `cells` reads.
@group(0) @binding(4) var guard_state: texture_2d<f32>;
// Cell by cell: x the picture's recent low there (what a flash is measured against), y 1
// once it holds a value, z how much of what rises above that low is kept (1: all of it).
// `cells` reads last frame's and writes this
// frame's; `fragment` reads this frame's.
@group(0) @binding(5) var guard_cells: texture_2d<f32>;

// The guard. Photosensitive viewers are at risk from more than three general flashes a
// second (WCAG 2.3.1). A flash is a jump in relative luminance of a tenth of the maximum or
// more, over an area that, at a usual viewing distance, is about 3% of the screen. So the
// picture is split in cells (0.7% of it each), each compared with its own recent low: the
// picture flashes when `FLASH_CELLS` cells are `FLASH_RISE` above it at once.
const FLASH_RISE: f32 = 0.05;
const FLASH_CELLS: u32 = 2u;
// A flash that is not let through is dimmed, cell by cell (the parts of the picture that
// do not flash are left alone), and in a cell only what is brighter than its recent low
// (the lightning, not the sky behind it), until the cell is only this far above its low:
// well under `FLASH_RISE`, so what is left of it does not count as one.
const DIMMED_RISE: f32 = 0.02;
// A cell's low falls with the picture at once, and rises toward it this slowly: a scene
// that turns bright for good is let up to its new level over a second or two, as a rise and
// not as a flash.
const LOW_RISE_SECONDS: f32 = 0.7;
// A flash is let through whole, until the picture falls back or for this long...
const FLASH_SECONDS: f32 = 0.15;
// ...and the next one not before this long after it began: two a second, which leaves room
// for one the guard measured smaller than the screen shows. Flashes in
// between are dimmed (they still show, as a small rise).
const FLASH_GAP_SECONDS: f32 = 0.5;
// The cells (the size of the `guard_cells` image, see `GUARD_CELLS` in render.rs).
const CELL_COLUMNS: u32 = 16u;
const CELL_ROWS: u32 = 9u;
// A point's luminance counts up to this (white is 1): far above white, because the bloom
// spreads what burns over its surroundings.
const LUMINANCE_CAP: f32 = 32.0;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> Out {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Out;
    out.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    // Textures run top to bottom.
    out.uv = vec2<f32>(uv.x, 1.0 - uv.y);
    return out;
}

fn blended(uv: vec2<f32>) -> vec4<f32> {
    let t = smoothstep(0.0, 1.0, amount.x);
    let a = textureSampleLevel(outgoing, blend_sampler, uv, 0.0);
    let b = textureSampleLevel(incoming, blend_sampler, uv, 0.0);
    return mix(a, b, t);
}

// Filtered taps across a cell, each way: thin bright lines (which the bloom then spreads
// over the cell) are mostly between taps, so there are many.
const CELL_TAPS: u32 = 8u;

// The picture's luminance over cell (`x`, `y`).
fn cell_luminance(cell: vec2<u32>) -> f32 {
    let size = vec2<f32>(f32(CELL_COLUMNS), f32(CELL_ROWS));
    var sum = 0.0;
    for (var j = 0u; j < CELL_TAPS; j++) {
        for (var i = 0u; i < CELL_TAPS; i++) {
            let tap = (vec2<f32>(f32(i), f32(j)) + 0.5) / f32(CELL_TAPS);
            let color = max(blended((vec2<f32>(cell) + tap) / size).rgb, vec3<f32>(0.0));
            sum += min(dot(color, vec3<f32>(0.2126, 0.7152, 0.0722)), LUMINANCE_CAP);
        }
    }
    return sum / f32(CELL_TAPS * CELL_TAPS);
}

fn frame_seconds() -> f32 {
    return clamp(amount.y, 0.0, 0.1);
}

// Drawn into the cells' image, after `meter`: each cell's recent low, and how much of what
// rises above it is kept.
@fragment
fn cells(in: Out) -> @location(0) vec4<f32> {
    let cell = vec2<u32>(in.position.xy);
    let now = cell_luminance(cell);
    let before = textureLoad(guard_cells, vec2<i32>(cell), 0);
    if before.y < 0.5 {
        return vec4<f32>(now, 1.0, 1.0, 1.0);
    }
    let risen = before.x + (now - before.x) * (1.0 - exp(-frame_seconds() / LOW_RISE_SECONDS));
    let low = min(now, risen);
    var kept = 1.0;
    if textureLoad(guard_state, vec2<i32>(0, 0), 0).x > 0.5 {
        kept = min(DIMMED_RISE / max(now - low, 1e-6), 1.0);
    }
    return vec4<f32>(low, 1.0, kept, 1.0);
}

// Drawn into the one-pixel state: whether the picture flashes, and whether to dim it.
@fragment
fn meter(in: Out) -> @location(0) vec4<f32> {
    var up = 0u;
    for (var y = 0u; y < CELL_ROWS; y++) {
        for (var x = 0u; x < CELL_COLUMNS; x++) {
            let cell = vec2<u32>(x, y);
            let low = textureLoad(guard_cells, vec2<i32>(cell), 0);
            if low.y > 0.5 && cell_luminance(cell) - low.x > FLASH_RISE {
                up += 1u;
            }
        }
    }
    let before = textureLoad(guard_state, vec2<i32>(0, 0), 0);
    var since = before.y + frame_seconds();
    // 1: not flashing, 2: in a flash let through, 3: in one that is dimmed.
    var was = before.z;
    if was < 0.5 {
        // The first frame: nothing to compare with.
        since = FLASH_GAP_SECONDS;
        was = 1.0;
    }
    var state = 1.0;
    if up >= FLASH_CELLS {
        if was < 1.5 {
            // The picture jumps on this frame: a flash begins, let through if the last one
            // that was is far enough.
            let through = since >= FLASH_GAP_SECONDS;
            if through {
                since = 0.0;
            }
            state = select(3.0, 2.0, through);
        } else {
            // The same flash goes on: let through for `FLASH_SECONDS` at most. A picture
            // that stays bright is one flash, then a rise.
            state = select(3.0, 2.0, was < 2.5 && since <= FLASH_SECONDS);
        }
    }
    let dim = state > 2.5 && amount.z > 0.5;
    return vec4<f32>(select(0.0, 1.0, dim), min(since, 1000.0), state, 1.0);
}

// The cells' low (x) and how much above it is kept (y) at `uv`, blended between their
// centers (no hard edges).
fn guard_at(uv: vec2<f32>) -> vec2<f32> {
    let size = vec2<f32>(f32(CELL_COLUMNS), f32(CELL_ROWS));
    let at = clamp(uv * size - 0.5, vec2<f32>(0.0), size - 1.0);
    let corner = vec2<i32>(floor(at));
    let last = vec2<i32>(size) - 1;
    let t = fract(at);
    let a = textureLoad(guard_cells, corner, 0).xz;
    let b = textureLoad(guard_cells, min(corner + vec2<i32>(1, 0), last), 0).xz;
    let c = textureLoad(guard_cells, min(corner + vec2<i32>(0, 1), last), 0).xz;
    let d = textureLoad(guard_cells, min(corner + vec2<i32>(1, 1), last), 0).xz;
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

@fragment
fn fragment(in: Out) -> @location(0) vec4<f32> {
    let color = blended(in.uv);
    let guard = guard_at(in.uv);
    if guard.y >= 1.0 {
        return color;
    }
    // Only what is brighter than the place has lately been is the flash: that part is
    // dimmed, the rest shown as it is.
    let luminance = dot(max(color.rgb, vec3<f32>(0.0)), vec3<f32>(0.2126, 0.7152, 0.0722));
    let usual = min(luminance, guard.x);
    let shown = usual + (luminance - usual) * guard.y;
    return vec4<f32>(color.rgb * (shown / max(luminance, 1e-6)), color.a);
}

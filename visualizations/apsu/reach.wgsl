// What the metal pass would otherwise work out at every step of every ray, once a frame, in a
// tiny table (its layout is in common.wgsl).
// A texel per spike: where it stands in its cell and how tall.
// One texel more: how far the drop goes this frame, instead of assumed at its loudest (the
// metal pass bounds its march by it). Along each spike's axis, and through each lobe's center,
// it finds where the skin (or the spike's tip) is, and keeps the farthest.

// Steps to find the skin along an axis (each lands much nearer: the body is nearly a distance).
const SOLVE_STEPS: i32 = 12;
// Between two axes the body can bulge a little further than on them; and the fillet round a
// spike's foot.
const MARGIN: f32 = 0.1;
const SPIKE_MARGIN: f32 = 0.05;

// How far from the center, along the unit `axis`, the body's skin lifted by `lift` is.
fn skin(axis: vec3<f32>, lift: f32) -> f32 {
    var r = BOUND;
    for (var i = 0; i < SOLVE_STEPS; i++) {
        r -= body(axis * r) - lift;
    }
    return r;
}

// The same through a lobe's center (the body alone).
fn lobe_reach(lobe: vec4<f32>) -> f32 {
    let off = length(lobe.xyz);
    if off < 1e-3 {
        return 0.0;
    }
    return skin(lobe.xyz / off, 0.0);
}

fn image(uv: vec2<f32>) -> vec4<f32> {
    setup();
    let g = u32(SPIKE_GRID);
    let column = u32(uv.x * f32(SPIKE_COLUMNS + 1u));
    if column < SPIKE_COLUMNS {
        // A spike's texel.
        let face = min(u32((1.0 - uv.y) * 6.0), 5u);
        let spike = spike_at(face, vec2<f32>(f32(column % g), f32(column / g)));
        return vec4<f32>(spike.jitter, spike.squash, spike_height(spike.id, (body_rot * spike.axis).y));
    }
    var farthest = max(max(lobe_reach(melody_lobe), lobe_reach(idle_lobe)), max(lobe_reach(bass_lobe_a), lobe_reach(bass_lobe_b)));
    var tallest = 0.0;
    for (var face = 0u; face < 6u; face++) {
        for (var k = 0u; k < SPIKE_COLUMNS; k++) {
            let spike = spike_at(face, vec2<f32>(f32(k % g), f32(k / g)));
            let axis = body_rot * spike.axis;
            let h = spike_height(spike.id, axis.y);
            farthest = max(farthest, skin(axis, h));
            tallest = max(tallest, h);
        }
    }
    return vec4<f32>(farthest + MARGIN, tallest + SPIKE_MARGIN, 0.0, 1.0);
}

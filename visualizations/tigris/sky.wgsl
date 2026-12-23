// Night over the river: deep indigo above, a warm glow on the horizon breathing with the bass,
// a few faint stars.

fn image(uv: vec2<f32>) -> vec4<f32> {
    // Where the horizon sits on screen: project a far point straight ahead.
    let horizon = project(vec3<f32>(0.0, 0.0, -60.0)).y;
    let above = uv.y - horizon;
    let night = mix(vec3<f32>(0.004, 0.006, 0.02), vec3<f32>(0.0, 0.0, 0.005), clamp(above * 2.0, 0.0, 1.0));
    let glow = exp(-abs(above) * 22.0) * (0.008 + params.glow * 0.08);
    let warm = vec3<f32>(0.9, 0.45, 0.2) * glow;
    // Stars: sparse hashed cells, twinkling slowly.
    let cell = floor(uv * vec2<f32>(aspect(), 1.0) * 220.0);
    let n = hash(u32(cell.x) * 7919u + u32(cell.y) * 104729u);
    let twinkle = 0.6 + 0.4 * sin(frame.time * (1.0 + n * 3.0) + n * TAU);
    let star = select(0.0, (n - 0.996) * 400.0 * twinkle, n > 0.996) * smoothstep(0.0, 0.15, above);
    return vec4<f32>(night + warm + vec3<f32>(0.6, 0.7, 1.0) * star * 0.05, 1.0);
}

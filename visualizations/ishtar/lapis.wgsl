// Deep lapis lazuli: a dark blue that warms faintly at the center as the music gets louder,
// with the stone's faint golden flecks.

fn image(uv: vec2<f32>) -> vec4<f32> {
    let p = (uv - 0.5) * vec2<f32>(aspect(), 1.0);
    let r = length(p);
    let deep = vec3<f32>(0.001, 0.002, 0.009) * (1.2 - r);
    let heart = vec3<f32>(0.006, 0.01, 0.035) * exp(-r * r * 10.0) * (0.3 + params.glow);
    // Pyrite flecks: tiny, sparse, glinting as the view turns.
    let cell = floor(uv * vec2<f32>(aspect(), 1.0) * 300.0);
    let n = hash(u32(cell.x) * 92821u + u32(cell.y) * 68917u);
    let glint = select(0.0, 0.5 + 0.5 * sin(frame.time * 0.7 + n * 40.0), n > 0.997);
    let fleck = vec3<f32>(0.9, 0.7, 0.3) * glint * 0.03;
    return vec4<f32>(max(deep, vec3<f32>(0.0)) + heart + fleck, 1.0);
}

// The night around the lyre: near-black with a hint of bronze, a faint warm glow where the
// crystal sits, breathing with loudness, and a darker edge.

fn image(uv: vec2<f32>) -> vec4<f32> {
    let p = (uv - 0.5) * vec2<f32>(aspect(), 1.0);
    let r = length(p);
    let night = mix(vec3<f32>(0.002, 0.0015, 0.004), vec3<f32>(0.004, 0.003, 0.007), uv.y);
    let heart = vec3<f32>(0.008, 0.005, 0.008) * exp(-r * r * 7.0) * (0.25 + params.glow * 0.75);
    return vec4<f32>((night + heart) * vignette(uv, 0.4, 1.0, 0.6), 1.0);
}

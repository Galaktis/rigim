// Night in the tablet house: near black, a faint warm haze low down, so the glass reads.

fn image(uv: vec2<f32>) -> vec4<f32> {
    let p = (uv - vec2<f32>(0.5, 0.35)) * vec2<f32>(aspect(), 1.0);
    let haze = exp(-dot(p, p) * 2.5);
    let base = mix(vec3<f32>(0.0008, 0.0006, 0.001), vec3<f32>(0.0002, 0.0003, 0.001), uv.y);
    let warm = vec3<f32>(0.006, 0.0035, 0.002) * haze * (0.4 + params.energy);
    return vec4<f32>(base + warm, 1.0);
}

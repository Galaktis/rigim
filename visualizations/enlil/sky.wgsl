// The night around the sculpture: near black, with a faint cool haze behind it that follows
// the breath, so the drop always stands out from the dark.

fn image(uv: vec2<f32>) -> vec4<f32> {
    let p = (uv - vec2<f32>(0.5, 0.52)) * vec2<f32>(aspect(), 1.0);
    let r = length(p);
    let night = mix(vec3<f32>(0.0005, 0.0006, 0.002), vec3<f32>(0.001, 0.0015, 0.004), uv.y);
    let haze = vec3<f32>(0.004, 0.005, 0.012) * exp(-r * r * 4.0) * (0.3 + params.breath);
    return vec4<f32>(night + haze, 1.0);
}

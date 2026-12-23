// The geode, full screen, with a soft vignette so the eye stays on the cluster.

const VIGNETTE: f32 = 0.5;

fn image(uv: vec2<f32>) -> vec4<f32> {
    let color = look(geode, uv).rgb;
    let edge = vignette(uv, 0.35, 1.1, VIGNETTE);
    return vec4<f32>(color * edge, 1.0);
}

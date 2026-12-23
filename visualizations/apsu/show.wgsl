// The drop, full screen: the reduced buffer upscaled with a light unsharp mask (chrome lives on
// crisp edges), and a soft vignette so the room's corners sink into the dark.

const SHARPEN: f32 = 0.35;
const VIGNETTE: f32 = 0.5;

fn image(uv: vec2<f32>) -> vec4<f32> {
    // One texel of the buffer, whatever size the tier gave it.
    let texel = 1.0 / vec2<f32>(textureDimensions(metal));
    let c = look(metal, uv).rgb;
    let blur = (look(metal, uv + vec2<f32>(texel.x, 0.0)).rgb + look(metal, uv - vec2<f32>(texel.x, 0.0)).rgb
        + look(metal, uv + vec2<f32>(0.0, texel.y)).rgb + look(metal, uv - vec2<f32>(0.0, texel.y)).rgb) * 0.25;
    let sharp = max(c + (c - blur) * SHARPEN, vec3<f32>(0.0));
    let edge = vignette(uv, 0.35, 1.1, VIGNETTE);
    return vec4<f32>(sharp * edge, 1.0);
}

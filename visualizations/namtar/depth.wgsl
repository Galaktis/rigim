// The dark the tunnel runs into: near black, with a faint light far down its axis that
// breathes with the song, in the color of the key.

fn image(uv: vec2<f32>) -> vec4<f32> {
    // Where the tunnel's far end sits on screen.
    let far = project(vec3<f32>(0.0, 0.0, -f32(RINGS) * SPACING));
    let d = (uv - far.xy) * vec2<f32>(aspect(), 1.0);
    let r = length(d);
    let glow = exp(-r * r * 14.0) * (0.004 + params.glow * 0.03);
    let dark = vec3<f32>(0.0015, 0.0018, 0.004) * (1.0 - 0.6 * smoothstep(0.2, 0.9, r));
    return vec4<f32>(dark + mix(vec3<f32>(0.5, 0.6, 1.0), key_color(), 0.6) * glow, 1.0);
}

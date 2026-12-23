// A dark room with a faint floor grid under the field, so the bars stand on something.

fn image(uv: vec2<f32>) -> vec4<f32> {
    let ro = frame.camera_position.xyz;
    let rd = ray(uv);
    var color = mix(vec3<f32>(0.003, 0.003, 0.007), vec3<f32>(0.0005, 0.0005, 0.002), clamp(rd.y * 2.0 + 0.5, 0.0, 1.0));
    if rd.y < 0.0 {
        let t = -ro.y / rd.y;
        let p = ro + rd * t;
        let grid = abs(fract(p.xz * (32.0 / 6.0)) - 0.5);
        let line = exp(-min(grid.x, grid.y) * 40.0);
        let inside = 1.0 - smoothstep(3.0, 3.6, max(abs(p.x), abs(p.z + 0.0)));
        color += vec3<f32>(0.02, 0.025, 0.05) * line * inside * exp(-t * 0.08);
    }
    return vec4<f32>(color, 1.0);
}

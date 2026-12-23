// Each point draws two lines: across, to its neighbour in the same ridge (k = 0), and
// downstream, to the same point one ridge older (k = 1). Light fades with distance.

fn streak(p: Particle, i: u32, k: u32) -> Streak {
    let col = i % COLS;
    let row = i / COLS;
    var j = i;
    if k == 0u {
        if col + 1u >= COLS {
            return Streak(vec3<f32>(0.0), vec3<f32>(0.0), 0.0, vec4<f32>(0.0));
        }
        j = i + 1u;
    } else {
        j = ((row + ROWS - 1u) % ROWS) * COLS + col;
    }
    let q = particles[j];
    let age = p.velocity.x;
    // Skip the seam between the newest and the oldest ridge.
    if k == 1u && q.velocity.x < age {
        return Streak(vec3<f32>(0.0), vec3<f32>(0.0), 0.0, vec4<f32>(0.0));
    }
    let h = 0.5 * (p.data.x + q.data.x);
    let fade = exp(-age * 0.014) * smoothstep(0.0, 3.0, age) * (1.0 - smoothstep(f32(ROWS) - 50.0, f32(ROWS), age));
    // Each stretch in the color of the voice sounding there; high ridges burn white-hot.
    // Slowly migrating round the wheel; ridges far downstream a little behind, so colors flow.
    let tint = hue_shift(mix(p.color.rgb, q.color.rgb, 0.5), (frame.time - age * 0.3) / COLOR_TURN_SECONDS);
    var color = mix(tint, vec3<f32>(1.0, 0.92, 0.8), smoothstep(1.6, 3.0, h) * 0.5) * (0.2 + 1.1 * h);
    // The front ridge carries the beat.
    // dimming over the instants before it, so the flare is seen coming.
    color *= 1.0 + (params.pulse * 3.0 - frame.windup * 0.35) * exp(-age * 0.25);
    // Across lines are the ridges: brighter. Downstream lines are faint threads.
    let strength = select(0.25, 1.0, k == 0u);
    return Streak(p.position.xyz, q.position.xyz, 0.004, vec4<f32>(color * fade * strength, 1.0));
}

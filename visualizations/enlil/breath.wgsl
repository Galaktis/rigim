// The dust: the drop's fine body, every grain on its home in a skin with some depth (most near
// the surface). The music deforms the homes and the kick flings fragments (see common.wgsl);
// the grains spring back.

fn simulate(i: u32) {
    let q = particles[i];
    let depth = pow(hash(i * 7u + 1u), 3.0);
    let g = breathe(Grain(q.position, q.velocity, q.color, q.data), i, arrayLength(&particles), depth);
    particles[i] = Particle(g.position, g.velocity, g.color, g.data);
}

// The shards: glass triangles lying flat on the drop like scales, over the dust. They move
// with the same body, but a flung shard tumbles (velocity.w: how far it has tipped over) and
// settles flat again once home; the hats make them spin in place (data.w: their turn).

// How fast a moving shard tips over, and how quickly it lies flat again (per second).
const TUMBLE: f32 = 26.0;
const SETTLE: f32 = 4.0;
// In-place turning: at rest, and at full hats.
const SPIN_REST: f32 = 0.15;
const SPIN_HATS: f32 = 4.0;
// Shards ride just above the dust.
const LIFT: f32 = -0.03;

fn simulate(i: u32) {
    let n = arrayLength(&particles);
    let q = particles[i];
    var p = breathe(Grain(q.position, q.velocity, q.color, q.data), i, n, LIFT);
    let dt = min(frame.delta, 0.05);
    // Only the kick makes shards tumble, as hard as it throws their fragment; the body's own
    // motion leaves them flat.
    let d = fibonacci_sphere(i, n);
    let thrown = length(fragment_push(d, u32(p.data.z))) * voice(KICK).y;
    let tipped = (p.velocity.w + thrown * TUMBLE * dt) * exp(-SETTLE * dt);
    let hats = voice(HATS);
    let way = select(-1.0, 1.0, p.data.y > 0.5);
    let turn = p.data.w + way * (SPIN_REST + hats.x * hats.x * SPIN_HATS + hats.y * SPIN_HATS) * dt;
    p.velocity.w = tipped;
    p.data.w = turn;
    particles[i] = Particle(p.position, p.velocity, p.color, p.data);
}

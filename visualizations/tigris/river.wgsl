// A grid of points: columns across the river, rows downstream. Rows are a ring: the row whose
// turn it is takes the current spectrum, and every row's distance comes from its age, so the
// whole landscape flows without moving any data.

// (COLS and ROWS are in common.wgsl.)
// (`clocks.row` in visualization.toml: rows written per second, the river's speed.)
const WIDTH: f32 = 6.0;
const SPACING: f32 = 0.075;
const HEIGHT: f32 = 0.9;

fn simulate(i: u32) {
    var p = particles[i];
    let col = i % COLS;
    let row = i / COLS;
    // How many rows ago this one was the newest.
    let behind = ring_age(clocks.row, row, ROWS);
    if ring_due(clocks.row, row, ROWS) {
        // This row's turn (or a slow frame went past it: it takes the sound now rather than
        // keep the ridge of a lap ago): capture the spectrum, mirrored (bass in the middle).
        let across = f32(col) / f32(COLS - 1u);
        let x = abs(across * 2.0 - 1.0);
        let level = band(x * 0.92 + 0.02);
        // A gentle curve keeps quiet passages visible and loud ones from shooting up.
        let h = pow(level, 1.6) * params.relief;
        p.data = vec4<f32>(h, 0.0, 0.0, 0.0);
        p.color = vec4<f32>(spectrum_color(x * 0.92 + 0.02), level);
    }
    // Age in rows, continuous: the river flows smoothly between ticks.
    let age = f32(behind) + clocks.row.fract;
    let x = (f32(col) / f32(COLS - 1u) - 0.5) * WIDTH;
    // Rows widen slightly downstream, like a river meeting the plain.
    let spread = 1.0 + age * 0.004;
    p.position = vec4<f32>(x * spread, p.data.x * HEIGHT, -age * SPACING, 1.0);
    p.velocity = vec4<f32>(age, 0.0, 0.0, 0.0);
    particles[i] = p;
}

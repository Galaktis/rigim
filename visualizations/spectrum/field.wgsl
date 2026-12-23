// One bar per particle: columns are frequencies, rows a ring through time. The row whose turn
// it is takes the spectrum now; every row's depth comes from its age, so the field flows back
// without moving data.

// (`clocks.row` in visualization.toml: rows written per second.)
const SIZE: f32 = 6.0;

fn simulate(i: u32) {
    var p = particles[i];
    let col = i % COLS;
    let row = i / COLS;
    // How many rows ago this one was the newest, and whether its turn starts this frame.
    let behind = ring_age(clocks.row, row, ROWS);
    let due = ring_due(clocks.row, row, ROWS);
    let x = (f32(col) + 0.5) / f32(COLS) * 0.94 + 0.03;
    if due {
        p.data = vec4<f32>(0.0, 0.0, frame.silence, 0.0);
    }
    // The newest row keeps following the sound until the next one takes over. (A row that a
    // slow frame went past takes the sound once, rather than keep the bars of a lap ago.)
    if behind == 0u || due {
        let level = band(x);
        p.data.x = pow(level, 1.5) * params.relief;
        p.color = vec4<f32>(spectrum_color(x), level);
    }
    let age = f32(behind) + clocks.row.fract;
    let step = SIZE / f32(COLS);
    let px = (f32(col) + 0.5) * step - SIZE * 0.5;
    let pz = SIZE * 0.5 - age * (SIZE / f32(ROWS));
    p.position = vec4<f32>(px, 0.0, pz, 1.0);
    p.velocity = vec4<f32>(age, step, 0.0, 0.0);
    particles[i] = p;
}

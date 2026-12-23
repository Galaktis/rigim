// Shared by every shader of this folder.

// The grid of points: columns across the river, rows downstream (COLS x ROWS is the particle
// pass's `count` in visualization.toml).
const COLS: u32 = 128u;
const ROWS: u32 = 192u;

// A full turn of the color wheel takes this long: the river's colors migrate slowly.
const COLOR_TURN_SECONDS: f32 = 180.0;

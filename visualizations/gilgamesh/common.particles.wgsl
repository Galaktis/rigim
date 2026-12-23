// Shared by the simulation and the drawing only: what reads `particles`, which the
// fullscreen shaders do not have.

// The particles that hold moments: all but the EXTRA last ones, in whole rows of voices.
fn ring() -> u32 {
    return (arrayLength(&particles) - EXTRA) / VOICE_COUNT * VOICE_COUNT;
}

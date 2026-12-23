# AGENTS.md

Context for coding agents working on **Rigim**. Read this first, then the code.

Machine-specific notes (git-ignored, may be absent):
@AGENTS.local.md

## The project

Rigim is a real-time 3D music visualizer in the spirit of the visualization plugins of
early-2000s desktop music players, written in Rust with Bevy. It is **not a music player**
(no library, no playlist): it listens to whatever the computer is already playing (system
audio loopback) or to a microphone, analyses it, and turns it into visuals. It can also play
one audio file (`--file`) to show or record its visuals.

License: MIT (like Eridu).

Its look and presets are its own: take the genre (audio-reactive full-screen visuals,
switchable presets), never copy a specific existing visualizer's presets, art or names.

The name is Akkadian: *rigmu*, "voice, sound, noise", and *rigim Adad*, "the voice of Adad",
the storm god's thunder. It sits with Galaktis's other Mesopotamian projects (Eridu, Uruk).
Keep that flavor in naming: presets, releases and internal names can borrow Mesopotamian
words, places and myths.

- Repo: https://github.com/Galaktis/rigim, by Galaktis.

## Status

Early work: audio input (loopback, device, `--file`), the analysis (bands, onsets, tempo, voices, bars, song structure, harmony, stereo) and a data-driven visualization engine with nine shipped visualizations, crossfades, `--cycle` and `--record`.
`apsu` is the signature visualization and `spectrum` the reference one.
Particles can be solid boxes with a depth image (`shape = "box"`): Spectrum's bars are solid, with their outlines drawn over them.
A recording knows the whole song: its beats and bars come from a first pass, and it can be upright or square and carry a title and a logo (`--size`, `--title`, `--logo`).
The icon is five cuneiform wedges in the voices' colors (`tools/icon.py` writes `assets/`; `src/icon.rs` for the window, `build.rs` for the Windows executable).
Next: beat-tracking on more songs (the live tracker still reads three quarters of the tempo in some quiet passages).

Every visualization gathers a little before the kick or the beat (`windup`, `kick_due`).
The last pass can dim fast flashes cell by cell (the flash guard, `G` or `--flash-guard`, off by default for the punch it costs; `crossfade.wgsl`).
Letter keys are read by what they type (`help::letter_pressed`), not by their place (AZERTY).
This file describes the intended design; update it as soon as the code says otherwise (the code wins), and keep the **Layout** table in sync.

`ROADMAP.md` lists what is open.

## Layout

Only the files whose role is not clear from their path.

| Path | What |
|---|---|
| `src/settings.rs` | `settings.toml`: what the keys change and where the window is, kept between runs (not for a bench, a screenshot or a recording). |
| `src/awake.rs` | Keeps the display awake while music plays; hides the resting pointer. |
| `src/audio/mod.rs` | Sources → ring → analysis thread → `Audio` resource; offline clock for `--record`; `--dump-analysis`. |
| `src/analysis/mod.rs` | `Analyzer` and `AudioFeatures` (no Bevy, no sound card: unit-tested). |
| `src/analysis/floor.rs` | A microphone's noise floor (the quietest moment of the last ten seconds), gated out as silence. |
| `src/analysis/thump.rs` | A kick heard in the samples under 120 Hz (its envelope jumps), for kicks with no click. |
| `src/analysis/grid.rs` | The beats of a whole song, found afterwards (dynamic programming): what `--record` renders with, and the reference `--dump-analysis` judges the live tracker by. |
| `src/analysis/summary.rs` | How the beat tracker held over a file (beats counted against expected, tempo jumps): the end of `--dump-analysis`. |
| `src/viz/shader.rs` | Generated WGSL around the creator's file; error line mapping. |
| `src/viz/prelude.wgsl` | What every visualization shader can use (audio, camera, helpers). |
| `src/viz/crossfade.wgsl` | The last pass: stretches a stage over the screen, or blends two while switching. |
| `src/shots.rs` | `--screenshot` / `--at`. |
| `tools/icon.py` | Draws the icon into `assets/` (png for the window, ico for the executable, svg). |
| `visualizations/` | Shipped visualizations, one folder each; `README.md` is the creator's guide. |

## Design

### Pipeline

```
capture (audio thread) → ring buffer → analysis (thread) → AudioFeatures (Bevy resource) → presets (render)
```

- **Capture** (`cpal`, **0.18+**): the audio callback only copies samples (as `[mid, side]`:
  the channels' mean, and half of left minus right) into a lock-free SPSC ring buffer (`ringbuf` or `rtrb`). Nothing else runs there: no
  allocation, no lock, no logging, no FFT. If the buffer is full, drop samples, never wait.
  - Windows: WASAPI loopback (an input stream built on the default *output* device).
  - macOS: Core Audio loopback, supported by cpal since 0.17 on macOS 14.6+ (it creates an
    aggregate device). Older macOS needs a virtual device (BlackHole); say so in the error
    message.
  - Linux: enable cpal's `pipewire` and `pulseaudio` features (native backends since 0.18;
    cpal picks PipeWire > PulseAudio > ALSA at runtime) and capture the sink's monitor. Through
    plain ALSA, cpal silently captures the default *input* (the mic) instead of what is playing.
  - Also: any input device (microphone, line-in) chosen with `--device`.
  - Follow the default output device when it changes (headphones plugged in): cpal does not
    reroute or reliably notify on WASAPI, so poll the default device and rebuild the stream.
    Survive the device disappearing (`DeviceNotAvailable` / `StreamInvalidated` in the error
    callback: keep rendering a silent signal, retry). Never `panic!` in the error callback.
- **Analysis** runs on its own thread at a fixed hop (2048-sample window for bass resolution,
  512 hop at 48 kHz ≈ 94 updates/s), decoupled from the frame rate. Every constant assumes
  44.1–48 kHz, so streams at other rates (a card at 96 or 192 kHz, a 16 kHz headset) are
  resampled to it first, on that thread:
  - FFT (`realfft`) with a Hann window leaning toward the newest samples (its peak half a
    hop before its end, so an attack shows within the hop it starts in), magnitudes in dB, mapped to log-spaced bands
    (e.g. 64 bands, 20 Hz–20 kHz), plus coarse bass / mid / treble levels.
  - RMS and peak loudness, with automatic gain (slow-moving normalization) so quiet and loud
    tracks both fill the screen. What the computer plays is captured after the system's
    volume: such clean streams are lifted up to ×1000 (a microphone ×30), so the picture
    does not fade with the volume knob.
  - Onsets and beats: spectral flux with an adaptive threshold (fires on the threshold
    crossing, no peak wait); tempo and beat phase by fitting sinusoids to the novelty curve
    (real-time PLP: Meier, Chiu, Müller, TISMIR 2024), each tempo helped by the fit at its double and smoothed
    over the fits, confidence = how much the best tempo stands out from the others. `--dump-analysis --file x.mp3` prints it per second for tuning, then a summary
    (beats counted against those the tempo implies, how regular they are, tempo jumps): compare
    it before and after any change to the tracker.
  - The waveform (last N samples, for oscilloscope-style presets).
  - Silence detection (pause the expensive effects, show an idle state).
- **`AudioFeatures`** is a plain struct (bands, levels, beat, onset strength, BPM, phase,
  waveform) published to Bevy as the latest snapshot behind a mutex (held for a copy, never
  taken in the audio callback).
  Systems read the freshest snapshot each frame and smooth it on the render side
  (attack/release), so visuals are smooth at any fps.
- **Visualizations** are data, not code: a folder with a `visualization.toml` (camera, named
  params shaped from audio signals, offscreen buffers, an ordered list of passes) and plain
  WGSL files, so anyone can write one without compiling Rigim. `visualizations/README.md` is
  the creator's guide; keep it in sync with `src/viz/`. Pass kinds: `fullscreen` (a fragment
  function `image(uv)`) and `particles` (GPU compute `simulate(i)` + camera-facing sprites
  `sprite(p, i)` / `shade(f)`, streaks, or solid boxes `solid(p, i)` with a depth image). The engine prepends `src/viz/prelude.wgsl` and generated
  bindings, so creators write small functions; it watches the files and reloads on save,
  shows compile errors on screen with the creator's line numbers, and keeps the last working
  version running. Passes draw into the HDR view target between the main pass and bloom
  (`Core3dSystems::EarlyPostProcess`). Pass order decides which image a pass reads; that is
  resolved once per load/resize into one bind group per ping-pong parity, so a frame only
  picks bind groups (no allocation). Switching folders crossfades (1.5 s): both versions draw
  into their stages and the last pass blends them; each version owns its frame/params uniforms
  (the main world keeps shaping the previous one's params for a while). Reloading the same
  folder swaps at once. A folder is loaded once and kept while its files are unchanged, and
  its pipelines are queued once per loaded version (Bevy never frees a shader or a pipeline):
  switching back or changing tier only reallocates images and particle buffers. Still to come: more pass kinds (instanced meshes), per-visualization
  settings saved.

### Testability

The analysis must not depend on a sound card: it takes `&[f32]` samples and a sample rate.
Unit tests feed it synthetic signals (sine at a known frequency → expected band, clicks at
120 BPM → expected tempo, silence → no beat).

### File input, playback and recording

- `--file song.mp3` decodes the file (`symphonia`: mp3, flac, ogg, wav) and **plays it**
  through the default output (a cpal output stream), so the visuals can be watched in sync.
  The analysis is clocked by the samples actually handed to the output, not by wall time.
  `--mute` analyses at real-time speed without playing (benches, screenshots).
- `--record out.mp4` does **not** play anything: it renders offline at a fixed timestep
  (1/fps of audio per frame, analysis stepped by exactly that many samples), so the video is
  frame-exact however slow the render; ffmpeg then muxes the original file's audio back in.
  It analyses the whole file first and renders with the song's beats and bars found that way
  (`analysis/grid.rs`, `bars::KnownMeter`), on time from the first bar; `--one-pass` keeps the
  live guess.
  Built on Eridu's `record.rs` (GPU readback → writer thread → ffmpeg stdin, PNGs without
  ffmpeg). Sync: readbacks arrive late, and the first ones are empty while Bevy's own
  pipelines compile; the warmup holds the audio and draws black until a rendered frame comes
  back, then one white marker frame measures the latency, and that many late arrivals are
  skipped. Checked with a click track: the flash lands within a frame of the click.
- Test audio stays out of git (copyrighted music); keep it in `.git/info/exclude`.

### Ideas for later (not decisions)

- Full-screen on a chosen monitor, a transparent always-on-top mode, a screensaver mode.
- User presets as data (TOML + WGSL), hot-reloaded.
- MIDI or OSC input for live shows.
- Show the current track (Windows SMTC, Linux MPRIS, macOS MediaRemote), as BeSpec does.

## Build, run, test

```sh
cargo build --release
cargo run --release
cargo run --release -- --file song.mp3 --viz apsu
cargo run --release -- --file song.mp3 --mute --screenshot shot.png --at 5,12   # look without a screen
cargo test --release                   # also compiles every shipped shader (naga): no GPU needed
cargo clippy --release --all-targets   # keep it warning-free (tests included)
cargo fmt                              # rustfmt defaults; CI will check it
```

Rigim has no headless mode: `--bench`, `--screenshot` and `--record` open a window. On Windows,
run them through `tools/run-hidden.ps1` (a separate desktop that is never shown) so nothing
appears on the screen; its header shows how. `--dump-analysis` opens no window.
Before and after touching a shader or the render code, record frames of the visualizations
concerned with `tools/record-frames.sh` and compare them with `tools/compare-frames.py`
(Git Bash, Python with Pillow): `--record` gives the same frames on every run, so "SAME" means
the picture did not change, and a difference is yours to explain. Read its verdict before
writing that nothing changed.
How to bench: alone (a build running beside it took one from ~180 to 127 fps), with
`--bench --bench-runs 3 --seconds 23 --viz <name>` (each run feeds the file again from its
start, leaves a 3 s warm-up out and measures the same 20 s; nothing compiles while measuring),
and compare the median p50 frame times, not the fps. Mind the spread it prints: on a
laptop with an integrated GPU, quiet and warm, identical runs agree within 1–5%, but the first minutes are
10–15% faster (it heats up) and with other programs running runs differ by 25%. To compare two
builds, run them in turns with `tools/compare-bench.ps1` (it warms up first); the same build
against itself reads within 2–5%, so smaller gains are noise. The window's real size follows
the display's scale (1920×1080 or 1600×900 on the same laptop): it is printed with the result.

Always build and run in **release**. Use the same profiles as Eridu: `dev` with
`opt-level = 1` for our code and `3` for dependencies, plus a `dist` profile (thin LTO, one
codegen unit, stripped) for shipped binaries.

Turn Bevy's default features off and list only what's used (`Cargo.toml` comments say why).
Bevy's own audio (`bevy_audio`) is not needed: capture goes through `cpal`.

## Environment gotchas

- Bevy is **0.20** (like Eridu). APIs differ from older tutorials: `Bloom` lives in
  `bevy::post_process::bloom`, `px(..)` for `Val`, `MessageWriter<AppExit>` + `.write(..)`,
  `Camera::world_to_viewport` returns a `Result`. When unsure, read the sources in
  `~/.cargo/registry/src/*/bevy_*-0.20.*`.
- cpal callbacks run on a real-time audio thread: a stall there causes dropouts in *other*
  apps' sound on some systems. Treat it as sacred.
- Sample formats and rates vary per device (f32/i16/u16, 44.1/48/96 kHz, 1–8 channels):
  convert to f32 mono at the ring buffer's input, carry the real sample rate to the analysis
  (which resamples: never do it in the callback).

## Conventions

- Small focused functions, doc comments explaining *why*, named constants for every tunable
  (window size, band count, smoothing times, thresholds).
- Few dependencies, prefer std. Expected: `bevy`, `cpal` (0.18+), `realfft`, a ring buffer crate,
  `serde` + `toml` for config; a WAV/audio decoder only for `--file`.
- Code, comments, docs and commit messages in English.
- Never copy code from AGPL or unlicensed projects.

## Performance rules

Performance is a feature: smooth on modest machines, stunning on strong ones, and **low
latency** (sound to screen well under 50 ms, or beats look late).

- **Never block the audio callback**, and never block a frame (IO and analysis off the main
  thread, channels between threads).
- **No allocations in hot paths**: audio callback, analysis loop, per-frame systems. Reuse
  buffers (FFT scratch, `Local<Vec<_>>`, fields on resources).
- **No entity per particle.** Anything that comes in thousands is GPU instances or a compute /
  shader effect, drawn in few draw calls.
- **Quality tiers** (`low | high | ultra`, `Q` or `--tier`): each pass's particle count,
  offscreen buffers halved on `low`, and `frame.tier` for shaders that can do less per pixel.
  On an integrated GPU `low` barely changes the frame time: measure before
  counting on it.
- **Render scale** (`--scale 0.25..1 | auto`, `S`): visualizations are drawn into a stage of
  the window's size times the scale and stretched over the screen; `auto` lowers it when
  frames are slow and tries it higher when they have been on time (`src/viz/scale.rs`). This
  is what helps on a 4K screen (a heavy one went 30 → 45 → 61 fps at 1, 0.7, 0.5). `auto` is the default
  for a normal run (nothing changes while frames are on time); a bench, a screenshot and a
  recording draw at 1.
- **Noise per pixel**: `soft_noise` and `soft_flow` read a 64³ volume of random values bound
  in group 0 (one filtered fetch; `noise` is eight hashes, `flow` twenty-four). They took up to a
  quarter off heavy frames at 4K; `noise` stays for thin lines, and Lapis was slower with them: measure.
- **The way to the screen**: each frame is drawn before the next is prepared (`--pipelined off`,
  the default but for a recording): one frame sooner after the sound under vsync, for 0.5 to
  1.1 ms a frame. A bench runs that way too (`--pipelined on` to compare). `--vsync off` does not wait for the screen.
- **Measure**: an `F3` overlay (fps, frame time, analysis time, how long sound waits for its features and how long after them the frame is presented, audio latency) and a `--bench`
  mode on a reference WAV that prints frame-time percentiles, run before and after any change
  to a hot path.

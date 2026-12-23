# Writing a visualization

A visualization is a folder: one `visualization.toml` and a few WGSL shader files. Rigim finds
every folder under `visualizations/` (next to the executable, or the current directory),
switches between them with the arrow keys, and **reloads one as soon as you save a file**.
Errors show on screen, with your line numbers; the last working version keeps running.

A folder is all there is to share: shaders are named by their file name alone (a path is
refused), and WGSL has no files and no network, so a visualization cannot reach outside it.

Nine come with Rigim; each shows techniques worth borrowing:

- `spectrum`, `tigris`: ring-buffer grids of particles (solid boxes with their outlines, ridges
  drawn as streaks).
- `ishtar`, `gilgamesh`: per-voice ring buffers of moments; Gilgamesh never forgets and drives
  its own view by moving the scene.
- `apsu`: a raymarched chrome SDF (a spike lattice on a cube-sphere grid) reflecting a
  procedural studio whose lights are the voice colors.
- `namtar`: the waveform (`wave(x)`) wrapped into rings, a ring buffer of them as a tunnel.
- `lapis`: exact ray / convex-prism hits (no marching) with one refraction; a tiny `table`
  buffer computes the shards once per frame for every pixel to read.
- `enlil`, `lyre`: particles springing to homes, settling on nodal surfaces.

A `common.wgsl` in the folder is added to every one of its shaders: put the constants and
helpers they share there (errors in it point at `(common.wgsl)` lines). A
`common.particles.wgsl` is added to the particle shaders only (simulation and drawing): put
there the helpers that read `particles`, which a fullscreen shader does not have (Gilgamesh
has one).

Start with `rigim --new <name>`: it makes a small one (a ring in the shape of the spectrum,
one shader, one param) in `./visualizations/<name>`. Or copy a shipped one, rename it, and
change `name` in its `visualization.toml`.
Run Rigim with `--viz <folder>` to start on it, and `--file song.mp3` to work against a fixed
song instead of whatever is playing.

## `visualization.toml`

```toml
name = "My visualization"
description = "One line about it"
author = "You"

[camera]            # an orbit around the origin (all optional)
distance = 6.0
height = 0.3        # eye height, in units of distance
spin = 1.0          # turns per minute
fov = 50.0          # degrees, top to bottom (side to side on an upright screen, so a
                    # scene framed for a wide one is seen whole there, smaller)
upright_distance = 1.0  # on an upright picture (9:16), stand this many times further: for
                    # a scene wider than high, which would lose its sides
beat_push = 0.05    # pushes in by this fraction of distance on each beat
bar_push = 0.03     # the same on each bar's first beat
phrase_drift = 12.0 # a new angle every four bars, within this many degrees, reached slowly
sway = 10.0         # a slow swing either way, in degrees (on top of spin)
sway_period = 40.0  # seconds per swing
look_at = [0.0, 0.0, 0.0]

[camera.follow]     # your own params move the camera (all optional; see below)
distance = "zoom"   # `params.zoom` multiplies the distance
orbit = "turn"      # `params.turn`, in degrees, is added to the orbit's angle

[params.glow]       # read as `params.glow` in every shader
from = "bass"       # follow an audio signal...
attack = 0.02       # seconds to rise
release = 0.4       # seconds to fall
scale = 1.5         # then value * scale + offset
offset = 0.0

[params.hue]
value = 0.6         # ...or hold a constant: edit, save, watch it change

[params.travel]     # a speed summed over time: the shaders get the distance
from = "level"
scale = 4.0
offset = 0.5
integrate = true    # a clock or a journey that speeds up with the music, never jumping
# wrap = 6.2832     # with integrate: the sum starts over there (an angle, a phase), so it
                    # stays exact however long the visualization runs

[clocks.row]        # read as `clocks.row` in every shader: an exact tick counter
rate = 30.0         # ticks per second (up to four clocks)

[[buffer]]          # an offscreen image passes draw into and read
name = "trails"
feedback = true     # keeps last frame's content (trails, smoke, echoes)
scale = 0.5         # of the window size, 0.05 to 2 (halved again on the low tier)

[[buffer]]          # or a buffer of an exact size, whatever the window and the tier:
name = "table"      # a table of values computed once per frame, a simulation's grid
size = [64, 4]      # pixels, up to 8192 each way (not with `scale`)

[[pass]]            # passes run in order, every frame
kind = "fullscreen"
shader = "fade.wgsl"
target = "trails"   # default: the screen
inputs = ["trails"] # buffers it reads, by name
blend = "replace"   # replace (default), add, alpha
# particles = "swarm"  # reads the particles of the particle pass with that `name`

[[pass]]
kind = "particles"
# name = "swarm"    # only needed for a fullscreen pass to read its particles
simulate = "swarm.wgsl"
draw = "spark.wgsl"
count = { low = 20_000, high = 100_000, ultra = 400_000 }
shape = "sprite"    # sprite (default), streak (glowing line segments) or box (solid boxes)
depth = false       # true: these sprites or streaks are hidden by the boxes drawn before them
segments = 1        # streaks per particle (up to 8): lines to several neighbours
target = "trails"
blend = "add"       # default for particles
inputs = ["flow"]   # buffers its simulation and its drawing read, by name
```

Audio signals for `from`: `level`, `peak`, `bass`, `mid`, `treble`, `onset` (attacks: drums,
plucked notes), `beat` (1 on each beat, falling until the next), `beat_phase` (0 on the beat
to 1 just before the next), `confidence` (how sure the beat tracker is), `silence`.

Before the beat, and bars: `windup` (0, then rising to 1 over the last 0.18 s before each
beat, 0 again on it: for what gathers before the hit), `bar` and `bar_phase` (like `beat` and
`beat_phase` over a bar of four beats), `bar_confidence` (how much one beat of the four
stands out by its kick: 0 when every beat sounds the same, and `bar` is then 0 too),
`kick_due` (how likely a kick is on the next beat: 1 when it fell on that beat of the last
two bars). `windup * kick_due` is "a kick is about to land".

The song's larger shape: `buildup` (0..1: the drums get denser, the sound brighter, the bass
falls away) and `drop` (1 when the bass and the kick come back after a build-up, falling over
a second). Most songs have no drop, and many no build-up: use them for more, never for the
main thing.

Harmony: `chord` (1 on each chord change, falling fast) and `key_confidence` (how well the
last seconds fit a key). In shaders, `key_color()` is a color for the key (related keys have
neighbouring colors), `frame.key_hue` the same as a hue, `chroma(i)` how much each of the
twelve notes sounds. Change colors on chords and keys rather than on a timer.

Voices: the mix split roughly into instruments. `kick`, `snare` (snare, claps, toms), `hats`
(hi-hats, cymbals), `bass_line` (sustained low notes), `melody` (voice, leads, chords) are how
loud each one is, against its own recent peak, so a voice that comes in lights up; `kick_hit`,
`snare_hit`, `hats_hit`, `bass_line_hit`, `melody_hit` are 1 on each hit or new note and fall
fast; `melody_pitch` and `bass_line_pitch` say where they are, low to high. The split is a
causal harmonic/percussive one, not real source separation: a plucked bass note can read as
a kick, a sung consonant as a snare.

The camera can follow the music through your params: `[camera.follow]` names a param for
`orbit` (degrees added to the angle), `distance` (multiplies it: 1 leaves it), `height`
(added), `fov` (degrees added) and `look_x`, `look_y`, `look_z` (added to `look_at`). Each
gets the param's value as the shaders do, after its smoothing, `scale`, `offset` and
`integrate`: `from = "bass"`, `scale = -0.15`, `offset = 1.0` on `distance` comes closer
with the bass; an `integrate` param on `orbit` turns faster when the music is loud; `from =
"drop"` on `height` lifts the eye on a drop. Give them slow `attack` and `release` (a
camera that twitches is tiring), and keep `spin = 0.0` if `orbit` does all the turning.
(No shipped visualization uses it yet.)

A buffer read by a pass shows what earlier passes drew into it this frame; read by the pass
that draws into it (or before anything did), it shows last frame's. The first pass drawing
into a buffer each frame starts from transparent black. Everything is HDR: values above 1 glow
through the bloom.

A particle pass reads buffers too (`inputs`), in its simulation and in its drawing, with
`look(buffer, uv)` or `textureLoad(buffer, texel, 0)`: particles carried by a fluid that a
fullscreen pass computes, agents that leave a trail in a feedback buffer and steer by it.

A fullscreen pass can read a particle pass's particles: give that pass a `name`, and the
fullscreen one `particles = "<name>"`. Its shader then has `particles[i]` and
`arrayLength(&particles)` (and the folder's `common.particles.wgsl`): a few lights that
are particles shading a raymarched scene, a field drawn from where the particles are. A
pass that comes before the particle pass sees last frame's. Read a few of them per pixel,
not thousands.

Values every pass needs, computed once per frame: give them a small buffer of a fixed size
(`size = [16, 1]`), fill it in a first fullscreen pass (one value per pixel: `u32(uv.x *
16.0)` says which), and let the other passes name it in `inputs` and read it with
`textureLoad(table, vec2<u32>(k, 0u), 0)`. That is cheaper than working the same thing out
for every pixel or particle (Lapis' `table` holds its shards this way). Mind the half
floats: three digits, and nothing above 65000.

A buffer's size follows the window: `scale` times the window's size, times the render scale
the viewer chose (`S`, or `auto` lowering it on a slow machine), halved on the `low` tier.
It is made anew, empty, whenever one of those changes (a `size` buffer too). Shaders that
count in pixels read the real size: `target_size()` for the buffer being drawn into,
`textureDimensions(buffer)` for one being read.

Buffers hold half floats (16 bits): about three significant digits. They are poor
accumulators: a slow average kept in a feedback buffer (`new = mix(old, x, 0.01)`) stops
moving once the step is under half a unit in the last place, a few percent short of its
goal. Let the engine do it instead, on the CPU and exactly:
`[params.slow]`, `from = "level"`, `attack = 5`, `release = 5`. Large numbers lose their
fraction the same way: keep a position that grows in two parts, or in an `integrate` param.

## Shaders

Write plain WGSL functions; Rigim adds the plumbing (bindings, entry points). Each kind of
file defines:

| File | Defines |
|---|---|
| fullscreen `shader` | `fn image(uv: vec2<f32>) -> vec4<f32>`: the color at `uv` (0..1, y up). |
| particles `simulate` | `fn simulate(i: u32)`: updates `particles[i]` (runs once per particle per frame). |
| particles `draw` | `fn sprite(p: Particle, i: u32) -> Sprite`, and optionally `fn shade(f: SpriteFragment) -> vec4<f32>`. |
| particles `draw`, `shape = "streak"` | `fn streak(p: Particle, i: u32, k: u32) -> Streak` (`k`: which of the `segments`), and optionally `fn shade(f: StreakFragment) -> vec4<f32>`. |
| particles `draw`, `shape = "box"` | `fn solid(p: Particle, i: u32) -> Solid`, and optionally `fn shade(f: SolidFragment) -> vec4<f32>`. |

`Particle` has four `vec4<f32>` fields: `position`, `velocity`, `color`, `data`, all yours.
They start at zero: treat `position.w == 0.0` as "not born yet". `Sprite(position, size,
color)` is a camera-facing square of half-width `size`; `SpriteFragment` gives `uv` (-1..1
across it) and `color`. Without `shade`, sprites are soft round dots. `Streak(start, end,
width, color)` is a segment of half-width `width` (never thinner than a pixel: thinner ones
get dimmer, alpha included, which keeps fine lines smooth); `StreakFragment.uv` runs 0..1
along it and -1..1 across, and `StreakFragment.flag` is the alpha you gave the streak, never
dimmed: use it to tell kinds of marks apart in `shade` (`if f.flag > 1.5 { … }`). A zero-length
streak is a square: draw dots that way, with your own `shade`.

`Solid(center, half, turn, color)` is a solid box: `half` its half-size along its own three
axes, `turn` how it is turned (`NO_TURN`, or `turn_about(axis, angle)`; `turned(v, q)` turns a
vector the same way). Boxes hide what is behind them, each other included: use `blend =
"replace"` for them. `SolidFragment` gives each pixel's `position` in the world, the face's
`normal`, `uv` (0..1 across the face), `local` (-1..1 inside the box, along its axes) and the
box's `color`; without `shade`, a box is its color lit from above. A zero `half` draws nothing.
Sprites and streaks drawn after the boxes on the same target go behind them with `depth =
true` (they are blended, so they never hide each other); fullscreen passes ignore the boxes:
draw the background first.

`draw` files can read any particle (`particles[j]`), so a particle can draw a line to its
neighbour. `arrayLength(&particles)` is the count for the current quality tier. Particles
that must not race write only themselves.

A ring buffer makes histories without moving data: declare a clock (`[clocks.row]`,
`rate = 30.0`) and let slot `clocks.row.tick % count` take the new value. `ring_due(clocks.row,
slot, count)` says when a slot's turn starts (once a lap; after a slow frame, for every slot it
went past, so no stale entry is left), `ring_age(clocks.row, slot, count)` how many ticks ago
that was, and `clocks.row.fract` how far the current tick has gone (0..1), for smooth motion
between ticks. Do not build ticks from `frame.time` (`u32(frame.time * rate)`): an f32 of
seconds skips and doubles ticks after a while, and a slow frame skips some for good.

Available everywhere:

- `frame`: `time` (seconds since your visualization was switched to: it starts over each
  time), `delta`, `resolution`, `level`, `peak`, `bass`, `mid`, `treble`, `onset`,
  `beat`, `beat_phase`, `bpm`, `confidence`, `silence`, `beats`, `beat_in` (seconds to the
  next beat; 1000 without a tempo), `windup`, `bar`, `bar_phase`, `bars`, `bar_confidence`,
  `kick_due`, `buildup`, `drops` and `sections` (counts so far: a section is a lasting
  change of the sound, known a second or two after it happens), `since_drop` (seconds; 1000
  before the first), `key` (0 = C … 11 = B), `key_minor`, `key_confidence`, `key_hue`
  (the key's place on the circle of fifths, 0..1, turning smoothly when the key changes),
  `view_proj`,
  `inverse_view_proj`, `camera_position`, `camera_right`, `camera_up`.
- `params.<name>`: your parameters. `clocks.<name>`: your clocks (`tick`, `started`, `fract`,
  `rate`), with `ring_due` and `ring_age`.
- `beat_ahead(t)`: `frame.beat` as it will be `t` seconds from now, at the current tempo:
  what to draw now for something that takes `t` seconds to arrive.
- `chroma(i)`: how much note `i` sounds (0 = C … 11 = B), 0..1; `audio.chord`: `x` the
  chord's root, `y` 1 if minor, `z` seconds since it changed, `w` changes so far;
  `key_color()`: a color for the key, grey while it is unsure.
- `pan(x)` and `width(x)`: in stereo, where the sound at `x` of the spectrum sits between
  the speakers (-1 left, 0 centered, 1 right) and how wide it is (0 a point, 1 two unrelated
  channels); `pan(voice_x(KICK))` places a voice. 0 for a mono source. (No shipped
  visualization uses them yet.)
- `band(x)`: the spectrum at `x` (0 = 20 Hz, 1 = 20 kHz, log scale), 0..1.
- `band_ago(x, seconds)`: the same as it was `seconds` ago, and `voice_ago(v, seconds)`: how
  loud a voice was then. The engine keeps the last `HISTORY_SECONDS` (17), sixty rows a
  second, the same for every visualization and already full when yours is switched to: a
  spectrogram, a landscape of the last seconds, an echo, without a ring buffer of particles
  to fill. Each call reads four texels (two for a voice): fine per particle or per pixel
  of a small buffer, to be counted in a march. (No shipped visualization uses it yet: the
  ones that draw the past keep their own rings.)
- `wave(x)`: the waveform (0 = oldest, 1 = newest sample), -1..1. (No shipped visualization
  uses it yet, nor `shape = "sprite"` or `beat_push`: they work, but have no example.)
- `voice(KICK)` (or `SNARE`, `HATS`, `BASS_LINE`, `MELODY`; `VOICE_COUNT` of them): `x` its
  level, `y` its hit pulse, `z` its pitch (for drums, how bright), `w` seconds since its last hit
  (1000 before its first hit, and never more: test `w < 999.0` before treating it as a time).
- `voice_hit_age(v, k)`: seconds since the voice's hit number `k` counting back (0 the
  latest, the same as `voice(v).w`; up to 3), 1000 where there was none: ripples that
  overlap, echoes, a rhythm drawn as marks, without storing hit times yourself.
- `voice_hits(v)`: hits of a voice so far: changes exactly once per hit, the same in every pass
  and particle (a seed for "this hit", or the index to append at).
- `voice_color(v)`: each voice's color, shared by the shipped visualizations (kick ember, snare
  ivory, hats sky blue, bass line violet, melody gold; Spectrum and Tigris turn them slowly
  round the color wheel, and Lyre shifts them, on purpose). `voice_x(v)`: where it sounds, as a
  spectrum position. `spectrum_color(x)`: the voices sounding at `x`, mixed by loudness.
- `look(buffer, uv)`: reads a buffer (fullscreen passes, for their `inputs`).
- `vignette(uv, inner, outer, amount)`: a darkening toward the corners to multiply the last
  pass's color by (`color * vignette(uv, 0.35, 1.1, 0.5)`); it does not darken the sides of
  a screen wider than 16:9 any further.
- `aspect()`, `project(world)`, `ray(uv)`: screen and camera helpers. `frame.resolution` and
  `aspect()` are those of what the screen passes draw into (the window, or less when the
  viewer lowers the drawing size), even in a pass that draws into a smaller buffer.
- `target_size()`: the size in pixels of what this pass draws into (its buffer as large as
  it really is, or the picture), and `target_texel()`: one of its pixels in `uv` units (the
  step to the next pixel, for a blur or a simulation's neighbours).
  `textureDimensions(buffer)` gives the size of a buffer being read, and
  `textureLoad(buffer, texel, 0)` reads one texel exactly (`look` filters between texels).
- `voice_range(v)` (the part of the spectrum a voice covers, as two spectrum positions),
  `spectrum_x(hz)`, `hash_vec3(p)`, `rigim_sampler` (the filtering sampler `look` uses).
- `frame.tier` (`TIER_LOW`, `TIER_HIGH`, `TIER_ULTRA`) and `by_tier(low, high, ultra)`: the
  quality the viewer chose, to march fewer steps on `low` (`apsu/metal.wgsl` does).
- `hash(u32)`, `hash3(u32)`, `noise(vec3)`, `flow(vec3)`, `palette(t, a, b, c, d)`,
  `rotate2(p, angle)`, `sq(x)`, `PI`, `TAU`.
- Colors and directions: `hue_shift(rgb, turns)` (round the color wheel, keeping the
  brightness), `turn_x(v, angle)` and `turn_y(v, angle)`, `random_direction(u32)` (a point
  of the unit sphere), `fibonacci_sphere(i, n)` (point `i` of `n` spread evenly over it),
  `box_corner(c)` (corner 0..3 of a square, -1 or 1 each way: boxes drawn as outlines).
- For raymarching: `smin(a, b, k)` (two distances melted together), `segment_distance(p, a,
  b)` and `box2(p, half_size)` in 2D, `extrude(d2, z, half)`, `capsule(p, a, b, r)`,
  `fresnel(cos_i, f0)` (Schlick; 0.04 for glass), and `fast_hash(vec3)` / `fast_noise(vec3)`
  (0..1; several times cheaper than `noise`, coarser: for a march that reads it many times
  per pixel, as clouds do).
- `soft_noise(vec3)` (-1..1) and `soft_flow(vec3)`: `noise` and `flow` read from a volume
  of random values, one filtered fetch each (`flow` is three noises of eight hashes).
  They look alike but are another field, repeat every 64 units and move in steps of about
  0.01: for soft things read per pixel (patches, glows, grain), not for
  thin lines drawn where a noise crosses a value. Measure before keeping it: it took up to
  a quarter off a frame that reads a lot of noise on a large screen, and made Lapis slower.
- `heard(v)`: `voice(v)` with its `w` capped at 60 s (safe to multiply, and to keep in a
  buffer). `finite4(v)`: whether a `vec4` holds only real numbers. In a streak's draw file,
  `NO_STREAK` is what `streak` returns for a particle that draws nothing.

These names are taken: a function of yours called `look`, `smin`, `vignette`… is an error
("redefinition"). Rename yours, or use the engine's.

The full list, with comments, is in [`src/viz/prelude.wgsl`](../src/viz/prelude.wgsl).

## Making it good

- Map sound to sight the way people expect: loud is big and bright, high pitch is high and
  small, attacks are sharp, the beat moves things. Keep each mapping simple and visible.
- Use `beat_phase` to land motion *on* the beat rather than after it, and `windup` to start
  it before: a viewer reads motion as in time when it can be seen coming (Apsû's drop
  draws in before the kick).
- Leave room for silence and quiet passages: dim, slow, still beautiful.
- Lights add up: with `blend = "add"`, many faint particles look better than few bright ones.
- Credit what inspired you: `credit = "After so-and-so's work"` shows with the name.
- WGSL's `pow` of a negative base is NaN on some drivers, even `pow(x, 2.0)`: square with
  `sq(x)`, and clamp the base of the others (`pow(max(1.0 - facing, 0.0), 5.0)`: a dot product
  of unit vectors can exceed 1 by a hair). Rigim drops NaN and infinite pixels from every
  output (they would spread through the bloom to a black screen), but NaN in particle state
  stays: check with `is_finite(x)`.
- Check the cost with `F3` and on the `low` tier (`Q` cycles tiers).

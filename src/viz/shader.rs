//! Builds the WGSL the GPU compiles from a visualization's shader file: the prelude (audio,
//! camera, helpers), the visualization's `Params` and buffers under the names it gave them,
//! the entry points, then the file itself. Creators write small functions; the engine does
//! the plumbing.

/// What a shader file is for, and so what it must define.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// `fn image(uv: vec2<f32>) -> vec4<f32>`: the color at `uv` (0..1, y up).
    Fullscreen,
    /// The same, reading a particle pass's `particles` (bound after its buffers).
    FullscreenParticles,
    /// `fn simulate(index: u32)`: updates `particles[index]` once per frame.
    Simulate,
    /// `fn sprite(p: Particle, index: u32) -> Sprite`: where and how big each particle is;
    /// optionally `fn shade(f: SpriteFragment) -> vec4<f32>`: its pixels (a soft dot if absent).
    Draw,
    /// `fn streak(p: Particle, index: u32, k: u32) -> Streak`: a segment per particle (or
    /// `segments` of them); optionally `fn shade(f: StreakFragment) -> vec4<f32>`.
    DrawStreak { segments: u32 },
    /// `fn solid(p: Particle, index: u32) -> Solid`: a solid box per particle; optionally
    /// `fn shade(f: SolidFragment) -> vec4<f32>`: its pixels (lit by one light if absent).
    DrawBox,
}

const PRELUDE: &str = include_str!("prelude.wgsl");

const PARTICLE: &str = "
// Particles start zeroed: `simulate` can treat `position.w == 0.0` as \"not born yet\".
struct Particle {
    position: vec4<f32>,
    velocity: vec4<f32>,
    color: vec4<f32>,
    data: vec4<f32>,
}
";

const FULLSCREEN_ENTRY: &str = "
struct RigimFullscreen {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle covering the target.
@vertex
fn rigim_vertex(@builtin(vertex_index) i: u32) -> RigimFullscreen {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: RigimFullscreen;
    out.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn rigim_fragment(in: RigimFullscreen) -> @location(0) vec4<f32> {
    return rigim_clean(image(in.uv));
}
";

const SIMULATE_ENTRY: &str = "
@group(1) @binding(0) var<storage, read_write> particles: array<Particle>;

@compute @workgroup_size(64)
fn rigim_simulate(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&particles) {
        return;
    }
    simulate(id.x);
}
";

const DRAW_ENTRY: &str = "
@group(1) @binding(0) var<storage, read> particles: array<Particle>;

// Where a particle is drawn: a camera-facing square of half-width `size` around `position`.
struct Sprite {
    position: vec3<f32>,
    size: f32,
    color: vec4<f32>,
}

// A pixel of a sprite: `uv` runs -1..1 across it.
struct SpriteFragment {
    uv: vec2<f32>,
    color: vec4<f32>,
}

struct RigimSprite {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
}

@vertex
fn rigim_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> RigimSprite {
    let s = sprite(particles[i], i);
    let corner = vec2<f32>(f32(v & 1u), f32((v >> 1u) & 1u)) * 2.0 - 1.0;
    let world = s.position
        + (frame.camera_right.xyz * corner.x + frame.camera_up.xyz * corner.y) * s.size;
    var out: RigimSprite;
    out.position = frame.view_proj * vec4<f32>(world, 1.0);
    if s.size <= 0.0 {
        // Hidden: outside the clip volume.
        out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    out.uv = corner;
    out.color = s.color;
    return out;
}

@fragment
fn rigim_fragment(in: RigimSprite) -> @location(0) vec4<f32> {
    return rigim_clean(shade(SpriteFragment(in.uv, in.color)));
}
";

const STREAK_ENTRY: &str = "
@group(1) @binding(0) var<storage, read> particles: array<Particle>;

// A glowing segment from `start` to `end`, of half-width `width` (world units; never thinner
// than a pixel: thinner lines get dimmer instead, which keeps them smooth).
struct Streak {
    start: vec3<f32>,
    end: vec3<f32>,
    width: f32,
    color: vec4<f32>,
}

// No streak at all: what `streak` returns for a particle that draws nothing.
const NO_STREAK: Streak = Streak(vec3<f32>(0.0), vec3<f32>(0.0), 0.0, vec4<f32>(0.0));

// A pixel of a streak: `uv.x` runs 0..1 from start to end, `uv.y` -1..1 across. `color` is
// the streak's, dimmed (alpha too) when the streak is thinner than a pixel; `flag` is its
// alpha exactly as `streak` gave it, for a `shade` that draws several kinds of marks.
struct StreakFragment {
    uv: vec2<f32>,
    color: vec4<f32>,
    flag: f32,
}

struct RigimStreak {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) flag: f32,
}

@vertex
fn rigim_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) n: u32) -> RigimStreak {
    let i = n / RIGIM_SEGMENTS;
    let s = streak(particles[i], i, n % RIGIM_SEGMENTS);
    let along = f32(v & 1u);
    let across = f32((v >> 1u) & 1u) * 2.0 - 1.0;
    let a = frame.view_proj * vec4<f32>(s.start, 1.0);
    let b = frame.view_proj * vec4<f32>(s.end, 1.0);
    var out: RigimStreak;
    out.uv = vec2<f32>(along, across);
    out.flag = s.color.a;
    if s.width <= 0.0 || a.w <= 0.05 || b.w <= 0.05 {
        // Hidden, or crossing the camera: outside the clip volume.
        out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.color = vec4<f32>(0.0);
        return out;
    }
    let half = rigim_target.size * 0.5;
    let screen_a = a.xy / a.w * half;
    let screen_b = b.xy / b.w * half;
    let delta = screen_b - screen_a;
    var dir = vec2<f32>(1.0, 0.0);
    if dot(delta, delta) > 1e-6 {
        dir = normalize(delta);
    }
    let normal = vec2<f32>(-dir.y, dir.x);
    var clip = mix(a, b, along);
    // World half-width to pixels at this end's depth (view_proj[1][1] is the focal scale).
    let pixels = s.width * frame.view_proj[1][1] * half.y / clip.w;
    let drawn = max(pixels, 1.0);
    // Ends extend by the half-width too, so segments meeting at a point join smoothly.
    let offset = (normal * across + dir * (along * 2.0 - 1.0)) * drawn;
    clip = vec4<f32>(clip.xy + offset / half * clip.w, clip.zw);
    out.position = clip;
    out.color = s.color * (pixels / drawn);
    return out;
}

@fragment
fn rigim_fragment(in: RigimStreak) -> @location(0) vec4<f32> {
    return rigim_clean(shade(StreakFragment(in.uv, in.color, in.flag)));
}
";

const BOX_ENTRY: &str = "
@group(1) @binding(0) var<storage, read> particles: array<Particle>;

// A solid box: its center, its half-size along its own three axes, how it is turned (a
// quaternion: `NO_TURN`, or `turn_about(axis, angle)`), and its color. Boxes hide what is
// behind them, each other included. A zero `half` draws nothing.
struct Solid {
    center: vec3<f32>,
    half: vec3<f32>,
    turn: vec4<f32>,
    color: vec4<f32>,
}

const NO_TURN: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 1.0);

// The turn by `angle` (radians) about `axis`.
fn turn_about(axis: vec3<f32>, angle: f32) -> vec4<f32> {
    return vec4<f32>(normalize(axis) * sin(angle * 0.5), cos(angle * 0.5));
}

// `v` turned by the quaternion `q`.
fn turned(v: vec3<f32>, q: vec4<f32>) -> vec3<f32> {
    return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
}

// A pixel of a box: where it is in the world, the face's normal, `uv` 0..1 across the face,
// `local` -1..1 inside the box along its own axes, and the box's color.
struct SolidFragment {
    position: vec3<f32>,
    normal: vec3<f32>,
    uv: vec2<f32>,
    local: vec3<f32>,
    color: vec4<f32>,
}

struct RigimSolid {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) local: vec3<f32>,
    @location(4) @interpolate(flat) color: vec4<f32>,
}

// Six faces of two triangles: vertex `v` of 36.
@vertex
fn rigim_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> RigimSolid {
    let s = solid(particles[i], i);
    let face = v / 6u;
    // The corners of a face, as two triangles: 0 1 2, 2 1 3.
    let corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[v % 6u];
    let across = vec2<f32>(f32(corner & 1u), f32(corner >> 1u));
    // The face looks along one axis (out or back); the two others span it.
    let axis = face / 2u;
    let out_ = f32(face % 2u) * 2.0 - 1.0;
    var local = vec3<f32>(0.0);
    var normal = vec3<f32>(0.0);
    local[axis] = out_;
    normal[axis] = out_;
    local[(axis + 1u) % 3u] = across.x * 2.0 - 1.0;
    local[(axis + 2u) % 3u] = across.y * 2.0 - 1.0;
    let world = s.center + turned(local * s.half, s.turn);
    var out: RigimSolid;
    out.position = frame.view_proj * vec4<f32>(world, 1.0);
    out.world = world;
    out.normal = turned(normal, s.turn);
    out.uv = across;
    out.local = local;
    out.color = s.color;
    return out;
}

@fragment
fn rigim_fragment(in: RigimSolid) -> @location(0) vec4<f32> {
    return rigim_clean(shade(SolidFragment(in.world, in.normal, in.uv, in.local, in.color)));
}
";

const DEFAULT_BOX_SHADE: &str = "
// The default box look: its color, lit from above and a little from everywhere.
fn shade(f: SolidFragment) -> vec4<f32> {
    let light = normalize(vec3<f32>(0.4, 0.8, 0.45));
    let lit = 0.25 + 0.75 * max(dot(f.normal, light), 0.0);
    return vec4<f32>(f.color.rgb * lit, f.color.a);
}
";

const DEFAULT_STREAK_SHADE: &str = "
// The default streak look: bright core, soft edges.
fn shade(f: StreakFragment) -> vec4<f32> {
    let edge = 1.0 - f.uv.y * f.uv.y;
    return f.color * edge * edge;
}
";

const DEFAULT_SHADE: &str = "
// The default sprite look: a soft round dot.
fn shade(f: SpriteFragment) -> vec4<f32> {
    let d = dot(f.uv, f.uv);
    if d >= 1.0 {
        discard;
    }
    let falloff = (1.0 - d) * (1.0 - d);
    return f.color * falloff;
}
";

/// The folder's shared file: appended to every shader of the folder (WGSL declarations can come
/// in any order), so constants and helpers live in one place.
pub const COMMON_FILE: &str = "common.wgsl";
/// A second one, appended to the particle shaders only (simulation and drawing): helpers that
/// read `particles`, which a fullscreen shader does not have.
pub const PARTICLES_FILE: &str = "common.particles.wgsl";

/// Where the creator's lines sit in a generated shader, to point errors at them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lines {
    /// Lines before the creator's file.
    pub offset: usize,
    /// Lines of the creator's file; `common.wgsl` (if any) starts one line after them.
    pub user: usize,
    /// Lines of `common.wgsl`; `common.particles.wgsl` (if any) starts one line after them.
    pub common: usize,
}

/// A folder's shared files, as read from disk.
#[derive(Clone, Copy, Default)]
pub struct Shared<'a> {
    /// `common.wgsl`.
    pub common: Option<&'a str>,
    /// `common.particles.wgsl`.
    pub particles: Option<&'a str>,
}

/// The full source, and where the creator's lines are in it.
pub fn build(
    stage: Stage,
    file_name: &str,
    user: &str,
    shared: Shared,
    params: &[&str],
    clocks: &[&str],
    inputs: &[&str],
) -> (String, Lines) {
    let mut out = String::with_capacity(PRELUDE.len() + user.len() + 4096);
    out.push_str(&params_struct(params));
    out.push_str(&clocks_struct(clocks));
    out.push_str(PRELUDE);
    // The buffers the pass reads: group 1 for a fullscreen pass, group 2 for a particle
    // pass's shaders (their group 1 is the particles).
    let fullscreen = matches!(stage, Stage::Fullscreen | Stage::FullscreenParticles);
    let group = if fullscreen { 1 } else { 2 };
    for (i, name) in inputs.iter().enumerate() {
        out.push_str(&format!(
            "@group({group}) @binding({i}) var {name}: texture_2d<f32>;\n"
        ));
    }
    match stage {
        Stage::Fullscreen | Stage::FullscreenParticles => {
            // The particle type too (no buffer): a folder's `common.wgsl` may use it.
            out.push_str(PARTICLE);
            if stage == Stage::FullscreenParticles {
                out.push_str(&format!(
                    "@group(1) @binding({}) var<storage, read> particles: array<Particle>;\n",
                    inputs.len()
                ));
            }
            out.push_str(FULLSCREEN_ENTRY);
        }
        Stage::Simulate => {
            out.push_str(PARTICLE);
            out.push_str(SIMULATE_ENTRY);
        }
        Stage::Draw => {
            out.push_str(PARTICLE);
            out.push_str(DRAW_ENTRY);
            if !defines(user, "shade") {
                out.push_str(DEFAULT_SHADE);
            }
        }
        Stage::DrawStreak { segments } => {
            out.push_str(PARTICLE);
            out.push_str(&format!("const RIGIM_SEGMENTS: u32 = {segments}u;\n"));
            out.push_str(STREAK_ENTRY);
            if !defines(user, "shade") {
                out.push_str(DEFAULT_STREAK_SHADE);
            }
        }
        Stage::DrawBox => {
            out.push_str(PARTICLE);
            out.push_str(BOX_ENTRY);
            if !defines(user, "shade") {
                out.push_str(DEFAULT_BOX_SHADE);
            }
        }
    }
    out.push_str(&format!("\n// ---- {file_name} ----\n"));
    let offset = out.lines().count();
    out.push_str(user);
    if !user.ends_with('\n') {
        out.push('\n');
    }
    let user_lines = out.lines().count() - offset;
    let mut common_lines = 0;
    if let Some(common) = shared.common {
        out.push_str(&format!("// ---- {COMMON_FILE} ----\n"));
        let before = out.lines().count();
        out.push_str(common);
        if !common.ends_with('\n') {
            out.push('\n');
        }
        common_lines = out.lines().count() - before;
    }
    // (Wherever `particles` exists: not in a plain fullscreen shader.)
    if let Some(particles) = shared.particles.filter(|_| stage != Stage::Fullscreen) {
        out.push_str(&format!("// ---- {PARTICLES_FILE} ----\n"));
        out.push_str(particles);
        out.push('\n');
    }
    (
        out,
        Lines {
            offset,
            user: user_lines,
            common: common_lines,
        },
    )
}

/// The visualization's parameters as a uniform struct, padded to 16 bytes (an empty one still
/// needs a member).
fn params_struct(params: &[&str]) -> String {
    let mut out = String::from("struct Params {\n");
    for name in params {
        out.push_str(&format!("    {name}: f32,\n"));
    }
    let padded = params.len().max(1).next_multiple_of(4);
    for i in params.len()..padded {
        out.push_str(&format!("    _pad{i}: f32,\n"));
    }
    out.push_str("}\n\n");
    out
}

/// The visualization's clocks as a uniform struct of `Clock`s (an empty one still needs a
/// member).
fn clocks_struct(clocks: &[&str]) -> String {
    let mut out = String::from(
        "// `tick` counts up `rate` times a second, exactly, however long the visualization
// runs; `fract` is how far into the tick (0..1); `started` is how many ticks began during
// this frame: 0 or 1, more after a slow frame (see `ring_due`).
struct Clock {
    tick: u32,
    started: u32,
    fract: f32,
    rate: f32,
}

struct Clocks {
",
    );
    for name in clocks {
        out.push_str(&format!("    {name}: Clock,\n"));
    }
    if clocks.is_empty() {
        out.push_str("    _none: Clock,\n");
    }
    out.push_str("}\n\n");
    out
}

/// Whether `source` defines a function named `name` (a light check, comments included).
fn defines(source: &str, name: &str) -> bool {
    source.split("fn ").skip(1).any(|rest| {
        rest.trim_start()
            .strip_prefix(name)
            .is_some_and(|after| after.trim_start().starts_with('('))
    })
}

/// Turns a compiler message about the generated source into one about the creator's file:
/// their line numbers (in `file:LINE:COL` and in the excerpt's gutter), their file name, no
/// wgpu boilerplate, and ASCII frames (the overlay font has no box-drawing characters).
pub fn clean_error(message: &str, lines: Lines, file: &str) -> String {
    // wgpu wraps naga's message in a few lines of its own; naga's starts at "Shader '…".
    let start = message
        .lines()
        .position(|l| l.starts_with("Shader '"))
        .unwrap_or(0);
    let mut out = String::with_capacity(message.len());
    for line in message.lines().skip(start) {
        let line = line
            .replace("Shader '' ", "")
            .replace("wgsl:", &format!("{file}:"));
        let line = map_gutter(&map_positions(&line, lines), lines);
        out.extend(line.chars().map(ascii_frame));
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// `name:LINE:COL` → the creator's line.
fn map_positions(line: &str, lines: Lines) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(':') {
        out.push_str(&rest[..=at]);
        rest = &rest[at + 1..];
        let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && rest[digits..].starts_with(':') {
            out.push_str(&user_line(&rest[..digits], lines));
            rest = &rest[digits..];
        }
    }
    out.push_str(rest);
    out
}

/// An excerpt line `188 │ code` → the creator's line number.
fn map_gutter(line: &str, lines: Lines) -> String {
    let indent = line.len() - line.trim_start().len();
    let body = &line[indent..];
    let digits = body.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || !body[digits..].starts_with(' ') {
        return line.to_string();
    }
    format!(
        "{}{}{}",
        &line[..indent],
        user_line(&body[..digits], lines),
        &body[digits..]
    )
}

fn user_line(digits: &str, lines: Lines) -> String {
    let Lines {
        offset,
        user,
        common,
    } = lines;
    match digits.parse::<usize>() {
        // Past `common.wgsl` and the next separator: `common.particles.wgsl`.
        Ok(line) if common > 0 && line > offset + user + 1 + common + 1 => {
            format!("({PARTICLES_FILE}){}", line - offset - user - common - 2)
        }
        // Past the creator's file and the separator: `common.wgsl`.
        Ok(line) if line > offset + user + 1 => {
            format!("({COMMON_FILE}){}", line - offset - user - 1)
        }
        Ok(line) if line > offset => (line - offset).to_string(),
        Ok(line) => format!("(engine){line}"),
        Err(_) => digits.to_string(),
    }
}

fn ascii_frame(c: char) -> char {
    match c {
        '│' | '┃' | '║' => '|',
        '─' | '━' | '═' => '-',
        '\u{2500}'..='\u{257f}' => '+',
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_become_a_padded_struct() {
        let s = params_struct(&["glow", "hue"]);
        assert!(s.contains("glow: f32") && s.contains("hue: f32"));
        assert_eq!(s.matches(": f32").count(), 4);
        assert_eq!(params_struct(&[]).matches(": f32").count(), 4);
    }

    #[test]
    fn clocks_become_a_struct_of_clocks() {
        let s = clocks_struct(&["row", "moment"]);
        assert!(s.contains("row: Clock,") && s.contains("moment: Clock,"));
        assert!(!s.contains("_none"));
        assert!(clocks_struct(&[]).contains("_none: Clock,"));
    }

    #[test]
    fn inputs_are_bound_by_name() {
        let (source, _) = build(
            Stage::Fullscreen,
            "a.wgsl",
            "fn image(uv: vec2<f32>) -> vec4<f32> { return look(trails, uv); }",
            Shared::default(),
            &[],
            &[],
            &["trails"],
        );
        assert!(source.contains("@group(1) @binding(0) var trails: texture_2d<f32>;"));
        // A particle pass's shaders read buffers too, after their particles.
        let (source, _) = build(
            Stage::Simulate,
            "s.wgsl",
            "fn simulate(i: u32) { particles[i].color = look(trails, vec2<f32>(0.5)); }",
            Shared::default(),
            &[],
            &[],
            &["trails"],
        );
        assert!(source.contains("@group(2) @binding(0) var trails: texture_2d<f32>;"));
    }

    #[test]
    fn a_default_shade_only_when_missing() {
        let sprite = "fn sprite(p: Particle, i: u32) -> Sprite { return Sprite(p.position.xyz, 0.1, p.color); }";
        let (without, _) = build(
            Stage::Draw,
            "d.wgsl",
            sprite,
            Shared::default(),
            &[],
            &[],
            &[],
        );
        assert!(without.contains("The default sprite look"));
        let custom =
            format!("{sprite}\nfn shade(f: SpriteFragment) -> vec4<f32> {{ return f.color; }}");
        let (with, _) = build(
            Stage::Draw,
            "d.wgsl",
            &custom,
            Shared::default(),
            &[],
            &[],
            &[],
        );
        assert!(!with.contains("The default sprite look"));
    }

    #[test]
    fn the_offset_points_at_the_first_user_line() {
        let (source, lines) = build(
            Stage::Simulate,
            "s.wgsl",
            "// first\nfn simulate(i: u32) {}",
            Shared {
                common: Some("// shared"),
                particles: Some("// for particles"),
            },
            &[],
            &[],
            &[],
        );
        assert_eq!(source.lines().nth(lines.offset), Some("// first"));
        // The shared file comes right after the creator's file and its separator, the
        // particles' one after that.
        assert_eq!((lines.user, lines.common), (2, 1));
        assert_eq!(
            source.lines().nth(lines.offset + lines.user + 1),
            Some("// shared")
        );
        let at = lines.offset + lines.user + 1 + lines.common + 1;
        assert_eq!(source.lines().nth(at), Some("// for particles"));
        assert_eq!(
            user_line(&(at + 1).to_string(), lines),
            "(common.particles.wgsl)1"
        );
        // A fullscreen shader has no particles: it does not get that file.
        let (fullscreen, _) = build(
            Stage::Fullscreen,
            "f.wgsl",
            "fn image(uv: vec2<f32>) -> vec4<f32> { return vec4<f32>(0.0); }",
            Shared {
                common: Some("// shared"),
                particles: Some("// for particles"),
            },
            &[],
            &[],
            &[],
        );
        assert!(fullscreen.contains("// shared") && !fullscreen.contains("// for particles"));
        // Unless it reads a particle pass's particles: then it has them, after its buffers.
        let (reading, _) = build(
            Stage::FullscreenParticles,
            "f.wgsl",
            "fn image(uv: vec2<f32>) -> vec4<f32> { return particles[0].color; }",
            Shared {
                common: None,
                particles: Some("// for particles"),
            },
            &[],
            &[],
            &["trails"],
        );
        assert!(reading.contains("// for particles"));
        assert!(
            reading
                .contains("@group(1) @binding(1) var<storage, read> particles: array<Particle>;")
        );
    }

    #[test]
    fn errors_point_at_the_creators_lines() {
        let message = "Could not create shader module: Validation Error\n\nCaused by:\n  \
            In Device::create_shader_module\n\nShader '' parsing error: unknown `oops`\n    \
            ┌─ wgsl:188:47\n    │\n188 │ return oops;\n";
        assert_eq!(
            clean_error(
                message,
                Lines {
                    offset: 187,
                    user: 20,
                    common: 0,
                },
                "apsu/water.wgsl"
            ),
            "parsing error: unknown `oops`\n    +- apsu/water.wgsl:1:47\n    |\n1 | return oops;"
        );
        let lines = Lines {
            offset: 100,
            user: 10,
            common: 0,
        };
        assert_eq!(map_positions("x:12:3", lines), "x:(engine)12:3");
        assert_eq!(map_positions("x:115:3", lines), "x:(common.wgsl)4:3");
        assert_eq!(map_positions("no numbers: here", lines), "no numbers: here");
    }

    #[test]
    fn functions_are_found() {
        assert!(defines("fn shade (f: X)", "shade"));
        assert!(!defines("fn shader(f: X)", "shade"));
        assert!(!defines("let shade = 1;", "shade"));
    }
}

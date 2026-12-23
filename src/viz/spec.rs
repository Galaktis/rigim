//! The `visualization.toml` format: what a visualization folder declares. The engine turns it
//! into GPU passes; the shaders (plain WGSL files next to it) do the drawing.
//!
//! ```toml
//! name = "Apsû"
//! description = "The sweet waters under the earth"
//! author = "Galaktis"
//! credit = "After so-and-so's work"   # optional: whose work inspired it
//!
//! [camera]                 # optional: an orbit around the origin
//! distance = 6.0
//! spin = 1.0               # turns per minute
//!
//! [camera.follow]          # optional: the camera moved by the visualization's own params
//! distance = "zoom"        # `params.zoom` multiplies the distance
//!
//! [params.glow]            # `params.glow` in every shader
//! from = "bass"            # an audio signal (see `Signal`), or a constant `value`
//! attack = 0.01            # seconds to rise
//! release = 0.3            # seconds to fall
//! scale = 1.5
//! integrate = true         # optional: the shaders get its sum over time (a speed → a distance)
//! wrap = 6.2832            # optional, with integrate: the sum starts over there (an angle)
//!
//! [clocks.row]             # `clocks.row` in every shader: an exact tick counter
//! rate = 30.0              # ticks per second
//!
//! [[buffer]]               # an offscreen image passes can draw into and read
//! name = "trails"
//! feedback = true          # keeps last frame's content, readable as `trails_previous`
//! scale = 0.5              # of the window size (0.05 to 2; halved again on the low tier)
//!
//! [[buffer]]
//! name = "table"
//! size = [64, 4]           # or exactly this many pixels, whatever the window and the tier
//!
//! [[pass]]
//! kind = "fullscreen"      # a fragment shader over the whole target
//! shader = "sky.wgsl"
//! target = "trails"        # default: the screen
//! inputs = ["trails"]      # buffers it reads (each as a texture of that name)
//! particles = "swarm"      # optional: reads that particle pass's `particles`
//!
//! [[pass]]
//! kind = "particles"
//! name = "swarm"           # optional: for a fullscreen pass to read its particles
//! simulate = "swarm.wgsl"  # compute shader: `fn simulate(index: u32)`
//! draw = "spark.wgsl"      # vertex + fragment of each particle (a camera-facing quad)
//! count = { low = 20_000, high = 100_000, ultra = 400_000 }
//! blend = "add"
//! inputs = ["trails"]      # buffers its two shaders read: particles carried by a fluid
//! ```

use std::collections::BTreeMap;

use serde::Deserialize;

/// Up to this many named parameters (they share one small uniform buffer).
pub const MAX_PARAMS: usize = 32;
/// Up to this many clocks (they share one small uniform buffer).
pub const MAX_CLOCKS: usize = 4;
/// A clock ticks at most this often.
pub const MAX_CLOCK_RATE: f32 = 1000.0;
/// Up to this many buffers per visualization.
pub const MAX_BUFFERS: usize = 8;
/// A buffer of a fixed size is at most this wide and high.
pub const MAX_BUFFER_SIDE: u32 = 8192;
/// A fullscreen pass reads at most this many buffers.
pub const MAX_INPUTS: usize = 4;
/// Particle counts are capped, whatever the file says.
pub const MAX_PARTICLES: u32 = 4_000_000;

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    /// Whose work inspired it, shown with its name.
    #[serde(default)]
    pub credit: String,
    #[serde(default)]
    pub camera: Camera,
    #[serde(default)]
    pub params: BTreeMap<String, Param>,
    #[serde(default)]
    pub clocks: BTreeMap<String, Clock>,
    #[serde(default, rename = "buffer")]
    pub buffers: Vec<Buffer>,
    #[serde(rename = "pass")]
    pub passes: Vec<Pass>,
}

/// An orbit camera around the origin, slowly turning, optionally pushed in on each beat.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields, default)]
pub struct Camera {
    pub distance: f32,
    /// Height of the eye above the orbit plane, in units of `distance`.
    pub height: f32,
    /// Orbit speed, in turns per minute.
    pub spin: f32,
    /// Vertical field of view, in degrees.
    pub fov: f32,
    /// On an upright picture (9:16) the camera stands this many times further: a wide scene
    /// keeps its sides. Reached gradually from a square picture, where it is 1.
    pub upright_distance: f32,
    /// How much the camera pushes in on each beat (fraction of `distance`).
    pub beat_push: f32,
    /// The same on each bar's first beat (when one stands out).
    pub bar_push: f32,
    /// The orbit takes a new place every phrase (four bars), within this many degrees either
    /// way, gliding there over the phrase.
    pub phrase_drift: f32,
    /// A slow side-to-side swing on top of the spin, in degrees either way.
    pub sway: f32,
    /// Seconds for one swing.
    pub sway_period: f32,
    /// The point looked at (and orbited).
    pub look_at: [f32; 3],
    /// Params of the visualization that move the camera.
    pub follow: Follow,
}

/// The camera driven by the visualization: each entry names one of its params, whose value
/// (after its smoothing, scale, offset and `integrate`) moves the camera every frame. So the
/// music moves the view: closer with the bass, round with an integrated speed, up on a drop.
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields, default)]
pub struct Follow {
    /// Degrees added to the orbit's angle.
    pub orbit: Option<String>,
    /// Multiplies `distance` (1 leaves it).
    pub distance: Option<String>,
    /// Added to `height`.
    pub height: Option<String>,
    /// Degrees added to `fov`.
    pub fov: Option<String>,
    /// Added to `look_at`, each way.
    pub look_x: Option<String>,
    pub look_y: Option<String>,
    pub look_z: Option<String>,
}

impl Follow {
    /// The params named, with what each drives (for error messages).
    pub fn names(&self) -> impl Iterator<Item = (&'static str, &String)> {
        [
            ("orbit", &self.orbit),
            ("distance", &self.distance),
            ("height", &self.height),
            ("fov", &self.fov),
            ("look_x", &self.look_x),
            ("look_y", &self.look_y),
            ("look_z", &self.look_z),
        ]
        .into_iter()
        .filter_map(|(what, name)| name.as_ref().map(|name| (what, name)))
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            distance: 6.0,
            height: 0.3,
            spin: 1.0,
            fov: 50.0,
            upright_distance: 1.0,
            beat_push: 0.0,
            bar_push: 0.0,
            phrase_drift: 0.0,
            sway: 0.0,
            sway_period: 40.0,
            look_at: [0.0; 3],
            follow: Follow::default(),
        }
    }
}

/// A named value the shaders read: an audio signal shaped by smoothing and a scale, or a
/// constant (edit it, save, see it change).
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Param {
    #[serde(default)]
    pub from: Option<Signal>,
    #[serde(default)]
    pub value: f32,
    #[serde(default)]
    pub attack: f32,
    #[serde(default)]
    pub release: f32,
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default)]
    pub offset: f32,
    /// The shaders get the value summed over time (per second) instead: a distance travelled
    /// at a music-driven speed, a clock running faster with the bass, an angle turned.
    #[serde(default)]
    pub integrate: bool,
    /// With `integrate`: the sum starts over at this value (an angle at `6.2832`, a phase at
    /// `1.0`), so it stays small and exact however long the visualization runs.
    #[serde(default)]
    pub wrap: Option<f64>,
}

fn one() -> f32 {
    1.0
}

/// A tick counter the shaders read: for ring buffers of moments (a row of the spectrum thirty
/// times a second) and anything stepped. The engine counts in f64, so a tick is never skipped
/// or doubled however long the visualization runs, which ticks built from `frame.time` in a
/// shader cannot promise.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Clock {
    /// Ticks per second.
    pub rate: f32,
}

/// The audio signals a parameter can follow.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    Level,
    Peak,
    Bass,
    Mid,
    Treble,
    /// Attack strength (drums, plucked notes).
    Onset,
    /// 1 on each beat, then falling (shape it with `release`).
    Beat,
    /// Position between beats, 0 on the beat to 1 just before the next.
    BeatPhase,
    /// How sure the beat tracker is.
    Confidence,
    /// The rise before each beat: 0, then 0 to 1 over the last 0.18 s, 0 again on the beat.
    Windup,
    /// Like `beat` and `beat_phase` over a bar of four beats (`bar` fades when no beat of
    /// the four stands out), and how much the bar's first beat stands out.
    Bar,
    BarPhase,
    BarConfidence,
    /// How likely a kick is on the next beat (it fell there in the last two bars).
    KickDue,
    /// How much the music is building up (denser drums, brighter, the bass falling away).
    Buildup,
    /// 1 on a drop (the bass and the kick back after a build-up), falling over a second.
    Drop,
    /// 1 on each chord change, falling fast.
    Chord,
    /// How well the music of the last seconds fits its key.
    KeyConfidence,
    /// 1 while nothing plays.
    Silence,
    /// How loud each voice is (the mix split into instruments, roughly).
    Kick,
    Snare,
    Hats,
    BassLine,
    Melody,
    /// 1 on each of a voice's hits (a drum hit, a new note), then falling fast.
    KickHit,
    SnareHit,
    HatsHit,
    BassLineHit,
    MelodyHit,
    /// Where the melody and the bass line are, low to high, `0..1`.
    MelodyPitch,
    BassLinePitch,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Buffer {
    pub name: String,
    #[serde(default)]
    pub feedback: bool,
    /// Fraction of the window's size (lower tiers shrink it further).
    #[serde(default = "one")]
    pub scale: f32,
    /// Or exactly this many pixels, whatever the window, the render scale and the tier: a
    /// table of values, a simulation's grid.
    #[serde(default)]
    pub size: Option<[u32; 2]>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Pass {
    Fullscreen {
        shader: String,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        inputs: Vec<String>,
        /// A particle pass, by its `name`: this pass reads its particles (`particles[i]`,
        /// `arrayLength(&particles)`), as they are when it runs.
        #[serde(default)]
        particles: Option<String>,
        #[serde(default)]
        blend: Blend,
    },
    Particles {
        /// For a fullscreen pass that reads these particles.
        #[serde(default)]
        name: Option<String>,
        simulate: String,
        draw: String,
        count: Count,
        /// `sprite` (a camera-facing square per particle), `streak` (line segments) or `box`
        /// (a solid box, hiding what is behind it).
        #[serde(default)]
        shape: Shape,
        /// Sprites and streaks hidden by the boxes in front of them (boxes drawn before, on
        /// the same target). Boxes always are.
        #[serde(default)]
        depth: bool,
        /// Streaks drawn per particle (`k` in `streak(p, i, k)`): lines to several neighbours.
        #[serde(default = "one_segment")]
        segments: u32,
        #[serde(default)]
        target: Option<String>,
        /// Buffers the simulation and the drawing read (each as a texture of that name).
        #[serde(default)]
        inputs: Vec<String>,
        #[serde(default = "additive")]
        blend: Blend,
    },
}

fn one_segment() -> u32 {
    1
}

/// How each particle is drawn.
#[derive(Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// `fn sprite(p: Particle, i: u32) -> Sprite`.
    #[default]
    Sprite,
    /// `fn streak(p: Particle, i: u32, k: u32) -> Streak`: a glowing segment.
    Streak,
    /// `fn solid(p: Particle, i: u32) -> Solid`: a solid box, lit, in front of or behind the
    /// others by its depth.
    Box,
}

/// At most this many streaks per particle.
pub const MAX_SEGMENTS: u32 = 8;

fn additive() -> Blend {
    Blend::Add
}

#[derive(Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    /// Overwrite the target.
    #[default]
    Replace,
    /// Light adds up: glows, sparks.
    Add,
    /// Ordinary transparency (premultiplied alpha).
    Alpha,
}

/// A particle count per quality tier.
#[derive(Deserialize, Debug, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct Count {
    pub low: u32,
    pub high: u32,
    pub ultra: u32,
}

/// Whether `file` names a file of the folder itself: no folder, no drive, no way up.
fn in_the_folder(file: &str) -> bool {
    !matches!(file, "" | "." | "..") && !file.contains(['/', '\\', ':'])
}

impl Spec {
    pub fn parse(text: &str) -> Result<Self, String> {
        let spec: Spec = toml::from_str(text).map_err(|e| e.to_string())?;
        spec.check()?;
        Ok(spec)
    }

    /// Catches mistakes the format can't: unknown buffers, bad names, too many of something.
    fn check(&self) -> Result<(), String> {
        if self.passes.is_empty() {
            return Err("no [[pass]]: nothing to draw".into());
        }
        // A visualization is its folder and nothing else: a shader named by a path would have
        // Rigim read a file from anywhere (and show its lines in the error on screen).
        if let Some(file) = self.shader_files().into_iter().find(|f| !in_the_folder(f)) {
            return Err(format!(
                "shader \"{file}\": a file of this folder, by its name alone (no path)"
            ));
        }
        if self.params.len() > MAX_PARAMS {
            return Err(format!("at most {MAX_PARAMS} params"));
        }
        if self.buffers.len() > MAX_BUFFERS {
            return Err(format!("at most {MAX_BUFFERS} buffers"));
        }
        if self.clocks.len() > MAX_CLOCKS {
            return Err(format!("at most {MAX_CLOCKS} clocks"));
        }
        for (what, name) in self.camera.follow.names() {
            if !self.params.contains_key(name) {
                return Err(format!("camera.follow.{what}: no param named \"{name}\""));
            }
        }
        for (name, clock) in &self.clocks {
            if !(clock.rate > 0.0 && clock.rate <= MAX_CLOCK_RATE) {
                return Err(format!(
                    "clock {name}: rate must be above 0, up to {MAX_CLOCK_RATE} ticks a second"
                ));
            }
        }
        for name in self
            .params
            .keys()
            .chain(self.clocks.keys())
            .chain(self.buffers.iter().map(|b| &b.name))
        {
            if !is_identifier(name) {
                return Err(format!(
                    "\"{name}\" can't be a shader name: letters, digits and _ only"
                ));
            }
        }
        for (name, param) in &self.params {
            match param.wrap {
                Some(_) if !param.integrate => {
                    return Err(format!(
                        "param {name}: wrap only applies with integrate = true"
                    ));
                }
                Some(period) if period <= 0.0 || !period.is_finite() => {
                    return Err(format!("param {name}: wrap must be a positive number"));
                }
                _ => {}
            }
        }
        for buffer in &self.buffers {
            if !(0.05..=2.0).contains(&buffer.scale) {
                return Err(format!(
                    "buffer {}: scale must be within 0.05..2",
                    buffer.name
                ));
            }
            if let Some(size) = buffer.size {
                if buffer.scale != 1.0 {
                    return Err(format!(
                        "buffer {}: either scale or size, not both",
                        buffer.name
                    ));
                }
                if size
                    .iter()
                    .any(|side| !(1..=MAX_BUFFER_SIDE).contains(side))
                {
                    return Err(format!(
                        "buffer {}: size must be within 1..{MAX_BUFFER_SIDE} each way",
                        buffer.name
                    ));
                }
            }
        }
        let known = |name: &String| self.buffers.iter().any(|b| &b.name == name);
        for (i, pass) in self.passes.iter().enumerate() {
            let n = i + 1;
            let (target, inputs) = match pass {
                Pass::Fullscreen {
                    target,
                    inputs,
                    particles,
                    ..
                } => {
                    if let Some(name) = particles
                        && self.particle_pass(name).is_none()
                    {
                        return Err(format!("pass {n}: no particle pass named \"{name}\""));
                    }
                    (target, inputs.as_slice())
                }
                Pass::Particles {
                    target,
                    inputs,
                    count,
                    shape,
                    segments,
                    ..
                } => {
                    if count.ultra > MAX_PARTICLES {
                        return Err(format!("pass {n}: at most {MAX_PARTICLES} particles"));
                    }
                    if !(1..=MAX_SEGMENTS).contains(segments) {
                        return Err(format!("pass {n}: segments must be 1 to {MAX_SEGMENTS}"));
                    }
                    if *segments > 1 && *shape != Shape::Streak {
                        return Err(format!(
                            "pass {n}: segments only apply to shape = \"streak\""
                        ));
                    }
                    (target, inputs.as_slice())
                }
            };
            if let Some(target) = target.as_ref().filter(|t| !known(t)) {
                return Err(format!("pass {n}: no buffer named \"{target}\""));
            }
            if inputs.len() > MAX_INPUTS {
                return Err(format!("pass {n}: at most {MAX_INPUTS} inputs"));
            }
            if let Some(input) = inputs.iter().find(|i| !known(i)) {
                return Err(format!("pass {n}: no buffer named \"{input}\""));
            }
        }
        Ok(())
    }

    /// The particle pass called `name`: its place among the passes.
    pub fn particle_pass(&self, name: &str) -> Option<usize> {
        self.passes
            .iter()
            .position(|pass| matches!(pass, Pass::Particles { name: Some(own), .. } if own == name))
    }

    /// Shader files the folder must hold, for loading and change watching.
    pub fn shader_files(&self) -> Vec<&str> {
        let mut files = Vec::new();
        for pass in &self.passes {
            match pass {
                Pass::Fullscreen { shader, .. } => files.push(shader.as_str()),
                Pass::Particles { simulate, draw, .. } => {
                    files.push(simulate.as_str());
                    files.push(draw.as_str());
                }
            }
        }
        files.sort_unstable();
        files.dedup();
        files
    }
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
        name = "Test"

        [params.glow]
        from = "bass"
        release = 0.3

        [params.hue]
        value = 0.6

        [[buffer]]
        name = "trails"
        feedback = true

        [[pass]]
        kind = "fullscreen"
        shader = "sky.wgsl"
        target = "trails"
        inputs = ["trails"]

        [[pass]]
        kind = "particles"
        simulate = "swarm.wgsl"
        draw = "spark.wgsl"
        count = { low = 1000, high = 2000, ultra = 4000 }
    "#;

    #[test]
    fn the_example_parses() {
        let spec = Spec::parse(EXAMPLE).unwrap();
        assert_eq!(spec.passes.len(), 2);
        assert_eq!(spec.params["glow"].from, Some(Signal::Bass));
        assert_eq!(spec.params["hue"].value, 0.6);
        assert_eq!(spec.params["hue"].scale, 1.0);
        assert!(matches!(
            spec.passes[1],
            Pass::Particles {
                blend: Blend::Add,
                ..
            }
        ));
        assert_eq!(
            spec.shader_files(),
            vec!["sky.wgsl", "spark.wgsl", "swarm.wgsl"]
        );
    }

    #[test]
    fn mistakes_are_explained() {
        let unknown_buffer = EXAMPLE.replace("target = \"trails\"", "target = \"nope\"");
        assert!(Spec::parse(&unknown_buffer).unwrap_err().contains("nope"));
        let bad_name = EXAMPLE.replace("params.glow", "params.\"my glow\"");
        assert!(Spec::parse(&bad_name).unwrap_err().contains("my glow"));
        let typo = EXAMPLE.replace("release = 0.3", "relase = 0.3");
        assert!(Spec::parse(&typo).unwrap_err().contains("relase"));
        for elsewhere in [
            "../lapis/sky.wgsl",
            "C:/notes.txt",
            "/etc/hosts",
            "..",
            "sub\\\\a.wgsl",
        ] {
            let path = EXAMPLE.replace("\"swarm.wgsl\"", &format!("\"{elsewhere}\""));
            let error = Spec::parse(&path).unwrap_err();
            assert!(error.contains("no path"), "{elsewhere}: {error}");
        }
        let no_pass = "name = \"Empty\"\npass = []";
        assert!(Spec::parse(no_pass).is_err());
        let fast = format!("{EXAMPLE}\n[clocks.row]\nrate = 5000.0");
        assert!(Spec::parse(&fast).unwrap_err().contains("row"));
        let clocked = format!("{EXAMPLE}\n[clocks.row]\nrate = 30.0");
        assert_eq!(Spec::parse(&clocked).unwrap().clocks["row"].rate, 30.0);
        let wrap_alone = EXAMPLE.replace("value = 0.6", "value = 0.6\nwrap = 1.0");
        assert!(Spec::parse(&wrap_alone).unwrap_err().contains("integrate"));
        let wrapped = EXAMPLE.replace("value = 0.6", "value = 0.6\nintegrate = true\nwrap = 1.0");
        assert_eq!(Spec::parse(&wrapped).unwrap().params["hue"].wrap, Some(1.0));
        let sized = EXAMPLE.replace("feedback = true", "feedback = true\nsize = [64, 4]");
        assert_eq!(Spec::parse(&sized).unwrap().buffers[0].size, Some([64, 4]));
        let both = EXAMPLE.replace("feedback = true", "scale = 0.5\nsize = [64, 4]");
        assert!(Spec::parse(&both).unwrap_err().contains("not both"));
        let swarm = EXAMPLE
            .replace(
                "simulate = \"swarm.wgsl\"",
                "name = \"swarm\"\nsimulate = \"swarm.wgsl\"",
            )
            .replace(
                "inputs = [\"trails\"]",
                "inputs = [\"trails\"]\nparticles = \"swarm\"",
            );
        assert_eq!(Spec::parse(&swarm).unwrap().particle_pass("swarm"), Some(1));
        let no_swarm = EXAMPLE.replace("inputs = [\"trails\"]", "particles = \"swarm\"");
        assert!(Spec::parse(&no_swarm).unwrap_err().contains("swarm"));
        let followed = format!("{EXAMPLE}\n[camera.follow]\ndistance = \"glow\"");
        assert_eq!(
            Spec::parse(&followed)
                .unwrap()
                .camera
                .follow
                .distance
                .as_deref(),
            Some("glow")
        );
        let lost = format!("{EXAMPLE}\n[camera.follow]\norbit = \"nope\"");
        assert!(
            Spec::parse(&lost)
                .unwrap_err()
                .contains("camera.follow.orbit")
        );
        let reading = format!("{EXAMPLE}        inputs = [\"trails\"]");
        assert!(matches!(
            &Spec::parse(&reading).unwrap().passes[1],
            Pass::Particles { inputs, .. } if inputs == &["trails"]
        ));
        let reading_nothing = format!("{EXAMPLE}        inputs = [\"nope\"]");
        assert!(Spec::parse(&reading_nothing).unwrap_err().contains("nope"));
        let empty = EXAMPLE.replace("feedback = true", "size = [0, 4]");
        assert!(Spec::parse(&empty).unwrap_err().contains("size"));
    }
}

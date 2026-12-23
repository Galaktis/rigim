//! The render-world side of visualizations: pipelines built from the loaded passes, the
//! offscreen buffers (two images each when they keep last frame's content), particle storage,
//! and the drawing itself, between the main pass and bloom so glows bloom.
//!
//! Everything that depends on pass order (which image a pass reads, which pass clears a
//! buffer) is worked out once per load or resize, for both ping-pong parities: drawing a
//! frame only picks the right bind group.
//!
//! A version draws straight to the screen, or into its "stage": an image of the window's
//! size times the render scale, which a last pass stretches over the screen. Switching to
//! another visualization crossfades: for `FADE_SECONDS` both draw into their stages and that
//! pass blends them. Each version has its own frame and params uniforms, since cameras and
//! parameters differ.

use std::collections::HashMap;
use std::num::NonZero;
use std::sync::Arc;

use bevy::core_pipeline::{Core3dSystems, schedule::Core3d};
use bevy::prelude::*;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, storage_buffer_sized, texture_2d, texture_3d,
    uniform_buffer_sized,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::view::{ExtractedView, ViewTarget};
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::ShaderCacheError;

use super::spec::{Blend, MAX_BUFFERS, MAX_CLOCKS, MAX_PARAMS, Pass};
use super::{
    AudioData, ClockData, FrameData, GpuErrors, HISTORY_ROWS, HISTORY_WIDTH, Loaded, PassShaders,
    Tier, VizFrame, shader,
};

/// A render pass on `target`, cleared to a color first (an `Option<LinearRgba>`) or drawn
/// over. (A macro: wgpu's pass type isn't re-exported by Bevy.)
macro_rules! begin {
    ($ctx:expr, $target:expr, $clear:expr) => {
        $ctx.command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some("rigim pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: $target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: match $clear {
                            Some(color) => LoadOp::Clear(LinearRgba::into(color)),
                            None => LoadOp::Load,
                        },
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
    };
}

/// Everything draws in HDR, like the camera's own target, so bloom sees real intensities.
const FORMAT: TextureFormat = TextureFormat::Rgba16Float;
/// Bytes per particle (four `vec4<f32>`, see `Particle` in `shader.rs`).
const PARTICLE_BYTES: u64 = 64;
/// Matches `@workgroup_size` of `rigim_simulate`.
const WORKGROUP: u32 = 64;
/// Bytes of a pass's own uniform (`RigimTarget` in the prelude: its target's size in pixels,
/// and one pixel in `uv` units).
const TARGET_BYTES: usize = 16;
/// What boxes are sorted by: one depth image per target that has boxes drawn into it.
const DEPTH_FORMAT: TextureFormat = TextureFormat::Depth32Float;
/// The flash guard's state: seconds and small luminances, kept exactly.
const GUARD_FORMAT: TextureFormat = TextureFormat::Rgba32Float;
/// The cells the flash guard splits the picture in (`CELL_COLUMNS`, `CELL_ROWS` in
/// `crossfade.wgsl`).
const GUARD_CELLS: UVec2 = UVec2::new(16, 9);
/// How long switching visualizations takes.
const FADE_SECONDS: f32 = 1.5;
/// The noise volume's side, in cells (`soft_noise` in the prelude): the noise repeats every
/// so many units, and the volume is this cubed times four bytes.
const NOISE_SIDE: u32 = 64;

pub struct VizRenderPlugin {
    pub errors: GpuErrors,
    /// `crossfade.wgsl`.
    pub crossfade: Handle<Shader>,
}

#[derive(Resource)]
struct CrossfadeShader(Handle<Shader>);

impl Plugin for VizRenderPlugin {
    fn build(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .insert_resource(self.errors.clone())
            .insert_resource(CrossfadeShader(self.crossfade.clone()))
            .init_resource::<Built>()
            .add_systems(RenderStartup, init_shared)
            .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
            .add_systems(Core3d, draw.in_set(Core3dSystems::EarlyPostProcess));
    }
}

/// What every version shares: group 0's layout (frame, audio, params, sampler, clocks), the
/// audio buffer and the sampler; and the crossfade pipeline.
#[derive(Resource)]
struct Shared {
    layout: BindGroupLayoutDescriptor,
    audio: Buffer,
    sampler: Sampler,
    /// The spectrum and the voices over the last seconds: a row per tick, written as a ring
    /// (`band_ago` in the prelude reads it).
    history: Texture,
    history_view: TextureView,
    /// Random values on a lattice, four to a cell (`soft_noise` and `soft_flow` read them
    /// with the wrapping sampler: one filtered fetch instead of eight hashes).
    noise_view: TextureView,
    wrapping: Sampler,
    fade_layout: BindGroupLayoutDescriptor,
    fade_pipeline: CachedRenderPipelineId,
    /// The blend amount (in `x` of a `vec4`), the frame's seconds (`y`), the flash guard on (`z`).
    fade_amount: Buffer,
    /// The flash guard (`crossfade.wgsl`): `cells` draws each part of the picture's recent
    /// luminance, `meter` the exposure (one pixel), each reading last frame's (two images
    /// each, swapped every frame).
    cells_pipeline: CachedRenderPipelineId,
    meter_pipeline: CachedRenderPipelineId,
    guard_cells: [TextureView; 2],
    guard_states: [TextureView; 2],
}

/// The noise volume's bytes: four random values per cell, the same on every run (a
/// recording must give the same frames each time).
fn noise_volume() -> Vec<u8> {
    let mut state = 0x9E37_79B9_u32;
    let cells = (NOISE_SIDE * NOISE_SIDE * NOISE_SIDE) as usize;
    (0..cells * 4)
        .map(|_| {
            // PCG's step and output (as the prelude's `hash_u`).
            state = state.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
            let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
            ((word >> 22) ^ word).to_le_bytes()[3]
        })
        .collect()
}

fn init_shared(
    mut commands: Commands,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    crossfade: Res<CrossfadeShader>,
) {
    let all = ShaderStages::VERTEX | ShaderStages::FRAGMENT | ShaderStages::COMPUTE;
    let size = |bytes: usize| NonZero::new(bytes as u64);
    let layout = BindGroupLayoutDescriptor::new(
        "rigim_shared",
        &BindGroupLayoutEntries::sequential(
            all,
            (
                uniform_buffer_sized(false, size(size_of::<FrameData>())),
                storage_buffer_read_only_sized(false, size(size_of::<AudioData>())),
                uniform_buffer_sized(false, size(MAX_PARAMS * 4)),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer_sized(false, size(MAX_CLOCKS * size_of::<ClockData>())),
                uniform_buffer_sized(false, size(TARGET_BYTES)),
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_3d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
            ),
        ),
    );
    let noise = device.create_texture_with_data(
        &queue,
        &TextureDescriptor {
            label: Some("rigim_noise"),
            size: Extent3d {
                width: NOISE_SIDE,
                height: NOISE_SIDE,
                depth_or_array_layers: NOISE_SIDE,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D3,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        },
        TextureDataOrder::default(),
        &noise_volume(),
    );
    let history = device.create_texture(&TextureDescriptor {
        label: Some("rigim_history"),
        size: Extent3d {
            width: HISTORY_WIDTH as u32,
            height: HISTORY_ROWS,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::R32Float,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let history_view = history.create_view(&TextureViewDescriptor::default());
    let buffer = |label: &str, bytes: usize, usage: BufferUsages| {
        device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size: bytes as u64,
            usage: usage | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let fade_layout = BindGroupLayoutDescriptor::new(
        "rigim_crossfade",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer_sized(false, size(16)),
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
        ),
    );
    let last_pass = |label: &'static str, entry: &'static str, target: ColorTargetState| {
        pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some(label.into()),
            layout: vec![fade_layout.clone()],
            vertex: VertexState {
                shader: crossfade.0.clone(),
                entry_point: Some("vertex".into()),
                ..default()
            },
            fragment: Some(FragmentState {
                shader: crossfade.0.clone(),
                entry_point: Some(entry.into()),
                targets: vec![Some(target)],
                ..default()
            }),
            ..default()
        })
    };
    let fade_pipeline = last_pass("rigim crossfade", "fragment", color_target(Blend::Replace));
    let guard_target = || ColorTargetState {
        format: GUARD_FORMAT,
        blend: None,
        write_mask: ColorWrites::ALL,
    };
    let cells_pipeline = last_pass("rigim flash guard cells", "cells", guard_target());
    let meter_pipeline = last_pass("rigim flash guard", "meter", guard_target());
    let guard_image = |size: UVec2| {
        device
            .create_texture(&TextureDescriptor {
                label: Some("rigim_guard"),
                size: Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: GUARD_FORMAT,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&TextureViewDescriptor::default())
    };
    let guard_cells = [guard_image(GUARD_CELLS), guard_image(GUARD_CELLS)];
    let guard_states = [guard_image(UVec2::ONE), guard_image(UVec2::ONE)];
    commands.insert_resource(Shared {
        layout,
        audio: buffer("rigim_audio", size_of::<AudioData>(), BufferUsages::STORAGE),
        history,
        history_view,
        noise_view: noise.create_view(&TextureViewDescriptor::default()),
        wrapping: device.create_sampler(&SamplerDescriptor {
            label: Some("rigim_wrapping"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            address_mode_w: AddressMode::Repeat,
            ..default()
        }),
        fade_layout,
        fade_pipeline,
        fade_amount: buffer("rigim_fade", 16, BufferUsages::UNIFORM),
        cells_pipeline,
        meter_pipeline,
        guard_cells,
        guard_states,
        sampler: device.create_sampler(&SamplerDescriptor {
            label: Some("rigim_linear"),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            ..default()
        }),
    });
}

/// An offscreen buffer: one image, or two (ping-pong) when it keeps last frame's content.
struct Image2 {
    feedback: bool,
    views: Vec<TextureView>,
}

impl Image2 {
    /// The image written on parity `p`.
    fn write(&self, p: usize) -> &TextureView {
        &self.views[if self.feedback { p } else { 0 }]
    }

    /// Last frame's image on parity `p` (the same image without feedback).
    fn previous(&self, p: usize) -> &TextureView {
        &self.views[if self.feedback { 1 - p } else { 0 }]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Screen,
    Buffer(usize),
}

/// The buffers a pass reads, and for a fullscreen pass the particles of another.
struct Inputs {
    /// None when it reads nothing.
    layout: Option<BindGroupLayoutDescriptor>,
    buffers: Vec<usize>,
    /// The particle pass whose particles it reads (bound after the buffers).
    particles: Option<usize>,
    /// One bind group per parity (none without inputs).
    bind_groups: [Option<BindGroup>; 2],
}

impl Inputs {
    /// The buffers named in a pass, bound in that order for `stages`, then the particles
    /// of the particle pass called `particles` (a fullscreen pass's).
    fn new(
        names: &[String],
        particles: Option<&String>,
        spec: &super::spec::Spec,
        stages: ShaderStages,
    ) -> Self {
        let buffers: Vec<usize> = names
            .iter()
            .filter_map(|i| spec.buffers.iter().position(|b| &b.name == i))
            .collect();
        let particles = particles.and_then(|name| spec.particle_pass(name));
        let layout = (!buffers.is_empty() || particles.is_some()).then(|| {
            let mut entries: Vec<BindGroupLayoutEntry> = (0..buffers.len())
                .map(|i| {
                    texture_2d(TextureSampleType::Float { filterable: true })
                        .build(i as u32, stages)
                })
                .collect();
            if particles.is_some() {
                entries.push(
                    storage_buffer_read_only_sized(false, NonZero::new(PARTICLE_BYTES))
                        .build(buffers.len() as u32, stages),
                );
            }
            BindGroupLayoutDescriptor::new("rigim_inputs", &entries)
        });
        Self {
            layout,
            buffers,
            particles,
            bind_groups: [None, None],
        }
    }

    /// Whether the pass can be drawn on parity `p`: it reads nothing, or its group is made.
    fn ready(&self, p: usize) -> bool {
        self.layout.is_none() || self.bind_groups[p].is_some()
    }
}

enum GpuPass {
    Fullscreen {
        pipeline: CachedRenderPipelineId,
        inputs: Inputs,
        target: Target,
        /// The first pass writing its buffer this frame clears it.
        clears: bool,
        own: Own,
    },
    Particles {
        simulate: CachedComputePipelineId,
        draw: CachedRenderPipelineId,
        /// The particles: held so they live as long as the pass (its bind groups use them),
        /// and read by the fullscreen passes that name this one.
        storage: Buffer,
        count: u32,
        /// Quads drawn: one per particle, or `segments` per particle for streaks.
        instances: u32,
        /// Vertices of each: a quad's strip, or a box's six faces.
        vertices: u32,
        /// Whether it is drawn against its target's depth image, and whether it is the
        /// first this frame (then it empties it).
        depth: Option<Depth>,
        target: Target,
        clears: bool,
        simulate_group: BindGroup,
        draw_group: BindGroup,
        /// The buffers both of its shaders read (group 2).
        inputs: Inputs,
        own: Own,
    },
}

#[derive(Clone, Copy)]
struct Depth {
    clears: bool,
}

/// What a pass has to itself: the size of its target as a uniform, and group 0 with it (the
/// rest of the group is its version's and the shared buffers).
struct Own {
    target_size: Buffer,
    group0: BindGroup,
}

impl GpuPass {
    fn target(&self) -> Target {
        match self {
            GpuPass::Fullscreen { target, .. } | GpuPass::Particles { target, .. } => *target,
        }
    }

    fn own(&self) -> &Own {
        match self {
            GpuPass::Fullscreen { own, .. } | GpuPass::Particles { own, .. } => own,
        }
    }

    fn inputs_mut(&mut self) -> &mut Inputs {
        match self {
            GpuPass::Fullscreen { inputs, .. } | GpuPass::Particles { inputs, .. } => inputs,
        }
    }
}

/// A pass's pipelines, as queued in Bevy's cache.
#[derive(Clone, Copy)]
enum Pipelines {
    Fullscreen(CachedRenderPipelineId),
    Particles {
        simulate: CachedComputePipelineId,
        draw: CachedRenderPipelineId,
    },
}

/// One loaded visualization on the GPU.
struct Version {
    loaded: Arc<Loaded>,
    tier: Tier,
    /// The size it draws at: the window's times the render scale.
    size: UVec2,
    passes: Vec<GpuPass>,
    images: Vec<Image2>,
    /// The depth image of each target that has one: the screen's (or the stage's) first,
    /// then the buffers'.
    depths: Vec<Option<TextureView>>,
    /// What its screen passes draw into when it is not the screen itself (a render scale
    /// under 1, a crossfade).
    stage: Option<TextureView>,
    /// Its own uniforms (group 0 shares the audio buffer and sampler, and each pass adds
    /// its target's size: see `Own`).
    frame: Buffer,
    params: Buffer,
    clocks: Buffer,
}

impl Version {
    fn key(&self) -> (u64, Tier) {
        (self.loaded.version, self.tier)
    }
}

/// What is drawn, and what is getting ready: a new version replaces the drawn one only once
/// all its pipelines compiled, so a broken edit leaves the last working version on screen
/// (and a good one swaps in without a black frame).
#[derive(Resource, Default)]
struct Built {
    active: Option<Version>,
    pending: Option<Version>,
    /// The visualization being faded out, and how far the fade is (0 to 1).
    outgoing: Option<Version>,
    fade: f32,
    /// The last pass's bind group while stages are drawn into: the stage shown (twice), or
    /// the two a crossfade blends.
    compose: Option<Compose>,
    /// A version whose shaders failed: not rebuilt until the files change again.
    failed: Option<(u64, Tier)>,
    /// The pipelines of every version built so far, by `Loaded::version`, pass by pass. Bevy's
    /// cache never frees a pipeline, so a version that comes back (a switch, another tier)
    /// takes its own again instead of queueing copies: nothing compiles and nothing grows.
    /// Images and particle buffers are not kept: they go with the `Version` and are made anew.
    pipelines: HashMap<u64, Vec<Pipelines>>,
    /// Flips every frame: which image of each feedback buffer is written.
    parity: usize,
}

struct Compose {
    /// The stages it reads (outgoing, incoming): made again when one of them changes.
    stages: (TextureViewId, TextureViewId),
    /// With the flash guard's images, which the last passes read too: `[state][cells]`, for
    /// each of the two images of its state and of its cells.
    bind_groups: [[BindGroup; 2]; 2],
}

enum Readiness {
    Ready,
    Waiting,
    Failed(String),
}

#[allow(clippy::too_many_arguments)]
fn prepare(
    viz: Option<Res<VizFrame>>,
    shared: Option<Res<Shared>>,
    mut built: ResMut<Built>,
    // The scene's camera only: a recording has a second one (the window's preview), and
    // buffers sized from that one would follow the window instead of the video.
    views: Query<&ExtractedView, With<Camera3d>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    errors: Res<GpuErrors>,
    // History rows written so far (as `VizFrame::history_total` counts them).
    mut history_written: Local<Option<u32>>,
) {
    let (Some(viz), Some(shared)) = (viz, shared) else {
        return;
    };
    queue.write_buffer(&shared.audio, 0, bytemuck::bytes_of(&viz.audio));
    // The history's new rows: one on most frames, none on a fast screen's, several after a
    // slow frame (all of them what sounds now, so the ring never keeps a stale row).
    let written = history_written.unwrap_or(viz.history_total.wrapping_sub(1));
    let due = viz.history_total.wrapping_sub(written).min(HISTORY_ROWS);
    for back in 0..due {
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &shared.history,
                mip_level: 0,
                origin: Origin3d {
                    x: 0,
                    y: viz.history_total.wrapping_sub(back) % HISTORY_ROWS,
                    z: 0,
                },
                aspect: TextureAspect::All,
            },
            bytemuck::cast_slice(&viz.history_row),
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(HISTORY_WIDTH as u32 * 4),
                rows_per_image: Some(1),
            },
            Extent3d {
                width: HISTORY_WIDTH as u32,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }
    *history_written = Some(viz.history_total);
    let view_size = views
        .iter()
        .map(|v| v.viewport.zw())
        .next()
        .unwrap_or(UVec2::ONE)
        .max(UVec2::ONE);
    // What versions draw at (the main world gives the shaders the same `frame.resolution`).
    let size = super::scaled(view_size, viz.scale);
    let Some(current) = &viz.current else {
        built.active = None;
        built.pending = None;
        built.outgoing = None;
        return;
    };
    let wanted = (current.loaded.version, viz.tier);
    let known = built.active.as_ref().map(Version::key) == Some(wanted)
        || built.pending.as_ref().map(Version::key) == Some(wanted)
        || built.failed == Some(wanted);
    let built = &mut *built;
    let gpu = Gpu {
        device: &device,
        queue: &queue,
        pipeline_cache: &pipeline_cache,
    };
    if !known {
        built.pending = Some(build(
            current.loaded.clone(),
            viz.tier,
            size,
            &shared,
            gpu,
            &mut built.pipelines,
        ));
    }
    let readiness = built
        .pending
        .as_ref()
        .map(|p| readiness(p, &pipeline_cache));
    match readiness {
        Some(Readiness::Ready) => {
            let incoming = built.pending.take();
            let switching = match (&built.active, &incoming) {
                (Some(old), Some(new)) => old.loaded.dir != new.loaded.dir,
                _ => false,
            };
            let old = std::mem::replace(&mut built.active, incoming);
            errors.1.store(true, std::sync::atomic::Ordering::Relaxed);
            if switching {
                built.outgoing = old;
                built.fade = 0.0;
            }
            built.failed = None;
        }
        Some(Readiness::Failed(message)) => {
            warn!("{message}");
            if let Ok(mut slot) = errors.0.lock() {
                *slot = Some(message);
            }
            built.failed = Some(wanted);
            built.pending = None;
        }
        Some(Readiness::Waiting) | None => {}
    }
    // The fade runs on its own clock; it ends early if the old one's uniforms stop coming.
    if let Some(outgoing) = &built.outgoing {
        built.fade += current.frame.delta / FADE_SECONDS;
        if built.fade >= 1.0 || viz.slot(outgoing.loaded.version).is_none() {
            built.outgoing = None;
        }
    }
    for version in built
        .active
        .iter_mut()
        .chain(built.pending.iter_mut())
        .chain(built.outgoing.iter_mut())
    {
        if version.size != size {
            resize(version, size, gpu);
            version.stage = None;
        }
        // Its own uniforms; or, for the version still on screen while an edit of its folder
        // fails to compile, the edit's (same folder, nearly always the same params): else its
        // time, camera and params would stand still under the error message.
        let slot = viz
            .slot(version.loaded.version)
            .or_else(|| Some(current).filter(|slot| slot.loaded.dir == version.loaded.dir));
        if let Some(slot) = slot {
            queue.write_buffer(&version.frame, 0, bytemuck::bytes_of(&slot.frame));
            queue.write_buffer(&version.params, 0, bytemuck::cast_slice(&slot.params));
            queue.write_buffer(&version.clocks, 0, bytemuck::cast_slice(&slot.clocks));
        }
    }
    // Stages: only while something is drawn that is not the screen as it is (the flash guard
    // measures the picture and dims it: a stage too).
    let staged = viz.scale < 1.0 || built.outgoing.is_some() || viz.guard;
    for version in built.active.iter_mut().chain(built.outgoing.iter_mut()) {
        if !staged {
            version.stage = None;
        } else if version.stage.is_none() {
            version.stage = Some(hdr_view("rigim_stage", size, &device));
        }
    }
    let incoming = built.active.as_ref().and_then(|v| v.stage.as_ref());
    let outgoing = built.outgoing.as_ref().and_then(|v| v.stage.as_ref());
    built.compose = match incoming {
        Some(incoming) => {
            // Alone, the stage is "blended" with itself.
            let outgoing = outgoing.unwrap_or(incoming);
            let stages = (outgoing.id(), incoming.id());
            let kept = built.compose.take().filter(|c| c.stages == stages);
            Some(kept.unwrap_or_else(|| Compose {
                stages,
                bind_groups: std::array::from_fn(|state| {
                    std::array::from_fn(|cells| {
                        device.create_bind_group(
                            "rigim_compose",
                            &pipeline_cache.get_bind_group_layout(&shared.fade_layout),
                            &BindGroupEntries::sequential((
                                outgoing,
                                incoming,
                                &shared.sampler,
                                shared.fade_amount.as_entire_binding(),
                                &shared.guard_states[state],
                                &shared.guard_cells[cells],
                            )),
                        )
                    })
                }),
            }))
        }
        None => None,
    };
    if built.compose.is_some() {
        let amount = if built.outgoing.is_some() {
            built.fade
        } else {
            1.0
        };
        queue.write_buffer(
            &shared.fade_amount,
            0,
            bytemuck::cast_slice(&[amount, current.frame.delta, viz.guard as u8 as f32, 0.0]),
        );
    }
    built.parity = 1 - built.parity;
}

fn hdr_view(label: &'static str, size: UVec2, device: &RenderDevice) -> TextureView {
    device
        .create_texture(&TextureDescriptor {
            label: Some(label),
            size: Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&TextureViewDescriptor::default())
}

/// What building and resizing need of the GPU.
#[derive(Clone, Copy)]
struct Gpu<'a> {
    device: &'a RenderDevice,
    queue: &'a RenderQueue,
    pipeline_cache: &'a PipelineCache,
}

/// Allocates everything for a visualization about to be drawn, and queues its pipelines if
/// this version was never built (else takes them from `pipelines`).
fn build(
    loaded: Arc<Loaded>,
    tier: Tier,
    size: UVec2,
    shared: &Shared,
    gpu: Gpu,
    pipelines: &mut HashMap<u64, Vec<Pipelines>>,
) -> Version {
    let Gpu {
        device,
        pipeline_cache,
        ..
    } = gpu;
    let spec = &loaded.spec;
    let uniform = |label: &str, bytes: usize| {
        device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size: bytes as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let frame = uniform("rigim_frame", size_of::<FrameData>());
    let params = uniform("rigim_params", MAX_PARAMS * 4);
    let clocks = uniform("rigim_clocks", MAX_CLOCKS * size_of::<ClockData>());
    let own = || {
        let target_size = uniform("rigim_target", TARGET_BYTES);
        let group0 = device.create_bind_group(
            "rigim_shared",
            &pipeline_cache.get_bind_group_layout(&shared.layout),
            &BindGroupEntries::sequential((
                frame.as_entire_binding(),
                shared.audio.as_entire_binding(),
                params.as_entire_binding(),
                &shared.sampler,
                clocks.as_entire_binding(),
                target_size.as_entire_binding(),
                &shared.history_view,
                &shared.noise_view,
                &shared.wrapping,
            )),
        );
        Own {
            target_size,
            group0,
        }
    };
    let known = pipelines.get(&loaded.version);
    let mut queued = Vec::with_capacity(spec.passes.len());
    let index = |name: &Option<String>| match name {
        Some(name) => spec
            .buffers
            .iter()
            .position(|b| &b.name == name)
            .map_or(Target::Screen, Target::Buffer),
        None => Target::Screen,
    };
    let mut written = [false; MAX_BUFFERS];
    // Per target (the screen, then the buffers): whether a pass already drew against its
    // depth image this frame.
    let mut depth_used = [false; MAX_BUFFERS + 1];
    let mut passes = Vec::with_capacity(spec.passes.len());
    for (n, (pass, shaders)) in spec.passes.iter().zip(&loaded.passes).enumerate() {
        match (pass, shaders) {
            (
                Pass::Fullscreen {
                    target,
                    inputs,
                    particles,
                    blend,
                    ..
                },
                PassShaders::Fullscreen(compiled),
            ) => {
                let target = index(target);
                let inputs = Inputs::new(inputs, particles.as_ref(), spec, ShaderStages::FRAGMENT);
                let mut layouts = vec![shared.layout.clone()];
                layouts.extend(inputs.layout.clone());
                let pipeline = match known.and_then(|k| k.get(n)) {
                    Some(Pipelines::Fullscreen(pipeline)) => *pipeline,
                    _ => pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
                        label: Some(format!("rigim pass {}", n + 1).into()),
                        layout: layouts,
                        vertex: VertexState {
                            shader: compiled.shader.clone(),
                            entry_point: Some("rigim_vertex".into()),
                            ..default()
                        },
                        fragment: Some(FragmentState {
                            shader: compiled.shader.clone(),
                            entry_point: Some("rigim_fragment".into()),
                            targets: vec![Some(color_target(*blend))],
                            ..default()
                        }),
                        ..default()
                    }),
                };
                queued.push(Pipelines::Fullscreen(pipeline));
                passes.push(GpuPass::Fullscreen {
                    pipeline,
                    inputs,
                    target,
                    clears: clears(target, &mut written),
                    own: own(),
                });
            }
            (
                Pass::Particles {
                    count,
                    target,
                    inputs,
                    blend,
                    shape,
                    segments,
                    depth,
                    ..
                },
                PassShaders::Particles { simulate, draw },
            ) => {
                let target = index(target);
                let solid = *shape == super::spec::Shape::Box;
                let depth = (solid || *depth).then(|| Depth {
                    clears: !std::mem::replace(&mut depth_used[depth_slot(target)], true),
                });
                let inputs = Inputs::new(
                    inputs,
                    None,
                    spec,
                    ShaderStages::COMPUTE | ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                );
                let with_inputs = |particles: &BindGroupLayoutDescriptor| {
                    let mut layouts = vec![shared.layout.clone(), particles.clone()];
                    layouts.extend(inputs.layout.clone());
                    layouts
                };
                let count = match tier {
                    Tier::Low => count.low,
                    Tier::High => count.high,
                    Tier::Ultra => count.ultra,
                }
                .max(1);
                let bytes = NonZero::new(PARTICLE_BYTES);
                let simulate_layout = BindGroupLayoutDescriptor::new(
                    "rigim_particles_rw",
                    &[storage_buffer_sized(false, bytes).build(0, ShaderStages::COMPUTE)],
                );
                let draw_layout = BindGroupLayoutDescriptor::new(
                    "rigim_particles",
                    &[storage_buffer_read_only_sized(false, bytes).build(0, ShaderStages::VERTEX)],
                );
                let (simulate_pipeline, draw_pipeline) = match known.and_then(|k| k.get(n)) {
                    Some(Pipelines::Particles { simulate, draw }) => (*simulate, *draw),
                    _ => (
                        pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
                            label: Some(format!("rigim pass {} simulate", n + 1).into()),
                            layout: with_inputs(&simulate_layout),
                            shader: simulate.shader.clone(),
                            entry_point: Some("rigim_simulate".into()),
                            ..default()
                        }),
                        pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
                            label: Some(format!("rigim pass {} draw", n + 1).into()),
                            layout: with_inputs(&draw_layout),
                            vertex: VertexState {
                                shader: draw.shader.clone(),
                                entry_point: Some("rigim_vertex".into()),
                                ..default()
                            },
                            fragment: Some(FragmentState {
                                shader: draw.shader.clone(),
                                entry_point: Some("rigim_fragment".into()),
                                targets: vec![Some(color_target(*blend))],
                                ..default()
                            }),
                            primitive: PrimitiveState {
                                topology: if solid {
                                    PrimitiveTopology::TriangleList
                                } else {
                                    PrimitiveTopology::TriangleStrip
                                },
                                ..default()
                            },
                            // Boxes write their depth; sprites and streaks only stay behind
                            // the boxes (they are blended: they would cut holes in each other).
                            depth_stencil: depth.map(|_| DepthStencilState {
                                format: DEPTH_FORMAT,
                                depth_write_enabled: Some(solid),
                                depth_compare: Some(CompareFunction::Less),
                                stencil: default(),
                                bias: default(),
                            }),
                            ..default()
                        }),
                    ),
                };
                queued.push(Pipelines::Particles {
                    simulate: simulate_pipeline,
                    draw: draw_pipeline,
                });
                let storage = device.create_buffer(&BufferDescriptor {
                    label: Some("rigim_particles"),
                    size: count as u64 * PARTICLE_BYTES,
                    usage: BufferUsages::STORAGE,
                    mapped_at_creation: false,
                });
                let group = |layout: &BindGroupLayoutDescriptor| {
                    device.create_bind_group(
                        "rigim_particles",
                        &pipeline_cache.get_bind_group_layout(layout),
                        &BindGroupEntries::single(storage.as_entire_binding()),
                    )
                };
                let (simulate_group, draw_group) = (group(&simulate_layout), group(&draw_layout));
                passes.push(GpuPass::Particles {
                    simulate: simulate_pipeline,
                    draw: draw_pipeline,
                    storage,
                    count,
                    instances: count
                        * match shape {
                            super::spec::Shape::Sprite | super::spec::Shape::Box => 1,
                            super::spec::Shape::Streak => *segments,
                        },
                    vertices: if solid { 36 } else { 4 },
                    depth,
                    target,
                    clears: clears(target, &mut written),
                    simulate_group,
                    draw_group,
                    inputs,
                    own: own(),
                });
            }
            _ => unreachable!("passes and their shaders are built together"),
        }
    }
    pipelines.insert(loaded.version, queued);
    let mut version = Version {
        loaded,
        tier,
        size: UVec2::ZERO,
        passes,
        images: Vec::new(),
        depths: Vec::new(),
        stage: None,
        frame,
        params,
        clocks,
    };
    resize(&mut version, size, gpu);
    version
}

/// Where a target's depth image is in `Version::depths`.
fn depth_slot(target: Target) -> usize {
    match target {
        Target::Screen => 0,
        Target::Buffer(b) => b + 1,
    }
}

/// Whether a pass writing `target` is the first to write it this frame (then it clears it).
fn clears(target: Target, written: &mut [bool; MAX_BUFFERS]) -> bool {
    match target {
        Target::Screen => false,
        Target::Buffer(b) => !std::mem::replace(&mut written[b], true),
    }
}

fn color_target(blend: Blend) -> ColorTargetState {
    let blend = match blend {
        Blend::Replace => None,
        Blend::Add => Some(BlendState {
            color: BlendComponent {
                src_factor: BlendFactor::One,
                dst_factor: BlendFactor::One,
                operation: BlendOperation::Add,
            },
            alpha: BlendComponent {
                src_factor: BlendFactor::One,
                dst_factor: BlendFactor::One,
                operation: BlendOperation::Add,
            },
        }),
        Blend::Alpha => Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
    };
    ColorTargetState {
        format: FORMAT,
        blend,
        write_mask: ColorWrites::ALL,
    }
}

/// (Re)creates the offscreen images for a drawing size, and the bind groups reading them.
fn resize(built: &mut Version, size: UVec2, gpu: Gpu) {
    let Gpu {
        device,
        queue,
        pipeline_cache,
    } = gpu;
    let loaded = built.loaded.clone();
    built.size = size;
    let scale = built.tier.buffer_scale();
    let image_size = |b: &super::spec::Buffer| match b.size {
        Some(fixed) => UVec2::from_array(fixed),
        None => (size.as_vec2() * b.scale * scale)
            .as_uvec2()
            .max(UVec2::ONE),
    };
    // Each pass is told the size of what it draws into.
    for pass in &built.passes {
        let pixels = match pass.target() {
            Target::Screen => size,
            Target::Buffer(b) => loaded.spec.buffers.get(b).map_or(size, image_size),
        }
        .as_vec2();
        let data = [pixels.x, pixels.y, 1.0 / pixels.x, 1.0 / pixels.y];
        queue.write_buffer(&pass.own().target_size, 0, bytemuck::cast_slice(&data));
    }
    built.images = loaded
        .spec
        .buffers
        .iter()
        .map(|b| {
            let image_size = image_size(b);
            let count = if b.feedback { 2 } else { 1 };
            let views = (0..count)
                .map(|_| {
                    device
                        .create_texture(&TextureDescriptor {
                            label: Some("rigim_buffer"),
                            size: Extent3d {
                                width: image_size.x,
                                height: image_size.y,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: TextureDimension::D2,
                            format: FORMAT,
                            usage: TextureUsages::RENDER_ATTACHMENT
                                | TextureUsages::TEXTURE_BINDING,
                            view_formats: &[],
                        })
                        .create_view(&TextureViewDescriptor::default())
                })
                .collect();
            Image2 {
                feedback: b.feedback,
                views,
            }
        })
        .collect();
    // A depth image for each target that a pass draws against.
    let mut depths: Vec<Option<TextureView>> = vec![None; loaded.spec.buffers.len() + 1];
    for pass in &built.passes {
        let GpuPass::Particles {
            depth: Some(_),
            target,
            ..
        } = pass
        else {
            continue;
        };
        let pixels = match target {
            Target::Screen => size,
            Target::Buffer(b) => loaded.spec.buffers.get(*b).map_or(size, image_size),
        };
        if let Some(slot @ None) = depths.get_mut(depth_slot(*target)) {
            *slot = Some(
                device
                    .create_texture(&TextureDescriptor {
                        label: Some("rigim_depth"),
                        size: Extent3d {
                            width: pixels.x,
                            height: pixels.y,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: TextureDimension::D2,
                        format: DEPTH_FORMAT,
                        usage: TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[],
                    })
                    .create_view(&TextureViewDescriptor::default()),
            );
        }
    }
    built.depths = depths;
    // Which image each input reads, per parity: what an earlier pass wrote this frame, else
    // last frame's (always last frame's for the pass's own target).
    let mut written = [false; MAX_BUFFERS];
    let images = &built.images;
    // Each particle pass's particles, for the fullscreen passes that read them.
    let storages: Vec<Option<Buffer>> = built
        .passes
        .iter()
        .map(|pass| match pass {
            GpuPass::Particles { storage, .. } => Some(storage.clone()),
            GpuPass::Fullscreen { .. } => None,
        })
        .collect();
    for pass in &mut built.passes {
        let target = pass.target();
        let Inputs {
            layout,
            buffers,
            particles,
            bind_groups,
        } = pass.inputs_mut();
        let particles = particles.and_then(|pass| storages.get(pass)?.as_ref());
        if let Some(layout) = layout {
            let layout = pipeline_cache.get_bind_group_layout(layout);
            for (p, group) in bind_groups.iter_mut().enumerate() {
                let views: Vec<&TextureView> = buffers
                    .iter()
                    .map(|&b| {
                        if written[b] && target != Target::Buffer(b) {
                            images[b].write(p)
                        } else {
                            images[b].previous(p)
                        }
                    })
                    .collect();
                let mut entries: Vec<BindGroupEntry> = views
                    .iter()
                    .enumerate()
                    .map(|(i, view)| BindGroupEntry {
                        binding: i as u32,
                        resource: BindingResource::TextureView(view),
                    })
                    .collect();
                if let Some(storage) = particles {
                    entries.push(BindGroupEntry {
                        binding: views.len() as u32,
                        resource: storage.as_entire_binding(),
                    });
                }
                *group = Some(device.create_bind_group("rigim_inputs", &layout, &entries));
            }
        }
        if let Target::Buffer(b) = target {
            written[b] = true;
        }
    }
}

/// Whether all of a version's pipelines compiled; if not, the first error, with the
/// creator's line numbers.
fn readiness(built: &Version, pipeline_cache: &PipelineCache) -> Readiness {
    let loaded = &built.loaded;
    let mut pending = false;
    let mut found = None;
    for (pass, shaders) in built.passes.iter().zip(&loaded.passes) {
        let states: Vec<(&CachedPipelineState, &super::Compiled)> = match (pass, shaders) {
            (GpuPass::Fullscreen { pipeline, .. }, PassShaders::Fullscreen(c)) => {
                vec![(pipeline_cache.get_render_pipeline_state(*pipeline), c)]
            }
            (
                GpuPass::Particles { simulate, draw, .. },
                PassShaders::Particles {
                    simulate: s,
                    draw: d,
                },
            ) => vec![
                (pipeline_cache.get_compute_pipeline_state(*simulate), s),
                (pipeline_cache.get_render_pipeline_state(*draw), d),
            ],
            _ => continue,
        };
        for (state, compiled) in states {
            match state {
                CachedPipelineState::Ok(_) => {}
                CachedPipelineState::Err(ShaderCacheError::ShaderNotLoaded(_)) => pending = true,
                CachedPipelineState::Err(e) => {
                    found.get_or_insert_with(|| {
                        trim(&shader::clean_error(
                            &e.to_string(),
                            compiled.lines,
                            &compiled.file,
                        ))
                    });
                }
                _ => pending = true,
            }
        }
    }
    match (found, pending) {
        (Some(message), _) => Readiness::Failed(message),
        (None, true) => Readiness::Waiting,
        (None, false) => Readiness::Ready,
    }
}

/// Compiler messages can be long: the first lines say what and where.
fn trim(message: &str) -> String {
    message.lines().take(12).collect::<Vec<_>>().join("\n")
}

fn draw(
    view: ViewQuery<&ViewTarget>,
    built: Res<Built>,
    viz: Option<Res<VizFrame>>,
    shared: Option<Res<Shared>>,
    background: Option<Res<ClearColor>>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let screen = view.into_inner().main_texture_view();
    if let Some(color) = viz.and_then(|v| v.hold) {
        let _hold = ctx
            .command_encoder()
            .begin_render_pass(&RenderPassDescriptor {
                label: Some("rigim hold"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: screen,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(color.into()),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        return;
    }
    let Some(active) = &built.active else {
        return;
    };
    let p = built.parity;
    let composing = match (&built.compose, &active.stage, &shared) {
        (Some(compose), Some(stage), Some(shared)) => pipeline_cache
            .get_render_pipeline(shared.fade_pipeline)
            .zip(pipeline_cache.get_render_pipeline(shared.meter_pipeline))
            .zip(pipeline_cache.get_render_pipeline(shared.cells_pipeline))
            .map(|pipelines| (compose, stage, pipelines, shared)),
        _ => None,
    };
    match composing {
        Some((compose, stage, ((pipeline, meter), cells), shared)) => {
            // A stage starts as the screen does: the camera's background, so a picture looks
            // the same drawn directly or through its stage.
            let background = background.map(|b| b.0.to_linear());
            let fading_out = built
                .outgoing
                .as_ref()
                .and_then(|v| v.stage.as_ref().map(|s| (v, s)));
            if let Some((outgoing, stage)) = fading_out {
                run(outgoing, stage, background, p, &pipeline_cache, &mut ctx);
            }
            run(active, stage, background, p, &pipeline_cache, &mut ctx);
            // The flash guard, from last frame's images (`p`) into the other ones: first its
            // state, then the cells (which read the new state); the last pass then reads the
            // new cells' exposure.
            for (pipeline, target, state) in [
                (meter, &shared.guard_states[1 - p], p),
                (cells, &shared.guard_cells[1 - p], 1 - p),
            ] {
                let mut measure = begin!(ctx, target, None::<LinearRgba>);
                measure.set_pipeline(pipeline);
                measure.set_bind_group(0, &compose.bind_groups[state][p], &[]);
                measure.draw(0..3, 0..1);
            }
            let mut render = begin!(ctx, screen, None::<LinearRgba>);
            render.set_pipeline(pipeline);
            render.set_bind_group(0, &compose.bind_groups[1 - p][1 - p], &[]);
            render.draw(0..3, 0..1);
        }
        None => run(active, screen, None, p, &pipeline_cache, &mut ctx),
    }
}

/// Draws one version's passes, its screen passes into `screen`: the real one, or its stage,
/// then cleared to `clear` first.
fn run(
    version: &Version,
    screen: &TextureView,
    clear: Option<LinearRgba>,
    p: usize,
    pipeline_cache: &PipelineCache,
    ctx: &mut RenderContext,
) {
    if clear.is_some() {
        let _clear = begin!(ctx, screen, clear);
    }
    for pass in &version.passes {
        let group0 = &pass.own().group0;
        let (target_view, clears) = match (pass.target(), pass) {
            (
                Target::Screen,
                GpuPass::Fullscreen { clears, .. } | GpuPass::Particles { clears, .. },
            ) => (screen, *clears),
            (
                Target::Buffer(b),
                GpuPass::Fullscreen { clears, .. } | GpuPass::Particles { clears, .. },
            ) => match version.images.get(b) {
                Some(image) => (image.write(p), *clears),
                None => continue,
            },
        };
        match pass {
            GpuPass::Fullscreen {
                pipeline, inputs, ..
            } => {
                let Some(pipeline) = pipeline_cache.get_render_pipeline(*pipeline) else {
                    continue;
                };
                if !inputs.ready(p) {
                    continue;
                }
                let mut render = begin!(ctx, target_view, clears.then_some(LinearRgba::NONE));
                render.set_pipeline(pipeline);
                render.set_bind_group(0, group0, &[]);
                if let Some(inputs) = &inputs.bind_groups[p] {
                    render.set_bind_group(1, inputs, &[]);
                }
                render.draw(0..3, 0..1);
            }
            GpuPass::Particles {
                simulate,
                draw,
                count,
                instances,
                simulate_group,
                draw_group,
                inputs,
                vertices,
                depth,
                ..
            } => {
                let (Some(simulate), Some(draw)) = (
                    pipeline_cache.get_compute_pipeline(*simulate),
                    pipeline_cache.get_render_pipeline(*draw),
                ) else {
                    continue;
                };
                if !inputs.ready(p) {
                    continue;
                }
                let read = inputs.bind_groups[p].as_ref();
                {
                    let mut compute =
                        ctx.command_encoder()
                            .begin_compute_pass(&ComputePassDescriptor {
                                label: Some("rigim simulate"),
                                timestamp_writes: None,
                            });
                    compute.set_pipeline(simulate);
                    compute.set_bind_group(0, group0, &[]);
                    compute.set_bind_group(1, simulate_group, &[]);
                    if let Some(read) = read {
                        compute.set_bind_group(2, read, &[]);
                    }
                    compute.dispatch_workgroups(count.div_ceil(WORKGROUP), 1, 1);
                }
                let against = depth.and_then(|depth| {
                    let view = version.depths.get(depth_slot(pass.target()))?.as_ref()?;
                    Some(RenderPassDepthStencilAttachment {
                        view,
                        depth_ops: Some(Operations {
                            load: if depth.clears {
                                LoadOp::Clear(1.0)
                            } else {
                                LoadOp::Load
                            },
                            store: StoreOp::Store,
                        }),
                        stencil_ops: None,
                    })
                });
                if depth.is_some() && against.is_none() {
                    continue;
                }
                let mut render = ctx
                    .command_encoder()
                    .begin_render_pass(&RenderPassDescriptor {
                        label: Some("rigim particles"),
                        color_attachments: &[Some(RenderPassColorAttachment {
                            view: target_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: Operations {
                                load: if clears {
                                    LoadOp::Clear(LinearRgba::NONE.into())
                                } else {
                                    LoadOp::Load
                                },
                                store: StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: against,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                render.set_pipeline(draw);
                render.set_bind_group(0, group0, &[]);
                render.set_bind_group(1, draw_group, &[]);
                if let Some(read) = read {
                    render.set_bind_group(2, read, &[]);
                }
                render.draw(0..*vertices, 0..*instances);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_noise_volume_is_the_same_on_every_run_and_evenly_spread() {
        let volume = noise_volume();
        assert_eq!(
            volume.len(),
            (NOISE_SIDE * NOISE_SIDE * NOISE_SIDE * 4) as usize
        );
        assert_eq!(volume, noise_volume());
        // Random bytes average 127.5, and both halves of the range are as full.
        let mean = volume.iter().map(|&b| b as f64).sum::<f64>() / volume.len() as f64;
        assert!((mean - 127.5).abs() < 0.5, "mean {mean}");
        let high = volume.iter().filter(|&&b| b >= 128).count() as f64 / volume.len() as f64;
        assert!((high - 0.5).abs() < 0.005, "high half {high}");
    }
}

//! A shader pack on the GPU: its buffers, its full-screen passes and the
//! compose of its last image into the frame. Built whole when a pack
//! loads ([`PackGpu::new`]), its images sized with the swapchain, all of
//! it retired when the pack goes; vanilla's pipelines stay as they are.
//!
//! A frame (`record.rs`): the buffers cleared, then each full-screen
//! pass, the mips it wants made first; `final` draws into an image of
//! its own, which the scene's pass lays over the frame upright (GL's
//! images lie bottom row first, and so do the pack's). The gbuffers
//! programs draw the world into the buffers between the passes; they
//! come with the world's draws.

pub(crate) mod format;
pub(crate) mod gbuffers;
pub(crate) mod geometry;
mod images;
pub(crate) mod prelude;
mod programs;
mod record;
pub(crate) mod shadow;
mod standard;
mod targets;
pub(crate) mod uniforms;

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use majestix_core::backend::{Backend, Device as _, Frames as _, Resource, View};
use majestix_core::desc::{
    AddressMode, BufferUsage, Compare, Constant, Extent, Filter, Format, SamplerDesc, TextureUsage,
};
use melon_base::gfx::texture_update::PendingInit;
use melon_shaderpack::ir::{CompiledPack, Kind};
use melon_shaderpack::optifine::flip::{Parity, Plan};
use melon_shaderpack::optifine::programs::Phase;
use melon_shaderpack::optifine::samplers::{self, Source};

pub(crate) use self::record::PackFrame;

use self::programs::ProgramGpu;
use self::targets::{Buffer, BufferFormat, Clear, Depth, Placeholders, Plain};
use self::uniforms::Uniforms;
use crate::platform::PackStage;
use melon_core::bits::Bits;

/// The colour buffers a pack may have.
const BUFFERS: usize = 16;
/// The depth copies (`depthtex0`..`2`).
const DEPTHS: usize = 3;
/// What `final` draws into: GL's default framebuffer.
const FINAL_FORMAT: Format = Format::Rgba8Unorm;
/// The first word of SPIR-V.
#[cfg(test)]
const SPIRV_MAGIC: u32 = 0x0723_0203;

/// What makes a program's stages of its words: the platform's, as packs
/// compile per API.
pub(crate) type ShaderCode<B> = fn(&[u32]) -> anyhow::Result<Box<<B as Backend>::ShaderCode>>;

/// A program's stage from its SPIR-V, for Vulkan (`vk_check`'s packs).
///
/// # Errors
///
/// When the words aren't SPIR-V.
#[cfg(test)]
pub(crate) fn spirv(words: &[u32]) -> anyhow::Result<Box<majestix_vk::Spirv<'static>>> {
    anyhow::ensure!(words.first() == Some(&SPIRV_MAGIC), "no SPIR-V");
    // SAFETY: shaderc's output for Vulkan 1.0 (`melon_shaderpack::compile`),
    // or the cache's copy of it, checked against its hash when read.
    Ok(Box::new(unsafe {
        majestix_vk::Spirv::from_vec(words.to_vec())
    }))
}

/// What the renderer gives a pack to build with.
pub(crate) struct Setup<'a, B: Backend> {
    pub device: &'a B::Device,
    pub frames: &'a B::Frames,
    /// The scene's depth format, which the depth copies take.
    pub depth_format: Format,
    /// `maxPerStageDescriptorSamplers`.
    pub max_samplers: u32,
    /// `maxColorAttachments`.
    pub max_attachments: u32,
    /// `independentBlend`, without which gbuffers can't draw.
    pub independent_blend: bool,
    pub code: ShaderCode<B>,
}

/// The samplers buffers are read with.
struct Samplers<B: Backend> {
    linear: B::Sampler,
    nearest: B::Sampler,
    /// Linear between mips too: mipmapped buffers.
    mipmapped: B::Sampler,
    /// Linear and repeating: `noisetex`.
    repeat: B::Sampler,
    /// Comparing (`sampler2DShadow`), filtered and not.
    shadow: B::Sampler,
    shadow_nearest: B::Sampler,
}

impl<B: Backend> Samplers<B> {
    fn new(device: &B::Device) -> anyhow::Result<Self> {
        let desc = |filter, mipmap, address| SamplerDesc {
            mag: filter,
            min: filter,
            mipmap,
            address: [address; 3],
            ..SamplerDesc::default()
        };
        let clamp = AddressMode::ClampToEdge;
        let (linear, nearest) = (Filter::Linear, Filter::Nearest);
        let compare = |filter| SamplerDesc {
            compare: Some(Compare::LessOrEqual),
            ..desc(filter, nearest, clamp)
        };
        let descs = [
            desc(linear, nearest, clamp),
            desc(nearest, nearest, clamp),
            desc(linear, linear, clamp),
            desc(linear, nearest, AddressMode::Repeat),
            compare(linear),
            compare(nearest),
        ];
        let mut made = Vec::with_capacity(descs.len());
        for desc in &descs {
            match device.create_sampler(desc) {
                Ok(sampler) => made.push(sampler),
                Err(e) => {
                    for sampler in made {
                        device.retire_sampler(sampler);
                    }
                    return Err(e.into());
                }
            }
        }
        let [linear, nearest, mipmapped, repeat, shadow, shadow_nearest] = made[..] else {
            unreachable!("one per description");
        };
        Ok(Self {
            linear,
            nearest,
            mipmapped,
            repeat,
            shadow,
            shadow_nearest,
        })
    }

    fn retire(self, device: &B::Device) {
        for sampler in [
            self.linear,
            self.nearest,
            self.mipmapped,
            self.repeat,
            self.shadow,
            self.shadow_nearest,
        ] {
            device.retire_sampler(sampler);
        }
    }
}

melon_core::bits! {
    /// [`Own`]'s on/off fields.
    enum PackOption {
        /// Whether depth images filter linearly (`sampler2DShadow`).
        DepthLinear,
        /// Without `oldLighting=true`: vanilla's directional shade out of the
        /// blocks' and the entities' colours.
        Unshaded,
        /// `oldHandLight` (on by default): `heldBlockLightValue` is the
        /// brighter hand's.
        OldHandLight,
        /// `separateAo=true`: the terrain's ambient occlusion in `gl_Color.a`.
        SeparateAo,
        /// Whether the uniforms nothing gives were logged.
        UnfilledLogged,
    }
}

/// What lives as long as the pack.
struct Own<B: Backend> {
    device: B::Device,
    /// By buffer, the ones the pack uses.
    formats: Vec<Option<BufferFormat>>,
    depth_format: Format,
    /// By program, the full-screen ones that draw something.
    programs: Vec<Option<ProgramGpu<B>>>,
    uniforms: Uniforms<B>,
    samplers: Samplers<B>,
    placeholders: Placeholders<B>,
    /// `noisetex` and the textures the pack brings.
    textures: targets::PackTextures<B>,
    /// By dimension: its flips, and the starts its frames take in turn.
    plans: Vec<(Plan, Vec<Parity>)>,
    /// The [`PackOption`]s that are on.
    options: Bits<PackOption>,
    /// `shadowHardwareFiltering0` and `1`: the shadow maps' comparing
    /// samplers filter.
    hardware_filtering: [bool; 2],
    /// `shadowtex<n>Nearest` and `shadowcolor<n>Nearest`: the shadow maps
    /// read unfiltered (linear else, as Iris reads them).
    shadow_nearest: ([bool; 2], [bool; 8]),
    /// The gbuffers' passes and pipelines; `None` for a pack without
    /// gbuffers programs, whose world draws as vanilla.
    gbuffers: Option<gbuffers::Gbuffers<B>>,
    /// The shadow pass's images, for a pack with shadow programs.
    shadow_maps: Option<shadow::ShadowMaps<B>>,
    /// The lightmap packs sample (`lightmap`), 16 × 16, and its texels
    /// per frame in flight.
    lightmap: Plain<B>,
    lightmap_texels: B::Mapped<u8>,
    /// The frames in flight, the lightmap's ring's slots.
    slots: u32,
    /// The custom uniforms, and what carries from frame to frame.
    customs: standard::Customs,
    history: standard::History,
    /// The pack's block ids by the meshes' dense id
    /// ([`prelude::FrameBlock::block_ids`]), and what the meshes take of
    /// each block state (its dense id, its `layer.*` move).
    block_table: [i32; 256],
    pack_blocks: Option<Arc<melon_world::terrain::PackBlocks>>,
    /// shaders.properties' `sun`, `vignette`, `shadowEntities`, ...
    switches: melon_shaderpack::ir::Switches,
    /// The full-screen programs still to build, a few each frame ([`PackGpu::build`]).
    pending: VecDeque<(usize, Vec<Format>)>,
    /// How many there were.
    jobs: usize,
    code: ShaderCode<B>,
}

/// A pass's target and samplers for one start; a compute pass has no
/// target.
struct PassSet<B: Backend> {
    target: Option<B::Target>,
    set: B::BindSet,
}

/// What is sized with the swapchain.
struct Sized<B: Backend> {
    extent: Extent,
    buffers: Vec<Option<Buffer<B>>>,
    depths: Vec<Depth<B>>,
    /// What `final` draws into.
    last: Plain<B>,
    /// By dimension, pass and start; `None` for passes that don't run.
    passes: Vec<Vec<Vec<Option<PassSet<B>>>>>,
    /// By dimension and start: the compose's set.
    compose: Vec<Vec<B::BindSet>>,
    gbuffers: gbuffers::GbuffersSized<B>,
    /// The pack's own images (`image.*`).
    images: images::PackImages<B>,
}

/// A loaded pack's GPU side.
pub(crate) struct PackGpu<B: Backend> {
    pub pack: Arc<CompiledPack>,
    own: Option<Own<B>>,
    sized: Option<Sized<B>>,
    /// The dimension frames draw: its id, and its index in the pack's.
    dimension: (String, usize),
    /// Of its starts, the next frame's.
    start: Cell<usize>,
    /// The images hold nothing defined yet.
    needs_init: Cell<bool>,
    /// The gbuffers pass open: dimension, start, phase, frame slot.
    drawing: Cell<Option<(usize, usize, usize, usize)>>,
    /// `frameCounter`, and the times `frameTime` and `frameTimeCounter`
    /// come from.
    frames: u32,
    loaded: Instant,
    last: Instant,
    /// The frame's shadow camera, once it has a world.
    shadow: Option<shadow::ShadowCamera>,
}

/// The default clear colour of buffer `index` but `gcolor`, whose is the
/// fog's ([`Clear::Fog`]): 1 for `gdepth`, 0 else.
fn default_clear(index: usize) -> [f32; 4] {
    if index == 1 { [1.0; 4] } else { [0.0; 4] }
}

/// What a pack's [`Own`] makes first, retired together when a later step fails.
struct Basics<B: Backend> {
    textures: targets::PackTextures<B>,
    placeholders: Placeholders<B>,
    samplers: Samplers<B>,
    uniforms: Uniforms<B>,
    lightmap: Plain<B>,
    lightmap_texels: B::Mapped<u8>,
}

impl<B: Backend> Basics<B> {
    /// The basics, and the pixels of the textures among them, for the
    /// next frame to copy in.
    fn new(
        setup: &Setup<'_, B>,
        pack: &Arc<CompiledPack>,
    ) -> anyhow::Result<(Self, Vec<PendingInit<B>>)> {
        let device = setup.device;
        let (textures, mut inits) = targets::PackTextures::new(device, pack)?;
        let (placeholders, more) = match Placeholders::new(device, setup.depth_format) {
            Ok(p) => p,
            Err(e) => {
                textures.retire(device);
                return Err(e);
            }
        };
        inits.extend(more);
        let samplers = match Samplers::new(device) {
            Ok(s) => s,
            Err(e) => {
                textures.retire(device);
                placeholders.retire(device);
                return Err(e);
            }
        };
        let uniforms = match Uniforms::new(device, setup.frames, pack.interface.size) {
            Ok(u) => u,
            Err(e) => {
                textures.retire(device);
                placeholders.retire(device);
                samplers.retire(device);
                return Err(e);
            }
        };
        let (lightmap, lightmap_texels) = match pack_lightmap::<B>(device, setup.frames) {
            Ok(l) => l,
            Err(e) => {
                textures.retire(device);
                placeholders.retire(device);
                samplers.retire(device);
                uniforms.retire(device);
                return Err(e);
            }
        };
        let made = Self {
            textures,
            placeholders,
            samplers,
            uniforms,
            lightmap,
            lightmap_texels,
        };
        Ok((made, inits))
    }

    fn retire(self, device: &B::Device) {
        self.textures.retire(device);
        self.placeholders.retire(device);
        self.samplers.retire(device);
        self.uniforms.retire(device);
        self.lightmap.retire(device);
    }
}

/// The lightmap packs sample, 16 × 16, and its texels per frame in flight.
fn pack_lightmap<B: Backend>(
    device: &B::Device,
    frames: &B::Frames,
) -> anyhow::Result<(Plain<B>, B::Mapped<u8>)> {
    let image = Plain::new(
        device,
        Format::Rgba8Unorm,
        Extent::new(16, 16),
        TextureUsage::COPY_DST,
    )?;
    match device.create_mapped::<u8>(frames, 16 * 16 * 4, BufferUsage::COPY_SRC) {
        Ok(texels) => Ok((image, texels)),
        Err(e) => {
            image.retire(device);
            Err(e.into())
        }
    }
}

/// The pack's block ids by the meshes' dense id, and what the meshes take
/// of each block state (its dense id, its `layer.*` move).
fn block_tables(
    pack: &CompiledPack,
) -> ([i32; 256], Option<Arc<melon_world::terrain::PackBlocks>>) {
    let most = melon_world::mesh::MAX_BLOCK_ID;
    let dense = pack.ids.dense_blocks(usize::from(most));
    if dense.dropped > 0 {
        melon_base::warn!(
            "Shader pack: {} block ids past the {most} the meshes carry, left out",
            dense.dropped
        );
    }
    let mut block_table = [-1; 256];
    for (slot, &id) in block_table.iter_mut().zip(&dense.ids) {
        *slot = id;
    }
    let mut blocks = melon_world::terrain::PackBlocks {
        ids: dense.states,
        layers: Vec::new(),
    };
    for (&state, layer) in &pack.ids.layers {
        use melon_world::block_models::ChunkLayer;
        let layer = match layer.as_str() {
            "solid" => ChunkLayer::Solid,
            "cutout" | "cutout_mipped" => ChunkLayer::Cutout,
            "translucent" => ChunkLayer::Translucent,
            other => {
                melon_base::warn!("Shader pack: unknown layer.{other}");
                continue;
            }
        };
        blocks.move_to(state, layer);
    }
    (block_table, (!blocks.is_empty()).then(|| Arc::new(blocks)))
}

/// What `shaders.properties` and the depth format turn on.
fn pack_options<B: Backend>(setup: &Setup<'_, B>, pack: &CompiledPack) -> Bits<PackOption> {
    Bits::NONE
        .with(
            PackOption::DepthLinear,
            setup.device.can_filter(setup.depth_format),
        )
        .with(
            PackOption::Unshaded,
            pack.property("oldLighting") != Some("true"),
        )
        .with(
            PackOption::OldHandLight,
            pack.property("oldHandLight") != Some("false"),
        )
        .with(
            PackOption::SeparateAo,
            pack.property("separateAo") == Some("true"),
        )
}

/// By dimension: its flips, and the starts its frames take in turn.
fn flip_plans(pack: &CompiledPack) -> Vec<(Plan, Vec<Parity>)> {
    pack.dimensions
        .iter()
        .map(|d| {
            let plan = pack.flip_plan(d);
            let starts = plan.starts();
            (plan, starts)
        })
        .collect()
}

impl<B: Backend> PackGpu<B> {
    /// What of `pack` doesn't change with the screen, and the pixels of
    /// its textures for the next frame to copy in; its pipelines follow
    /// with [`Self::build`].
    pub(crate) fn new(
        setup: &Setup<'_, B>,
        pack: Arc<CompiledPack>,
    ) -> anyhow::Result<(Self, Vec<PendingInit<B>>)> {
        let device = setup.device;
        let formats = pick_formats::<B>(device, &pack)?;
        let pending = program_jobs(&pack, &formats, setup.max_samplers)?;
        let shadow_formats = pick_shadow_formats::<B>(device, &pack)?;
        let (basics, inits) = Basics::new(setup, &pack)?;
        let has_gbuffers = pack.programs.iter().any(|p| p.kind == Kind::Geometry);
        if has_gbuffers && !setup.independent_blend {
            basics.retire(device);
            anyhow::bail!("the GPU lacks independentBlend, which shader packs' gbuffers need");
        }
        let shadow_maps = (has_gbuffers && gbuffers::casts_shadows(&pack))
            .then(|| {
                shadow::ShadowMaps::new(
                    device,
                    pack.settings.shadow_map_resolution,
                    setup.depth_format,
                    &shadow_formats,
                )
            })
            .transpose();
        let shadow_maps = match shadow_maps {
            Ok(maps) => maps,
            Err(e) => {
                basics.retire(device);
                return Err(e);
            }
        };
        let geometry = has_gbuffers
            .then(|| {
                gbuffers::Gbuffers::new(
                    device,
                    &pack,
                    &gbuffers::Formats {
                        colortex: &formats,
                        shadowcolor: &shadow_formats,
                        depth: setup.depth_format,
                    },
                    setup.max_attachments,
                )
            })
            .transpose();
        let geometry = match geometry {
            Ok(g) => g,
            Err(e) => {
                basics.retire(device);
                if let Some(maps) = shadow_maps {
                    maps.retire(device);
                }
                return Err(e);
            }
        };
        let jobs = pending.len() + geometry.as_ref().map_or(0, gbuffers::Gbuffers::jobs);
        let (block_table, pack_blocks) = block_tables(&pack);
        let own = Own {
            device: device.clone(),
            formats,
            depth_format: setup.depth_format,
            programs: pack.programs.iter().map(|_| None).collect(),
            uniforms: basics.uniforms,
            samplers: basics.samplers,
            placeholders: basics.placeholders,
            textures: basics.textures,
            plans: flip_plans(&pack),
            options: pack_options(setup, &pack),
            hardware_filtering: pack.settings.shadow_hardware_filtering,
            shadow_nearest: (
                pack.settings.shadowtex_nearest,
                pack.settings.shadowcolor_nearest,
            ),
            gbuffers: geometry,
            shadow_maps,
            lightmap: basics.lightmap,
            lightmap_texels: basics.lightmap_texels,
            slots: setup.frames.count(),
            customs: standard::Customs::new(&pack.custom_uniforms),
            history: standard::History::default(),
            block_table,
            pack_blocks,
            // Both off unless the pack says otherwise, as the format has it.
            switches: pack.switches(),
            jobs,
            pending,
            code: setup.code,
        };
        let now = Instant::now();
        let made = Self {
            pack,
            own: Some(own),
            sized: None,
            dimension: (String::new(), 0),
            start: Cell::new(0),
            needs_init: Cell::new(true),
            drawing: Cell::new(None),
            frames: 0,
            loaded: now,
            last: now,
            shadow: None,
        };
        Ok((made, inits))
    }

    /// Builds pipelines until `budget` is spent (one at least); whether
    /// all are built. The last one makes the passes' sets anew.
    pub(crate) fn build(&mut self, budget: Duration) -> anyhow::Result<bool> {
        let started = Instant::now();
        let own = self
            .own
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("shader pack destroyed"))?;
        let left = |own: &Own<B>| {
            own.pending.len() + own.gbuffers.as_ref().map_or(0, gbuffers::Gbuffers::pending)
        };
        if left(own) == 0 {
            return Ok(true);
        }
        loop {
            if let Some((at, formats)) = own.pending.pop_front() {
                let program = &self.pack.programs[at];
                let built = ProgramGpu::new(&own.device, program, &formats, own.code)?;
                // Named for crash dumps and GPU debuggers.
                own.device.name_pipeline(
                    built.pipeline,
                    &format!("pack {} ({})", program.name, program.fragment_file),
                );
                own.programs[at] = Some(built);
            } else if let Some(g) = own.gbuffers.as_mut() {
                g.build_next(&own.device, &self.pack, own.code)?;
            }
            if left(own) == 0 || started.elapsed() >= budget {
                break;
            }
        }
        if left(own) > 0 {
            return Ok(false);
        }
        if let Some(extent) = self.sized.as_ref().map(|s| s.extent) {
            self.resize(extent)?;
        }
        Ok(true)
    }

    /// Every stage of the pipelines still to build, each once, in the order
    /// they come up.
    fn pending_stages(&self) -> Vec<PackStage> {
        let Some(own) = &self.own else {
            return Vec::new();
        };
        let programs = own.pending.iter().flat_map(|(at, _)| {
            let program = &self.pack.programs[*at];
            [&program.vertex, &program.fragment].map(|words| (words.as_slice(), &[][..]))
        });
        let mut out: Vec<PackStage> = Vec::new();
        let mut add = |words: &[u32], constants: &[(u32, Constant)]| {
            let known = |s: &PackStage| s.constants == constants && s.words == words;
            // A compute program has no fragment stage.
            if !words.is_empty() && !out.iter().any(known) {
                out.push(PackStage {
                    words: words.to_vec(),
                    constants: constants.to_vec(),
                });
            }
        };
        for (words, constants) in programs {
            add(words, constants);
        }
        for stages in own
            .gbuffers
            .iter()
            .flat_map(|g| g.pending_stages(&self.pack))
        {
            add(stages.vertex, stages.vertex_constants);
            add(stages.fragment, &stages.fragment_constants);
        }
        out
    }

    /// Of the pipelines, how many are built and how many there are.
    pub(crate) fn built(&self) -> (usize, usize) {
        self.own.as_ref().map_or((0, 0), |own| {
            let left =
                own.pending.len() + own.gbuffers.as_ref().map_or(0, gbuffers::Gbuffers::pending);
            (own.jobs - left, own.jobs)
        })
    }

    /// Every pipeline built.
    pub(crate) fn ready(&self) -> bool {
        self.built().0 == self.built().1 && self.own.is_some()
    }

    /// Draws dimension `id` from the next frame: the programs of its
    /// folder ([`melon_shaderpack::dimension`]), else the root's.
    pub(crate) fn set_dimension(&mut self, id: &str) {
        if self.dimension.0 == id {
            return;
        }
        let at = self.pack.dimension_index(id);
        self.dimension = (id.to_owned(), at);
        self.start.set(0);
    }

    /// Whether the pack draws the world: once its gbuffers programs do,
    /// the world stage runs it; until then the world draws as vanilla.
    pub(crate) fn draws_world(&self) -> bool {
        self.ready()
            && self.sized.is_some()
            && self
                .own
                .as_ref()
                .and_then(|own| own.gbuffers.as_ref())
                .is_some_and(|g| g.phases[gbuffers::OPAQUE].is_some())
    }

    /// The gbuffers, while there are.
    fn gbuffers(&self) -> Option<&gbuffers::Gbuffers<B>> {
        self.own.as_ref()?.gbuffers.as_ref()
    }

    /// Whether `shadowcolor<n>` was made, with mips.
    #[cfg(test)]
    pub(crate) fn shadow_colour_mipmapped(&self, n: u32) -> Option<bool> {
        let maps = self.own.as_ref()?.shadow_maps.as_ref()?;
        maps.color(n).map(|(format, _)| format.mipmapped)
    }

    /// The shadow pass's pipeline for `slot` in the pack's dimension, as
    /// [`Self::pipeline_for`] finds it while the pass is open.
    #[cfg(test)]
    pub(crate) fn shadow_pipeline_for(
        &self,
        slot: (
            crate::RenderLayer,
            crate::pipeline::world::Mode,
            prelude::DrawKind,
            bool,
        ),
    ) -> Option<B::Pipeline> {
        self.gbuffers()?
            .drawing(self.dimension.1, slot, gbuffers::SHADOW)
    }

    /// Colour buffer `index`'s size on a screen of `extent`
    /// (`size.buffer.*`): the screen's for one the gbuffers draw into,
    /// whose passes attach it beside the screen-sized depth.
    fn buffer_extent(&self, index: u32, extent: Extent) -> Extent {
        let pack = &self.pack;
        if pack.opaque_targets.contains(&index) || pack.translucent_targets.contains(&index) {
            return extent;
        }
        let (width, height) = pack.buffer_size(index, (extent.width, extent.height));
        Extent::new(width, height)
    }

    /// The images and sets for the screen's `extent`, made anew.
    pub(crate) fn resize(&mut self, extent: Extent) -> anyhow::Result<()> {
        self.release_sized();
        if extent.width == 0 || extent.height == 0 {
            return Ok(());
        }
        let own = self
            .own
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("shader pack destroyed"))?;
        let device = &own.device;
        let mut sized = Sized {
            extent,
            buffers: Vec::new(),
            depths: Vec::new(),
            last: Plain::new(
                device,
                FINAL_FORMAT,
                extent,
                TextureUsage::COLOR_TARGET | TextureUsage::COPY_DST,
            )?,
            passes: Vec::new(),
            compose: Vec::new(),
            gbuffers: gbuffers::GbuffersSized::default(),
            images: images::PackImages::default(),
        };
        let made = (|| -> anyhow::Result<()> {
            sized.images = images::PackImages::new(device, &self.pack, extent)?;
            for (i, format) in own.formats.iter().enumerate() {
                let at = self.buffer_extent(u32::try_from(i).unwrap_or(u32::MAX), extent);
                sized.buffers.push(match format {
                    Some(format) => Some(Buffer::new(device, *format, at)?),
                    None => None,
                });
            }
            for _ in 0..DEPTHS {
                sized
                    .depths
                    .push(Depth::new(device, own.depth_format, extent)?);
            }
            for (d, dimension) in self.pack.dimensions.iter().enumerate() {
                let (plan, starts) = &own.plans[d];
                let mut passes = Vec::new();
                // The colortex buffers the passes so far wrote.
                let mut written = 0u32;
                for (i, &(phase, program)) in dimension.passes.iter().enumerate() {
                    let mut per_start = Vec::new();
                    for &start in starts {
                        let before = plan.entering(start, i);
                        per_start.push(self.pass_set(
                            own,
                            &sized,
                            (phase, program, written),
                            before,
                        )?);
                    }
                    if phase != Phase::ShadowComp {
                        written |= self.pack.programs[program]
                            .targets
                            .iter()
                            .fold(0, |mask, &t| mask | 1u32.checked_shl(t).unwrap_or(0));
                    }
                    passes.push(per_start);
                }
                sized.passes.push(passes);
                let has_final = dimension.passes.iter().any(|(p, _)| *p == Phase::Final);
                let mut compose = Vec::new();
                for &start in starts {
                    let texture = if has_final {
                        sized.last.texture
                    } else {
                        let end = plan.end(start);
                        sized.buffers[0]
                            .as_ref()
                            .map_or(own.placeholders.white.texture, |b| {
                                b.halves[end.newer(0)].texture
                            })
                    };
                    compose.push(device.create_bind_set(
                        &melon_base::gfx::texture::LAYOUT,
                        &[(
                            0,
                            Resource::Sampled {
                                texture,
                                sampler: own.samplers.nearest,
                            },
                        )],
                    )?);
                }
                sized.compose.push(compose);
                if let Some(g) = &own.gbuffers {
                    self.gbuffers_sized(own, g, &mut sized, d)?;
                }
            }
            Ok(())
        })();
        self.sized = Some(sized);
        if let Err(e) = made {
            self.release_sized();
            return Err(e);
        }
        self.needs_init.set(true);
        Ok(())
    }

    /// The target and set of a pass running `program` in `phase` when its
    /// buffers' newer images are `before`'s; `None` for one that doesn't
    /// run (`shadowcomp`, without a shadow pass yet).
    ///
    /// A buffer the passes before it `written` reads as itself, not as
    /// the pack's texture for it (`texture.composite.colortex6` is noise
    /// until a pass draws the buffer).
    fn pass_set(
        &self,
        own: &Own<B>,
        sized: &Sized<B>,
        (phase, program, written): (Phase, usize, u32),
        before: Parity,
    ) -> anyhow::Result<Option<PassSet<B>>> {
        let Some(gpu) = own.programs[program].as_ref() else {
            return Ok(None);
        };
        let info = &self.pack.programs[program];
        let compute = info.kind == Kind::Compute;
        if phase == Phase::ShadowComp && !compute {
            return Ok(None);
        }
        let views: Vec<View<B>> = if compute {
            Vec::new()
        } else if phase == Phase::Final {
            vec![View::whole(sized.last.texture)]
        } else {
            info.targets
                .iter()
                .map(|&t| {
                    sized.buffers[t as usize]
                        .as_ref()
                        .map(|b| View::whole(b.halves[before.older(t)].texture))
                        .ok_or_else(|| anyhow::anyhow!("{}: colortex{t} not made", info.name))
                })
                .collect::<anyhow::Result<_>>()?
        };
        let watershadow = self.pack.watershadow();
        let mut resources = Vec::new();
        for (binding, name, ty) in &info.samplers {
            if let Some(image) = sized.images.resource(&self.pack, (name, ty), &own.samplers) {
                let image = image.map_err(|e| anyhow::anyhow!("{}: {e}", info.name))?;
                resources.push((*binding, image));
                continue;
            }
            let source = samplers::source(name, watershadow);
            let drawn = matches!(source, Source::ColorTex(n) if written >> n & 1 == 1);
            let custom = own
                .textures
                .custom(&self.pack, name, |t| t.in_phase(phase))
                .filter(|_| !drawn);
            let (texture, sampler) = resolve(own, sized, (source, ty, custom), (before, false))
                .map_err(|e| anyhow::anyhow!("{}: {name}: {e}", info.name))?;
            resources.push((*binding, Resource::Sampled { texture, sampler }));
        }
        let device = &own.device;
        if compute {
            let set = device.create_bind_set(&gpu.samplers, &resources)?;
            return Ok(Some(PassSet { target: None, set }));
        }
        let target = device.create_target(&views, None)?;
        let set = device
            .prepare_pass(&target, &gbuffers::kept(views.len(), false))
            .map_err(anyhow::Error::from)
            .and_then(|()| Ok(device.create_bind_set(&gpu.samplers, &resources)?));
        match set {
            Ok(set) => Ok(Some(PassSet {
                target: Some(target),
                set,
            })),
            Err(e) => {
                device.retire_target(target);
                Err(e)
            }
        }
    }

    /// Dimension `d`'s gbuffers targets and its programs' sets, for each
    /// start: the buffers as the passes before the deferred ones leave
    /// them, and as those leave them for the translucent gbuffers.
    fn gbuffers_sized(
        &self,
        own: &Own<B>,
        g: &gbuffers::Gbuffers<B>,
        sized: &mut Sized<B>,
        d: usize,
    ) -> anyhow::Result<()> {
        let (plan, starts) = &own.plans[d];
        let passes = &self.pack.dimensions[d].passes;
        let first = |phase: Phase| {
            passes
                .iter()
                .position(|(p, _)| *p >= phase)
                .unwrap_or(passes.len())
        };
        let at = [
            first(Phase::Deferred),
            first(Phase::Composite),
            first(Phase::ShadowComp),
        ];
        let watershadow = self.pack.watershadow();
        if sized.gbuffers.shadow.is_none()
            && let (Some(pass), Some(maps)) = (&g.phases[gbuffers::SHADOW], &own.shadow_maps)
        {
            let halves: Vec<&targets::Half<B>> = pass
                .attachments
                .iter()
                .map(|a| {
                    maps.color(a.buffer)
                        .map(|(_, half)| half)
                        .ok_or_else(|| anyhow::anyhow!("shadowcolor{} not made", a.buffer))
                })
                .collect::<anyhow::Result<_>>()?;
            sized.gbuffers.shadow = Some(gbuffers::GbuffersSized::target_over(
                &own.device,
                &halves,
                maps.depths[0].texture,
            )?);
        }
        for (v, &start) in starts.iter().enumerate() {
            for phase in [gbuffers::OPAQUE, gbuffers::TRANSLUCENT, gbuffers::SHADOW] {
                let Some(pass) = &g.phases[phase] else {
                    continue;
                };
                let parity = plan.before(start, at[phase]);
                let shadow = phase == gbuffers::SHADOW;
                if shadow {
                    // Its own target, made once above; its programs' sets.
                    for program in g.programs_in(d, phase) {
                        let set = self.program_set(own, sized, g, program, (parity, true))?;
                        sized.gbuffers.sets.insert((program, d, v, phase), set);
                    }
                    continue;
                }
                let target = gbuffers::GbuffersSized::target(
                    &own.device,
                    pass,
                    &sized.buffers,
                    |b| parity.newer(b),
                    sized.depths[0].texture,
                )?;
                sized.gbuffers.targets.insert((d, v, phase), target);
                let attached: Vec<u32> = pass.attachments.iter().map(|a| a.buffer).collect();
                let programs = g.programs_in(d, phase);
                // What the pass draws into and its programs read: read from
                // the other image of the pair, a copy taken before it.
                let mut sampled = 0u32;
                for &program in &programs {
                    for (_, name, _) in &self.pack.programs[program].samplers {
                        if let Source::ColorTex(n) = samplers::source(name, watershadow)
                            && attached.contains(&n)
                        {
                            sampled |= 1 << n;
                        }
                    }
                }
                let copies: Vec<(B::Texture, B::Texture)> = attached
                    .iter()
                    .filter(|&&n| sampled >> n & 1 == 1)
                    .filter_map(|&n| {
                        let halves = &sized.buffers[n as usize].as_ref()?.halves;
                        Some((
                            halves[parity.newer(n)].texture,
                            halves[parity.older(n)].texture,
                        ))
                    })
                    .collect();
                sized.gbuffers.snapshots.insert((d, v, phase), copies);
                let read = Parity(parity.0 ^ sampled);
                for program in programs {
                    let set = self.program_set(own, sized, g, program, (read, false))?;
                    sized.gbuffers.sets.insert((program, d, v, phase), set);
                }
            }
        }
        Ok(())
    }

    /// A gbuffers or shadow program's sampler set, the buffers read as
    /// `read` has them; `shadow`: drawn in the shadow pass, whose maps it
    /// can't read.
    fn program_set(
        &self,
        own: &Own<B>,
        sized: &Sized<B>,
        g: &gbuffers::Gbuffers<B>,
        program: usize,
        (read, shadow): (Parity, bool),
    ) -> anyhow::Result<B::BindSet> {
        let info = &self.pack.programs[program];
        let watershadow = self.pack.watershadow();
        let mut resources = Vec::new();
        for (binding, name, ty) in &info.samplers {
            if let Some(image) = sized.images.resource(&self.pack, (name, ty), &own.samplers) {
                let image = image.map_err(|e| anyhow::anyhow!("{}: {e}", info.name))?;
                resources.push((*binding, image));
                continue;
            }
            let source = samplers::source(name, watershadow);
            let custom = own
                .textures
                .custom(&self.pack, name, |t| t.in_geometry(shadow));
            let (texture, sampler) = resolve(own, sized, (source, ty, custom), (read, shadow))
                .map_err(|e| anyhow::anyhow!("{}: {name}: {e}", info.name))?;
            resources.push((*binding, Resource::Sampled { texture, sampler }));
        }
        let layout = g
            .sampler_layout(program)
            .ok_or_else(|| anyhow::anyhow!("{}: no layout", info.name))?;
        Ok(own.device.create_bind_set(layout, &resources)?)
    }

    /// Gives up what is sized with the swapchain.
    pub(crate) fn release_sized(&mut self) {
        let (Some(own), Some(sized)) = (&self.own, self.sized.take()) else {
            return;
        };
        let device = &own.device;
        for set in sized.passes.into_iter().flatten().flatten().flatten() {
            if let Some(target) = set.target {
                device.retire_target(target);
            }
            device.retire_bind_set(set.set);
        }
        for set in sized.compose.into_iter().flatten() {
            device.retire_bind_set(set);
        }
        for buffer in sized.buffers.into_iter().flatten() {
            buffer.retire(device);
        }
        for depth in sized.depths {
            depth.retire(device);
        }
        sized.last.retire(device);
        sized.gbuffers.retire(device);
        sized.images.retire(device);
    }

    /// Gives up everything: retired, so frames in flight keep what they read.
    pub(crate) fn destroy(&mut self) {
        self.release_sized();
        if let Some(own) = self.own.take() {
            retire_own(own);
        }
    }
}

/// The texture and sampler the sampler of GLSL type `ty` reading
/// `source` takes when the buffers' newer images are `before`'s, or the
/// pack's own texture `custom` for it; in the shadow pass (`in_shadow`)
/// the shadow maps read as nothing drawn.
fn resolve<B: Backend>(
    own: &Own<B>,
    sized: &Sized<B>,
    (source, ty, custom): (Source, &str, Option<B::Texture>),
    (before, in_shadow): (Parity, bool),
) -> anyhow::Result<(B::Texture, B::Sampler)> {
    let s = &own.samplers;
    let compares = ty == "sampler2DShadow";
    let maps = own.shadow_maps.as_ref().filter(|_| !in_shadow);
    let integer = ty.starts_with('u') || ty.starts_with('i');
    anyhow::ensure!(
        matches!(
            ty,
            "sampler2D" | "sampler2DShadow" | "usampler2D" | "isampler2D"
        ),
        "{ty} samplers aren't supported yet"
    );
    let depth = |texture, filtered: bool| {
        let sampler = match (
            compares,
            own.options.on(PackOption::DepthLinear) && filtered,
        ) {
            (true, true) => s.shadow,
            (true, false) => s.shadow_nearest,
            (false, _) => s.nearest,
        };
        Ok((texture, sampler))
    };
    let plain = |texture| {
        anyhow::ensure!(!compares && !integer, "no {ty} to read here");
        Ok((texture, s.linear))
    };
    // Repeating, as noise and dither textures are read.
    if let Some(texture) = custom {
        anyhow::ensure!(!compares && !integer, "the pack's texture is colour");
        return Ok((texture, s.repeat));
    }
    match source {
        Source::ColorTex(n) => {
            let buffer = sized.buffers[n as usize]
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("colortex{n} not made"))?;
            let f = &buffer.format;
            anyhow::ensure!(!compares, "colortex{n} isn't depth");
            anyhow::ensure!(
                integer == f.numeric.integer(),
                "colortex{n} is {:?}, read as {ty}",
                f.numeric
            );
            let sampler = if f.numeric.integer() || !f.linear {
                s.nearest
            } else if f.mipmapped {
                s.mipmapped
            } else {
                s.linear
            };
            Ok((buffer.halves[before.newer(n)].texture, sampler))
        }
        Source::DepthTex(n) => depth(sized.depths[n as usize].texture, true),
        // Iris's: linear unless `shadowtex<n>Nearest`, comparing where the
        // pack asks (`shadowHardwareFiltering`).
        Source::ShadowTex(n) => {
            let nearest = own.shadow_nearest.0.get(n as usize) == Some(&true);
            let texture = maps.map_or(own.placeholders.depth.texture, |maps| {
                maps.depths[n as usize].texture
            });
            if !compares && !integer && !nearest && own.options.on(PackOption::DepthLinear) {
                return Ok((texture, s.linear));
            }
            depth(texture, self_filtering(own, n) && !nearest)
        }
        Source::ShadowColor(n) => match maps.and_then(|m| m.color(n)) {
            Some((format, half)) => {
                anyhow::ensure!(!compares, "shadowcolor{n} isn't depth");
                anyhow::ensure!(
                    integer == format.numeric.integer(),
                    "shadowcolor{n} is {:?}, read as {ty}",
                    format.numeric
                );
                let nearest = own.shadow_nearest.1.get(n as usize) == Some(&true);
                let sampler = if format.numeric.integer() || !format.linear || nearest {
                    s.nearest
                } else if format.mipmapped {
                    s.mipmapped
                } else {
                    s.linear
                };
                Ok((half.texture, sampler))
            }
            None => plain(own.placeholders.white.texture),
        },
        Source::Noise => {
            anyhow::ensure!(!compares && !integer, "noisetex is colour");
            Ok((own.textures.noise.texture, s.repeat))
        }
        Source::Lightmap => {
            anyhow::ensure!(!compares && !integer, "the lightmap is colour");
            Ok((own.lightmap.texture, s.linear))
        }
        Source::Normals => plain(own.placeholders.normal.texture),
        Source::Specular => plain(own.placeholders.black.texture),
        Source::Atlas | Source::Unknown => plain(own.placeholders.white.texture),
    }
}

/// Whether `shadowtex<n>` filters (`shadowHardwareFiltering<n>`).
fn self_filtering<B: Backend>(own: &Own<B>, n: u32) -> bool {
    own.hardware_filtering
        .get(n as usize)
        .copied()
        .unwrap_or(false)
}

/// The colour buffers `pack` uses, in the formats the device can take.
fn pick_formats<B: Backend>(
    device: &B::Device,
    pack: &CompiledPack,
) -> anyhow::Result<Vec<Option<BufferFormat>>> {
    let watershadow = pack.watershadow();
    let mut used = [false; BUFFERS];
    let mut mipmapped = [false; BUFFERS];
    used[0] = true;
    for dimension in &pack.dimensions {
        for &(phase, at) in &dimension.passes {
            let program = &pack.programs[at];
            if !matches!(phase, Phase::ShadowComp | Phase::Final) {
                for &t in &program.targets {
                    *used
                        .get_mut(t as usize)
                        .ok_or_else(|| anyhow::anyhow!("{}: colortex{t}", program.name))? = true;
                }
            }
            for &m in &program.mipmaps {
                if let Some(m) = mipmapped.get_mut(m as usize) {
                    *m = true;
                }
            }
        }
    }
    for program in &pack.programs {
        if program.kind == Kind::Geometry {
            for &t in &program.targets {
                if let Some(u) = used.get_mut(t as usize) {
                    *u = true;
                }
            }
        }
        for (_, name, _) in &program.samplers {
            if let Source::ColorTex(n) = samplers::source(name, watershadow) {
                used[n as usize] = true;
            }
        }
    }
    (0..BUFFERS)
        .map(|i| {
            if !used[i] {
                return Ok(None);
            }
            let default = if i == 0 { None } else { Some(default_clear(i)) };
            let name = format!("colortex{i}");
            buffer_format::<B>(
                device,
                &name,
                &pack.settings.colortex[i],
                (mipmapped[i], default),
            )
            .map(Some)
        })
        .collect()
}

/// A buffer's format as the device takes `settings`' (`name` for the log),
/// with mips when `mips`; its clear, `default` without the pack's colour
/// (`None`: the fog's).
fn buffer_format<B: Backend>(
    device: &B::Device,
    name: &str,
    settings: &melon_shaderpack::optifine::directives::Buffer,
    (mips, default): (bool, Option<[f32; 4]>),
) -> anyhow::Result<BufferFormat> {
    // Drawn into and sampled; mipmapped ones blit linearly too.
    let supports = |f| {
        device.supports(f, TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED)
            && (!mips || device.can_blit(f, Filter::Linear))
    };
    let (format, numeric) =
        format::pick(&settings.format, supports).map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
    if format != format::pick(&settings.format, |_| true)?.0 {
        melon_base::info!("Shader pack: {name} in {format:?} for {}", settings.format);
    }
    let clear = settings
        .clear
        .then_some(match (settings.clear_color, default) {
            (Some(color), _) | (None, Some(color)) => Clear::Color(color),
            (None, None) => Clear::Fog,
        });
    Ok(BufferFormat {
        format,
        numeric,
        mipmapped: mips,
        linear: device.can_filter(format),
        clear,
    })
}

/// The shadowcolor buffers the pack draws or reads, in the formats the
/// device can take; none without shadow programs. Cleared to white unless
/// the pack says otherwise.
fn pick_shadow_formats<B: Backend>(
    device: &B::Device,
    pack: &CompiledPack,
) -> anyhow::Result<Vec<Option<BufferFormat>>> {
    let count = pack.settings.shadowcolor.len();
    let mut used = vec![false; count];
    if gbuffers::casts_shadows(pack) {
        for &t in &pack.shadow_targets {
            if let Some(u) = used.get_mut(t as usize) {
                *u = true;
            }
        }
        let watershadow = pack.watershadow();
        for program in &pack.programs {
            for (_, name, _) in &program.samplers {
                if let Source::ShadowColor(n) = samplers::source(name, watershadow)
                    && let Some(u) = used.get_mut(n as usize)
                {
                    *u = true;
                }
            }
        }
    }
    used.iter()
        .enumerate()
        .map(|(i, &used)| {
            if !used {
                return Ok(None);
            }
            let name = format!("shadowcolor{i}");
            let settings = &pack.settings.shadowcolor[i];
            // Mips (`shadowcolor<n>Mipmap`) where the format blits
            // linearly: not an integer one, which Iris mips nearest.
            let mips = pack.settings.shadowcolor_mipmap[i];
            buffer_format::<B>(device, &name, settings, (mips, Some([1.0; 4])))
                .or_else(|e| {
                    if !mips {
                        return Err(e);
                    }
                    melon_base::info!("Shader pack: {name} without mips: {e:#}");
                    buffer_format::<B>(device, &name, settings, (false, Some([1.0; 4])))
                })
                .map(Some)
        })
        .collect()
}

/// The full-screen programs to build, each with its attachments'
/// formats, in order.
fn program_jobs(
    pack: &CompiledPack,
    formats: &[Option<BufferFormat>],
    max_samplers: u32,
) -> anyhow::Result<VecDeque<(usize, Vec<Format>)>> {
    let mut jobs = VecDeque::new();
    for (at, program) in pack.programs.iter().enumerate() {
        let phase = pack
            .dimensions
            .iter()
            .flat_map(|d| &d.passes)
            .find(|(_, p)| *p == at)
            .map(|(phase, _)| *phase);
        let Some(phase) = phase else {
            continue;
        };
        let compute = program.kind == Kind::Compute;
        if !compute
            && (phase == Phase::ShadowComp
                || program.kind != Kind::Fullscreen
                || program.targets.is_empty())
        {
            continue;
        }
        anyhow::ensure!(
            program.samplers.len() <= max_samplers as usize,
            "{}: {} samplers, the device takes {max_samplers}",
            program.name,
            program.samplers.len(),
        );
        let attachments: Vec<Format> = if compute {
            Vec::new()
        } else if phase == Phase::Final {
            vec![FINAL_FORMAT]
        } else {
            program
                .targets
                .iter()
                .map(|&t| {
                    formats[t as usize]
                        .map(|f| f.format)
                        .ok_or_else(|| anyhow::anyhow!("colortex{t} unused"))
                })
                .collect::<anyhow::Result<_>>()?
        };
        jobs.push_back((at, attachments));
    }
    Ok(jobs)
}

fn retire_own<B: Backend>(own: Own<B>) {
    let device = &own.device;
    for program in own.programs.into_iter().flatten() {
        program.retire(device);
    }
    own.uniforms.retire(device);
    own.samplers.retire(device);
    own.placeholders.retire(device);
    own.textures.retire(device);
    own.lightmap.retire(device);
    if let Some(g) = own.gbuffers {
        g.retire(device);
    }
    if let Some(maps) = own.shadow_maps {
        maps.retire(device);
    }
}

/// How far a pack's pipelines are built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackBuild {
    pub built: usize,
    pub total: usize,
}

impl PackBuild {
    #[must_use]
    pub fn done(self) -> bool {
        self.built == self.total
    }
}

impl<P: crate::Platform> crate::Renderer<P> {
    /// Takes `pack` in place of the one there is (`None`: vanilla again).
    /// What doesn't change is made now, its images with the swapchain;
    /// its pipelines follow over the next frames ([`Self::build_shader_pack`]),
    /// and it runs once they are all built.
    ///
    /// # Errors
    ///
    /// A buffer format or sampler the device can't take; the renderer is
    /// then without a pack.
    pub fn set_shader_pack(&mut self, pack: Option<Arc<CompiledPack>>) -> anyhow::Result<()> {
        if let Some(mut old) = self.pack.take() {
            old.destroy();
        }
        let Some(pack) = pack else {
            return Ok(());
        };
        let frames = self
            .ring
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no frames to build a pack for"))?;
        let setup = Setup {
            device: &*self.device,
            frames,
            depth_format: self.swapchain.depth_format,
            max_samplers: self.max_stage_samplers,
            max_attachments: self.max_color_attachments,
            independent_blend: self.independent_blend,
            code: P::pack_shader,
        };
        let (mut gpu, inits) = PackGpu::<P::B>::new(&setup, pack)?;
        if let Err(e) = gpu.resize(self.swapchain.extent) {
            gpu.destroy();
            return Err(e);
        }
        for init in inits {
            self.queue_init(init);
        }
        if P::TRANSLATES_PACKS {
            P::translate_ahead(&self.device, gpu.pending_stages());
        }
        self.pack = Some(gpu);
        Ok(())
    }

    /// Builds the pack's pipelines for up to `budget` (one at least), and
    /// says how far they are; with every one built, the pack runs.
    ///
    /// # Errors
    ///
    /// A pipeline the driver refuses; the renderer is then without a pack.
    pub fn build_shader_pack(&mut self, budget: Duration) -> anyhow::Result<PackBuild> {
        let Some(pack) = self.pack.as_mut() else {
            return Ok(PackBuild { built: 0, total: 0 });
        };
        let was_ready = pack.ready();
        if let Err(e) = pack.build(budget) {
            pack.destroy();
            self.pack = None;
            return Err(e);
        }
        let (built, total) = pack.built();
        if !was_ready && pack.ready() {
            melon_base::info!("Shader pack: {total} pipelines built");
        }
        Ok(PackBuild { built, total })
    }

    /// The clouds the pack drawing the world wants of vanilla's
    /// (`clouds=` in its shaders.properties); `None`: the player's.
    pub fn pack_clouds(&self) -> Option<melon_shaderpack::ir::Clouds> {
        self.pack_world()?.pack.clouds()
    }

    /// What the pack asks of block states, for the meshes (`None`: no
    /// pack, or one without `block.properties`).
    pub fn pack_blocks(&self) -> Option<Arc<melon_world::terrain::PackBlocks>> {
        self.pack.as_ref()?.pack_blocks()
    }

    /// The switches of the pack drawing the world (`vignette`,
    /// `underwaterOverlay`, ...); `None`: no pack draws it.
    pub fn pack_switches(&self) -> Option<melon_shaderpack::ir::Switches> {
        self.pack_world()?.switches()
    }

    /// The Iris features packs get on this device ([`prelude::iris_features`]).
    pub fn pack_features(&self) -> &'static [&'static str] {
        prelude::iris_features(self.device.features())
    }

    /// Whether a shader pack draws the world.
    pub fn pack_draws_world(&self) -> bool {
        self.pack_world().is_some()
    }

    /// What the shadow pass of the pack drawing the world sees, for an eye
    /// at `eye` and the sun at `sun_angle` (radians, 0 at noon), to cull
    /// what it draws with ([`crate::ShadowDraw`]). `None`: no shadow pass
    /// this frame.
    pub fn pack_shadow_culling(
        &self,
        eye: glam::DVec3,
        sun_angle: f32,
    ) -> Option<crate::ShadowCulling> {
        let pack = self.pack_world()?;
        let own = pack.own.as_ref()?;
        own.shadow_maps.as_ref()?;
        let g = own.gbuffers.as_ref()?;
        if g.programs_in(pack.dimension.1, gbuffers::SHADOW).is_empty() {
            return None;
        }
        let settings = &pack.pack.settings;
        let camera = shadow::ShadowCamera::new(settings, eye, sun_angle);
        let (reach, keep) = if pack.pack.property("shadow.culling") == Some("reversed") {
            shadow::reversed(settings)
        } else {
            (shadow::reach(settings), None)
        };
        Some(crate::ShadowCulling {
            view_proj: camera.culling(),
            reach,
            frustum: pack
                .switches()
                .is_none_or(|s| s.on(melon_shaderpack::ir::Switch::ShadowCulling)),
            keep,
        })
    }

    /// The dimension the pack draws ([`melon_shaderpack::dimension`]
    /// picks its programs); cheap when it stays the same.
    pub fn set_pack_dimension(&mut self, id: &str) {
        if let Some(pack) = &mut self.pack {
            pack.set_dimension(id);
        }
    }
}

//! The GPU side of post chains: their targets, pipelines and sets.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use image::RgbaImage;
use majestix_core::backend::{Backend, Device as _, Resource, View};
use majestix_core::desc::{
    Access, BindingKind, BufferDesc, BufferUsage, ColorMask, Extent, Factor, Filter, Format,
    LayoutEntry, Load, PassDesc, SamplerDesc, Store, TextureDesc, TextureUsage,
};
use melon_base::gfx::texture::{self, Uploader};
use melon_base::gfx::texture_update::PendingInit;

use super::config::{Config, ENTITY_OUTLINE, Input, MAIN, Pass};
use super::shader::Compiled;
use super::uniform::Std140;
use melon_base::gfx::pipeline::{Formats, PipelineDesc, added};
use miraculix::cast::Cast;

/// Most inputs a pass may have, and uniform blocks.
const MAX_INPUTS: usize = 16;
const MAX_BLOCKS: usize = 8;
/// The room each block has in the blocks' buffer.
const BLOCK_STRIDE: u64 = 256;

/// A pass drawing over what its target holds.
pub(crate) const DRAW: PassDesc<'static> = PassDesc {
    colors: &[(Load::Keep, Store::Keep)],
    depth: None,
};
/// A pass clearing its target to black first.
pub(crate) const CLEAR: PassDesc<'static> = PassDesc {
    colors: &[(Load::ClearColor([0.0; 4]), Store::Keep)],
    depth: None,
};

/// What a pass samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// A copy of the frame's image.
    MainColor,
    /// The shared depth buffer.
    MainDepth,
    /// `minecraft:entity_outline`.
    Outline,
    /// The chain's `n`th own target.
    Internal(usize),
    /// The chain's `n`th texture.
    Texture(usize),
}

/// What a pass draws into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dest {
    Main,
    Outline,
    Internal(usize),
}

pub(crate) struct GpuPass<B: Backend> {
    pub pipeline: B::Pipeline,
    /// Set 0: a texture per input.
    inputs_layout: Vec<LayoutEntry>,
    /// Set 2: `SamplerInfo`, then the JSON's blocks.
    blocks_layout: Vec<LayoutEntry>,
    /// Sets 0 and 2, made for the current targets; none before the first resize.
    pub sets: Option<[B::BindSet; 2]>,
    pub inputs: Vec<Source>,
    pub bilinear: Vec<bool>,
    pub output: Dest,
    /// The JSON's blocks, built once.
    blocks: Vec<Vec<u8>>,
    /// Where `SamplerInfo` and then `blocks` start in [`Post::blocks`].
    block_offset: u64,
}

/// A texture passes draw into, and its target.
pub(crate) struct Drawn<B: Backend> {
    pub texture: B::Texture,
    pub target: B::Target,
}

/// A target to clear: what draws into it, its texture and the colour.
pub(crate) type Clear<'a, B> = (
    &'a <B as Backend>::Target,
    <B as Backend>::Texture,
    [f32; 4],
);

struct Internal<B: Backend> {
    image: Option<Drawn<B>>,
    extent: Extent,
    clear: [f32; 4],
    /// Kept between runs of its chain: cleared only when made, resized or its chain stopped.
    persistent: bool,
    /// A persistent target whose chain stopped running (`closePersistentTargets`): cleared
    /// before the next run.
    stale: Cell<bool>,
}

struct EffectTexture<B: Backend> {
    texture: texture::Texture<B>,
    /// The size the JSON gives it, for `SamplerInfo`.
    width: u32,
    height: u32,
}

pub(crate) struct Chain<B: Backend> {
    pub config: Config,
    pub passes: Vec<GpuPass<B>>,
    internal: Vec<Internal<B>>,
    textures: Vec<EffectTexture<B>>,
    /// [`ChainSource::from_pack`].
    pub from_pack: bool,
}

/// A chain to build: its JSON, its shaders and its textures.
pub struct ChainSource<B: Backend> {
    pub id: String,
    pub config: Config,
    pub shaders: Vec<Compiled<B>>,
    /// `textures/effect/<location>.png` by the input's location.
    pub textures: HashMap<String, RgbaImage>,
    /// Whether a resource pack has the chain's JSON or one of its shaders, not only vanilla.
    pub from_pack: bool,
}

/// The device's part; given up in [`Post::destroy`], before the device goes.
struct Own<B: Backend> {
    device: B::Device,
    nearest: B::Sampler,
    linear: B::Sampler,
}

/// What is sized with the swapchain.
struct Screen<B: Backend> {
    /// What glowing entities draw into.
    outline: Option<Drawn<B>>,
    /// A copy of the frame's image, for the passes that read `main`.
    snapshot: Option<B::Texture>,
    /// The shared depth buffer, the swapchain's.
    depth: Option<B::Texture>,
    /// The frame's images as targets, by image index.
    main_targets: Vec<B::Target>,
    /// The blit's set: the outline, nearest.
    blit_set: Option<B::BindSet>,
}

impl<B: Backend> Default for Screen<B> {
    fn default() -> Self {
        Self {
            outline: None,
            snapshot: None,
            depth: None,
            main_targets: Vec::new(),
            blit_set: None,
        }
    }
}

/// What the chains and the entity outline share.
pub(crate) struct Post<B: Backend> {
    pub format: Format,
    own: Option<Own<B>>,
    pub chains: HashMap<String, Chain<B>>,
    pub extent: Extent,
    screen: Option<Screen<B>>,
    /// Every pass's `SamplerInfo` and blocks, rebuilt with the sets.
    blocks: Option<B::Buffer>,
    /// Their bytes, which the next frame running a chain writes while
    /// [`Self::blocks_dirty`].
    block_bytes: Vec<u8>,
    blocks_dirty: Cell<bool>,
    /// Draws the entity outline onto `main` in the scene's pass.
    blit: Option<B::Pipeline>,
    /// Whether `main` was drawn into since the snapshot was copied.
    pub main_dirty: Cell<bool>,
    /// The chains' own targets still hold nothing defined.
    pub needs_init: Cell<bool>,
    /// The chains the last frame ran, for [`Self::running`].
    last_running: RefCell<Vec<String>>,
}

impl<B: Backend> Chain<B> {
    /// The targets to clear before it runs: each one that isn't persistent (taken
    /// fresh for every run in vanilla), and the persistent ones its stopping left stale.
    pub(crate) fn run_clears(&self) -> Vec<Clear<'_, B>> {
        self.internal
            .iter()
            .filter(|t| !t.persistent || t.stale.replace(false))
            .filter_map(|t| t.image.as_ref().map(|i| (&i.target, i.texture, t.clear)))
            .collect()
    }
}

impl<B: Backend> Post<B> {
    /// The chains' samplers on `device`, for frames of `format`.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn new(device: &B::Device, format: Format) -> anyhow::Result<Self> {
        let sampler = |filter| {
            device.create_sampler(&SamplerDesc {
                mag: filter,
                min: filter,
                max_lod: 0.0,
                ..SamplerDesc::default()
            })
        };
        let nearest = sampler(Filter::Nearest)?;
        let linear = sampler(Filter::Linear).inspect_err(|_| device.retire_sampler(nearest))?;
        Ok(Self {
            format,
            own: Some(Own {
                device: device.clone(),
                nearest,
                linear,
            }),
            chains: HashMap::new(),
            extent: Extent::new(0, 0),
            screen: None,
            blocks: None,
            block_bytes: Vec::new(),
            blocks_dirty: Cell::new(false),
            blit: None,
            main_dirty: Cell::new(true),
            needs_init: Cell::new(false),
            last_running: RefCell::default(),
        })
    }

    /// Builds (or, with `None`, drops) the outline blit, for the scene's
    /// `formats`. One it replaces retires.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses.
    pub(crate) fn set_blit(
        &mut self,
        formats: Formats,
        compiled: Option<&Compiled<B>>,
    ) -> anyhow::Result<()> {
        let own = self
            .own
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("post effects destroyed"))?;
        if let Some(set) = self.screen.as_mut().and_then(|s| s.blit_set.take()) {
            own.device.retire_bind_set(set);
        }
        if let Some(pipeline) = self.blit.take() {
            own.device.retire_pipeline(pipeline);
        }
        let Some(compiled) = compiled else {
            return Ok(());
        };
        let desc = PipelineDesc::<B> {
            blend: Some(added(
                (Factor::SrcAlpha, Factor::OneMinusSrcAlpha),
                (Factor::Zero, Factor::One),
            )),
            mask: ColorMask::R | ColorMask::G | ColorMask::B,
            ..PipelineDesc::new(&*compiled.vertex, &*compiled.fragment, &[&texture::LAYOUT])
        };
        self.blit = Some(desc.create(&own.device, formats)?);
        self.make_blit_set()
    }

    /// The blit's set, once there is an outline to sample.
    fn make_blit_set(&mut self) -> anyhow::Result<()> {
        let (Some(own), Some(screen), Some(_)) = (&self.own, &mut self.screen, &self.blit) else {
            return Ok(());
        };
        let Some(outline) = &screen.outline else {
            return Ok(());
        };
        let set = own.device.create_bind_set(
            &texture::LAYOUT,
            &[(
                0,
                Resource::Sampled {
                    texture: outline.texture,
                    sampler: own.nearest,
                },
            )],
        )?;
        screen.blit_set = Some(set);
        Ok(())
    }

    /// The blit's pipeline and its set.
    pub(crate) fn blit(&self) -> Option<(B::Pipeline, &B::BindSet)> {
        let set = self.screen.as_ref()?.blit_set.as_ref()?;
        Some((self.blit?, set))
    }

    /// Whether any chain is loaded, which the depth buffer must allow for.
    pub(crate) fn is_active(&self) -> bool {
        !self.chains.is_empty()
    }

    /// Builds the chains of `sources`: those that failed, and the pixels of
    /// the textures the others sample, for the next frame to copy in.
    pub(crate) fn set_chains(
        &mut self,
        sources: Vec<ChainSource<B>>,
    ) -> (Vec<(String, anyhow::Error)>, Vec<PendingInit<B>>) {
        self.clear_chains();
        let Some(own) = &self.own else {
            let failed = sources
                .into_iter()
                .map(|s| (s.id, anyhow::anyhow!("post effects destroyed")))
                .collect();
            return (failed, Vec::new());
        };
        let mut failed = Vec::new();
        let mut inits = Vec::new();
        for source in sources {
            let id = source.id.clone();
            match build_chain(own, self.format, source) {
                Ok((chain, pixels)) => {
                    self.chains.insert(id, chain);
                    inits.extend(pixels);
                }
                Err(e) => failed.push((id, e)),
            }
        }
        if let Err(e) = self.bind_all() {
            melon_base::warn!("Post effects: {e:#}");
        }
        self.needs_init.set(true);
        (failed, inits)
    }

    /// The swapchain's size and images changed (or this is the first time):
    /// `mains` by image index, `depth` when the chains may sample it.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn resize(
        &mut self,
        extent: Extent,
        mains: &[B::Texture],
        depth: Option<B::Texture>,
    ) -> anyhow::Result<()> {
        self.release_sized();
        self.extent = extent;
        if !self.is_active() || extent.width == 0 || extent.height == 0 {
            return Ok(());
        }
        let own = self
            .own
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("post effects destroyed"))?;
        let device = &own.device;
        // Kept as it is made, so `release_sized` gives up what a failure leaves.
        let screen = self.screen.insert(Screen::default());
        screen.depth = depth;
        // Cleared before each outline pass, as `LevelRenderer` starts it from zero.
        screen.outline = Some(make_drawn(device, self.format, extent)?);
        screen.snapshot = Some(device.create_texture(&TextureDesc::d2(
            self.format,
            extent.width,
            extent.height,
            TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?);
        for &main in mains {
            let target = device.create_target(&[View::whole(main)], None)?;
            let prepared = device.prepare_pass(&target, &DRAW);
            screen.main_targets.push(target);
            prepared?;
        }
        self.make_blit_set()?;
        self.bind_all()?;
        self.needs_init.set(true);
        self.main_dirty.set(true);
        Ok(())
    }

    /// Makes every chain's own targets for the screen and the passes' sets and blocks.
    fn bind_all(&mut self) -> anyhow::Result<()> {
        let (Some(own), Some(screen)) = (&self.own, &self.screen) else {
            return Ok(());
        };
        let extent = self.extent;
        for chain in self.chains.values_mut() {
            for (internal, target) in chain.internal.iter_mut().zip(&chain.config.targets) {
                let size = Extent::new(
                    target.width.unwrap_or(extent.width),
                    target.height.unwrap_or(extent.height),
                );
                if internal.image.is_some() && internal.extent == size {
                    continue;
                }
                if let Some(drawn) = internal.image.take() {
                    retire_drawn(&own.device, drawn);
                }
                internal.image = Some(make_drawn(&own.device, self.format, size)?);
                internal.extent = size;
            }
        }
        // The sets name the targets and the blocks hold their sizes: new ones for all.
        for pass in self.chains.values_mut().flat_map(|c| c.passes.iter_mut()) {
            retire_sets(&own.device, pass);
        }
        if let Some(buffer) = self.blocks.take() {
            own.device.retire_buffer(buffer);
        }
        let mut bytes = Vec::new();
        for chain in self.chains.values_mut() {
            let sizes: Vec<Vec<(u32, u32)>> = chain
                .passes
                .iter()
                .map(|pass| pass_sizes(chain, pass, extent))
                .collect();
            for (pass, sizes) in chain.passes.iter_mut().zip(sizes) {
                pass.block_offset = bytes.len() as u64;
                for block in pass_blocks(pass, &sizes) {
                    let start = bytes.len();
                    bytes.extend_from_slice(&block);
                    bytes.resize(start + BLOCK_STRIDE.wrapping_as::<usize>(), 0);
                }
            }
        }
        self.blocks_dirty.set(false);
        if bytes.is_empty() {
            self.block_bytes = bytes;
            return Ok(());
        }
        let buffer = own.device.create_buffer(&BufferDesc::new(
            bytes.len() as u64,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))?;
        self.blocks = Some(buffer);
        self.block_bytes = bytes;
        self.blocks_dirty.set(true);
        for chain in self.chains.values_mut() {
            for i in 0..chain.passes.len() {
                let sets = make_sets(own, screen, chain, &chain.passes[i], buffer, extent)?;
                chain.passes[i].sets = Some(sets);
            }
        }
        Ok(())
    }

    /// The blocks' buffer and its bytes, once after they were rebuilt.
    pub(crate) fn take_blocks(&self) -> Option<(B::Buffer, &[u8])> {
        if !self.blocks_dirty.replace(false) {
            return None;
        }
        Some((self.blocks?, &self.block_bytes))
    }

    /// What a pass with output `dest` draws into: its target, its texture and how the
    /// texture is used between passes. `main` is the frame's image `image_index`.
    pub(crate) fn target<'a>(
        &'a self,
        chain: &'a Chain<B>,
        dest: Dest,
        main: (B::Texture, usize),
    ) -> Option<(&'a B::Target, B::Texture, Access)> {
        let screen = self.screen.as_ref()?;
        match dest {
            Dest::Main => Some((
                screen.main_targets.get(main.1)?,
                main.0,
                Access::COLOR_WRITE,
            )),
            Dest::Outline => {
                let outline = screen.outline.as_ref()?;
                Some((&outline.target, outline.texture, Access::SAMPLED_READ))
            }
            Dest::Internal(i) => {
                let drawn = chain.internal[i].image.as_ref()?;
                Some((&drawn.target, drawn.texture, Access::SAMPLED_READ))
            }
        }
    }

    /// The outline texture and its target, which the entity draw draws into.
    pub(crate) fn outline(&self) -> Option<(B::Texture, &B::Target)> {
        let outline = self.screen.as_ref()?.outline.as_ref()?;
        Some((outline.texture, &outline.target))
    }

    /// The copy of the frame's image the passes read `main` from.
    pub(crate) fn snapshot(&self) -> Option<B::Texture> {
        self.screen.as_ref()?.snapshot
    }

    /// Every own target of every chain and the outline, with their clear
    /// colours, for the clear after they are made.
    pub(crate) fn init_clears(&self) -> Vec<Clear<'_, B>> {
        let outline = self
            .screen
            .as_ref()
            .and_then(|s| s.outline.as_ref())
            .map(|o| (&o.target, o.texture, [0.0; 4]));
        self.chains
            .values()
            .flat_map(|c| c.internal.iter())
            .filter_map(|t| t.image.as_ref().map(|i| (&i.target, i.texture, t.clear)))
            .chain(outline)
            .collect()
    }

    /// Notes the chains this frame runs; the persistent targets of the ones that stopped go
    /// stale (`GameRenderer.preparePostEffects`).
    pub(crate) fn running(&self, ids: &[String]) {
        let mut last = self.last_running.borrow_mut();
        for id in last.iter().filter(|id| !ids.contains(id)) {
            if let Some(chain) = self.chains.get(id) {
                for target in chain.internal.iter().filter(|t| t.persistent) {
                    target.stale.set(true);
                }
            }
        }
        last.clone_from(&ids.to_vec());
    }

    /// Gives up what is sized with the swapchain, before its images and depth go.
    pub(crate) fn release_sized(&mut self) {
        let Some(own) = &self.own else {
            return;
        };
        let device = &own.device;
        for chain in self.chains.values_mut() {
            for pass in &mut chain.passes {
                retire_sets(device, pass);
            }
            for internal in &mut chain.internal {
                if let Some(drawn) = internal.image.take() {
                    retire_drawn(device, drawn);
                }
            }
        }
        if let Some(buffer) = self.blocks.take() {
            device.retire_buffer(buffer);
        }
        self.blocks_dirty.set(false);
        let Some(screen) = self.screen.take() else {
            return;
        };
        for target in screen.main_targets {
            device.retire_target(target);
        }
        if let Some(set) = screen.blit_set {
            device.retire_bind_set(set);
        }
        if let Some(snapshot) = screen.snapshot {
            device.retire_texture(snapshot);
        }
        if let Some(drawn) = screen.outline {
            retire_drawn(device, drawn);
        }
    }

    fn clear_chains(&mut self) {
        let chains = std::mem::take(&mut self.chains);
        if let Some(own) = &self.own {
            for chain in chains.into_values() {
                retire_chain(&own.device, chain);
            }
        }
    }

    /// Gives up everything: retired, so frames in flight keep what they read.
    pub(crate) fn destroy(&mut self) {
        self.clear_chains();
        self.release_sized();
        let Some(own) = self.own.take() else {
            return;
        };
        if let Some(blit) = self.blit.take() {
            own.device.retire_pipeline(blit);
        }
        own.device.retire_sampler(own.nearest);
        own.device.retire_sampler(own.linear);
    }
}

/// A chain with its textures and pipelines, and its textures' pixels;
/// what it made is retired when it fails.
fn build_chain<B: Backend>(
    own: &Own<B>,
    format: Format,
    source: ChainSource<B>,
) -> anyhow::Result<(Chain<B>, Vec<PendingInit<B>>)> {
    let ChainSource {
        config,
        shaders,
        textures,
        from_pack,
        ..
    } = source;
    let mut chain = Chain {
        internal: config
            .targets
            .iter()
            .map(|t| Internal {
                image: None,
                extent: Extent::new(0, 0),
                clear: t.clear,
                persistent: t.persistent,
                stale: Cell::new(false),
            })
            .collect(),
        textures: Vec::new(),
        passes: Vec::new(),
        config,
        from_pack,
    };
    let mut inits = Vec::new();
    match build_parts(own, format, &mut chain, &mut inits, (&shaders, &textures)) {
        Ok(()) => Ok((chain, inits)),
        Err(e) => {
            retire_chain(&own.device, chain);
            Err(e)
        }
    }
}

/// Each texture input of the chain's passes in order, then the passes.
fn build_parts<B: Backend>(
    own: &Own<B>,
    format: Format,
    chain: &mut Chain<B>,
    inits: &mut Vec<PendingInit<B>>,
    (shaders, textures): (&[Compiled<B>], &HashMap<String, RgbaImage>),
) -> anyhow::Result<()> {
    anyhow::ensure!(
        shaders.len() == chain.config.passes.len(),
        "a shader pair per pass"
    );
    let uploader = Uploader {
        device: &own.device,
        sampler: own.nearest,
        usage: TextureUsage::NONE,
    };
    for pass in &chain.config.passes {
        for input in &pass.inputs {
            let Input::Texture {
                location,
                width,
                height,
                ..
            } = input
            else {
                continue;
            };
            let missing;
            let pixels = if let Some(pixels) = textures.get(location) {
                pixels
            } else {
                missing = melon_assets::assets::missing_texture();
                &missing
            };
            let (texture, init) = uploader.image_2d(pixels)?;
            inits.push(init);
            chain.textures.push(EffectTexture {
                texture,
                width: *width,
                height: *height,
            });
        }
    }
    let mut texture_at = 0;
    for (index, compiled) in shaders.iter().enumerate() {
        let pass = &chain.config.passes[index];
        anyhow::ensure!(
            pass.inputs.len() <= MAX_INPUTS && pass.uniforms.len() <= MAX_BLOCKS,
            "a pass with too many inputs or blocks"
        );
        let (inputs, bilinear) = resolve_inputs(&chain.config, pass, &mut texture_at)?;
        let output = resolve_output(&chain.config, &pass.output)?;
        anyhow::ensure!(
            !inputs.iter().any(|input| match (input, output) {
                (Source::Internal(a), Dest::Internal(b)) => *a == b,
                (Source::Outline, Dest::Outline) => true,
                _ => false,
            }),
            "a pass reads the target it draws into"
        );
        let inputs_layout = entries(inputs.len(), BindingKind::SampledTexture);
        let blocks_layout = entries(pass.uniforms.len() + 1, BindingKind::Uniform);
        let sets: [&[LayoutEntry]; 3] = [
            &inputs_layout,
            &melon_base::gfx::ui::uniforms::LAYOUT,
            &blocks_layout,
        ];
        // A full-screen triangle, unblended.
        let pipeline = PipelineDesc::<B>::new(&*compiled.vertex, &*compiled.fragment, &sets)
            .create(
                &own.device,
                Formats {
                    color: format,
                    depth: None,
                    samples: 1,
                },
            )?;
        let blocks = pass
            .uniforms
            .iter()
            .map(|(_, members)| {
                let mut block = Std140::default();
                for member in members {
                    block.push(member);
                }
                block.finish()
            })
            .collect();
        chain.passes.push(GpuPass {
            pipeline,
            inputs_layout,
            blocks_layout,
            sets: None,
            inputs,
            bilinear,
            output,
            blocks,
            block_offset: 0,
        });
    }
    Ok(())
}

/// Bindings `0..count`, each of `kind`.
fn entries(count: usize, kind: BindingKind) -> Vec<LayoutEntry> {
    (0..count)
        .map(|binding| LayoutEntry {
            binding: binding.wrapping_as::<u32>(),
            kind,
        })
        .collect()
}

/// A colour texture passes draw into and sample, at `extent`, and its target.
fn make_drawn<B: Backend>(
    device: &B::Device,
    format: Format,
    extent: Extent,
) -> anyhow::Result<Drawn<B>> {
    let texture = device.create_texture(&TextureDesc::d2(
        format,
        extent.width,
        extent.height,
        TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED,
    ))?;
    let target = match device.create_target(&[View::whole(texture)], None) {
        Ok(target) => target,
        Err(e) => {
            device.retire_texture(texture);
            return Err(e.into());
        }
    };
    let drawn = Drawn { texture, target };
    match device
        .prepare_pass(&drawn.target, &DRAW)
        .and_then(|()| device.prepare_pass(&drawn.target, &CLEAR))
    {
        Ok(()) => Ok(drawn),
        Err(e) => {
            retire_drawn(device, drawn);
            Err(e.into())
        }
    }
}

/// The size of `OutSize`, then of each input of `pass`.
fn pass_sizes<B: Backend>(chain: &Chain<B>, pass: &GpuPass<B>, screen: Extent) -> Vec<(u32, u32)> {
    let internal = |i: usize| {
        let extent = chain.internal[i].extent;
        (extent.width, extent.height)
    };
    let out = match pass.output {
        Dest::Main | Dest::Outline => (screen.width, screen.height),
        Dest::Internal(i) => internal(i),
    };
    let inputs = pass.inputs.iter().map(|&source| match source {
        Source::MainColor | Source::MainDepth | Source::Outline => (screen.width, screen.height),
        Source::Internal(i) => internal(i),
        Source::Texture(i) => (chain.textures[i].width, chain.textures[i].height),
    });
    std::iter::once(out).chain(inputs).collect()
}

/// `SamplerInfo` from `sizes`, then the JSON's blocks, each cut to [`BLOCK_STRIDE`].
fn pass_blocks<B: Backend>(pass: &GpuPass<B>, sizes: &[(u32, u32)]) -> Vec<Vec<u8>> {
    let mut info = Std140::default();
    for &(w, h) in sizes {
        info.vec2(w.nearest_as::<f32>(), h.nearest_as::<f32>());
    }
    std::iter::once(info.finish())
        .chain(pass.blocks.iter().cloned())
        .map(|mut bytes| {
            bytes.truncate(BLOCK_STRIDE.wrapping_as::<usize>());
            bytes
        })
        .collect()
}

/// Sets 0 and 2 of `pass`: its inputs, then its blocks in `buffer`.
fn make_sets<B: Backend>(
    own: &Own<B>,
    screen: &Screen<B>,
    chain: &Chain<B>,
    pass: &GpuPass<B>,
    buffer: B::Buffer,
    extent: Extent,
) -> anyhow::Result<[B::BindSet; 2]> {
    let snapshot = screen
        .snapshot
        .ok_or_else(|| anyhow::anyhow!("no snapshot of the frame's image"))?;
    let outline = screen.outline.as_ref().map_or(snapshot, |o| o.texture);
    let samplers: Vec<(u32, Resource<B>)> = pass
        .inputs
        .iter()
        .zip(&pass.bilinear)
        .enumerate()
        .map(|(binding, (&source, &bilinear))| {
            let (texture, linear) = match source {
                Source::MainColor => (snapshot, bilinear),
                Source::MainDepth => screen.depth.map_or((snapshot, false), |d| (d, false)),
                Source::Outline => (outline, bilinear),
                Source::Internal(i) => (
                    chain.internal[i]
                        .image
                        .as_ref()
                        .map_or(snapshot, |d| d.texture),
                    bilinear,
                ),
                Source::Texture(i) => (chain.textures[i].texture.texture, bilinear),
            };
            let sampler = if linear { own.linear } else { own.nearest };
            (
                binding.wrapping_as::<u32>(),
                Resource::Sampled { texture, sampler },
            )
        })
        .collect();
    let sizes = pass_sizes(chain, pass, extent);
    let blocks: Vec<(u32, Resource<B>)> = pass_blocks(pass, &sizes)
        .iter()
        .enumerate()
        .map(|(binding, bytes)| {
            (
                binding.wrapping_as::<u32>(),
                Resource::Uniform {
                    buffer,
                    offset: pass.block_offset + binding as u64 * BLOCK_STRIDE,
                    size: bytes.len() as u64,
                },
            )
        })
        .collect();
    let sampler_set = own.device.create_bind_set(&pass.inputs_layout, &samplers)?;
    match own.device.create_bind_set(&pass.blocks_layout, &blocks) {
        Ok(block_set) => Ok([sampler_set, block_set]),
        Err(e) => {
            own.device.retire_bind_set(sampler_set);
            Err(e.into())
        }
    }
}

fn retire_sets<B: Backend>(device: &B::Device, pass: &mut GpuPass<B>) {
    for set in pass.sets.take().into_iter().flatten() {
        device.retire_bind_set(set);
    }
}

/// Retires a drawn texture and its target.
fn retire_drawn<B: Backend>(device: &B::Device, drawn: Drawn<B>) {
    device.retire_target(drawn.target);
    device.retire_texture(drawn.texture);
}

fn retire_chain<B: Backend>(device: &B::Device, chain: Chain<B>) {
    for internal in chain.internal {
        if let Some(drawn) = internal.image {
            retire_drawn(device, drawn);
        }
    }
    for mut pass in chain.passes {
        retire_sets(device, &mut pass);
        device.retire_pipeline(pass.pipeline);
    }
    for texture in chain.textures {
        texture.texture.retire(device);
    }
}

fn resolve_inputs(
    config: &Config,
    pass: &Pass,
    texture_at: &mut usize,
) -> anyhow::Result<(Vec<Source>, Vec<bool>)> {
    let mut sources = Vec::new();
    let mut bilinear = Vec::new();
    for input in &pass.inputs {
        let source = match input {
            Input::Texture { .. } => {
                let n = *texture_at;
                *texture_at += 1;
                Source::Texture(n)
            }
            Input::Target { target, depth, .. } => {
                if target == MAIN {
                    if *depth {
                        Source::MainDepth
                    } else {
                        Source::MainColor
                    }
                } else if target == ENTITY_OUTLINE {
                    anyhow::ensure!(!depth, "the outline has no depth to read");
                    Source::Outline
                } else {
                    anyhow::ensure!(!depth, "{target} has no depth to read");
                    Source::Internal(internal_index(config, target)?)
                }
            }
        };
        sources.push(source);
        bilinear.push(input.bilinear());
    }
    Ok((sources, bilinear))
}

fn resolve_output(config: &Config, target: &str) -> anyhow::Result<Dest> {
    Ok(if target == MAIN {
        Dest::Main
    } else if target == ENTITY_OUTLINE {
        Dest::Outline
    } else {
        Dest::Internal(internal_index(config, target)?)
    })
}

fn internal_index(config: &Config, name: &str) -> anyhow::Result<usize> {
    config
        .targets
        .iter()
        .position(|t| t.name == name)
        .ok_or_else(|| anyhow::anyhow!("unknown target {name}"))
}

//! The frame's own targets the terrain reads, each drawn in a pass of its
//! own before the scene's (vanilla `LevelTargetBundle`'s):
//!
//! - `sky`: Improved Fog's sky (`LevelRenderer.addSkyPass`), which the
//!   terrain's fog fades into and which is laid behind the terrain after
//!   it (`BLIT_SKY`);
//! - `clouds`: the clouds with their depth, drawn here whenever Improved
//!   Transparency is on (`addCloudsPass`): its stages take them as one
//!   translucent fragment per pixel (`blitClouds(stage)`, `pass::oit`), or,
//!   when the frame draws no stages, they are laid into the scene where
//!   vanilla draws them (`blit_clouds`). Improved Fog mixes them into that
//!   background (`CLOUDS_IN_FOG`);
//! - `water_mask`: the boat's water patch, the nearest depth per pixel
//!   (`executeWaterMask`), behind which the translucent terrain is dropped
//!   (`CHECK_WATER_MASK`).
//!
//! The sky and the clouds are made while their options are on and the
//! vanilla world draws, the mask once a boat shows one; all at the
//! frame's size, given back with the swapchain's targets and when no
//! world is shown. One set ([`LAYOUT`]) holds them, the white texture where
//! one isn't made: set 5 of the terrain's pipelines, set 0 of the blits.
//!
//! Costs: Improved Fog draws the sky once more into a target of the
//! scene's format (its draws are few: a disc, a fan, two quads, the stars
//! and a triangle) and lays it back with one full-screen triangle that
//! only shades where the depth is clear; the terrain reads one texel where
//! its fog fades into the background. Improved Transparency's clouds keep
//! their draw, into their own target with a depth of their own, and add a
//! full-screen blit per stage (three), or one where the frame draws no
//! stages. Memory: one image of the scene's format for the sky, one and a
//! depth image for the clouds, one R32F for the mask.

use majestix_core::backend::{
    Backend, Barrier, Device as _, InPass as _, Recording as _, Resource, View,
};
use majestix_core::desc::{
    Access, BindingKind, Extent, Format, LayoutEntry, Load, PassDesc, Priority, Store, TextureDesc,
    TextureUsage,
};
use melon_core::bits::{Bit as _, Bits};

use crate::query::Timer as _;
use crate::{ImprovedFog, RenderLayer, Renderer, SceneFrame, WorldDraw};

/// Set 5 of the terrain's pipelines and set 0 of the blits: the sky, the
/// clouds, their depth and the water mask, by binding.
pub(crate) const LAYOUT: [LayoutEntry; 4] = [
    LayoutEntry {
        binding: 0,
        kind: BindingKind::SampledTexture,
    },
    LayoutEntry {
        binding: 1,
        kind: BindingKind::SampledTexture,
    },
    LayoutEntry {
        binding: 2,
        kind: BindingKind::SampledTexture,
    },
    LayoutEntry {
        binding: 3,
        kind: BindingKind::SampledTexture,
    },
];

/// The water mask's format (vanilla `RenderPassLayouts.WATER_MASK`): the
/// patch's depth per pixel.
pub(crate) const WATER_MASK_FORMAT: Format = Format::R32Sfloat;

/// What the water mask is cleared to: behind everything (vanilla's -1).
const WATER_MASK_CLEAR: f32 = -1.0;

/// What may have touched a colour target of theirs, this frame or the last.
const COLOR_USES: Access = Access::COLOR_WRITE.with(Access::SAMPLED_READ);
/// The same of a depth buffer.
const DEPTH_USES: Access = Access::DEPTH_WRITE.with(Access::SAMPLED_READ);

melon_core::bits! {
    /// One of the frame's own targets the terrain reads.
    pub(crate) enum Input {
        /// Improved Fog's sky.
        Sky,
        /// The clouds and their depth (Improved Transparency).
        Clouds,
        /// The boat's water mask.
        WaterMask,
    }
}

/// `g.screen.z`: the bits `world.frag` reads (`SKY_IN_FOG`, `CLOUDS_IN_FOG`,
/// `WATER_MASK_DRAWN`), as a float.
#[must_use]
pub(crate) fn shader_bits(drawn: Bits<Input>) -> f32 {
    let word: u64 = Input::ALL
        .iter()
        .filter(|&&input| drawn.on(input))
        .map(|input| input.mask())
        .sum();
    f32::from(u8::try_from(word).unwrap_or(u8::MAX))
}

/// A colour image and the target that draws into it.
struct Image<B: Backend> {
    color: B::Texture,
    target: B::Target,
}

/// The clouds' image, their depth and the target over both.
struct Clouds<B: Backend> {
    color: B::Texture,
    depth: B::Texture,
    target: B::Target,
}

/// The frame's own targets, the set over them, and what this frame draws.
pub(crate) struct Inputs<B: Backend> {
    /// The frame's size and depth buffer the targets were made with.
    extent: Extent,
    depth: Option<B::Texture>,
    /// Drawn with the scene's pipelines: its format, over the scene's depth
    /// buffer (cleared, unkept).
    sky: Option<Image<B>>,
    clouds: Option<Clouds<B>>,
    water_mask: Option<Image<B>>,
    /// [`LAYOUT`] over them; made once the white texture is.
    set: Option<B::BindSet>,
    /// What this frame draws into them.
    pub(crate) drawn: Bits<Input>,
    /// The terrain's fog fades into the clouds drawn ([`ImprovedFog::SkyAndClouds`]).
    clouds_in_fog: bool,
}

impl<B: Backend> Inputs<B> {
    pub(crate) fn new() -> Self {
        Self {
            extent: Extent::new(0, 0),
            depth: None,
            sky: None,
            clouds: None,
            water_mask: None,
            set: None,
            drawn: Bits::NONE,
            clouds_in_fog: false,
        }
    }

    /// What the terrain reads of them (`g.screen.z`): the clouds only for
    /// Improved Fog.
    pub(crate) fn terrain_reads(&self) -> Bits<Input> {
        let mut reads = self.drawn;
        if !self.clouds_in_fog {
            reads.set(Input::Clouds, false);
        }
        reads
    }

    /// The set the terrain and the blits bind.
    pub(crate) fn set(&self) -> Option<&B::BindSet> {
        self.set.as_ref()
    }

    /// Retires every target; the set keeps the white texture.
    fn release_targets(&mut self, device: &B::Device) -> bool {
        let had = self.sky.is_some() || self.clouds.is_some() || self.water_mask.is_some();
        for image in [self.sky.take(), self.water_mask.take()]
            .into_iter()
            .flatten()
        {
            device.retire_target(image.target);
            device.retire_texture(image.color);
        }
        if let Some(clouds) = self.clouds.take() {
            device.retire_target(clouds.target);
            device.retire_texture(clouds.color);
            device.retire_texture(clouds.depth);
        }
        self.drawn = Bits::NONE;
        had
    }

    /// Retires the targets and the set: the frames in flight that read
    /// them keep them until they are done.
    pub(crate) fn release(&mut self, device: &B::Device) {
        self.release_targets(device);
        if let Some(set) = self.set.take() {
            device.retire_bind_set(set);
        }
    }

    /// [`LAYOUT`] over what is made, `white` (sampled with `sampler`) for
    /// what isn't; the old set retires.
    fn rebuild_set(
        &mut self,
        device: &B::Device,
        (white, sampler): (B::Texture, B::Sampler),
    ) -> anyhow::Result<()> {
        let or_white = |texture: Option<B::Texture>| Resource::Sampled {
            texture: texture.unwrap_or(white),
            sampler,
        };
        let resources = [
            (0, or_white(self.sky.as_ref().map(|i| i.color))),
            (1, or_white(self.clouds.as_ref().map(|c| c.color))),
            (2, or_white(self.clouds.as_ref().map(|c| c.depth))),
            (3, or_white(self.water_mask.as_ref().map(|i| i.color))),
        ];
        let set = device.create_bind_set(&LAYOUT, &resources)?;
        if let Some(old) = self.set.replace(set) {
            device.retire_bind_set(old);
        }
        Ok(())
    }
}

/// What [`Inputs::prepare`] makes the targets for.
pub(crate) struct Frame<B: Backend> {
    pub extent: Extent,
    /// The scene's colour format and depth buffer, with its format.
    pub color: Format,
    pub depth: (B::Texture, Format),
    /// The white texture and the sampler the set reads with.
    pub white: (B::Texture, B::Sampler),
}

impl<B: Backend> Inputs<B> {
    /// Makes the targets of `kept` that aren't, for `frame`, retires the
    /// others but the water mask (kept for the next boat while the frame's
    /// size stays), and notes `drawn` (within `kept`) as this frame's.
    ///
    /// # Errors
    ///
    /// Out of memory: nothing is drawn into them this frame.
    pub(crate) fn prepare(
        &mut self,
        device: &B::Device,
        frame: &Frame<B>,
        (kept, drawn): (Bits<Input>, Bits<Input>),
    ) -> anyhow::Result<()> {
        self.drawn = Bits::NONE;
        let mut changed = self.set.is_none();
        if self.extent != frame.extent || self.depth != Some(frame.depth.0) {
            changed |= self.release_targets(device);
            self.extent = frame.extent;
            self.depth = Some(frame.depth.0);
        }
        if !kept.on(Input::Sky)
            && let Some(sky) = self.sky.take()
        {
            device.retire_target(sky.target);
            device.retire_texture(sky.color);
            changed = true;
        }
        if !kept.on(Input::Clouds)
            && let Some(clouds) = self.clouds.take()
        {
            device.retire_target(clouds.target);
            device.retire_texture(clouds.color);
            device.retire_texture(clouds.depth);
            changed = true;
        }
        if kept.on(Input::Sky) && self.sky.is_none() {
            self.sky = Some(sky_image::<B>(device, frame)?);
            changed = true;
        }
        if kept.on(Input::Clouds) && self.clouds.is_none() {
            self.clouds = Some(clouds_images::<B>(device, frame)?);
            changed = true;
        }
        if kept.on(Input::WaterMask) && self.water_mask.is_none() {
            self.water_mask = Some(mask_image::<B>(device, frame.extent)?);
            changed = true;
        }
        if changed {
            self.rebuild_set(device, frame.white)?;
        }
        self.drawn = drawn;
        Ok(())
    }
}

/// A sampled colour image of `format` at `extent`, drawn into.
fn color_image<B: Backend>(
    device: &B::Device,
    format: Format,
    extent: Extent,
) -> anyhow::Result<B::Texture> {
    Ok(device.create_texture(&TextureDesc {
        // Read every frame it is drawn.
        priority: Priority::High,
        ..TextureDesc::d2(
            format,
            extent.width,
            extent.height,
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED,
        )
    })?)
}

/// The sky's pass: its colour kept, the scene's depth cleared and left.
fn sky_pass(clear: [f32; 4]) -> ((Load, Store), (Load, Store)) {
    (
        (Load::ClearColor(clear), Store::Keep),
        (Load::ClearDepth(crate::frame::DEPTH_CLEAR), Store::DontCare),
    )
}

/// The clouds' pass: both cleared (nothing, the far plane) and kept.
const CLOUDS_PASS: ((Load, Store), (Load, Store)) = (
    (Load::ClearColor([0.0; 4]), Store::Keep),
    (Load::ClearDepth(crate::frame::DEPTH_CLEAR), Store::Keep),
);

/// The water mask's pass: cleared behind everything, kept.
const MASK_PASS: (Load, Store) = (Load::ClearColor([WATER_MASK_CLEAR; 4]), Store::Keep);

/// The sky's image, over the scene's depth buffer.
fn sky_image<B: Backend>(device: &B::Device, frame: &Frame<B>) -> anyhow::Result<Image<B>> {
    let color = color_image::<B>(device, frame.color, frame.extent)?;
    let target = device.create_target(&[View::whole(color)], Some(View::whole(frame.depth.0)));
    let target = match target {
        Ok(target) => target,
        Err(e) => {
            device.retire_texture(color);
            return Err(e.into());
        }
    };
    let (color_ops, depth_ops) = sky_pass([0.0; 4]);
    device.prepare_pass(
        &target,
        &PassDesc {
            colors: &[color_ops],
            depth: Some(depth_ops),
        },
    )?;
    Ok(Image { color, target })
}

/// The clouds' image and a depth buffer of their own.
fn clouds_images<B: Backend>(device: &B::Device, frame: &Frame<B>) -> anyhow::Result<Clouds<B>> {
    let color = color_image::<B>(device, frame.color, frame.extent)?;
    let depth = crate::pass::depth_texture::<B>(device, frame.depth.1, frame.extent, true);
    let depth = match depth {
        Ok(depth) => depth,
        Err(e) => {
            device.retire_texture(color);
            return Err(e);
        }
    };
    let target = match device.create_target(&[View::whole(color)], Some(View::whole(depth))) {
        Ok(target) => target,
        Err(e) => {
            device.retire_texture(color);
            device.retire_texture(depth);
            return Err(e.into());
        }
    };
    let (color_ops, depth_ops) = CLOUDS_PASS;
    device.prepare_pass(
        &target,
        &PassDesc {
            colors: &[color_ops],
            depth: Some(depth_ops),
        },
    )?;
    Ok(Clouds {
        color,
        depth,
        target,
    })
}

/// The water mask's image.
fn mask_image<B: Backend>(device: &B::Device, extent: Extent) -> anyhow::Result<Image<B>> {
    let color = color_image::<B>(device, WATER_MASK_FORMAT, extent)?;
    let target = match device.create_target(&[View::whole(color)], None) {
        Ok(target) => target,
        Err(e) => {
            device.retire_texture(color);
            return Err(e.into());
        }
    };
    device.prepare_pass(
        &target,
        &PassDesc {
            colors: &[MASK_PASS],
            depth: None,
        },
    )?;
    Ok(Image { color, target })
}

impl<P: crate::Platform> Renderer<P> {
    /// Which targets `scene` keeps and which it draws into, as far as the
    /// device lets: none but for the vanilla world (no pack drawing it, no
    /// frame kept).
    fn wanted_inputs(&self, scene: Option<&SceneFrame>) -> (Bits<Input>, Bits<Input>) {
        let Some(scene) = scene.filter(|s| s.world.is_some()) else {
            return (Bits::NONE, Bits::NONE);
        };
        if self.pack_world().is_some() || self.frozen().is_some() {
            return (Bits::NONE, Bits::NONE);
        }
        let mut kept = Bits::NONE;
        kept.set(Input::Sky, scene.improved_fog != ImprovedFog::Off);
        // Vanilla's clouds target is Improved Transparency's
        // (`LevelRenderer.addCloudsPass`).
        kept.set(
            Input::Clouds,
            (scene.improved_fog == ImprovedFog::SkyAndClouds || self.wants_oit(Some(scene)))
                && self.clouds_depth_sampled(),
        );
        let mask = self.pipelines.water_mask.is_some()
            && scene
                .entities
                .iter()
                .any(|e| e.layer == RenderLayer::WaterMask);
        let mut drawn = kept;
        // Vanilla clears the sky's target to the fog's colour when there is
        // no sky to draw, which the terrain fades into as without it.
        drawn.set(
            Input::Sky,
            kept.on(Input::Sky)
                && scene
                    .sky
                    .as_ref()
                    .is_some_and(|sky| !sky.celestials.is_empty() || sky.occluder.is_some()),
        );
        drawn.set(
            Input::Clouds,
            kept.on(Input::Clouds) && scene.clouds.is_some(),
        );
        drawn.set(Input::WaterMask, mask);
        kept.set(Input::WaterMask, mask);
        (kept, drawn)
    }

    /// Whether the clouds' depth can be made and sampled.
    fn clouds_depth_sampled(&self) -> bool {
        use majestix_core::backend::Device as _;
        self.device.supports(
            self.swapchain.depth_format,
            TextureUsage::DEPTH_TARGET | TextureUsage::SAMPLED,
        )
    }

    /// The targets `frame` draws into made, before its uniforms are
    /// written: they say what the terrain reads.
    pub(crate) fn prepare_inputs(&mut self, frame: &crate::Frame<'_>) {
        let (kept, drawn) = self.wanted_inputs(frame.scene);
        self.inputs.clouds_in_fog = frame
            .scene
            .is_some_and(|s| s.improved_fog == ImprovedFog::SkyAndClouds);
        let Some(depth) = self.world_depth() else {
            self.inputs.drawn = Bits::NONE;
            return;
        };
        let white = self
            .memory
            .textures
            .list
            .get(self.memory.textures.white.0)
            .map(|t| t.texture);
        let Some(white) = white else {
            self.inputs.drawn = Bits::NONE;
            return;
        };
        let inputs_frame = Frame {
            extent: self.world_extent(),
            color: self.swapchain.format,
            depth: (depth, self.swapchain.depth_format),
            white: (white, self.memory.textures.nearest_sampler),
        };
        let made = self
            .inputs
            .prepare(&self.device, &inputs_frame, (kept, drawn));
        if let Err(e) = made {
            melon_base::warn!("renderer: the sky, clouds or water mask target: {e:#}");
            self.inputs.release_targets(&self.device);
        }
    }

    /// Gives the targets back, the set over the white texture kept.
    pub(crate) fn release_inputs(&mut self) {
        if self.inputs.release_targets(&self.device) {
            let white = self
                .memory
                .textures
                .list
                .get(self.memory.textures.white.0)
                .map(|t| (t.texture, self.memory.textures.nearest_sampler));
            if let Some(white) = white
                && let Err(e) = self.inputs.rebuild_set(&self.device, white)
            {
                melon_base::warn!("renderer: the terrain's input set: {e:#}");
            }
        }
    }

    /// The set over the white texture alone, once it is loaded.
    pub(crate) fn create_inputs_set(&mut self) -> anyhow::Result<()> {
        let white = self
            .memory
            .textures
            .list
            .get(self.memory.textures.white.0)
            .map(|t| (t.texture, self.memory.textures.nearest_sampler))
            .ok_or_else(|| anyhow::anyhow!("no white texture"))?;
        self.inputs.rebuild_set(&self.device, white)
    }

    /// What `scene` draws into the frame's own targets, before the scene's
    /// pass: the water mask, the sky, the clouds (`LevelRenderer`'s
    /// `executeWaterMask`, `addSkyPass`, `addCloudsPass`).
    pub(crate) fn record_inputs(&self, rec: &mut crate::RecOf<'_, P>, scene: &SceneFrame) {
        let Some(world) = &scene.world else {
            return;
        };
        let drawn = self.inputs.drawn;
        if drawn.on(Input::WaterMask)
            && let Some(mask) = &self.inputs.water_mask
        {
            self.record_water_mask(rec, mask, (scene, world));
        }
        if drawn.on(Input::Sky)
            && let (Some(sky), Some(image), Some(depth)) =
                (&scene.sky, &self.inputs.sky, self.world_depth())
        {
            self.gpu_timer.pass(rec, "sky_target");
            rec.barrier(&[
                Barrier::discard(image.color, COLOR_USES, Access::COLOR_WRITE),
                Barrier::discard(depth, DEPTH_USES, Access::DEPTH_WRITE),
            ]);
            let (color, depth_ops) = sky_pass(world.fog.color);
            let desc = PassDesc {
                colors: &[color],
                depth: Some(depth_ops),
            };
            {
                let mut ip = rec.begin_pass(&image.target, &desc);
                self.recording.forget_all();
                self.recording.layer.set(RenderLayer::Sky);
                self.set_full_view(&mut ip);
                self.record_sky(&mut ip, sky, Some(world));
                ip.end();
            }
            rec.barrier(&[Barrier::texture(
                image.color,
                Access::COLOR_WRITE,
                Access::SAMPLED_READ,
            )]);
            self.gpu_timer.mark(rec, "sky_target");
        }
        if drawn.on(Input::Clouds)
            && let (Some(clouds), Some(images)) = (&scene.clouds, &self.inputs.clouds)
        {
            self.gpu_timer.pass(rec, "clouds_target");
            rec.barrier(&[
                Barrier::discard(images.color, COLOR_USES, Access::COLOR_WRITE),
                Barrier::discard(images.depth, DEPTH_USES, Access::DEPTH_WRITE),
            ]);
            let (color, depth) = CLOUDS_PASS;
            let desc = PassDesc {
                colors: &[color],
                depth: Some(depth),
            };
            {
                let mut ip = rec.begin_pass(&images.target, &desc);
                self.recording.forget_all();
                self.recording.layer.set(RenderLayer::Atmosphere);
                self.set_full_view(&mut ip);
                let view_proj = self.world_view_projection(world, RenderLayer::Atmosphere);
                self.draw_clouds(&mut ip, clouds, world, view_proj);
                ip.end();
            }
            rec.barrier(&[
                Barrier::texture(images.color, Access::COLOR_WRITE, Access::SAMPLED_READ),
                Barrier::texture(images.depth, Access::DEPTH_WRITE, Access::SAMPLED_READ),
            ]);
            self.gpu_timer.mark(rec, "clouds_target");
        }
    }

    /// The boat patches' depth into the water mask (vanilla
    /// `executeWaterMask`: no depth test, blended `MAX`).
    fn record_water_mask(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        mask: &Image<P::B>,
        (scene, world): (&SceneFrame, &WorldDraw),
    ) {
        self.gpu_timer.pass(rec, "water_mask");
        rec.barrier(&[Barrier::discard(
            mask.color,
            COLOR_USES,
            Access::COLOR_WRITE,
        )]);
        let desc = PassDesc {
            colors: &[MASK_PASS],
            depth: None,
        };
        {
            let mut ip = rec.begin_pass(&mask.target, &desc);
            self.recording.forget_all();
            self.recording.layer.set(RenderLayer::WaterMask);
            self.set_full_view(&mut ip);
            self.record_overlays(&mut ip, scene, world, RenderLayer::WaterMask);
            ip.end();
        }
        rec.barrier(&[Barrier::texture(
            mask.color,
            Access::COLOR_WRITE,
            Access::SAMPLED_READ,
        )]);
        self.gpu_timer.mark(rec, "water_mask");
    }

    /// Improved Fog's sky laid behind the opaque terrain, where the depth
    /// is still clear (vanilla `LevelRenderer.blitSky`).
    pub(crate) fn blit_sky(&self, ip: &mut crate::PassOf<'_, '_, P>) {
        self.blit_input(ip, self.pipes().blit_sky, true);
    }

    /// The clouds' target laid into the scene at their depth (vanilla
    /// `blitClouds`).
    pub(crate) fn blit_clouds(&self, ip: &mut crate::PassOf<'_, '_, P>) {
        self.blit_input(ip, self.pipes().blit_clouds, false);
    }

    /// A full-screen triangle through `pipeline` over the inputs' set;
    /// `at_clear`: at the cleared depth, as the sky is drawn.
    fn blit_input(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        pipeline: crate::PipeOf<P>,
        at_clear: bool,
    ) {
        use majestix_core::backend::Commands;
        let Some(set) = self.inputs.set() else {
            return;
        };
        if at_clear {
            let clear = self.depth_clear();
            let extent = self.world_extent();
            Commands::set_viewport(
                ip,
                &majestix_core::desc::Viewport {
                    min_depth: clear,
                    max_depth: clear,
                    ..majestix_core::desc::Viewport::whole(extent.width, extent.height)
                },
            );
        }
        ip.bind_pipeline(pipeline);
        self.recording.forget_pushes();
        ip.bind_set(0, set, &[]);
        ip.draw(3, 1, 0, 0);
        if at_clear {
            self.set_full_view(ip);
        }
    }

    /// Whether `pipeline` reads the inputs' set (set 5): vanilla's terrain.
    pub(crate) fn reads_inputs(&self, pipeline: crate::PipeOf<P>) -> bool {
        // Of the pass that is open, as `pipeline` is.
        let p = self.pipes();
        [p.solid, p.terrain[0], p.terrain[1], p.translucent_terrain].contains(&pipeline)
            || p.translucent_terrain_indirect == Some(pipeline)
            || p.translucent_compact == Some(pipeline)
            || p.oit.as_ref().is_some_and(|oit| oit.reads_inputs(pipeline))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `g.screen.z` holds the bits `world.frag` tests: the sky 1, the
    /// clouds 2, the water mask 4.
    #[test]
    fn the_shaders_bits_match_world_frag() {
        assert_eq!(shader_bits(Bits::NONE), 0.0);
        let one = |input| {
            let mut bits = Bits::NONE;
            bits.set(input, true);
            shader_bits(bits)
        };
        assert_eq!(one(Input::Sky), 1.0);
        assert_eq!(one(Input::Clouds), 2.0);
        assert_eq!(one(Input::WaterMask), 4.0);
        let mut all = Bits::NONE;
        for &input in Input::ALL {
            all.set(input, true);
        }
        assert_eq!(shader_bits(all), 7.0);
    }

    /// Improved Fog's modes from vanilla's two options.
    #[test]
    fn the_options_pick_the_mode() {
        assert_eq!(ImprovedFog::of(false, true), ImprovedFog::Off);
        assert_eq!(ImprovedFog::of(true, false), ImprovedFog::Sky);
        assert_eq!(ImprovedFog::of(true, true), ImprovedFog::SkyAndClouds);
    }
}

//! Improved Transparency: vanilla 26.4's order-independent transparency
//! by depth bins (`LevelRenderer.executeOit`, `RenderPassLayouts.OIT`).
//!
//! The translucent terrain, the blended particles and model particles and
//! the weather are drawn three times over the scene's depth, tested and
//! left as it is, each time into targets of their own instead of blended
//! into the scene far to near:
//!
//! 1. the depth bounds (`DEPTH_BOUNDS`): per pixel the nearest and furthest
//!    translucent fragment and the nearest fully opaque one, blended `MAX`;
//! 2. the transmittance (`TRANSMITTANCE`): first that opaque fragment's
//!    depth into the scene's (`OIT_DEPTH_BOUNDS_CULL`), so this stage and
//!    the next skip what lies behind it; then each fragment's absorbance
//!    added into eight depth bins between the bounds, the far one pulled in
//!    to the opaque fragment, the nearest ten blocks over six of them;
//! 3. the colour (`ACCUMULATE`): each fragment premultiplied and weighed by
//!    what the bins say lies in front of it, added;
//!
//! then laid over the scene with the coverage the bins give
//! (`OIT_COMPOSITE`), at the nearest bound's depth. Vanilla draws the
//! stages as subpasses of one render pass and reads the targets as its
//! inputs; here each is a pass of its own and the shaders fetch the targets
//! per pixel (`oit.glsl`). Vanilla keeps the culled bounds in a target of
//! their own (`BLIT_DEPTH_BOUNDS`, then the cull); the shaders here work
//! them out from the bounds where they read them, which saves an RGBA32F
//! image and two full-screen passes over it.
//!
//! The clouds, drawn into their own target first (`pass::inputs`), go
//! into every stage after the weather as one translucent fragment per pixel
//! at their depth (`blitClouds(stage)`). What vanilla also draws in the
//! stages, the translucent entities (`featureFrame.executeOit`), stays as
//! it was: blended into the scene before them. The translucent lines after
//! the terrain follow the composite.
//!
//! Costs: every translucent fragment is shaded three times (the first two
//! need only its alpha), plus two full-screen draws (the cull, the
//! composite) and the targets' clears; a frame with nothing to draw in
//! them goes without all of it. Memory: one RGBA32F and three
//! RGBA16F images at the frame's size (40 bytes a pixel, about 79 MiB at
//! 1920×1080, 316 MiB at 3840×2160), made while a world draws with the
//! option on.

use majestix_core::backend::{
    Backend, Barrier, Commands as _, Device as _, InPass as _, Recording as _, Resource, View,
};
use majestix_core::desc::{
    Access, Extent, Load, PassDesc, Priority, Store, TextureDesc, TextureUsage,
};

use crate::pass::inputs::Input;
use crate::pass::scene::{Into, ScenePass};
use crate::pipeline::oit::{BINS_FORMAT, CLOUDS_PUSH, DEPTH_BOUNDS_FORMAT, LAYOUT, OitStage};
use crate::pipeline::world::{FogInput, Mode};
use crate::query::Timer as _;
use crate::record::OitDraw;
use crate::{RenderLayer, Renderer, SceneFrame, SwapchainFlag, WorldDraw};

/// What the depth bounds are cleared to: no fragment, nearest, furthest or
/// opaque (vanilla's `DEPTH_BOUNDS_CLEAR_COLOR` starts the negated nearest
/// bound at `-FLT_MAX`; here it is the depth, see `oit.glsl`).
const DEPTH_BOUNDS_CLEAR: [f32; 4] = [0.0; 4];

/// What may have touched one of the targets, this frame or the last.
const COLOR_USES: Access = Access::COLOR_WRITE.with(Access::SAMPLED_READ);

/// What a pass does with an attachment.
type Ops = (Load, Store);

/// The scene's depth in every stage: kept, tested.
const DEPTH_KEPT: (Load, Store) = (Load::Keep, Store::Keep);

/// The bounds' pass: cleared, kept.
const BOUNDS_COLORS: [(Load, Store); 1] = [(Load::ClearColor(DEPTH_BOUNDS_CLEAR), Store::Keep)];
/// The transmittance's and the colour's: cleared to nothing, kept.
const BINS_COLORS: [(Load, Store); 2] = [(Load::ClearColor([0.0; 4]), Store::Keep); 2];

/// The images, and the targets over them with the scene's depth.
struct Images<B: Backend> {
    bounds: B::Texture,
    bins: [B::Texture; 2],
    accumulate: B::Texture,
    bounds_target: B::Target,
    bins_target: B::Target,
    accumulate_target: B::Target,
}

impl<B: Backend> Images<B> {
    /// By their binding in [`LAYOUT`].
    fn textures(&self) -> [B::Texture; 4] {
        [self.bounds, self.bins[0], self.bins[1], self.accumulate]
    }

    fn retire(self, device: &B::Device) {
        for texture in self.textures() {
            device.retire_texture(texture);
        }
        for target in [self.bounds_target, self.bins_target, self.accumulate_target] {
            device.retire_target(target);
        }
    }
}

/// Improved Transparency's targets and the set over them.
pub(crate) struct Oit<B: Backend> {
    /// The frame's size and depth buffer they were made with.
    extent: Extent,
    depth: Option<B::Texture>,
    images: Option<Images<B>>,
    /// [`LAYOUT`] over the images.
    set: Option<B::BindSet>,
    /// This frame draws the stages.
    pub(crate) active: bool,
    /// The option is on in a world: the stages read the scene's depth, so
    /// it is made sampled ([`SwapchainFlag::DepthSampled`]).
    pub(crate) wants_depth: bool,
}

impl<B: Backend> Oit<B> {
    pub(crate) fn new() -> Self {
        Self {
            extent: Extent::new(0, 0),
            depth: None,
            images: None,
            set: None,
            active: false,
            wants_depth: false,
        }
    }

    /// The set the stages and the full-screen passes read.
    pub(crate) fn set(&self) -> Option<&B::BindSet> {
        self.set.as_ref().filter(|_| self.active)
    }

    /// Retires the images and the set: the frames in flight that use them
    /// keep them until they are done.
    pub(crate) fn release(&mut self, device: &B::Device) {
        if let Some(images) = self.images.take() {
            images.retire(device);
        }
        if let Some(set) = self.set.take() {
            device.retire_bind_set(set);
        }
        self.active = false;
    }

    /// Makes the images for `extent` over `depth` unless they are, and the
    /// set over them, read with `sampler`.
    ///
    /// # Errors
    ///
    /// Out of memory: the frame goes without the stages.
    fn prepare(
        &mut self,
        device: &B::Device,
        (extent, depth): (Extent, B::Texture),
        sampler: B::Sampler,
    ) -> anyhow::Result<()> {
        if self.extent != extent || self.depth != Some(depth) {
            self.release(device);
            self.extent = extent;
            self.depth = Some(depth);
        }
        if self.images.is_none() {
            let images = make_images::<B>(device, extent, depth)?;
            let resources: Vec<(u32, Resource<B>)> = (0..)
                .zip(images.textures())
                .map(|(binding, texture)| (binding, Resource::Sampled { texture, sampler }))
                .collect();
            match device.create_bind_set(&LAYOUT, &resources) {
                Ok(set) => self.set = Some(set),
                Err(e) => {
                    images.retire(device);
                    return Err(e.into());
                }
            }
            self.images = Some(images);
            melon_base::info!(
                "renderer: Improved Transparency's targets made ({}x{})",
                extent.width,
                extent.height
            );
        }
        Ok(())
    }
}

/// A sampled image of `format` at `extent`, drawn into.
fn image<B: Backend>(
    device: &B::Device,
    format: majestix_core::desc::Format,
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

/// The images and their targets over `depth`, each pass prepared; what is
/// made retires again when something can't be.
fn make_images<B: Backend>(
    device: &B::Device,
    extent: Extent,
    depth: B::Texture,
) -> anyhow::Result<Images<B>> {
    let mut textures = Vec::with_capacity(4);
    let mut targets = Vec::with_capacity(3);
    let made = (|| -> anyhow::Result<()> {
        for format in [DEPTH_BOUNDS_FORMAT, BINS_FORMAT, BINS_FORMAT, BINS_FORMAT] {
            textures.push(image::<B>(device, format, extent)?);
        }
        let passes: [(&[B::Texture], &[Ops]); 3] = [
            (&textures[0..1], &BOUNDS_COLORS),
            (&textures[1..3], &BINS_COLORS),
            (&textures[3..4], &BINS_COLORS[..1]),
        ];
        for (images, colors) in passes {
            let views: Vec<View<B>> = images.iter().map(|&t| View::whole(t)).collect();
            let target = device.create_target(&views, Some(View::whole(depth)))?;
            targets.push(target);
            device.prepare_pass(
                targets.last().expect("just pushed"),
                &PassDesc {
                    colors,
                    depth: Some(DEPTH_KEPT),
                },
            )?;
        }
        Ok(())
    })();
    if let Err(e) = made {
        for target in targets {
            device.retire_target(target);
        }
        for texture in textures {
            device.retire_texture(texture);
        }
        return Err(e);
    }
    let [bounds, bins0, bins1, accumulate] = textures[..] else {
        unreachable!("four images made");
    };
    let mut targets = targets.into_iter();
    let (Some(bounds_target), Some(bins_target), Some(accumulate_target)) =
        (targets.next(), targets.next(), targets.next())
    else {
        unreachable!("three targets made");
    };
    Ok(Images {
        bounds,
        bins: [bins0, bins1],
        accumulate,
        bounds_target,
        bins_target,
        accumulate_target,
    })
}

impl RenderLayer {
    /// Improved Transparency draws its blended draws in the stages.
    pub(crate) const fn in_oit(self) -> bool {
        matches!(self, Self::Translucent | Self::Particles | Self::Atmosphere)
    }
}

/// Whether `scene` has anything the stages draw: translucent terrain in
/// view, blended particles or model particles, weather. Without, the frame
/// draws as it would with the option off, which is the same picture
/// without the stages' passes and the composite.
fn draws_translucent(scene: &SceneFrame) -> bool {
    let terrain = scene
        .world
        .as_ref()
        .is_some_and(|w| !w.translucent.is_empty());
    terrain
        || !scene.weather.is_empty()
        || scene.particles.iter().any(|p| p.translucent)
        || scene.entities.iter().any(|e| {
            e.layer == RenderLayer::Particles
                && e.blend == crate::Blending::Translucent
                && e.scroll.is_none()
        })
}

impl<P: crate::Platform> Renderer<P> {
    /// Whether `scene` draws the stages: the option on, the
    /// vanilla world shown (no pack, no kept frame), the pipelines made and
    /// the depth buffer kept between passes.
    pub(crate) fn wants_oit(&self, scene: Option<&SceneFrame>) -> bool {
        scene.is_some_and(|s| s.world.is_some() && s.oit)
            && self.pipelines.oit.is_some()
            && self.pack_world().is_none()
            && self.frozen().is_none()
            && self.world_depth().is_some()
            && self.swapchain.flags.on(SwapchainFlag::DepthSampled)
    }

    /// Before `frame` begins: the depth buffer made sampled again, or no
    /// longer, as the option is turned on or off in a world (a frame
    /// without one leaves it as it is). Where culling or a post chain
    /// samples it anyway, only the mark changes.
    pub(crate) fn sample_depth_for_oit(&mut self, frame: &crate::Frame<'_>) {
        let Some(scene) = frame.scene.filter(|s| s.world.is_some()) else {
            return;
        };
        let wants = scene.oit && self.pipelines.oit.is_some();
        if wants == self.oit.wants_depth {
            return;
        }
        self.oit.wants_depth = wants;
        let sampled = self.samples_depth();
        if sampled != self.swapchain.flags.on(SwapchainFlag::DepthSampled) {
            self.swapchain
                .flags
                .set(SwapchainFlag::DepthSampled, sampled);
            if let Err(e) = self.rebuild_targets_now() {
                melon_base::warn!("renderer: Improved Transparency's depth: {e:#}");
            }
        }
    }

    /// The targets made for `frame` if it draws the stages, given back if
    /// it doesn't; kept, the stages left out, while there is nothing
    /// translucent to draw.
    pub(crate) fn prepare_oit(&mut self, frame: &crate::Frame<'_>) {
        let Some(depth) = self.world_depth().filter(|_| self.wants_oit(frame.scene)) else {
            if self.oit.set.is_some() {
                self.oit.release(&self.device);
            }
            self.oit.active = false;
            return;
        };
        let sampler = self.memory.textures.nearest_sampler;
        let at = (self.world_extent(), depth);
        match self.oit.prepare(&self.device, at, sampler) {
            Ok(()) => self.oit.active = frame.scene.is_some_and(draws_translucent),
            Err(e) => {
                melon_base::warn!("renderer: Improved Transparency's targets: {e:#}");
                self.oit.release(&self.device);
            }
        }
    }

    /// Gives the targets back (the swapchain's depth goes).
    pub(crate) fn release_oit(&mut self) {
        self.oit.release(&self.device);
    }

    /// The stages, the pass of `pass` ended and begun again after them,
    /// the composite and the translucent lines first in it. Before them, in
    /// that pass, what the stages leave of their layers: the cut-out
    /// particles, and the clouds where they have no target of their own.
    pub(crate) fn record_oit(
        &self,
        scene: &SceneFrame,
        world: &WorldDraw,
        pass: &mut ScenePass<'_, '_, P::B>,
    ) {
        let (Some(images), Some(set), Some(pipelines), Some(depth)) = (
            &self.oit.images,
            self.oit.set(),
            // The scene's: its composite draws into the scene.
            &self.scene_pipes().oit,
            self.world_depth(),
        ) else {
            return;
        };
        self.recording.oit.set(OitDraw::Around);
        for layer in [RenderLayer::Particles, RenderLayer::Atmosphere] {
            self.recording.layer.set(layer);
            self.record_layer(scene, layer, pass);
        }
        self.gpu_timer.close_pass_in(pass.in_pass());
        pass.end();
        self.resolve_scene_depth(pass);
        let rec = pass.recording();

        // The scene's depth left sampled by the pass (it keeps it).
        self.gpu_timer.pass(rec, "oit_bounds");
        rec.barrier(&[
            Barrier::discard(images.bounds, COLOR_USES, Access::COLOR_WRITE),
            Barrier::texture(depth, Access::SAMPLED_READ, Access::DEPTH_WRITE),
        ]);
        self.record_stage(
            rec,
            (scene, world),
            OitStage::DepthBounds,
            &images.bounds_target,
        );
        self.gpu_timer.mark(rec, "oit_bounds");

        self.gpu_timer.pass(rec, "oit_transmittance");
        rec.barrier(&[
            Barrier::texture(images.bounds, Access::COLOR_WRITE, Access::SAMPLED_READ),
            Barrier::discard(images.bins[0], COLOR_USES, Access::COLOR_WRITE),
            Barrier::discard(images.bins[1], COLOR_USES, Access::COLOR_WRITE),
            Barrier::texture(depth, Access::DEPTH_WRITE, Access::DEPTH_WRITE),
        ]);
        self.record_stage(
            rec,
            (scene, world),
            OitStage::Transmittance,
            &images.bins_target,
        );
        self.gpu_timer.mark(rec, "oit_transmittance");

        self.gpu_timer.pass(rec, "oit_accumulate");
        rec.barrier(&[
            Barrier::texture(images.bins[0], Access::COLOR_WRITE, Access::SAMPLED_READ),
            Barrier::texture(images.bins[1], Access::COLOR_WRITE, Access::SAMPLED_READ),
            Barrier::discard(images.accumulate, COLOR_USES, Access::COLOR_WRITE),
            Barrier::texture(depth, Access::DEPTH_WRITE, Access::DEPTH_WRITE),
        ]);
        self.record_stage(
            rec,
            (scene, world),
            OitStage::Accumulate,
            &images.accumulate_target,
        );
        rec.barrier(&[
            Barrier::texture(images.accumulate, Access::COLOR_WRITE, Access::SAMPLED_READ),
            // As the scene's pass left it, for the one that loads it again.
            Barrier::texture(depth, Access::DEPTH_WRITE, Access::SAMPLED_READ),
        ]);
        self.gpu_timer.mark(rec, "oit_accumulate");
        self.recording.oit.set(OitDraw::Off);

        self.record_composite((scene, world), pass, (set, pipelines.composite));
    }

    /// The fully opaque fragments' depth into the scene's
    /// (`OIT_DEPTH_BOUNDS_CULL`), first in the transmittance's pass.
    fn draw_cull(&self, ip: &mut crate::PassOf<'_, '_, P>) {
        let (Some(set), Some(pipelines)) = (self.oit.set(), &self.pipelines.oit) else {
            return;
        };
        ip.bind_pipeline(pipelines.cull);
        ip.bind_set(0, set, &[]);
        ip.draw(3, 1, 0, 0);
        self.recording.forget_all();
    }

    /// The scene's pass begun again, the stages' colour laid over it
    /// through `composite`, then the translucent lines after the terrain.
    fn record_composite(
        &self,
        (scene, world): (&SceneFrame, &WorldDraw),
        pass: &mut ScenePass<'_, '_, P::B>,
        (set, composite): (&crate::SetOf<P>, crate::PipeOf<P>),
    ) {
        let target = Into::Scene(self.scene_target(pass.image_index), [0.0; 4]);
        pass.begin(crate::PassStart::ResumeKeep, &target);
        self.recording.forget_all();
        self.set_full_view(pass.in_pass());
        self.gpu_timer.counted_pass(pass.in_pass(), "oit_composite");
        let ip = pass.in_pass();
        ip.bind_pipeline(composite);
        ip.bind_set(0, set, &[]);
        ip.draw(3, 1, 0, 0);
        self.gpu_timer.mark_in(ip, "oit_composite");
        self.recording.layer.set(RenderLayer::Translucent);
        let view_proj = self.world_view_projection(world, RenderLayer::Translucent);
        let fog = self.model_fog(world, RenderLayer::Translucent);
        self.draw_lines(
            pass.in_pass(),
            scene,
            world,
            (view_proj, fog),
            crate::LineStyle::TranslucentAfterTerrain,
        );
    }

    /// The clouds' target in `stage` (`LevelRenderer.blitClouds`): one
    /// translucent fragment per pixel at their depth, tested against the
    /// scene's.
    fn blit_clouds_in(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        world: &WorldDraw,
        stage: OitStage,
    ) {
        let (Some(inputs), Some(pipelines)) = (self.inputs.set(), &self.pipelines.oit) else {
            return;
        };
        ip.bind_pipeline(pipelines.clouds[stage.index()]);
        ip.bind_set(0, inputs, &[]);
        if stage != OitStage::DepthBounds
            && let Some(set) = self.oit.set()
        {
            ip.bind_set(1, set, &[]);
        }
        let terms = crate::memory::globals::world_depth_terms(world, self.aspect_ratio());
        ip.push_bytes(
            0,
            melon_base::gfx::pipeline::push_constant_bytes(&terms, CLOUDS_PUSH),
        );
        ip.draw(3, 1, 0, 0);
        self.recording.forget_all();
    }

    /// `stage`'s pass into `target`: the translucent terrain, the blended
    /// particles, the weather and the clouds through its pipelines.
    fn record_stage(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        (scene, world): (&SceneFrame, &WorldDraw),
        stage: OitStage,
        target: &crate::TargetOf<P>,
    ) {
        let colors: &[(Load, Store)] = match stage {
            OitStage::DepthBounds => &BOUNDS_COLORS,
            OitStage::Transmittance => &BINS_COLORS,
            OitStage::Accumulate => &BINS_COLORS[..1],
        };
        let desc = PassDesc {
            colors,
            depth: Some(DEPTH_KEPT),
        };
        let mut ip = rec.begin_pass(target, &desc);
        self.recording.forget_all();
        self.set_full_view(&mut ip);
        if stage == OitStage::Transmittance {
            self.draw_cull(&mut ip);
        }
        self.recording.oit.set(OitDraw::Stage(stage));

        self.recording.layer.set(RenderLayer::Translucent);
        let view_proj = self.world_view_projection(world, RenderLayer::Translucent);
        self.record_translucent_terrain(&mut ip, world, view_proj);

        self.recording.layer.set(RenderLayer::Particles);
        self.record_models(&mut ip, scene, world, RenderLayer::Particles);

        self.recording.layer.set(RenderLayer::Atmosphere);
        let view_proj = self.world_view_projection(world, RenderLayer::Atmosphere);
        for weather in &scene.weather {
            if self.bind_world_pass(&mut ip, weather.atlas, Mode::Weather) {
                self.draw_weather(
                    &mut ip,
                    weather,
                    view_proj * world.relative_to(weather.model, weather.origin),
                    &world.light([1.0, 1.0, 1.0, 1.0]).fogged(FogInput::Chunk),
                );
            }
        }
        if self.inputs.drawn.on(Input::Clouds) {
            self.blit_clouds_in(&mut ip, world, stage);
        }
        ip.end();
    }
}

#[cfg(test)]
mod tests {
    use super::draws_translucent;
    use crate::{ImprovedFog, ParticleDraw, ParticleMeshId, SceneFrame, TextureId};

    fn scene(particles: Vec<ParticleDraw>) -> SceneFrame {
        SceneFrame {
            sky: None,
            world: None,
            entities: Vec::new(),
            particles,
            clouds: None,
            weather: Vec::new(),
            lines: Vec::new(),
            glint_item: None,
            glint_armor: None,
            glowing: Vec::new(),
            post_effects: Vec::new(),
            shadow: None,
            improved_fog: ImprovedFog::Off,
            oit: true,
        }
    }

    fn particles(translucent: bool) -> ParticleDraw {
        ParticleDraw {
            mesh: ParticleMeshId(0),
            atlas: TextureId(0),
            origin: glam::IVec3::ZERO,
            translucent,
        }
    }

    #[test]
    fn only_a_scene_with_something_blended_draws_the_stages() {
        assert!(!draws_translucent(&scene(Vec::new())));
        assert!(!draws_translucent(&scene(vec![particles(false)])));
        assert!(draws_translucent(&scene(vec![
            particles(false),
            particles(true)
        ])));
    }
}

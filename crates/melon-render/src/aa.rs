//! Anti-aliasing: majestix-aa's techniques wired into the frame. While one
//! draws, the world goes into an image of its own, the technique resolves
//! it into the frame's main image, and the UI is drawn over that.
//! Temporal anti-aliasing moves the world's projection by a part of a pixel
//! each frame and finds where a pixel was a frame ago from its depth, so
//! the hand, whose depth is its own, is drawn after it, as it is.
//! Supersampling's image and depth buffer are larger than the window's;
//! everything the world draws with is sized by them, the UI by the window.
//! Multisampling's image and depth buffer have several samples a texel:
//! the scene's passes draw with pipelines made for as many
//! (`Renderer::pipes`), and whenever one of them leaves its depth to be
//! read, it is taken to the window's depth buffer of one sample, which is
//! what everything else reads and tests against. It leaves a frame alone
//! that runs post chains or is kept while a shader pack loads: those copy
//! the scene's image, which a multisampled one can't be.
//!
//! A shader pack that draws the world brings its own anti-aliasing: none
//! of these run on its frames.

use crate::Renderer;
use crate::pass::PassStart;
use crate::pass::scene::{DEPTH_USES, Into, ScenePass};
use crate::query::Timer as _;
use glam::{DVec3, Mat4};
use majestix_aa::{AaShaders, Encoding, Fxaa, Inputs, Msaa, Plan, Ssaa, Taa, Technique as _};
pub use majestix_aa::{Method, Quality, Samples};
use majestix_core::backend::{Backend, Barrier, Device as _, Recording as RecordingOf, View};
use majestix_core::desc::{
    Access, Extent, Format, Load, PassDesc, Priority, Store, TextureDesc, TextureUsage,
};
use std::cell::{Cell, RefCell};

/// The world's own image while a technique draws, and it with its depth
/// buffer as the scene's target.
pub(crate) struct Scene<B: Backend> {
    pub texture: B::Texture,
    pub target: B::Target,
    /// The image's size: the window's, or more while the scene is
    /// supersampled.
    pub extent: Extent,
    /// The target's depth buffer: the swapchain's, or one of the scene's
    /// own where its size isn't the window's.
    pub depth: B::Texture,
    /// `depth` is the scene's own, and goes with it.
    own_depth: bool,
    /// What a multisampled scene has beside: `texture` is then of several
    /// samples a texel, and `depth` the window's of one.
    pub many: Option<Many<B>>,
}

/// A multisampled scene's depth, which its target draws with, and where
/// that is taken to one sample a texel.
// TODO(aa): alpha to coverage for the cutout layers (leaves, grass): their
// edges are a `discard` inside a quad, which more samples don't smooth.
// TODO(aa): Improved Transparency's stages draw at one sample a texel and
// write their opaque fragments' depth into the buffer of one sample alone,
// so translucent edges stay as they are and what the scene's passes draw
// after the stages doesn't test against those fragments.
pub(crate) struct Many<B: Backend> {
    pub samples: u32,
    /// The depth buffer of the scene's target.
    pub depth: B::Texture,
    /// The depth buffer of one sample alone in a target.
    resolved: B::Target,
}

/// The pass that takes a multisampled depth to one sample: no colour,
/// every texel of the depth written.
const DEPTH_ALONE: PassDesc<'static> = PassDesc {
    colors: &[],
    depth: Some((Load::DontCare, Store::Keep)),
};

impl<B: Backend> Many<B> {
    /// A depth buffer of `samples` a texel beside `single`, the one of one
    /// sample it is taken to; both of `format` and `extent`.
    ///
    /// # Errors
    ///
    /// Out of memory. Nothing is left behind.
    pub(crate) fn new(
        device: &B::Device,
        (format, extent): (Format, Extent),
        single: B::Texture,
        samples: u32,
    ) -> anyhow::Result<Self> {
        let depth = device.create_texture(&TextureDesc {
            // Drawn into every frame: the last to page out.
            priority: Priority::High,
            ..TextureDesc::d2(
                format,
                extent.width,
                extent.height,
                TextureUsage::DEPTH_TARGET | TextureUsage::SAMPLED,
            )
            .multisampled(samples)
        })?;
        let resolved = device
            .create_target(&[], Some(View::whole(single)))
            .and_then(|target| {
                device.prepare_pass(&target, &DEPTH_ALONE)?;
                Ok(target)
            });
        match resolved {
            Ok(resolved) => Ok(Self {
                samples,
                depth,
                resolved,
            }),
            Err(e) => {
                device.retire_texture(depth);
                Err(e.into())
            }
        }
    }
}

/// A depth buffer for the scene, whether it is made for the scene alone,
/// and what a multisampled scene has beside it.
pub(crate) struct SceneDepth<B: Backend> {
    pub texture: B::Texture,
    pub own: bool,
    pub many: Option<Many<B>>,
}

/// What the scene is drawn as: what its technique is made for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Coded {
    pub color: Format,
    pub depth: Format,
    pub encoding: Encoding,
}

/// A frame's camera, as temporal anti-aliasing keeps it for the next.
#[derive(Clone, Copy)]
struct Camera {
    /// The world's view and projection, without jitter.
    view_projection: Mat4,
    /// The block the eye is in, which the view is relative to.
    block: DVec3,
}

/// A technique that draws.
enum Drawn<B: Backend> {
    Fxaa(Fxaa<B>),
    Ssaa(Ssaa<B>),
    Msaa(Msaa<B>),
    Taa(Taa<B>),
}

impl<B: Backend> Drawn<B> {
    fn prepare(&mut self, device: &B::Device, inputs: &Inputs<B>) -> anyhow::Result<()> {
        match self {
            Self::Fxaa(fxaa) => fxaa.prepare(device, inputs)?,
            Self::Ssaa(ssaa) => ssaa.prepare(device, inputs)?,
            Self::Msaa(msaa) => msaa.prepare(device, inputs)?,
            Self::Taa(taa) => taa.prepare(device, inputs)?,
        }
        Ok(())
    }

    fn resolve(&self, pass: &mut B::InPass<'_, '_>, inputs: &Inputs<B>) {
        match self {
            Self::Fxaa(fxaa) => fxaa.resolve(pass, inputs),
            Self::Ssaa(ssaa) => ssaa.resolve(pass, inputs),
            Self::Msaa(msaa) => msaa.resolve(pass, inputs),
            Self::Taa(taa) => taa.resolve(pass, inputs),
        }
    }

    /// What the technique draws for itself, between the world's passes
    /// and the one it resolves in.
    fn accumulate(&mut self, rec: &mut B::Recording<'_>, inputs: &Inputs<B>) {
        match self {
            Self::Fxaa(fxaa) => fxaa.accumulate(rec, inputs),
            Self::Ssaa(ssaa) => ssaa.accumulate(rec, inputs),
            Self::Msaa(msaa) => msaa.accumulate(rec, inputs),
            Self::Taa(taa) => taa.accumulate(rec, inputs),
        }
    }

    fn retire(self, device: &B::Device) {
        match self {
            Self::Fxaa(fxaa) => fxaa.retire(device),
            Self::Ssaa(ssaa) => ssaa.retire(device),
            Self::Msaa(msaa) => msaa.retire(device),
            Self::Taa(taa) => taa.retire(device),
        }
    }

    /// Whether it draws `method`: at whatever level, but multisampling,
    /// which is made for its samples.
    fn draws(&self, method: Method) -> bool {
        match (self, method) {
            (Self::Fxaa(_), Method::Fxaa(_))
            | (Self::Ssaa(_), Method::Ssaa(_))
            | (Self::Taa(_), Method::Taa(_)) => true,
            (Self::Msaa(msaa), Method::Msaa(samples)) => msaa.samples() == samples,
            (
                Self::Fxaa(_) | Self::Ssaa(_) | Self::Msaa(_) | Self::Taa(_),
                Method::Off | Method::Fxaa(_) | Method::Ssaa(_) | Method::Msaa(_) | Method::Taa(_),
            ) => false,
        }
    }
}

/// The technique asked for and what it draws with.
pub(crate) struct Aa<B: Backend> {
    wanted: Method,
    /// The technique, for the scene's format and encoding it was made with.
    /// Temporal anti-aliasing turns its kept images over as it records.
    technique: RefCell<Option<(Drawn<B>, Coded)>>,
    /// The world frames temporal anti-aliasing drew, which its jitter
    /// goes by.
    jittered: Cell<u64>,
    /// The last frame's camera, while temporal anti-aliasing drew it.
    before: Cell<Option<Camera>>,
    /// Sized with the swapchain; `None` while nothing draws.
    scene: Option<Scene<B>>,
}

impl<B: Backend> Aa<B> {
    pub(crate) const fn new() -> Self {
        Self {
            wanted: Method::Off,
            technique: RefCell::new(None),
            jittered: Cell::new(0),
            before: Cell::new(None),
            scene: None,
        }
    }

    pub(crate) const fn wanted(&self) -> Method {
        self.wanted
    }

    /// The world's image, while a technique draws.
    pub(crate) const fn scene(&self) -> Option<&Scene<B>> {
        self.scene.as_ref()
    }

    /// Asks for `method`. Whether what is sized with the swapchain has to
    /// be made again for it: FXAA's level alone takes hold at once.
    pub(crate) fn set(&mut self, method: Method) -> bool {
        let rebuild = match (method, self.wanted) {
            (Method::Fxaa(_), Method::Fxaa(_)) | (Method::Taa(_), Method::Taa(_)) => false,
            // The scene's size and images go by the samples.
            (
                Method::Off | Method::Fxaa(_) | Method::Ssaa(_) | Method::Msaa(_) | Method::Taa(_),
                _,
            ) => method != self.wanted,
        };
        self.wanted = method;
        self.level(method);
        rebuild
    }

    /// The technique there set to `method`'s level, where it is of its
    /// kind and has levels of its own.
    fn level(&mut self, method: Method) {
        match (method, self.technique.get_mut()) {
            (Method::Fxaa(quality), Some((Drawn::Fxaa(fxaa), ..))) => fxaa.set_quality(quality),
            (Method::Taa(quality), Some((Drawn::Taa(taa), ..))) => taa.set_quality(quality),
            (
                Method::Off | Method::Fxaa(_) | Method::Ssaa(_) | Method::Msaa(_) | Method::Taa(_),
                _,
            ) => {}
        }
    }

    /// Whether the method asked for finds where a pixel was from the
    /// depth buffer, which is then sampled.
    pub(crate) const fn reads_depth(&self) -> bool {
        match self.wanted {
            Method::Taa(_) => true,
            Method::Off | Method::Fxaa(_) | Method::Ssaa(_) | Method::Msaa(_) => false,
        }
    }

    /// Whether the scene there is multisampled.
    pub(crate) fn multisampled(&self) -> bool {
        self.scene.as_ref().is_some_and(|s| s.many.is_some())
    }

    /// Gives up what is sized with the swapchain.
    pub(crate) fn release(&mut self, device: &B::Device) {
        self.before.set(None);
        // The target retires its framebuffer as it drops.
        if let Some(scene) = self.scene.take() {
            device.retire_texture(scene.texture);
            if scene.own_depth {
                device.retire_texture(scene.depth);
            }
            if let Some(many) = scene.many {
                device.retire_texture(many.depth);
            }
        }
    }
}

impl<B: AaShaders> Aa<B> {
    /// Makes the technique of `method` for a scene drawn as `coded`,
    /// unless it is the one there. Whether `method` draws.
    fn technique(
        &mut self,
        device: &B::Device,
        method: Method,
        coded: Coded,
    ) -> anyhow::Result<bool> {
        let fits = self
            .technique
            .get_mut()
            .as_ref()
            .is_some_and(|(drawn, made_for)| drawn.draws(method) && *made_for == coded);
        if !fits {
            // It resolves in the frame's pass over the main image, which
            // has the depth buffer beside it.
            let format = majestix_aa::Target::with_depth(coded.color, coded.depth);
            let encoding = coded.encoding;
            let made = match method {
                Method::Off => return Ok(false),
                Method::Fxaa(quality) => Drawn::Fxaa(Fxaa::new(device, format, encoding, quality)?),
                Method::Ssaa(_) => Drawn::Ssaa(Ssaa::new(device, format, encoding)?),
                Method::Msaa(samples) => Drawn::Msaa(Msaa::new(
                    device,
                    format,
                    Some(coded.depth),
                    encoding,
                    samples,
                )?),
                Method::Taa(quality) => Drawn::Taa(Taa::new(device, format, encoding, quality)?),
            };
            if let Some((old, ..)) = self.technique.get_mut().replace((made, coded)) {
                old.retire(device);
            }
        }
        self.level(method);
        Ok(true)
    }

    /// The world's image for `plan` and the technique for it, when one
    /// draws; `target` makes the scene's target of the image and `depth`.
    /// The scene is drawn as `coded`.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver fails. Nothing is left behind,
    /// a depth buffer of the scene's own included.
    pub(crate) fn rebuild(
        &mut self,
        device: &B::Device,
        coded: Coded,
        (plan, depth): (&Plan, SceneDepth<B>),
        target: impl FnOnce(B::Texture) -> anyhow::Result<B::Target>,
    ) -> anyhow::Result<()> {
        self.release(device);
        let own = depth.own.then_some(depth.texture);
        let many = depth.many.as_ref().map(|many| many.depth);
        let made = self.make_scene(device, coded, (plan, depth), target);
        if made.is_err() {
            for texture in own.into_iter().chain(many) {
                device.retire_texture(texture);
            }
        }
        made
    }

    fn make_scene(
        &mut self,
        device: &B::Device,
        coded: Coded,
        (plan, depth): (&Plan, SceneDepth<B>),
        target: impl FnOnce(B::Texture) -> anyhow::Result<B::Target>,
    ) -> anyhow::Result<()> {
        let extent = plan.render;
        // A multisampled image's samples are fetched, and it is copied by
        // nothing.
        let usage = if depth.many.is_some() {
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED
        } else {
            anyhow::ensure!(
                device.can_filter(coded.color),
                "the scene's format {:?} doesn't sample linearly",
                coded.color
            );
            // Post chains, the kept frame and screenshots copy it as they
            // do the window's image.
            TextureUsage::COLOR_TARGET
                | TextureUsage::SAMPLED
                | TextureUsage::COPY_SRC
                | TextureUsage::COPY_DST
        };
        if !self.technique(device, plan.method, coded)? {
            anyhow::bail!("{:?} draws nothing", plan.method);
        }
        let samples = depth.many.as_ref().map_or(1, |many| many.samples);
        let texture = device.create_texture(&TextureDesc {
            // Drawn into and read every frame: the last to page out.
            priority: Priority::High,
            ..TextureDesc::d2(coded.color, extent.width, extent.height, usage).multisampled(samples)
        })?;
        let made = target(texture).and_then(|target| {
            let (drawn, ..) = self.technique.get_mut().as_mut().expect("made above");
            let mut inputs = Inputs::of(texture);
            inputs.depth = Some(depth.many.as_ref().map_or(depth.texture, |many| many.depth));
            drawn.prepare(device, &inputs)?;
            Ok(target)
        });
        match made {
            Ok(target) => {
                self.scene = Some(Scene {
                    texture,
                    target,
                    extent,
                    depth: depth.texture,
                    own_depth: depth.own,
                    many: depth.many,
                });
                Ok(())
            }
            Err(e) => {
                device.retire_texture(texture);
                Err(e)
            }
        }
    }
}

impl<P: crate::Platform> Renderer<P> {
    /// Anti-aliasing with `method` from the next frame on. A method that
    /// can't be set up is logged and the frame stays as it is drawn.
    pub fn set_antialiasing(&mut self, method: Method) {
        let rebuild = self.aa.set(method);
        let sampled = self.samples_depth();
        let resample = sampled != self.swapchain.flags.on(crate::SwapchainFlag::DepthSampled);
        if resample {
            self.swapchain
                .flags
                .set(crate::SwapchainFlag::DepthSampled, sampled);
        }
        if (rebuild || resample)
            && let Err(e) = self.rebuild_targets_now()
        {
            melon_base::warn!("renderer: anti-aliasing {method:?}: {e:#}");
        }
    }

    /// The method asked for.
    #[must_use]
    pub fn antialiasing(&self) -> Method {
        self.aa.wanted()
    }

    /// Whether anything samples the depth buffer after the world's passes:
    /// a post chain, the occlusion culling, Improved Transparency, or the
    /// anti-aliasing.
    pub(crate) fn samples_depth(&self) -> bool {
        self.post.is_active()
            || self.cull.occlusion.is_some()
            || self.oit.wants_depth
            || self.aa.reads_depth()
    }

    /// The size this frame's world is drawn at: the technique's image's
    /// while the world goes into it, else the window's.
    pub(crate) fn world_extent(&self) -> Extent {
        match self.aa.scene() {
            Some(scene) if self.recording.aa.get() => scene.extent,
            _ => self.swapchain.extent,
        }
    }

    /// The depth buffer of this frame's world, likewise, as what reads it
    /// and what draws beside the scene's passes takes it: of one sample a
    /// texel.
    pub(crate) fn world_depth(&self) -> Option<crate::TexOf<P>> {
        match self.aa.scene() {
            Some(scene) if self.recording.aa.get() => Some(scene.depth),
            _ => self.swapchain.depth,
        }
    }

    /// The depth buffer the scene's passes draw with: a multisampled
    /// scene's own, else [`Self::world_depth`].
    pub(crate) fn scene_pass_depth(&self) -> Option<crate::TexOf<P>> {
        match self.aa.scene() {
            Some(scene) if self.recording.aa.get() => {
                Some(scene.many.as_ref().map_or(scene.depth, |many| many.depth))
            }
            _ => self.swapchain.depth,
        }
    }

    /// After a pass over a multisampled scene ended and left its depth to
    /// be read: takes it to the depth buffer of one sample a texel, which
    /// is left to be sampled as the pass left its own. Nothing otherwise.
    pub(crate) fn resolve_scene_depth(&self, pass: &mut ScenePass<'_, '_, P::B>) {
        if !self.recording.aa.get() || !pass.kept() {
            return;
        }
        let technique = self.aa.technique.borrow();
        let (Some(scene), Some((Drawn::Msaa(msaa), _))) = (self.aa.scene(), technique.as_ref())
        else {
            return;
        };
        let Some(many) = &scene.many else {
            return;
        };
        let rec = pass.recording();
        let mut inputs = Inputs::of(scene.texture);
        inputs.depth = Some(many.depth);
        self.gpu_timer.pass(rec, "aa_depth");
        let written = Barrier::discard(scene.depth, DEPTH_USES, Access::DEPTH_WRITE);
        RecordingOf::barrier(rec, &[written]);
        {
            let mut ip = RecordingOf::begin_pass(rec, &many.resolved, &DEPTH_ALONE);
            Self::set_view(&mut ip, scene.extent);
            msaa.resolve_depth(&mut ip, &inputs);
        }
        let read = Barrier::texture(scene.depth, Access::DEPTH_WRITE, Access::SAMPLED_READ);
        RecordingOf::barrier(rec, &[read]);
        self.gpu_timer.mark(rec, "aa_depth");
        self.recording.forget_all();
    }

    /// The size and depth buffer of what the world is drawn into while a
    /// technique draws, whatever this frame does: what is sized once with
    /// the swapchain goes by them.
    pub(crate) fn scene_sized(&self) -> (Extent, Option<crate::TexOf<P>>) {
        match self.aa.scene() {
            Some(scene) => (scene.extent, Some(scene.depth)),
            None => (self.swapchain.extent, self.swapchain.depth),
        }
    }

    /// Whether this frame's world goes into the technique's image: a
    /// technique draws, there is a scene, and no shader pack draws it.
    /// Temporal anti-aliasing needs a world too, and none while a kept
    /// frame shows in its place.
    // TODO(shaderpack): FXAA as a pack's option (`MC_FXAA_LEVEL`), over the
    // pack's last image.
    pub(crate) fn aa_draws(&self, frame: &crate::Frame<'_>) -> bool {
        let scene = self.aa.scene().is_some() && self.pack_world().is_none();
        let world = frame.scene.is_some_and(|scene| scene.world.is_some());
        if self.aa.multisampled() {
            // A kept frame is copied from the scene's image, and shown in
            // its place.
            scene && frame.scene.is_some() && self.frozen().is_none() && !self.freezing()
        } else if self.aa.reads_depth() {
            scene && world && self.frozen().is_none()
        } else {
            scene && frame.scene.is_some()
        }
    }

    /// Before `frame` is prepared: whether its world goes into the
    /// technique's image, and by how much its projection is moved.
    pub(crate) fn begin_aa(&self, frame: &crate::Frame<'_>) {
        let draws = self.aa_draws(frame);
        self.recording.aa.set(draws);
        let jitter = if draws && self.aa.reads_depth() {
            Some(majestix_aa::jitter::offset(self.aa.jittered.get()))
        } else {
            // What the frames before left is of no use to the next.
            self.aa.before.set(None);
            None
        };
        self.recording.jitter.set(jitter);
    }

    /// Whether this frame's hand is left out of the world's passes: its
    /// depth says nothing of where it was, so it is drawn after temporal
    /// anti-aliasing, as it is.
    // TODO(parity): the hand then comes after the post chains and the
    // outline's blit, which vanilla draws over it.
    pub(crate) fn hand_after_aa(&self) -> bool {
        self.recording.aa.get() && self.aa.reads_depth()
    }

    /// `view_projection` moved by this frame's jitter.
    pub(crate) fn jittered(&self, view_projection: Mat4) -> Mat4 {
        let Some(jitter) = self.recording.jitter.get() else {
            return view_projection;
        };
        Mat4::from_cols_array_2d(&majestix_aa::jitter::jittered(
            view_projection.to_cols_array_2d(),
            jitter,
            self.world_extent(),
        ))
    }

    /// What the technique reads of this frame: the scene, its depth, and
    /// for temporal anti-aliasing where the world was a frame ago. The
    /// frame's camera is kept for the next.
    fn aa_inputs(&self, scene: &Scene<P::B>, frame: &crate::Frame<'_>) -> Inputs<P::B> {
        let mut inputs = Inputs::of(scene.texture);
        inputs.depth = Some(scene.many.as_ref().map_or(scene.depth, |many| many.depth));
        let world = frame.scene.and_then(|scene| scene.world.as_ref());
        let (true, Some(world)) = (self.aa.reads_depth(), world) else {
            return inputs;
        };
        inputs.jitter = self.recording.jitter.get().unwrap_or_default();
        let now = Camera {
            view_projection: self.world_view_projection_still(world, crate::RenderLayer::Entities),
            block: world.eye.floor(),
        };
        match self.aa.before.replace(Some(now)) {
            Some(before) => {
                // The view is relative to the eye's block.
                let moved = Mat4::from_translation((now.block - before.block).as_vec3());
                let reprojection = before.view_projection * moved * now.view_projection.inverse();
                inputs.reprojection = reprojection.to_cols_array_2d();
            }
            None => inputs.reset = true,
        }
        self.aa.jittered.set(self.aa.jittered.get().wrapping_add(1));
        inputs
    }

    /// Ends the world's passes and resolves its image into `main` (image
    /// `index`), in a pass over `main` that is left open for the UI; the
    /// hand into it too where the world's passes left it out.
    pub(crate) fn record_aa<'r, 'a>(
        &self,
        scene_pass: ScenePass<'r, 'a, P::B>,
        (main, index): (crate::TexOf<P>, usize),
        frame: &crate::Frame<'_>,
    ) -> ScenePass<'r, 'a, P::B> {
        let mut technique = self.aa.technique.borrow_mut();
        let (Some(scene), Some((drawn, ..))) = (self.aa.scene.as_ref(), technique.as_mut()) else {
            return scene_pass;
        };
        let hand = self.hand_after_aa();
        let inputs = self.aa_inputs(scene, frame);
        let rec = scene_pass.finish();
        // From here on the scene's target, size and depth are the window's
        // again, and nothing is jittered.
        self.recording.aa.set(false);
        self.recording.jitter.set(None);
        let read = Barrier::texture(scene.texture, Access::COLOR_WRITE, Access::SAMPLED_READ);
        RecordingOf::barrier(rec, &[read]);
        self.gpu_timer.pass(rec, "aa");
        drawn.accumulate(rec, &inputs);
        self.gpu_timer.mark(rec, "aa");
        let mut pass = ScenePass::new(rec, main, self.swapchain.depth, index);
        // The technique paints every pixel; the UI needs no depth.
        pass.begin(
            PassStart::Overwrite,
            &Into::Scene(&self.swapchain.targets[index], [0.0; 4]),
        );
        self.gpu_timer.pass_in(pass.in_pass(), "aa_resolve");
        self.set_full_view(pass.in_pass());
        drawn.resolve(pass.in_pass(), &inputs);
        self.gpu_timer.mark_in(pass.in_pass(), "aa_resolve");
        if let (true, Some(scene)) = (hand, frame.scene) {
            self.record_scene(scene, crate::record::scene::ScenePart::Hand, &mut pass);
        }
        pass
    }
}

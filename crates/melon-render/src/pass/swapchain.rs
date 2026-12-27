//! What is sized with the presenter's swapchain (views, depth buffer,
//! framebuffers), and the settings the presenter makes it with.

use super::PassStart;
use crate::Renderer;
use crate::SwapchainFlag;
use crate::output::PresentMode;
use crate::output::{Output as _, Pacing};
use majestix_core::backend::{Backend, Device as _, Presenter as PresenterOf, Texture as _, View};
use majestix_core::desc::{Extent, TextureUsage};

impl<B: majestix_core::backend::Backend> crate::Swapchain<B> {
    /// How the presenter is to show images.
    pub(crate) fn pacing(&self) -> Pacing {
        Pacing {
            vsync: self.flags.on(SwapchainFlag::Vsync),
            requested: self.requested,
        }
    }
}

/// The ways the scene's pass starts on a frame's image.
const STARTS: [PassStart; 6] = [
    PassStart::Clear,
    PassStart::Overwrite,
    PassStart::SceneSplit,
    PassStart::Resume,
    PassStart::ResumeKeep,
    PassStart::Over,
];

/// `color` and `depth` as a target, ready for `starts`.
fn scene_target<B: Backend>(
    device: &B::Device,
    color: B::Texture,
    depth: B::Texture,
    starts: &[PassStart],
) -> anyhow::Result<B::Target> {
    let target = device.create_target(&[View::whole(color)], Some(View::whole(depth)))?;
    crate::pass::scene::prepare::<B>(device, &target, starts)?;
    Ok(target)
}

impl<P: crate::Platform> Renderer<P> {
    /// The target the scene's passes begin on, for image `image_index`: the
    /// anti-aliasing's while the world is drawn into its image.
    pub(crate) fn scene_target(&self, image_index: usize) -> &crate::TargetOf<P> {
        match self.aa.scene() {
            // While the world is drawn, before the technique resolves it.
            Some(scene) if self.recording.aa.get() => &scene.target,
            _ => &self.swapchain.targets[image_index],
        }
    }

    /// The views, depth buffer, targets and what is sized with them,
    /// for `presenter`'s swapchain. The old ones retire: frames in flight
    /// keep drawing into them.
    pub(crate) fn rebuild_targets(
        &mut self,
        presenter: &<P::B as Backend>::Presenter,
    ) -> anyhow::Result<()> {
        let images = PresenterOf::textures(presenter);
        // None yet: the first acquire makes them.
        let Some(extent) = images.first().map(majestix_core::backend::Texture::extent) else {
            return Ok(());
        };
        if let Some(mode) = self.output.present_mode(presenter) {
            if let Some(asked) = self.swapchain.requested
                && asked != mode
            {
                melon_base::warn!(
                    "renderer: present mode {asked} unavailable, presenting with {mode}"
                );
            }
            self.swapchain.present_mode = mode;
        }
        self.destroy_swapchain_resources();
        self.swapchain.extent = extent;
        // Anything but the scene's own SDR goes through the output pass:
        // the frame draws into layers of the output's own.
        let layers = self.output.rebuild(presenter, self.swapchain.format)?;
        let copied = |image: &crate::TexOf<P>| image.usage().contains(TextureUsage::COPY_SRC);
        // The layers are copyable.
        let can_copy = layers.is_some() || images.iter().all(copied);
        self.swapchain.flags.set(SwapchainFlag::CanCopy, can_copy);
        let depth = self.create_depth(extent)?;
        self.swapchain.depth = Some(depth);

        let device = &*self.device;
        // The presenter's own, or the output's scene layer for each.
        let mains = match &layers {
            Some(layers) => vec![layers.scene; images.len()],
            None => images.clone(),
        };
        let mut targets = Vec::with_capacity(mains.len());
        for &main in &mains {
            targets.push(scene_target::<P::B>(device, main, depth, &STARTS)?);
        }
        self.swapchain.images = images;
        self.swapchain.mains = mains;
        self.swapchain.targets = targets;
        if let Some(layers) = layers {
            let ui = scene_target::<P::B>(device, layers.ui, depth, &[PassStart::Clear])?;
            self.swapchain.ui_layer = Some((layers.ui, ui));
        }
        // Full HDR's scene is linear light, the window's own is coded.
        let encoding = if self.output.surface_info().hdr_scene {
            majestix_aa::Encoding::Linear
        } else {
            majestix_aa::Encoding::Coded
        };
        let made = self
            .aa
            .rebuild(device, (self.swapchain.format, encoding), extent, |image| {
                scene_target::<P::B>(device, image, depth, &STARTS)
            });
        // Without it the frame is drawn as it is without anti-aliasing.
        if let Err(e) = made {
            melon_base::warn!("renderer: anti-aliasing {:?}: {e:#}", self.aa.wanted());
        }
        self.resize_post()?;
        if let Some(occlusion) = &mut self.cull.occlusion {
            occlusion.resize(depth, self.swapchain.extent)?;
        }
        if let Some(pack) = &mut self.pack {
            pack.resize(self.swapchain.extent)?;
        }
        Ok(())
    }

    /// The depth buffer for `extent`: transient unless a post chain or
    /// culling reads it.
    fn create_depth(&self, extent: Extent) -> anyhow::Result<crate::TexOf<P>> {
        super::depth_texture::<P::B>(
            &self.device,
            self.swapchain.depth_format,
            extent,
            self.swapchain.flags.on(SwapchainFlag::DepthSampled),
        )
    }

    /// [`Self::rebuild_targets`] outside a frame (a post chain now reads depth).
    pub(crate) fn rebuild_targets_now(&mut self) -> anyhow::Result<()> {
        let Some(presenter) = self.presenter.take() else {
            return Ok(());
        };
        let result = self.rebuild_targets(&presenter);
        self.presenter = Some(presenter);
        result
    }
}

impl<P: crate::Platform> Renderer<P> {
    /// Retires what is sized with the swapchain.
    pub(crate) fn destroy_swapchain_resources(&mut self) {
        use majestix_core::backend::Device as _;
        self.blur.destroy_targets();
        self.post.release_sized();
        if let Some(pack) = &mut self.pack {
            pack.release_sized();
        }
        self.output.release();
        // They draw over the depth buffer going below.
        self.release_inputs();
        self.release_oit();
        self.aa.release(&self.device);
        if let Some(occlusion) = &mut self.cull.occlusion {
            occlusion.release_sized();
        }
        // Each retires its framebuffer as it drops.
        self.swapchain.targets.clear();
        self.swapchain.mains.clear();
        self.swapchain.ui_layer = None;
        let layer = &self.device;
        self.swapchain.images.clear();
        if let Some(depth) = self.swapchain.depth.take() {
            layer.retire_texture(depth);
        }
    }

    /// `VSync` and, when `requested` is set, the present mode by name; the
    /// next frame makes the swapchain with them.
    pub fn set_present(&mut self, vsync: bool, requested: Option<PresentMode>) {
        if (vsync, requested)
            == (
                self.swapchain.flags.on(SwapchainFlag::Vsync),
                self.swapchain.requested,
            )
        {
            return;
        }
        self.swapchain.flags.set(SwapchainFlag::Vsync, vsync);
        self.swapchain.requested = requested;
        if let Some(presenter) = &mut self.presenter {
            self.output.configure(presenter, self.swapchain.pacing());
            // GL's swap interval holds at once, with no new swapchain.
            if let Some(mode) = self.output.present_mode(presenter) {
                self.swapchain.present_mode = mode;
            }
        }
    }

    /// Full HDR's light groups (SDR and light HDR leave them at 1).
    pub fn set_light_gains(&mut self, gains: crate::memory::globals::LightGains) {
        self.light_gains = gains;
    }

    /// The block light gain world frames take: full HDR's, else 1.
    pub fn block_gain(&self) -> f32 {
        if self.output.surface_info().hdr_scene {
            self.light_gains.block
        } else {
            1.0
        }
    }

    /// The present mode in use, for F3: `fifo`, `immediate` or `mailbox`.
    pub fn present_mode_name(&self) -> &'static str {
        self.swapchain.present_mode.name()
    }

    /// The window's new size; the next frame makes the swapchain for it.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.swapchain.window = Extent::new(width, height);
        P::resized(&self.kept, width, height);
        if let Some(presenter) = &mut self.presenter {
            presenter.invalidate();
        }
    }
}

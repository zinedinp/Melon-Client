//! Anti-aliasing: majestix-aa's techniques wired into the frame. While one
//! draws, the world goes into an image of its own, the technique resolves
//! it into the frame's main image, and the UI is drawn over that.
//!
//! A shader pack that draws the world brings its own anti-aliasing: none
//! of these run on its frames.

use crate::Renderer;
use crate::pass::PassStart;
use crate::pass::scene::{Into, ScenePass};
use crate::query::Timer as _;
use majestix_aa::{AaShaders, Encoding, Fxaa, Inputs, Technique as _};
pub use majestix_aa::{Method, Quality};
use majestix_core::backend::{Backend, Barrier, Device as _, Recording as RecordingOf};
use majestix_core::desc::{Access, Extent, Format, Priority, TextureDesc, TextureUsage};

/// The world's own image while a technique draws, and it with the depth
/// buffer as the scene's target.
pub(crate) struct Scene<B: Backend> {
    pub texture: B::Texture,
    pub target: B::Target,
}

/// The technique asked for and what it draws with.
pub(crate) struct Aa<B: Backend> {
    wanted: Method,
    /// FXAA for the scene's format and encoding it was made with.
    fxaa: Option<(Fxaa<B>, Format, Encoding)>,
    /// Sized with the swapchain; `None` while nothing draws.
    scene: Option<Scene<B>>,
}

impl<B: Backend> Aa<B> {
    pub(crate) const fn new() -> Self {
        Self {
            wanted: Method::Off,
            fxaa: None,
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
    /// be made again for it: a change of level alone takes hold at once.
    pub(crate) fn set(&mut self, method: Method) -> bool {
        let rebuild = method.kind() != self.wanted.kind();
        self.wanted = method;
        match (method, &mut self.fxaa) {
            (Method::Fxaa(quality), Some((fxaa, ..))) => fxaa.set_quality(quality),
            (Method::Off | Method::Fxaa(_), _) => {}
        }
        rebuild
    }

    /// Gives up what is sized with the swapchain.
    pub(crate) fn release(&mut self, device: &B::Device) {
        // The target retires its framebuffer as it drops.
        if let Some(scene) = self.scene.take() {
            device.retire_texture(scene.texture);
        }
    }
}

impl<B: AaShaders> Aa<B> {
    /// The world's image at `extent` and the technique for it, when one is
    /// asked for; `target` makes the scene's target of the image. The
    /// scene is drawn in `format`, as `encoding`.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver fails. Nothing is left behind.
    pub(crate) fn rebuild(
        &mut self,
        device: &B::Device,
        (format, encoding): (Format, Encoding),
        extent: Extent,
        target: impl FnOnce(B::Texture) -> anyhow::Result<B::Target>,
    ) -> anyhow::Result<()> {
        self.release(device);
        let quality = match self.wanted {
            Method::Off => return Ok(()),
            Method::Fxaa(quality) => quality,
        };
        if extent.width == 0 || extent.height == 0 {
            return Ok(());
        }
        anyhow::ensure!(
            device.can_filter(format),
            "the scene's format {format:?} doesn't sample linearly"
        );
        if self
            .fxaa
            .as_ref()
            .is_none_or(|&(_, f, e)| (f, e) != (format, encoding))
        {
            let made = Fxaa::new(device, format, encoding, quality)?;
            if let Some((old, ..)) = self.fxaa.replace((made, format, encoding)) {
                old.retire(device);
            }
        }
        let texture = device.create_texture(&TextureDesc {
            // Drawn into and read every frame: the last to page out.
            priority: Priority::High,
            ..TextureDesc::d2(
                format,
                extent.width,
                extent.height,
                // Post chains, the kept frame and screenshots copy it as
                // they do the window's image.
                TextureUsage::COLOR_TARGET
                    | TextureUsage::SAMPLED
                    | TextureUsage::COPY_SRC
                    | TextureUsage::COPY_DST,
            )
        })?;
        let made = target(texture).and_then(|target| {
            let (fxaa, ..) = self.fxaa.as_mut().expect("made above");
            fxaa.set_quality(quality);
            fxaa.prepare(device, &Inputs::of(texture))?;
            Ok(target)
        });
        match made {
            Ok(target) => {
                self.scene = Some(Scene { texture, target });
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
        if self.aa.set(method)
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

    /// Whether this frame's world goes into the technique's image: a
    /// technique draws, there is a scene, and no shader pack draws it.
    // TODO(shaderpack): FXAA as a pack's option (`MC_FXAA_LEVEL`), over the
    // pack's last image.
    pub(crate) fn aa_draws(&self, frame: &crate::Frame<'_>) -> bool {
        self.aa.scene().is_some() && frame.scene.is_some() && self.pack_world().is_none()
    }

    /// Ends the world's passes and resolves its image into `main` (image
    /// `index`), in a pass over `main` that is left open for the UI.
    pub(crate) fn record_aa<'r, 'a>(
        &self,
        scene_pass: ScenePass<'r, 'a, P::B>,
        main: crate::TexOf<P>,
        index: usize,
    ) -> ScenePass<'r, 'a, P::B> {
        let (Some(scene), Some((fxaa, ..))) = (self.aa.scene.as_ref(), self.aa.fxaa.as_ref())
        else {
            return scene_pass;
        };
        let rec = scene_pass.finish();
        // From here on the scene's target is the window's again.
        self.recording.aa.set(false);
        let read = Barrier::texture(scene.texture, Access::COLOR_WRITE, Access::SAMPLED_READ);
        RecordingOf::barrier(rec, &[read]);
        let mut pass = ScenePass::new(rec, main, self.swapchain.depth, index);
        // The technique paints every pixel; the UI needs no depth.
        pass.begin(
            PassStart::Overwrite,
            &Into::Scene(&self.swapchain.targets[index], [0.0; 4]),
        );
        self.gpu_timer.pass_in(pass.in_pass(), "aa");
        self.set_full_view(pass.in_pass());
        fxaa.resolve(pass.in_pass(), &Inputs::of(scene.texture));
        self.gpu_timer.mark_in(pass.in_pass(), "aa");
        pass
    }
}

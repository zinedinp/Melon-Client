//! The 2D renderer on any backend: one pass that draws a [`DrawList`] into
//! the window's image, through majestix-core's backend traits alone.

use image::RgbaImage;
use majestix_core::backend::{
    Acquired as _, Backend, Barrier, Device as _, Frame as _, Frames as _, Presenter as _,
    Recording as _, View,
};
use majestix_core::desc::{
    Access, Extent, Format, Load, PassDesc, SamplerDesc, Store, TextureUsage,
};
use miraculix::cast::Cast;

use crate::gfx::TextureId;
use crate::gfx::gui_blocks::GuiFrame;
use crate::gfx::pipeline::Formats;
use crate::gfx::quad::DrawList;
use crate::gfx::texture::{Texture, Uploader};
use crate::gfx::texture_update::{self, PendingInit};
use crate::gfx::ui::{self, GuiUniforms, UiPipelines, UiShaders, UiVertices, VERTEX_CAPACITY};
use crate::gfx::uploads::{Uploads, record_all};

/// Frames in flight.
pub(crate) const FRAMES_IN_FLIGHT: u32 = 2;

/// The 2D renderer, generic over the backend.
pub(crate) struct Ui2d<B: Backend> {
    device: B::Device,
    /// Before the frames: it goes first, as its images are retired to them.
    presenter: B::Presenter,
    /// Lent out while a frame is rendered.
    frames: Option<B::Frames>,
    /// The window's size, which the next image is made for.
    window: Extent,
    /// A target per window image, by index, with the texture it is over.
    targets: Vec<Option<(B::Texture, B::Target)>>,
    /// Taken as the renderer drops.
    pipelines: Option<UiPipelines<B>>,
    sampler: B::Sampler,
    uniforms: GuiUniforms<B>,
    vertices: UiVertices<B>,
    textures: Vec<Texture<B>>,
    /// Slots [`Self::free_texture`] emptied, for the next uploads.
    free: Vec<TextureId>,
    /// Textures whose pixels the next frame copies in.
    pending: Vec<PendingInit<B>>,
    staging: B::Staging,
    white: TextureId,
}

impl<B: UiShaders> Ui2d<B> {
    /// The renderer on `device`, presenting through `presenter` in
    /// `format`; `frames` has [`FRAMES_IN_FLIGHT`] slots.
    ///
    /// # Errors
    ///
    /// When a pipeline, buffer, texture or set can't be made.
    pub(crate) fn new(
        device: B::Device,
        frames: B::Frames,
        presenter: B::Presenter,
        format: Format,
        window: (u32, u32),
    ) -> anyhow::Result<Self> {
        let formats = Formats {
            color: format,
            depth: None,
            samples: 1,
        };
        let pipelines = UiPipelines::new(&device, formats)?;
        let sampler = device.create_sampler(&SamplerDesc {
            max_lod: 0.0,
            ..SamplerDesc::default()
        })?;
        let white = RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        let (uniforms, glint) = GuiUniforms::new(&device, &frames, &white)?;
        let vertices = UiVertices::new(&device, &frames)?;
        // Uploads up to 1 MiB keep their buffer; none is under 64 KiB.
        let staging = device.create_staging(&frames, 1 << 20, 64 * 1024);
        let mut ui = Self {
            device,
            presenter,
            frames: Some(frames),
            window: Extent::new(window.0.max(1), window.1.max(1)),
            targets: Vec::new(),
            pipelines: Some(pipelines),
            sampler,
            uniforms,
            vertices,
            textures: Vec::new(),
            free: Vec::new(),
            pending: vec![glint],
            staging,
            white: TextureId(0),
        };
        ui.white = ui.load_texture(&white)?;
        Ok(ui)
    }

    #[must_use]
    pub(crate) fn white_texture(&self) -> TextureId {
        self.white
    }

    /// A texture sampled without smoothing; drawn from the next frame on.
    ///
    /// # Errors
    ///
    /// When the texture or its set can't be made.
    pub(crate) fn load_texture(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let uploader = Uploader::<B> {
            device: &self.device,
            sampler: self.sampler,
            usage: TextureUsage::NONE,
        };
        let (texture, init) = uploader.image_2d(rgba)?;
        self.pending.push(init);
        if let Some(id) = self.free.pop() {
            // The slot shows the white texture, whose handles aren't its own.
            self.textures[id.0] = texture;
            return Ok(id);
        }
        self.textures.push(texture);
        Ok(TextureId(self.textures.len() - 1))
    }

    /// Frees a texture once the frames that drew it are done; its id draws
    /// white until an upload takes the slot.
    pub(crate) fn free_texture(&mut self, id: TextureId) {
        if id == self.white
            || self.textures.get(id.0).is_none_or(|t| t.shared)
            || self.free.contains(&id)
        {
            return;
        }
        let mut white = self.textures[self.white.0].clone();
        white.shared = true;
        let old = std::mem::replace(&mut self.textures[id.0], white);
        // Its pixels, if not copied yet, no longer go anywhere.
        self.pending.retain(|init| init.texture != old.texture);
        old.retire(&self.device);
        self.free.push(id);
    }

    /// The window's new size; the next frame makes images for it.
    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.window = Extent::new(width, height);
        self.presenter.invalidate();
    }

    /// Draws `ui`, whose coordinates span `ui_size`, over `clear_color`.
    ///
    /// # Errors
    ///
    /// When recording or presenting the frame fails.
    pub(crate) fn render(
        &mut self,
        ui: &DrawList,
        ui_size: (f32, f32),
        clear_color: [f32; 4],
    ) -> anyhow::Result<()> {
        let mut frames = self
            .frames
            .take()
            .expect("the frames are back after each frame");
        let result = self.render_with(&mut frames, ui, ui_size, clear_color);
        self.frames = Some(frames);
        result
    }

    fn render_with(
        &mut self,
        frames: &mut B::Frames,
        list: &DrawList,
        ui_size: (f32, f32),
        clear_color: [f32; 4],
    ) -> anyhow::Result<()> {
        // Waits for the slot's last frame; ends what finished frames retired.
        let frame = frames.begin()?;
        let slot = frame.slot().index as usize;
        // Every allocation before an image is acquired: an image acquired
        // and then dropped costs the presenter a wait.
        texture_update::prepare(&mut self.staging, &frame, &self.pending, &[])?;
        self.vertices.prepare(&frame)?;
        // Minimized: nothing to draw into, the frame is skipped.
        let Some(acquired) = self.presenter.acquire(&frame, self.window)? else {
            return Ok(());
        };
        let image = acquired.texture();
        let extent = acquired.extent();
        let at = acquired.index() as usize;
        self.target_for(at, image)?;
        self.vertices.write(&frame, &list.vertices);
        let size = (
            extent.width.nearest_as::<f32>(),
            extent.height.nearest_as::<f32>(),
        );
        self.uniforms
            .write(&frame, &GuiFrame::without_level(ui_size, size));

        let mut rec = frame.record()?;
        let inits = std::mem::take(&mut self.pending);
        texture_update::record(
            &self.device,
            &mut self.staging,
            &frame,
            &mut rec,
            &inits,
            &[],
        );
        record_all::<B>(&frame, &mut rec, &mut [Some(&mut self.vertices)]);
        rec.barrier(&[Barrier::texture(image, Access::NONE, Access::COLOR_WRITE)]);
        {
            let (_, into) = self.targets[at].as_ref().expect("made above");
            let desc = PassDesc {
                colors: &[(Load::ClearColor(clear_color), Store::Keep)],
                depth: None,
            };
            let mut pass = rec.begin_pass(into, &desc);
            let target = ui::Target {
                pipelines: self
                    .pipelines
                    .as_ref()
                    .expect("there until the renderer drops"),
                gui_set: self.uniforms.set(slot),
                vertices: self.vertices.bound(slot),
                extent,
            };
            let calls = ui::fitting(&list.calls, list.vertices.len().min(VERTEX_CAPACITY));
            ui::record(&mut pass, &target, ui_size, calls, |t| {
                &self.textures[t.0].set
            });
        }
        rec.barrier(&[Barrier::texture(
            image,
            Access::COLOR_WRITE,
            Access::PRESENT,
        )]);
        let done = rec.finish()?;
        self.presenter.submit(frame, done, &acquired)?;
        self.vertices.submitted();
        // Out of date or resized: the next acquire makes new images.
        self.presenter.show(acquired)?;
        Ok(())
    }

    /// The target on window image `at`, made anew when that is another
    /// texture than before.
    fn target_for(&mut self, at: usize, image: B::Texture) -> anyhow::Result<()> {
        if self.targets.len() <= at {
            self.targets.resize_with(at + 1, || None);
        }
        if self.targets[at].as_ref().is_none_or(|(t, _)| *t != image) {
            let target = self.device.create_target(&[View::whole(image)], None)?;
            if let Some((_, old)) = self.targets[at].replace((image, target)) {
                self.device.retire_target(old);
            }
        }
        Ok(())
    }
}

impl<B: Backend> Drop for Ui2d<B> {
    fn drop(&mut self) {
        let _ = self.device.wait_idle();
        for (_, target) in self.targets.drain(..).flatten() {
            self.device.retire_target(target);
        }
        for texture in self.textures.drain(..) {
            texture.retire(&self.device);
        }
        if let Some(pipelines) = self.pipelines.take() {
            pipelines.retire(&self.device);
        }
        self.device.retire_sampler(self.sampler);
    }
}

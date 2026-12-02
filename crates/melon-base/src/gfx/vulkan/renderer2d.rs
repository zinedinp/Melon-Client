//! A renderer for 2D interfaces alone: one pass that draws a [`DrawList`].

use super::gui_uniforms::{GuiFrame, GuiUniforms};
use super::pipeline::ui::{self, UiPipelines};
use super::quad::{BlendMode, DrawList};
use super::texture::{self, Texture, Uploader};
use super::texture_update::{self, PendingInit};
use super::ui_vertices::{UiVertices, VERTEX_CAPACITY};
use super::{
    TextureId, choose_surface_format, create_depth_image, create_sampler, device, features,
    find_depth_format, instance, pass,
};
use ash::vk;
use image::RgbaImage;
use majestix_vk::{
    Attachment, Barriers, DescriptorSetLayout, Frames, Image, ImageView, Pass, PresentConfig,
    Presenter, Sampler, Staging, Target, ViewDesc,
};
use miraculix::cast::Cast;
use numerobis::vulkan::swapchain::{Encoding, Extent, Output, Pacing};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::mem::ManuallyDrop;

const FRAMES_IN_FLIGHT: usize = 2;

pub struct Renderer2d {
    info: super::DeviceInfo,
    /// The Vulkan loader's instance version, packed.
    loader_version: u32,
    /// majestix-vk's device and queue.
    layer: ManuallyDrop<Layer>,
    /// The frames in flight; lent out while a frame is rendered.
    ring: Option<Frames>,
    /// The swapchain; lent out while a frame is rendered.
    presenter: Option<Presenter>,
    /// The window's size, which the next swapchain is made for.
    window: vk::Extent2D,
    /// Clears colour and depth; the depth isn't kept.
    pass: Pass,
    depth_format: vk::Format,
    swapchain: Swapchain,
    texture_layout: DescriptorSetLayout,
    gui: GuiUniforms,
    pipelines: UiPipelines,
    sampler: Sampler,
    textures: Vec<Texture>,
    /// New textures' pixels, copied in at the start of the next frame.
    pending: Vec<PendingInit>,
    staging: Staging,
    white: TextureId,
    vertices: UiVertices,
    /// The instance and surface, destroyed after every field above (some
    /// hold the device): keep it last.
    _teardown: super::instance::Teardown,
}

/// majestix-vk's device and queue, dropped by hand in [`Drop`]: after the
/// renderer's own handles, before the surface and the instance.
struct Layer {
    queue: majestix_vk::Queue,
    device: majestix_vk::Device,
}

/// What is sized with the presenter's swapchain.
struct Swapchain {
    /// What the render pass was made for.
    format: vk::Format,
    extent: vk::Extent2D,
    images: Vec<Image>,
    views: Vec<ImageView>,
    depth: Option<(Image, ImageView)>,
    /// One per image, drawn into with [`Renderer2d::pass`].
    targets: Vec<Target>,
}

/// FIFO, in UNORM as the client's (an `_SRGB` format would encode the
/// colour a second time).
fn present_config() -> PresentConfig {
    PresentConfig {
        pacing: Pacing::Vsync,
        requested: None,
        outputs: vec![Output::Sdr(Encoding::Unorm)],
        usage: vk::ImageUsageFlags::empty(),
        ..PresentConfig::default()
    }
}

/// What [`bring_up`] made: the instance, surface, GPU and device.
struct BringUp {
    entry: ash::Entry,
    instance: ash::Instance,
    debug: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    surface_loader: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    gpu: device::Gpu,
    layer: majestix_vk::Device,
    queue: majestix_vk::Queue,
}

/// Loads Vulkan and makes the instance, `window`'s surface, the device on
/// the GPU [`device::pick`] chooses, and its queue.
///
/// # Safety
///
/// As [`Renderer2d::new`]: the handles are made here, so their rules start out true.
unsafe fn bring_up(
    window: &winit::window::Window,
    enable_validation: bool,
) -> anyhow::Result<BringUp> {
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let entry = unsafe { super::loader::load() }?;
    let display = window.display_handle()?.as_raw();
    let instance::Instance {
        instance,
        debug,
        api,
        extensions,
        ..
    // SAFETY: `device` is live, and the infos name only its own live handles.
    } = unsafe { instance::create(&entry, display, enable_validation) }?;
    let (surface_loader, surface) =
        // SAFETY: `instance` is live, and the physical device and surface are its own.
        unsafe { instance::create_surface(&entry, &instance, display, window.window_handle()?.as_raw()) }?;
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let gpu = unsafe { device::pick(&instance, api, &surface_loader, surface) }?;
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let features = unsafe {
        features::probe(
            &instance,
            gpu.physical,
            api,
            &extensions,
            &[
                numerobis::vulkan::Capability::RobustBufferAccess,
                numerobis::vulkan::Capability::PageableDeviceLocalMemory,
            ],
        )
    };
    // SAFETY: `device` is live, and the infos name only its own live handles.
    let (raw_device, _) = unsafe { device::create(&instance, &gpu, &features) }?;
    // SAFETY: made just now from `features.plan` on `gpu.physical`, with one
    // queue of `gpu.queue_family`; the layer is dropped before the instance.
    let layer = unsafe {
        majestix_vk::Device::adopt(
            &instance,
            gpu.physical,
            raw_device,
            features.plan.clone(),
            &[(gpu.queue_family, 1)],
        )
    }?;
    let queue = layer.queue(gpu.queue_family, 0)?;
    Ok(BringUp {
        entry,
        instance,
        debug,
        surface_loader,
        surface,
        gpu,
        layer,
        queue,
    })
}

impl Renderer2d {
    /// The 2D renderer for `window`, with the validation layer if asked for.
    ///
    /// # Errors
    ///
    /// When Vulkan, a GPU or the swapchain can't be set up.
    pub fn new(window: &winit::window::Window, enable_validation: bool) -> anyhow::Result<Self> {
        // SAFETY: the renderer makes every handle itself, so the module's rules start out true.
        unsafe { Self::new_inner(window, enable_validation) }
    }

    unsafe fn new_inner(
        window: &winit::window::Window,
        enable_validation: bool,
    ) -> anyhow::Result<Self> {
        // SAFETY: the caller's promise, passed on.
        let BringUp {
            entry,
            instance,
            debug,
            surface_loader,
            surface,
            gpu,
            layer,
            queue,
        } = unsafe { bring_up(window, enable_validation) }?;
        let ring = Frames::new(&layer, &queue, FRAMES_IN_FLIGHT.wrapping_as::<u32>())?;
        // Uploads up to 1 MiB keep their buffer; none is under 64 KiB.
        let staging = Staging::new(&layer, &ring, 1 << 20, 64 * 1024);

        // SAFETY: `surface` is the instance's, outlives the presenter (dropped
        // first in `Drop`), and `device::pick` chose a family that presents to it.
        let presenter =
            unsafe { Presenter::new(&layer, &entry, surface, &ring, present_config()) }?;
        let depth_format = find_depth_format(&layer)?;
        let surface_format = choose_surface_format(&presenter)?.format;
        let pass = Pass::new(
            &layer,
            &[Attachment::cleared(surface_format)],
            Some(Attachment {
                store: vk::AttachmentStoreOp::DONT_CARE,
                ..Attachment::cleared(depth_format)
            }),
        )?;
        let texture_layout = texture::create_set_layout(&layer)?;
        let white = RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        let gui = GuiUniforms::new(&layer, &queue, &ring, &white)?;
        let gui_layout = gui.set_layout();
        let pipelines = UiPipelines {
            built_in: ui::create_all(&layer, &pass, texture_layout, gui_layout, ui::BUILT_IN)?,
            pack: [None, None, None],
            glint: ui::create(
                &layer,
                &pass,
                texture_layout,
                gui_layout,
                BlendMode::Alpha,
                ui::GLINT,
            )?,
        };
        let sampler = create_sampler(
            &layer,
            vk::Filter::NEAREST,
            false,
            vk::SamplerAddressMode::CLAMP_TO_EDGE,
        )?;
        let vertices = UiVertices::new(&layer, &queue, &ring)?;
        // SAFETY: `entry` holds the loaded Vulkan loader.
        let loader_version = unsafe { entry.try_enumerate_instance_version() }
            .ok()
            .flatten()
            .unwrap_or(vk::API_VERSION_1_0);

        let size = window.inner_size();
        // SAFETY: the instance's own surface and messenger; the renderer
        // keeps it last, so it drops after every clone of the device.
        let teardown = unsafe {
            super::instance::Teardown::new(entry, instance, debug, (surface_loader, surface))
        };
        let mut renderer = Self {
            _teardown: teardown,
            swapchain: Swapchain {
                format: surface_format,
                extent: vk::Extent2D::default(),
                images: Vec::new(),
                views: Vec::new(),
                depth: None,
                targets: Vec::new(),
            },
            info: gpu.info.clone(),
            loader_version,
            layer: ManuallyDrop::new(Layer {
                queue,
                device: layer,
            }),
            ring: Some(ring),
            presenter: Some(presenter),
            window: vk::Extent2D {
                width: size.width.max(1),
                height: size.height.max(1),
            },
            pass,
            depth_format,
            texture_layout,
            gui,
            pipelines,
            sampler,
            textures: Vec::new(),
            pending: Vec::new(),
            staging,
            white: TextureId(0),
            vertices,
        };
        renderer.white = renderer.load_texture(&white)?;
        Ok(renderer)
    }

    /// The GPU it draws with.
    #[must_use]
    pub fn device_info(&self) -> &super::DeviceInfo {
        &self.info
    }

    /// The Vulkan loader's version, e.g. "1.4.304".
    #[must_use]
    pub fn loader_version(&self) -> String {
        let v = self.loader_version;
        format!(
            "{}.{}.{}",
            vk::api_version_major(v),
            vk::api_version_minor(v),
            vk::api_version_patch(v)
        )
    }

    /// A 1x1 white texture, for untextured quads.
    #[must_use]
    pub fn white_texture(&self) -> TextureId {
        self.white
    }

    /// A texture sampled without smoothing; it can be drawn from the next frame on.
    ///
    /// # Errors
    ///
    /// When the texture can't be made or uploaded.
    pub fn load_texture(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        let uploader = Uploader {
            device: &self.layer.device,
            layout: self.texture_layout,
            sampler: self.sampler,
        };
        let (texture, init) = uploader.image_2d(rgba)?;
        self.pending.push(init);
        self.textures.push(texture);
        Ok(TextureId(self.textures.len() - 1))
    }

    /// The window's new size; the next frame makes the swapchain for it.
    ///
    /// # Errors
    ///
    /// None today; the `Result` leaves room for a resize that recreates now.
    pub fn resize(&mut self, width: u32, height: u32) -> anyhow::Result<()> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        self.window = vk::Extent2D { width, height };
        if let Some(presenter) = &mut self.presenter {
            presenter.invalidate();
        }
        Ok(())
    }

    /// Draws `ui`, whose coordinates span `ui_size`, over `clear_color`.
    ///
    /// # Errors
    ///
    /// When recording or presenting the frame fails.
    pub fn render(
        &mut self,
        ui: &DrawList,
        ui_size: (f32, f32),
        clear_color: [f32; 4],
    ) -> anyhow::Result<()> {
        self.render_inner(ui, ui_size, clear_color)
    }

    /// The views, depth buffer and targets for `presenter`'s swapchain;
    /// the old ones retire, so frames in flight keep drawing into them.
    fn rebuild_targets(&mut self, presenter: &Presenter) -> anyhow::Result<()> {
        let Some((extent, format, _, _)) = presenter.current() else {
            return Ok(());
        };
        anyhow::ensure!(
            format == self.swapchain.format,
            "the swapchain came in {format:?}, the pass was made for {:?}",
            self.swapchain.format
        );
        self.destroy_swapchain_resources();
        let layer = &self.layer.device;
        self.swapchain.extent = extent;
        self.swapchain.images = presenter.images().to_vec();
        let depth = create_depth_image(layer, self.depth_format, extent, false)?;
        self.swapchain.depth = Some(depth);
        for &image in &self.swapchain.images {
            let view = layer.create_image_view(&ViewDesc::d2(image))?;
            self.swapchain.views.push(view);
            self.swapchain
                .targets
                .push(Target::new(&self.pass, &[view], Some(depth.1))?);
        }
        Ok(())
    }

    fn destroy_swapchain_resources(&mut self) {
        let layer = &self.layer.device;
        // Each retires its framebuffer as it drops.
        self.swapchain.targets.clear();
        for view in self.swapchain.views.drain(..) {
            layer.retire(view);
        }
        self.swapchain.images.clear();
        if let Some((image, view)) = self.swapchain.depth.take() {
            layer.retire(view);
            layer.retire(image);
        }
    }

    fn render_inner(
        &mut self,
        ui: &DrawList,
        ui_size: (f32, f32),
        clear_color: [f32; 4],
    ) -> anyhow::Result<()> {
        let mut ring = self
            .ring
            .take()
            .expect("the frame ring is back after each frame");
        let mut presenter = self
            .presenter
            .take()
            .expect("the presenter is back after each frame");
        // SAFETY: the caller's promise, passed on.
        let result = self.render_frame(&mut ring, &mut presenter, ui, ui_size, clear_color);
        self.ring = Some(ring);
        self.presenter = Some(presenter);
        result
    }

    fn render_frame(
        &mut self,
        ring: &mut Frames,
        presenter: &mut Presenter,
        ui: &DrawList,
        ui_size: (f32, f32),
        clear_color: [f32; 4],
    ) -> anyhow::Result<()> {
        let vertex_count = ui.vertices.len().min(VERTEX_CAPACITY);
        let fitting = ui
            .calls
            .iter()
            .take_while(|call| (call.first + call.count) as usize / 6 * 4 <= vertex_count)
            .count();
        let calls = &ui.calls[..fitting];
        // Waits for the slot's last frame and destroys what finished frames retired.
        let frame = ring.begin()?;
        let current = frame.slot().index() as usize;

        // Every allocation before an image is acquired: an image acquired and
        // then dropped costs the presenter a device wait.
        texture_update::prepare(&mut self.staging, &frame, &self.pending, &[])?;
        let window = Extent::new(self.window.width, self.window.height);
        // Minimized: nothing to draw into, the frame is skipped.
        let Some(acquired) = presenter.acquire(&frame, window)? else {
            return Ok(());
        };
        if presenter.images() != self.swapchain.images.as_slice()
            || self.swapchain.targets.is_empty()
        {
            self.rebuild_targets(presenter)?;
        }
        let image_index = acquired.index as usize;
        let (width, height) = (self.swapchain.extent.width, self.swapchain.extent.height);

        self.vertices.write(&frame, &ui.vertices);
        self.gui.write(
            &frame,
            &GuiFrame::without_level(
                ui_size,
                (width.nearest_as::<f32>(), height.nearest_as::<f32>()),
            ),
        );

        let mut rec = frame.record()?;
        let inits = std::mem::take(&mut self.pending);
        texture_update::record(
            &self.layer.device,
            &mut self.staging,
            &frame,
            &mut rec,
            &inits,
            &[],
        );

        self.record_pass(&mut rec, image_index, current, ui_size, calls, clear_color);
        let recorded = rec.finish()?;

        let waits_on = [(
            acquired.wait,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
        )];
        frame.submit(&self.layer.queue, [recorded], &waits_on, &[acquired.signal])?;
        // Out of date or resized: the next acquire makes a new swapchain.
        presenter.present(&self.layer.queue, acquired)?;
        Ok(())
    }

    /// The pass drawing `calls` into swapchain image `image_index`, with the
    /// barriers into and out of it.
    fn record_pass(
        &self,
        rec: &mut majestix_vk::Recording<'_>,
        image_index: usize,
        current: usize,
        ui_size: (f32, f32),
        calls: &[super::quad::DrawCall],
        clear_color: [f32; 4],
    ) {
        let (width, height) = (self.swapchain.extent.width, self.swapchain.extent.height);
        let clear_values = [
            vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: clear_color,
                },
            },
            vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: 1.0,
                    stencil: 0,
                },
            },
        ];
        let full = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: self.swapchain.extent,
        };
        let image = self.swapchain.images[image_index];
        let depth = self.swapchain.depth.map(|(image, _)| image);
        let undefined = vk::ImageLayout::UNDEFINED;
        let into: Vec<_> = std::iter::once(pass::color_in(image, undefined))
            .chain(depth.map(|d| pass::depth_in(d, undefined)))
            .collect();
        rec.barrier(&Barriers {
            images: &into,
            ..Barriers::default()
        });
        let mut in_pass = rec.begin_pass(&self.swapchain.targets[image_index], &clear_values);
        let viewport = vk::Viewport {
            x: 0.0,
            y: 0.0,
            width: width.nearest_as::<f32>(),
            height: height.nearest_as::<f32>(),
            min_depth: 0.0,
            max_depth: 1.0,
        };
        in_pass.set_viewport(0, &[viewport]);
        let textures = &self.textures;
        ui::record(
            &mut in_pass,
            &ui::Target {
                pipelines: &self.pipelines,
                gui_set: self.gui.set(current),
                vertices: self.vertices.bound(current),
                extent: self.swapchain.extent,
            },
            ui_size,
            calls,
            full,
            |texture| textures[texture.0].set,
        );
        drop(in_pass);
        rec.barrier(&Barriers {
            images: &[pass::color_out(
                image,
                vk::ImageLayout::PRESENT_SRC_KHR,
                majestix_vk::Scope::NONE,
            )],
            ..Barriers::default()
        });
    }
}

impl Drop for Renderer2d {
    fn drop(&mut self) {
        let _ = self.layer.device.wait_idle();
        self.vertices.destroy();
        // The textures, the sampler, the set layout and the staging
        // buffers are the layer's: they go with the device.
        self.destroy_swapchain_resources();
        self.gui.destroy();
        // The swapchain, then the frames (which destroy what was
        // retired), then the device; `_teardown` destroys the surface
        // and the instance once the other fields are gone too.
        drop(self.presenter.take());
        drop(self.ring.take());
        // SAFETY: dropped once, here; nothing uses the layer after it.
        unsafe { ManuallyDrop::drop(&mut self.layer) };
    }
}

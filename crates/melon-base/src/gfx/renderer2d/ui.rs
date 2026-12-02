//! The 2D renderer on any backend: one pass that draws a [`DrawList`] into
//! the window's image, through majestix-core's backend traits alone.

use image::RgbaImage;
use majestix_core::backend::{
    Acquired as _, Backend, Barrier, Commands as _, Device as _, Frame as _, Frames as _,
    Graphics, InPass as _, Mapped as _, Presenter as _, Recording as _, Resource, Shader, Slot,
    Staging as _, View,
};
use majestix_core::desc::{
    Access, AddressMode, BindingKind, Blend, BlendComponent, BlendOp, BufferDesc, BufferUsage,
    ColorMask, ColorTarget, Extent, Factor, Filter, Format, IndexType, LayoutEntry, Load, PassDesc,
    Rate, Rect, Region, SamplerDesc, Store, TextureDesc, TextureUsage, VertexAttribute,
    VertexBinding,
};
use miraculix::cast::Cast;
use numerobis::elem::as_bytes;

use super::shaders::{UiShader, UiShaders};
use crate::gfx::TextureId;
use crate::gfx::gui_blocks::{
    BLOCKS, DynamicTransforms, GLINT_BINDING, Globals, GuiFrame, IDENTITY, STRIDE, glint_millis,
    projection,
};
use crate::gfx::quad::{BlendMode, DrawCall, DrawList, Program, Vertex};

/// Frames in flight.
pub(crate) const FRAMES_IN_FLIGHT: u32 = 2;

/// Vertices a frame's UI holds at most.
pub(crate) const VERTEX_CAPACITY: usize = 1 << 16;

/// Every blend mode, in [`BlendMode`] order.
const BLENDS: [BlendMode; 4] = [
    BlendMode::Alpha,
    BlendMode::Invert,
    BlendMode::Additive,
    BlendMode::Vignette,
];

/// Set 0: the texture a draw samples.
const TEXTURE_SET: [LayoutEntry; 1] = [LayoutEntry {
    binding: 0,
    kind: BindingKind::SampledTexture,
}];

/// Set 1: the GUI blocks, then the glint.
const GUI_SET: [LayoutEntry; 4] = [
    LayoutEntry { binding: 0, kind: BindingKind::Uniform },
    LayoutEntry { binding: 1, kind: BindingKind::Uniform },
    LayoutEntry { binding: 2, kind: BindingKind::Uniform },
    LayoutEntry { binding: GLINT_BINDING, kind: BindingKind::SampledTexture },
];

/// `vec2 viewport_size`, the GUI's size the vertices are in.
const PUSH: u32 = 8;

/// Vanilla's blend functions for the GUI.
fn blend(mode: BlendMode) -> Blend {
    let c = |src, dst| BlendComponent { src, dst, op: BlendOp::Add };
    match mode {
        BlendMode::Alpha => Blend {
            color: c(Factor::SrcAlpha, Factor::OneMinusSrcAlpha),
            alpha: c(Factor::One, Factor::OneMinusSrcAlpha),
        },
        BlendMode::Invert => Blend {
            color: c(Factor::OneMinusDstColor, Factor::OneMinusSrcColor),
            alpha: c(Factor::One, Factor::Zero),
        },
        // Alpha kept: the HDR output's UI layer stays premultiplied.
        BlendMode::Additive => Blend {
            color: c(Factor::One, Factor::One),
            alpha: c(Factor::Zero, Factor::One),
        },
        BlendMode::Vignette => Blend {
            color: c(Factor::Zero, Factor::OneMinusSrcColor),
            alpha: c(Factor::Zero, Factor::One),
        },
    }
}

/// A texture and the set that binds it.
struct Loaded<B: Backend> {
    texture: B::Texture,
    set: B::BindSet,
}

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
    /// One per blend mode, then the glint's.
    pipelines: [B::Pipeline; 4],
    glint_pipeline: B::Pipeline,
    sampler: B::Sampler,
    glint_sampler: B::Sampler,
    /// The GUI blocks of every slot.
    blocks: B::Mapped<u8>,
    /// Set 1 per slot: its blocks and the glint.
    gui_sets: Vec<B::BindSet>,
    glint: B::Texture,
    textures: Vec<Loaded<B>>,
    /// Textures whose pixels the next frame copies in.
    pending: Vec<(B::Texture, RgbaImage)>,
    /// The quads' indices, until the first frame copies them in.
    pending_indices: Option<Vec<u32>>,
    staging: B::Staging,
    vertices: B::Mapped<Vertex>,
    indices: B::Buffer,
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
        let (pipelines, glint_pipeline) = create_pipelines::<B>(&device, format)?;
        let sampler = device.create_sampler(&SamplerDesc {
            max_lod: 0.0,
            ..SamplerDesc::default()
        })?;
        let glint_sampler = device.create_sampler(&SamplerDesc {
            mag: Filter::Linear,
            min: Filter::Linear,
            address: [AddressMode::Repeat; 3],
            max_lod: 0.0,
            ..SamplerDesc::default()
        })?;
        let block_bytes = (STRIDE * BLOCKS.len() as u64).wrapping_as::<usize>();
        let blocks = device.create_mapped::<u8>(&frames, block_bytes, BufferUsage::UNIFORM)?;
        let white_pixels = RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        let glint = new_texture::<B>(&device, &white_pixels)?;
        let count = frames.count();
        let gui_sets = (0..count)
            .map(|index| {
                let start = blocks.offset(Slot { index, count });
                let block = |i: u32| Resource::Uniform {
                    buffer: blocks.buffer(),
                    offset: start + u64::from(i) * STRIDE,
                    size: STRIDE,
                };
                device.create_bind_set(
                    &GUI_SET,
                    &[
                        (0, block(0)),
                        (1, block(1)),
                        (2, block(2)),
                        (GLINT_BINDING, Resource::Sampled { texture: glint, sampler: glint_sampler }),
                    ],
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let quads = (VERTEX_CAPACITY / 4).wrapping_as::<u32>();
        let pattern: Vec<u32> = (0..quads)
            .flat_map(|quad| [0, 1, 2, 2, 3, 0].map(|corner| quad * 4 + corner))
            .collect();
        let indices = device.create_buffer(&BufferDesc::new(
            (pattern.len() * size_of::<u32>()) as u64,
            BufferUsage::INDEX | BufferUsage::COPY_DST,
        ))?;
        let vertices = device.create_mapped::<Vertex>(&frames, VERTEX_CAPACITY, BufferUsage::VERTEX)?;
        // Uploads up to 1 MiB keep their buffer; none is under 64 KiB.
        let staging = device.create_staging(&frames, 1 << 20, 64 * 1024);
        let mut ui = Self {
            device,
            presenter,
            frames: Some(frames),
            window: Extent::new(window.0.max(1), window.1.max(1)),
            targets: Vec::new(),
            pipelines,
            glint_pipeline,
            sampler,
            glint_sampler,
            blocks,
            gui_sets,
            glint,
            textures: Vec::new(),
            pending: vec![(glint, white_pixels.clone())],
            pending_indices: Some(pattern),
            staging,
            vertices,
            indices,
            white: TextureId(0),
        };
        ui.white = ui.load_texture(&white_pixels)?;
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
        let texture = new_texture::<B>(&self.device, rgba)?;
        let set = match self.device.create_bind_set(
            &TEXTURE_SET,
            &[(0, Resource::Sampled { texture, sampler: self.sampler })],
        ) {
            Ok(set) => set,
            Err(e) => {
                self.device.retire_texture(texture);
                return Err(e.into());
            }
        };
        self.pending.push((texture, rgba.clone()));
        self.textures.push(Loaded { texture, set });
        Ok(TextureId(self.textures.len() - 1))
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
        let mut frames = self.frames.take().expect("the frames are back after each frame");
        let result = self.render_with(&mut frames, ui, ui_size, clear_color);
        self.frames = Some(frames);
        result
    }

    fn render_with(
        &mut self,
        frames: &mut B::Frames,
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
        // Waits for the slot's last frame; ends what finished frames retired.
        let frame = frames.begin()?;
        let slot = frame.slot();
        // Every allocation before an image is acquired: an image acquired
        // and then dropped costs the presenter a wait.
        let upload: usize = self.pending.iter().map(|(_, p)| p.as_raw().len() + 4).sum::<usize>()
            + self.pending_indices.as_ref().map_or(0, |p| p.len() * 4 + 4);
        self.staging.prepare(&frame, upload)?;
        // Minimized: nothing to draw into, the frame is skipped.
        let Some(acquired) = self.presenter.acquire(&frame, self.window)? else {
            return Ok(());
        };
        let image = acquired.texture();
        let extent = acquired.extent();
        let at = acquired.index() as usize;
        if self.targets.len() <= at {
            self.targets.resize_with(at + 1, || None);
        }
        if self.targets[at].as_ref().is_none_or(|(t, _)| *t != image) {
            let target = self.device.create_target(&[View::whole(image)], None)?;
            if let Some((_, old)) = self.targets[at].replace((image, target)) {
                self.device.retire_target(old);
            }
        }
        {
            let mut written = self.vertices.write(&frame);
            written[..vertex_count].copy_from_slice(&ui.vertices[..vertex_count]);
        }
        self.write_blocks(&frame, ui_size, (extent.width, extent.height));

        let mut rec = frame.record()?;
        self.record_uploads(&frame, &mut rec);
        rec.barrier(&[Barrier::texture(image, Access::NONE, Access::COLOR_WRITE)]);
        {
            let (_, target) = self.targets[at].as_ref().expect("made above");
            let desc = PassDesc {
                colors: &[(Load::ClearColor(clear_color), Store::Keep)],
                depth: None,
            };
            let mut pass = rec.begin_pass(target, &desc);
            self.record_calls(&mut pass, slot, ui_size, (extent.width, extent.height), calls);
        }
        rec.barrier(&[Barrier::texture(image, Access::COLOR_WRITE, Access::PRESENT)]);
        let done = rec.finish()?;
        // Out of date or resized: the next acquire makes new images.
        self.presenter.present(frame, done, acquired)?;
        Ok(())
    }

    /// The frame's GUI blocks: no level, identity transforms.
    fn write_blocks(&mut self, frame: &B::Frame<'_>, ui_size: (f32, f32), size: (u32, u32)) {
        let gui = GuiFrame::without_level(ui_size, (size.0.nearest_as::<f32>(), size.1.nearest_as::<f32>()));
        let transforms = DynamicTransforms {
            model_view: IDENTITY,
            texture: IDENTITY,
            color_modulator: [1.0; 4],
            model_offset: [0.0, 0.0, 0.0, glint_millis()],
        };
        let globals = Globals::of(&gui);
        let stride = STRIDE.wrapping_as::<usize>();
        let mut out = self.blocks.write(frame);
        let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
        put(0, as_bytes(std::slice::from_ref(&transforms)));
        put(stride, as_bytes(&projection(gui.gui_size.0, gui.gui_size.1)));
        put(2 * stride, as_bytes(std::slice::from_ref(&globals)));
    }

    /// Copies in what waits: the indices once, then new textures' pixels.
    fn record_uploads(&mut self, frame: &B::Frame<'_>, rec: &mut B::Recording<'_>) {
        if let Some(pattern) = self.pending_indices.take() {
            let (from, at) = self
                .staging
                .push(frame, as_bytes(&pattern), 4)
                .expect("staging prepared for the indices");
            rec.copy_buffer(
                from,
                self.indices,
                &[majestix_core::desc::BufferCopy {
                    src_offset: at,
                    dst_offset: 0,
                    size: (pattern.len() * 4) as u64,
                }],
            );
            rec.barrier(&[Barrier::buffer(self.indices, Access::COPY_WRITE, Access::INDEX_READ)]);
        }
        for (texture, pixels) in std::mem::take(&mut self.pending) {
            let (from, at) = self
                .staging
                .push(frame, pixels.as_raw(), 4)
                .expect("staging prepared for the textures");
            let region = Region::whole(Extent::new(pixels.width(), pixels.height()));
            rec.barrier(&[Barrier::texture(texture, Access::NONE, Access::COPY_WRITE)]);
            rec.copy_buffer_to_texture(from, at, texture, region);
            rec.barrier(&[Barrier::texture(texture, Access::COPY_WRITE, Access::SAMPLED_READ)]);
        }
    }

    /// `calls` into the open pass, in GUI coordinates spanning `ui_size`,
    /// on a target of `size` pixels.
    fn record_calls(
        &self,
        pass: &mut B::InPass<'_, '_>,
        slot: Slot,
        ui_size: (f32, f32),
        size: (u32, u32),
        calls: &[DrawCall],
    ) {
        if calls.is_empty() {
            return;
        }
        let push = [ui_size.0, ui_size.1];
        let pipeline_of = |call: &DrawCall| {
            if call.program == Program::Glint {
                self.glint_pipeline
            } else {
                self.pipelines[call.blend as usize]
            }
        };
        let mut bound = pipeline_of(&calls[0]);
        pass.bind_pipeline(bound);
        pass.push(0, &push);
        pass.bind_vertex_buffers(0, &[(self.vertices.buffer(), self.vertices.offset(slot))]);
        pass.bind_index_buffer(self.indices, 0, IndexType::U32);
        pass.bind_set(1, &self.gui_sets[slot.index as usize], &[]);
        let full = Rect { x: 0, y: 0, width: size.0, height: size.1 };
        let scale = (
            size.0.nearest_as::<f32>() / ui_size.0,
            size.1.nearest_as::<f32>() / ui_size.1,
        );
        let mut scissor = full;
        pass.set_scissor(&full);
        for call in calls {
            let wanted = call.scissor.map_or(full, |rect| scissor_pixels(rect, scale, size));
            if wanted != scissor {
                pass.set_scissor(&wanted);
                scissor = wanted;
            }
            let pipeline = pipeline_of(call);
            if pipeline != bound {
                pass.bind_pipeline(pipeline);
                pass.push(0, &push);
                bound = pipeline;
            }
            pass.bind_set(0, &self.textures[call.texture.0].set, &[]);
            pass.draw_indexed(call.count, 1, call.first, 0, 0);
        }
    }
}

impl<B: Backend> Drop for Ui2d<B> {
    fn drop(&mut self) {
        let _ = self.device.wait_idle();
        for (_, target) in self.targets.drain(..).flatten() {
            self.device.retire_target(target);
        }
        for loaded in self.textures.drain(..) {
            self.device.retire_bind_set(loaded.set);
            self.device.retire_texture(loaded.texture);
        }
        for set in self.gui_sets.drain(..) {
            self.device.retire_bind_set(set);
        }
        self.device.retire_texture(self.glint);
        for pipeline in self.pipelines {
            self.device.retire_pipeline(pipeline);
        }
        self.device.retire_pipeline(self.glint_pipeline);
        self.device.retire_sampler(self.sampler);
        self.device.retire_sampler(self.glint_sampler);
        self.device.retire_buffer(self.indices);
    }
}

/// A pipeline per blend mode, and the glint's, drawing into `format`.
fn create_pipelines<B: UiShaders>(
    device: &B::Device,
    format: Format,
) -> anyhow::Result<([B::Pipeline; 4], B::Pipeline)> {
    let pipeline = |frag, mode| -> anyhow::Result<B::Pipeline> {
        let colors = [ColorTarget {
            format,
            blend: Some(blend(mode)),
            mask: ColorMask::ALL,
        }];
        let bindings = [VertexBinding { binding: 0, stride: 20, rate: Rate::Vertex }];
        let attributes = [
            VertexAttribute { location: 0, binding: 0, format: Format::Rg32Sfloat, offset: 0 },
            VertexAttribute { location: 1, binding: 0, format: Format::Rg32Sfloat, offset: 8 },
            VertexAttribute { location: 2, binding: 0, format: Format::Rgba8Unorm, offset: 16 },
        ];
        Ok(device.create_graphics_pipeline(&Graphics {
            sets: &[&TEXTURE_SET, &GUI_SET],
            push: PUSH,
            vertex_bindings: &bindings,
            vertex_attributes: &attributes,
            colors: &colors,
            ..Graphics::new(
                Shader::new(B::ui_shader(device, UiShader::Vertex)),
                Some(Shader::new(B::ui_shader(device, frag))),
            )
        })?)
    };
    let built: Vec<B::Pipeline> = BLENDS
        .iter()
        .map(|&mode| pipeline(UiShader::Fragment, mode))
        .collect::<anyhow::Result<_>>()?;
    let pipelines: [B::Pipeline; 4] = built
        .try_into()
        .unwrap_or_else(|_| unreachable!("one pipeline per blend mode"));
    Ok((pipelines, pipeline(UiShader::GlintFragment, BlendMode::Alpha)?))
}

/// An RGBA8 texture of `rgba`'s size, sampled and copied into.
fn new_texture<B: Backend>(device: &B::Device, rgba: &RgbaImage) -> anyhow::Result<B::Texture> {
    Ok(device.create_texture(&TextureDesc::d2(
        Format::Rgba8Unorm,
        rgba.width(),
        rgba.height(),
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    ))?)
}

/// A GUI scissor `[x, y, w, h]` in pixels, cut to `size`: no negative
/// offsets.
fn scissor_pixels([x, y, w, h]: [f32; 4], scale: (f32, f32), size: (u32, u32)) -> Rect {
    let span = |start: f32, len: f32, scale: f32, max: u32| {
        let from = (start * scale).round().saturating_as::<i64>();
        let to = from + (len * scale).round().max(0.0).saturating_as::<i64>();
        let (from, to) = (from.clamp(0, max.into()), to.clamp(0, max.into()));
        (from.wrapping_as::<i32>(), (to - from).wrapping_as::<u32>())
    };
    let (x, width) = span(x, w, scale.0, size.0);
    let (y, height) = span(y, h, scale.1, size.1);
    Rect { x, y, width, height }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scissors_off_the_edge_keep_their_pixels_on_screen() {
        let size = (800, 600);
        let rect = |x, y, width, height| Rect { x, y, width, height };
        assert_eq!(scissor_pixels([10.0, 20.0, 30.0, 40.0], (2.0, 2.0), size), rect(20, 40, 60, 80));
        assert_eq!(scissor_pixels([-10.0, -5.0, 30.0, 40.0], (2.0, 2.0), size), rect(0, 0, 40, 70));
        assert_eq!(scissor_pixels([390.0, 290.0, 30.0, 40.0], (2.0, 2.0), size), rect(780, 580, 20, 20));
        assert_eq!(scissor_pixels([-50.0, 0.0, 20.0, -3.0], (2.0, 2.0), size), rect(0, 0, 0, 0));
    }
}

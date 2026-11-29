//! Pictures drawn on the GPU into a texture of their own, then shown by the
//! UI like any other texture: vanilla's `PictureInPictureRenderer` (the
//! entity in an inventory's box). They are drawn before the frame's pass,
//! with the world's pipelines, so they look like the world's entities.

use ash::vk;
use glam::{Mat4, Vec3};
use majestix_vk::{
    Barriers, Descriptor, Image, ImageDesc, ImageView, Pass, Priority, Recording, Scope, Target,
    ViewDesc, Write,
};
use rustc_hash::FxHashMap;

use super::frame::DEPTH_CLEAR;
use super::pipeline::world::{DrawLight, Mode};
use super::{Blending, EntityDraw, PassStart, Renderer, create_depth_image, texture};
use melon_base::gfx::{TextureId, pass};

/// One picture for this frame: `entities` drawn into `target`.
pub struct PictureDraw {
    /// A texture from [`Renderer::create_picture`].
    pub target: TextureId,
    /// From the draws' space ([`EntityDraw::model`]; their `origin` is not
    /// used) to clip space.
    pub view_proj: Mat4,
    pub entities: Vec<EntityDraw>,
    /// `textures/misc/enchanted_glint_{armor,item}.png`, for the foil.
    pub glint_armor: Option<TextureId>,
    pub glint_item: Option<TextureId>,
}

/// What a picture's colour texture needs besides itself.
struct Canvas {
    extent: vk::Extent2D,
    depth: (Image, ImageView),
    /// The texture's view and the depth's, drawn into with [`Pictures::pass`].
    target: Target,
}

impl Canvas {
    /// Destroyed once the frames that draw into it are done (the target
    /// retires its framebuffer as it drops).
    fn retire(self, device: &majestix_vk::Device) {
        drop(self.target);
        device.retire(self.depth.1);
        device.retire(self.depth.0);
    }
}

pub(super) struct Pictures {
    /// [`PassStart::Picture`]'s, compatible with the scene's: the world's
    /// pipelines draw in it.
    pass: Pass,
    canvases: FxHashMap<usize, Canvas>,
}

impl Pictures {
    pub(super) fn new(
        layer: &majestix_vk::Device,
        format: vk::Format,
        depth_format: vk::Format,
    ) -> anyhow::Result<Self> {
        let (color, depth) = super::context::attachments(PassStart::Picture, format, depth_format);
        Ok(Self {
            pass: Pass::new(layer, &[color], Some(depth))?,
            canvases: FxHashMap::default(),
        })
    }
}

impl Renderer {
    /// A `width`x`height` texture that [`PictureDraw`]s draw into. It shows
    /// nothing until drawn into: the UI only draws it in a frame that does.
    pub fn create_picture(&mut self, width: u32, height: u32) -> anyhow::Result<TextureId> {
        let extent = vk::Extent2D {
            width: width.max(1),
            height: height.max(1),
        };
        let (tex, canvas) = self.make_picture(extent)?;
        let id = self.put_texture(tex);
        self.pictures.canvases.insert(id.0, canvas);
        Ok(id)
    }

    fn make_picture(&self, extent: vk::Extent2D) -> anyhow::Result<(texture::Texture, Canvas)> {
        let layer = &self.layer.device;
        let color = layer.create_image(&ImageDesc {
            // Drawn into and sampled the same frame.
            priority: Priority::High,
            ..ImageDesc::d2(
                self.swapchain.format,
                extent.width,
                extent.height,
                vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            )
        })?;
        let view = match layer.create_image_view(&ViewDesc::d2(color)) {
            Ok(view) => view,
            Err(e) => {
                layer.retire(color);
                return Err(e.into());
            }
        };
        let retire_color = || {
            layer.retire(view);
            layer.retire(color);
        };
        let set = layer
            .create_descriptor_set(
                self.pipelines.layout,
                &[Write::new(
                    0,
                    Descriptor::sampled(view, self.textures.nearest_sampler),
                )],
            )
            .inspect_err(|_| retire_color())?;
        let depth = create_depth_image(layer, self.swapchain.depth_format, extent, false)
            .inspect_err(|_| {
                layer.retire(set);
                retire_color();
            })?;
        let target = match Target::new(&self.pictures.pass, &[view], Some(depth.1)) {
            Ok(target) => target,
            Err(e) => {
                layer.retire(depth.1);
                layer.retire(depth.0);
                layer.retire(set);
                retire_color();
                return Err(e.into());
            }
        };
        let tex = texture::Texture {
            image: color,
            view,
            set,
            mip_levels: 1,
            shared: false,
        };
        Ok((
            tex,
            Canvas {
                extent,
                depth,
                target,
            },
        ))
    }

    /// The size [`Self::create_picture`] made `id` with.
    pub fn picture_size(&self, id: TextureId) -> Option<(u32, u32)> {
        let extent = self.pictures.canvases.get(&id.0)?.extent;
        Some((extent.width, extent.height))
    }

    /// A freed texture's picture target goes with it, once no frame in
    /// flight draws into it.
    pub(super) fn retire_picture(&mut self, id: TextureId) {
        if let Some(canvas) = self.pictures.canvases.remove(&id.0) {
            canvas.retire(&self.layer.device);
        }
    }

    /// Draws every picture of the frame, before its main pass.
    pub(super) fn record_pictures(&self, rec: &mut Recording<'_>, pictures: &[PictureDraw]) {
        for picture in pictures {
            let Some(canvas) = self.pictures.canvases.get(&picture.target.0) else {
                continue;
            };
            let Some(texture) = self.textures.list.get(picture.target.0) else {
                continue;
            };
            self.record_picture(rec, picture, canvas, texture.image);
        }
    }

    fn record_picture(
        &self,
        rec: &mut Recording<'_>,
        picture: &PictureDraw,
        canvas: &Canvas,
        image: Image,
    ) {
        let clear_values = [
            vk::ClearValue {
                color: vk::ClearColorValue { float32: [0.0; 4] },
            },
            vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: DEPTH_CLEAR,
                    stencil: 0,
                },
            },
        ];
        let area = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: canvas.extent,
        };
        let undefined = vk::ImageLayout::UNDEFINED;
        rec.barrier(&Barriers {
            images: &[
                pass::color_in(image, undefined),
                pass::depth_in(canvas.depth.0, undefined),
            ],
            ..Barriers::default()
        });
        let cmd = rec.raw();
        let mut in_pass = rec.begin_pass(&canvas.target, &clear_values);
        in_pass.set_viewport(
            0,
            &[vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: canvas.extent.width as f32,
                height: canvas.extent.height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }],
        );
        in_pass.set_scissor(0, &[area]);
        self.recording.forget_all();
        // Opaque first, then the blended ones, as the world's entities.
        let mut entities: Vec<&EntityDraw> = picture.entities.iter().collect();
        entities.sort_by_key(|e| e.blend);
        for entity in entities {
            let (mode, layout) = match entity.blend {
                Blending::Opaque => (Mode::Opaque, self.pipelines.world.layout),
                Blending::Text => (Mode::Text, self.pipelines.text.layout),
                Blending::Translucent | Blending::Additive => (
                    Mode::EntityTranslucent,
                    self.pipelines.entity_translucent.layout,
                ),
            };
            let at = (picture.view_proj * entity.model, Vec3::ZERO);
            let [r, g, b] = entity.light.unwrap_or([1.0; 3]);
            let light = DrawLight::tint([r, g, b, entity.alpha]).overlaid(entity.overlay);
            // SAFETY: `device` is live, and the infos name only its own live handles.
            if unsafe { self.bind_world_pass(cmd, entity.atlas, mode) } {
                // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
                unsafe { self.draw_world_mesh(cmd, layout, entity.mesh, at, &light, None) };
            }
            if entity.glint.on() {
                let glint = if entity.glint.is_armor() {
                    picture.glint_armor
                } else {
                    picture.glint_item
                };
                if let Some(glint) = glint
                    // SAFETY: `device` is live, and the infos name only its own live handles.
                    && unsafe { self.bind_glint_pass(cmd, entity.atlas, glint) }
                {
                    // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
                    unsafe {
                        self.draw_world_mesh(
                            cmd,
                            self.pipelines.glint.layout,
                            entity.mesh,
                            at,
                            &light.glinted(entity.glint.scale()),
                            None,
                        )
                    };
                }
            }
        }
        drop(in_pass);
        // The UI samples it in the frame's pass.
        rec.barrier(&Barriers {
            images: &[pass::color_out(
                image,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                Scope::new(
                    vk::PipelineStageFlags2::FRAGMENT_SHADER,
                    vk::AccessFlags2::SHADER_SAMPLED_READ,
                ),
            )],
            ..Barriers::default()
        });
    }
}

/// From a picture's pixels (x right, y down, z toward the viewer, as
/// the GUI's `EntityPreview::view` places an entity)
/// to clip space. `depth` is how far from z = 0 the picture reaches.
pub fn pixel_projection(width: u32, height: u32, depth: f32) -> Mat4 {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    // Reverse Z: nearer is larger, the depth cleared to 0 is the farthest.
    Mat4::from_translation(Vec3::new(-1.0, -1.0, 0.5))
        * Mat4::from_scale(Vec3::new(2.0 / w, 2.0 / h, 0.5 / depth.max(1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture's corners land on clip space's, nearer is larger.
    #[test]
    fn pixels_map_onto_clip_space() {
        let projection = pixel_projection(100, 50, 10.0);
        let at = |x, y, z| projection.project_point3(Vec3::new(x, y, z));
        assert!(at(0.0, 0.0, 0.0).abs_diff_eq(Vec3::new(-1.0, -1.0, 0.5), 1e-6));
        assert!(at(100.0, 50.0, 0.0).abs_diff_eq(Vec3::new(1.0, 1.0, 0.5), 1e-6));
        assert!(at(0.0, 0.0, 10.0).z > at(0.0, 0.0, -10.0).z);
        assert!((at(0.0, 0.0, 10.0).z - 1.0).abs() < 1e-6);
        assert!(at(0.0, 0.0, -10.0).z.abs() < 1e-6);
    }
}

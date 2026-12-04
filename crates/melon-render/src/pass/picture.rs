//! Pictures drawn on the GPU into a texture of their own, then shown by the
//! UI like any other texture: vanilla's `PictureInPictureRenderer` (the
//! entity in an inventory's box). They are drawn before the frame's pass,
//! with the world's pipelines, so they look like the world's entities.

use glam::{Mat4, Vec3};
use majestix_core::backend::{
    Backend, Barrier, Device as _, Recording as RecordingOf, View,
};
use majestix_core::desc::{Access, Extent, Priority, TextureDesc, TextureUsage};
use majestix_vk::Vulkan;
use rustc_hash::FxHashMap;

use crate::pass::scene;
use crate::pipeline::world::{DrawLight, Mode};
use crate::{Blending, EntityDraw, PassStart, Renderer};
use melon_base::gfx::texture;
use melon_base::gfx::TextureId;
use miraculix::cast::Cast;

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
struct Canvas<B: Backend> {
    extent: Extent,
    depth: B::Texture,
    /// The texture and the depth.
    target: B::Target,
}

impl<B: Backend> Canvas<B> {
    /// Destroyed once the frames that draw into it are done.
    fn retire(self, device: &B::Device) {
        device.retire_target(self.target);
        device.retire_texture(self.depth);
    }
}

pub(crate) struct Pictures<B: Backend = Vulkan> {
    canvases: FxHashMap<usize, Canvas<B>>,
}

impl<B: Backend> Default for Pictures<B> {
    fn default() -> Self {
        Self {
            canvases: FxHashMap::default(),
        }
    }
}

/// A picture's texture and what draws into it.
type Made<B> = (texture::Texture<B>, Canvas<B>);

impl<P: crate::Platform> Renderer<P> {
    /// A `width`x`height` texture that [`PictureDraw`]s draw into. It shows
    /// nothing until drawn into: the UI only draws it in a frame that does.
    ///
    /// # Errors
    ///
    /// When the image can't be allocated.
    pub fn create_picture(&mut self, width: u32, height: u32) -> anyhow::Result<TextureId> {
        let extent = Extent::new(width.max(1), height.max(1));
        let (tex, canvas) = self.make_picture(extent)?;
        let id = self.put_texture(tex);
        self.pictures.canvases.insert(id.0, canvas);
        Ok(id)
    }

    fn make_picture(
        &self,
        extent: Extent,
    ) -> anyhow::Result<Made<P::B>> {
        let layer = &*self.device;
        let color = layer.create_texture(&TextureDesc {
            // Drawn into and sampled the same frame.
            priority: Priority::High,
            ..TextureDesc::d2(
                self.swapchain.format,
                extent.width,
                extent.height,
                TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED,
            )
        })?;
        let tex = texture::Texture::new(layer, color, self.memory.textures.nearest_sampler, 1)
            .inspect_err(|_| layer.retire_texture(color))?;
        let depth = super::depth_texture::<P::B>(layer, self.swapchain.depth_format, extent, false)
            .inspect_err(|_| tex.clone().retire(layer))?;
        let target = layer
            .create_target(&[View::whole(color)], Some(View::whole(depth)))
            .map_err(anyhow::Error::from)
            .and_then(|target| {
                scene::prepare::<P::B>(layer, &target, &[PassStart::Picture])?;
                Ok(target)
            })
            .inspect_err(|_| {
                layer.retire_texture(depth);
                tex.clone().retire(layer);
            })?;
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
    pub(crate) fn retire_picture(&mut self, id: TextureId) {
        if let Some(canvas) = self.pictures.canvases.remove(&id.0) {
            canvas.retire(&self.device);
        }
    }

    /// Draws every picture of the frame, before its main pass.
    pub(crate) fn record_pictures(&self, rec: &mut crate::RecOf<'_, P>, pictures: &[PictureDraw]) {
        for picture in pictures {
            let Some(canvas) = self.pictures.canvases.get(&picture.target.0) else {
                continue;
            };
            let Some(texture) = self.memory.textures.list.get(picture.target.0) else {
                continue;
            };
            self.record_picture(rec, picture, canvas, texture.texture);
        }
    }

    fn record_picture(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        picture: &PictureDraw,
        canvas: &Canvas<crate::Be<P>>,
        image: crate::TexOf<P>,
    ) {
        // Drawn into last frame, the colour sampled since.
        let color = Access::COLOR_WRITE | Access::SAMPLED_READ;
        RecordingOf::barrier(
            rec,
            &[
                Barrier::discard(image, color, Access::COLOR_WRITE),
                Barrier::discard(canvas.depth, Access::DEPTH_WRITE, Access::DEPTH_WRITE),
            ],
        );
        let mut in_pass = scene::begin::<P::B>(rec, &canvas.target, PassStart::Picture, [0.0; 4]);
        Self::set_view(&mut in_pass, canvas.extent);
        self.recording.forget_all();
        // Opaque first, then the blended ones, as the world's entities.
        let mut entities: Vec<&EntityDraw> = picture.entities.iter().collect();
        entities.sort_by_key(|e| e.blend);
        for entity in entities {
            let mode = match entity.blend {
                Blending::Opaque => Mode::Opaque,
                Blending::Text => Mode::Text,
                Blending::Translucent | Blending::Additive => Mode::EntityTranslucent,
            };
            let at = (picture.view_proj * entity.model, Vec3::ZERO);
            let [r, g, b] = entity.light.unwrap_or([1.0; 3]);
            let light = DrawLight::tint([r, g, b, entity.alpha]).overlaid(entity.overlay);
            if self.bind_world_pass(&mut in_pass, entity.atlas, mode) {
                self.draw_world_mesh(&mut in_pass, entity.mesh, at, &light, None);
            }
            if entity.glint.on() {
                let glint = if entity.glint.is_armor() {
                    picture.glint_armor
                } else {
                    picture.glint_item
                };
                if let Some(glint) = glint
                    && self.bind_glint_pass(&mut in_pass, entity.atlas, glint)
                {
                    self.draw_world_mesh(
                        &mut in_pass,
                        entity.mesh,
                        at,
                        &light.glinted(entity.glint.scale()),
                        None,
                    );
                }
            }
        }
        drop(in_pass);
        // The UI samples it in the frame's pass.
        let sampled = Barrier::texture(image, Access::COLOR_WRITE, Access::SAMPLED_READ);
        RecordingOf::barrier(rec, &[sampled]);
    }
}

/// From a picture's pixels (x right, y down, z toward the viewer, as
/// the GUI's `EntityPreview::view` places an entity)
/// to clip space. `depth` is how far from z = 0 the picture reaches.
#[must_use]
pub fn pixel_projection(width: u32, height: u32, depth: f32) -> Mat4 {
    let (w, h) = (
        width.max(1).nearest_as::<f32>(),
        height.max(1).nearest_as::<f32>(),
    );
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

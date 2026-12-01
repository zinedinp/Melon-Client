//! The fire on burning entities (`FlameFeatureRenderer`,
//! [`melon_world::entity::flame`]): one mesh per number of quads, kept
//! while the world is.

use glam::{IVec3, Mat4, Vec3};
use rustc_hash::FxHashMap;

use super::world_resources::WorldResources;
use melon_render::{Blending, EntityDraw, Glint, MeshId, PackId, RenderLayer, Renderer};
use melon_world::entity::flame;

#[derive(Default)]
pub(super) struct FlameMeshes {
    by_layers: FxHashMap<usize, MeshId>,
}

/// One burning entity's fire: its size (width, height), where its feet
/// are from the draw's block `origin`, the camera's yaw, and its light
/// (block light 15 at it).
pub(super) struct Burning {
    pub size: (f32, f32),
    pub feet: Vec3,
    pub origin: IVec3,
    pub camera_yaw: f32,
    pub light: [f32; 3],
}

impl FlameMeshes {
    /// The fire of `burning`, cut out on the block atlas.
    pub(super) fn draw(
        &mut self,
        renderer: &mut Renderer,
        assets: &WorldResources,
        burning: &Burning,
        out: &mut Vec<EntityDraw>,
    ) {
        let layers = flame::layers(burning.size);
        if layers == 0 {
            return;
        }
        let mesh = match self.by_layers.get(&layers) {
            Some(&mesh) => mesh,
            None => {
                let [Some(first), Some(second)] = flame::SPRITES.map(|id| assets.models.sprite(id))
                else {
                    return;
                };
                match renderer.upload_mesh(&flame::vertices(layers, [first, second])) {
                    Ok(mesh) => {
                        self.by_layers.insert(layers, mesh);
                        mesh
                    }
                    Err(e) => {
                        melon_base::warn!("Fire mesh failed: {e:#}");
                        return;
                    }
                }
            }
        };
        out.push(EntityDraw {
            pack: PackId::None,
            scroll: None,
            mesh,
            atlas: assets.atlas,
            model: Mat4::from_translation(burning.feet)
                * flame::model(burning.size, burning.camera_yaw),
            origin: burning.origin,
            layer: RenderLayer::Entities,
            blend: Blending::Opaque,
            light: Some(burning.light),
            overlay: 0.0,
            glint: Glint::None,
            alpha: 1.0,
        });
    }

    pub(super) fn clear(&mut self, renderer: &mut Renderer) {
        for (_, mesh) in self.by_layers.drain() {
            renderer.free_mesh(mesh);
        }
    }
}

//! The world border's wall (`WorldBorderRenderer`).

use glam::{DVec3, IVec3, Mat4};

use crate::render::ActiveRenderer;
use melon_base::gfx::TextureId;
use melon_render::{EntityDraw, MeshId, RenderLayer};
use melon_world::border::WorldBorder;
use miraculix::cast::Cast;

/// The texture slides once around in this many milliseconds.
const SCROLL_MILLIS: u128 = 3000;

/// The wall's sides as last built, kept while the border stays where it is
/// (`shouldRebuildWorldBorderBuffer`): rebuilt round a moving camera, the
/// north and east walls' `u` would shift with it.
struct Built {
    sides: [MeshId; 4],
    origin: IVec3,
    bounds: (f64, f64, f64, f64),
}

#[derive(Default)]
pub(super) struct BorderMesh {
    built: Option<Built>,
}

impl BorderMesh {
    /// The wall as seen from `camera`, `range` blocks around it, into `out`;
    /// `depth_far`: how far up and down from height 0 it reaches.
    pub(super) fn draw(
        &mut self,
        renderer: &mut ActiveRenderer,
        border: &WorldBorder,
        (camera, range, depth_far): (DVec3, f64, f64),
        texture: TextureId,
        out: &mut Vec<EntityDraw>,
    ) {
        let alpha = border.wall_alpha(camera, range);
        if alpha <= 0.0 {
            return;
        }
        let bounds = border.bounds();
        if self.built.as_ref().is_none_or(|b| b.bounds != bounds) {
            self.clear(renderer);
            let origin = camera.floor().as_ivec3();
            let mut sides = Vec::with_capacity(4);
            for quad in border.wall(camera, origin, range, depth_far) {
                match renderer.upload_mesh(&quad) {
                    Ok(mesh) => sides.push(mesh),
                    Err(e) => {
                        melon_base::warn!("World border mesh failed: {e:#}");
                        for mesh in sides {
                            renderer.free_mesh(mesh);
                        }
                        return;
                    }
                }
            }
            let Ok(sides) = <[MeshId; 4]>::try_from(sides) else {
                return;
            };
            self.built = Some(Built {
                sides,
                origin,
                bounds,
            });
        }
        let Some(built) = &self.built else { return };
        let tint = border.status().color().map(|c| f32::from(c) / 255.0);
        let offset = scroll_now();
        let shown = border.wall_sides(camera, range);
        for (mesh, _) in built.sides.iter().zip(shown).filter(|(_, on)| *on) {
            out.push(EntityDraw {
                item: "",
                pack: melon_render::PackId::None,
                scroll: Some([offset, offset]),
                alpha: alpha.nearest_as::<f32>(),
                mesh: *mesh,
                atlas: texture,
                model: Mat4::IDENTITY,
                origin: built.origin,
                layer: RenderLayer::Border,
                blend: melon_render::Blending::Overlay,
                light: Some(tint),
                overlay: 0.0,
                glint: melon_render::Glint::None,
            });
        }
    }

    pub(super) fn clear(&mut self, renderer: &mut ActiveRenderer) {
        if let Some(built) = self.built.take() {
            for mesh in built.sides {
                renderer.free_mesh(mesh);
            }
        }
    }
}

/// `Util.getMillis() % 3000 / 3000`.
fn scroll_now() -> f32 {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    (millis % SCROLL_MILLIS).nearest_as::<f32>() / SCROLL_MILLIS.nearest_as::<f32>()
}

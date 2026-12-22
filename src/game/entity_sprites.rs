//! What is drawn facing the camera rather than as a model: thrown items
//! (`ThrownItemRenderer`), firework rockets, ominous item spawners,
//! experience orbs and dragon fireballs. The orbs' and fireball's quads
//! are built once and turned by the draw's matrix.

use std::borrow::Cow;

use glam::{Mat4, Quat, Vec3};
use pumpkin_data::entity::EntityType;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

use super::entities::{EntityFrame, Placed, from_block, submit_item, submit_item_cluster};
use super::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_core::math::angle::{self, Rotation};
use melon_render::{Blending, EntityDraw, Glint, MeshId};
use melon_world::entity::appearance::ThingFlag;
use melon_world::entity::display;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::mobs::projectile::thrown_look;
use melon_world::entity::tracker::ClientEntity;
use melon_world::item_model::HandPose;
use melon_world::mesh::WorldVertex;
use miraculix::cast::Cast;

/// `ExperienceOrbRenderer.EXPERIENCE_ORB_LOCATION`.
pub(super) const ORB_TEXTURE: &str = "minecraft:entity/experience/experience_orb";
/// `DragonFireballRenderer.TEXTURE_LOCATION`.
pub(super) const DRAGON_FIREBALL_TEXTURE: &str = "minecraft:entity/enderdragon/dragon_fireball";

/// The orbs' eleven sizes on their sheet, and the fireball's quad.
#[derive(Default)]
pub(super) struct SpriteMeshes {
    orbs: [Option<MeshId>; 11],
    fireball: Option<MeshId>,
    /// Each lightning bolt's shape, by entity, and whether it was drawn
    /// this frame.
    bolts: rustc_hash::FxHashMap<i32, (Option<MeshId>, bool)>,
}

/// One camera-facing quad from `x0..x0 + 1` and `y0..y0 + 1` with the
/// texture's `u`/`v` rectangle, both sides.
fn quad(x0: f32, y0: f32, [u0, v0, u1, v1]: [f32; 4]) -> Vec<WorldVertex> {
    let corner = |x: f32, y: f32, u: f32, v: f32| WorldVertex::new([x, y, 0.0], [u, v], [1.0; 3]);
    let [a, b, c, d] = [
        corner(x0, y0, u0, v1),
        corner(x0 + 1.0, y0, u1, v1),
        corner(x0 + 1.0, y0 + 1.0, u1, v0),
        corner(x0, y0 + 1.0, u0, v0),
    ];
    vec![a, b, c, d, d, c, b, a]
}

/// `ExperienceOrbRenderer.submit`'s texture rectangle for `icon`.
fn orb_uv(icon: usize) -> [f32; 4] {
    let (col, row) = (
        (icon % 4).nearest_as::<f32>(),
        (icon / 4).nearest_as::<f32>(),
    );
    [
        col * 16.0 / 64.0,
        row * 16.0 / 64.0,
        (col * 16.0 + 16.0) / 64.0,
        (row * 16.0 + 16.0) / 64.0,
    ]
}

/// `ExperienceOrb.getIcon`: its picture by how much it is worth.
pub(super) fn orb_icon(value: i32) -> usize {
    const STEPS: [i32; 10] = [3, 7, 17, 37, 73, 149, 307, 617, 1237, 2477];
    STEPS.iter().filter(|&&step| value >= step).count()
}

/// `ExperienceOrbRenderer`'s shimmer: red and blue swing, green stays.
pub(super) fn orb_tint(age_in_ticks: f32) -> [f32; 3] {
    let rr = age_in_ticks / 2.0;
    let r = (f32::midpoint(angle::sin(rr), 1.0) * 255.0).saturating_as::<i32>();
    let b = ((angle::sin(rr + std::f32::consts::PI * 4.0 / 3.0) + 1.0) * 0.1 * 255.0)
        .saturating_as::<i32>();
    [
        r.nearest_as::<f32>() / 255.0,
        1.0,
        b.nearest_as::<f32>() / 255.0,
    ]
}

impl SpriteMeshes {
    fn upload(slot: &mut Option<MeshId>, renderer: &mut ActiveRenderer, quads: &[WorldVertex]) {
        if slot.is_none() {
            match renderer.upload_mesh(quads) {
                Ok(mesh) => *slot = Some(mesh),
                Err(e) => melon_base::warn!("Sprite mesh failed: {e:#}"),
            }
        }
    }

    fn orb(&mut self, renderer: &mut ActiveRenderer, icon: usize) -> Option<MeshId> {
        let icon = icon.min(10);
        Self::upload(
            &mut self.orbs[icon],
            renderer,
            &quad(-0.5, -0.25, orb_uv(icon)),
        );
        self.orbs[icon]
    }

    fn fireball(&mut self, renderer: &mut ActiveRenderer) -> Option<MeshId> {
        Self::upload(
            &mut self.fireball,
            renderer,
            &quad(-0.5, -0.25, [0.0, 0.0, 1.0, 1.0]),
        );
        self.fireball
    }

    /// A bolt's mesh: its shape comes from a seed of its own (vanilla's
    /// is the client's random too), here its UUID.
    fn bolt(&mut self, renderer: &mut ActiveRenderer, entity: &ClientEntity) -> Option<MeshId> {
        let (mesh, seen) = self.bolts.entry(entity.id).or_insert_with(|| {
            let seed = entity.uuid.as_u64_pair().1.wrapping_as::<i64>();
            let quads = melon_world::entity::lightning::quads(seed);
            let mesh = renderer
                .upload_mesh(&quads)
                .map_err(|e| melon_base::warn!("Lightning mesh failed: {e:#}"))
                .ok();
            (mesh, false)
        });
        *seen = true;
        *mesh
    }

    /// Frees the bolts not drawn since the last call.
    pub(super) fn end_frame(&mut self, renderer: &mut ActiveRenderer) {
        self.bolts.retain(|_, (mesh, seen)| {
            let keep = std::mem::take(seen);
            if !keep && let Some(mesh) = mesh.take() {
                renderer.free_mesh(mesh);
            }
            keep
        });
    }

    pub(super) fn clear(&mut self, renderer: &mut ActiveRenderer) {
        for mesh in self.orbs.iter_mut().chain([&mut self.fireball]) {
            if let Some(mesh) = mesh.take() {
                renderer.free_mesh(mesh);
            }
        }
        for (_, (mesh, _)) in self.bolts.drain() {
            if let Some(mesh) = mesh {
                renderer.free_mesh(mesh);
            }
        }
    }
}

/// `getDefaultItem` / `getItem`'s fallback: what a projectile shows when
/// the server never sent a stack (the default is not synced).
fn default_item(ty: &EntityType) -> Option<&'static Item> {
    let by_type: [(&EntityType, &'static Item); 11] = [
        (&EntityType::SNOWBALL, &Item::SNOWBALL),
        (&EntityType::ICE_BALL, &Item::ICE_BALL),
        (&EntityType::EGG, &Item::EGG),
        (&EntityType::ENDER_PEARL, &Item::ENDER_PEARL),
        (&EntityType::EXPERIENCE_BOTTLE, &Item::EXPERIENCE_BOTTLE),
        (&EntityType::SPLASH_POTION, &Item::SPLASH_POTION),
        (&EntityType::LINGERING_POTION, &Item::LINGERING_POTION),
        (&EntityType::EYE_OF_ENDER, &Item::ENDER_EYE),
        (&EntityType::FIREBALL, &Item::FIRE_CHARGE),
        (&EntityType::SMALL_FIREBALL, &Item::FIRE_CHARGE),
        (&EntityType::FIREWORK_ROCKET, &Item::FIREWORK_ROCKET),
    ];
    by_type
        .into_iter()
        .find(|(t, _)| t.id == ty.id)
        .map(|(_, item)| item)
}

/// The stack a thrown item, rocket or spawner shows.
pub(super) fn shown_item(entity: &ClientEntity) -> Option<Cow<'_, ItemStack>> {
    if !matches!(
        entity.kind,
        EntityKind::ThrownItem | EntityKind::FireworkRocket | EntityKind::OminousItemSpawner
    ) {
        return None;
    }
    if !entity.item.is_empty() {
        return Some(Cow::Borrowed(&entity.item));
    }
    default_item(entity.ty).map(|item| Cow::Owned(ItemStack::new(1, item)))
}

/// The camera's turn (`CameraRenderState.orientation`).
fn facing(view: (f32, f32)) -> Mat4 {
    Mat4::from_quat(display::orientation(3, (0.0, 0.0), view))
}

/// A sprite's draw: `mesh` with `atlas`, placed by `model`.
fn sprite_draw(
    (mesh, atlas): (MeshId, melon_base::gfx::TextureId),
    model: Mat4,
    placed: Placed,
    (alpha, blend, light): (f32, Blending, [f32; 3]),
) -> EntityDraw {
    EntityDraw {
        item: "",
        pack: melon_render::PackId::None,
        scroll: None,
        alpha,
        mesh,
        atlas,
        model,
        origin: placed.origin,
        layer: placed.layer,
        blend,
        light: Some(light),
        overlay: 0.0,
        glint: Glint::None,
    }
}

/// The draws of a sprite-like entity at `feet` (relative to the draw's
/// block): `view` is the camera's yaw and pitch.
pub(super) fn submit(
    sprites: &mut SpriteMeshes,
    renderer: &mut ActiveRenderer,
    assets: &WorldResources,
    entity: &ClientEntity,
    placed: Placed,
    frame: EntityFrame<'_>,
    out: &mut Vec<EntityDraw>,
) {
    let (partial, view) = (frame.partial, frame.angles);
    let feet = from_block(entity.pos(partial), placed.origin);
    let at = Mat4::from_translation(feet);
    let age = entity.age_in_ticks(partial);
    match entity.kind {
        EntityKind::ThrownItem => {
            let Some(stack) = shown_item(entity) else {
                return;
            };
            let (scale, _) = thrown_look(entity.ty);
            let m = at * Mat4::from_scale(Vec3::splat(scale)) * facing(view);
            submit_item(assets, &*stack, HandPose::Ground, false, m, placed, out);
        }
        EntityKind::FireworkRocket => {
            let Some(stack) = shown_item(entity) else {
                return;
            };
            let mut m = at * facing(view);
            if entity.appearance.thing.flags.on(ThingFlag::ShotAtAngle) {
                m = m * Mat4::rot_z_deg(180.0) * Mat4::rot_y_deg(180.0) * Mat4::rot_x_deg(90.0);
            }
            submit_item(assets, &*stack, HandPose::Ground, false, m, placed, out);
        }
        EntityKind::OminousItemSpawner => {
            let Some(stack) = shown_item(entity) else {
                return;
            };
            let mut m = at;
            if age <= 50.0 {
                m *= Mat4::from_scale(Vec3::splat(age.min(50.0) / 50.0));
            }
            let spin = angle::wrap_degrees(age * 40.0);
            m *= Mat4::from_quat(Quat::from_rotation_y(spin.to_radians()));
            // `submitMultipleFromCount` at full light.
            let lit = Placed {
                light: [1.0; 3],
                ..placed
            };
            submit_item_cluster(assets, &stack, m, lit, out);
        }
        EntityKind::ExperienceOrb => {
            let (Some(mesh), Some(texture)) = (
                sprites.orb(renderer, orb_icon(entity.appearance.thing.xp_value)),
                assets.mobs.texture(ORB_TEXTURE),
            ) else {
                return;
            };
            let tint = orb_tint(age);
            out.push(sprite_draw(
                (mesh, texture),
                at * Mat4::from_translation(Vec3::new(0.0, 0.1, 0.0))
                    * facing(view)
                    * Mat4::from_scale(Vec3::splat(0.3)),
                placed,
                (
                    128.0 / 255.0,
                    Blending::Translucent,
                    std::array::from_fn(|i| placed.light[i] * tint[i]),
                ),
            ));
        }
        EntityKind::LightningBolt => {
            let Some(mesh) = sprites.bolt(renderer, entity) else {
                return;
            };
            out.push(sprite_draw(
                (mesh, renderer.white_texture()),
                at,
                placed,
                (1.0, Blending::Additive, [1.0; 3]),
            ));
        }
        EntityKind::DragonFireball => {
            let (Some(mesh), Some(texture)) = (
                sprites.fireball(renderer),
                assets.mobs.texture(DRAGON_FIREBALL_TEXTURE),
            ) else {
                return;
            };
            out.push(sprite_draw(
                (mesh, texture),
                at * Mat4::from_scale(Vec3::splat(2.0)) * facing(view),
                placed,
                (1.0, Blending::Opaque, placed.light),
            ));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbs_grow_with_their_worth() {
        assert_eq!(orb_icon(1), 0);
        assert_eq!(orb_icon(3), 1);
        assert_eq!(orb_icon(16), 2);
        assert_eq!(orb_icon(17), 3);
        assert_eq!(orb_icon(2477), 10);
        assert_eq!(orb_icon(i32::MAX), 10);
    }

    #[test]
    fn the_last_orb_sits_on_the_sheets_third_row() {
        assert_eq!(orb_uv(10), [0.5, 0.5, 0.75, 0.75]);
    }

    #[test]
    fn a_snowball_without_data_shows_a_snowball() {
        assert_eq!(
            default_item(&EntityType::SNOWBALL).unwrap().id,
            Item::SNOWBALL.id
        );
        assert_eq!(
            default_item(&EntityType::ICE_BALL).unwrap().id,
            Item::ICE_BALL.id
        );
        assert!(default_item(&EntityType::OMINOUS_ITEM_SPAWNER).is_none());
    }
}

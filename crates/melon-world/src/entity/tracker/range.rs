//! How far off an entity is drawn.

use glam::DVec3;
use miraculix::cast::Cast;
use pumpkin_data::entity::EntityType;

use super::ClientEntity;
use crate::entity::appearance::ThingFlag;
use crate::entity::kind::EntityKind;

/// Blocks of range per block of size.
const RANGE: f32 = 64.0;
/// `MIN_CAMERA_DISTANCE_SQUARED`: a projectile just thrown isn't drawn in the thrower's face.
const THROWN_MIN_DISTANCE_SQR: f32 = 12.25;

impl ClientEntity {
    /// Whether it is close enough to `camera` to be drawn (`Entity.shouldRender`).
    pub fn in_draw_range(&self, camera: DVec3, partial: f32, view_scale: f32) -> bool {
        let distance_sqr = self
            .pos(partial)
            .distance_squared(camera)
            .nearest_as::<f32>();
        self.draws_at_sqr_distance(distance_sqr, view_scale)
    }

    /// `Entity.shouldRenderAtSqrDistance`; `view_scale`:
    /// [`LevelSettings::view_scale`](crate::level_settings::LevelSettings::view_scale).
    pub fn draws_at_sqr_distance(&self, distance_sqr: f32, view_scale: f32) -> bool {
        use EntityKind as K;
        let thrown = self.kind == K::ThrownItem || *self.ty == EntityType::WIND_CHARGE;
        if thrown && self.age < 2 && distance_sqr < THROWN_MIN_DISTANCE_SQR {
            return false;
        }
        let (width, height) = self.size();
        let size = (width + height + width) / 3.0;
        let range = match self.kind {
            K::Phantom | K::Trident => return true,
            K::EndCrystal if self.appearance.thing.beam_target.is_some() => return true,
            K::FireworkRocket if self.appearance.thing.flags.on(ThingFlag::Attached) => {
                return false;
            }
            K::ItemDisplay | K::BlockDisplay | K::TextDisplay => {
                self.display.as_deref().map_or(1.0, |d| d.view_range) * RANGE * view_scale
            }
            K::Player | K::Arrow | K::SpectralArrow => size * 10.0 * RANGE * view_scale,
            K::ItemFrame | K::GlowItemFrame => 16.0 * RANGE * view_scale,
            K::LightningBolt => RANGE * view_scale,
            K::ArmorStand if size == 0.0 => 4.0 * RANGE,
            K::ArmorStand | K::ThrownItem | K::WitherSkull | K::DragonFireball | K::WindCharge => {
                size * 4.0 * RANGE
            }
            K::FireworkRocket | K::FishingBobber => RANGE,
            K::ShulkerBullet => 128.0,
            K::LeashKnot => 32.0,
            _ => size * RANGE * view_scale,
        };
        distance_sqr < range * range
    }

    /// `EntityRenderer.affectedByCulling`, and the renderers that skip the frustum test:
    /// whether it is hidden outside the view.
    pub fn affected_by_culling(&self) -> bool {
        match self.kind {
            EntityKind::LightningBolt | EntityKind::EnderDragon | EntityKind::FishingBobber => {
                false
            }
            EntityKind::EndCrystal => self.appearance.thing.beam_target.is_none(),
            kind if kind.is_display() => self
                .display
                .as_deref()
                .is_some_and(|d| d.width != 0.0 && d.height != 0.0),
            _ => true,
        }
    }
}

//! What a tracked entity looks like this frame.

use super::{
    Aabb, ClientEntity, DVec3, EntityKind, LivingRenderState, Lying, MAX_SWELL, Vec3, feline,
    horse, mobs, ride, rot_lerp, wrap_degrees,
};
use crate::entity::appearance::AppearanceFlag;
use crate::entity::appearance::ThingFlag;
use crate::entity::tracker::EntityMark;
use miraculix::cast::Cast;

/// `LivingEntity.SLEEPING_DIMENSIONS`: its width, height and eye height, whatever the scale.
const SLEEPING_SIZE: f32 = 0.2;

impl ClientEntity {
    pub fn pos(&self, partial: f32) -> DVec3 {
        self.prev_pos.lerp(self.pos, f64::from(partial))
    }

    /// Width and height (`EntityType.dimensions`, halved for babies).
    pub fn size(&self) -> (f32, f32) {
        if self.kind == EntityKind::ArmorStand && self.appearance.stand_marker() {
            return (0.0, 0.0);
        }
        if let Some(display) = &self.display {
            return (display.width, display.height);
        }
        if self.kind == EntityKind::Interaction {
            let b = self.interaction.unwrap_or_default();
            return (b.width, b.height);
        }
        if self.appearance.sleeping() {
            return (SLEEPING_SIZE, SLEEPING_SIZE);
        }
        let scale = self.scale() * self.entity_scale();
        let [w, h] = self.ty.dimension;
        (w * scale, h * scale)
    }

    /// `LivingEntity.getScale`: the `scale` attribute, as `sanitizeScale`
    /// keeps it (a dragon's always 1, a shulker's at most 3); 1 for what
    /// isn't living.
    pub(crate) fn entity_scale(&self) -> f32 {
        if !self.is_living() {
            return 1.0;
        }
        match self.kind {
            EntityKind::EnderDragon => 1.0,
            EntityKind::Shulker => self.scale_attribute.min(3.0),
            _ => self.scale_attribute,
        }
    }

    /// What the type's dimensions are multiplied by.
    pub fn scale(&self) -> f32 {
        if self.kind.is_cube() {
            // `AbstractCubeMob.getDefaultDimensions`: by size alone, a baby
            // sulfur cube is simply size 1.
            self.appearance.size.nearest_as::<f32>()
        } else if self.kind == EntityKind::Phantom {
            // `Phantom.getDefaultDimensions`.
            crate::entity::mobs::phantom::size_scale(self.appearance.size)
        } else if self.appearance.flags.on(AppearanceFlag::Baby)
            || (self.kind == EntityKind::ArmorStand && self.appearance.stand_small())
        {
            0.5
        } else {
            1.0
        }
    }

    /// Whether it is a `LivingEntity`, which has attributes.
    pub fn is_living(&self) -> bool {
        !self.ty.attributes.is_empty()
    }

    /// The bounding box this frame.
    pub fn bounds(&self, partial: f32) -> (DVec3, DVec3) {
        let feet = self.pos(partial);
        let (mut w, mut h) = self.size();
        if self.kind == EntityKind::ArmorStand && self.appearance.stand_marker() {
            [w, h] = self.ty.dimension;
        }
        let half = DVec3::new(f64::from(w) / 2.0, 0.0, f64::from(w) / 2.0);
        (feet - half, feet + half + DVec3::Y * f64::from(h))
    }

    /// Where it stands this tick, for a click's hit point.
    pub fn tick_pos(&self) -> DVec3 {
        self.pos
    }

    /// Where it stood the tick before (`xo`, `yo`, `zo`).
    pub fn prev_tick_pos(&self) -> DVec3 {
        self.prev_pos
    }

    /// `getDeltaMovement`, per tick.
    pub fn velocity(&self) -> DVec3 {
        self.velocity
    }

    /// `Entity.blocksBuilding`.
    pub fn blocks_building(&self) -> bool {
        if self.is_living() {
            return self.appearance.health > 0.0 && self.kind != EntityKind::ArmorStand
                || self.kind == EntityKind::ArmorStand && !self.appearance.stand_marker();
        }
        matches!(self.kind, EntityKind::Boat)
    }

    /// The box that stops a player walking into it (`canBeCollidedWith`).
    pub(crate) fn collider(&self, other_feet: f64) -> Option<Aabb> {
        self.collider_for(other_feet, EntityKind::Player)
    }

    /// `canBeCollidedWith(other)`: the box that stops `other`, its feet at `other_feet`.
    pub(crate) fn collider_for(&self, other_feet: f64, other: EntityKind) -> Option<Aabb> {
        if self.appearance.health <= 0.0 && self.is_living() {
            return None;
        }
        let (w, h) = self.size();
        let bounds = Aabb::at_feet(self.pos, f64::from(w), f64::from(h));
        let solid = match self.kind {
            // `Shulker.canBeCollidedWith`: alive, which the check above holds.
            EntityKind::Boat | EntityKind::Shulker => true,
            EntityKind::HappyGhast => {
                !self.appearance.flags.on(AppearanceFlag::Baby)
                    && ((other == EntityKind::Player && other_feet >= bounds.max.y)
                        || (!self.passengers.is_empty() && other == EntityKind::HappyGhast)
                        || self.appearance.flags.on(AppearanceFlag::GhastStaysStill))
            }
            _ => false,
        };
        solid.then_some(bounds)
    }

    /// The box the crosshair hits (`getBoundingBox` at this tick's position).
    pub fn pick_box(&self) -> Option<Aabb> {
        if !self.marks.on(EntityMark::Pickable)
            || (self.kind == EntityKind::ArmorStand && self.appearance.stand_marker())
        {
            return None;
        }
        let (w, h) = self.size();
        Some(Aabb::at_feet(self.pos, f64::from(w), f64::from(h)))
    }

    /// This entity as something to ride: what its seats depend on.
    pub(crate) fn as_vehicle(&self) -> ride::Vehicle<'_> {
        ride::Vehicle {
            ty: self.ty,
            baby: self.appearance.flags.on(AppearanceFlag::Baby),
            yaw: self.yaw,
            scale: 1.0,
            rearing: if self.kind.is_equine() {
                self.equine.0.stand
            } else {
                0.0
            },
        }
    }

    /// The body turn of a living entity, last tick's and this tick's.
    pub(crate) fn body_turn(&self) -> Option<(f32, f32)> {
        self.is_living().then_some((self.prev_body, self.body))
    }

    /// What a projectile's, crystal's or fangs' `setupAnim` reads (vanilla's degrees).
    pub(crate) fn thing_pose(&self, partial: f32) -> mobs::projectile::ThingPose {
        mobs::projectile::ThingPose {
            y_rot: self.yaw_degrees(partial),
            x_rot: self.pitch_degrees(partial),
            age_in_ticks: self.age_in_ticks(partial),
            bite: mobs::projectile::bite_progress(self.fangs_life, partial),
            shake: if self.arrow_shake > 0 {
                self.arrow_shake.nearest_as::<f32>() - partial
            } else {
                0.0
            },
            shows_bottom: self.appearance.thing.flags.on(ThingFlag::ShowBottom),
        }
    }

    pub fn yaw_degrees(&self, partial: f32) -> f32 {
        rot_lerp(partial, self.prev_yaw, self.yaw)
    }

    pub fn pitch_degrees(&self, partial: f32) -> f32 {
        self.prev_pitch + (self.pitch - self.prev_pitch) * partial
    }

    /// A hit vehicle's shake (`state.hurtTime`, `damageTime`, `hurtDir`).
    pub(crate) fn vehicle_shake(&self, partial: f32) -> mobs::vehicle::Shake {
        let a = &self.appearance;
        mobs::vehicle::Shake {
            hurt: a.vehicle_hurt.nearest_as::<f32>() - partial,
            damage: (a.vehicle_damage - partial).max(0.0),
            dir: a.vehicle_hurt_dir,
        }
    }

    /// Where a boat's paddles are.
    pub fn rowing(&self, partial: f32) -> mobs::vehicle::Rowing {
        self.paddles.rowing(self.appearance.paddles, partial)
    }

    /// `getPreciseBodyRotation`.
    pub fn body_yaw(&self, partial: f32) -> f32 {
        rot_lerp(partial, self.prev_body, self.body)
    }

    /// `Cat.getLieDownAmount` and the other two, between ticks.
    pub(crate) fn feline_amounts(&self, partial: f32) -> feline::Amounts {
        feline::Amounts::lerp(self.feline.0, self.feline.1, partial)
    }

    /// `AbstractHorse.getEatAnim` and the other two, between ticks.
    pub(crate) fn equine_amounts(&self, partial: f32) -> horse::Amounts {
        horse::Amounts::lerp(self.equine.0, self.equine.1, partial)
    }

    /// `Wolf.getHeadRollAngle`.
    pub fn head_roll(&self, partial: f32) -> f32 {
        let angle = self.interest.0 + (self.interest.1 - self.interest.0) * partial;
        let factor = if self.kind == EntityKind::Fox {
            0.11
        } else {
            0.15
        };
        angle * factor * melon_core::math::angle::PI
    }

    /// `Fox.getCrouchAmount`.
    pub(crate) fn fox_crouch(&self, partial: f32) -> f32 {
        self.fox_crouch.0 + (self.fox_crouch.1 - self.fox_crouch.0) * partial
    }

    /// `PolarBear.getStandingAnimationScale`.
    pub(crate) fn polar_stand(&self, partial: f32) -> f32 {
        (self.polar_stand.0 + (self.polar_stand.1 - self.polar_stand.0) * partial) / 6.0
    }

    /// How long the armadillo has been in its synced state.
    pub(crate) fn armadillo_ticks(&self) -> u32 {
        self.armadillo_ticks
    }

    /// `LivingEntity.getTicksUsingItem(partial)`.
    pub(crate) fn ticks_using_item(&self, partial: f32) -> f32 {
        if self.using_ticks == 0 {
            0.0
        } else {
            self.using_ticks.nearest_as::<f32>() + partial
        }
    }

    /// `getEyePosition`: where its light is sampled.
    pub fn eye(&self, partial: f32) -> Vec3 {
        self.pos(partial).as_vec3() + Vec3::Y * self.eye_height()
    }

    /// `getEyePosition` in doubles, which hold it far out.
    pub fn eye_exact(&self, partial: f32) -> DVec3 {
        self.pos(partial) + DVec3::Y * f64::from(self.eye_height())
    }

    /// A boat's bubble column rock to draw (`getBubbleAngle`), none under water.
    #[must_use]
    pub fn bubble_angle(&self, partial: f32) -> f32 {
        if self.in_water {
            return 0.0;
        }
        self.mount().map_or(0.0, |m| m.wobble.angle(partial))
    }

    pub(super) fn eye_height(&self) -> f32 {
        if self.appearance.sleeping() {
            SLEEPING_SIZE
        } else {
            self.ty.eye_height * self.scale()
        }
    }

    /// `Entity.getViewVector`.
    pub fn view_vector(&self, partial: f32) -> Vec3 {
        let yaw = rot_lerp(partial, self.prev_head, self.head).to_radians();
        let pitch = (self.prev_pitch + (self.pitch - self.prev_pitch) * partial).to_radians();
        Vec3::new(
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        )
    }

    /// `extractRenderState`.
    pub fn living_state(&self, partial: f32) -> LivingRenderState {
        let head = rot_lerp(partial, self.prev_head, self.head);
        let body = match self.vehicle_body {
            Some((before, now)) => {
                let mount = rot_lerp(partial, before, now);
                let turn = wrap_degrees(head - mount).clamp(-85.0, 85.0);
                head - turn + if turn.abs() > 50.0 { turn * 0.2 } else { 0.0 }
            }
            None => rot_lerp(partial, self.prev_body, self.body),
        };
        let age = self.age.nearest_as::<f32>() + partial;
        let riding = self.vehicle.is_some();
        let shake = if self.appearance.shaking() {
            (age.floor() * 3.25).cos() * melon_core::math::angle::PI * 0.4
        } else {
            0.0
        };
        let scale = self.entity_scale();
        let upside_down = self.upside_down().then(|| self.size().1);
        let invert = if upside_down.is_some() { -1.0 } else { 1.0 };
        LivingRenderState {
            position: self.pos(partial).as_vec3(),
            body_rot: body - 180.0 + shake,
            y_rot: wrap_degrees(head - body) * invert,
            x_rot: (self.prev_pitch + (self.pitch - self.prev_pitch) * partial) * invert,
            walk_position: if riding {
                0.0
            } else {
                self.walk.position(partial)
            },
            walk_speed: if riding {
                0.0
            } else {
                self.walk.speed(partial)
            },
            age_in_ticks: age,
            death_time: if self.death_time > 0 {
                self.death_time.nearest_as::<f32>() + partial
            } else {
                0.0
            },
            hurt: self.hurt_time > 0 || self.death_time > 0,
            baby: self.appearance.flags.on(AppearanceFlag::Baby),
            riding,
            swim: self.swim(partial),
            lying: self.appearance.sleeping().then(|| Lying {
                bed: self.bed,
                eye_height: self.ty.eye_height * self.scale() * scale,
            }),
            upside_down,
            scale,
        }
    }

    /// `Creeper.getSwelling`: 0 to about 1 as the fuse burns.
    pub fn swelling(&self, partial: f32) -> f32 {
        let swell = self.prev_swell.nearest_as::<f32>()
            + (self.swell - self.prev_swell).nearest_as::<f32>() * partial;
        swell / (MAX_SWELL - 2).nearest_as::<f32>()
    }

    /// `ChickenRenderState.flap` and `flapSpeed`.
    pub fn flap(&self, partial: f32) -> (f32, f32) {
        (
            self.prev_flap + (self.flap - self.prev_flap) * partial,
            self.prev_flap_speed + (self.flap_speed - self.prev_flap_speed) * partial,
        )
    }
}

//! What a tracked entity looks like this frame.

use super::{
    Aabb, ClientEntity, DVec3, EntityKind, LivingRenderState, Lying, MAX_SWELL, Vec3, feline,
    horse, mobs, ride, rot_lerp, wrap_degrees,
};
use crate::entity::appearance::AppearanceFlag;
use crate::entity::appearance::ThingFlag;
use crate::entity::avatar_rotations::Flight;
use crate::entity::cape::{BackPose, CapeInput};
use crate::entity::tracker::EntityMark;
use melon_core::math::euler::Look;
use miraculix::cast::Cast;
use pumpkin_data::data_component_impl::MapIdImpl;

/// `LivingEntity.SLEEPING_DIMENSIONS`: its width, height and eye height, whatever the scale.
const SLEEPING_SIZE: f32 = 0.2;

/// `Avatar.POSES` past standing: fall flying, swimming and the spin attack
/// 0.6 high, crouching 1.5, dying a fixed 0.2.
fn avatar_pose_size(pose: i32, scale: f32) -> Option<(f32, f32)> {
    match pose {
        1 | 3 | 4 => Some((0.6 * scale, 0.6 * scale)),
        5 => Some((0.6 * scale, 1.5 * scale)),
        7 => Some((0.2, 0.2)),
        _ => None,
    }
}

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
        if matches!(self.kind, EntityKind::Player | EntityKind::Mannequin)
            && let Some(size) = avatar_pose_size(self.appearance.pose, scale)
        {
            return size;
        }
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

    /// `elytraRotX/Y/Z` at `partial`.
    pub fn elytra_rot(&self, partial: f32) -> glam::Vec3 {
        self.gear.back.elytra.rot(partial)
    }

    /// Its wings' angles and cape's swing; `body_yaw` and `flight` as its pose has them.
    /// Only the local player walks (`addWalkedDistance`), so no stride flaps it.
    pub fn back_pose(&self, partial: f32, body_yaw: f32, flight: Flight) -> BackPose {
        let back = &self.gear.back;
        BackPose {
            invisible: self.appearance.invisible(),
            ..back.pose(
                partial,
                CapeInput {
                    position: self.pos(partial),
                    body_yaw,
                    fall_flying_time: flight.fall_flying.unwrap_or(partial),
                    bob: back.cloak.bob(partial),
                    walk_distance: 0.0,
                },
            )
        }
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

    /// `getBoundingBox`: its box where it stands this tick.
    pub fn bounding_box(&self) -> Aabb {
        let (w, h) = self.size();
        Aabb::at_feet(self.pos, f64::from(w), f64::from(h))
    }

    /// `ClientAvatarState.getInterpolatedBob`; 0 for what isn't an avatar.
    pub fn avatar_bob(&self, partial: f32) -> f32 {
        self.gear.back.cloak.bob(partial)
    }

    /// `Illusioner.getIllusionOffsets` of an invisible illusioner; `None` when it draws once.
    pub fn illusion_offsets(
        &self,
        partial: f32,
    ) -> Option<[DVec3; crate::entity::illusion::IMAGES]> {
        let illusion = self.illusion.as_deref()?;
        self.appearance
            .invisible()
            .then(|| illusion.offsets(partial))
    }

    /// `LivingEntity.hurtTime`, `deathTime` and `getHurtDir`.
    pub const fn hurt_and_death(&self) -> (i32, i32, f32) {
        (
            self.wince.hurt_time,
            self.wince.death_time,
            self.wince.hurt_dir,
        )
    }

    /// The box the crosshair hits (`getBoundingBox` at this tick's position).
    pub fn pick_box(&self) -> Option<Aabb> {
        if !self.marks.on(EntityMark::Pickable)
            || (self.kind == EntityKind::ArmorStand && self.appearance.stand_marker())
        {
            return None;
        }
        if matches!(
            self.kind,
            EntityKind::Painting
                | EntityKind::ItemFrame
                | EntityKind::GlowItemFrame
                | EntityKind::LeashKnot
        ) {
            return self.attached_box();
        }
        let (w, h) = self.size();
        Some(Aabb::at_feet(self.pos, f64::from(w), f64::from(h)))
    }

    /// `BlockAttachedEntity.recalculateBoundingBox` for what hangs on a
    /// block, from that block (`BlockPos.containing` of the synced position,
    /// its lower corner) and the spawn data's facing; `None` without a
    /// usable facing or variant.
    fn attached_box(&self) -> Option<Aabb> {
        let block = self.pos.floor();
        let center = block + DVec3::splat(0.5);
        let facing = attached::step(self.hang);
        match self.kind {
            EntityKind::Painting => {
                let variant = crate::entity::painting::variant(self.appearance.thing.variant)?;
                let step = facing.filter(|step| step.y == 0.0)?;
                Some(attached::painting(
                    center,
                    step,
                    variant.width(),
                    variant.height(),
                ))
            }
            EntityKind::ItemFrame | EntityKind::GlowItemFrame => {
                let map = self.item.get_data_component::<MapIdImpl>().is_some();
                Some(attached::item_frame(center, facing?, map))
            }
            EntityKind::LeashKnot => {
                // `LeashFenceKnotEntity.recalculateBoundingBox`.
                let [w, h] = self.ty.dimension;
                let feet = block + DVec3::new(0.5, 0.375, 0.5);
                Some(Aabb::at_feet(feet, f64::from(w), f64::from(h)))
            }
            _ => None,
        }
    }

    /// `Entity.getPickRadius`: a pickable projectile's box is a block bigger.
    pub fn pick_radius(&self) -> f64 {
        let projectile = self.kind == EntityKind::ShulkerBullet
            || matches!(
                self.ty.resource_name,
                "fireball" | "wind_charge" | "breeze_wind_charge"
            );
        if projectile { 1.0 } else { 0.0 }
    }

    /// `Entity.canBePickedFromInside`: not a sulfur cube holding a block.
    pub fn picked_from_inside(&self) -> bool {
        self.kind != EntityKind::SulfurCube
            || self
                .equipment
                .get(crate::entity::wire::EquipmentSlot::Body)
                .is_empty()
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

    /// `Entity.getEyeHeight`.
    #[must_use]
    pub fn eye_height(&self) -> f32 {
        if self.appearance.sleeping() {
            SLEEPING_SIZE
        } else {
            self.ty.eye_height * self.scale()
        }
    }

    /// `getViewYRot` and `getViewXRot`: a living entity's head turn, else its body's.
    #[must_use]
    pub fn view_look(&self, partial: f32) -> Look {
        let yaw = if self.is_living() {
            rot_lerp(partial, self.prev_head, self.head)
        } else {
            self.yaw_degrees(partial)
        };
        Look::new(yaw, self.pitch_degrees(partial))
    }

    /// `Camera.alignWithEntity`'s `getScale` and `CAMERA_DISTANCE`: 1 and 4 for what isn't living.
    #[must_use]
    pub fn camera_reach(&self) -> (f32, f32) {
        if self.is_living() {
            (self.entity_scale(), self.camera_distance())
        } else {
            (1.0, 4.0)
        }
    }

    /// `Entity.getViewVector`, from `LivingEntity.getViewYRot`'s head turn.
    pub fn view_vector(&self, partial: f32) -> Vec3 {
        let yaw = rot_lerp(partial, self.prev_head, self.head);
        let pitch = self.prev_pitch + (self.pitch - self.prev_pitch) * partial;
        Look::new(yaw, pitch).view_vector()
    }

    /// `AvatarRenderer.extractFlightData` and `isAutoSpinAttack`; gliding turns only an avatar.
    fn flight(&self, partial: f32) -> Flight {
        let gliding = self.kind.is_avatar() && self.appearance.fall_flying();
        self.gear.flight.flight(
            partial,
            self.velocity,
            self.view_vector(partial),
            (gliding, self.appearance.auto_spin_attack()),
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
            death_time: if self.wince.death_time > 0 {
                self.wince.death_time.nearest_as::<f32>() + partial
            } else {
                0.0
            },
            hurt: self.wince.hurt_time > 0 || self.wince.death_time > 0,
            baby: self.appearance.flags.on(AppearanceFlag::Baby),
            riding,
            swim: self.swim(partial),
            lying: self.appearance.sleeping().then(|| Lying {
                bed: self.bed,
                eye_height: self.ty.eye_height * self.scale() * scale,
            }),
            upside_down,
            flight: self.flight(partial),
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

/// `HangingEntity`'s boxes: a sixteenth deep against the wall.
mod attached {
    use super::{Aabb, DVec3};

    /// How far the box sits from the block's centre towards the wall.
    const SHIFT_TO_WALL: f64 = 0.46875;
    /// `ItemFrame.DEPTH`, and a painting's depth.
    const DEPTH: f64 = 0.0625;

    /// `Direction.from3DDataValue(data).step()`: down, up, north, south, west, east.
    pub(super) fn step(data: i32) -> Option<DVec3> {
        Some(match data {
            0 => DVec3::NEG_Y,
            1 => DVec3::Y,
            2 => DVec3::NEG_Z,
            3 => DVec3::Z,
            4 => DVec3::NEG_X,
            5 => DVec3::X,
            _ => return None,
        })
    }

    /// `AABB.ofSize`.
    fn of_size(center: DVec3, size: DVec3) -> Aabb {
        Aabb {
            min: center - size / 2.0,
            max: center + size / 2.0,
        }
    }

    /// The size along the facing's axis `DEPTH`, the others as given.
    fn flat(step: DVec3, size: DVec3) -> DVec3 {
        DVec3::select(step.abs().cmpgt(DVec3::ZERO), DVec3::splat(DEPTH), size)
    }

    /// `Painting.calculateBoundingBox`: an even side shifts half a block
    /// left (`getCounterClockWise`) or up.
    pub(super) fn painting(center: DVec3, step: DVec3, width: u32, height: u32) -> Aabb {
        let offset = |size: u32| if size.is_multiple_of(2) { 0.5 } else { 0.0 };
        let left = DVec3::new(step.z, 0.0, -step.x);
        let at = center - step * SHIFT_TO_WALL + left * offset(width) + DVec3::Y * offset(height);
        let (w, h) = (f64::from(width), f64::from(height));
        of_size(at, flat(step, DVec3::new(w, h, w)))
    }

    /// `ItemFrame.createBoundingBox`: three quarters square, a whole block
    /// with a map in it.
    pub(super) fn item_frame(center: DVec3, step: DVec3, map: bool) -> Aabb {
        let side = if map { 1.0 } else { 0.75 };
        of_size(
            center - step * SHIFT_TO_WALL,
            flat(step, DVec3::splat(side)),
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn hanging_boxes_sit_against_the_wall_as_vanilla_computes_them() {
            let center = DVec3::new(0.5, 64.5, 0.5);
            // A 2x1 painting facing north: shifted west half a block.
            let wide = painting(center, DVec3::NEG_Z, 2, 1);
            assert!(
                wide.min.abs_diff_eq(DVec3::new(-1.0, 64.0, 0.9375), 1e-9),
                "{wide:?}"
            );
            assert!(
                wide.max.abs_diff_eq(DVec3::new(1.0, 65.0, 1.0), 1e-9),
                "{wide:?}"
            );
            // A frame on the floor, facing up, with a map.
            let frame = item_frame(center, DVec3::Y, true);
            assert!(
                frame.min.abs_diff_eq(DVec3::new(0.0, 64.0, 0.0), 1e-9),
                "{frame:?}"
            );
            assert!(
                frame.max.abs_diff_eq(DVec3::new(1.0, 64.0625, 1.0), 1e-9),
                "{frame:?}"
            );
        }
    }
}

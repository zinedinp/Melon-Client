//! `LivingEntity`'s movement for a mob the local player rides: the part of
//! `tick` and `aiStep` every ridden mob shares (`travelRidden`, `travel`
//! in air, water and lava, `travelFlying`, `jumpFromGround`'s power).

use glam::DVec3;
use melon_core::bits::Bits;
use melon_core::math::angle;
use miraculix::cast::Cast;

use super::block_effects::{self, Feeler};
use super::collision::on_climbable;
use super::currents::{self, Heights, LAVA_DRAG, WATER_DRAG};
use super::mount::Mount;
use super::mover::{self, Rules};
use super::{Body, Surroundings};
use crate::block_motion;
use crate::entity::appearance::Appearance;
use crate::fluid::FluidKind;
use crate::inside_blocks::Movements;
use crate::physics;

/// `getFrictionInfluencedSpeed`'s ground factor.
const GROUND_ACCELERATION: f32 = 0.216_000_02;

/// What the rider gives its mount: `xxa` (left positive), `zza`,
/// `isJumping` and `isSprinting`, all set in the rider's own tick and so a
/// tick old, and its look now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RiderInput {
    pub strafe: f32,
    pub forward: f32,
    pub jumping: bool,
    pub sprinting: bool,
    /// Vanilla degrees (0 faces south), unwrapped.
    pub yaw: f32,
    pub pitch: f32,
}

impl RiderInput {
    /// `LocalPlayer.applyInput`: `modifyInput` of the keys (`forward` and
    /// `right` as Melon has them), and the look.
    #[must_use]
    pub fn from_keys(forward: f32, right: f32, (yaw, pitch): (f32, f32)) -> Self {
        let (forward, strafe) = modify_input(forward, -right);
        Self {
            strafe,
            forward,
            jumping: false,
            sprinting: false,
            yaw,
            pitch,
        }
    }
}

/// `LocalPlayer.modifyInput` without sneak or item use: the keys' unit
/// vector at 0.98, stretched to the square.
fn modify_input(forward: f32, left: f32) -> (f32, f32) {
    let len = (left * left + forward * forward).sqrt();
    if len <= 0.0 {
        return (0.0, 0.0);
    }
    let (x, z) = (left / len * 0.98, forward / len * 0.98);
    let len = (x * x + z * z).sqrt();
    let (ax, az) = ((x / len).abs(), (z / len).abs());
    let tan = if az > ax { ax / az } else { az / ax };
    let stretched = (len * (1.0 + tan * tan).sqrt()).min(1.0);
    (z / len * stretched, x / len * stretched)
}

/// The attributes a ridden mob's movement reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Attributes {
    pub speed: f32,
    pub flying_speed: f32,
    pub jump_strength: f32,
    pub step_height: f32,
    pub gravity: f64,
    pub movement_efficiency: f32,
    pub water_movement_efficiency: f32,
    pub friction_modifier: f32,
    pub air_drag_modifier: f32,
}

/// The mob effects its movement reads, by amplifier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub jump_boost: Option<i32>,
    pub levitation: Option<i32>,
    pub slow_falling: bool,
    pub dolphins_grace: bool,
}

melon_core::bits! {
    /// Where a kind of ridden mob differs from `LivingEntity`.
    pub(crate) enum Trait {
        /// `canStandOnFluid(lava)`: a strider.
        StandsOnLava,
        /// `EntityTypeTags.CAN_FLOAT_WHILE_RIDDEN`.
        FloatsWhileRidden,
        /// `onClimbable` can hold (not for a happy ghast).
        Climbs,
        /// `isPushedByFluid` (not a nautilus).
        PushedByFluid,
        /// `AbstractNautilus.travelInWater`: it swims at its own speed.
        Swims,
    }
}

/// How a kind of mob differs where `LivingEntity` asks it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Traits {
    pub flags: Bits<Trait>,
    /// `getWaterSlowDown`.
    pub water_slow_down: f32,
}

impl Traits {
    /// A mob that overrides none of them.
    #[cfg(test)]
    pub(crate) fn plain() -> Self {
        Self {
            flags: Bits::of(&[Trait::Climbs, Trait::PushedByFluid]),
            water_slow_down: WATER_DRAG,
        }
    }

    /// Whether the kind has `t`.
    pub(crate) fn has(self, t: Trait) -> bool {
        self.flags.on(t)
    }
}

/// One ridden mob's tick: where, who rides it, what it keeps.
pub(crate) struct Ride<'a, 'w> {
    pub world: &'a Surroundings<'w>,
    pub mob: &'a mut Mob,
    pub rider: RiderInput,
    pub mount: &'a mut Mount,
    /// Its synced data, which some mobs set on the client too.
    pub look: &'a mut Appearance,
    pub traits: Traits,
}

/// A ridden mob as its movement sees it: refreshed from the tracked
/// entity each tick, keeping what vanilla keeps on the entity.
#[derive(Clone, Debug)]
pub(crate) struct Mob {
    pub body: Body,
    pub pitch: f32,
    pub eye_height: f64,
    pub attributes: Attributes,
    pub effects: Effects,
    /// Its own sprint flag.
    pub sprinting: bool,
    pub horizontal_collision: bool,
    /// What `updateFluidInteraction` found this tick.
    pub fluids: Heights,
    /// `LivingEntity.speed`, which `travelRidden` sets from `getRiddenSpeed`.
    pub speed: f32,
    pub stuck: DVec3,
    pub movements: Movements,
}

impl Mob {
    fn rules(&self) -> Rules {
        Rules {
            step: f64::from(self.attributes.step_height.max(1.0)),
            gravity: self.body.gravity(self.attributes.gravity),
            air_drag: f64::from(self.air_drag(false)),
            living: true,
            movement_efficiency: self.attributes.movement_efficiency,
        }
    }

    /// `getAirDrag` (`omnidirectionalAirMover` for `omni`).
    fn air_drag(&self, omni: bool) -> f32 {
        modified_friction(
            if omni { 0.91 } else { 0.98 },
            self.attributes.air_drag_modifier,
        )
    }

    /// `getEffectiveGravity`.
    pub(crate) fn effective_gravity(&self) -> f64 {
        let gravity = self.body.gravity(self.attributes.gravity);
        if self.body.velocity.y <= 0.0 && self.effects.slow_falling {
            gravity.min(0.01)
        } else {
            gravity
        }
    }

    /// `getFluidJumpThreshold`.
    fn jump_threshold(&self) -> f64 {
        if self.eye_height < 0.4 { 0.0 } else { 0.4 }
    }

    /// `isFluidDeepEnoughToSwim`.
    pub(crate) fn deep_enough(&self, height: f64) -> bool {
        height > self.jump_threshold()
    }

    /// `Entity.moveRelative`.
    pub(crate) fn move_relative(&mut self, speed: f32, input: DVec3) {
        self.body.velocity += input_vector(input, speed, self.body.yaw);
    }

    /// `LivingEntity.getJumpPower(multiplier)`.
    pub(crate) fn jump_power(&self, world: &Surroundings, multiplier: f32) -> f32 {
        let factor = block_motion::factor(
            world.level,
            self.body.pos,
            self.body.support.block,
            false,
            block_motion::jump_multiplier,
        );
        let boost = self
            .effects
            .jump_boost
            .map_or(0.0, |amplifier| 0.1 * (amplifier.nearest_as::<f32>() + 1.0));
        self.attributes.jump_strength * multiplier * factor + boost
    }

    /// `LivingEntity.getBlockSpeedFactor`.
    pub(crate) fn block_speed_factor(&self, world: &Surroundings) -> f64 {
        mover::speed_factor(world, &self.body, self.rules())
    }

    fn move_self(&mut self, world: &Surroundings) {
        let rules = self.rules();
        self.horizontal_collision = mover::move_self(
            world,
            &mut self.body,
            &mut self.stuck,
            &mut self.movements,
            rules,
        );
    }

    fn climbing(&self, world: &Surroundings, traits: Traits) -> bool {
        traits.has(Trait::Climbs) && on_climbable(world.level, self.body.pos)
    }
}

/// `Entity.getInputVector`.
fn input_vector(input: DVec3, speed: f32, yaw: f32) -> DVec3 {
    let length = input.length_squared();
    if length < 1.0e-7 {
        return DVec3::ZERO;
    }
    let movement = if length > 1.0 {
        input.normalize()
    } else {
        input
    } * f64::from(speed);
    let (sin, cos) = angle::sin_cos_deg(yaw);
    let (sin, cos) = (f64::from(sin), f64::from(cos));
    DVec3::new(
        movement.x * cos - movement.z * sin,
        movement.y,
        movement.z * cos + movement.x * sin,
    )
}

/// `LivingEntity.computeModifiedFriction`.
fn modified_friction(friction: f32, modifier: f32) -> f32 {
    (1.0 - (1.0 - friction) * modifier).clamp(0.0, 1.0)
}

/// `Entity.baseTick`'s `updateFluidInteraction`, then `aiStep`'s cut-off
/// of the tiny speeds.
pub(crate) fn begin(world: &Surroundings, mob: &mut Mob, traits: Traits) {
    mob.fluids = currents::update(
        world.level,
        &mob.body.bounds(),
        &mut mob.body.velocity,
        world.fast_lava,
        traits.has(Trait::PushedByFluid),
    );
    let v = &mut mob.body.velocity;
    for axis in [&mut v.x, &mut v.y, &mut v.z] {
        if axis.abs() < 0.003 {
            *axis = 0.0;
        }
    }
}

/// `aiStep`'s `applyEffectsFromBlocks` for what the client moves.
pub(crate) fn finish(world: &Surroundings, mob: &mut Mob, old: DVec3) {
    let moves = mob.movements.take_final(old, mob.body.pos);
    block_effects::apply(
        world.level,
        &mut mob.body,
        &mut mob.stuck,
        &moves,
        Feeler::Living,
    );
}

/// `LivingEntity.travel`: in a fluid it does not stand on, or in the air.
pub(crate) fn travel(world: &Surroundings, mob: &mut Mob, input: DVec3, traits: Traits) {
    let at = mob.body.pos.floor();
    let stands = traits.has(Trait::StandsOnLava)
        && physics::fluid_at(
            world.level,
            at.x.saturating_as::<i32>(),
            at.y.saturating_as::<i32>(),
            at.z.saturating_as::<i32>(),
        ) == Some(FluidKind::Lava);
    if mob.fluids.in_liquid() && !stands {
        travel_in_fluid(world, mob, input, traits);
    } else {
        travel_in_air(world, mob, input, traits);
    }
}

/// `LivingEntity.travelFlying`.
pub(crate) fn travel_flying(
    world: &Surroundings,
    mob: &mut Mob,
    input: DVec3,
    (fluid_speed, air_speed): (f32, f32),
) {
    let drag = mob.fluids.drag();
    mob.move_relative(
        if drag.is_some() {
            fluid_speed
        } else {
            air_speed
        },
        input,
    );
    mob.move_self(world);
    mob.body.velocity *= f64::from(drag.unwrap_or(0.91));
}

fn travel_in_air(world: &Surroundings, mob: &mut Mob, input: DVec3, traits: Traits) {
    let below =
        block_motion::block_below_supported(world.level, mob.body.pos, mob.body.support.block);
    let friction = if mob.body.on_ground {
        modified_friction(below.slipperiness, mob.attributes.friction_modifier)
    } else {
        1.0
    };
    // `handleRelativeFrictionAndCalculateMovement`.
    let speed = if mob.body.on_ground {
        if f64::from(friction) > 0.6 {
            mob.speed * (GROUND_ACCELERATION / (friction * friction * friction))
        } else {
            mob.speed
        }
    } else {
        mob.speed * 0.1
    };
    mob.move_relative(speed, input);
    let climbing = mob.climbing(world, traits);
    if climbing {
        let v = &mut mob.body.velocity;
        let max = f64::from(0.15_f32);
        *v = DVec3::new(v.x.clamp(-max, max), v.y.max(-max), v.z.clamp(-max, max));
    }
    mob.move_self(world);
    let mut movement = mob.body.velocity;
    if mob.horizontal_collision && mob.climbing(world, traits) {
        movement.y = 0.2;
    }
    let below_cell = block_motion::on_pos(
        world.level,
        mob.body.pos,
        mob.body.support.block,
        block_motion::BELOW,
    );
    let mut y = movement.y;
    if let Some(amplifier) = mob.effects.levitation {
        y += (0.05 * f64::from(amplifier + 1) - movement.y) * 0.2;
    } else if world.level.is_loaded_at(below_cell.0, below_cell.2) {
        y -= mob.effective_gravity();
    } else if mob.body.pos.y > f64::from(world.min_y) {
        y = -0.1;
    } else {
        y = 0.0;
    }
    let air_drag = modified_friction(0.91, mob.attributes.air_drag_modifier);
    let horizontal = f64::from(friction * air_drag);
    let vertical = f64::from(mob.air_drag(false));
    mob.body.velocity = DVec3::new(
        movement.x * horizontal,
        y * vertical,
        movement.z * horizontal,
    );
}

fn travel_in_fluid(world: &Surroundings, mob: &mut Mob, input: DVec3, traits: Traits) {
    let falling = mob.body.velocity.y <= 0.0;
    let old_y = mob.body.pos.y;
    let gravity = mob.effective_gravity();
    if mob.fluids.in_water() {
        if traits.has(Trait::Swims) {
            mob.move_relative(mob.speed, input);
            mob.move_self(world);
            mob.body.velocity *= 0.9;
            return float_while_ridden(mob, traits);
        }
        travel_in_water(world, mob, input, traits, (gravity, falling, old_y));
    } else {
        travel_in_lava(world, mob, input, (gravity, falling, old_y));
    }
    float_while_ridden(mob, traits);
}

/// `floatInLiquidWhileRidden`.
fn float_while_ridden(mob: &mut Mob, traits: Traits) {
    if traits.has(Trait::FloatsWhileRidden) && mob.deep_enough(mob.fluids.water) {
        mob.body.velocity.y += f64::from(0.04_f32);
    }
}

fn travel_in_water(
    world: &Surroundings,
    mob: &mut Mob,
    input: DVec3,
    traits: Traits,
    (gravity, falling, old_y): (f64, bool, f64),
) {
    let mut slow_down = if mob.sprinting {
        0.9
    } else {
        traits.water_slow_down
    };
    let mut speed = 0.02;
    let mut walker = mob.attributes.water_movement_efficiency;
    if !mob.body.on_ground {
        walker *= 0.5;
    }
    if walker > 0.0 {
        slow_down += (0.546_000_06 - slow_down) * walker;
        speed += (mob.speed - speed) * walker;
    }
    if mob.effects.dolphins_grace {
        slow_down = 0.96;
    }
    mob.move_relative(speed, input);
    mob.move_self(world);
    let mut movement = mob.body.velocity;
    if mob.horizontal_collision && mob.climbing(world, traits) {
        movement.y = 0.2;
    }
    let slow_down = f64::from(slow_down);
    movement = DVec3::new(
        movement.x * slow_down,
        movement.y * f64::from(WATER_DRAG),
        movement.z * slow_down,
    );
    mob.body.velocity = fluid_falling(mob.sprinting, gravity, falling, movement);
    jump_out_of_fluid(world, mob, old_y);
}

fn travel_in_lava(
    world: &Surroundings,
    mob: &mut Mob,
    input: DVec3,
    (gravity, falling, old_y): (f64, bool, f64),
) {
    mob.move_relative(0.02, input);
    mob.move_self(world);
    let drag = f64::from(LAVA_DRAG);
    if mob.deep_enough(mob.fluids.lava) {
        mob.body.velocity *= drag;
    } else {
        let v = mob.body.velocity;
        let v = DVec3::new(v.x * drag, v.y * f64::from(0.8_f32), v.z * drag);
        mob.body.velocity = fluid_falling(mob.sprinting, gravity, falling, v);
    }
    if gravity != 0.0 {
        mob.body.velocity.y -= gravity / 4.0;
    }
    jump_out_of_fluid(world, mob, old_y);
}

/// `getFluidFallingAdjustedMovement`.
fn fluid_falling(sprinting: bool, gravity: f64, falling: bool, movement: DVec3) -> DVec3 {
    if gravity == 0.0 || sprinting {
        return movement;
    }
    let y = if falling
        && (movement.y - 0.005).abs() >= 0.003
        && (movement.y - gravity / 16.0).abs() < 0.003
    {
        -0.003
    } else {
        movement.y - gravity / 16.0
    };
    DVec3::new(movement.x, y, movement.z)
}

/// `jumpOutOfFluid`: a mob with a rider climbs out onto a ledge.
fn jump_out_of_fluid(world: &Surroundings, mob: &mut Mob, old_y: f64) {
    let v = mob.body.velocity;
    if !mob.horizontal_collision {
        return;
    }
    let probe = mob.body.bounds().offset(DVec3::new(
        v.x,
        v.y + f64::from(0.6_f32) - mob.body.pos.y + old_y,
        v.z,
    ));
    // `isFree`: no block or entity in the way, and no liquid.
    let free = physics::no_collision(world.level, &probe)
        && !world.colliders.iter().any(|b| b.intersects(&probe))
        && physics::touches_fluid(world.level, &probe).is_none();
    if free {
        mob.body.velocity.y = f64::from(0.3_f32);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::chunk::{Chunk, Section};
    use crate::level::Level;
    use crate::physics::Support;

    /// Stone up to y = 63 under the chunk at the origin.
    pub(crate) fn ground() -> Level {
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        let stone = pumpkin_data::Block::STONE.default_state.id.as_u16();
        for x in 0..16 {
            for z in 0..16 {
                level.set_block([x, 63, z], stone, false);
            }
        }
        level
    }

    pub(crate) fn world(level: &Level) -> Surroundings<'_> {
        Surroundings {
            level,
            colliders: &[],
            fast_lava: false,
            min_y: -64,
            game_time: 0,
        }
    }

    /// A mob of that size and speed standing at `pos`, pressed down by a
    /// tick of gravity as a standing mob is.
    pub(crate) fn mob(pos: DVec3, (width, height): (f64, f64), speed: f32) -> Mob {
        Mob {
            body: Body {
                pos,
                yaw: 0.0,
                width,
                height,
                velocity: DVec3::new(0.0, -0.078_4, 0.0),
                on_ground: true,
                no_gravity: false,
                support: Support::default(),
            },
            pitch: 0.0,
            eye_height: height * 0.85,
            attributes: Attributes {
                speed,
                flying_speed: 0.02,
                jump_strength: 0.7,
                step_height: 1.0,
                gravity: 0.08,
                movement_efficiency: 0.0,
                water_movement_efficiency: 0.0,
                friction_modifier: 1.0,
                air_drag_modifier: 1.0,
            },
            effects: Effects::default(),
            sprinting: false,
            horizontal_collision: false,
            fluids: Heights::default(),
            speed,
            stuck: DVec3::ZERO,
            movements: Movements::default(),
        }
    }

    #[test]
    fn the_keys_are_damped_and_stretched_to_the_square() {
        let (forward, strafe) = modify_input(1.0, 0.0);
        assert!((forward - 0.98).abs() < 1e-6 && strafe == 0.0);
        let (forward, strafe) = modify_input(1.0, 1.0);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        assert!((forward - half).abs() < 1e-5 && (strafe - half).abs() < 1e-5);
    }

    #[test]
    fn a_ridden_mob_walks_ahead_and_steps_up_a_full_block() {
        let mut level = ground();
        let stone = pumpkin_data::Block::STONE.default_state.id.as_u16();
        for x in 0..16 {
            for z in 11..16 {
                level.set_block([x, 64, z], stone, false);
            }
        }
        let mut mob = mob(DVec3::new(8.0, 64.0, 8.0), (0.9, 0.9), 0.25);
        mob.attributes.step_height = 0.6;
        for _ in 0..12 {
            begin(&world(&level), &mut mob, Traits::plain());
            travel(
                &world(&level),
                &mut mob,
                DVec3::new(0.0, 0.0, 1.0),
                Traits::plain(),
            );
        }
        assert!(mob.body.pos.z > 12.0, "{}", mob.body.pos.z);
        assert!((mob.body.pos.y - 65.0).abs() < 1e-6, "{}", mob.body.pos.y);
    }
}

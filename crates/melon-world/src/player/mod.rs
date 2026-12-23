//! The local player.

use crate::entity::avatar_rotations::FlightClock;
use crate::game_mode::Abilities;
use crate::game_mode::Ability;
use crate::physics::Aabb;
use glam::DVec3;
use melon_core::bits::Bits;

pub mod attack;
mod attributes;
mod block_effects;
mod climb;
pub mod cooldowns;
pub mod first_person;
pub mod hands;
pub mod mining;
mod mode;
mod movement;
pub use movement::{MoveState, Pose, Travel, priority as move_priority};
mod suffocate;
pub use mode::MoveMode;
mod render_state;
pub mod status_effects;

pub use attributes::PlayerAttributes;
pub use render_state::{ArmPoses, forward_vector_for, view_bob};

/// `Avatar.STANDING_DIMENSIONS.withEyeHeight(1.62F)`.
pub const EYE_HEIGHT: f32 = 1.62;
/// `Avatar.POSES[Pose.CROUCHING]`: a `0.6 x 1.5` box with eye height `1.27`
pub(crate) const CROUCH_EYE_HEIGHT: f32 = 1.27;
/// `Avatar.POSES[Pose.SWIMMING]`: a `0.6 x 0.6` box with eye height `0.4`.
pub(crate) const SWIM_EYE_HEIGHT: f32 = 0.4;
const WIDTH: f64 = 0.6_f32 as f64;
const HEIGHT: f64 = 1.8_f32 as f64;
const CROUCH_HEIGHT: f64 = 1.5;
const SWIM_HEIGHT: f64 = 0.6_f32 as f64;
/// `LivingEntity.SLEEPING_DIMENSIONS`: its width, height and eye height, whatever the scale.
const SLEEPING_SIZE: f32 = 0.2;
/// Seconds per tick.
pub const TICK: f32 = 0.05;

/// `Attributes.MOVEMENT_SPEED`'s player default.
const MOVEMENT_SPEED: f32 = 0.1;
/// `LivingEntity.SPEED_MODIFIER_SPRINTING`: +30%.
const SPRINT_SPEED_MODIFIER: f32 = 0.3;
/// `LocalPlayer.modifyInput`'s `0.98F` on both input axes.
const INPUT_DAMPING: f32 = 0.98;
const VERTICAL_DRAG: f64 = 0.98;
const HORIZONTAL_DRAG: f32 = 0.91;
/// `LivingEntity.getFrictionInfluencedSpeed`: `speed * 0.21600002F / f^3`
const GROUND_ACCELERATION: f32 = 0.216_000_02;
const AIR_ACCELERATION: f32 = 0.02;
/// `Player.getFlyingSpeed` while sprinting.
const SPRINT_AIR_ACCELERATION: f32 = 0.025_999_999;
/// `LivingEntity.jumpFromGround`'s sprint boost.
const SPRINT_JUMP_BOOST: f64 = 0.2;
/// `LivingEntity.noJumpDelay`, set after each jump while the key is held.
const JUMP_DELAY_TICKS: u32 = 10;
const WATER_ACCELERATION: f32 = 0.02;
const WATER_DRAG: f64 = 0.8;
const WATER_SPRINT_DRAG: f64 = 0.9;
const LAVA_DRAG: f64 = 0.5;
/// `LivingEntity.travelInWater`'s water drag under `DOLPHINS_GRACE`.
const DOLPHINS_GRACE_DRAG: f32 = 0.96;
/// `LivingEntity.jumpInLiquid` / `goDownInWater`.
const FLUID_JUMP: f64 = 0.04;
/// `FoodConstants.MAX_FOOD * 0.3`: below this the player can't sprint.
const SPRINT_FOOD_LEVEL: i32 = 6;
/// `Options.sprintWindow`'s default.
pub const SPRINT_WINDOW_DEFAULT: u32 = 7;
/// `Player.jumpTriggerTime`.
const FLY_TOGGLE_WINDOW_TICKS: u32 = 7;
/// `Player.travel`: what is left of the vertical speed each tick in flight.
const FLYING_VERTICAL_DRAG: f64 = 0.6;

/// The effects the physics reads besides speed.
#[derive(Clone, Copy, Default)]
pub struct PhysicsEffects {
    pub slow_falling: bool,
    /// `JUMP_BOOST`'s amplifier + 1, 0 without.
    pub jump_boost: u32,
    pub dolphins_grace: bool,
    /// `BLINDNESS`: no sprinting.
    pub blindness: bool,
    /// `LEVITATION`'s amplifier.
    pub levitation: Option<i32>,
}

/// The body yaw a vehicle gives its rider, last tick's and this tick's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RideBody {
    /// A living vehicle (`LivingEntityRenderer`): the body follows it, at
    /// most 85° off the look.
    Living(f32, f32),
    /// A boat (`AbstractBoat.clampRotation`): the body is the boat's yaw.
    Set(f32, f32),
}

impl RideBody {
    /// Both yaws through `f`.
    #[must_use]
    pub fn map(self, f: impl Fn(f32) -> f32) -> Self {
        match self {
            Self::Living(a, b) => Self::Living(f(a), f(b)),
            Self::Set(a, b) => Self::Set(f(a), f(b)),
        }
    }
}

/// Movement keys for one tick, gathered by the caller from window events.
#[derive(Default, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "vanilla's Input keys, one each"
)]
pub struct MoveInput {
    /// `+1` forward, `-1` back.
    pub forward: f32,
    /// `Input.backward()`: the back key is held, even with forward
    /// cancelling it out.
    pub backward: bool,
    /// `+1` right, `-1` left.
    pub strafe: f32,
    pub jump: bool,
    pub sprint: bool,
    /// `Input.shift()`: the sneak key is held.
    pub sneak: bool,
}

melon_core::bits! {
    /// [`PlayerState`]'s on/off fields.
    enum PlayerFlag {
        OnGround,
        HorizontalCollision,
        /// `minorHorizontalCollision`.
        MinorHorizontalCollision,
        /// `onClimbable()` as of this tick's start (ladder, vine, scaffolding).
        OnClimbable,
        /// Effects that change the physics (`SLOW_FALLING`, `JUMP_BOOST` amplifier + 1).
        SlowFalling,
        /// `DOLPHINS_GRACE`: water barely slows the player.
        DolphinsGrace,
        /// `LocalPlayer.crouching`.
        Crouching,
        /// `Entity.isSwimming()`: sprinting in water with the head under it.
        Swimming,
        /// `Entity.isInWater` and `wasEyeInWater`, as of the tick.
        InWater,
        EyeInWater,
        /// `Entity.isSprinting()`, which the double-tap and the sprint key both set.
        Sprinting,
        /// `LocalPlayer.aiStep`'s `hasForwardImpulse`, sampled *before* the movement input updates.
        HadForwardImpulse,
        /// `Entity.noPhysics`, for spectators: no collisions, never on ground.
        Spectator,
        /// Last tick's jump key, for the double-tap's rising edge.
        HadJump,
        /// Last tick's sneak key (`aiStep`'s `wasShiftKeyDown`).
        HadSneak,
        /// `aiStep`'s `justToggledCreativeFlight`, for this tick.
        ToggledFlight,
        /// `Player.isMobilityRestricted`: `BLINDNESS`.
        Blind,
        /// `EnvironmentAttributes.FAST_LAVA`: lava's current pushes harder.
        FastLava,
        /// `Entity.isInLava`, as of the tick.
        InLava,
        /// `WEAVING`: cobwebs slow less.
        Weaving,
        /// `Entity.isFallFlying`: gliding on an elytra.
        Gliding,
        /// A glider is worn in its slot (`canGlideUsing`).
        GliderWorn,
        /// The glide began and the server doesn't know yet.
        GlideStartPending,
        /// `LocalPlayer.wasFallFlying`: gliding as of the last `aiStep`.
        WasGliding,
        /// The glide began since the last `aiStep`: the elytra's wind sound is to start.
        GlideSoundPending,
        /// Set when the player started or stopped flying, for the server.
        AbilitiesChanged,
        /// Seated on a vehicle (`isPassenger`), and the turn of its body, last tick's and this
        /// tick's.
        Riding,
        /// `LivingEntity.isDeadOrDying`: no health left.
        DeadOrDying,
    }
}

pub struct PlayerState {
    /// The boxes of the entities that stop it near it (boats, ...).
    colliders: Vec<crate::physics::Aabb>,
    /// Feet position after the last tick.
    feet: DVec3,
    /// Feet position after the tick before, for interpolation.
    prev_feet: DVec3,
    /// Per tick, like vanilla's `deltaMovement`.
    velocity: DVec3,
    /// Feet position as drawn this frame, between `prev_feet` and `feet`
    /// (`Mth.lerp` in doubles, as `Camera.alignWithEntity`).
    pos: DVec3,
    /// `Entity.yRot`: vanilla's yaw, never wrapped, as it turns and as packets carry it.
    y_rot: f32,
    pitch_degrees: f32,
    /// `Entity.yRotO` and `xRotO`: the look a tick ago, which a passenger's
    /// view eases from (`getViewYRot`).
    rot_o: (f32, f32),
    /// The [`PlayerFlag`]s that are on.
    flags: Bits<PlayerFlag>,
    /// This tick's input as a horizontal world direction.
    intent: DVec3,
    no_jump_delay: u32,
    /// `LivingEntity.speed`: the movement speed as of the end of the last
    /// tick (`Player.aiStep` sets it after `travel`), so a sprint begun
    /// this tick speeds the walk up only from the next.
    speed: f32,
    /// What the server set (`Attributes`); defaults are vanilla's.
    attributes: PlayerAttributes,
    /// `Entity.stuckSpeedMultiplier`: set by cobwebs and the like, spent by the next move.
    stuck: DVec3,
    /// `Entity.movementThisTick`, for the blocks passed through.
    movements: crate::inside_blocks::Movements,
    jump_boost: u32,
    /// `LEVITATION`'s amplifier.
    levitation: Option<i32>,
    /// `Entity.getPose`, set at the end of each tick.
    pose: Pose,
    /// `Entity.fallDistance`, reset while climbing.
    fall_distance: f64,
    /// The fall distance of the last move that ended on the ground
    /// (`Entity.checkFallDamage` hands it to `Block.fallOn`), for the sounds.
    landed_fall: Option<f64>,
    /// `Camera.eyeHeight` and a tick ago.
    camera_eye: f32,
    camera_eye_old: f32,
    /// `Entity.mainSupportingBlockPos`: the block the player stands on.
    support: crate::physics::Support,
    /// `LivingEntity.walkAnimation`: the limbs' swing, advanced each tick.
    walk: crate::entity::walk::WalkAnimation,
    /// `LocalPlayer.yBob`/`xBob`: a lagging copy of the look angles.
    yaw_bob: f32,
    pitch_bob: f32,
    /// `ageInTicks`.
    age_ticks: f32,
    /// `LivingEntity.swimAmount` now and a tick ago.
    swim_amount: f32,
    swim_amount_old: f32,
    /// The glide's ticks and last tick's movement, for the drawn body.
    flight_clock: FlightClock,
    /// `LocalPlayer.sprintTriggerTime`, in ticks.
    sprint_trigger_ticks: u32,
    /// What the server allows: flying, and how fast.
    abilities: Abilities,
    /// `Player.jumpTriggerTime`, in ticks.
    jump_trigger_ticks: u32,
    /// `autoSpinAttackTicks`: the riptide spin left.
    spin_ticks: u32,
    /// The box the last tick swept while spinning.
    spin_sweep: Option<Aabb>,
    /// `ClientAvatarState.walkDist` now and a tick ago.
    walk_dist: f32,
    walk_dist_old: f32,
    /// `ClientAvatarState.bob` now and a tick ago.
    bob: f32,
    bob_old: f32,
    /// The tick fraction of the frame being drawn.
    partial: f32,
    /// The item being used, if any.
    item_use: Option<hands::ItemUse>,
    /// What Speed and Slowness make of `MOVEMENT_SPEED`
    speed_effects: f32,
    ride_body: Option<RideBody>,
    /// `LivingEntity.getSleepingPos`: the head of the bed it sleeps in.
    bed: Option<[i32; 3]>,
    /// The ways of moving, by priority, and the one the last tick used.
    move_states: movement::MoveStates,
    move_mode: MoveMode,
    /// What the server allows (`melon:movement`), the mod state the last
    /// tick ran, and the starts not yet reported.
    allowed_moves: Vec<String>,
    server_move: Option<&'static str>,
    started_moves: Vec<&'static str>,
}

impl PlayerState {
    /// The collider list, to refill each tick without a new allocation.
    pub fn colliders_buffer(&mut self) -> &mut Vec<crate::physics::Aabb> {
        &mut self.colliders
    }

    /// The player's box, for finding what is near it.
    #[must_use]
    pub fn collision_box(&self) -> crate::physics::Aabb {
        self.bounding_box()
    }

    #[must_use]
    pub fn new(feet: DVec3) -> Self {
        Self {
            feet,
            prev_feet: feet,
            colliders: Vec::new(),
            velocity: DVec3::ZERO,
            pos: feet,
            y_rot: -180.0,
            pitch_degrees: 0.0,
            rot_o: (-180.0, 0.0),
            flags: Bits::NONE,

            intent: DVec3::ZERO,
            no_jump_delay: 0,
            speed: 0.0,
            attributes: PlayerAttributes::default(),

            stuck: DVec3::ZERO,
            movements: crate::inside_blocks::Movements::default(),
            jump_boost: 0,
            levitation: None,
            pose: Pose::Standing,
            fall_distance: 0.0,
            landed_fall: None,
            // `Camera.eyeHeight` starts at the feet.
            camera_eye: 0.0,
            camera_eye_old: 0.0,
            support: crate::physics::Support::default(),
            walk: crate::entity::walk::WalkAnimation::default(),
            yaw_bob: 0.0,
            pitch_bob: 0.0,
            age_ticks: 0.0,

            swim_amount: 0.0,
            swim_amount_old: 0.0,
            flight_clock: FlightClock::default(),
            sprint_trigger_ticks: 0,
            abilities: Abilities::default(),
            jump_trigger_ticks: 0,

            spin_ticks: 0,
            spin_sweep: None,
            walk_dist: 0.0,
            walk_dist_old: 0.0,
            bob: 0.0,
            bob_old: 0.0,
            partial: 1.0,
            item_use: None,
            speed_effects: 1.0,
            ride_body: None,
            bed: None,
            move_states: movement::MoveStates::vanilla(),
            move_mode: MoveMode::Walk,
            allowed_moves: Vec::new(),
            server_move: None,
            started_moves: Vec::new(),
        }
    }

    /// `ClientPacketListener.handleRespawn`: a new `LocalPlayer` takes the
    /// old one's place. It starts with default abilities (the game mode is
    /// set on it next), no item in use, not riding, and the attributes'
    /// base values: their modifiers too under `KEEP_ATTRIBUTE_MODIFIERS`.
    /// Under `KEEP_ENTITY_DATA` it keeps the motion, the look and the
    /// sprinting flag; otherwise it faces north (`setYRot(-180)`).
    ///
    /// The position stays where it was until the server's teleport, which
    /// the loading screen waits for; vanilla's new player is at the origin
    /// until then, behind the same screen. Melon's movement channel (the
    /// server's allowed moves) belongs to the connection and stays.
    pub fn respawned(&mut self, keep_entity_data: bool, keep_attributes: bool) {
        let mut new = Self::new(self.feet);
        new.attributes = if keep_attributes {
            self.attributes.clone()
        } else {
            self.attributes.base_only()
        };
        if keep_entity_data {
            new.velocity = self.velocity;
            new.y_rot = self.y_rot;
            new.pitch_degrees = self.pitch_degrees;
            new.flags
                .set(PlayerFlag::Sprinting, self.flags.on(PlayerFlag::Sprinting));
        }
        new.move_states = std::mem::replace(&mut self.move_states, movement::MoveStates::vanilla());
        new.allowed_moves = std::mem::take(&mut self.allowed_moves);
        *self = new;
    }

    #[must_use]
    pub fn flying(&self) -> bool {
        self.abilities.flags.on(Ability::Flying)
    }

    /// Feet position after the last tick.
    #[must_use]
    pub fn feet(&self) -> DVec3 {
        self.feet
    }

    /// Eye position after the last tick (`Entity.getEyePosition`).
    #[must_use]
    pub fn tick_eye(&self) -> DVec3 {
        self.feet + DVec3::new(0.0, f64::from(self.eye_height()), 0.0)
    }

    /// The pose the box has: sleeping from the moment the bed is known.
    fn sized_pose(&self) -> Pose {
        if self.bed.is_some() {
            Pose::Sleeping
        } else {
            self.pose
        }
    }

    /// The pose's eye height (`EntityDimensions.eyeHeight`).
    fn eye_height(&self) -> f32 {
        self.pose_dimensions(self.sized_pose()).2
    }

    /// The pose's box height.
    #[must_use]
    pub fn box_height(&self) -> f64 {
        self.pose_dimensions(self.sized_pose()).1
    }

    /// The pose's box width.
    pub(crate) fn box_width(&self) -> f64 {
        self.pose_dimensions(self.sized_pose()).0
    }

    /// `Entity.isSwimming`: the swim stroke, sprinting through water.
    #[must_use]
    pub fn swimming(&self) -> bool {
        self.flags.on(PlayerFlag::Swimming)
    }

    /// `Entity.isVisuallySwimming`: lying flat, swimming or crawling.
    #[cfg(test)]
    pub(crate) fn visually_swimming(&self) -> bool {
        self.lying_flat()
    }

    /// Whether the eyes are in water (`isEyeInFluid(WATER)`).
    #[must_use]
    pub fn eye_in_water(&self) -> bool {
        self.flags.on(PlayerFlag::EyeInWater)
    }

    /// `Entity.isInWater`.
    #[must_use]
    pub fn in_water(&self) -> bool {
        self.flags.on(PlayerFlag::InWater)
    }

    /// Feet position as drawn this frame, between the last two ticks.
    #[must_use]
    pub fn pos(&self) -> DVec3 {
        self.pos
    }

    /// Where it looks, in vanilla's convention.
    #[must_use]
    pub fn look_angles(&self) -> melon_core::math::euler::Look {
        melon_core::math::euler::Look::new(self.y_rot, self.pitch_degrees)
    }

    /// Melon's yaw in degrees, `0..360`: 0 looks north (vanilla's 0 looks south).
    #[must_use]
    pub fn yaw(&self) -> f32 {
        (self.y_rot - 180.0).rem_euclid(360.0)
    }

    /// `Entity.getYRot`: vanilla's yaw, unwrapped.
    #[must_use]
    pub fn y_rot(&self) -> f32 {
        self.y_rot
    }

    #[must_use]
    pub fn pitch(&self) -> f32 {
        self.pitch_degrees
    }

    /// Turns the player to `yaw` in Melon's convention.
    pub fn set_rotation(&mut self, yaw: f32, pitch: f32) {
        self.set_look(yaw + 180.0, pitch);
    }

    /// `Entity.setYRot` and `setXRot`: vanilla's angles, the pitch clamped, what isn't finite dropped.
    pub fn set_look(&mut self, y_rot: f32, x_rot: f32) {
        if y_rot.is_finite() {
            self.y_rot = y_rot;
        }
        if x_rot.is_finite() {
            self.pitch_degrees = (x_rot % 360.0).clamp(-90.0, 90.0);
        }
    }

    #[must_use]
    pub fn abilities(&self) -> Abilities {
        self.abilities
    }

    /// Takes off, if the player may fly (the benchmark's double tap).
    pub fn start_flying(&mut self) {
        if self.abilities.flags.on(Ability::MayFly) && !self.abilities.flags.on(Ability::Flying) {
            self.abilities.flags.set(Ability::Flying, true);
            self.flags.set(PlayerFlag::AbilitiesChanged, true);
        }
    }

    /// `GameType.updatePlayerAbilities` and `LocalPlayer.onGameModeChanged`.
    pub fn set_game_mode(&mut self, mode: crate::game_mode::GameMode) {
        self.abilities = mode.abilities(self.abilities);
        self.set_spectator(mode.is_spectator());
    }

    /// The effects' share of the movement speed, as of this tick.
    pub fn set_speed_effects(&mut self, factor: f32) {
        self.speed_effects = factor;
    }

    /// An attribute update for the local player (`handleUpdateAttributes`).
    pub fn set_attribute(&mut self, attribute: u8, base: f64, modifiers: Vec<(String, f64, i8)>) {
        self.attributes.set(attribute, base, modifiers);
    }

    /// The effects the physics reads besides speed.
    pub fn set_physics_effects(&mut self, effects: PhysicsEffects) {
        self.flags
            .set(PlayerFlag::SlowFalling, effects.slow_falling);
        self.jump_boost = effects.jump_boost;
        self.flags
            .set(PlayerFlag::DolphinsGrace, effects.dolphins_grace);
        self.flags.set(PlayerFlag::Blind, effects.blindness);
        self.levitation = effects.levitation;
    }

    /// `WEAVING`, for `WebBlock.entityInside`.
    pub fn set_weaving(&mut self, weaving: bool) {
        self.flags.set(PlayerFlag::Weaving, weaving);
    }

    /// The dimension's `FAST_LAVA`, for `LavaFluid.getFlowScale`.
    pub fn set_fast_lava(&mut self, fast: bool) {
        self.flags.set(PlayerFlag::FastLava, fast);
    }

    /// `LivingEntity.getEffectiveGravity`.
    pub(super) fn effective_gravity(&self) -> f64 {
        let gravity = self.attributes.gravity();
        if self.flags.on(PlayerFlag::SlowFalling) && self.velocity.y <= 0.0 {
            gravity.min(0.01)
        } else {
            gravity
        }
    }

    /// `Entity.getScale` from the `scale` attribute.
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.attributes.scale()
    }

    /// `Attributes.MOVEMENT_SPEED` as the player's own movement reads it.
    pub(crate) fn movement_speed(&self) -> f32 {
        if let Some(speed) = self.attributes.movement_speed() {
            return speed;
        }
        let base = MOVEMENT_SPEED * self.speed_effects;
        if self.attributes.sprint_modifier() {
            base * (1.0 + SPRINT_SPEED_MODIFIER)
        } else {
            base
        }
    }

    /// `AbstractClientPlayer.getFieldOfViewModifier` without the item in use.
    #[must_use]
    pub fn fov_modifier(&self) -> f32 {
        let mut modifier = 1.0;
        if self.abilities.flags.on(Ability::Flying) {
            modifier *= 1.1;
        }
        let walking = self.abilities.walking_speed;
        if walking != 0.0 {
            modifier *= f32::midpoint(self.movement_speed() / walking, 1.0);
        }
        modifier
    }

    /// `ClientboundPlayerAbilitiesPacket`.
    pub fn set_abilities(&mut self, flags: u8, flying_speed: f32, walking_speed: f32) {
        self.abilities = self
            .abilities
            .with_packet(flags, flying_speed, walking_speed);
    }

    /// `Minecraft.handleScroll` for a spectator.
    pub fn scroll_flying_speed(&mut self, lines: f32) {
        let speed = &mut self.abilities.flying_speed;
        *speed = (*speed + lines.signum() * 0.005).clamp(0.0, 0.2);
    }

    /// Whether flight was toggled since the last call.
    pub fn take_abilities_changed(&mut self) -> bool {
        self.flags.take(PlayerFlag::AbilitiesChanged)
    }

    /// `LocalPlayer.onGameModeChanged`: becoming a spectator stops any fall.
    fn set_spectator(&mut self, spectator: bool) {
        if spectator && !self.flags.on(PlayerFlag::Spectator) {
            self.velocity.y = 0.0;
        }
        self.flags.set(PlayerFlag::Spectator, spectator);
        if spectator {
            self.flags.set(PlayerFlag::OnGround, false);
            self.flags.set(PlayerFlag::Crouching, false);
        }
    }

    /// The server moved the player.
    pub fn teleport(&mut self, feet: DVec3, velocity: DVec3, prev_feet: DVec3) {
        self.feet = feet;
        self.prev_feet = prev_feet;
        self.velocity = velocity;
        self.pos = feet;
    }

    /// `Player.isColliding(pos, state)`.
    #[must_use]
    pub fn is_colliding_with_block(&self, level: &crate::level::Level, pos: [i32; 3]) -> bool {
        let b = self.bounding_box();
        crate::physics::block_shapes(level, (pos[0], pos[1], pos[2]))
            .any(|shape| shape.intersects(&b))
    }

    /// `Entity.absSnapTo`: put back at a place, keeping the motion.
    pub fn snap_to(&mut self, feet: DVec3) {
        self.teleport(feet, self.velocity, feet);
    }

    /// `LivingEntity.isPushable`: not a spectator and not climbing.
    #[must_use]
    pub fn is_pushable(&self) -> bool {
        !self.flags.on(PlayerFlag::Spectator) && !self.flags.on(PlayerFlag::OnClimbable)
    }

    /// Where it stood the tick before (`xo`, `yo`, `zo`).
    #[must_use]
    pub fn prev_feet(&self) -> DVec3 {
        self.prev_feet
    }

    /// `Entity.isPassenger`.
    #[must_use]
    pub fn riding(&self) -> bool {
        self.flags.on(PlayerFlag::Riding)
    }

    /// `LivingEntity.getSleepingPos`: the head of the bed the player sleeps in.
    #[must_use]
    pub fn bed(&self) -> Option<[i32; 3]> {
        self.bed
    }

    /// The server set the sleeping position (`onSyncedDataUpdated(SLEEPING_POS_ID)`).
    pub fn set_bed(&mut self, bed: Option<[i32; 3]>, level: &crate::level::Level) {
        self.bed = bed;
        if let Some(feet) = bed.and_then(|head| crate::bed::lying_feet(level, head)) {
            self.feet = feet;
        }
    }

    /// `LocalPlayer.rideTick`, with `baseTick`'s old look.
    pub fn ride_tick(&mut self, seat_feet: DVec3, body: Option<RideBody>) {
        self.flags.set(PlayerFlag::Riding, true);
        self.ride_body = body;
        self.set_old_rot();
        self.prev_feet = self.feet;
        self.flight_clock.start_tick(self.velocity);
        self.walk_dist_old = self.walk_dist;
        self.feet = seat_feet;
        self.velocity = DVec3::ZERO;
        self.flags.set(PlayerFlag::OnGround, false);
        self.flags.set(PlayerFlag::HorizontalCollision, false);
        self.flags.set(PlayerFlag::MinorHorizontalCollision, false);
        self.flags.set(PlayerFlag::Crouching, false);
        self.flags.set(PlayerFlag::Swimming, false);
        self.spin_ticks = 0;
        // Gathered for the last move on foot, they would hold the vehicle itself.
        self.colliders.clear();
        self.bob_old = self.bob;
        self.bob = 0.0;
        self.walk.stop();
        self.flight_clock
            .count_glide(self.flags.on(PlayerFlag::Gliding));
        self.update_ride_pose();
    }

    /// `LivingEntity.isDeadOrDying`, from the health the server sent.
    pub fn set_dead_or_dying(&mut self, dead: bool) {
        self.flags.set(PlayerFlag::DeadOrDying, dead);
    }

    /// `Entity.startRiding`'s `setPose(STANDING)`; a glide goes on until the server's flag ends it.
    pub fn start_riding(&mut self) {
        self.pose = Pose::Standing;
    }

    /// Off the vehicle: walking again from where the server puts the player.
    pub fn dismount(&mut self) {
        self.flags.set(PlayerFlag::Riding, false);
        self.ride_body = None;
    }

    /// Per tick, like vanilla's `getDeltaMovement`.
    #[must_use]
    pub fn velocity(&self) -> DVec3 {
        self.velocity
    }

    /// `ClientboundSetEntityMotionPacket` for this player.
    pub fn set_velocity(&mut self, velocity: DVec3) {
        self.velocity = velocity;
    }

    /// `ClientboundAddEntityMotionPacket` for this player, added on top.
    pub fn push(&mut self, impulse: DVec3) {
        self.velocity += impulse;
    }

    /// `PotentSulfurBlockEntity.LAUNCH_ENTITY_TICKER` on this player: in the
    /// column (`EFFECT_PREDICATE`: no spectator, alive), its fall checked
    /// (`checkFallDistanceAccumulation`), then pushed up unless flying or riding.
    pub fn geyser_launch(&mut self, launch: &crate::ticker::GeyserLaunch) {
        let skipped =
            self.flags.on(PlayerFlag::Spectator) || self.flags.on(PlayerFlag::DeadOrDying);
        if skipped || !launch.area.intersects(&self.bounding_box()) {
            return;
        }
        if self.velocity.y > -0.5 && self.fall_distance > 1.0 {
            self.fall_distance = 1.0;
        }
        if self.flying() || self.riding() {
            return;
        }
        self.velocity = launch.launched(self.velocity);
    }

    #[must_use]
    pub fn on_ground(&self) -> bool {
        self.flags.on(PlayerFlag::OnGround)
    }

    /// `Entity.mainSupportingBlockPos`.
    #[must_use]
    pub fn supporting_block(&self) -> Option<(i32, i32, i32)> {
        self.support.block
    }

    /// `Entity.isCrouching`.
    #[must_use]
    pub fn crouching(&self) -> bool {
        self.flags.on(PlayerFlag::Crouching)
    }

    #[must_use]
    pub fn attributes(&self) -> &PlayerAttributes {
        &self.attributes
    }

    /// How far the player fell before the last landing, once.
    pub fn take_landing(&mut self) -> Option<f64> {
        self.landed_fall.take()
    }

    #[must_use]
    pub fn horizontal_collision(&self) -> bool {
        self.flags.on(PlayerFlag::HorizontalCollision)
    }

    #[must_use]
    pub fn sprinting(&self) -> bool {
        self.flags.on(PlayerFlag::Sprinting)
    }

    /// `LivingEntity.setSprinting`: the flag and the speed modifier.
    pub fn set_sprinting(&mut self, on: bool) {
        self.flags.set(PlayerFlag::Sprinting, on);
        self.attributes.set_sprint_modifier(on);
    }

    /// The server's shared flag 3 (`SynchedEntityData.assignValues`): the
    /// flag alone, the speed modifier stays as it was.
    pub fn set_synced_sprinting(&mut self, on: bool) {
        self.flags.set(PlayerFlag::Sprinting, on);
    }

    /// `Player.canCriticalAttack` short of the target being living: falling,
    /// off the ground and ladders, out of water, not blind, not riding, not
    /// sprinting.
    #[must_use]
    pub fn can_critical_attack(&self) -> bool {
        self.fall_distance > 0.0
            && !self.flags.on(PlayerFlag::OnGround)
            && !self.flags.on(PlayerFlag::OnClimbable)
            && !self.flags.on(PlayerFlag::InWater)
            && !self.flags.on(PlayerFlag::Blind)
            && !self.flags.on(PlayerFlag::Riding)
            && !self.flags.on(PlayerFlag::Sprinting)
    }

    /// `Player.causeExtraKnockback`'s own half, for a hit that knocks back:
    /// the motion slowed and the sprint stopped.
    pub fn knockback_attack_slowdown(&mut self) {
        self.velocity *= DVec3::new(0.6, 1.0, 0.6);
        self.set_sprinting(false);
    }

    /// `LocalPlayer.isSprintingPossible`: not blind, `able` (fed or able to
    /// fly; a passenger's `vehicleCanSprint`), and out of shallow water
    /// unless that is allowed.
    fn sprinting_possible(&self, able: bool, allowed_in_shallow_water: bool) -> bool {
        let shallow = self.flags.on(PlayerFlag::InWater) && !self.flags.on(PlayerFlag::EyeInWater);
        !self.flags.on(PlayerFlag::Blind) && able && (allowed_in_shallow_water || !shallow)
    }

    /// `hasEnoughFoodToDoExhaustiveManoeuvres`.
    fn fed_enough(&self, food: i32) -> bool {
        food > SPRINT_FOOD_LEVEL || self.abilities.flags.on(Ability::MayFly)
    }

    /// `LocalPlayer.aiStep`'s sprint block, transcribed; `fed` is
    /// `isSprintingPossible`'s middle term.
    fn update_sprint(&mut self, input: MoveInput, fed: bool, sprint_window: u32) {
        self.sprint_trigger_ticks = self.sprint_trigger_ticks.saturating_sub(1);

        let forward_impulse = input.forward > 1.0e-5;
        let slowed_by_item = self.item_use.is_some_and(|item_use| !item_use.can_sprint);
        let passenger = self.flags.on(PlayerFlag::Riding);
        if self.flags.on(PlayerFlag::HadSneak) || (slowed_by_item && !passenger) || input.backward {
            self.sprint_trigger_ticks = 0;
        }

        let flying = self.abilities.flags.on(Ability::Flying);
        // `isEyeInFluid(SWIMMABLE)`.
        let eye_in_fluid = self.flags.on(PlayerFlag::EyeInWater);
        let moving_slowly = self.moving_slowly();
        let can_start = !self.flags.on(PlayerFlag::Sprinting)
            && forward_impulse
            && self.sprinting_possible(fed, flying)
            && !slowed_by_item
            && (!self.flags.on(PlayerFlag::Gliding) || eye_in_fluid)
            && (!moving_slowly || eye_in_fluid);
        if can_start {
            if !self.flags.on(PlayerFlag::HadForwardImpulse) {
                if self.sprint_trigger_ticks > 0 {
                    self.set_sprinting(true);
                } else {
                    self.sprint_trigger_ticks = sprint_window;
                }
            }
            if input.sprint {
                self.set_sprinting(true);
            }
        }

        let stop = if self.flags.on(PlayerFlag::Swimming) {
            // `shouldStopSwimSprinting`.
            !self.sprinting_possible(fed, true)
                || !self.flags.on(PlayerFlag::InWater)
                || (!forward_impulse && !self.flags.on(PlayerFlag::OnGround) && !input.sneak)
        } else {
            // `shouldStopRunSprinting`.
            let bumped = self.flags.on(PlayerFlag::HorizontalCollision)
                && !self.flags.on(PlayerFlag::MinorHorizontalCollision);
            !self.sprinting_possible(fed, flying) || !forward_impulse || bumped
        };
        if self.flags.on(PlayerFlag::Sprinting) && stop {
            self.set_sprinting(false);
        }

        self.flags
            .set(PlayerFlag::HadForwardImpulse, forward_impulse);
        self.flags.set(PlayerFlag::HadSneak, input.sneak);
    }

    /// `Entity.turn`: `dx`/`dy` are already scaled look deltas (`MouseHandler`
    /// × `turn`'s 0.15); the look a tick ago turns with it.
    pub fn look(&mut self, dx: f32, dy: f32) {
        let pitch = self.pitch_degrees;
        self.y_rot += dx;
        self.pitch_degrees = (self.pitch_degrees + dy).clamp(-90.0, 90.0);
        self.rot_o.0 += dx;
        self.rot_o.1 += self.pitch_degrees - pitch;
    }

    /// `AbstractBoat.clampRotation`'s turn: the yaw and the yaw a tick ago
    /// move together by `by`.
    pub fn shift_y_rot(&mut self, by: f32) {
        self.y_rot += by;
        self.rot_o.0 += by;
    }

    /// `Entity.setOldRot`: the look a tick ago is this one.
    pub fn set_old_rot(&mut self) {
        self.rot_o = (self.y_rot, self.pitch_degrees);
    }

    /// `Entity.setOldPosAndRot`: no easing from where it was.
    pub fn set_old_pos_and_rot(&mut self) {
        self.prev_feet = self.feet;
        self.pos = self.feet;
        self.set_old_rot();
    }

    /// `LocalPlayer.getViewYRot` and `getViewXRot`: a passenger's view eases
    /// over the tick, a player on foot looks where the mouse is.
    #[must_use]
    pub fn view_angles(&self) -> melon_core::math::euler::Look {
        if self.flags.on(PlayerFlag::Riding) {
            let t = self.partial;
            melon_core::math::euler::Look::new(
                self.rot_o.0 + (self.y_rot - self.rot_o.0) * t,
                self.rot_o.1 + (self.pitch_degrees - self.rot_o.1) * t,
            )
        } else {
            self.look_angles()
        }
    }

    /// The bounding box where the player is drawn this frame, for culling.
    #[must_use]
    pub fn render_bounds(&self) -> (DVec3, DVec3) {
        let height = self.box_height();
        let half = self.box_width() / 2.0;
        (
            self.pos - DVec3::new(half, 0.0, half),
            self.pos + DVec3::new(half, height, half),
        )
    }

    fn bounding_box(&self) -> Aabb {
        Aabb::at_feet(self.feet, self.box_width(), self.box_height())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, Section};
    use crate::level::Level;
    use miraculix::cast::Cast;

    #[test]
    fn the_field_of_view_widens_with_speed_and_flight() {
        let mut player = PlayerState::new(DVec3::ZERO);
        assert_eq!(player.fov_modifier(), 1.0);
        player.set_speed_effects(1.4);
        assert!((player.fov_modifier() - 1.2).abs() < 1e-6);
        player.set_speed_effects(1.0);
        player.set_sprinting(true);
        assert!((player.fov_modifier() - 1.15).abs() < 1e-6);
        player.set_sprinting(false);
        player.abilities.flags.set(Ability::Flying, true);
        assert!((player.fov_modifier() - 1.1).abs() < 1e-6);
        player.abilities.flags.set(Ability::Flying, false);
        player.set_speed_effects(0.7);
        assert!(player.fov_modifier() < 1.0);
    }

    #[test]
    fn a_geyser_launches_a_player_in_its_column_unless_flying_or_out_of_it() {
        let launch = crate::ticker::GeyserLaunch {
            area: Aabb {
                min: DVec3::new(0.0, 1.0, 0.0),
                max: DVec3::new(1.0, 5.0, 1.0),
            },
            water_blocks: 0,
        };
        let force = f64::from(0.2_f32);
        let mut player = PlayerState::new(DVec3::new(0.5, 1.0, 0.5));
        player.fall_distance = 3.0;
        player.geyser_launch(&launch);
        assert_eq!(player.velocity, DVec3::new(0.0, force, 0.0));
        assert_eq!(player.fall_distance, 1.0);
        // At the cap no more; flying only the fall is checked.
        player.velocity.y = f64::from(0.3_f32);
        player.geyser_launch(&launch);
        assert_eq!(player.velocity.y, f64::from(0.3_f32));
        player.velocity = DVec3::ZERO;
        player.fall_distance = 2.0;
        player.abilities.flags.set(Ability::Flying, true);
        player.geyser_launch(&launch);
        assert_eq!((player.velocity, player.fall_distance), (DVec3::ZERO, 1.0));
        player.abilities.flags.set(Ability::Flying, false);
        player.feet = DVec3::new(2.5, 1.0, 0.5);
        player.geyser_launch(&launch);
        assert_eq!(player.velocity, DVec3::ZERO);
    }

    #[test]
    fn crawling_out_of_water_slows_the_input_like_sneaking() {
        let mut player = PlayerState::new(DVec3::ZERO);
        let forward = MoveInput {
            forward: 1.0,
            ..MoveInput::default()
        };
        player.pose = Pose::Swimming;
        let (crawl, _) = player.movement_input(forward);
        assert!((crawl - 0.98 * 0.3).abs() < 1e-6, "{crawl}");
        player.flags.set(PlayerFlag::InWater, true);
        let (swim, _) = player.movement_input(forward);
        assert!((swim - 0.98).abs() < 1e-6, "{swim}");
    }

    #[test]
    fn the_servers_sprint_flag_leaves_the_speed_modifier() {
        let mut player = PlayerState::new(DVec3::ZERO);
        player.set_sprinting(true);
        player.set_synced_sprinting(false);
        assert!(!player.sprinting());
        assert!((player.movement_speed() - 0.13).abs() < 1e-6);
    }

    #[test]
    fn a_knockback_hit_slows_and_stops_the_sprint() {
        let mut player = PlayerState::new(DVec3::ZERO);
        player.set_sprinting(true);
        player.set_velocity(DVec3::new(0.5, -0.1, 0.25));
        player.knockback_attack_slowdown();
        assert!(!player.sprinting());
        assert!((player.movement_speed() - 0.1).abs() < 1e-7);
        assert!(
            player
                .velocity()
                .abs_diff_eq(DVec3::new(0.3, -0.1, 0.15), 1e-12)
        );
    }

    #[test]
    fn speed_effects_scale_the_movement_speed() {
        let mut player = PlayerState::new(DVec3::ZERO);
        assert!((player.movement_speed() - 0.1).abs() < 1e-7);
        player.set_speed_effects(1.2);
        assert!((player.movement_speed() - 0.12).abs() < 1e-7);
    }

    /// Stone (state 1) from the bottom up to y = 63 around the origin.
    fn flat_world(wall: bool) -> Level {
        let mut level = Level::default();
        for cx in -2..=2 {
            for cz in -2..=2 {
                let mut sections: Vec<Section> = (0..24).map(|_| Section::empty()).collect();
                for section in &mut sections[..8] {
                    *section = Section::filled(1);
                }
                if wall && cx == 1 {
                    for y in 0..3 {
                        for z in 0..16 {
                            sections[8].set(y * 256 + z * 16 + 4, 1);
                        }
                    }
                }
                level.insert(Chunk::new(cx, cz, sections));
            }
        }
        level
    }

    #[test]
    fn standing_on_an_edge_takes_friction_from_the_supporting_block() {
        let mut level = flat_world(false);
        let ice = pumpkin_data::Block::ICE.default_state.id.as_u16();
        level.set_block([0, 63, 0], ice, false);
        level.set_block([1, 63, 0], 0, false);
        let mut player = PlayerState::new(DVec3::new(1.02, 64.0, 0.5));
        player.flags.set(PlayerFlag::OnGround, true);
        player.update_supporting_block(&level, DVec3::ZERO);
        assert_eq!(player.support.block, Some((0, 63, 0)));
        assert_eq!(player.block_below(&level), &pumpkin_data::Block::ICE);
        player.flags.set(PlayerFlag::OnGround, false);
        player.update_supporting_block(&level, DVec3::ZERO);
        assert_eq!(player.support.block, None);
    }

    #[test]
    fn a_player_inside_a_wall_is_pushed_out_sideways() {
        let level = flat_world(true);
        let mut player = PlayerState::new(DVec3::new(19.9, 64.0, 5.5));
        player.push_out_of_blocks(&level);
        assert!(
            (player.velocity.x + 0.1).abs() < 1e-9,
            "{:?}",
            player.velocity
        );
        let mut clear = PlayerState::new(DVec3::new(10.5, 64.0, 5.5));
        clear.push_out_of_blocks(&level);
        assert_eq!(clear.velocity, DVec3::ZERO);
    }

    #[test]
    fn a_sneaking_player_stays_on_a_ledge_and_a_blocked_nudge_is_not_made() {
        let mut level = flat_world(false);
        for x in 1..4 {
            for z in -2..3 {
                for y in 56..64 {
                    level.set_block([x, y, z], 0, false);
                }
            }
        }
        let mut player = PlayerState::new(DVec3::new(1.2, 64.0, 0.5));
        player.flags.set(PlayerFlag::OnGround, true);
        player.velocity = DVec3::new(0.2, 0.0, 0.0);
        player.move_colliding(&level, true);
        assert!(
            player.feet.x > 1.2 && player.feet.x <= 1.3 + 1.0e-6,
            "{}",
            player.feet.x
        );
    }

    #[test]
    fn ducking_glides_the_camera_while_the_true_eye_drops_at_once() {
        let level = flat_world(false);
        let mut player = PlayerState::new(DVec3::new(0.5, 64.0, 0.5));
        let step = |player: &mut PlayerState, input: MoveInput| {
            player.tick_camera_eye();
            player.tick(input, &level, 20, SPRINT_WINDOW_DEFAULT);
        };
        // `Camera.eyeHeight` rises from the feet on the first ticks.
        step(&mut player, MoveInput::default());
        assert_eq!(player.camera_eye_heights(), (0.0, EYE_HEIGHT * 0.5));
        for _ in 0..30 {
            step(&mut player, MoveInput::default());
        }
        let sneak = MoveInput {
            sneak: true,
            ..MoveInput::default()
        };
        step(&mut player, sneak);
        step(&mut player, sneak);
        player.update_render(1.0, 0.05);
        let half = EYE_HEIGHT + (CROUCH_EYE_HEIGHT - EYE_HEIGHT) * 0.5;
        assert!((player.eye().y - player.feet.y - f64::from(CROUCH_EYE_HEIGHT)).abs() < 1e-5);
        assert!((player.camera_eye().y - player.feet.y - f64::from(half)).abs() < 1e-5);
        for _ in 0..12 {
            step(&mut player, sneak);
        }
        player.update_render(1.0, 0.05);
        assert!((player.camera_eye().y - player.eye().y).abs() < 1e-3);
    }

    /// A one block high platform over x <= 0 on the flat world (top y = 65).
    fn platform() -> Level {
        let mut level = flat_world(false);
        for x in -10..=0 {
            for z in -3..=4 {
                level.set_block([x, 64, z], 1, false);
            }
        }
        level
    }

    #[test]
    fn sprinting_off_a_ledge_leaves_the_ground_on_the_tick_the_box_clears_it() {
        let level = platform();
        let mut player = PlayerState::new(DVec3::new(-3.5, 65.0, 0.5));
        player.y_rot = 270.0; // east
        for _ in 0..3 {
            player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(player.flags.on(PlayerFlag::OnGround));
        let mut fell_at = None;
        let mut trail = Vec::new();
        for tick in 0..40 {
            let from = player.feet.x;
            player.tick(forward(true), &level, 20, SPRINT_WINDOW_DEFAULT);
            trail.push((
                player.flags.on(PlayerFlag::OnGround),
                player.feet.y,
                player.feet.x,
            ));
            let began_clear = from - f64::from(0.6_f32) / 2.0 >= 1.0;
            if !player.flags.on(PlayerFlag::OnGround) && fell_at.is_none() {
                fell_at = Some(tick);
                assert!(began_clear, "left the ground early: {trail:?}");
            }
            assert!(
                !(player.flags.on(PlayerFlag::OnGround) && began_clear && fell_at.is_none()),
                "still on the ground past the edge: {trail:?}"
            );
        }
        let first = fell_at.expect("fell");
        assert_eq!(trail[first - 1].1, 65.0);
        assert!((trail[first].1 - (65.0 - 0.0784)).abs() < 1e-6, "{trail:?}");
        let (mut v, mut y) = (-0.0784_f64, trail[first].1);
        for t in &trail[first + 1..first + 4] {
            v = (v - 0.08) * f64::from(0.98_f32);
            y += v;
            assert!((t.1 - y).abs() < 1e-6, "{trail:?}");
        }
    }

    #[test]
    fn a_sprint_jump_from_standing_pushes_its_boost_on_last_tick_s_walking_speed() {
        let level = flat_world(false);
        let standing = || {
            let mut player = PlayerState::new(DVec3::new(0.5, 64.0, 0.5));
            for _ in 0..5 {
                player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
            }
            player
        };
        let (mut sprinter, mut walker) = (standing(), standing());
        let jump = |sprint| MoveInput {
            jump: true,
            ..forward(sprint)
        };
        sprinter.tick(jump(true), &level, 20, SPRINT_WINDOW_DEFAULT);
        walker.tick(jump(false), &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(sprinter.sprinting());
        // 0.2 of sprint jump plus 0.98 input × 0.1, the speed before the sprint.
        let step = (sprinter.feet.z - 0.5).abs();
        assert!((step - (0.2 + 0.098)).abs() < 1e-6, "{step}");
        assert!(((walker.feet.z - 0.5).abs() - 0.098).abs() < 1e-6);
    }

    #[test]
    fn holding_back_with_forward_between_taps_spoils_the_double_tap() {
        let level = flat_world(false);
        for (backward, sprints) in [(false, true), (true, false)] {
            let mut player = PlayerState::new(DVec3::new(0.5, 64.0, 0.5));
            let both = MoveInput {
                backward,
                ..MoveInput::default()
            };
            for input in [forward(false), MoveInput::default(), both, forward(false)] {
                player.tick(input, &level, 20, SPRINT_WINDOW_DEFAULT);
            }
            assert_eq!(player.sprinting(), sprints, "back held {backward}");
        }
    }

    #[test]
    fn the_crouch_follows_the_sneak_key_a_tick_late() {
        let level = flat_world(false);
        let mut player = PlayerState::new(DVec3::new(0.5, 64.0, 0.5));
        let sneak = MoveInput {
            sneak: true,
            ..MoveInput::default()
        };
        player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        player.tick(sneak, &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(!player.crouching());
        player.tick(sneak, &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(player.crouching());
    }

    #[test]
    fn a_fast_fall_onto_slime_bounces_and_sneaking_stops_it() {
        for (sneak, bounces) in [(false, true), (true, false)] {
            let mut level = flat_world(false);
            let slime = pumpkin_data::Block::SLIME_BLOCK.default_state.id.as_u16();
            for x in -2..=3 {
                for z in -2..=3 {
                    level.set_block([x, 63, z], slime, false);
                }
            }
            let mut player = PlayerState::new(DVec3::new(0.5, 80.0, 0.5));
            let input = MoveInput {
                sneak,
                ..MoveInput::default()
            };
            let mut went_up = false;
            for _ in 0..60 {
                player.tick(input, &level, 20, SPRINT_WINDOW_DEFAULT);
                went_up |= player.velocity.y > 0.2;
            }
            assert_eq!(went_up, bounces, "sneak {sneak}");
        }
    }

    #[test]
    fn a_cobweb_resets_the_fall_before_the_tick_s_descent_is_added() {
        let mut level = flat_world(false);
        let web = pumpkin_data::Block::COBWEB.default_state.id.as_u16();
        level.set_block([0, 70, 0], web, false);
        let mut player = PlayerState::new(DVec3::new(0.5, 70.5, 0.5));
        player.fall_distance = 10.0;
        player.velocity.y = -0.5;
        player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        let fell = player.prev_feet.y - player.feet.y;
        assert!(fell > 0.0);
        assert!(
            (player.fall_distance - fell).abs() < 1e-9,
            "{}",
            player.fall_distance
        );
    }

    #[test]
    fn a_block_that_comes_back_over_the_player_is_found_and_the_snap_keeps_motion() {
        let mut level = flat_world(false);
        let mut player = PlayerState::new(DVec3::new(0.5, 63.5, 0.5));
        level.set_block([0, 63, 0], 0, true);
        assert!(!player.is_colliding_with_block(&level, [0, 63, 0]));
        level.set_block([0, 63, 0], 1, false);
        assert!(player.is_colliding_with_block(&level, [0, 63, 0]));
        player.velocity = DVec3::new(0.1, -0.3, 0.0);
        player.snap_to(DVec3::new(0.5, 65.0, 0.5));
        assert_eq!(player.feet(), DVec3::new(0.5, 65.0, 0.5));
        assert_eq!(player.velocity.y, -0.3);
        assert!(!player.is_colliding_with_block(&level, [0, 63, 0]));
    }

    /// A lake: stone up to y = 51, then water to y = 63.
    fn lake() -> Level {
        let mut level = Level::default();
        let water = pumpkin_data::Block::WATER.default_state.id.as_u16();
        for cx in -2..=2 {
            for cz in -2..=2 {
                let mut sections: Vec<Section> = (0..24).map(|_| Section::empty()).collect();
                for section in &mut sections[..7] {
                    *section = Section::filled(1);
                }
                for y in 0..16 {
                    for i in 0..256 {
                        sections[7].set(y * 256 + i, if y < 4 { 1 } else { water });
                    }
                }
                level.insert(Chunk::new(cx, cz, sections));
            }
        }
        level
    }

    #[test]
    fn sprinting_under_water_swims_flat_and_follows_the_look() {
        let level = lake();
        let mut player = PlayerState::new(DVec3::new(0.5, 58.0, 0.5));
        player.pitch_degrees = 45.0;
        for _ in 0..4 {
            player.tick(forward(false), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(player.in_water() && !player.swimming());
        let start = player.feet.y;
        for _ in 0..6 {
            player.tick(forward(true), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(player.swimming() && player.visually_swimming());
        assert!(player.swim_amount > 0.0);
        assert_eq!(player.box_height(), SWIM_HEIGHT);
        assert!((player.eye_height() - SWIM_EYE_HEIGHT).abs() < 1e-6);
        assert!(!player.flags.on(PlayerFlag::Crouching));
        assert!(player.feet.y < start, "looking down swims down");
        for _ in 0..30 {
            player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(!player.swimming() && !player.visually_swimming());
        assert_eq!(player.swim_amount, 0.0);
    }

    /// A pool one block deep on the floor: `state` at y = 64 around the origin.
    fn pool(state: u16) -> Level {
        let mut level = flat_world(false);
        for x in -3..=3 {
            for z in -3..=3 {
                level.set_block([x, 64, z], state, false);
            }
        }
        level
    }

    fn jump() -> MoveInput {
        MoveInput {
            jump: true,
            ..MoveInput::default()
        }
    }

    /// Water of `amount` (8 a source, 1 the thinnest flowing layer).
    fn water(amount: u16) -> u16 {
        pumpkin_data::Block::WATER.default_state.id.as_u16() + (8 - amount) % 8
    }

    #[test]
    fn jumping_in_water_a_block_deep_swims_up_instead_of_jumping() {
        let level = pool(water(8));
        let mut player = standing(&level, 0.0);
        assert!(player.in_water());
        player.tick(jump(), &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(player.velocity.y < 0.05, "jumped at {}", player.velocity.y);
        let start = player.feet.y;
        for _ in 0..20 {
            player.tick(jump(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(player.feet.y > start + 0.2, "rose to {}", player.feet.y);
    }

    #[test]
    fn shallow_water_and_land_are_jumped_out_of() {
        for level in [pool(water(1)), flat_world(false)] {
            let mut player = standing(&level, 0.0);
            player.tick(jump(), &level, 20, SPRINT_WINDOW_DEFAULT);
            assert!(player.velocity.y > 0.3, "jumped at {}", player.velocity.y);
        }
    }

    #[test]
    fn a_thin_layer_below_the_feet_is_no_water() {
        let level = pool(water(1));
        let mut player = PlayerState::new(DVec3::new(0.5, 64.5, 0.5));
        player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(!player.in_water());
        assert!(player.velocity.y < -0.07, "fell at {}", player.velocity.y);
    }

    #[test]
    fn lava_a_block_deep_is_swum_up_too() {
        let level = pool(pumpkin_data::Block::LAVA.default_state.id.as_u16());
        let mut player = standing(&level, 0.0);
        player.tick(jump(), &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(player.velocity.y < 0.05, "jumped at {}", player.velocity.y);
    }

    #[test]
    fn water_touching_lava_still_counts_as_water() {
        let mut level = pool(pumpkin_data::Block::LAVA.default_state.id.as_u16());
        level.set_block([0, 65, 0], water(8), false);
        let mut player = standing(&level, 0.0);
        player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(player.in_water());
    }

    #[test]
    fn dolphins_grace_swims_faster() {
        let level = lake();
        let distance = |grace: bool| {
            let mut player = PlayerState::new(DVec3::new(0.5, 58.0, 0.5));
            player.set_physics_effects(PhysicsEffects {
                dolphins_grace: grace,
                ..PhysicsEffects::default()
            });
            for _ in 0..20 {
                player.tick(forward(false), &level, 20, SPRINT_WINDOW_DEFAULT);
            }
            let moved = player.feet - DVec3::new(0.5, 58.0, 0.5);
            (moved.x * moved.x + moved.z * moved.z).sqrt()
        };
        assert!(distance(true) > distance(false) * 2.0);
    }

    /// Standing on the floor, facing `yaw` (Melon degrees).
    fn standing(level: &Level, yaw: f32) -> PlayerState {
        let mut player = PlayerState::new(DVec3::new(0.5, 64.0, 0.5));
        player.y_rot = yaw + 180.0;
        for _ in 0..5 {
            player.tick(MoveInput::default(), level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(player.on_ground());
        player
    }

    fn forward(sprint: bool) -> MoveInput {
        MoveInput {
            forward: 1.0,
            sprint,
            ..MoveInput::default()
        }
    }

    #[test]
    fn a_passenger_runs_only_where_the_vehicle_lets_it_and_its_view_eases() {
        let level = flat_world(false);
        let mut player = PlayerState::new(DVec3::new(0.5, 70.0, 0.5));
        let seat = DVec3::new(0.5, 70.0, 0.5);
        player.ride_tick(seat, None);
        player.ride_step(forward(true), &level, SPRINT_WINDOW_DEFAULT, true);
        assert!(player.sprinting(), "a steered camel runs");
        player.ride_tick(seat, None);
        player.shift_y_rot(10.0);
        player.set_look(player.y_rot() + 4.0, 0.0);
        player.partial = 0.5;
        assert!((player.view_angles().y_rot - (player.y_rot() - 2.0)).abs() < 1e-4);
        player.ride_step(forward(false), &level, SPRINT_WINDOW_DEFAULT, false);
        assert!(!player.sprinting(), "nothing else lets it");
    }

    #[test]
    fn jumping_in_the_air_with_a_glider_glides_forward_until_the_server_ends_it() {
        let level = flat_world(false);
        let mut player = PlayerState::new(DVec3::new(0.5, 90.0, 0.5));
        player.set_glider_worn(true);
        player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        let jump = MoveInput {
            jump: true,
            ..MoveInput::default()
        };
        player.tick(jump, &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(player.gliding() && player.take_glide_start());
        assert_eq!(player.move_mode(), MoveMode::Glide);
        assert_eq!(player.box_height(), SWIM_HEIGHT);
        player.set_rotation(0.0, 20.0);
        let start = player.feet.y;
        for _ in 0..15 {
            player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(
            player.feet.z < 0.5 - 0.5 && player.feet.y < start,
            "{:?}",
            player.feet
        );
        player.set_rotation(0.0, 90.0);
        for _ in 0..200 {
            player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(
            player.on_ground() && player.gliding(),
            "landing waits for the server"
        );
    }

    #[test]
    fn a_riptide_from_the_ground_hops_and_pushes_along_the_look() {
        let level = flat_world(false);
        let mut player = standing(&level, 0.0);
        let before = player.velocity;
        player.start_riptide(&level, 1);
        assert!(player.spin_attacking() && !player.on_ground());
        assert!(player.feet.y > 64.0 + 1.0);
        let push = player.velocity - before;
        assert!((push.length() - 1.5).abs() < 1e-3, "{push}");
        player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(player.take_spin_sweep().is_some());
    }

    /// Blocks moved horizontally in the last of `ticks` ticks.
    fn speed_after(player: &mut PlayerState, level: &Level, input: MoveInput, ticks: u32) -> f64 {
        let mut last = 0.0;
        for _ in 0..ticks {
            let before = player.feet;
            player.tick(input, level, 20, SPRINT_WINDOW_DEFAULT);
            let moved = player.feet - before;
            last = (moved.x * moved.x + moved.z * moved.z).sqrt();
        }
        last
    }

    /// Flat ground with a ladder column in the block at x 0, z 0, y 64..72.
    fn ladder_world(state: u16) -> Level {
        let mut level = Level::default();
        for cx in -2..=2 {
            for cz in -2..=2 {
                let mut sections: Vec<Section> = (0..24).map(|_| Section::empty()).collect();
                for section in &mut sections[..8] {
                    *section = Section::filled(1);
                }
                if cx == 0 && cz == 0 {
                    for y in 0..8 {
                        sections[8].set(y * 256, state);
                    }
                }
                level.insert(Chunk::new(cx, cz, sections));
            }
        }
        level
    }

    #[test]
    fn ladders_carry_up_hold_on_sneak_and_slow_the_fall() {
        let ladder = pumpkin_data::Block::LADDER.default_state.id.as_u16();
        let level = ladder_world(ladder);
        let mut player = PlayerState::new(DVec3::new(0.5, 64.0, 0.5));
        for _ in 0..5 {
            player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(player.flags.on(PlayerFlag::OnClimbable));
        assert!(!player.is_pushable());
        let jump = MoveInput {
            jump: true,
            ..MoveInput::default()
        };
        for _ in 0..10 {
            player.tick(jump, &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(player.feet.y > 65.2, "climbed to {}", player.feet.y);
        let sneak = MoveInput {
            sneak: true,
            ..MoveInput::default()
        };
        for _ in 0..4 {
            player.tick(sneak, &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        let held = player.feet.y;
        for _ in 0..5 {
            player.tick(sneak, &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!((player.feet.y - held).abs() < 1e-9);
        let before = player.feet.y;
        player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(before - player.feet.y <= 0.15 + 1e-6);
    }

    #[test]
    fn leaving_the_ladder_top_gets_no_climb_boost_that_tick() {
        let ladder = pumpkin_data::Block::LADDER.default_state.id.as_u16();
        let level = ladder_world(ladder);
        let mut player = PlayerState::new(DVec3::new(0.5, 70.0, 0.5));
        let jump = MoveInput {
            jump: true,
            ..MoveInput::default()
        };
        for _ in 0..40 {
            player.tick(jump, &level, 20, SPRINT_WINDOW_DEFAULT);
            if player.feet.y >= 72.0 {
                assert!(!player.flags.on(PlayerFlag::OnClimbable));
                assert!(player.velocity.y < 0.1, "boosted: {}", player.velocity.y);
                return;
            }
        }
        panic!("never left the ladder at {}", player.feet.y);
    }

    #[test]
    fn server_attributes_change_jump_gravity_scale_and_speed() {
        use pumpkin_data::attributes::Attributes as A;
        let level = flat_world(false);
        let peak = |player: &mut PlayerState| {
            let jump = MoveInput {
                jump: true,
                ..MoveInput::default()
            };
            let mut top = player.feet.y;
            for _ in 0..30 {
                player.tick(jump, &level, 20, SPRINT_WINDOW_DEFAULT);
                top = top.max(player.feet.y);
            }
            top - 64.0
        };
        let mut normal = standing(&level, 0.0);
        let normal_peak = peak(&mut normal);
        let mut strong = standing(&level, 0.0);
        strong.set_attribute(A::JUMP_STRENGTH.id, 0.84, vec![]);
        assert!(peak(&mut strong) > normal_peak * 1.5);
        let mut light = standing(&level, 0.0);
        light.set_attribute(A::GRAVITY.id, 0.04, vec![]);
        assert!(peak(&mut light) > normal_peak * 1.5);

        let mut small = standing(&level, 0.0);
        small.set_attribute(A::SCALE.id, 0.5, vec![]);
        assert!((small.box_height() - 0.9).abs() < 1e-6);
        assert!((small.eye_height() - 0.81).abs() < 1e-6);

        let mut fast = standing(&level, 0.0);
        fast.set_attribute(A::MOVEMENT_SPEED.id, 0.2, vec![]);
        let speed = speed_after(&mut fast, &level, forward(false), 40);
        let mut base = standing(&level, 0.0);
        let base_speed = speed_after(&mut base, &level, forward(false), 40);
        assert!((speed / base_speed - 2.0).abs() < 0.01);
    }

    #[test]
    fn slow_falling_caps_gravity_while_falling() {
        let mut player = PlayerState::new(DVec3::ZERO);
        player.velocity.y = -0.5;
        assert_eq!(player.effective_gravity(), 0.08);
        player.set_physics_effects(PhysicsEffects {
            slow_falling: true,
            ..PhysicsEffects::default()
        });
        assert_eq!(player.effective_gravity(), 0.01);
        player.velocity.y = 0.3;
        assert_eq!(player.effective_gravity(), 0.08);
    }

    #[test]
    fn a_cobweb_nearly_stops_the_player() {
        let web = pumpkin_data::Block::COBWEB.default_state.id.as_u16();
        let level = ladder_world(web);
        let mut player = PlayerState::new(DVec3::new(0.5, 64.0, 0.5));
        for _ in 0..5 {
            player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        let speed = speed_after(&mut player, &level, forward(false), 10);
        assert!(speed < 0.06, "speed {speed}");
        let mut faller = PlayerState::new(DVec3::new(0.5, 70.0, 0.5));
        for _ in 0..10 {
            faller.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(70.0 - faller.feet.y < 1.0, "fell {}", 70.0 - faller.feet.y);
    }

    #[test]
    fn flowing_water_carries_the_player_and_a_flier_is_not_carried() {
        let source = pumpkin_data::Block::WATER.default_state.id.as_u16();
        let mut level = Level::default();
        for cx in -1..=1 {
            for cz in -1..=1 {
                let mut sections: Vec<Section> = (0..24).map(|_| Section::empty()).collect();
                for section in &mut sections[..8] {
                    *section = Section::filled(1);
                }
                if cx == 0 && cz == 0 {
                    for x in 0..8usize {
                        for y in 0..2usize {
                            sections[8].set(y * 256 + 4 * 16 + x, source + x.wrapping_as::<u16>());
                        }
                    }
                }
                level.insert(Chunk::new(cx, cz, sections));
            }
        }
        let start = DVec3::new(3.5, 64.0, 4.5);
        let mut player = PlayerState::new(start);
        for _ in 0..20 {
            player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(player.feet.x > start.x + 0.05, "moved to {}", player.feet.x);
    }

    #[test]
    fn walking_and_sprinting_reach_vanilla_speeds() {
        let level = flat_world(false);
        let mut player = standing(&level, 0.0);
        let walk = speed_after(&mut player, &level, forward(false), 40);
        assert!((walk - 0.21585).abs() < 1.0e-3, "walking at {walk}/tick");
        let sprint = speed_after(&mut player, &level, forward(true), 40);
        assert!(player.sprinting());
        assert!(
            (sprint - 0.2806).abs() < 1.0e-3,
            "sprinting at {sprint}/tick"
        );
        assert!(
            (player.feet.y - 64.0).abs() < 1.0e-9,
            "sank to {}",
            player.feet.y
        );
    }

    #[test]
    fn letting_go_stops_within_a_second() {
        let level = flat_world(false);
        let mut player = standing(&level, 0.0);
        speed_after(&mut player, &level, forward(false), 40);
        let coasting = speed_after(&mut player, &level, MoveInput::default(), 1);
        assert!(coasting < 0.2 && coasting > 0.05, "{coasting}");
        let stopped = speed_after(&mut player, &level, MoveInput::default(), 20);
        assert_eq!(stopped, 0.0);
        assert!(!player.sprinting());
    }

    #[test]
    fn creative_players_double_tap_jump_to_fly_and_land_to_stop() {
        let level = flat_world(false);
        let mut player = standing(&level, 0.0);
        player.abilities = crate::game_mode::GameMode::Creative.abilities(player.abilities);
        let jump = MoveInput {
            jump: true,
            ..MoveInput::default()
        };
        player.tick(jump, &level, 20, SPRINT_WINDOW_DEFAULT);
        player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(!player.flying());
        player.tick(jump, &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(player.flying());
        assert!(player.take_abilities_changed());
        for _ in 0..20 {
            player.tick(jump, &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        let height = player.feet.y;
        assert!(height > 66.0, "only reached {height}");
        for _ in 0..40 {
            player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!((player.feet.y - height).abs() < 1.0, "fell while flying");
        let sneak = MoveInput {
            sneak: true,
            ..MoveInput::default()
        };
        for _ in 0..200 {
            player.tick(sneak, &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(!player.flying(), "still flying on the ground");
        assert!(player.on_ground());
    }

    #[test]
    fn spectators_fly_through_walls() {
        let level = flat_world(true);
        let mut player = standing(&level, 90.0);
        player.feet.x = 19.0;
        player.abilities = crate::game_mode::GameMode::Spectator.abilities(player.abilities);
        player.set_spectator(true);
        for _ in 0..40 {
            player.tick(forward(false), &level, 20, SPRINT_WINDOW_DEFAULT);
        }
        assert!(
            player.feet.x > 21.0,
            "stopped at the wall: {}",
            player.feet.x
        );
        assert!(player.flying());
        assert!(!player.horizontal_collision());
    }

    #[test]
    fn brushing_a_wall_keeps_the_sprint_but_running_into_it_ends_it() {
        let level = flat_world(true);
        let mut player = standing(&level, 175.0);
        player.feet.x = 19.6;
        speed_after(&mut player, &level, forward(true), 1);
        assert!(player.sprinting());
        speed_after(&mut player, &level, forward(true), 20);
        assert!(player.horizontal_collision(), "never reached the wall");
        assert!(player.sprinting(), "a glancing wall stopped the sprint");
        assert!(player.feet.x <= 20.0 - 0.3 + 1.0e-7);

        player.y_rot = 270.0;
        speed_after(&mut player, &level, forward(true), 5);
        assert!(!player.sprinting(), "running into the wall kept sprinting");
    }

    #[test]
    fn knockback_is_applied_and_fades() {
        let level = flat_world(false);
        let mut player = standing(&level, 0.0);
        player.set_velocity(DVec3::new(0.4, 0.36, 0.0));
        player.tick(MoveInput::default(), &level, 20, SPRINT_WINDOW_DEFAULT);
        assert!(
            player.feet.x > 0.8 && player.feet.y > 64.0,
            "{:?}",
            player.feet
        );
        speed_after(&mut player, &level, MoveInput::default(), 60);
        assert!(player.on_ground());
        assert_eq!(player.velocity().x, 0.0);
    }
}

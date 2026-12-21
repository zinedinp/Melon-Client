//! The movement tick (`LocalPlayer.aiStep` into `LivingEntity.travel`):
//! the shared frame and physics. Each way of moving is a [`MoveState`].

mod firework;
mod fluid;
mod fly;
mod glide;
mod land;
mod levitation;
mod pose;
mod riptide;
mod state;

pub use pose::Pose;
pub(crate) use state::MoveStates;
pub use state::{MoveState, Travel, priority};

use super::{
    FLUID_JUMP, INPUT_DAMPING, JUMP_DELAY_TICKS, MoveInput, PlayerState, SPRINT_JUMP_BOOST,
    VERTICAL_DRAG,
};
use crate::fluid::FluidKind;
use crate::game_mode::Ability;
use crate::level::Level;
use crate::physics::{self, Aabb};
use crate::player::PlayerFlag;
use glam::DVec3;
use miraculix::cast::Cast;

impl PlayerState {
    /// One game tick. Does nothing while the chunk under the player hasn't
    /// arrived: `TransientEntitySectionManager` ticks only entities in
    /// loaded chunks.
    pub fn tick(&mut self, input: MoveInput, level: &Level, food: i32, sprint_window: u32) {
        // `Player.isImmobile`.
        let input = if self.bed.is_some() {
            MoveInput::default()
        } else {
            input
        };
        self.prev_feet = self.feet;
        self.flight_clock.start_tick(self.velocity);
        self.walk_dist_old = self.walk_dist;
        if !level.is_loaded_at(
            self.feet.x.floor().saturating_as::<i32>(),
            self.feet.z.floor().saturating_as::<i32>(),
        ) {
            return;
        }
        self.update_bob();
        let before = self.bounding_box();
        self.travel(input, level, food, sprint_window);
        self.speed = self.movement_speed();
        self.apply_block_effects(level, input.sneak);
        self.flight_clock
            .count_glide(self.flags.on(PlayerFlag::Gliding));
        if self.spin_ticks > 0 {
            self.spin_ticks -= 1;
            self.spin_sweep = Some(Aabb {
                min: before.min.min(self.bounding_box().min),
                max: before.max.max(self.bounding_box().max),
            });
        }
        let moved = self.feet - self.prev_feet;
        let horizontal = (moved.x * moved.x + moved.z * moved.z)
            .sqrt()
            .nearest_as::<f32>();
        self.walk_dist += horizontal * 0.6;
        self.walk.tick(horizontal, false);
        self.update_player_pose(level, input.sneak);
    }

    /// `Camera.tick`'s eye height, easing toward the pose's before the entities tick.
    pub fn tick_camera_eye(&mut self) {
        self.tick_camera_eye_toward(self.eye_height());
    }

    /// `Camera.tick`'s eye height, easing toward another camera entity's `height`.
    pub fn tick_camera_eye_toward(&mut self, height: f32) {
        self.camera_eye_old = self.camera_eye;
        self.camera_eye += (height - self.camera_eye) * 0.5;
    }

    /// `Camera.eyeHeightOld` and `eyeHeight`: the camera outlives the world it shows.
    #[must_use]
    pub const fn camera_eye_heights(&self) -> (f32, f32) {
        (self.camera_eye_old, self.camera_eye)
    }

    /// Carries [`camera_eye_heights`](Self::camera_eye_heights) over from the last world.
    pub const fn set_camera_eye_heights(&mut self, (old, now): (f32, f32)) {
        self.camera_eye_old = old;
        self.camera_eye = now;
    }

    /// `AbstractClientPlayer.updateBob`: the view bobs with the speed on
    /// the ground, alive.
    fn update_bob(&mut self) {
        let target = if self.flags.on(PlayerFlag::OnGround)
            && !self.flags.on(PlayerFlag::DeadOrDying)
            && !self.flags.on(PlayerFlag::Swimming)
        {
            let v = self.velocity;
            ((v.x * v.x + v.z * v.z).sqrt().nearest_as::<f32>()).min(0.1)
        } else {
            0.0
        };
        self.bob_old = self.bob;
        self.bob += (target - self.bob) * 0.4;
    }

    /// Adds a movement state; see [`MoveState`].
    // TODO(mods): Rust only; client mod code (native/wasm) has no bridge to
    // register a state yet.
    pub fn register_move_state(&mut self, state: Box<dyn MoveState>) {
        self.move_states.add(state);
    }

    /// `melon:movement`'s `Allowed`: the mod states this server accepts.
    pub fn set_allowed_moves(&mut self, ids: Vec<String>) {
        self.allowed_moves = ids;
    }

    pub(crate) fn move_allowed(&self, id: &str) -> bool {
        self.allowed_moves.iter().any(|allowed| allowed == id)
    }

    /// `melon:movement`'s `Denied`: the server refused the start of `id`.
    pub fn deny_move(&mut self, id: &str) {
        let mut states = std::mem::take(&mut self.move_states);
        if let Some(state) = states.by_server_id(id) {
            state.denied(self);
        }
        self.move_states = states;
    }

    /// The mod states that began since the last call, for `Start`.
    pub fn take_started_moves(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.started_moves)
    }

    /// The mode the last tick moved in; a riptide spin over anything but
    /// flight.
    #[cfg(test)]
    pub(crate) fn move_mode(&self) -> super::MoveMode {
        if self.spin_ticks > 0 && !self.abilities.flags.on(Ability::Flying) {
            super::MoveMode::SpinAttack
        } else {
            self.move_mode
        }
    }

    /// The pose and flags, the states' bookkeeping, then the first active
    /// state moves the player.
    fn travel(&mut self, input: MoveInput, level: &Level, food: i32, sprint_window: u32) {
        let was_jumping = self.flags.on(PlayerFlag::HadJump);
        self.flags.set(PlayerFlag::HadJump, input.jump);
        let heights = self.update_fluid_interaction(level);
        self.flags.set(PlayerFlag::InLava, heights.in_lava());
        let can_stand = self.fits_in_pose(level, Pose::Standing);
        let fits_crouched = self.fits_in_pose(level, Pose::Crouching);
        self.update_water_state(level, heights.in_water());
        self.flags
            .set(PlayerFlag::OnClimbable, self.compute_on_climbable(level));
        self.flags.set(
            PlayerFlag::Crouching,
            self.bed.is_none()
                && !self.abilities.flags.on(Ability::Flying)
                && !self.flags.on(PlayerFlag::Spectator)
                && !self.flags.on(PlayerFlag::Swimming)
                && fits_crouched
                // `isShiftKeyDown` before `input.tick`: last tick's key.
                && (self.flags.on(PlayerFlag::HadSneak) || !can_stand),
        );
        self.update_sprint(input, self.fed_enough(food), sprint_window);

        let env = Travel::new(self, level, input, was_jumping, heights);
        let mut states = std::mem::take(&mut self.move_states);
        states.update(self, &env);
        self.flags
            .set(PlayerFlag::WasGliding, self.flags.on(PlayerFlag::Gliding));

        self.push_out_of_blocks(level);
        self.intent = env.relative(env.forward, env.strafe, 1.0);
        self.no_jump_delay = self.no_jump_delay.saturating_sub(1);
        if self.velocity.x * self.velocity.x + self.velocity.z * self.velocity.z < 9.0e-6 {
            self.velocity.x = 0.0;
            self.velocity.z = 0.0;
        }
        if self.velocity.y.abs() < 0.003 {
            self.velocity.y = 0.0;
        }
        self.jump_trigger_ticks = self.jump_trigger_ticks.saturating_sub(1);

        let mut server_move = None;
        if let Some(state) = states.select(self, &env) {
            if !state.own_vertical_input() {
                self.vertical_input(&env);
            }
            self.move_mode = state.mode(self);
            server_move = state.server_id();
            self.update_fall_flying();
            self.reset_fall_while_floating();
            state.travel(self, &env);
        }
        if server_move.is_some() && server_move != self.server_move {
            self.started_moves.extend(server_move);
        }
        self.server_move = server_move;
        self.move_states = states;
    }

    /// A passenger's `baseTick` fluid state and `aiStep` sprint: it keeps
    /// running only on a vehicle that `canSprint` and that it moves.
    pub fn ride_step(
        &mut self,
        input: MoveInput,
        level: &Level,
        sprint_window: u32,
        vehicle_can_sprint: bool,
    ) {
        let heights = self.update_fluid_interaction(level);
        self.flags.set(PlayerFlag::InLava, heights.in_lava());
        self.update_water_state(level, heights.in_water());
        // `updateSwimming`: a passenger never swims.
        self.flags.set(PlayerFlag::Swimming, false);
        self.update_sprint(input, vehicle_can_sprint, sprint_window);
        self.speed = self.movement_speed();
        self.flags
            .set(PlayerFlag::WasGliding, self.flags.on(PlayerFlag::Gliding));
    }

    /// `aiStep`'s keys for up and down: sink, jump or swim up, and the
    /// swim stroke.
    fn vertical_input(&mut self, env: &Travel) {
        if env.input.sneak && self.flags.on(PlayerFlag::InWater) {
            self.velocity.y -= FLUID_JUMP;
        }
        if env.input.jump {
            self.jump(env);
        } else {
            self.no_jump_delay = 0;
        }
        self.swim_stroke(env);
    }

    /// `Entity.baseTick`'s water and `updateSwimming`, and `updateSwimAmount` by the last pose.
    fn update_water_state(&mut self, level: &Level, in_water: bool) {
        self.flags.set(PlayerFlag::InWater, in_water);
        self.flags.set(
            PlayerFlag::EyeInWater,
            physics::eye_in_water(level, self.tick_eye()),
        );
        let under_water =
            self.flags.on(PlayerFlag::EyeInWater) && self.flags.on(PlayerFlag::InWater);
        let feet_in_water = physics::fluid_at(
            level,
            self.feet.x.floor().saturating_as::<i32>(),
            self.feet.y.floor().saturating_as::<i32>(),
            self.feet.z.floor().saturating_as::<i32>(),
        ) == Some(FluidKind::Water);
        self.flags.set(
            PlayerFlag::Swimming,
            !self.abilities.flags.on(Ability::Flying)
                && !self.flags.on(PlayerFlag::Spectator)
                && self.flags.on(PlayerFlag::Sprinting)
                && if self.flags.on(PlayerFlag::Swimming) {
                    self.flags.on(PlayerFlag::InWater)
                } else {
                    under_water && feet_in_water
                },
        );
        self.swim_amount_old = self.swim_amount;
        self.swim_amount = crate::entity::living::Swim::step(self.swim_amount, self.lying_flat());
    }

    /// `LocalPlayer.modifyInput`: the key vector, normalised, damped, slowed
    /// by item use and by sneaking or crawling, then stretched to the square's edge.
    pub(super) fn movement_input(&self, input: MoveInput) -> (f32, f32) {
        let (mut x, mut z) = (-input.strafe, input.forward);
        let len = (x * x + z * z).sqrt();
        if len < 1.0e-4 {
            return (0.0, 0.0);
        }
        x /= len;
        z /= len;
        let slow = if self.moving_slowly() {
            self.attributes.sneaking_speed()
        } else {
            1.0
        };
        let using = self.item_use.map_or(1.0, |item_use| item_use.speed);
        x = x * INPUT_DAMPING * using * slow;
        z = z * INPUT_DAMPING * using * slow;

        let len = (x * x + z * z).sqrt();
        let (ax, az) = ((x / len).abs(), (z / len).abs());
        let tan = if az > ax { ax / az } else { az / ax };
        let stretched = (len * (1.0 + tan * tan).sqrt()).min(1.0);
        (z / len * stretched, x / len * stretched)
    }

    /// `Entity.moveRelative`: this tick's input at `speed`, turned by the yaw.
    pub(crate) fn move_relative(&mut self, env: &Travel, speed: f32) {
        self.velocity += env.relative(env.forward, env.strafe, speed);
    }

    /// `LivingEntity.jumpFromGround`.
    pub(super) fn jump_from_ground(&mut self, env: &Travel) {
        let power = f64::from(
            self.attributes.jump_strength()
                * self.block_factor(env.level, false, crate::block_motion::jump_multiplier)
                + 0.1 * self.jump_boost.nearest_as::<f32>(),
        );
        if power <= 1.0e-5 {
            return;
        }
        self.velocity.y = power.max(self.velocity.y);
        if self.flags.on(PlayerFlag::Sprinting) {
            let (sin, cos) = env.sin_cos();
            self.velocity.x -= f64::from(sin) * SPRINT_JUMP_BOOST;
            self.velocity.z += f64::from(cos) * SPRINT_JUMP_BOOST;
        }
    }

    /// `LivingEntity.aiStep`'s jump: in water or lava deeper than
    /// `getFluidJumpThreshold` the key swims up (`jumpInLiquid`), even
    /// standing on the floor; in shallower fluid and on land it jumps.
    fn jump(&mut self, env: &Travel) {
        let heights = env.heights();
        let in_lava = heights.in_lava();
        let height = if in_lava { heights.lava } else { heights.water };
        let in_water = heights.in_water() && height > 0.0;
        let threshold = self.fluid_jump_threshold();
        let shallow = height <= threshold;
        // `jumpInLiquid(WATER)` or `jumpInLiquid(LAVA)`: the same push.
        let swims_in_water = in_water && !(self.flags.on(PlayerFlag::OnGround) && shallow);
        let swims_in_lava =
            in_lava && !(self.flags.on(PlayerFlag::OnGround) && heights.lava <= threshold);
        if swims_in_water || swims_in_lava {
            self.velocity.y += FLUID_JUMP;
        } else if (self.flags.on(PlayerFlag::OnGround) || (in_water && shallow))
            && self.no_jump_delay == 0
        {
            self.jump_from_ground(env);
            self.no_jump_delay = JUMP_DELAY_TICKS;
        }
    }

    /// `Entity.getFluidJumpThreshold`: how deep a fluid may be and still be
    /// jumped out of; a player too small to have its eyes above 0.4 swims.
    pub(super) fn fluid_jump_threshold(&self) -> f64 {
        if self.eye_height() < 0.4 { 0.0 } else { 0.4 }
    }

    /// `Entity.move`.
    pub(crate) fn move_colliding(&mut self, level: &Level, sneaking: bool) {
        if self.flags.on(PlayerFlag::Spectator) {
            self.feet += self.velocity;
            self.flags.set(PlayerFlag::HorizontalCollision, false);
            self.flags.set(PlayerFlag::MinorHorizontalCollision, false);
            self.flags.set(PlayerFlag::OnGround, false);
            return;
        }
        let aabb = self.bounding_box();
        let step_height = self.attributes.step_height();
        let mut delta = self.velocity;
        if self.stuck.length_squared() > 1.0e-7 {
            delta *= self.stuck;
            self.stuck = DVec3::ZERO;
            self.velocity = DVec3::ZERO;
        }
        if sneaking
            && !self.abilities.flags.on(Ability::Flying)
            && delta.y <= 0.0
            && self.is_above_ground(level, aabb)
        {
            delta = physics::back_off_from_edge(level, &self.colliders, aabb, delta, step_height);
        }
        let moved = physics::collide(
            level,
            &self.colliders,
            aabb,
            delta,
            step_height,
            self.flags.on(PlayerFlag::OnGround),
        );
        let moved_sq = moved.length_squared();
        if moved_sq > 1.0e-7 || delta.length_squared() - moved_sq < 1.0e-7 {
            self.movements.push(crate::inside_blocks::Movement {
                from: self.feet,
                to: self.feet + moved,
                asked: Some(delta),
            });
            self.feet += moved;
        }

        let collided_x = (delta.x - moved.x).abs() >= 1.0e-5;
        let collided_z = (delta.z - moved.z).abs() >= 1.0e-5;
        self.flags
            .set(PlayerFlag::HorizontalCollision, collided_x || collided_z);
        self.flags.set(
            PlayerFlag::MinorHorizontalCollision,
            self.flags.on(PlayerFlag::HorizontalCollision)
                && is_minor_deflection(self.intent, moved),
        );
        self.flags.set(
            PlayerFlag::OnGround,
            delta.y < 0.0 && !crate::same(moved.y, delta.y),
        );
        self.update_supporting_block(level, moved);
        let vertical_hit = !crate::same(moved.y, delta.y);
        if vertical_hit || collided_x || collided_z {
            let landed_on = (vertical_hit && self.flags.on(PlayerFlag::OnGround)).then(|| {
                crate::block_motion::block_underfoot(level, self.feet, self.support.block)
            });
            let air_drag = super::attributes::modified_friction(
                VERTICAL_DRAG.nearest_as::<f32>(),
                self.attributes.air_drag_modifier(),
            );
            self.velocity = crate::block_motion::restituted(
                self.velocity,
                moved.y,
                [collided_x, collided_z, vertical_hit],
                landed_on,
                sneaking,
                (self.effective_gravity(), f64::from(air_drag)),
                true,
            );
        }

        // `Player.getBlockSpeedFactor`.
        let speed_factor =
            if self.abilities.flags.on(Ability::Flying) || self.flags.on(PlayerFlag::Gliding) {
                1.0
            } else {
                let factor = self.block_factor(level, true, crate::block_motion::speed_multiplier);
                let efficiency = self.attributes.movement_efficiency();
                f64::from(factor + (1.0 - factor) * efficiency)
            };
        self.velocity.x *= speed_factor;
        self.velocity.z *= speed_factor;
    }

    /// `Entity.checkSupportingBlock`, after a move.
    pub(super) fn update_supporting_block(&mut self, level: &Level, moved: DVec3) {
        self.support = physics::update_support(
            level,
            &self.bounding_box(),
            self.feet,
            self.flags.on(PlayerFlag::OnGround),
            moved,
            self.support,
        );
    }

    /// `Player.isAboveGround`.
    fn is_above_ground(&self, level: &Level, aabb: Aabb) -> bool {
        let step = self.attributes.step_height();
        self.flags.on(PlayerFlag::OnGround)
            || (self.fall_distance < step
                && !physics::can_fall_at_least(
                    level,
                    &self.colliders,
                    aabb,
                    (0.0, 0.0),
                    step - self.fall_distance,
                ))
    }

    /// `Entity.getBlockPosBelowThatAffectsMyMovement`.
    pub(super) fn block_below(&self, level: &Level) -> &'static pumpkin_data::Block {
        crate::block_motion::block_below_supported(level, self.feet, self.support.block)
    }

    pub(super) fn block_at_offset(&self, level: &Level, dy: f64) -> &'static pumpkin_data::Block {
        crate::block_motion::block_at(level, self.feet + DVec3::new(0.0, dy, 0.0))
    }

    /// `Entity.getBlockSpeedFactor` (`speed`) or `getBlockJumpFactor`.
    pub(super) fn block_factor(
        &self,
        level: &Level,
        speed: bool,
        pick: fn(&pumpkin_data::Block) -> f32,
    ) -> f32 {
        crate::block_motion::factor(level, self.feet, self.support.block, speed, pick)
    }
}

/// `Entity.getInputVector`.
pub(super) fn rotate_input(forward: f32, strafe: f32, speed: f32, sin: f32, cos: f32) -> DVec3 {
    let (mut x, mut z) = (f64::from(strafe), f64::from(forward));
    let len_sq = x * x + z * z;
    if len_sq < 1.0e-7 {
        return DVec3::ZERO;
    }
    if len_sq > 1.0 {
        let len = len_sq.sqrt();
        x /= len;
        z /= len;
    }
    let speed = f64::from(speed);
    let (x, z) = (x * speed, z * speed);
    let (sin, cos) = (f64::from(sin), f64::from(cos));
    DVec3::new(x * cos - z * sin, 0.0, z * cos + x * sin)
}

/// `LocalPlayer.isHorizontalCollisionMinor`.
pub(super) fn is_minor_deflection(intent: DVec3, moved: DVec3) -> bool {
    let intent_sq = intent.x * intent.x + intent.z * intent.z;
    let moved_sq = moved.x * moved.x + moved.z * moved.z;
    if intent_sq < 1.0e-5 || moved_sq < 1.0e-5 {
        return false;
    }
    let dot = intent.x * moved.x + intent.z * moved.z;
    (dot / (intent_sq * moved_sq).sqrt()).acos() < 0.139_626_34
}

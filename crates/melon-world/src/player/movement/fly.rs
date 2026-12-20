//! Creative and spectator flight (`Player.travel`'s `abilities.flying`).

use super::super::{
    FLY_TOGGLE_WINDOW_TICKS, FLYING_VERTICAL_DRAG, HORIZONTAL_DRAG, MoveMode, PlayerState,
    attributes,
};
use super::state::{MoveState, Travel, priority};
use crate::game_mode::Ability;
use crate::player::PlayerFlag;

pub(super) struct Fly;

impl MoveState for Fly {
    fn mode(&self, _: &PlayerState) -> MoveMode {
        MoveMode::Fly
    }

    fn priority(&self) -> i32 {
        priority::FLY
    }

    fn update(&mut self, player: &mut PlayerState, env: &Travel) {
        player.update_flight(env);
    }

    fn active(&self, player: &PlayerState, _: &Travel) -> bool {
        player.abilities.flags.on(Ability::Flying)
    }

    fn own_vertical_input(&self) -> bool {
        true
    }

    fn travel(&mut self, player: &mut PlayerState, env: &Travel) {
        // `LivingEntity.aiStep`: a flier isn't `isAffectedByFluids`, so no jump.
        player.no_jump_delay = 0;
        if player.flags.on(PlayerFlag::Gliding) {
            // `Player.travel` over `travelFallFlying`, fluids or not, until the server ends the glide.
            let original_y = player.velocity.y;
            player.travel_fall_flying(env.level, env.input.sneak);
            player.velocity.y = original_y * FLYING_VERTICAL_DRAG;
        } else {
            player.travel_flying(env);
        }
        if player.flags.on(PlayerFlag::OnGround) && !player.flags.on(PlayerFlag::Spectator) {
            player.abilities.flags.set(Ability::Flying, false);
            player.flags.set(PlayerFlag::AbilitiesChanged, true);
        }
    }
}

impl PlayerState {
    /// `LocalPlayer.aiStep`'s flight block: spectators always fly, creative
    /// players toggle it with a double jump.
    fn update_flight(&mut self, env: &Travel) {
        let input = env.input;
        self.flags.set(PlayerFlag::ToggledFlight, false);
        if self.abilities.flags.on(Ability::MayFly) {
            if self.flags.on(PlayerFlag::Spectator) {
                if !self.abilities.flags.on(Ability::Flying) {
                    self.abilities.flags.set(Ability::Flying, true);
                    self.flags.set(PlayerFlag::AbilitiesChanged, true);
                    self.flags.set(PlayerFlag::ToggledFlight, true);
                }
            } else if !env.was_jumping && input.jump {
                if self.jump_trigger_ticks == 0 {
                    self.jump_trigger_ticks = FLY_TOGGLE_WINDOW_TICKS;
                } else {
                    self.abilities.flags.flip(Ability::Flying);
                    self.flags.set(PlayerFlag::AbilitiesChanged, true);
                    self.flags.set(PlayerFlag::ToggledFlight, true);
                    self.jump_trigger_ticks = 0;
                    if self.abilities.flags.on(Ability::Flying)
                        && self.flags.on(PlayerFlag::OnGround)
                    {
                        self.jump_from_ground(env);
                    }
                }
            }
        } else if self.abilities.flags.on(Ability::Flying) {
            self.abilities.flags.set(Ability::Flying, false);
        }
        if self.abilities.flags.on(Ability::Flying) {
            let up = i8::from(input.jump) - i8::from(input.sneak);
            self.velocity.y += f64::from(up) * f64::from(self.abilities.flying_speed) * 3.0;
        }
    }

    /// `Player.travel` while flying: `travelInAir` with the flying speed and
    /// the vertical speed damped instead of pulled down.
    fn travel_flying(&mut self, env: &Travel) {
        let original_y = self.velocity.y;
        let was_on_ground = self.flags.on(PlayerFlag::OnGround);
        let friction = self.surface_friction(env.level);
        let acceleration = self.friction_speed(friction, true);
        self.move_relative(env, acceleration);
        self.move_colliding(env.level, env.input.sneak);
        let air_drag =
            attributes::modified_friction(HORIZONTAL_DRAG, self.attributes.air_drag_modifier());
        let drag = f64::from(if was_on_ground {
            friction * air_drag
        } else {
            air_drag
        });
        self.velocity.x *= drag;
        self.velocity.z *= drag;
        self.velocity.y = original_y * FLYING_VERTICAL_DRAG;
    }
}

//! What the status bars show of the local player beyond health and food.

use super::InWorld;
use melon_gui::hud::StatusFlag;
use melon_gui::hud::bars::air::MAX_AIR;
use melon_gui::hud::bars::hearts::HeartKind;
use melon_net::play::game::DataValue;
use melon_world::entity::cape::{AvatarBack, BackPose, CapeInput};
use melon_world::entity::player::AvatarRenderState;
use melon_world::inventory::ContainerKind;
use melon_world::player::status_effects::{HUNGER_ID, POISON_ID, REGENERATION_ID, WITHER_ID};
use miraculix::cast::Cast;
use pumpkin_data::tracked_data::{avatar, entity, player};

/// `Attributes.MAX_HEALTH`'s default: a new player's health.
const DEFAULT_MAX_HEALTH: f32 = 20.0;

/// `Entity.getTicksRequiredToFreeze`: frozen hearts from here.
const FROZEN_TICKS: i32 = 140;

/// `Player.SLEEP_DURATION` and `WAKE_UP_DURATION`, in ticks.
const FULL_SLEEP: i32 = 100;
const WAKE_TICKS: i32 = 10;

/// What `LocalPlayer` keeps of its own body beyond [`PlayerState`]'s
/// movement. Vanilla makes a new `LocalPlayer` on every respawn, so these
/// start over then (see [`Self::respawned`]).
///
/// [`PlayerState`]: melon_world::player::PlayerState
#[derive(Default)]
pub(super) struct OwnBody {
    /// `LivingEntity.hurtTime`: ticks the body still flashes red.
    pub(super) hurt: i32,
    /// `LivingEntity.deathTime`: ticks since dying, 0 while alive.
    pub(super) death: i32,
    /// `LivingEntity.hurtDir`: where the last blow came from, for the
    /// camera's tilt.
    pub(super) hurt_dir: f32,
    /// `Entity.DATA_TICKS_FROZEN`.
    pub(super) frozen_ticks: i32,
    /// `LocalPlayer.waterVisionTime`: ticks the eyes have been under water.
    pub(super) water_vision_time: i32,
    /// `Player.sleepCounter`: 0 to 100 asleep, on to 110 after waking.
    pub(super) sleep: i32,
    /// `!LocalPlayer.showDeathScreen`: `immediate_respawn` is on, dying respawns at once.
    pub(super) hide_death_screen: bool,
    /// `LivingEntity.lastKineticHitFeedbackTime`, in game time.
    pub(super) kinetic_hit: Option<i64>,
    /// What turns the own wings and cape.
    pub(super) back: AvatarBack,
}

impl OwnBody {
    /// A body for the login packet's `showDeathScreen`.
    pub(super) fn joined(show_death_screen: bool) -> Self {
        Self {
            hide_death_screen: !show_death_screen,
            ..Self::default()
        }
    }

    /// `Player.tick`'s sleep counter.
    fn tick_sleep(&mut self, asleep: bool) {
        if asleep {
            self.sleep = (self.sleep + 1).min(FULL_SLEEP);
        } else if self.sleep > 0 {
            self.sleep = (self.sleep + 1) % (FULL_SLEEP + WAKE_TICKS);
        }
    }

    /// `Hud.extractSleepOverlay`'s strength, 0 to 1.
    pub(super) fn sleep_overlay(&self) -> f32 {
        let waking = (self.sleep - FULL_SLEEP).max(0).nearest_as::<f32>();
        if waking > 0.0 {
            1.0 - waking / WAKE_TICKS.nearest_as::<f32>()
        } else {
            self.sleep.nearest_as::<f32>() / FULL_SLEEP.nearest_as::<f32>()
        }
    }

    /// `ClientPacketListener.handleRespawn`: the new player starts afresh,
    /// keeping the synced data only under `KEEP_ENTITY_DATA` (and, always,
    /// `showDeathScreen`).
    pub(super) fn respawned(&mut self, keep_entity_data: bool) {
        let frozen_ticks = if keep_entity_data {
            self.frozen_ticks
        } else {
            0
        };
        *self = Self {
            frozen_ticks,
            hide_death_screen: self.hide_death_screen,
            ..Self::default()
        };
    }
}

impl InWorld {
    /// `AbstractClientPlayer.tick`'s cloak, before the player moves.
    pub(super) fn start_back_tick(&mut self) {
        self.body.back.cloak.tick(self.player.feet());
    }

    /// `LivingEntity.tick`'s `elytraAnimationState.tick`, after the player moved.
    pub(super) fn end_back_tick(&mut self) {
        let player = &self.player;
        self.body
            .back
            .elytra
            .tick(player.gliding(), player.crouching(), player.velocity());
    }

    /// The own wings' angles and cape's swing, for `state` drawn this frame.
    pub(super) fn own_back_pose(&self, state: &AvatarRenderState) -> BackPose {
        let partial = self.partial_tick();
        let (bob, walk_distance) = self.player.cape_bob_and_walk();
        let mut pose = self.body.back.pose(
            partial,
            CapeInput {
                position: self.player.pos(),
                body_yaw: state.body_yaw,
                fall_flying_time: state.flight.fall_flying.unwrap_or(partial),
                bob,
                walk_distance,
            },
        );
        // `CapeLayer`: no cape while invisible.
        pose.invisible = self.effects.invisible();
        pose
    }

    /// `Player.tick`'s sleep counter, and `Gui.tick`'s chat screen for someone asleep.
    pub(super) fn tick_sleep(&mut self, no_screen: bool, ui: &super::controls::WorldContext) {
        let asleep = self.player.bed().is_some();
        self.body.tick_sleep(asleep);
        if asleep && no_screen && self.overlay.is_none() && self.status.health > 0.0 {
            self.open_in_bed_chat(ui);
        }
    }

    /// `Player.stopSleepInBed(false, false)` of `entity`; the server moves it beside the bed.
    pub(super) fn wake_up(&mut self, entity: i32) {
        if entity == self.joined.session.info.entity_id {
            self.player.set_bed(None, &self.level);
            self.body.sleep = FULL_SLEEP;
        } else {
            self.entities.wake_up(entity, &self.level, &self.border);
        }
    }

    /// The attributes the server sets on the local player.
    pub(super) fn own_attributes(
        &mut self,
        snapshots: &[melon_net::play::game::AttributeSnapshot],
    ) {
        for snapshot in snapshots {
            self.player.set_attribute(
                snapshot.attribute.wrapping_as::<u8>(),
                snapshot.base,
                snapshot.modifiers.clone(),
            );
        }
        self.refresh_attribute_bars();
    }

    /// The bars that read attributes, from what the player holds of them
    /// now: `getMaxHealth` for the hearts, `getArmorValue` for the armour
    /// row. Called whenever the attributes change, by the server or by a
    /// respawn dropping their modifiers.
    pub(super) fn refresh_attribute_bars(&mut self) {
        let attributes = self.player.attributes();
        self.status.max_health = attributes.max_health();
        self.status.armor = attributes.armor();
    }

    /// A new `LocalPlayer` (`handleRespawn`, `handleLogin`): what the bars
    /// show starts as a new player's. Without `KEEP_ENTITY_DATA` its synced
    /// data is the defaults: full health (`LivingEntity` starts at
    /// `getMaxHealth()`, 20 before any attribute is sent), no absorption, a
    /// full breath. Always new: `FoodData` (20, 5), the experience (0) and
    /// no effects; the server sends its own right after.
    pub(super) fn respawn_status(&mut self, keep_entity_data: bool) {
        if !keep_entity_data {
            self.status.health = DEFAULT_MAX_HEALTH;
            self.status.absorption = 0.0;
            self.status.air = MAX_AIR;
        }
        let fresh = melon_gui::hud::PlayerStatus::default();
        self.status.food = fresh.food;
        self.status.saturation = fresh.saturation;
        self.status.experience_progress = fresh.experience_progress;
        self.status.experience_level = fresh.experience_level;
        self.status.experience_display = fresh.experience_display;
        self.status_effects.clear();
        self.mining_effects = melon_world::player::mining::MiningEffects::default();
        self.effects.set_nausea_ticks(0);
        self.refresh_attribute_bars();
        self.tick_vitals();
    }

    /// `LocalPlayer.setExperienceValues`.
    pub(super) fn set_experience(&mut self, progress: f32, level: i32) {
        if progress.to_bits() != self.status.experience_progress.to_bits() {
            self.status.experience_display.changed();
        }
        self.status.experience_progress = progress;
        self.status.experience_level = level;
    }

    /// `AnvilScreen` and `EnchantmentScreen.containerTick` keep the experience bar up.
    pub(super) fn tick_experience_display(&mut self) {
        self.status.experience_display.tick();
        let spends_levels = self.menus.open_container.as_ref().is_some_and(|menu| {
            matches!(menu.kind, ContainerKind::Anvil | ContainerKind::Enchantment)
        });
        if spends_levels {
            self.status.experience_display.hold();
        }
    }

    /// The bars' numbers out of the local player's synced data.
    pub(super) fn own_vitals_data(&mut self, values: &[(u8, DataValue)]) {
        for (index, value) in values {
            if *index == player::DATA_PLAYER_ABSORPTION_ID.id.0 {
                self.status.absorption = value.float().unwrap_or(0.0);
            } else if *index == avatar::DATA_AIR_SUPPLY_ID.id.0 {
                self.status.air = value.int().unwrap_or(MAX_AIR);
            } else if *index == entity::DATA_TICKS_FROZEN.id.0 {
                self.body.frozen_ticks = value.int().unwrap_or(0);
            }
        }
    }

    /// Once a tick.
    pub(super) fn tick_vitals(&mut self) {
        let effects = &self.status_effects;
        self.status
            .flags
            .set(StatusFlag::Hunger, effects.get(HUNGER_ID).is_some());
        self.status.flags.set(
            StatusFlag::Regeneration,
            effects.get(REGENERATION_ID).is_some(),
        );
        self.status.heart_kind = HeartKind::of(
            effects.get(WITHER_ID).is_some(),
            effects.get(POISON_ID).is_some(),
            self.body.frozen_ticks >= FROZEN_TICKS,
        );
        self.status
            .flags
            .set(StatusFlag::UnderWater, self.player.eye_in_water());
        self.status.mount = self.entities.own_mount_health();
    }
}

#[cfg(test)]
mod sleep_tests {
    use super::OwnBody;

    #[test]
    fn the_view_darkens_asleep_and_clears_after_waking() {
        let mut body = OwnBody::default();
        for _ in 0..150 {
            body.tick_sleep(true);
        }
        assert_eq!(body.sleep_overlay(), 1.0);
        for _ in 0..5 {
            body.tick_sleep(false);
        }
        assert_eq!(body.sleep_overlay(), 0.5);
        for _ in 0..10 {
            body.tick_sleep(false);
        }
        assert_eq!(body.sleep_overlay(), 0.0);
    }
}

#[cfg(test)]
mod death_screen_tests {
    use super::OwnBody;

    /// `handleRespawn` copies `showDeathScreen` to the new player.
    #[test]
    fn immediate_respawn_outlives_a_respawn() {
        let mut body = OwnBody::joined(false);
        body.respawned(false);
        assert!(body.hide_death_screen);
        assert!(!OwnBody::joined(true).hide_death_screen);
    }
}

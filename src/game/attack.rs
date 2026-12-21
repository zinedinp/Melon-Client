//! Vanilla's attack: `Minecraft.startAttack`, `MultiPlayerGameMode.attack`
//! and `piercingAttack`, what `Player.attack` does on the client, and the
//! crosshair pick it aims with.

use glam::DVec3;
use pumpkin_data::data_component_impl::PiercingWeaponImpl;
use pumpkin_data::item_stack::ItemStack;

use super::InWorld;
use super::interaction::{DESTROY_DELAY, MISS_TIME};
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_net::play::game::PlayerAction;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::tracker::ClientEntity;
use melon_world::game_mode::GameMode;
use melon_world::particle::server::entity_event;
use melon_world::pick::{self, Hit, Pickable};
use melon_world::player::attack::{AttackRange, piercing_sound, strength_delay};
use melon_world::player::hands::Hand;

impl InWorld {
    /// `Player.getCurrentItemAttackStrengthDelay`, from the synced `ATTACK_SPEED`.
    pub(super) fn attack_delay(&self) -> f32 {
        strength_delay(self.player.attributes().attack_speed())
    }

    /// `Player.blockInteractionRange`.
    pub(super) fn block_interaction_range(&self) -> f64 {
        self.player.attributes().block_interaction_range()
    }

    /// `LivingEntity.getActiveItem`: the item in use, else the main hand's.
    fn active_item(&self) -> &ItemStack {
        match &self.hands.using {
            Some(using) => self.hand_stack(using.hand),
            None => self.inventory.selected_stack(),
        }
    }

    /// `AttackRange` of `stack` for the local player (`isCreative`).
    fn attack_range(&self, stack: &ItemStack) -> Option<AttackRange> {
        AttackRange::of(stack, self.game_mode.current == GameMode::Creative)
    }

    /// `Entity.getRootVehicle` of `id`.
    fn root_vehicle(&self, id: i32) -> i32 {
        let mut root = id;
        // A server can't make riding go round in vanilla; the bound keeps a
        // broken one from hanging the pick.
        for _ in 0..self.entities.len() {
            match self.entities.get(root).and_then(|entity| entity.vehicle) {
                Some(vehicle) => root = vehicle,
                None => break,
            }
        }
        root
    }

    /// `EntitySelector.CAN_BE_PICKED` over the tracked entities but `picker`, the camera
    /// entity (`None` the player).
    fn pickables(&self, picker: Option<i32>) -> impl Iterator<Item = Pickable> + '_ {
        let own_root = match picker {
            Some(id) => self.root_vehicle(id),
            None => self
                .entities
                .own_vehicle()
                .map_or(self.entities.own_id(), |vehicle| self.root_vehicle(vehicle)),
        };
        self.entities.iter().filter_map(move |entity| {
            if picker == Some(entity.id) {
                return None;
            }
            let spectating = entity.kind == EntityKind::Player
                && self
                    .players
                    .get(&entity.uuid)
                    .is_some_and(|p| p.game_mode.is_spectator());
            if spectating {
                return None;
            }
            Some(Pickable {
                id: entity.id,
                bounds: entity.pick_box()?,
                radius: entity.pick_radius(),
                from_inside: entity.picked_from_inside(),
                same_root: self.root_vehicle(entity.id) == own_root,
            })
        })
    }

    /// `LocalPlayer.raycastHitResult` from the camera entity at `partial`: with an
    /// `ATTACK_RANGE` item in hand its closest hit first, then the crosshair ray from its
    /// eye; `own_eye` is the player's at `partial`.
    pub(super) fn pick_hit(&self, own_eye: DVec3, partial: f32) -> Option<Hit> {
        let attributes = self.player.attributes();
        let block_range = attributes.block_interaction_range();
        let (eye, dir, velocity, bounds, picker) = match self.camera_entity() {
            Some(camera) => (
                camera.eye_exact(partial),
                camera.view_vector(partial).as_dvec3(),
                camera.velocity(),
                camera.bounding_box(),
                Some(camera.id),
            ),
            None => (
                own_eye,
                self.player.forward_vector().as_dvec3(),
                self.player.velocity(),
                self.player.collision_box(),
                None,
            ),
        };
        if let Some(range) = self.attack_range(self.active_item()) {
            let hit = pick::attack_range_hit(
                &self.level,
                eye,
                dir,
                range,
                velocity,
                self.pickables(picker),
            )
            .filter(|hit| match hit {
                Hit::Block(block) => {
                    block.location.distance_squared(eye) < block_range * block_range
                }
                Hit::Entity(_) => true,
            });
            if hit.is_some() {
                return hit;
            }
        }
        let ranges = (block_range, attributes.entity_interaction_range());
        pick::pick(
            &self.level,
            eye,
            dir,
            ranges,
            bounds,
            self.pickables(picker),
        )
    }

    /// `Hud.extractCrosshair`'s `renderMaxAttackIndicator`.
    pub(super) fn attack_target_ready(&self) -> bool {
        let delay = self.attack_delay();
        if self.hands.strength.scale(delay, 0.0) < 1.0 {
            return false;
        }
        let Some(hit) = self.hit_entity() else {
            return false;
        };
        let alive = self
            .entities
            .get(hit.id)
            .is_some_and(|entity| entity.is_living() && entity.appearance.health > 0.0);
        let in_range = self
            .attack_range(self.active_item())
            .is_none_or(|range| range.reaches_point(self.player.tick_eye(), hit.location));
        alive && delay > 5.0 && in_range
    }

    /// `Minecraft.startAttack`: true when `continueAttack` should skip this
    /// tick (a stab, a block broken outright, a spectator's pick).
    pub(super) fn start_attack(&mut self) -> bool {
        if self.interaction.miss_time > 0 || self.hands.busy {
            return false;
        }
        if self.game_mode.current.is_spectator() {
            let target = self.hit_entity().map(|hit| hit.id);
            self.joined.session.send_spectate(target);
            return true;
        }
        let held = self.inventory.selected_stack();
        if self
            .hands
            .strength
            .cannot_attack_with(held, 0, self.attack_delay())
        {
            return false;
        }
        if held.get_data_component::<PiercingWeaponImpl>().is_some() {
            self.piercing_attack();
            return true;
        }
        let mut end = false;
        match self.hit_result {
            Some(Hit::Entity(hit)) => {
                let eye = self.player.tick_eye();
                let in_range = self
                    .attack_range(held)
                    .is_none_or(|range| range.reaches_point(eye, hit.location));
                if in_range {
                    self.attack(hit.id);
                }
            }
            Some(Hit::Block(hit)) if !self.is_air(hit.pos) => {
                self.start_destroy(hit.pos, hit.face);
                end = self.is_air(hit.pos);
            }
            _ => {
                if self.game_mode.current != GameMode::Creative {
                    self.interaction.miss_time = MISS_TIME;
                }
                self.hands.strength.reset();
            }
        }
        self.swing(Hand::Main);
        self.joined.session.send_punch();
        end
    }

    /// `MultiPlayerGameMode.piercingAttack`: the stab, its charge spent
    /// (`onAttack`: the hand stays up), the swing and the weapon's sound.
    fn piercing_attack(&mut self) {
        self.ensure_has_sent_carried_item();
        self.joined.session.send_player_action(PlayerAction::Stab);
        self.hands.strength.on_attack();
        self.swing(Hand::Main);
        // `playSound(causer, ..)`: heard by the stabber alone.
        if let Some(sound) = piercing_sound(self.inventory.selected_stack()) {
            let feet = self.player.feet().to_array();
            self.queue_use_sound(SoundInstance::of(sound).on(SoundSource::Players).at(feet));
        }
    }

    /// `MultiPlayerGameMode.attack`: the packet, `Player.attack` as the
    /// client runs it, then both tickers reset.
    fn attack(&mut self, entity: i32) {
        self.ensure_has_sent_carried_item();
        self.joined.session.send_attack(entity);
        self.attack_on_client(entity);
        self.hands.strength.reset();
        if self.game_mode.current.has_infinite_materials() {
            self.interaction.destroy_delay = DESTROY_DELAY;
        }
    }

    /// `Player.attack` in a client level: only a target whose `hurtClient`
    /// is true counts as hurt. A sprinting full-strength hit on it knocks
    /// back (`ATTACK_KNOCKBACK` isn't synced, so only the sprint's 0.5), and
    /// `causeExtraKnockback` slows the attacker and ends the sprint; a
    /// critical hit's sparks show at once. The enchanted sparks need
    /// `getEnchantedDamage`, which only the server adds.
    fn attack_on_client(&mut self, entity: i32) {
        let Some(target) = self.entities.get(entity) else {
            return;
        };
        let living = target.is_living();
        if !hurt_on_client(target) {
            return;
        }
        let full = self.hands.strength.scale(self.attack_delay(), 0.5) > 0.9;
        let critical = full && living && self.player.can_critical_attack();
        if full && self.player.sprinting() {
            self.player.knockback_attack_slowdown();
        }
        if critical {
            entity_event::animate(
                &mut self.particles.engine,
                entity,
                entity_event::animate::CRITICAL_HIT,
            );
        }
    }
}

/// Whether `Player.attack` reaches `hurtOrSimulate` on the client and it
/// says hurt: another player (`RemotePlayer`), a boat or minecart
/// (`VehicleEntity`), an end crystal or a shulker bullet. Paintings, item
/// frames, leash knots and interactions skip the attack first
/// (`skipAttackInteraction`), redirectable projectiles are deflected.
fn hurt_on_client(target: &ClientEntity) -> bool {
    matches!(
        target.kind,
        EntityKind::Player
            | EntityKind::Boat
            | EntityKind::Minecart
            | EntityKind::EndCrystal
            | EntityKind::ShulkerBullet
    )
}

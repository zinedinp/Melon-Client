//! The entity events of a kinetic weapon's hit (`LivingEntity.onKineticHit`) and a fishing
//! rod's reel-in (`FishingHook.pullEntity`), and the bobbers' own tick.

use super::InWorld;
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_world::entity::movement::fishing_hook::EVENT_REEL_IN;
use melon_world::entity::tracker::OwnBody;
use melon_world::entity::wire::EntityPacket;
use melon_world::player::hands::kinetic_sound;
use miraculix::cast::Cast;

/// `EntityEvent.KINETIC_HIT`.
const EVENT_KINETIC_HIT: u8 = 2;
/// `KineticWeapon.HIT_FEEDBACK_TICKS`.
const HIT_FEEDBACK_TICKS: i64 = 10;

impl InWorld {
    /// What the local player looks like to a bobber.
    fn own_body(&self) -> OwnBody {
        OwnBody {
            id: self.joined.session.info.entity_id,
            feet: self.player.feet(),
            height: self.player.box_height(),
            bounds: self.player.collision_box(),
            hittable: self.status.health > 0.0 && !self.game_mode.current.is_spectator(),
        }
    }

    /// `ClientboundEntityEventPacket`'s kinetic hit and reel-in, before the tracker sees it.
    pub(super) fn on_kinetic_events(&mut self, packet: &EntityPacket) {
        let EntityPacket::Event { id, event } = *packet else {
            return;
        };
        let own = self.own_body();
        if event == EVENT_REEL_IN {
            if let Some(pull) = self.entities.reel_in(id, own) {
                self.player.push(pull);
            }
        } else if event == EVENT_KINETIC_HIT {
            if id == own.id {
                self.own_kinetic_hit();
            } else if let Some(hit) = self.entities.kinetic_hit(id, self.clocks.game_time())
                && let Some(source) = SoundSource::from_name(hit.source.to_name())
            {
                // `playLocalSound(entity, ..)`: seeded from the level's random.
                let seed = self.randoms.level.next_long();
                self.audio.push(
                    SoundInstance::of(hit.sound)
                        .on(source)
                        .at(hit.at.to_array())
                        .seeded(seed),
                );
            }
        }
    }

    /// `LivingEntity.onKineticHit` of the local player.
    fn own_kinetic_hit(&mut self) {
        let now = self.clocks.game_time();
        if self
            .body
            .kinetic_hit
            .is_some_and(|at| now - at <= HIT_FEEDBACK_TICKS)
        {
            return;
        }
        self.body.kinetic_hit = Some(now);
        let Some(using) = self.hands.using else {
            return;
        };
        if let Some(sound) = kinetic_sound(self.hand_stack(using.hand), true) {
            self.play_as_player(SoundInstance::of(sound));
        }
    }

    /// The local player's `ticksSinceKineticHitFeedback`.
    pub(super) fn own_kinetic_feedback(&self, partial: f32) -> f32 {
        self.body.kinetic_hit.map_or(0.0, |at| {
            (self.clocks.game_time() - at).nearest_as::<f32>() + partial
        })
    }

    /// The bobbers' client tick (`FishingHook.tick`) and the kinetic feedback's clock.
    pub(super) fn tick_gear(&mut self) {
        let own = self.own_body();
        let game_time = self.clocks.game_time();
        let players = &self.players;
        let spectator = |uuid: uuid::Uuid| {
            players
                .get(&uuid)
                .is_some_and(|p| p.game_mode.is_spectator())
        };
        self.entities
            .tick_gear(&self.level, &self.border, own, game_time, &spectator);
    }
}

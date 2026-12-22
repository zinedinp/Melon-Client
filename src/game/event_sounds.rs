//! The sounds of entity events (`handleEntityEvent`) and of the game events
//! about the local player (`ClientPacketListener.handleGameEvent`).

use super::InWorld;
use super::particles::equipped_stack;
use glam::DVec3;
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_core::util::random::JavaRandom;
use melon_net::play::game::Feedback;
use melon_world::entity::appearance::AppearanceFlag;
use melon_world::entity::kind::EntityKind;
use melon_world::particle::server::entity_event::broken_slot;
use melon_world::player::hands::{break_sound, consume_sound, food_sounds};

/// `EntityEvent.USE_ITEM_COMPLETE`.
const USE_ITEM_COMPLETE: u8 = 9;
/// `EntityEvent.TALISMAN_ACTIVATE`.
const TOTEM: u8 = 35;
/// `LivingEntity.handleEntityEvent`'s `breakItem` events: the hands, the
/// armour, the body and the saddle.
const ITEM_BREAKS: [u8; 8] = [47, 48, 49, 50, 51, 52, 65, 68];

/// What an entity event needs of its entity.
struct Heard {
    kind: EntityKind,
    at: DVec3,
    eye_y: f64,
    silent: bool,
    living: bool,
    source: SoundSource,
}

impl InWorld {
    /// `ClientboundEntityEventPacket`'s sounds, before the tracker sees it;
    /// each one `playLocalSound` with no distance delay.
    pub(super) fn on_entity_event_sounds(&mut self, id: i32, event: u8) {
        if id == self.joined.session.info.entity_id {
            self.own_entity_event_sounds(event);
            return;
        }
        let Some(entity) = self.entities.get(id) else {
            return;
        };
        let at = entity.tick_pos();
        let heard = Heard {
            kind: entity.kind,
            at,
            eye_y: at.y + f64::from(entity.eye_height()),
            silent: entity.appearance.flags.on(AppearanceFlag::Silent),
            living: entity.is_living(),
            source: SoundSource::from_name(entity.sound_source().to_name())
                .unwrap_or(SoundSource::Neutral),
        };
        if ITEM_BREAKS.contains(&event) && heard.living {
            self.item_break_sound(id, event, &heard);
            return;
        }
        let Some((sound, at)) = self.entity_event_sound(id, event, &heard) else {
            return;
        };
        self.play_entity_sound(sound.on(heard.source), at);
    }

    /// The sound of `event` on entity `id` other than the local player,
    /// rolled from its `Entity.random`, and where it is heard.
    fn entity_event_sound(
        &mut self,
        id: i32,
        event: u8,
        heard: &Heard,
    ) -> Option<(SoundInstance<'static>, DVec3)> {
        let mut roll = || {
            self.entities
                .random_of(id)
                .map_or(0.0, JavaRandom::next_float)
        };
        Some(match (event, heard.kind) {
            // `ClientPacketListener.handleEntityEvent`: any entity's totem.
            (TOTEM, _) if !heard.silent => (SoundInstance::of("item.totem.use"), heard.at),
            // `ArmorStand.handleEntityEvent`: no silence asked.
            (32, EntityKind::ArmorStand) => (
                SoundInstance::of("entity.armor_stand.hit").volume(0.3),
                heard.at,
            ),
            // `EvokerFangs.handleEntityEvent`.
            (4, EntityKind::EvokerFangs) if !heard.silent => {
                let pitch = roll() * 0.2 + 0.85;
                let sound = SoundInstance::of("entity.evoker_fangs.attack").pitch(pitch);
                (sound, heard.at)
            }
            // `ZombieVillager.handleEntityEvent`: at its eyes.
            (16, EntityKind::ZombieVillager) if !heard.silent => {
                let volume = 1.0 + roll();
                let pitch = roll() * 0.7 + 0.3;
                let sound = SoundInstance::of("entity.zombie_villager.cure")
                    .volume(volume)
                    .pitch(pitch);
                (sound, DVec3::new(heard.at.x, heard.eye_y, heard.at.z))
            }
            // `Armadillo.handleEntityEvent`: no silence asked.
            (64, EntityKind::Armadillo) => (SoundInstance::of("entity.armadillo.peek"), heard.at),
            _ => return None,
        })
    }

    /// `LivingEntity.breakItem`: the broken stack's `BREAK_SOUND` at 0.8,
    /// pitched from the entity's random, unless it is silent.
    fn item_break_sound(&mut self, id: i32, event: u8, heard: &Heard) {
        let own = self.joined.session.info.entity_id;
        let slot = broken_slot(event);
        let Some(sound) =
            equipped_stack(&self.entities, &self.inventory, own, id, slot).and_then(break_sound)
        else {
            return;
        };
        if heard.silent {
            return;
        }
        let random = if id == own {
            Some(&mut self.randoms.player)
        } else {
            self.entities.random_of(id)
        };
        let pitch = 0.8 + random.map_or(0.0, JavaRandom::next_float) * 0.4;
        let sound = SoundInstance::of(sound)
            .on(heard.source)
            .volume(0.8)
            .pitch(pitch);
        self.play_entity_sound(sound, heard.at);
    }

    /// The local player's own entity events: its totem, a broken item and
    /// the end of eating (`completeUsingItem`). It is never silent here.
    fn own_entity_event_sounds(&mut self, event: u8) {
        let heard = Heard {
            kind: EntityKind::Player,
            at: self.player.feet(),
            eye_y: self.player.tick_eye().y,
            silent: false,
            living: true,
            source: SoundSource::Players,
        };
        let own = self.joined.session.info.entity_id;
        if ITEM_BREAKS.contains(&event) {
            self.item_break_sound(own, event, &heard);
        } else if event == TOTEM {
            let sound = SoundInstance::of("item.totem.use").on(heard.source);
            self.play_entity_sound(sound, heard.at);
        } else if event == USE_ITEM_COMPLETE {
            self.complete_using_item();
        }
    }

    /// `playLocalSound` at `at`, seeded from the level's random.
    fn play_entity_sound(&mut self, sound: SoundInstance<'static>, at: DVec3) {
        let seed = self.randoms.level.next_long();
        self.play_local(sound.at(at.to_array()).seeded(seed), false);
    }

    /// `Player.handleEntityEvent(9)`'s `completeUsingItem` on the client:
    /// `finishUsingItem` of the item in use, then `stopUsingItem`. Its
    /// sounds are `LocalPlayer.playSound`s from the player's random.
    fn complete_using_item(&mut self) {
        let Some(using) = self.hands.using.take() else {
            return;
        };
        let stack = self.hand_stack(using.hand).clone();
        if stack.is_empty() {
            return;
        }
        // `SpyglassItem.finishUsingItem`.
        if stack.item.registry_key == "spyglass" {
            self.play_as_player(SoundInstance::of("item.spyglass.stop_using"));
        }
        // `Consumable.onConsume`: `emitParticlesAndSounds(.., 16)`, then the
        // listeners' (`FoodProperties.onConsume`).
        if super::particles::has_consume_particles(&stack) {
            self.eating_particles(stack.item.id, 16);
        }
        let random = &mut self.randoms.player;
        let mut sounds: Vec<_> = consume_sound(&stack, random).into_iter().collect();
        sounds.extend(food_sounds(&stack, random));
        for (event, volume, pitch) in sounds {
            self.play_as_player(SoundInstance::of(event).volume(volume).pitch(pitch));
        }
    }

    /// `handleGameEvent`'s `PLAY_ARROW_HIT_SOUND`, `PUFFER_FISH_STING` and
    /// `GUARDIAN_ELDER_EFFECT`: `ClientLevel.playSound(player, ..)` at the
    /// player, seeded from `threadSafeRandom`. The elder guardian's ghost
    /// (`ParticleTypes.ELDER_GUARDIAN`) isn't drawn.
    pub(super) fn on_feedback(&mut self, feedback: Feedback) {
        let feet = self.player.feet();
        let (event, source, volume, pitch, at) = match feedback {
            Feedback::ArrowHit => {
                let eye_y = self.player.tick_eye().y;
                let at = DVec3::new(feet.x, eye_y, feet.z);
                (
                    "entity.arrow.hit_player",
                    SoundSource::Players,
                    0.18,
                    0.45,
                    at,
                )
            }
            Feedback::PufferFishSting => (
                "entity.puffer_fish.sting",
                SoundSource::Neutral,
                1.0,
                1.0,
                feet,
            ),
            Feedback::ElderGuardian { curse: false } => return,
            Feedback::ElderGuardian { curse: true } => (
                "entity.elder_guardian.curse",
                SoundSource::Hostile,
                1.0,
                1.0,
                feet,
            ),
        };
        let seed = self.randoms.thread_safe.next_long();
        self.audio.push(
            SoundInstance::of(event)
                .on(source)
                .volume(volume)
                .pitch(pitch)
                .at(at.to_array())
                .seeded(seed),
        );
    }
}

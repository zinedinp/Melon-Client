//! The sounds of entity events (`handleEntityEvent`) and of the game events
//! about the local player (`ClientPacketListener.handleGameEvent`).

use super::InWorld;
use super::particles::equipped_stack;
use super::tickable_sounds::{Held, entity_source, float_position};
use glam::DVec3;
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_audio::tickable::{Attenuation, TickableSound, TickableSoundInstance};
use melon_core::util::random::JavaRandom;
use melon_net::play::game::Feedback;
use melon_world::entity::appearance::AppearanceFlag;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::tracker::ClientEntity;
use melon_world::particle::server::entity_event::broken_slot;
use melon_world::player::hands::{break_sound, consume_sound, food_sounds};
use miraculix::cast::Cast;

/// `EntityEvent.USE_ITEM_COMPLETE`.
const USE_ITEM_COMPLETE: u8 = 9;
/// `EntityEvent.TALISMAN_ACTIVATE`.
const TOTEM: u8 = 35;
/// `EntityEvent.GUARDIAN_ATTACK_SOUND`.
const GUARDIAN_ATTACK: u8 = 21;
/// `EntityEvent.SNIFFER_DIGGING_SOUND`.
const SNIFFER_DIGGING: u8 = 63;
/// `Guardian.getAttackDuration`.
const GUARDIAN_ATTACK_TICKS: i32 = 80;
/// `Sniffer.State.SEARCHING` and `DIGGING`.
const SNIFFER_SEARCHING: i32 = 4;
const SNIFFER_DIGGING_STATE: i32 = 5;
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
        // `ClientPacketListener.handleEntityEvent`'s tickable sounds.
        let looped: Option<super::tickable_sounds::Queued> = match (event, entity.kind) {
            (GUARDIAN_ATTACK, EntityKind::Guardian | EntityKind::ElderGuardian) => {
                Some(Box::new(GuardianAttackSound::new(entity)))
            }
            (SNIFFER_DIGGING, EntityKind::Sniffer) => Some(Box::new(SnifferSound::new(entity))),
            _ => None,
        };
        if let Some(sound) = looped {
            self.play_tickable(sound);
            return;
        }
        let at = entity.tick_pos();
        let heard = Heard {
            kind: entity.kind,
            at,
            eye_y: at.y + f64::from(entity.eye_height()),
            silent: entity.appearance.flags.on(AppearanceFlag::Silent),
            living: entity.is_living(),
            source: entity_source(entity),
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

/// `GuardianAttackSoundInstance`: a guardian's beam charging, louder and
/// higher as it does, heard everywhere. `Guardian.getTarget` is always
/// `null` on the client, so only the guardian's removal stops it.
struct GuardianAttackSound {
    sound: TickableSound,
    guardian: Held,
    /// `Guardian.clientSideAttackTime`, kept here as the guardian ticks,
    /// and the `DATA_ID_ATTACK_TARGET` it last saw, whose change resets it.
    attack_time: i32,
    target: i32,
}

impl GuardianAttackSound {
    fn new(guardian: &ClientEntity) -> Self {
        let mut sound = TickableSound::new("entity.guardian.attack", SoundSource::Hostile);
        sound.attenuation = Attenuation::None;
        sound.looping = true;
        sound.delay = 0;
        Self {
            sound,
            guardian: Held::of(guardian),
            attack_time: 0,
            target: guardian.appearance.guardian_target,
        }
    }
}

/// `GuardianAttackSoundInstance.tick`'s volume and pitch at
/// `getAttackAnimationScale(0)`.
fn guardian_volume_and_pitch(attack_time: i32) -> (f32, f32) {
    let scale = attack_time.nearest_as::<f32>() / GUARDIAN_ATTACK_TICKS.nearest_as::<f32>();
    (0.0 + 1.0 * scale * scale, 0.7 + 0.5 * scale)
}

impl TickableSoundInstance for GuardianAttackSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        let Some(guardian) = self.guardian.get(world) else {
            self.sound.stop();
            return;
        };
        // `onSyncedDataUpdated` and `aiStep`'s count while it aims.
        let target = guardian.appearance.guardian_target;
        if target != self.target {
            (self.target, self.attack_time) = (target, 0);
        }
        if target != 0
            && self.attack_time < GUARDIAN_ATTACK_TICKS
            && world.level_settings.runs_normally()
        {
            self.attack_time += 1;
        }
        self.sound.position = float_position(guardian.tick_pos());
        (self.sound.volume, self.sound.pitch) = guardian_volume_and_pitch(self.attack_time);
    }

    fn can_play_sound(&self, world: &InWorld) -> bool {
        self.guardian.audible(world)
    }
}

/// `SnifferSoundInstance`: a sniffer's digging, played once at the origin
/// until its first tick places it, cut short when it stops.
struct SnifferSound {
    sound: TickableSound,
    sniffer: Held,
}

impl SnifferSound {
    fn new(sniffer: &ClientEntity) -> Self {
        let mut sound = TickableSound::new("entity.sniffer.digging", SoundSource::Neutral);
        sound.attenuation = Attenuation::Linear;
        sound.looping = false;
        sound.delay = 0;
        Self {
            sound,
            sniffer: Held::of(sniffer),
        }
    }
}

impl TickableSoundInstance for SnifferSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        // `canPlayDiggingSound`; `getTarget` is always `null` on the client.
        let Some(sniffer) = self.sniffer.get(world).filter(|sniffer| {
            matches!(
                sniffer.appearance.sniffer_state,
                SNIFFER_SEARCHING | SNIFFER_DIGGING_STATE
            )
        }) else {
            self.sound.stop();
            return;
        };
        self.sound.position = float_position(sniffer.tick_pos());
        self.sound.volume = 1.0;
        self.sound.pitch = 1.0;
    }

    fn can_play_sound(&self, world: &InWorld) -> bool {
        self.sniffer.audible(world)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guardians_beam_swells_as_it_charges() {
        assert_eq!(guardian_volume_and_pitch(0), (0.0, 0.7));
        assert_eq!(guardian_volume_and_pitch(40), (0.25, 0.95));
        assert_eq!(guardian_volume_and_pitch(80), (1.0, 1.2));
    }
}

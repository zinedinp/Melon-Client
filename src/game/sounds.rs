//! The sounds of the world.

use super::InWorld;
use crate::game::keys::KeyFlag;
use glam::DVec3;
use melon_audio::SoundInstance;
use melon_audio::block_sounds::{BlockSound, SoundType};
use melon_audio::level_sounds::LevelSound;
use melon_audio::source::SoundSource;
use melon_core::util::random::JavaRandom;
use melon_net::play::game::sound::{BREAK_BLOCK, Explosion, LevelEvent, ServerSound, SoundAt};
use melon_world::game_mode::Ability;
use melon_world::particle::client::{LocalSound, SoundChannel, prop};
use melon_world::{block_motion, physics};
use miraculix::cast::Cast;
use pumpkin_data::tag::{self, Taggable};
use pumpkin_data::{Block, BlockStateId};
use std::time::{Duration, Instant};

/// `Entity.moveDist` grows by this much per block walked.
const STEP_FACTOR: f64 = 0.6;
/// `Entity.getOnPos()`: the supporting block itself.
const ON_POS: f64 = 1.0e-5_f32 as f64;
/// `Entity.getOnPosLegacy()`: the block a step or landing is heard from.
const ON_POS_LEGACY: f64 = 0.2_f32 as f64;
const SMALL_FALL: &str = "entity.player.small_fall";
const BIG_FALL: &str = "entity.player.big_fall";
/// How far from the camera a global level event is heard.
const GLOBAL_DISTANCE: f64 = 2.0;
/// A server sound this close to one the client just played itself is the same sound.
const ECHO_RANGE: f64 = 1.5;
const ECHO_WINDOW: Duration = Duration::from_millis(750);
/// `LevelEvent.PARTICLES_AND_SOUND_BREAKING_BLOCK`: a block being mined, heard.
const BREAKING_BLOCK_SOUND: i32 = 2020;

/// Where the sounds are heard from: vanilla's `ListenerTransform`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ears {
    pub position: [f64; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
}

/// What the sounds keep between frames.
#[derive(Default)]
pub(super) struct SoundState {
    /// Sounds the player made, for the app to play.
    sounds: Vec<SoundInstance<'static>>,
    footsteps: Footsteps,
    /// The last rendered camera as the sounds hear it.
    pub(super) ears: Option<Ears>,
    /// What the client played itself lately, to not play it again when
    /// the server echoes it.
    echoes: Echoes,
    /// The sound channels in use, static and streaming, for F3.
    pub(super) channels: [u32; 2],
    /// The decoded sound files and their bytes, for F3.
    pub(super) cache: (usize, usize),
    /// The level changed: everything playing stops before what the new
    /// level queues plays ([`InWorld::take_stop_all`]).
    stop_all: bool,
    /// Sounds on their way from far off, with the ticks they have left
    /// ([`InWorld::play_local`]).
    delayed: Vec<(u32, SoundInstance<'static>)>,
    /// Sounds whose variant is drawn from the level's random itself rather
    /// than a seed (`forAmbientMood`), for [`InWorld::play_sounds`].
    pub(super) drawn_from_level: Vec<SoundInstance<'static>>,
    /// The sounds that follow the game while they play.
    pub(super) ticking: super::tickable_sounds::Ticking,
    /// Counts the `LocalPlayer`s: a sound bound to an older one finds it removed.
    pub(super) life: u32,
    /// `LevelEventHandler.playingJukeboxSongs`: each jukebox's song, by the
    /// serial its sound carries; a song gone from here stops.
    pub(super) jukeboxes: rustc_hash::FxHashMap<[i32; 3], u32>,
    /// The serial of the last song started.
    pub(super) jukebox_serial: u32,
    /// What entities keep between ticks for the sounds they play themselves.
    pub(super) entity_clocks: super::entity_sounds::EntityClocks,
}

impl SoundState {
    /// `Minecraft.updateLevelInEngines`' `soundManager.stop()`: what the old
    /// level still queued is dropped, and the app stops what plays.
    pub(super) fn stop_all(&mut self) {
        self.sounds.clear();
        self.delayed.clear();
        self.drawn_from_level.clear();
        self.ticking.clear();
        self.jukeboxes.clear();
        self.stop_all = true;
    }

    /// A new `LocalPlayer`: its `moveDist` and `nextStep` start over.
    pub(super) fn respawned(&mut self) {
        self.footsteps = Footsteps::default();
        self.life = self.life.wrapping_add(1);
    }

    /// Queues a sound for the app to play.
    pub(super) fn push(&mut self, sound: SoundInstance<'static>) {
        self.sounds.push(sound);
    }
}

impl Extend<SoundInstance<'static>> for SoundState {
    fn extend<I: IntoIterator<Item = SoundInstance<'static>>>(&mut self, sounds: I) {
        self.sounds.extend(sounds);
    }
}

/// `Entity.moveDist`, `nextStep` and the amethyst chime's state.
pub(super) struct Footsteps {
    last: Option<DVec3>,
    move_dist: f64,
    next_step: f64,
    /// `Entity.crystalSoundIntensity` and `lastCrystalSoundPlayTick`.
    crystal_intensity: f32,
    last_crystal_tick: u64,
}

impl Default for Footsteps {
    fn default() -> Self {
        Self {
            last: None,
            move_dist: 0.0,
            next_step: 1.0,
            crystal_intensity: 0.0,
            last_crystal_tick: 0,
        }
    }
}

/// What the client played itself lately.
#[derive(Default)]
pub(super) struct Echoes {
    recent: Vec<(String, [f64; 3], Instant)>,
}

impl Echoes {
    fn remember(&mut self, sound: &SoundInstance, at: [f64; 3]) {
        let now = Instant::now();
        self.recent
            .retain(|(_, _, when)| now.duration_since(*when) < ECHO_WINDOW);
        self.recent.push((sound.event.to_string(), at, now));
    }

    /// Whether `event` at `at` is one the client just played.
    fn heard(&self, event: &str, at: [f64; 3]) -> bool {
        let now = Instant::now();
        self.recent.iter().any(|(name, place, when)| {
            name == event
                && now.duration_since(*when) < ECHO_WINDOW
                && distance(*place, at) < ECHO_RANGE
        })
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The middle of a block.
pub(super) fn block_center(pos: [i32; 3]) -> [f64; 3] {
    pos.map(|c| f64::from(c) + 0.5)
}

/// `ClientLevel.playSound`'s `distanceDelay`: the ticks a sound from `at`
/// takes to the `ears`, at 40 blocks a second, past ten blocks.
fn distance_delay(at: [f64; 3], ears: [f64; 3]) -> Option<u32> {
    let squared: f64 = (0..3).map(|i| (at[i] - ears[i]).powi(2)).sum();
    (squared > 100.0).then(|| {
        (squared.sqrt() / 40.0 * 20.0)
            .floor()
            .saturating_as::<u32>()
    })
}

/// The level events whose sound depends on their data, not only the event,
/// rolled from the level's random like `LevelEventHandler.levelEvent`; each
/// one played is `playLocalSound`, seeded by the next long after.
fn special_level_sound(
    event: LevelEvent,
    at: [f64; 3],
    state: u16,
    random: &mut JavaRandom,
) -> Option<(SoundInstance<'static>, bool)> {
    let data = event.data;
    let sound = match event.event {
        1500 => SoundInstance::of(if data > 0 {
            "block.composter.fill_success"
        } else {
            "block.composter.fill"
        })
        .on(SoundSource::Blocks),
        2006 if data == 1 => {
            let pitch = random.next_float() * 0.1 + 0.9;
            SoundInstance::of("entity.dragon_fireball.explode")
                .on(SoundSource::Hostile)
                .pitch(pitch)
        }
        3006 => {
            let count = (data >> 6).nearest_as::<f32>();
            if count <= 0.0 {
                SoundInstance::of("block.sculk.charge").on(SoundSource::Blocks)
            } else if random.next_float() < 0.3 + count * 0.1 {
                let volume = 0.15 + 0.02 * count * count * random.next_float();
                let pitch = 0.4 + 0.3 * count * random.next_float();
                SoundInstance::of("block.sculk.charge")
                    .on(SoundSource::Blocks)
                    .volume(volume)
                    .pitch(pitch)
            } else {
                return None;
            }
        }
        // A shrieker under water shrieks silently; `TOP_Y` is its middle.
        3007 if prop(state, "waterlogged").as_deref() == Some("true") => return None,
        3007 => {
            let pitch = 0.6 + random.next_float() * 0.4;
            SoundInstance::of("block.sculk_shrieker.shriek")
                .on(SoundSource::Blocks)
                .volume(2.0)
                .pitch(pitch)
        }
        3008 => SoundInstance::of(match block_name(u16::try_from(data).unwrap_or(0)) {
            "suspicious_sand" => "item.brush.brushing.sand.complete",
            "suspicious_gravel" => "item.brush.brushing.gravel.complete",
            _ => return None,
        })
        .on(SoundSource::Players),
        // Only with a vault's block entity there.
        3015 if block_name(state) == "vault" => {
            let pitch = 1.0 + (random.next_float() - random.next_float()) * 0.2;
            SoundInstance::of("block.vault.activate")
                .on(SoundSource::Blocks)
                .pitch(pitch)
        }
        3020 => {
            let pitch = 1.0 + (random.next_float() - random.next_float()) * 0.2;
            SoundInstance::of("block.trial_spawner.ominous_activate")
                .on(SoundSource::Blocks)
                .volume(if data == 0 { 0.3 } else { 1.0 })
                .pitch(pitch)
        }
        _ => return None,
    };
    // Only the vault and the trial spawner come late with distance.
    let delayed = matches!(event.event, 3015 | 3020);
    Some((sound.at(at).seeded(random.next_long()), delayed))
}

/// The `block_sound_set` of a state, mod blocks' included; a state
/// that doesn't exist sounds like air: nothing.
pub(super) fn sound_type(state: u16) -> SoundType {
    let set = BlockStateId::new(state).map_or(&pumpkin_data::block_state::SoundType::EMPTY, |id| {
        id.to_state().get_sound_type()
    });
    let event = |sound: Option<pumpkin_data::sound::Sound>| sound.map_or("", |s| s.to_name());
    SoundType {
        name: set.name,
        volume: set.volume,
        pitch: set.pitch,
        break_sound: event(set.break_sound),
        step_sound: event(set.step_sound),
        place_sound: event(set.place_sound),
        hit_sound: event(set.hit_sound),
        fall_sound: event(set.fall_sound),
    }
}

/// The block name of a state, `air` for one that doesn't exist.
fn block_name(state: u16) -> &'static str {
    BlockStateId::new(state).map_or("air", |id| Block::from_state_id(id).name)
}

impl InWorld {
    /// Sounds with a subtitle that just started, for the subtitle overlay.
    pub fn hear(&mut self, heard: Vec<melon_audio::Heard>, lang: &melon_assets::i18n::Lang) {
        let now = Instant::now();
        for heard in heard {
            self.hud.subtitles.hear(heard, lang, now);
        }
    }

    /// Plays the sounds queued since the last call: most with their own
    /// random (seeded or not), the rest drawing from the level's.
    pub fn play_sounds(&mut self, audio: &melon_audio::AudioEngine) {
        for sound in std::mem::take(&mut self.audio.sounds) {
            audio.play(&sound);
        }
        for sound in std::mem::take(&mut self.audio.drawn_from_level) {
            audio.play_drawing(&sound, &mut self.randoms.level);
        }
        self.audio.ticking.start(audio, &mut self.randoms.level);
    }

    /// Whether the level changed since the last call, so that every sound
    /// playing stops ([`melon_audio::AudioEngine::stop_all`]) before
    /// [`Self::play_sounds`] plays the new level's.
    pub fn take_stop_all(&mut self) -> bool {
        std::mem::take(&mut self.audio.stop_all)
    }

    /// `SoundEngine.updateSource(camera)`: the last rendered camera, else
    /// the eye looking along the player's yaw and pitch.
    pub fn listener(&self) -> Ears {
        self.audio.ears.unwrap_or_else(|| {
            let eye = self.player.tick_eye();
            let forward =
                melon_world::player::forward_vector_for(self.player.yaw(), self.player.pitch());
            Ears {
                position: [eye.x, eye.y, eye.z],
                forward: forward.to_array(),
                up: [0.0, 1.0, 0.0],
            }
        })
    }

    /// Queues what block `state` sounds like for `kind`, heard from `at`.
    pub(super) fn queue_block_sound(&mut self, state: u16, kind: BlockSound, at: [f64; 3]) {
        if let Some(sound) = sound_type(state).sound(kind) {
            let mut sound = sound.at(at);
            // A break is level event 2001's `playLocalSound`, and a step or a
            // landing `LocalPlayer.playSound`'s: seeded from the level's
            // random. A placing is `Level.playSound(player, ..)`, seeded from
            // its `threadSafeRandom`; mining's hits are unseeded.
            match kind {
                BlockSound::Break
                | BlockSound::Step
                | BlockSound::MuffledStep
                | BlockSound::Fall => {
                    sound = sound.seeded(self.randoms.level.next_long());
                }
                BlockSound::Place => sound = sound.seeded(self.randoms.thread_safe.next_long()),
                BlockSound::Hit => {}
            }
            self.audio.echoes.remember(&sound, at);
            self.audio.sounds.push(sound);
        }
    }

    /// `ClientLevel.playLocalSound` of what `animateTick` played; one with no
    /// place is `playPlayerSound`, bound to the player.
    pub(super) fn play_local_sounds(&mut self, sounds: Vec<LocalSound>) {
        for sound in sounds {
            let source = match sound.channel {
                SoundChannel::Blocks => SoundSource::Blocks,
                SoundChannel::Ambient => SoundSource::Ambient,
            };
            let at = sound.at.unwrap_or_else(|| self.player.feet());
            self.audio.sounds.push(
                SoundInstance::of(sound.event)
                    .on(source)
                    .volume(sound.volume)
                    .pitch(sound.pitch)
                    .at(at.to_array())
                    .seeded(sound.seed),
            );
        }
    }

    /// What particles played (`BubbleColumnUpParticle`'s pop, a drip landing):
    /// `playLocalSound` on `BLOCKS`, seeded from the level's random.
    pub(super) fn play_particle_sounds(
        &mut self,
        sounds: Vec<melon_world::particle::ParticleSound>,
    ) {
        let sounds = sounds
            .into_iter()
            .map(|sound| LocalSound {
                event: sound.event,
                channel: SoundChannel::Blocks,
                at: Some(sound.at),
                volume: sound.volume,
                pitch: 1.0,
                seed: self.randoms.level.next_long(),
            })
            .collect();
        self.play_local_sounds(sounds);
    }

    /// Queues the sound of a block the player used, heard from where it is.
    /// `Level.playSound(player, ..)`: seeded from `threadSafeRandom`.
    pub(super) fn queue_use_sound(&mut self, sound: SoundInstance<'static>) {
        let sound = sound.seeded(self.randoms.thread_safe.next_long());
        if let Some(at) = sound.position {
            self.audio.echoes.remember(&sound, at);
        }
        self.audio.sounds.push(sound);
    }

    /// `Consumable.onUseTick`.
    pub(super) fn play_consume_sound(&mut self) {
        let Some(hand) = self.hands.consuming.take() else {
            return;
        };
        let stack = self.hand_stack(hand);
        if super::particles::has_consume_particles(stack) {
            let item = stack.item.id;
            self.eating_particles(item, 5);
        }
        let stack = match hand {
            melon_world::player::hands::Hand::Main => self.inventory.selected_stack(),
            melon_world::player::hands::Hand::Off => {
                &self.inventory.slots()[melon_world::inventory::OFFHAND_SLOT]
            }
        };
        let Some((event, volume, pitch)) =
            melon_world::player::hands::consume_sound(stack, &mut self.randoms.player)
        else {
            return;
        };
        self.play_as_player(SoundInstance::of(event).volume(volume).pitch(pitch));
    }

    /// `LocalPlayer.playSound`: `playLocalSound` at its feet on the
    /// players' source, seeded from the level's random.
    pub(super) fn play_as_player(&mut self, sound: SoundInstance<'static>) {
        let feet = self.player.feet().to_array();
        let seed = self.randoms.level.next_long();
        self.audio
            .sounds
            .push(sound.on(SoundSource::Players).at(feet).seeded(seed));
    }

    /// `ClientboundSoundPacket` and `ClientboundSoundEntityPacket`.
    pub(super) fn on_server_sound(&mut self, sound: &ServerSound) {
        let at = match sound.at {
            SoundAt::Position(at) => at,
            SoundAt::Entity(id) if id == self.joined.session.info.entity_id => {
                let feet = self.player.feet();
                [feet.x, feet.y, feet.z]
            }
            SoundAt::Entity(id) => match self.entities.get(id) {
                Some(entity) => entity.tick_pos().to_array(),
                None => return,
            },
        };
        if self.audio.echoes.heard(&sound.event, at) {
            return;
        }
        self.audio.sounds.push(
            SoundInstance::of(sound.event.clone())
                .on(sound.source)
                .volume(sound.volume)
                .pitch(sound.pitch)
                .at(at)
                .seeded(sound.seed),
        );
    }

    /// `ClientHandler.handleExplosion`.
    pub(super) fn on_explosion(&mut self, explosion: &Explosion) {
        let Some(sound) = &explosion.sound else {
            return;
        };
        let random = &mut self.randoms.level;
        let jitter = random.next_float() - random.next_float();
        self.audio.sounds.push(
            SoundInstance::of(sound.clone())
                .on(SoundSource::Blocks)
                .volume(4.0)
                .pitch((1.0 + jitter * 0.2) * 0.7)
                .at(explosion.center)
                .seeded(random.next_long()),
        );
    }

    /// `ClientboundLevelEventPacket`: `LevelEventHandler.levelEvent`'s sounds.
    pub(super) fn on_level_event(&mut self, event: LevelEvent) {
        let at = block_center(event.pos);
        if event.event == BREAKING_BLOCK_SOUND {
            self.breaking_sound(event.pos);
            return;
        }
        let (sound, delayed) = if event.event == BREAK_BLOCK {
            let state = u16::try_from(event.data).unwrap_or(0);
            let Some(sound) = sound_type(state).sound(BlockSound::Break) else {
                return;
            };
            if self.audio.echoes.heard(&sound.event, at) {
                return;
            }
            let sound = sound.seeded(self.randoms.level.next_long());
            (if event.global { sound } else { sound.at(at) }, false)
        } else if let Some(sound) = LevelSound::of(event.event) {
            let at = if event.global {
                self.toward(at, GLOBAL_DISTANCE)
            } else {
                at
            };
            (sound.instance(at, &mut self.randoms.level), sound.delayed)
        } else if let Some(played) = special_level_sound(
            event,
            at,
            self.state_at(event.pos.into()),
            &mut self.randoms.level,
        ) {
            played
        } else {
            return;
        };
        self.play_local(sound, delayed);
    }

    /// Level event 2020's `ClientLevel.playBreakingSound`: the block's hit
    /// sound, unseeded, at its middle. One this client just played while
    /// mining is not heard again.
    fn breaking_sound(&mut self, pos: [i32; 3]) {
        let state = self.state_at(pos.into());
        let at = block_center(pos);
        let Some(sound) = sound_type(state).sound(BlockSound::Hit) else {
            return;
        };
        if is_air(state) || self.audio.echoes.heard(&sound.event, at) {
            return;
        }
        self.audio.sounds.push(sound.at(at));
    }

    /// `ClientLevel.playSound`'s `distanceDelay`: past ten blocks from the
    /// camera a sound comes 40 blocks a second late
    /// (`SoundManager.playDelayed`); otherwise, and without a place, at once.
    pub(super) fn play_local(&mut self, sound: SoundInstance<'static>, delayed: bool) {
        if delayed
            && let Some(at) = sound.position
            && let Some(ticks) = distance_delay(at, self.listener().position)
        {
            self.audio.delayed.push((ticks, sound));
        } else {
            self.audio.sounds.push(sound);
        }
    }

    /// `SoundEngine.tick`'s `queuedSounds`: the late ones whose time came.
    pub(super) fn tick_delayed_sounds(&mut self) {
        let audio = &mut self.audio;
        let arrived = audio.delayed.extract_if(.., |(ticks, _)| {
            *ticks = ticks.saturating_sub(1);
            *ticks == 0
        });
        audio.sounds.extend(arrived.map(|(_, sound)| sound));
    }

    /// The point `distance` blocks from the eye toward `target`.
    fn toward(&self, target: [f64; 3], distance: f64) -> [f64; 3] {
        let eye = self.player.tick_eye();
        let eye = [eye.x, eye.y, eye.z];
        let delta = [0, 1, 2].map(|i| target[i] - eye[i]);
        let length = delta.iter().map(|d| d * d).sum::<f64>().sqrt().max(1e-9);
        [0, 1, 2].map(|i| eye[i] + delta[i] / length * distance)
    }

    /// `Entity.move` after the player moved: `checkFallDamage`'s landing
    /// sounds, then `applyMovementEmissionAndPlaySound`'s footsteps.
    pub(super) fn tick_footsteps(&mut self) {
        let feet = self.player.feet();
        let landing = self.player.take_landing();
        let Some(last) = self.audio.footsteps.last.replace(feet) else {
            return;
        };
        if self.game_mode.current.is_spectator() || self.player.riding() {
            return;
        }
        if let Some(fallen) = landing {
            self.landing_sounds(fallen);
        }
        // `Player.getMovementEmission`: flying or sneaking on the ground is silent.
        if self.player.flying() || (self.player.on_ground() && self.keys.flags.on(KeyFlag::Sneak)) {
            return;
        }
        let moved = feet - last;
        let support = self.player.supporting_block();
        let supporting_pos = block_motion::on_pos(&self.level, feet, support, ON_POS);
        let supporting = self.state_at(supporting_pos);
        let horizontal = moved.x.hypot(moved.z);
        let walked = if climbable(supporting) {
            moved.length()
        } else {
            horizontal
        };
        self.audio.footsteps.move_dist += walked * STEP_FACTOR;
        if self.audio.footsteps.move_dist <= self.audio.footsteps.next_step || is_air(supporting) {
            return;
        }
        let effect_pos = block_motion::on_pos(&self.level, feet, support, ON_POS_LEGACY);
        let effect = self.state_at(effect_pos);
        let mut stepped = self.step_effects(effect_pos, effect, true, moved.y);
        if effect_pos != supporting_pos {
            stepped |= self.step_effects(supporting_pos, supporting, false, moved.y);
        }
        if stepped || self.player.in_water() {
            self.audio.footsteps.next_step = self.audio.footsteps.move_dist.floor() + 1.0;
        }
        if !stepped && self.player.in_water() {
            self.swim_sound();
        }
    }

    /// `Entity.vibrationAndSoundEffectsFromBlock`: whether the block counts
    /// as stepped on, and its sound if `sound`.
    fn step_effects(
        &mut self,
        pos: (i32, i32, i32),
        state: u16,
        sound: bool,
        moved_y: f64,
    ) -> bool {
        if is_air(state) {
            return false;
        }
        let touching = self.player.on_ground()
            || climbable(state)
            || (self.player.crouching() && moved_y == 0.0);
        if !touching || self.player.swimming() {
            return false;
        }
        if sound {
            self.walking_step_sound(pos, state);
        }
        true
    }

    /// `Entity.walkingStepSound` with `Player.playStepSound`: a carpet, snow
    /// layer or the like on top is heard over the block under it.
    fn walking_step_sound(&mut self, (x, y, z): (i32, i32, i32), state: u16) {
        if self.player.in_water() {
            self.swim_sound();
            self.queue_step(state, BlockSound::MuffledStep);
        } else {
            let above = self.state_at((x, y + 1, z));
            let above_block = block_of(above);
            if above_block.has_tag(&tag::Block::MINECRAFT_COMBINATION_STEP_SOUND_BLOCKS) {
                self.queue_step(above, BlockSound::Step);
                self.queue_step(state, BlockSound::MuffledStep);
            } else if above_block.has_tag(&tag::Block::MINECRAFT_INSIDE_STEP_SOUND_BLOCKS) {
                self.queue_step(above, BlockSound::Step);
            } else {
                self.queue_step(state, BlockSound::Step);
            }
        }
        let ticks = self.ticks;
        let steps = &mut self.audio.footsteps;
        if block_of(state).has_tag(&tag::Block::MINECRAFT_CRYSTAL_SOUND_BLOCKS)
            && ticks >= steps.last_crystal_tick + 20
        {
            // `Entity.playAmethystStepSound`.
            let since = (ticks - steps.last_crystal_tick).nearest_as::<f64>();
            steps.crystal_intensity *= 0.997_f64.powf(since).nearest_as::<f32>();
            steps.crystal_intensity = (steps.crystal_intensity + 0.07).min(1.0);
            let intensity = steps.crystal_intensity;
            steps.last_crystal_tick = ticks;
            let pitch = 0.5 + intensity * self.randoms.player.next_float() * 1.2;
            self.queue_player_sound("block.amethyst_block.chime", 0.1 + intensity * 1.2, pitch);
        }
    }

    /// `Entity.waterSwimSound` for the player itself.
    fn swim_sound(&mut self) {
        let v = self.player.velocity();
        let speed = (v.x * v.x * 0.2 + v.y * v.y + v.z * v.z * 0.2)
            .sqrt()
            .nearest_as::<f32>();
        let volume = (speed * 0.35).min(1.0);
        let random = &mut self.randoms.player;
        let pitch = 1.0 + (random.next_float() - random.next_float()) * 0.4;
        self.queue_player_sound("entity.player.swim", volume, pitch);
    }

    /// `Block.fallOn` and `LivingEntity.causeFallDamage` on landing: the
    /// fall sounds only come with fall damage, except honey's slide and
    /// powder snow's thud.
    fn landing_sounds(&mut self, fallen: f64) {
        let feet = self.player.feet();
        let support = self.player.supporting_block();
        let on = block_of(self.state_at(block_motion::on_pos(
            &self.level,
            feet,
            support,
            ON_POS_LEGACY,
        )));
        let modifier = match on.name {
            "hay_block" => 0.2,
            "honey_block" => {
                self.queue_player_sound("block.honey_block.slide", 1.0, 1.0);
                0.2
            }
            "slime_block" if !self.keys.flags.on(KeyFlag::Sneak) => 0.0,
            "powder_snow" => {
                if fallen >= 4.0 {
                    let event = if fallen < 7.0 { SMALL_FALL } else { BIG_FALL };
                    self.queue_player_sound(event, 1.0, 1.0);
                }
                return;
            }
            _ => 1.0,
        };
        // `Player.causeFallDamage`: no damage, and so no sound, for who may fly.
        if self.player.abilities().flags.on(Ability::MayFly) {
            return;
        }
        let attributes = self.player.attributes();
        let power = fallen + 1.0e-6 - attributes.safe_fall_distance();
        let damage = (power * modifier * attributes.fall_damage_multiplier()).floor();
        if damage <= 0.0 {
            return;
        }
        self.queue_player_sound(if damage > 4.0 { BIG_FALL } else { SMALL_FALL }, 1.0, 1.0);
        // `LivingEntity.playBlockFallSound`: the plain cell 0.2 under the feet.
        let below = (feet - DVec3::new(0.0, f64::from(0.2_f32), 0.0)).floor();
        let state = self.state_at((
            below.x.saturating_as::<i32>(),
            below.y.saturating_as::<i32>(),
            below.z.saturating_as::<i32>(),
        ));
        if !is_air(state) {
            self.queue_step(state, BlockSound::Fall);
        }
    }

    /// A block's step or fall sound, heard from the player's feet.
    fn queue_step(&mut self, state: u16, kind: BlockSound) {
        let feet = self.player.feet();
        self.queue_block_sound(state, kind, [feet.x, feet.y, feet.z]);
    }

    /// `LocalPlayer.playSound` of what the server plays to the others as
    /// well: heard once.
    fn queue_player_sound(&mut self, event: &'static str, volume: f32, pitch: f32) {
        let feet = self.player.feet().to_array();
        self.audio.echoes.remember(&SoundInstance::of(event), feet);
        self.play_as_player(SoundInstance::of(event).volume(volume).pitch(pitch));
    }

    fn state_at(&self, (x, y, z): (i32, i32, i32)) -> u16 {
        physics::block_at(&self.level, x, y, z)
    }
}

fn block_of(state: u16) -> &'static Block {
    Block::from_state_id(BlockStateId::new_or_air(state))
}

/// `BlockState.isAir`.
fn is_air(state: u16) -> bool {
    matches!(block_of(state).name, "air" | "cave_air" | "void_air")
}

/// `Entity.isStateClimbable`.
fn climbable(state: u16) -> bool {
    let block = block_of(state);
    block.has_tag(&tag::Block::MINECRAFT_CLIMBABLE) || block.name == "powder_snow"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_sound_next_to_one_just_played_is_an_echo() {
        let mut echoes = Echoes::default();
        let played = SoundInstance::of("block.stone.break");
        echoes.remember(&played, [10.5, 64.5, 3.5]);
        assert!(echoes.heard("block.stone.break", [10.5, 65.0, 3.5]));
        assert!(!echoes.heard("block.stone.break", [20.5, 64.5, 3.5]));
        assert!(!echoes.heard("block.stone.place", [10.5, 64.5, 3.5]));
    }

    /// 26.4: fire's `BlockSoundSet` breaks with the extinguish sound, and
    /// fire no longer skips `spawnDestroyByEntityParticles`.
    #[test]
    fn fire_breaks_with_the_extinguish_sound() {
        for fire in [&Block::FIRE, &Block::SOUL_FIRE] {
            let broken = sound_type(fire.default_state.id.as_u16())
                .sound(BlockSound::Break)
                .unwrap();
            assert_eq!(broken.event, "block.fire.extinguish");
        }
    }

    #[test]
    fn the_step_tags_hold_vanilla_blocks() {
        let combination = &tag::Block::MINECRAFT_COMBINATION_STEP_SOUND_BLOCKS;
        let inside = &tag::Block::MINECRAFT_INSIDE_STEP_SOUND_BLOCKS;
        assert!(Block::SNOW.has_tag(combination));
        assert!(Block::WHITE_CARPET.has_tag(combination));
        assert!(Block::MOSS_CARPET.has_tag(combination));
        assert!(Block::POWDER_SNOW.has_tag(inside));
        assert!(Block::PINK_PETALS.has_tag(inside));
        assert!(!Block::SNOW_BLOCK.has_tag(combination));
        assert!(Block::AMETHYST_BLOCK.has_tag(&tag::Block::MINECRAFT_CRYSTAL_SOUND_BLOCKS));
        assert!(climbable(Block::LADDER.default_state.id.as_u16()));
        assert!(is_air(0));
    }

    fn event(event: i32, data: i32) -> LevelEvent {
        LevelEvent {
            event,
            pos: [0, 0, 0],
            data,
            global: false,
        }
    }

    /// The data- and block-dependent level events, each seeded by the level
    /// random's next long after its pitch, like `playLocalSound`.
    #[test]
    fn special_level_events_follow_their_data_and_block() {
        let mut random = JavaRandom::new(7);
        let mut expected = random.clone();
        let shrieker = Block::SCULK_SHRIEKER.default_state.id.as_u16();
        let (shriek, delayed) =
            special_level_sound(event(3007, 0), [0.5; 3], shrieker, &mut random).unwrap();
        assert!(!delayed);
        assert_eq!(shriek.event, "block.sculk_shrieker.shriek");
        assert_eq!(shriek.pitch, 0.6 + expected.next_float() * 0.4);
        assert_eq!(shriek.seed, Some(expected.next_long()));
        let drowned = (0..=u16::MAX)
            .find(|&s| {
                block_name(s) == "sculk_shrieker"
                    && prop(s, "waterlogged").as_deref() == Some("true")
            })
            .unwrap();
        assert!(special_level_sound(event(3007, 0), [0.5; 3], drowned, &mut random).is_none());
        assert!(special_level_sound(event(2006, 0), [0.5; 3], 0, &mut random).is_none());
        assert!(special_level_sound(event(2006, 1), [0.5; 3], 0, &mut random).is_some());
        assert!(special_level_sound(event(3015, 0), [0.5; 3], 0, &mut random).is_none());
        let vault = Block::VAULT.default_state.id.as_u16();
        let (_, delayed) =
            special_level_sound(event(3015, 0), [0.5; 3], vault, &mut random).unwrap();
        assert!(delayed);
    }

    #[test]
    fn far_sounds_come_late_at_forty_blocks_a_second() {
        assert_eq!(distance_delay([10.0, 0.0, 0.0], [0.0; 3]), None);
        assert_eq!(distance_delay([11.0, 0.0, 0.0], [0.0; 3]), Some(5));
        assert_eq!(distance_delay([0.0, 0.0, -40.0], [0.0; 3]), Some(20));
    }

    /// 26.4's 1009 is only the fire going out, whatever the data.
    #[test]
    fn a_fire_goes_out_with_the_table() {
        let sound = LevelSound::of(1009).unwrap();
        assert_eq!(sound.sound, "block.fire.extinguish");
        assert!(LevelSound::of(1002).is_none());
        assert!(LevelSound::of(1051).is_none());
    }

    #[test]
    fn a_block_is_heard_from_its_middle() {
        assert_eq!(block_center([1, 2, -3]), [1.5, 2.5, -2.5]);
    }
}

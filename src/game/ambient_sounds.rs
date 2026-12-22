//! The sounds the client makes up itself, with no packet asking for them.

use super::InWorld;
use super::tickable_sounds::{Queued, Ticking};
use glam::{DVec3, IVec3};
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_audio::tickable::{TickableSound, TickableSoundInstance};
use melon_core::music::{self, Music};
use melon_core::util::random::JavaRandom;
use melon_world::game_mode::Ability;
use melon_world::physics::eye_in_water;
use miraculix::cast::Cast;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// `UnderwaterAmbientSoundHandler`'s chances per tick.
const ULTRA_RARE: f32 = 1.0e-4;
const RARE: f32 = 1.0e-3;
const COMMON: f32 = 1.0e-2;

/// What the ambient sounds carry from one tick to the next.
#[derive(Default)]
pub(super) struct Ambient {
    /// `LocalPlayer.wasUnderwater`.
    under_water: bool,
    /// `UnderwaterAmbientSoundHandler.tickDelay`.
    delay: i32,
    /// `ClientLevel.rainSoundTime`.
    rain_time: i32,
    /// `BiomeAmbientSoundsHandler.moodiness`: how near the next mood sound
    /// is, 0 to 1.
    moodiness: f32,
    /// `BiomeAmbientSoundsHandler.loopSounds`: each loop's fade, by event.
    loops: Vec<(String, Rc<Cell<LoopFade>>)>,
    /// `BiomeAmbientSoundsHandler.previousLoopSound`.
    previous_loop: Option<String>,
    /// `LocalPlayer.ridingSoundId`.
    pub(super) riding_sound_id: u32,
    /// What a tickable sound queued as it ticked (`queueTickingSound`).
    pub(super) queued: RefCell<Vec<Queued>>,
}

impl Ambient {
    /// A new `LocalPlayer`, with new ambient sound handlers. The rain's
    /// timer is the level's and stays.
    pub(super) fn respawned(&mut self) {
        *self = Self {
            rain_time: self.rain_time,
            queued: std::mem::take(&mut self.queued),
            ..Self::default()
        };
    }

    /// `LocalPlayer.isUnderWater`.
    pub(super) fn under_water(&self) -> bool {
        self.under_water
    }

    /// `BiomeAmbientSoundsHandler.tick`'s loop: on a change of `wanted`,
    /// every loop fades out and the wanted one, new or not, fades in.
    fn tick_loop(&mut self, wanted: Option<&str>, ticking: &mut Ticking) {
        self.loops.retain(|(_, fade)| !fade.get().stopped);
        if wanted == self.previous_loop.as_deref() {
            return;
        }
        self.previous_loop = wanted.map(str::to_owned);
        for (_, fade) in &self.loops {
            fade.set(fade.get().fade_out());
        }
        let Some(wanted) = wanted else {
            return;
        };
        let fade = if let Some((_, fade)) = self.loops.iter().find(|(e, _)| e == wanted) {
            Rc::clone(fade)
        } else {
            let fade = Rc::new(Cell::new(LoopFade::default()));
            self.loops.push((wanted.to_owned(), Rc::clone(&fade)));
            ticking.play(Box::new(LoopSound::new(
                wanted.to_owned(),
                Rc::clone(&fade),
            )));
            fade
        };
        fade.set(fade.get().fade_in());
    }

    /// A new `ClientLevel`: its `rainSoundTime` starts over.
    pub(super) fn new_level(&mut self) {
        self.rain_time = 0;
    }
}

/// `BiomeAmbientSoundsHandler.LOOP_SOUND_CROSS_FADE_TIME` and
/// `UnderLiquidAmbientSoundInstance.FADE_DURATION`.
const FADE_TICKS: i32 = 40;

/// `BiomeAmbientSoundsHandler.LoopSoundInstance`'s `fade` and
/// `fadeDirection`, shared with the handler, and whether it stopped.
#[derive(Clone, Copy, Default)]
struct LoopFade {
    fade: i32,
    direction: i32,
    stopped: bool,
}

impl LoopFade {
    /// `LoopSoundInstance.tick`: stopped once faded out, yet still
    /// counting; and the volume.
    fn tick(&mut self) -> f32 {
        if self.fade < 0 {
            self.stopped = true;
        }
        self.fade = self.fade.saturating_add(self.direction);
        (self.fade.nearest_as::<f32>() / 40.0).clamp(0.0, 1.0)
    }

    /// `LoopSoundInstance.fadeOut`.
    fn fade_out(self) -> Self {
        Self {
            fade: self.fade.min(FADE_TICKS),
            direction: -1,
            ..self
        }
    }

    /// `LoopSoundInstance.fadeIn`.
    fn fade_in(self) -> Self {
        Self {
            fade: self.fade.max(0),
            direction: 1,
            ..self
        }
    }
}

/// `BiomeAmbientSoundsHandler.LoopSoundInstance`: a biome's loop, with the
/// listener.
struct LoopSound {
    sound: TickableSound,
    fade: Rc<Cell<LoopFade>>,
}

impl LoopSound {
    fn new(event: String, fade: Rc<Cell<LoopFade>>) -> Self {
        Self {
            sound: listener_loop(event),
            fade,
        }
    }
}

/// A looping `AMBIENT` sound at the listener, at volume 1.
fn listener_loop(event: impl Into<std::borrow::Cow<'static, str>>) -> TickableSound {
    let mut sound = TickableSound::new(event, SoundSource::Ambient);
    sound.looping = true;
    sound.delay = 0;
    sound.relative = true;
    sound
}

impl TickableSoundInstance for LoopSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, _: &InWorld) {
        let mut fade = self.fade.get();
        self.sound.volume = fade.tick();
        if fade.stopped {
            self.sound.stop();
        }
        self.fade.set(fade);
    }
}

/// `UnderLiquidAmbientSoundInstance.underwater`: the loop heard under
/// water, fading in while the player is and out twice as fast after.
struct UnderLiquidSound {
    sound: TickableSound,
    /// The `LocalPlayer` it is bound to ([`super::sounds::SoundState::life`]).
    life: u32,
    fade: i32,
}

impl UnderLiquidSound {
    fn new(life: u32) -> Self {
        Self {
            sound: listener_loop("ambient.underwater.loop"),
            life,
            fade: 0,
        }
    }
}

/// `UnderLiquidAmbientSoundInstance.tick`'s fade after a tick under water
/// or not.
fn under_liquid_fade(fade: i32, under: bool) -> i32 {
    if under { fade + 1 } else { fade - 2 }.min(FADE_TICKS)
}

impl TickableSoundInstance for UnderLiquidSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        if world.audio.life != self.life || self.fade < 0 {
            self.sound.stop();
            return;
        }
        self.fade = under_liquid_fade(self.fade, world.ambient.under_water);
        self.sound.volume = (self.fade.nearest_as::<f32>() / 40.0).clamp(0.0, 1.0);
    }
}

/// `BiomeAmbientSoundsHandler.SKY_MOOD_RECOVERY_RATE`.
const SKY_MOOD_RECOVERY_RATE: f32 = 0.001;

/// One tick of the mood for the light at the sampled block: daylight wears
/// it off, darkness builds it up. Whether the mood sound plays now; the
/// mood is then back at 0.
fn mood_step(moodiness: &mut f32, tick_delay: i32, sky: u8, block: u8) -> bool {
    if sky > 0 {
        *moodiness -= f32::from(sky) / 15.0 * SKY_MOOD_RECOVERY_RATE;
    } else {
        *moodiness -= (f32::from(block) - 1.0) / tick_delay.nearest_as::<f32>();
    }
    if *moodiness >= 1.0 {
        *moodiness = 0.0;
        true
    } else {
        *moodiness = moodiness.max(0.0);
        false
    }
}

/// Which of the underwater sounds a roll of `chance` (`0..1`) picks.
fn underwater_addition(chance: f32) -> Option<&'static str> {
    if chance < ULTRA_RARE {
        Some("ambient.underwater.loop.additions.ultra_rare")
    } else if chance < RARE {
        Some("ambient.underwater.loop.additions.rare")
    } else if chance < COMMON {
        Some("ambient.underwater.loop.additions")
    } else {
        None
    }
}

impl InWorld {
    /// The sounds' tick: the ambient ones the client makes up, then
    /// `SoundEngine.tick`'s late ones arriving.
    pub(super) fn tick_sounds(&mut self) {
        self.tick_underwater_sounds();
        self.tick_biome_ambient();
        self.tick_delayed_sounds();
    }

    /// `Minecraft.getSituationalMusic` and `getMusicVolume` for the player.
    pub fn situational_music(&self) -> (Option<&Music>, f32) {
        let biome = biome_at(&self.level, &self.level_info, self.player.tick_eye());
        let dimension = &self.level_info.dimension_type.attributes;
        let volume = biome
            .and_then(|biome| biome.music_volume)
            .or(dimension.music_volume)
            .unwrap_or(1.0);
        if self.level_info.dimension == "minecraft:the_end" && self.hud.bosses.plays_music() {
            return (Some(&music::END_BOSS), volume);
        }
        let flags = &self.player.abilities().flags;
        let creative = flags.on(Ability::Instabuild) && flags.on(Ability::MayFly);
        let music = biome
            .and_then(|biome| biome.background_music.as_ref())
            .or(dimension.background_music.as_ref())
            .and_then(|music| music.select(creative, self.ambient.under_water));
        (music, volume)
    }

    /// `LocalPlayer.getCurrentMood`, for F3.
    pub(super) fn mood(&self) -> f32 {
        self.ambient.moodiness
    }

    /// `BiomeAmbientSoundsHandler.tick`: the loop, the additions and the
    /// mood sound of dark places.
    fn tick_biome_ambient(&mut self) {
        let feet = self.player.feet();
        let wanted = ambient_sounds_at(&self.level, &self.level_info, feet)
            .and_then(|ambient| ambient.loop_sound.as_deref());
        self.ambient.tick_loop(wanted, &mut self.audio.ticking);
        let mut moodiness = self.ambient.moodiness;
        let mut played = Vec::new();
        let mut drawn = Vec::new();
        if let Some(ambient) = ambient_sounds_at(&self.level, &self.level_info, feet) {
            let random = &mut self.randoms.level;
            for addition in &ambient.additions {
                if random.next_double() < addition.tick_chance {
                    // `SimpleSoundInstance.forAmbientAddition`: no place.
                    played.push(SoundInstance::of(addition.sound.clone()).on(SoundSource::Ambient));
                }
            }
            if let Some(mood) = &ambient.mood {
                let extent = mood.block_search_extent;
                let span = (extent * 2 + 1).max(1);
                let eye_y = self.player.tick_eye().y;
                let mut offset = || f64::from(random.next_int(span) - extent);
                let sample = [feet.x + offset(), eye_y + offset(), feet.z + offset()]
                    .map(|c| c.floor().saturating_as::<i32>());
                let (block, sky) = self.level.light_at(sample[0], sample[1], sample[2]);
                if mood_step(&mut moodiness, mood.tick_delay, sky, block) {
                    // From past the sampled block, along the line to it.
                    let to = [
                        f64::from(sample[0]) + 0.5 - feet.x,
                        f64::from(sample[1]) + 0.5 - eye_y,
                        f64::from(sample[2]) + 0.5 - feet.z,
                    ];
                    let distance = to.iter().map(|d| d * d).sum::<f64>().sqrt();
                    let along = (distance + mood.offset) / distance;
                    let at = [
                        feet.x + to[0] * along,
                        eye_y + to[1] * along,
                        feet.z + to[2] * along,
                    ];
                    // `SimpleSoundInstance.forAmbientMood`: its variant drawn
                    // from the level's random itself.
                    drawn.push(
                        SoundInstance::of(mood.sound.clone())
                            .on(SoundSource::Ambient)
                            .at(at),
                    );
                }
            }
        }
        self.ambient.moodiness = moodiness;
        self.audio.extend(played);
        self.audio.drawn_from_level.extend(drawn);
    }

    /// `LocalPlayer.updateIsUnderwater`'s sounds and
    /// `UnderwaterAmbientSoundHandler`'s additions.
    fn tick_underwater_sounds(&mut self) {
        let eye = self.player.tick_eye();
        let now = eye_in_water(&self.level, eye);
        let spectator = self.game_mode.current.is_spectator();
        let was = self.ambient.under_water;
        if !spectator {
            let crossed = if now && !was {
                Some("ambient.underwater.enter")
            } else if was && !now {
                Some("ambient.underwater.exit")
            } else {
                None
            };
            if let Some(event) = crossed {
                // `playLocalSound` at the feet, seeded from the level.
                let seed = self.randoms.level.next_long();
                self.audio.push(
                    SoundInstance::of(event)
                        .on(SoundSource::Ambient)
                        .at(self.player.feet().to_array())
                        .seeded(seed),
                );
                if now {
                    let sound = UnderLiquidSound::new(self.audio.life);
                    self.audio.ticking.play(Box::new(sound));
                }
            }
            self.ambient.under_water = now;
        }
        self.ambient.delay -= 1;
        if self.ambient.delay <= 0
            && self.ambient.under_water
            && let Some(event) = underwater_addition(self.randoms.level.next_float())
        {
            self.ambient.delay = 0;
            // `UnderLiquidSubSound`: unseeded, with the player.
            self.audio.push(
                SoundInstance::of(event)
                    .on(SoundSource::Ambient)
                    .at(eye.to_array()),
            );
        }
    }

    /// The end of `ClientLevel.tickWeatherEffects`: the rain heard where
    /// the last splash fell, now and then, from the same random.
    pub(super) fn rain_sound(&mut self, spot: Option<IVec3>, random: &mut JavaRandom) {
        let Some(spot) = spot else {
            return;
        };
        let wait = self.ambient.rain_time;
        self.ambient.rain_time += 1;
        if random.next_int(3) >= wait {
            return;
        }
        self.ambient.rain_time = 0;
        let camera = self.player.tick_eye().floor().as_ivec3();
        let covered = self.level.motion_blocking_height(camera.x, camera.z) > camera.y;
        let at = (spot.as_dvec3() + DVec3::splat(0.5)).to_array();
        let (event, volume, pitch) = if spot.y > camera.y + 1 && covered {
            ("weather.rain.above", 0.1, 0.5)
        } else {
            ("weather.rain", 0.2, 1.0)
        };
        let seed = self.randoms.level.next_long();
        self.audio.push(
            SoundInstance::of(event)
                .on(SoundSource::Weather)
                .volume(volume)
                .pitch(pitch)
                .at(at)
                .seeded(seed),
        );
    }
}

/// The biome of the block at `at`.
fn biome_at<'a>(
    level: &melon_world::level::Level,
    info: &'a super::level_info::LevelInfo,
    at: DVec3,
) -> Option<&'a melon_world::biome::Biome> {
    let at = at.floor().as_ivec3();
    level
        .biome(at.x, at.y, at.z)
        .and_then(|id| info.biomes.biome(id))
}

/// `minecraft:audio/ambient_sounds` where the player stands: the biome's,
/// else the dimension's.
fn ambient_sounds_at<'a>(
    level: &melon_world::level::Level,
    info: &'a super::level_info::LevelInfo,
    feet: DVec3,
) -> Option<&'a melon_world::biome::AmbientSounds> {
    biome_at(level, info, feet)
        .and_then(|biome| biome.ambient_sounds.as_ref())
        .or(info.dimension_type.attributes.ambient_sounds.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darkness_builds_the_mood_and_daylight_wears_it_off() {
        let mut mood = 0.0;
        assert!(!mood_step(&mut mood, 6000, 0, 0));
        assert!((mood - 1.0 / 6000.0).abs() < 1e-9);
        // A torch-lit block (light 1 and up) does not build it.
        let before = mood;
        mood_step(&mut mood, 6000, 0, 1);
        assert_eq!(mood, before);
        mood_step(&mut mood, 6000, 15, 0);
        assert_eq!(mood, 0.0);
        let mut ticks = 0;
        let mut mood = 0.0;
        while !mood_step(&mut mood, 6000, 0, 0) {
            ticks += 1;
        }
        assert!((5990..=6010).contains(&ticks), "{ticks}");
        assert_eq!(mood, 0.0);
    }

    #[test]
    fn a_loop_crossfades_over_two_seconds_and_stops_once_faded_out() {
        let mut fade = LoopFade::default().fade_in();
        let volumes: Vec<f32> = (0..41).map(|_| fade.tick()).collect();
        assert_eq!((volumes[0], volumes[19], volumes[40]), (0.025, 0.5, 1.0));
        // Back after a while away: from its fade, held at most at 40.
        let mut fade = fade.fade_out().fade_in();
        assert_eq!(fade.fade, 40);
        fade = fade.fade_out();
        for _ in 0..41 {
            fade.tick();
        }
        assert!(!fade.stopped);
        assert_eq!(fade.tick(), 0.0);
        assert!(fade.stopped);
    }

    #[test]
    fn the_underwater_loop_fades_out_twice_as_fast_as_in() {
        let mut fade = 0;
        for _ in 0..50 {
            fade = under_liquid_fade(fade, true);
        }
        assert_eq!(fade, FADE_TICKS);
        fade = under_liquid_fade(fade, false);
        assert_eq!(fade, 38);
    }

    #[test]
    fn the_rarer_the_roll_the_rarer_the_sound() {
        assert_eq!(
            underwater_addition(0.00001),
            Some("ambient.underwater.loop.additions.ultra_rare")
        );
        assert_eq!(
            underwater_addition(0.0005),
            Some("ambient.underwater.loop.additions.rare")
        );
        assert_eq!(
            underwater_addition(0.005),
            Some("ambient.underwater.loop.additions")
        );
        assert_eq!(underwater_addition(0.5), None);
    }
}

//! The sounds that follow the game while they play (`SoundManager.tick`
//! for the `TickableSoundInstance`s), and the elytra's wind.

use super::InWorld;
use melon_assets::i18n::Lang;
use melon_audio::source::SoundSource;
use melon_audio::tickable::{TickableSound, TickableSoundInstance, TickingSounds};
use melon_gui::text::StyledText;
use melon_net::play::game::sound::LevelEvent;
use miraculix::cast::Cast;
use pumpkin_data::jukebox_song::JukeboxSong;

/// The playing tickable sounds, ticked against the world.
pub(super) type Ticking = TickingSounds<Box<dyn TickableSoundInstance<Context = InWorld>>>;

/// `SoundEvents.ELYTRA_FLYING`.
const ELYTRA_FLYING: &str = "item.elytra.flying";
/// `ElytraOnPlayerSoundInstance.DELAY`: ticks it is silent and keeps on without a glide.
const ELYTRA_DELAY: u32 = 20;

impl InWorld {
    /// `SoundEngine.tickInGameSound` for the tickable sounds, after the
    /// entities as `Minecraft.tick` has it; a glide begun since starts the
    /// elytra's wind first.
    pub(super) fn tick_tickable_sounds(&mut self) {
        if self.player.take_glide_sound() {
            let sound = ElytraOnPlayerSound::new(self.audio.life);
            self.audio.ticking.play(Box::new(sound));
        }
        let mut ticking = std::mem::take(&mut self.audio.ticking);
        ticking.tick(self);
        self.audio.ticking = ticking;
    }
}

/// `LevelEvent.SOUND_PLAY_JUKEBOX_SONG`.
const JUKEBOX_PLAY: i32 = 1010;
/// `LevelEvent.SOUND_STOP_JUKEBOX_SONG`.
const JUKEBOX_STOP: i32 = 1011;

impl InWorld {
    /// `ClientboundLevelEventPacket`: its particles, a jukebox's song, its sounds.
    pub(super) fn level_event(&mut self, event: LevelEvent, lang: &Lang) {
        self.level_event_particles(&event);
        self.jukebox_event(&event, lang);
        self.on_level_event(event);
    }

    /// `LevelEventHandler.levelEvent`'s jukebox events: `playJukeboxSong`
    /// (with `Gui.setNowPlaying`) and `stopJukeboxSong`.
    fn jukebox_event(&mut self, event: &LevelEvent, lang: &Lang) {
        match event.event {
            JUKEBOX_PLAY => {
                let Some(song) = u32::try_from(event.data)
                    .ok()
                    .and_then(JukeboxSong::from_id)
                else {
                    return;
                };
                let audio = &mut self.audio;
                audio.jukebox_serial = audio.jukebox_serial.wrapping_add(1);
                audio.jukeboxes.insert(event.pos, audio.jukebox_serial);
                let sound = JukeboxSongSound::new(song, event.pos, audio.jukebox_serial);
                audio.ticking.play(Box::new(sound));
                let key = format!("jukebox_song.minecraft.{}", song.to_name());
                let text = lang.format("record.nowPlaying", &[lang.get_dynamic(&key)]);
                self.hud.set_now_playing(StyledText::plain(&text));
            }
            JUKEBOX_STOP => {
                self.audio.jukeboxes.remove(&event.pos);
            }
            _ => {}
        }
    }
}

/// `SimpleSoundInstance.forJukeboxSong`, played until its jukebox stops.
struct JukeboxSongSound {
    sound: TickableSound,
    pos: [i32; 3],
    serial: u32,
}

impl JukeboxSongSound {
    fn new(song: JukeboxSong, pos: [i32; 3], serial: u32) -> Self {
        let event = format!("music_disc.{}", song.to_name());
        let mut sound = TickableSound::new(event, SoundSource::Records);
        sound.volume = 4.0;
        sound.position = super::sounds::block_center(pos);
        Self { sound, pos, serial }
    }
}

impl TickableSoundInstance for JukeboxSongSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        if world.audio.jukeboxes.get(&self.pos) != Some(&self.serial) {
            self.sound.stop();
        }
    }
}

/// `ElytraOnPlayerSoundInstance`: the wind of a glide, louder the faster it goes.
struct ElytraOnPlayerSound {
    sound: TickableSound,
    /// The `LocalPlayer` it is bound to ([`super::sounds::SoundState::life`]).
    life: u32,
    time: u32,
}

impl ElytraOnPlayerSound {
    fn new(life: u32) -> Self {
        let mut sound = TickableSound::new(ELYTRA_FLYING, SoundSource::Players);
        sound.looping = true;
        sound.delay = 0;
        sound.volume = 0.1;
        Self {
            sound,
            life,
            time: 0,
        }
    }

    /// `ElytraOnPlayerSoundInstance.tick`, the player looked at.
    fn tick_with(&mut self, removed: bool, gliding: bool, position: [f64; 3], speed: f32) {
        self.time = self.time.saturating_add(1);
        if removed || (self.time > ELYTRA_DELAY && !gliding) {
            self.sound.stop();
            return;
        }
        self.sound.position = position.map(|v| f64::from(v.nearest_as::<f32>()));
        (self.sound.volume, self.sound.pitch) = volume_and_pitch(self.time, speed);
    }
}

/// The volume and pitch at tick `time` of a glide whose squared speed is
/// `speed`: silent for a second, then fading in over the next.
fn volume_and_pitch(time: u32, speed: f32) -> (f32, f32) {
    let mut volume = if f64::from(speed) >= 1.0e-7 {
        (speed / 4.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if time < ELYTRA_DELAY {
        volume = 0.0;
    } else if time < 2 * ELYTRA_DELAY {
        volume *= (time - ELYTRA_DELAY).nearest_as::<f32>() / 20.0;
    }
    let pitch = if volume > 0.8 {
        1.0 + (volume - 0.8)
    } else {
        1.0
    };
    (volume, pitch)
}

impl TickableSoundInstance for ElytraOnPlayerSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        let player = &world.player;
        self.tick_with(
            world.audio.life != self.life,
            player.gliding(),
            player.feet().to_array(),
            player.velocity().length_squared().nearest_as::<f32>(),
        );
    }
}

/// `EntityBoundSoundInstance` on the local player: it follows the feet
/// until that `LocalPlayer` is gone.
pub(super) struct PlayerBoundSound {
    sound: TickableSound,
    life: u32,
}

impl PlayerBoundSound {
    pub(super) fn new(sound: TickableSound, life: u32) -> Self {
        Self { sound, life }
    }
}

impl TickableSoundInstance for PlayerBoundSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        if world.audio.life == self.life {
            self.sound.position = world.player.feet().to_array();
        } else {
            self.sound.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wind_is_silent_for_a_second_then_fades_in_and_rises_in_pitch_when_fast() {
        assert_eq!(volume_and_pitch(19, 4.0), (0.0, 1.0));
        assert_eq!(volume_and_pitch(30, 2.0), (0.25, 1.0));
        assert_eq!(volume_and_pitch(40, 1.0e-8), (0.0, 1.0));
        let (volume, pitch) = volume_and_pitch(40, 3.6);
        assert!((volume - 0.9).abs() < 1e-6 && (pitch - 1.1).abs() < 1e-6);
        let (volume, pitch) = volume_and_pitch(100, 9.0);
        assert_eq!(volume, 1.0);
        assert!((pitch - 1.2).abs() < 1e-6);
    }

    #[test]
    fn the_wind_outlasts_a_short_glide_by_its_delay_and_stops_with_the_player() {
        let mut elytra = ElytraOnPlayerSound::new(0);
        assert!(elytra.sound.looping);
        assert_eq!(elytra.sound.volume, 0.1);
        for _ in 0..ELYTRA_DELAY {
            elytra.tick_with(false, false, [1.0, 2.0, 3.0], 1.0);
        }
        assert!(!elytra.sound.is_stopped());
        assert_eq!(elytra.sound.position, [1.0, 2.0, 3.0]);
        elytra.tick_with(false, false, [1.0, 2.0, 3.0], 1.0);
        assert!(elytra.sound.is_stopped() && !elytra.sound.looping);
        let mut removed = ElytraOnPlayerSound::new(0);
        removed.tick_with(true, true, [0.0; 3], 1.0);
        assert!(removed.sound.is_stopped());
    }
}

//! Sounds the game changes while they play: vanilla's
//! `TickableSoundInstance` and the part of `SoundEngine.tickInGameSound`
//! that ticks them.
//!
//! The game ticks a [`TickingSounds`] each client tick, which writes each
//! instance's volume, pitch and place into its [`Channel`]; once a frame,
//! [`TickingSounds::start`] starts what was played since on the
//! [`AudioEngine`].

pub mod channel;
mod sources;

pub use channel::{Channel, Emitter};
pub(crate) use sources::{Looping, Pitched};

use crate::AudioEngine;
use crate::source::SoundSource;
use melon_core::util::random::JavaRandom;
use std::borrow::Cow;

/// `SoundEngine.soundDeleteTime`: ticks a channel is kept at least.
const DELETE_TICKS: u32 = 20;
/// `SoundEngine.tickInGameSound`: a looping sound is announced again this often.
const RENOTIFY_TICKS: u32 = 10;

/// `SoundInstance.Attenuation`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attenuation {
    /// `NONE`: as loud anywhere.
    None,
    /// `LINEAR`: fades to nothing at its attenuation distance.
    #[default]
    Linear,
}

/// What a tickable sound's variant is drawn from (`AbstractSoundInstance.random`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundRandom {
    /// `SoundInstance.createUnseededRandom`.
    #[default]
    Unseeded,
    /// `RandomSource.create(seed)`.
    Seeded(i64),
    /// Handed the level's random (`DirectionalSoundInstance`): drawn from it
    /// as the sound starts.
    Level,
}

/// `AbstractTickableSoundInstance`'s state: what the instance sets as it ticks.
#[derive(Clone, Debug)]
pub struct TickableSound {
    /// The sound event, `item.elytra.flying`.
    pub event: Cow<'static, str>,
    pub source: SoundSource,
    pub volume: f32,
    pub pitch: f32,
    pub position: [f64; 3],
    pub looping: bool,
    /// Ticks between two plays of a looping sound; 0 loops the channel itself.
    pub delay: u32,
    pub attenuation: Attenuation,
    /// The position is relative to the listener.
    pub relative: bool,
    /// What draws the variant.
    pub random: SoundRandom,
    stopped: bool,
}

impl TickableSound {
    /// `AbstractSoundInstance`'s defaults: volume and pitch 1, at the
    /// origin, not looping, `LINEAR`.
    pub fn new(event: impl Into<Cow<'static, str>>, source: SoundSource) -> Self {
        Self {
            event: event.into(),
            source,
            volume: 1.0,
            pitch: 1.0,
            position: [0.0; 3],
            looping: false,
            delay: 0,
            attenuation: Attenuation::Linear,
            relative: false,
            random: SoundRandom::Unseeded,
            stopped: false,
        }
    }

    /// `AbstractTickableSoundInstance.isStopped`.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// `AbstractTickableSoundInstance.stop`.
    pub fn stop(&mut self) {
        self.stopped = true;
        self.looping = false;
    }

    /// `SoundEngine.getRange`: the attenuation distance, infinite for a
    /// relative or unattenuated sound.
    fn range(&self, attenuation_distance: f32) -> f32 {
        if !self.relative && self.attenuation != Attenuation::None {
            attenuation_distance
        } else {
            f32::INFINITY
        }
    }
}

/// `TickableSoundInstance`, ticked against the game's state.
pub trait TickableSoundInstance {
    /// What the instance looks at as it ticks: vanilla's instances hold
    /// the player or entity themselves.
    type Context: ?Sized;

    fn sound(&self) -> &TickableSound;

    /// `TickableSoundInstance.tick`.
    fn tick(&mut self, context: &Self::Context);

    /// `SoundInstance.canPlaySound`.
    fn can_play_sound(&self, _context: &Self::Context) -> bool {
        true
    }

    /// `SoundInstance.canStartSilent`.
    fn can_start_silent(&self) -> bool {
        false
    }
}

impl<T: TickableSoundInstance + ?Sized> TickableSoundInstance for Box<T> {
    type Context = T::Context;

    fn sound(&self) -> &TickableSound {
        (**self).sound()
    }

    fn tick(&mut self, context: &Self::Context) {
        (**self).tick(context);
    }

    fn can_play_sound(&self, context: &Self::Context) -> bool {
        (**self).can_play_sound(context)
    }

    fn can_start_silent(&self) -> bool {
        (**self).can_start_silent()
    }
}

/// Where a ticking sound's channel is.
enum Handle {
    /// Played; it starts at the next [`TickingSounds::start`] as it was then.
    Starting(TickableSound),
    Started(Channel),
}

/// An entry of `SoundEngine.tickingSounds` and its `instanceToChannel`.
struct Ticking<T> {
    instance: T,
    handle: Handle,
    /// `soundDeleteTime`.
    delete_at: u32,
}

/// `SoundEngine`'s tickable sounds: `tickingSounds`, `queuedTickableSounds`
/// and the `queuedSounds` they are played again from.
pub struct TickingSounds<T> {
    tick_count: u32,
    ticking: Vec<Ticking<T>>,
    queued: Vec<T>,
    /// Instances and the tick they play at.
    delayed: Vec<(u32, T)>,
    /// Looping sounds announced again, for the subtitles.
    renotify: Vec<(Cow<'static, str>, [f64; 3], f32)>,
}

impl<T> Default for TickingSounds<T> {
    fn default() -> Self {
        Self {
            tick_count: 0,
            ticking: Vec::new(),
            queued: Vec::new(),
            delayed: Vec::new(),
            renotify: Vec::new(),
        }
    }
}

impl<T> TickingSounds<T> {
    /// `SoundEngine.stopAll`: every tickable sound is dropped; the engine's
    /// own [`AudioEngine::stop_all`] silences their channels.
    pub fn clear(&mut self) {
        self.ticking.clear();
        self.queued.clear();
        self.delayed.clear();
        self.renotify.clear();
    }

    /// Whether nothing ticks, waits or plays.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ticking.is_empty() && self.queued.is_empty() && self.delayed.is_empty()
    }

    /// `SoundEngine.queueTickingSound`: played at the next tick, if it can be then.
    pub fn queue(&mut self, instance: T) {
        self.queued.push(instance);
    }

    /// `SoundEngine.playDelayed`.
    pub fn play_delayed(&mut self, instance: T, delay: u32) {
        self.delayed
            .push((self.tick_count.saturating_add(delay), instance));
    }
}

impl<T: TickableSoundInstance> TickingSounds<T> {
    /// `SoundEngine.play` of a tickable sound, as it is now.
    pub fn play(&mut self, instance: T) {
        let handle = Handle::Starting(instance.sound().clone());
        self.ticking.push(Ticking {
            instance,
            handle,
            delete_at: self.tick_count + DELETE_TICKS,
        });
    }

    /// `SoundEngine.tickInGameSound` for the tickable sounds.
    pub fn tick(&mut self, context: &T::Context) {
        self.tick_count += 1;
        for instance in std::mem::take(&mut self.queued) {
            if instance.can_play_sound(context) {
                self.play(instance);
            }
        }
        let renotify = self.tick_count.is_multiple_of(RENOTIFY_TICKS);
        for entry in &mut self.ticking {
            let channel = match &entry.handle {
                Handle::Started(channel) => Some(channel),
                Handle::Starting(_) => None,
            };
            if !entry.instance.can_play_sound(context) {
                channel.inspect(|c| c.stop());
            }
            entry.instance.tick(context);
            let sound = entry.instance.sound();
            let Some(channel) = channel else {
                continue;
            };
            if sound.is_stopped() {
                channel.stop();
            } else if channel.update(sound) > 0.0 && sound.looping && renotify {
                let range = sound.range(channel.range(sound));
                self.renotify
                    .push((sound.event.clone(), sound.position, range));
            }
        }
        let now = self.tick_count;
        let ended = self.ticking.extract_if(.., |entry| {
            matches!(&entry.handle, Handle::Started(channel) if channel.is_stopped())
                && entry.delete_at <= now
        });
        // `shouldLoopManually`: a delayed loop plays again after its delay.
        let again: Vec<_> = ended
            .filter(|entry| {
                let sound = entry.instance.sound();
                sound.looping && sound.delay > 0
            })
            .map(|entry| (now + entry.instance.sound().delay, entry.instance))
            .collect();
        self.delayed.extend(again);
        let due: Vec<T> = self
            .delayed
            .extract_if(.., |(at, _)| now >= *at)
            .map(|(_, instance)| instance)
            .collect();
        for mut instance in due {
            instance.tick(context);
            self.play(instance);
        }
    }

    /// Starts on `audio` what was played since the last call; what does
    /// not start is dropped, as vanilla never ticks it. `level` is the
    /// level's random, for the sounds drawn from it ([`SoundRandom::Level`]).
    pub fn start(&mut self, audio: &AudioEngine, level: &mut JavaRandom) {
        self.ticking.retain_mut(|entry| {
            let Handle::Starting(initial) = &entry.handle else {
                return true;
            };
            let sound = entry.instance.sound();
            if sound.is_stopped() {
                return false;
            }
            let Some(channel) =
                audio.play_tickable(initial, entry.instance.can_start_silent(), level)
            else {
                return false;
            };
            channel.update(sound);
            entry.handle = Handle::Started(channel);
            true
        });
        for (event, at, range) in self.renotify.drain(..) {
            audio.hear(&event, Some(at), range);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stops itself at its third tick.
    struct Short {
        sound: TickableSound,
        ticks: u32,
    }

    impl TickableSoundInstance for Short {
        type Context = ();

        fn sound(&self) -> &TickableSound {
            &self.sound
        }

        fn tick(&mut self, (): &()) {
            self.ticks += 1;
            self.sound.volume = 0.5;
            self.sound.pitch = 1.5;
            if self.ticks == 3 {
                self.sound.stop();
            }
        }
    }

    #[test]
    fn a_ticked_sound_updates_its_channel_and_is_kept_until_it_ended_and_its_time_is_up() {
        let mut sound = TickableSound::new("item.elytra.flying", SoundSource::Players);
        sound.looping = true;
        let mut sounds = TickingSounds::default();
        sounds.play(Short {
            sound: sound.clone(),
            ticks: 0,
        });
        let (channel, watch) = Channel::detached(&sound);
        let control = channel.control();
        sounds.ticking[0].handle = Handle::Started(channel);
        sounds.tick(&());
        assert_eq!((control.volume(), control.pitch()), (0.5, 1.5));
        sounds.tick(&());
        sounds.tick(&());
        assert!(sounds.ticking[0].instance.sound.is_stopped());
        assert!(!sounds.ticking[0].instance.sound.looping);
        // Stopped, but the mixer has yet to drop it.
        let Handle::Started(channel) = &sounds.ticking[0].handle else {
            panic!("started");
        };
        assert!(!channel.is_stopped());
        drop(watch);
        for _ in 0..DELETE_TICKS - 4 {
            sounds.tick(&());
        }
        assert_eq!(sounds.ticking.len(), 1, "kept for its delete time");
        sounds.tick(&());
        assert!(sounds.is_empty());
    }
}

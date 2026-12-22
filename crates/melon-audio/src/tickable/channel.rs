//! A playing tickable sound's channel: what the game sets each tick and the
//! audio thread reads back (`Channel.setVolume`, `setPitch`,
//! `setSelfPosition`).

use super::{Attenuation, SoundRandom, TickableSound};
use crate::source::SoundSource;
use crate::spatial::ListenerPose;
use crate::stats::{Playing, Pool, Watch};
use crate::{AudioEngine, Gains, PITCH_RANGE};
use melon_core::util::random::JavaRandom;
use miraculix::cast::Cast;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// The volume, pitch and place a playing tickable sound follows.
#[derive(Debug)]
pub struct Control {
    /// `clamp(getVolume(), 0, 1)`, the source's slider applied while mixing.
    volume: AtomicU32,
    /// `SoundEngine.calculatePitch`.
    pitch: AtomicU32,
    position: [AtomicU32; 3],
    /// `Channel.setRelative`: the position is in the listener's frame.
    relative: bool,
}

impl Control {
    fn new(relative: bool) -> Self {
        Self {
            volume: AtomicU32::new(0),
            pitch: AtomicU32::new(1.0_f32.to_bits()),
            position: Default::default(),
            relative,
        }
    }

    pub(crate) fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Relaxed))
    }

    pub(crate) fn pitch(&self) -> f32 {
        f32::from_bits(self.pitch.load(Relaxed))
    }

    fn position(&self) -> [f32; 3] {
        [0, 1, 2].map(|i| f32::from_bits(self.position[i].load(Relaxed)))
    }
}

/// Where a sound is heard from: a fixed place, or one the game moves.
#[derive(Debug)]
pub enum Emitter {
    Fixed([f32; 3]),
    /// A tickable sound's `setSelfPosition`, read again at each refresh.
    Moving(Arc<Control>),
}

impl From<[f64; 3]> for Emitter {
    fn from(at: [f64; 3]) -> Self {
        Self::Fixed(at.map(Cast::nearest_as::<f32>))
    }
}

impl Emitter {
    /// The world position for the listener `pose`; a relative position is
    /// in OpenAL's listener frame (x right, y up, -z ahead).
    pub(crate) fn at(&self, pose: &ListenerPose) -> [f32; 3] {
        match self {
            Self::Fixed(at) => *at,
            Self::Moving(control) if control.relative => {
                let [x, y, z] = control.position();
                let (right, up, forward) = (pose.right(), pose.up, pose.forward);
                [0, 1, 2].map(|i| pose.position[i] + x * right[i] + y * up[i] - z * forward[i])
            }
            Self::Moving(control) => control.position(),
        }
    }
}

/// `ChannelAccess.ChannelHandle` of a started tickable sound.
pub struct Channel {
    control: Arc<Control>,
    playing: Arc<Playing>,
    /// The picked `Sound`'s volume and pitch, which `getVolume` and
    /// `getPitch` multiply in.
    sound: (f32, f32),
    /// `Sound.getAttenuationDistance()`.
    attenuation_distance: f32,
    source: SoundSource,
    gains: Arc<Gains>,
}

impl Channel {
    /// The `SoundEngine.tickInGameSound` update: volume, pitch and place
    /// from `sound`; the volume heard (`calculateVolume`) comes back.
    pub(crate) fn update(&self, sound: &TickableSound) -> f32 {
        let volume = (sound.volume * self.sound.0).clamp(0.0, 1.0);
        let pitch = (sound.pitch * self.sound.1).clamp(PITCH_RANGE.0, PITCH_RANGE.1);
        self.control.volume.store(volume.to_bits(), Relaxed);
        self.control.pitch.store(pitch.to_bits(), Relaxed);
        for (slot, value) in self.control.position.iter().zip(sound.position) {
            slot.store(value.nearest_as::<f32>().to_bits(), Relaxed);
        }
        volume * self.gains.get(self.source)
    }

    /// `Sound.getAttenuationDistance(volume)` for the instance's volume now.
    pub(crate) fn range(&self, sound: &TickableSound) -> f32 {
        (sound.volume * self.sound.0).max(1.0) * self.attenuation_distance
    }

    /// `Channel.stop`: quiet at the mixer's next look.
    pub(crate) fn stop(&self) {
        self.playing.stop();
    }

    /// `ChannelHandle.isStopped`: it ended, was stopped, or never got to play.
    pub(crate) fn is_stopped(&self) -> bool {
        !self.playing.is_active()
    }

    /// A channel no device plays, for the ticker's tests.
    #[cfg(test)]
    pub(crate) fn detached(sound: &TickableSound) -> (Self, Watch) {
        let playing = Arc::new(Playing::default());
        let channel = Self {
            control: Arc::new(Control::new(sound.relative)),
            playing: Arc::clone(&playing),
            sound: (1.0, 1.0),
            attenuation_distance: crate::library::DEFAULT_ATTENUATION,
            source: sound.source,
            gains: Arc::new(Gains::default()),
        };
        (channel, Watch(playing))
    }

    #[cfg(test)]
    pub(crate) fn control(&self) -> Arc<Control> {
        Arc::clone(&self.control)
    }
}

impl AudioEngine {
    /// `SoundEngine.play` for a tickable sound as it was when played;
    /// `None` when it does not start (`PlayResult.NOT_STARTED`). `level`
    /// picks the variant of a sound [`SoundRandom::Level`].
    pub(crate) fn play_tickable(
        &self,
        instance: &TickableSound,
        can_start_silent: bool,
        level: &mut JavaRandom,
    ) -> Option<Channel> {
        let sound = match instance.random {
            SoundRandom::Level => self.events.pick(&instance.event, level)?,
            SoundRandom::Seeded(seed) => self
                .events
                .pick(&instance.event, &mut JavaRandom::new(seed))?,
            SoundRandom::Unseeded => self
                .events
                .pick(&instance.event, &mut JavaRandom::create())?,
        };
        let instance_volume = instance.volume * sound.volume;
        let attenuation_distance = instance_volume.max(1.0) * sound.attenuation_distance;
        let range = instance.range(attenuation_distance);
        self.hear(&instance.event, Some(instance.position), range);
        let source = self.forced_source.unwrap_or(instance.source);
        let volume = instance_volume.clamp(0.0, 1.0);
        if volume * self.gains.get(source) == 0.0
            && !can_start_silent
            && source != SoundSource::Music
        {
            return None;
        }
        let pool = if sound.stream {
            Pool::Streaming
        } else {
            Pool::Static
        };
        let slot = self.pools.acquire(pool)?;
        let playing = Arc::new(Playing::default());
        let channel = Channel {
            control: Arc::new(Control::new(instance.relative)),
            playing: Arc::clone(&playing),
            sound: (sound.volume, sound.pitch),
            attenuation_distance: sound.attenuation_distance,
            source,
            gains: Arc::clone(&self.gains),
        };
        channel.update(instance);
        let mut voice = self.voice(&sound, source, slot, Some(Watch(playing)))?;
        voice.volume = volume;
        voice.place = Some((
            Emitter::Moving(Arc::clone(&channel.control)),
            if instance.attenuation == Attenuation::Linear {
                attenuation_distance
            } else {
                f32::INFINITY
            },
        ));
        // `channel.setLooping(isLooping && !isStreaming)`, and a stream
        // opened looping (`getStream(path, isLooping)`).
        voice.looping = instance.looping && instance.delay == 0;
        voice.control = Some(Arc::clone(&channel.control));
        self.launch(voice, &sound, &instance.event)
            .then_some(channel)
    }
}

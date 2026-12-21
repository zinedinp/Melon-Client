//! The audio side of a tickable sound: a looping channel and a pitch the
//! game can change while it plays.

use super::channel::Control;
use rodio::{ChannelCount, Sample, SampleRate, Source};
use std::sync::Arc;
use std::time::Duration;

/// The most input channels [`Pitched`] keeps a frame of.
const MAX_CHANNELS: usize = 8;
/// Frames between two looks at the game's pitch: about 5 ms.
const PITCH_REFRESH: u32 = 256;

/// `Channel.setLooping(true)`: back to the start at the end, for as long
/// as the sound plays.
pub(crate) struct Looping<S> {
    input: S,
}

impl<S: Source> Looping<S> {
    pub(crate) fn new(input: S) -> Self {
        Self { input }
    }
}

impl<S: Source> Iterator for Looping<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if let Some(sample) = self.input.next() {
            return Some(sample);
        }
        self.input.try_seek(Duration::ZERO).ok()?;
        self.input.next()
    }
}

impl<S: Source> Source for Looping<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        self.input.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.input.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// `AL_PITCH`: the input resampled, linearly, at the speed the game set
/// last; the output keeps the input's rate.
pub(crate) struct Pitched<S> {
    input: S,
    control: Arc<Control>,
    channels: usize,
    /// The input frames either side of the output's place.
    from: [Sample; MAX_CHANNELS],
    to: [Sample; MAX_CHANNELS],
    /// The output's place between them.
    fraction: f32,
    step: f32,
    /// The output channel the next sample is for.
    channel: usize,
    frames_left: u32,
    started: bool,
}

impl<S: Source> Pitched<S> {
    pub(crate) fn new(input: S, control: Arc<Control>) -> Self {
        let channels = usize::from(input.channels().get()).min(MAX_CHANNELS);
        Self {
            input,
            control,
            channels,
            from: [0.0; MAX_CHANNELS],
            to: [0.0; MAX_CHANNELS],
            fraction: 0.0,
            step: 1.0,
            channel: 0,
            frames_left: 0,
            started: false,
        }
    }

    /// The next input frame into `to`, the last into `from`; false at the end.
    fn advance(&mut self) -> bool {
        self.from = self.to;
        for slot in &mut self.to[..self.channels] {
            let Some(sample) = self.input.next() else {
                return false;
            };
            *slot = sample;
        }
        true
    }

    /// Moves to the next output frame; false once the input ran out.
    fn next_frame(&mut self) -> bool {
        if !self.started {
            self.started = true;
            return self.advance() && self.advance();
        }
        if self.frames_left == 0 {
            self.step = self.control.pitch();
            self.frames_left = PITCH_REFRESH;
        }
        self.frames_left -= 1;
        self.fraction += self.step;
        while self.fraction >= 1.0 {
            self.fraction -= 1.0;
            if !self.advance() {
                return false;
            }
        }
        true
    }
}

impl<S: Source> Iterator for Pitched<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if self.channel == 0 && !self.next_frame() {
            return None;
        }
        let c = self.channel;
        self.channel = (c + 1) % self.channels;
        Some(self.from[c] + (self.to[c] - self.from[c]) * self.fraction)
    }
}

impl<S: Source> Source for Pitched<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        self.input.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.input.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickable::TickableSound;
    use crate::tickable::channel::Channel;
    use rodio::buffer::SamplesBuffer;
    use std::num::NonZero;

    fn mono(samples: Vec<f32>) -> SamplesBuffer {
        SamplesBuffer::new(
            NonZero::new(1).unwrap(),
            NonZero::new(48_000).unwrap(),
            samples,
        )
    }

    #[test]
    fn a_looping_channel_starts_over_at_the_end() {
        let heard: Vec<f32> = Looping::new(mono(vec![1.0, 2.0])).take(5).collect();
        assert_eq!(heard, [1.0, 2.0, 1.0, 2.0, 1.0]);
    }

    #[test]
    fn the_pitch_the_game_sets_is_the_speed_heard() {
        let mut sound =
            TickableSound::new("item.elytra.flying", crate::source::SoundSource::Players);
        let (channel, _watch) = Channel::detached(&sound);
        let ramp = || mono((0..8_u8).map(f32::from).collect());
        let normal: Vec<f32> = Pitched::new(ramp(), channel.control()).collect();
        assert_eq!(normal, [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        sound.pitch = 2.0;
        channel.update(&sound);
        let fast: Vec<f32> = Pitched::new(ramp(), channel.control()).collect();
        assert_eq!(fast, [0.0, 2.0, 4.0, 6.0]);
    }
}

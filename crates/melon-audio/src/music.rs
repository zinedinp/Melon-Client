//! The music: the player that picks and fades songs, and its options.

use super::source::SoundSource;
use super::stats::Playing;
use super::{AudioEngine, SoundInstance};
use melon_core::cycle::Cycle;
use melon_core::music::Music;
use melon_core::util::random::JavaRandom;
use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(50);
/// `DeltaTracker.Timer`'s cap on the ticks one frame catches up on.
const MAX_TICKS: u32 = 10;
/// The delay vanilla starts with, adds after a stop, and keeps at least while nothing fits.
const PAUSE: i32 = 100;

/// What the music follows this frame.
pub struct Situation<'a> {
    /// `Minecraft.getSituationalMusic`.
    pub music: Option<&'a Music>,
    /// `Minecraft.getMusicVolume`.
    pub volume: f32,
    pub frequency: MusicFrequency,
    /// The world's dimension; going to another one stops the music.
    pub dimension: Option<&'a str>,
    /// The level loading screen is up: nothing new starts.
    pub loading: bool,
}

/// The song that plays: its event and the sound.
struct Current {
    event: Cow<'static, str>,
    playing: Arc<Playing>,
    /// `toastShown`.
    announced: bool,
}

/// `MusicManager`.
pub struct MusicManager {
    random: JavaRandom,
    current: Option<Current>,
    frequency: MusicFrequency,
    dimension: Option<String>,
    gain: f32,
    next_song_delay: i32,
    /// Time not ticked yet.
    behind: Duration,
}

impl MusicManager {
    #[must_use]
    pub fn new(frequency: MusicFrequency) -> Self {
        Self {
            random: JavaRandom::create(),
            current: None,
            frequency,
            dimension: None,
            gain: 1.0,
            next_song_delay: PAUSE,
            behind: Duration::ZERO,
        }
    }

    /// Runs the ticks `elapsed` is worth.
    pub fn update(&mut self, audio: &AudioEngine, elapsed: Duration, now: &Situation) {
        self.behind = (self.behind + elapsed).min(TICK * MAX_TICKS);
        while self.behind >= TICK {
            self.behind -= TICK;
            self.tick(now, |event| {
                // `SimpleSoundInstance.forMusic`.
                audio.play_watched(&SoundInstance::of(event).on(SoundSource::Music))
            });
        }
        audio.set_music_gain(self.gain);
    }

    /// The file of the song that is heard: `music/game/ebb`.
    #[must_use]
    pub fn song(&self) -> Option<&str> {
        self.current.as_ref()?.playing.file.get().map(AsRef::as_ref)
    }

    /// Whether the "now playing" toast is due: once a song, when it is heard and not muted.
    pub fn announce(&mut self, audible: bool) -> bool {
        if !audible || self.song().is_none() {
            return false;
        }
        self.current
            .as_mut()
            .is_some_and(|current| !std::mem::replace(&mut current.announced, true))
    }

    /// `MusicManager.tick`; `play` starts an event.
    fn tick(&mut self, now: &Situation, play: impl FnOnce(&str) -> Option<Arc<Playing>>) {
        if self.frequency != now.frequency {
            // `setMinutesBetweenSongs`.
            self.frequency = now.frequency;
            self.next_song_delay = self.frequency.next_song_delay(now.music, &mut self.random);
        }
        if let Some(dimension) = now.dimension
            && self.dimension.as_deref() != Some(dimension)
        {
            if self.dimension.is_some() {
                self.stop_playing(now.music);
            }
            self.dimension = Some(dimension.to_owned());
        } else if now.dimension.is_none() {
            self.dimension = None;
        }
        if self.current.is_some() && !self.fade(now) {
            return;
        }
        let Some(music) = now.music else {
            self.next_song_delay = self.next_song_delay.max(PAUSE);
            return;
        };
        if let Some(current) = &self.current {
            let replaced = music.replace_current && music.sound != current.event;
            if replaced {
                current.playing.stop();
                self.next_song_delay = between(&mut self.random, 0, music.min_delay / 2);
            }
            if replaced || !current.playing.is_active() {
                self.current = None;
                self.next_song_delay = self.next_song_delay.min(
                    self.frequency
                        .next_song_delay(Some(music), &mut self.random),
                );
            }
        }
        self.next_song_delay = self.next_song_delay.min(music.max_delay);
        if self.current.is_none() && !now.loading {
            self.next_song_delay -= 1;
            if self.next_song_delay <= 0 {
                self.current = play(&music.sound).map(|playing| Current {
                    event: music.sound.clone(),
                    playing,
                    announced: false,
                });
                self.next_song_delay = i32::MAX;
            }
        }
    }

    /// `MusicManager.stopPlaying`.
    fn stop_playing(&mut self, music: Option<&Music>) {
        if let Some(current) = self.current.take() {
            current.playing.stop();
        }
        self.next_song_delay = self.frequency.next_song_delay(music, &mut self.random) + PAUSE;
    }

    /// `MusicManager.fadePlaying`: one step towards the volume; false once faded out.
    fn fade(&mut self, now: &Situation) -> bool {
        match self.gain.total_cmp(&now.volume) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Less => {
                self.gain = (self.gain + self.gain.clamp(5.0e-4, 0.005)).min(now.volume);
            }
            std::cmp::Ordering::Greater => {
                self.gain = 0.03 * now.volume + 0.97 * self.gain;
                if self.gain - now.volume < 1.0e-4 {
                    self.gain = now.volume;
                }
            }
        }
        self.gain = self.gain.clamp(0.0, 1.0);
        if self.gain <= 1.0e-4 {
            self.stop_playing(now.music);
            return false;
        }
        true
    }
}

/// `Mth.nextInt`: both ends count.
fn between(random: &mut JavaRandom, min: i32, max: i32) -> i32 {
    if min >= max {
        min
    } else {
        random.next_int(max - min + 1) + min
    }
}

/// `MusicManager.MusicFrequency`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MusicFrequency {
    #[default]
    Default,
    Frequent,
    Constant,
}

impl MusicFrequency {
    /// The `options.txt` value (`StringRepresentable` names).
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Default => "DEFAULT",
            Self::Frequent => "FREQUENT",
            Self::Constant => "CONSTANT",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.id() == id)
    }

    #[must_use]
    pub fn caption(self) -> &'static str {
        match self {
            Self::Default => "options.music_frequency.default",
            Self::Frequent => "options.music_frequency.frequent",
            Self::Constant => "options.music_frequency.constant",
        }
    }
}

impl MusicFrequency {
    /// `maxFrequency`, in ticks.
    fn longest(self) -> i32 {
        match self {
            Self::Default => 20 * 1200,
            Self::Frequent => 10 * 1200,
            Self::Constant => 0,
        }
    }

    /// `MusicFrequency.getNextSongDelay`.
    fn next_song_delay(self, music: Option<&Music>, random: &mut JavaRandom) -> i32 {
        let longest = self.longest();
        match music {
            None => longest,
            Some(_) if self == Self::Constant => PAUSE,
            Some(music) => between(
                random,
                music.min_delay.min(longest),
                music.max_delay.min(longest),
            ),
        }
    }
}

impl Cycle for MusicFrequency {
    const ALL: &'static [Self] = &[Self::Default, Self::Frequent, Self::Constant];
}

/// `MusicToastDisplayState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MusicToast {
    #[default]
    Never,
    Pause,
    PauseAndToast,
}

impl MusicToast {
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Pause => "pause",
            Self::PauseAndToast => "pause_and_toast",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.id() == id)
    }

    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Never => "options.musicToast.never",
            Self::Pause => "options.musicToast.pauseMenu",
            Self::PauseAndToast => "options.musicToast.pauseMenuAndToast",
        }
    }

    #[must_use]
    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Never => "options.musicToast.never.tooltip",
            Self::Pause => "options.musicToast.pauseMenu.tooltip",
            Self::PauseAndToast => "options.musicToast.pauseMenuAndToast.tooltip",
        }
    }
}

impl Cycle for MusicToast {
    const ALL: &'static [Self] = &[Self::Never, Self::Pause, Self::PauseAndToast];
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::Watch;
    use melon_core::music::{END, GAME, MENU};

    fn at(music: Option<&Music>) -> Situation<'_> {
        Situation {
            music,
            volume: 1.0,
            frequency: MusicFrequency::Default,
            dimension: None,
            loading: false,
        }
    }

    /// Ticks until a song starts: after how many, and the sound that keeps it playing.
    fn wait(manager: &mut MusicManager, now: &Situation) -> (i32, String, Watch) {
        let mut started = None;
        for ticks in 1..=30_000 {
            manager.tick(now, |event| {
                let playing = Arc::new(Playing::default());
                started = Some((event.to_owned(), Watch(Arc::clone(&playing))));
                Some(playing)
            });
            if let Some((event, watch)) = started.take() {
                return (ticks, event, watch);
            }
        }
        panic!("no song started");
    }

    #[test]
    fn the_menu_song_starts_after_five_seconds_and_another_follows_it() {
        let mut manager = MusicManager::new(MusicFrequency::Default);
        let (ticks, event, song) = wait(&mut manager, &at(Some(&MENU)));
        assert_eq!((ticks, event.as_str()), (100, "music.menu"));
        for _ in 0..1000 {
            manager.tick(&at(Some(&MENU)), |_| panic!("one is playing"));
        }
        drop(song);
        let (ticks, ..) = wait(&mut manager, &at(Some(&MENU)));
        assert!((20..=600).contains(&ticks), "{ticks}");
    }

    #[test]
    fn a_song_is_announced_once_when_it_is_heard() {
        let mut manager = MusicManager::new(MusicFrequency::Default);
        let (.., song) = wait(&mut manager, &at(Some(&MENU)));
        assert!(!manager.announce(true), "still loading");
        song.0.file.set("music/menu/mutation".into()).unwrap();
        assert!(!manager.announce(false), "muted");
        assert!(manager.announce(true));
        assert!(!manager.announce(true));
        assert_eq!(manager.song(), Some("music/menu/mutation"));
    }

    #[test]
    fn only_replacing_music_cuts_off_another() {
        let mut manager = MusicManager::new(MusicFrequency::Default);
        let (.., menu) = wait(&mut manager, &at(Some(&MENU)));
        manager.tick(&at(Some(&GAME)), |_| panic!("the menu song plays on"));
        assert!(manager.current.is_some());
        manager.tick(&at(Some(&END)), |_| None);
        assert!(manager.current.is_none());
        drop(menu);
    }

    #[test]
    fn a_silent_place_fades_the_music_out() {
        let mut manager = MusicManager::new(MusicFrequency::Default);
        let (.., song) = wait(&mut manager, &at(Some(&MENU)));
        let silent = Situation {
            volume: 0.0,
            ..at(None)
        };
        manager.tick(&silent, |_| None);
        assert_eq!(manager.gain, 0.97);
        for _ in 0..400 {
            manager.tick(&silent, |_| None);
        }
        assert!(manager.current.is_none());
        drop(song);
    }

    #[test]
    fn ids_round_trip_and_cycle() {
        for v in MusicFrequency::ALL {
            assert_eq!(MusicFrequency::from_id(v.id()), Some(*v));
        }
        for v in MusicToast::ALL {
            assert_eq!(MusicToast::from_id(v.id()), Some(*v));
        }
        assert_eq!(MusicFrequency::from_id("nope"), None);
        assert_eq!(MusicFrequency::Constant.next(), MusicFrequency::Default);
        assert_eq!(MusicToast::Never.next(), MusicToast::Pause);
    }
}

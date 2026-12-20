//! Which music plays where: what the registries say and the player follows.

use std::borrow::Cow;

/// `Music`: a sound event and the ticks of silence before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Music {
    /// Without `minecraft:`, as `sounds.json` names it.
    pub sound: Cow<'static, str>,
    pub min_delay: i32,
    pub max_delay: i32,
    /// Cuts off another event's music.
    pub replace_current: bool,
}

impl Music {
    #[must_use]
    pub const fn new(sound: &'static str, delays: (i32, i32), replace_current: bool) -> Self {
        Self {
            sound: Cow::Borrowed(sound),
            min_delay: delays.0,
            max_delay: delays.1,
            replace_current,
        }
    }
}

/// `Musics.MENU`.
pub static MENU: Music = Music::new("music.menu", (20, 600), true);
/// `Musics.CREATIVE`.
pub static CREATIVE: Music = Music::new("music.creative", (12000, 24000), false);
/// `Musics.END_BOSS`.
pub static END_BOSS: Music = Music::new("music.dragon", (0, 0), true);
/// `Musics.END`.
pub static END: Music = Music::new("music.end", (6000, 24000), true);
/// `Musics.GAME`.
pub static GAME: Music = Music::new("music.game", (12000, 24000), false);

/// `BackgroundMusic`, the `minecraft:audio/background_music` attribute.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackgroundMusic {
    pub default: Option<Music>,
    pub creative: Option<Music>,
    pub underwater: Option<Music>,
}

impl BackgroundMusic {
    /// `BackgroundMusic.select`.
    #[must_use]
    pub fn select(&self, creative: bool, underwater: bool) -> Option<&Music> {
        let when = |on: bool, music| if on { music } else { None };
        when(underwater, self.underwater.as_ref())
            .or_else(|| when(creative, self.creative.as_ref()))
            .or(self.default.as_ref())
    }
}

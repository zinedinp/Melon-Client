//! The options that pick one of a few values, each with the vanilla name it has in
//! `options.txt`.

use super::{ChunkBuilder, CloudStatus, Config, Cycle, ParticleStatus};
use crate::options::Toggle;
use miraculix::cast::Cast;

/// `InactivityFpsLimit`: when the framerate drops while nobody plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InactivityFpsLimit {
    /// Only while the window is minimized.
    Minimized,
    /// Also after a minute without input (30 fps), and ten (10 fps).
    #[default]
    Afk,
}

impl InactivityFpsLimit {
    /// The `options.txt` value.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Minimized => "minimized",
            Self::Afk => "afk",
        }
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Minimized => "options.inactivityFpsLimit.minimized",
            Self::Afk => "options.inactivityFpsLimit.afk",
        }
    }
}

impl Cycle for InactivityFpsLimit {
    const ALL: &'static [Self] = &[Self::Minimized, Self::Afk];
}

/// How finished frames reach the display (Melon's own option). `Auto`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentMode {
    /// FIFO with `VSync` on, else Immediate, else Mailbox.
    #[default]
    Auto,
    /// Waits for vblank, never tears, a queue of frames adds latency.
    Fifo,
    /// Vblank-synced, never tears, the newest finished frame wins.
    Mailbox,
    /// Presents at once: lowest latency, may tear.
    Immediate,
    /// Like FIFO, but at vblank shows the newest finished frame instead of the oldest.
    FifoLatestReady,
}

impl PresentMode {
    /// The `options.txt` value.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fifo => "fifo",
            Self::Mailbox => "mailbox",
            Self::Immediate => "immediate",
            Self::FifoLatestReady => "fifo_latest_ready",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .iter()
            .copied()
            .find(|mode| mode.id() == id)
            .unwrap_or_default()
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "melon.options.presentMode.auto",
            Self::Fifo => "melon.options.presentMode.fifo",
            Self::Mailbox => "melon.options.presentMode.mailbox",
            Self::Immediate => "melon.options.presentMode.immediate",
            Self::FifoLatestReady => "melon.options.presentMode.fifoLatestReady",
        }
    }

    #[must_use]
    pub fn tooltip_key(self) -> &'static str {
        match self {
            Self::Auto => "melon.options.presentMode.auto.tooltip",
            Self::Fifo => "melon.options.presentMode.fifo.tooltip",
            Self::Mailbox => "melon.options.presentMode.mailbox.tooltip",
            Self::Immediate => "melon.options.presentMode.immediate.tooltip",
            Self::FifoLatestReady => "melon.options.presentMode.fifoLatestReady.tooltip",
        }
    }
}

impl Cycle for PresentMode {
    const ALL: &'static [Self] = &[
        Self::Auto,
        Self::Fifo,
        Self::Mailbox,
        Self::Immediate,
        Self::FifoLatestReady,
    ];
}

/// How the world's edges are smoothed (Melon's own option). A shader pack
/// that draws the world brings its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AntiAliasing {
    #[default]
    Off,
    /// One pass over the finished image that softens its edges.
    Fxaa,
    /// Multisampling: the edges of what the world is made of drawn at
    /// several samples for each pixel shown.
    Msaa,
    /// Supersampling: the world drawn at several pixels for each one
    /// shown, and filtered down.
    Ssaa,
    /// Temporal anti-aliasing: the world drawn a part of a pixel aside
    /// each frame, blended with the frames before.
    Taa,
}

impl AntiAliasing {
    /// The `options.txt` value.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Fxaa => "fxaa",
            Self::Msaa => "msaa",
            Self::Ssaa => "ssaa",
            Self::Taa => "taa",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .iter()
            .copied()
            .find(|method| method.id() == id)
            .unwrap_or_default()
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "melon.options.antiAliasing.off",
            Self::Fxaa => "melon.options.antiAliasing.fxaa",
            Self::Msaa => "melon.options.antiAliasing.msaa",
            Self::Ssaa => "melon.options.antiAliasing.ssaa",
            Self::Taa => "melon.options.antiAliasing.taa",
        }
    }

    /// The [`AntiAliasingLevel`]s it has, from least to most; none for a
    /// method without levels.
    #[must_use]
    pub fn levels(self) -> &'static [AntiAliasingLevel] {
        use AntiAliasingLevel::{X2, X4, X8, X16};
        match self {
            Self::Off => &[],
            // How far an edge is followed; how much is kept of the frames
            // before; the samples per pixel along edges, as far as the
            // device goes (the renderer falls to the next lower it takes).
            Self::Fxaa | Self::Taa | Self::Msaa => &[X2, X4, X8],
            // Pixels drawn per pixel shown.
            Self::Ssaa => &[X2, X4, X8, X16],
        }
    }

    /// What F3 calls it.
    #[must_use]
    pub fn debug_name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fxaa => "FXAA",
            Self::Msaa => "MSAA",
            Self::Ssaa => "SSAA",
            Self::Taa => "TAA",
        }
    }

    #[must_use]
    pub fn tooltip_key(self) -> &'static str {
        match self {
            Self::Off => "melon.options.antiAliasing.off.tooltip",
            Self::Fxaa => "melon.options.antiAliasing.fxaa.tooltip",
            Self::Msaa => "melon.options.antiAliasing.msaa.tooltip",
            Self::Ssaa => "melon.options.antiAliasing.ssaa.tooltip",
            Self::Taa => "melon.options.antiAliasing.taa.tooltip",
        }
    }
}

impl Cycle for AntiAliasing {
    const ALL: &'static [Self] = &[Self::Off, Self::Fxaa, Self::Msaa, Self::Ssaa, Self::Taa];
}

/// [`AntiAliasing`]'s level, shown as a multiplier the way vanilla shows
/// its anisotropic filtering ("4x"): the samples per pixel where the method
/// takes samples, and otherwise how much work it puts in (Melon's own
/// option).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum AntiAliasingLevel {
    X2,
    #[default]
    X4,
    X8,
    X16,
}

impl AntiAliasingLevel {
    /// The multiplier: 2, 4, 8 or 16.
    #[must_use]
    pub fn count(self) -> u8 {
        match self {
            Self::X2 => 2,
            Self::X4 => 4,
            Self::X8 => 8,
            Self::X16 => 16,
        }
    }

    /// The `options.txt` value.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::X2 => "2",
            Self::X4 => "4",
            Self::X8 => "8",
            Self::X16 => "16",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .iter()
            .copied()
            .find(|level| level.id() == id)
            .unwrap_or_default()
    }

    /// The level after this one among `levels`, round to the first; itself
    /// when there are none.
    #[must_use]
    pub fn next_of(self, levels: &[Self]) -> Self {
        levels
            .iter()
            .copied()
            .find(|&level| level > self)
            .or_else(|| levels.first().copied())
            .unwrap_or(self)
    }

    /// This level if `levels` has it, else the highest below it, else the
    /// lowest there is; itself when there are none.
    #[must_use]
    pub fn within(self, levels: &[Self]) -> Self {
        levels
            .iter()
            .copied()
            .rfind(|&level| level <= self)
            .or_else(|| levels.first().copied())
            .unwrap_or(self)
    }
}

impl Cycle for AntiAliasingLevel {
    const ALL: &'static [Self] = &[Self::X2, Self::X4, Self::X8, Self::X16];
}

/// The speakers sounds are rendered for (Melon's own option; vanilla
/// leaves this to OpenAL Soft's `alsoft.conf`). `Auto` opens the device
/// with the channels it prefers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpeakerLayout {
    #[default]
    Auto,
    Mono,
    Stereo,
    Quad,
    Surround51,
    Surround71,
}

impl SpeakerLayout {
    /// The `options.txt` value.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Mono => "mono",
            Self::Stereo => "stereo",
            Self::Quad => "quad",
            Self::Surround51 => "surround51",
            Self::Surround71 => "surround71",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .iter()
            .copied()
            .find(|layout| layout.id() == id)
            .unwrap_or_default()
    }

    /// The output channels to ask the device for; `None` for its own.
    #[must_use]
    pub fn channels(self) -> Option<u16> {
        match self {
            Self::Auto => None,
            Self::Mono => Some(1),
            Self::Stereo => Some(2),
            Self::Quad => Some(4),
            Self::Surround51 => Some(6),
            Self::Surround71 => Some(8),
        }
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "melon.options.speakerLayout.auto",
            Self::Mono => "melon.options.speakerLayout.mono",
            Self::Stereo => "melon.options.speakerLayout.stereo",
            Self::Quad => "melon.options.speakerLayout.quad",
            Self::Surround51 => "melon.options.speakerLayout.surround51",
            Self::Surround71 => "melon.options.speakerLayout.surround71",
        }
    }
}

impl Cycle for SpeakerLayout {
    const ALL: &'static [Self] = &[
        Self::Auto,
        Self::Mono,
        Self::Stereo,
        Self::Quad,
        Self::Surround51,
        Self::Surround71,
    ];
}

/// `GraphicsPreset`: sets the "Quality & Performance" options together;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphicsPreset {
    Fast,
    #[default]
    Fancy,
    Fabulous,
    Custom,
}

impl GraphicsPreset {
    /// In slider order.
    pub const ALL: [Self; 4] = [Self::Fast, Self::Fancy, Self::Fabulous, Self::Custom];

    /// The `options.txt` value.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Fancy => "fancy",
            Self::Fabulous => "fabulous",
            Self::Custom => "custom",
        }
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Fast => "options.graphics.fast",
            Self::Fancy => "options.graphics.fancy",
            Self::Fabulous => "options.graphics.fabulous",
            Self::Custom => "options.graphics.custom",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// `GraphicsPreset.apply`, for the options Melon has.
    pub fn apply(self, config: &mut Config) {
        let (render, builder, simulation, smooth, entities, blend, clouds, cloud_range, weather) =
            match self {
                Self::Fast => (
                    8,
                    ChunkBuilder::None,
                    6,
                    false,
                    0.75,
                    1,
                    CloudStatus::Fast,
                    32,
                    5,
                ),
                Self::Fancy => (
                    16,
                    ChunkBuilder::PlayerAffected,
                    12,
                    true,
                    1.0,
                    2,
                    CloudStatus::Fancy,
                    64,
                    10,
                ),
                Self::Fabulous => (
                    32,
                    ChunkBuilder::PlayerAffected,
                    12,
                    true,
                    1.25,
                    2,
                    CloudStatus::Fancy,
                    128,
                    10,
                ),
                Self::Custom => return,
            };
        config.biome_blend = blend;
        config.render_distance = render;
        config.chunk_builder = builder;
        config.simulation_distance = simulation;
        config.toggles.set(Toggle::SmoothLighting, smooth);
        config.toggles.set(Toggle::CutoutLeaves, self != Self::Fast);
        config.toggles.set(Toggle::ImprovedFog, self != Self::Fast);
        config
            .toggles
            .set(Toggle::ImprovedTransparency, self == Self::Fabulous);
        config
            .toggles
            .set(Toggle::EntityShadows, self != Self::Fast);
        config.cull.entity_distance = entities;
        config.clouds = clouds;
        config.cloud_range = cloud_range;
        config.weather_radius = weather;
        config.menu_blur = if self == Self::Fast { 2 } else { 5 };
        config.particles = if self == Self::Fast {
            ParticleStatus::Decreased
        } else {
            ParticleStatus::All
        };
    }
}

/// `AttackIndicatorStatus`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttackIndicator {
    Off,
    #[default]
    Crosshair,
    Hotbar,
}

impl AttackIndicator {
    /// `BY_ID` with `OutOfBoundsStrategy.WRAP`.
    #[must_use]
    pub fn from_id(id: i64) -> Self {
        let len = Self::ALL.len().saturating_as::<i64>();
        Self::ALL[id.rem_euclid(len).saturating_as::<usize>()]
    }

    #[must_use]
    pub fn id(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub fn caption_key(self) -> &'static str {
        match self {
            Self::Off => "options.off",
            Self::Crosshair => "options.attack.crosshair",
            Self::Hotbar => "options.attack.hotbar",
        }
    }
}

impl Cycle for AttackIndicator {
    const ALL: &'static [Self] = &[Self::Off, Self::Crosshair, Self::Hotbar];
}

/// `ChatVisiblity`, by its `options.txt` id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChatVisibility {
    #[default]
    Full = 0,
    /// Commands only: server and client messages, no player chat.
    System = 1,
    Hidden = 2,
}

impl ChatVisibility {
    #[must_use]
    pub fn from_id(id: i64) -> Self {
        match id {
            1 => Self::System,
            2 => Self::Hidden,
            _ => Self::Full,
        }
    }

    /// `ChatVisiblity.getKey`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Full => "options.chat.visibility.full",
            Self::System => "options.chat.visibility.system",
            Self::Hidden => "options.chat.visibility.hidden",
        }
    }
}

impl Cycle for ChatVisibility {
    const ALL: &'static [Self] = &[Self::Full, Self::System, Self::Hidden];
}

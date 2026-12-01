//! Melon's HDR output settings (the HDR screen in Melon Settings). SDR
//! output is vanilla's image; the rest is Melon's own.

use melon_core::cycle::Cycle;

/// A choice with its `options.txt` id and its translation key
/// (`melon.options.hdr.<option>.<id>`), the first value the default.
macro_rules! choice {
    ($(#[$meta:meta])* $name:ident, $option:literal { $($(#[$vmeta:meta])* $variant:ident = $id:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }

        impl $name {
            /// The `options.txt` value.
            pub fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id),+
                }
            }

            pub fn from_id(id: &str) -> Self {
                Self::ALL.iter().copied().find(|v| v.id() == id).unwrap_or_default()
            }

            pub fn key(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!("melon.options.hdr.", $option, ".", $id)),+
                }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::ALL[0]
            }
        }

        impl Cycle for $name {
            const ALL: &'static [Self] = &[$(Self::$variant),+];
        }
    };
}

choice! {
    /// What the swapchain shows.
    HdrOutput, "output" {
        /// Vanilla's 8-bit sRGB, drawn straight into the swapchain.
        Sdr = "sdr",
        /// HDR10 when the OS shows the display in HDR, else scRGB, else SDR.
        Auto = "auto",
        DisplayP3 = "display_p3",
        Hdr10 = "hdr10",
        ScRgb = "scrgb",
        /// Windows' compositor has no HLG: the driver shows it wrongly there.
        Hlg = "hlg",
        /// Linear BT.2020 in 16-bit float, for Wayland compositors with
        /// colour management.
        Bt2020Linear = "bt2020_linear",
        /// AMD `FreeSync` 2: the display's own primaries and range.
        FreeSync2 = "freesync2",
    }
}

choice! {
    /// How the image becomes HDR.
    HdrMode, "mode" {
        /// The SDR image, translated: white at the paper white.
        Light = "light",
        /// The scene rendered in HDR, lights above the paper white.
        Full = "full",
    }
}

choice! {
    /// The swapchain's bit depth.
    OutputDepth, "depth" {
        Auto = "auto",
        Bits10 = "10",
        /// 16-bit float: the driver dithers to the link's depth (12 bits and up).
        Float16 = "16",
    }
}

choice! {
    /// How sRGB colours meet a wider display.
    Gamut, "gamut" {
        /// Each colour as sRGB means it.
        Exact = "exact",
        /// Stretched to the display's primaries.
        Expanded = "expanded",
    }
}

choice! {
    /// How light above the display's peak is brought down (full HDR).
    ToneMapping, "toneMap" {
        Bt2390 = "bt2390",
        /// HDR10+'s curve from each frame's light, applied by Melon.
        Hdr10Plus = "hdr10plus",
        /// HDR10+'s metadata to the display, which maps each frame itself
        /// (Windows, through DXGI); Melon applies it where it can't go.
        Hdr10PlusDisplay = "hdr10plus_display",
        /// The display's reported peak, the display doing nothing more.
        Hgig = "hgig",
        Clip = "clip",
    }
}

choice! {
    /// Light HDR's highlight expansion (BT.2446 Method C).
    Expansion, "expansion" {
        Off = "off",
        Light = "light",
        Strong = "strong",
    }
}

/// SDR white in HDR when the OS gives none: BT.2408's, cd/m².
pub const REFERENCE_WHITE: u32 = 203;
/// The peak when the display gives none, cd/m².
pub const DEFAULT_PEAK: u32 = 1000;

/// The peak slider's stops, cd/m²; 0 is the display's own.
pub const PEAK_STEPS: [u32; 16] = [
    0, 400, 500, 600, 700, 800, 1000, 1200, 1400, 1600, 2000, 2500, 3000, 4000, 6000, 10_000,
];
/// The paper white's range and step, cd/m²; 0 below it is the OS's own.
pub const PAPER_WHITE_RANGE: (u32, u32) = (80, 500);
pub const PAPER_WHITE_STEP: u32 = 10;
/// The UI's brightness against the paper white, percent.
pub const UI_BRIGHTNESS_RANGE: (u32, u32) = (50, 150);
pub const UI_BRIGHTNESS_STEP: u32 = 5;

/// Full HDR's light groups, each in percent of its SDR light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LightGroups {
    pub sky: u32,
    /// The sun, the moon and the stars.
    pub celestial: u32,
    pub block: u32,
    /// Lightning and glowing parts.
    pub glow: u32,
    pub particles: u32,
}

impl Default for LightGroups {
    fn default() -> Self {
        Self {
            sky: 150,
            celestial: 400,
            block: 200,
            glow: 300,
            particles: 150,
        }
    }
}

/// Which files a screenshot of an HDR output writes. With none, the SDR
/// PNG, so a shot is never lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenshotFiles {
    /// HDR10 (PQ, BT.2020, 16-bit), as the display got it.
    pub hdr_png: bool,
    /// Vanilla's 8-bit sRGB.
    pub sdr_png: bool,
    /// Linear half floats, for editing.
    pub exr: bool,
}

impl Default for ScreenshotFiles {
    fn default() -> Self {
        Self {
            hdr_png: true,
            sdr_png: false,
            exr: false,
        }
    }
}

/// A light group's range and step, percent.
pub const GAIN_RANGE: (u32, u32) = (100, 800);
pub const GAIN_STEP: u32 = 25;

/// The HDR screen's settings.
#[derive(Clone, Debug, PartialEq)]
pub struct HdrSettings {
    pub output: HdrOutput,
    pub mode: HdrMode,
    pub depth: OutputDepth,
    /// cd/m², 0 for the display's.
    pub peak: u32,
    /// cd/m², 0 for the OS's SDR white.
    pub paper_white: u32,
    /// Percent of the paper white.
    pub ui_brightness: u32,
    pub gamut: Gamut,
    pub tone_map: ToneMapping,
    pub expansion: Expansion,
    /// Static HDR metadata goes to the display.
    pub metadata: bool,
    /// Full HDR's light groups.
    pub gains: LightGroups,
    /// What a screenshot writes.
    pub screenshots: ScreenshotFiles,
}

impl HdrSettings {
    /// Full HDR on an HDR output: the scene in 16-bit float, which the
    /// renderer settles at start.
    #[must_use]
    pub fn wants_hdr_scene(&self) -> bool {
        self.mode == HdrMode::Full && self.output != HdrOutput::Sdr
    }
}

impl Default for HdrSettings {
    fn default() -> Self {
        Self {
            output: HdrOutput::default(),
            mode: HdrMode::default(),
            depth: OutputDepth::default(),
            peak: 0,
            paper_white: 0,
            ui_brightness: 100,
            gamut: Gamut::default(),
            tone_map: ToneMapping::default(),
            expansion: Expansion::default(),
            metadata: true,
            gains: LightGroups::default(),
            screenshots: ScreenshotFiles::default(),
        }
    }
}

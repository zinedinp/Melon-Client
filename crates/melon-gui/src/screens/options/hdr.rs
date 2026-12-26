//! Melon Settings' HDR group: the output, its brightness and colour, and an
//! info screen with what the display, the OS, the compositor and Vulkan say.

use crate::screen::{ConfigChange, CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::options::value_label;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter};
use crate::widgets::options_list::{OptionEntry, OptionsSubScreen, Section};
use crate::widgets::set::{KeyResult, WidgetSet};
use melon_assets::i18n::Lang;
use melon_core::cycle::Cycle;
use melon_render::hdr::output::Output;
use melon_settings::options::{
    Config, DEFAULT_PEAK, GAIN_RANGE, GAIN_STEP, HdrOutput, LightGroups, OutputDepth,
    PAPER_WHITE_RANGE, PAPER_WHITE_STEP, PEAK_STEPS, REFERENCE_WHITE, UI_BRIGHTNESS_RANGE,
    UI_BRIGHTNESS_STEP,
};
use miraculix::cast::Cast;

pub use super::hdr_status::HdrStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HdrOption {
    Output,
    Mode,
    Depth,
    Peak,
    PaperWhite,
    UiBrightness,
    Gamut,
    ToneMap,
    Expansion,
    Metadata,
    GainSky,
    GainCelestial,
    GainBlock,
    GainGlow,
    GainParticles,
    ShotHdrPng,
    ShotSdrPng,
    ShotExr,
    Calibrate,
    Info,
}

static SECTIONS: [Section<HdrOption>; 6] = [
    Section {
        header: Some("melon.options.hdr.output.header"),
        options: &[HdrOption::Output, HdrOption::Mode, HdrOption::Depth],
    },
    Section {
        header: Some("melon.options.hdr.brightness.header"),
        options: &[
            HdrOption::Peak,
            HdrOption::PaperWhite,
            HdrOption::UiBrightness,
            HdrOption::Calibrate,
        ],
    },
    Section {
        header: Some("melon.options.hdr.color.header"),
        options: &[
            HdrOption::Gamut,
            HdrOption::ToneMap,
            HdrOption::Expansion,
            HdrOption::Metadata,
        ],
    },
    Section {
        header: Some("melon.options.hdr.gains.header"),
        options: &[
            HdrOption::GainSky,
            HdrOption::GainCelestial,
            HdrOption::GainBlock,
            HdrOption::GainGlow,
            HdrOption::GainParticles,
        ],
    },
    Section {
        header: Some("melon.options.hdr.shots.header"),
        options: &[
            HdrOption::ShotHdrPng,
            HdrOption::ShotSdrPng,
            HdrOption::ShotExr,
        ],
    },
    Section {
        header: None,
        options: &[HdrOption::Info],
    },
];

/// Paper white slider steps: 0 is the OS's, then the range.
const PAPER_WHITE_STEPS: u32 = (PAPER_WHITE_RANGE.1 - PAPER_WHITE_RANGE.0) / PAPER_WHITE_STEP + 1;

impl HdrOption {
    /// A light group's percent, for its slider.
    fn gain(self, gains: &LightGroups) -> Option<u32> {
        Some(match self {
            Self::GainSky => gains.sky,
            Self::GainCelestial => gains.celestial,
            Self::GainBlock => gains.block,
            Self::GainGlow => gains.glow,
            Self::GainParticles => gains.particles,
            _ => return None,
        })
    }

    fn gain_mut(self, gains: &mut LightGroups) -> Option<&mut u32> {
        Some(match self {
            Self::GainSky => &mut gains.sky,
            Self::GainCelestial => &mut gains.celestial,
            Self::GainBlock => &mut gains.block,
            Self::GainGlow => &mut gains.glow,
            Self::GainParticles => &mut gains.particles,
            _ => return None,
        })
    }

    fn gain_key(self) -> Option<&'static str> {
        Some(match self {
            Self::GainSky => "melon.options.hdr.gain.sky",
            Self::GainCelestial => "melon.options.hdr.gain.celestial",
            Self::GainBlock => "melon.options.hdr.gain.block",
            Self::GainGlow => "melon.options.hdr.gain.glow",
            Self::GainParticles => "melon.options.hdr.gain.particles",
            _ => return None,
        })
    }
}

fn cd_m2(lang: &Lang, nits: u32) -> String {
    lang.format("melon.options.hdr.nits", &[&nits.to_string()])
}

impl OptionEntry for HdrOption {
    fn slider(self, config: &Config) -> Option<(u32, u32)> {
        let hdr = &config.hdr;
        if let Some(gain) = self.gain(&hdr.gains) {
            return Some((
                (GAIN_RANGE.1 - GAIN_RANGE.0) / GAIN_STEP,
                (gain.clamp(GAIN_RANGE.0, GAIN_RANGE.1) - GAIN_RANGE.0) / GAIN_STEP,
            ));
        }
        Some(match self {
            Self::Peak => (
                PEAK_STEPS.len().wrapping_as::<u32>() - 1,
                PEAK_STEPS
                    .iter()
                    .position(|&p| p >= hdr.peak)
                    .unwrap_or(0)
                    .wrapping_as::<u32>(),
            ),
            Self::PaperWhite => (
                PAPER_WHITE_STEPS,
                if hdr.paper_white == 0 {
                    0
                } else {
                    (hdr.paper_white
                        .clamp(PAPER_WHITE_RANGE.0, PAPER_WHITE_RANGE.1)
                        - PAPER_WHITE_RANGE.0)
                        / PAPER_WHITE_STEP
                        + 1
                },
            ),
            Self::UiBrightness => (
                (UI_BRIGHTNESS_RANGE.1 - UI_BRIGHTNESS_RANGE.0) / UI_BRIGHTNESS_STEP,
                (hdr.ui_brightness
                    .clamp(UI_BRIGHTNESS_RANGE.0, UI_BRIGHTNESS_RANGE.1)
                    - UI_BRIGHTNESS_RANGE.0)
                    / UI_BRIGHTNESS_STEP,
            ),
            _ => return None,
        })
    }

    fn set_step(self, step: u32) -> ConfigChange {
        Box::new(move |config| {
            let hdr = &mut config.hdr;
            if let Some(gain) = self.gain_mut(&mut hdr.gains) {
                *gain = (GAIN_RANGE.0 + step * GAIN_STEP).min(GAIN_RANGE.1);
                return;
            }
            match self {
                Self::Peak => hdr.peak = PEAK_STEPS[(step as usize).min(PEAK_STEPS.len() - 1)],
                Self::PaperWhite => {
                    hdr.paper_white = match step {
                        0 => 0,
                        s => (PAPER_WHITE_RANGE.0 + (s - 1) * PAPER_WHITE_STEP)
                            .min(PAPER_WHITE_RANGE.1),
                    };
                }
                Self::UiBrightness => {
                    hdr.ui_brightness = (UI_BRIGHTNESS_RANGE.0 + step * UI_BRIGHTNESS_STEP)
                        .min(UI_BRIGHTNESS_RANGE.1);
                }
                _ => {}
            }
        })
    }

    fn press(self, _ctx: &ScreenContext) -> ConfigChange {
        Box::new(move |config| {
            let hdr = &mut config.hdr;
            match self {
                Self::Output => hdr.output = hdr.output.next(),
                Self::Mode => hdr.mode = hdr.mode.next(),
                Self::Depth => hdr.depth = hdr.depth.next(),
                Self::Gamut => hdr.gamut = hdr.gamut.next(),
                Self::ToneMap => hdr.tone_map = hdr.tone_map.next(),
                Self::Expansion => hdr.expansion = hdr.expansion.next(),
                Self::Metadata => hdr.metadata = !hdr.metadata,
                Self::ShotHdrPng => hdr.screenshots.hdr_png = !hdr.screenshots.hdr_png,
                Self::ShotSdrPng => hdr.screenshots.sdr_png = !hdr.screenshots.sdr_png,
                Self::ShotExr => hdr.screenshots.exr = !hdr.screenshots.exr,
                _ => {}
            }
        })
    }

    fn open(self, ctx: &ScreenContext) -> Option<ScreenAction> {
        match self {
            Self::Info => Some(ScreenAction::open(HdrInfoScreen::default())),
            Self::Calibrate => Some(ScreenAction::open(
                super::hdr_calibration::HdrCalibrationScreen::new(ctx.config),
            )),
            _ => None,
        }
    }

    fn wide(self) -> bool {
        self == Self::Info
    }

    fn label_in(self, ctx: &ScreenContext) -> String {
        let (hdr, lang, status) = (&ctx.config.hdr, ctx.lang, ctx.hdr);
        // "Auto" says what it came to.
        let auto = |value: String| lang.format("melon.options.hdr.autoIs", &[&value]);
        let value = match self {
            Self::Output if hdr.output == HdrOutput::Auto => status
                .output
                .map(|active| auto(lang.get(output_key(active.output)).to_owned())),
            Self::Output if hdr.output == HdrOutput::Hlg && cfg!(windows) => {
                Some(lang.get("melon.options.hdr.output.hlg.windows").to_owned())
            }
            // The scene's format is settled at start.
            Self::Mode if hdr.wants_hdr_scene() != status.surface.hdr_scene => {
                Some(lang.format("melon.options.hdr.restart", &[lang.get(hdr.mode.key())]))
            }
            Self::Depth if hdr.depth == OutputDepth::Auto => status.output.map(|active| {
                auto(lang.format("melon.options.hdr.bits", &[&active.bits().to_string()]))
            }),
            Self::Peak if hdr.peak == 0 => Some(auto(cd_m2(
                lang,
                status
                    .display
                    .peak()
                    .map_or(DEFAULT_PEAK, |p| p.round().saturating_as::<u32>()),
            ))),
            Self::PaperWhite if hdr.paper_white == 0 => Some(auto(cd_m2(
                lang,
                status
                    .display
                    .sdr_white()
                    .map_or(REFERENCE_WHITE, |w| w.round().saturating_as::<u32>()),
            ))),
            _ => None,
        };
        let caption = match self {
            Self::Output => "melon.options.hdr.output",
            Self::Mode => "melon.options.hdr.mode",
            Self::Depth => "melon.options.hdr.depth",
            Self::Peak => "melon.options.hdr.peak",
            Self::PaperWhite => "melon.options.hdr.paperWhite",
            _ => return self.label(ctx.config, lang),
        };
        value.map_or_else(
            || self.label(ctx.config, lang),
            |v| value_label(lang, caption, &v),
        )
    }

    fn label(self, config: &Config, lang: &Lang) -> String {
        let hdr = &config.hdr;
        if let (Some(key), Some(gain)) = (self.gain_key(), self.gain(&hdr.gains)) {
            return value_label(lang, key, &format!("{gain}%"));
        }
        let auto = || lang.get("melon.options.hdr.auto").to_owned();
        let (caption, value) = match self {
            Self::Output => (
                "melon.options.hdr.output",
                lang.get(hdr.output.key()).to_owned(),
            ),
            Self::Mode => (
                "melon.options.hdr.mode",
                lang.get(hdr.mode.key()).to_owned(),
            ),
            Self::Depth => (
                "melon.options.hdr.depth",
                lang.get(hdr.depth.key()).to_owned(),
            ),
            Self::Peak => (
                "melon.options.hdr.peak",
                if hdr.peak == 0 {
                    auto()
                } else {
                    cd_m2(lang, hdr.peak)
                },
            ),
            Self::PaperWhite => (
                "melon.options.hdr.paperWhite",
                if hdr.paper_white == 0 {
                    auto()
                } else {
                    cd_m2(lang, hdr.paper_white)
                },
            ),
            Self::UiBrightness => (
                "melon.options.hdr.uiBrightness",
                format!("{}%", hdr.ui_brightness),
            ),
            Self::Gamut => (
                "melon.options.hdr.gamut",
                lang.get(hdr.gamut.key()).to_owned(),
            ),
            Self::ToneMap => (
                "melon.options.hdr.toneMap",
                lang.get(hdr.tone_map.key()).to_owned(),
            ),
            Self::Expansion => (
                "melon.options.hdr.expansion",
                lang.get(hdr.expansion.key()).to_owned(),
            ),
            Self::Metadata => (
                "melon.options.hdr.metadata",
                lang.get(if hdr.metadata {
                    "options.on"
                } else {
                    "options.off"
                })
                .to_owned(),
            ),
            Self::Info => return lang.get("melon.options.hdr.info").to_owned(),
            Self::Calibrate => return lang.get("melon.options.hdr.calibrate").to_owned(),
            Self::ShotHdrPng | Self::ShotSdrPng | Self::ShotExr => {
                let (key, on) = match self {
                    Self::ShotHdrPng => ("melon.options.hdr.shot.hdrPng", hdr.screenshots.hdr_png),
                    Self::ShotSdrPng => ("melon.options.hdr.shot.sdrPng", hdr.screenshots.sdr_png),
                    _ => ("melon.options.hdr.shot.exr", hdr.screenshots.exr),
                };
                (
                    key,
                    lang.get(if on { "options.on" } else { "options.off" })
                        .to_owned(),
                )
            }
            _ => return String::new(),
        };
        value_label(lang, caption, &value)
    }

    fn tooltip(self, _config: &Config) -> Option<&'static str> {
        Some(match self {
            Self::Output => "melon.options.hdr.output.tooltip",
            Self::Mode => "melon.options.hdr.mode.tooltip",
            Self::Depth => "melon.options.hdr.depth.tooltip",
            Self::Peak => "melon.options.hdr.peak.tooltip",
            Self::PaperWhite => "melon.options.hdr.paperWhite.tooltip",
            Self::UiBrightness => "melon.options.hdr.uiBrightness.tooltip",
            Self::Gamut => "melon.options.hdr.gamut.tooltip",
            Self::ToneMap => "melon.options.hdr.toneMap.tooltip",
            Self::Expansion => "melon.options.hdr.expansion.tooltip",
            Self::Metadata => "melon.options.hdr.metadata.tooltip",
            Self::Info => "melon.options.hdr.info.tooltip",
            Self::Calibrate => "melon.options.hdr.calibrate.tooltip",
            Self::ShotHdrPng => "melon.options.hdr.shot.hdrPng.tooltip",
            Self::ShotSdrPng => "melon.options.hdr.shot.sdrPng.tooltip",
            Self::ShotExr => "melon.options.hdr.shot.exr.tooltip",
            _ => "melon.options.hdr.gain.tooltip",
        })
    }
}

/// The translation key of the setting that asks for `output`.
fn output_key(output: Output) -> &'static str {
    match output {
        Output::Hdr10(_) => HdrOutput::Hdr10.key(),
        Output::ScRgb => HdrOutput::ScRgb.key(),
        Output::Hlg(_) => HdrOutput::Hlg.key(),
        Output::DisplayP3(_) => HdrOutput::DisplayP3.key(),
        Output::Bt2020Linear => HdrOutput::Bt2020Linear.key(),
        Output::DisplayNative => HdrOutput::FreeSync2.key(),
        _ => HdrOutput::Sdr.key(),
    }
}

/// The HDR screen.
pub(crate) fn hdr_settings_screen(ctx: &ScreenContext) -> OptionsSubScreen<HdrOption> {
    OptionsSubScreen::new("melon.options.hdr.title", &SECTIONS, ctx)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InfoButton {
    Requery,
    Done,
}

/// What the display, OS, compositor and Vulkan say, with a re-query.
pub(crate) struct HdrInfoScreen {
    widgets: WidgetSet<InfoButton>,
    layout: HeaderFooter,
    width: f32,
}

impl Default for HdrInfoScreen {
    fn default() -> Self {
        Self {
            widgets: WidgetSet::new()
                .with_button(
                    InfoButton::Requery,
                    Button::sized("melon.options.hdr.requery", BUTTON_W, BUTTON_H),
                )
                .with_button(
                    InfoButton::Done,
                    Button::sized("gui.done", BUTTON_W, BUTTON_H),
                ),
            layout: HeaderFooter::DEFAULT,
            width: 0.0,
        }
    }
}

impl HdrInfoScreen {
    fn act(button: InfoButton, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match button {
            InfoButton::Requery => ScreenAction::RequeryDisplay,
            InfoButton::Done => ScreenAction::Back,
        }
    }
}

impl Screen for HdrInfoScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let y = self.layout.footer_button_y(height);
        self.widgets
            .centered_row(&[InfoButton::Requery, InfoButton::Done], width, y, 8.0);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        self.widgets
            .click(x, y)
            .map_or(ScreenAction::None, |b| Self::act(b, ctx))
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(b) => Self::act(b, ctx),
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        ui.title(
            ctx.lang.get("melon.options.hdr.info.title"),
            self.layout.title_y(),
        );
        let left = (self.width / 2.0 - 160.0).max(8.0).floor();
        let mut y = self.layout.top() + 4.0;
        for (line, color) in info_lines(ctx.hdr, ctx.lang) {
            ui.text(&line, left, y, color);
            y += LINE_HEIGHT + 2.0;
        }
        self.widgets.draw(ui);
    }
}

const WHITE: [f32; 4] = [1.0; 4];
const GREY: [f32; 4] = [0.63, 0.63, 0.63, 1.0];

/// What the OS says of HDR on the display: on or off, SDR white, bits.
fn os_line(d: &melon_base::display::DisplayInfo, lang: &Lang) -> String {
    let unknown = || lang.get("melon.options.hdr.info.unknown").to_owned();
    match d.os {
        Some(os) => lang.format(
            "melon.options.hdr.info.os",
            &[
                lang.get(if os.advanced.enabled() {
                    "options.on"
                } else {
                    "options.off"
                }),
                &os.sdr_white.map_or_else(unknown, |v| format!("{v:.0}")),
                &os.bits_per_channel.to_string(),
            ],
        ),
        None => lang.format(
            "melon.options.hdr.info.os",
            &[&unknown(), &unknown(), &unknown()],
        ),
    }
}

/// What the display's EDID says it can: transfers, gamuts, dynamic HDR, bits.
fn edid_line(d: &melon_base::display::DisplayInfo, lang: &Lang) -> Option<String> {
    let e = d.edid.as_ref()?;
    let mut can: Vec<&str> = Vec::new();
    if let Some(h) = e.hdr {
        if h.eotfs.pq() {
            can.push("PQ");
        }
        if h.eotfs.hlg() {
            can.push("HLG");
        }
    }
    for (has, name) in [
        (e.colorimetry.bt2020_rgb, "BT.2020"),
        (e.colorimetry.dci_p3, "DCI-P3"),
        (e.hdr10_plus, "HDR10+"),
        (e.dolby_vision, "Dolby Vision"),
    ] {
        if has {
            can.push(name);
        }
    }
    let bits = e.bits_per_color.map_or_else(
        || lang.get("melon.options.hdr.info.unknown").to_owned(),
        |b| b.to_string(),
    );
    Some(lang.format("melon.options.hdr.info.edid", &[&can.join(", "), &bits]))
}

/// The info screen's lines: what is known, unknowns said as such.
fn info_lines(status: &HdrStatus, lang: &Lang) -> Vec<(String, [f32; 4])> {
    let on_off = |v: bool| {
        lang.get(if v { "options.on" } else { "options.off" })
            .to_owned()
    };
    let unknown = || lang.get("melon.options.hdr.info.unknown").to_owned();
    let nits = |v: f64| format!("{v:.0}");
    let d = &status.display;
    let mut lines = vec![(
        lang.format(
            "melon.options.hdr.info.monitor",
            &[d.name.as_deref().unwrap_or("?"), &d.compositor.label()],
        ),
        WHITE,
    )];
    lines.push((os_line(d, lang), WHITE));
    let (min, full) = d.output.map_or((None, None), |o| {
        (Some(o.mastering.min_luminance), Some(o.max_full_frame))
    });
    lines.push((
        lang.format(
            "melon.options.hdr.info.luminance",
            &[
                &d.peak().map_or_else(unknown, nits),
                &full.map_or_else(unknown, nits),
                &min.map_or_else(unknown, |m| format!("{m:.3}")),
                &d.display_hdr_hint().map_or_else(unknown, |t| t.to_string()),
            ],
        ),
        WHITE,
    ));
    if let Some(c) = &d.compositor_color {
        lines.push((
            lang.format(
                "melon.options.hdr.info.compositorColor",
                &[
                    &c.transfer
                        .map_or_else(unknown, melon_base::display::Transfer::label),
                    &c.reference_white.map_or_else(unknown, nits),
                    &c.target.map_or_else(unknown, |t| nits(t.max_luminance)),
                ],
            ),
            WHITE,
        ));
    }
    if let Some(edid) = edid_line(d, lang) {
        lines.push((edid, WHITE));
    }
    let s = &status.surface;
    if let Some(e) = s.extensions {
        lines.push((
            lang.format(
                "melon.options.hdr.info.vulkan",
                &[&on_off(e.color_spaces), &on_off(e.hdr_metadata)],
            ),
            WHITE,
        ));
    }
    if let Some(dimming) = s.local_dimming {
        lines.push((
            lang.format("melon.options.hdr.info.freesync", &[&on_off(dimming)]),
            WHITE,
        ));
    }
    let spaces: Vec<&str> = s.color_spaces_offered().iter().map(|c| c.name()).collect();
    lines.push((
        lang.format("melon.options.hdr.info.offered", &[&spaces.join(", ")]),
        GREY,
    ));
    lines.push((
        lang.get(if s.hdr_scene {
            "melon.options.hdr.info.scene.full"
        } else {
            "melon.options.hdr.info.scene.sdr"
        })
        .to_owned(),
        WHITE,
    ));
    if status.output.is_some_and(|o| o.dynamic_hdr) {
        lines.push((lang.get("melon.options.hdr.info.dxgi.on").to_owned(), WHITE));
    } else if let Some(why) = &status.dynamic_hdr_error {
        lines.push((lang.format("melon.options.hdr.info.dxgi.off", &[why]), GREY));
    }
    lines.push((
        status.output.map_or_else(
            || lang.format("melon.options.hdr.info.active", &[&unknown(), &unknown()]),
            |active| {
                lang.format(
                    "melon.options.hdr.info.active",
                    &[&active.format_name(), active.color_space_name()],
                )
            },
        ),
        WHITE,
    ));
    lines
}

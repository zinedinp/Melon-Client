//! Pieces the social and report screens share: sprites, image buttons, tooltips after a
//! delay, styled text.

use std::time::{Duration, Instant};

use melon_assets::assets::Assets;
use melon_render::Resources;

use crate::screens::social::feed::SkinRef;
use crate::sprite::GuiSprite;
use crate::text::font::Font;
use crate::text::{Format, Formats, StyledText, TextPaint, TextStyle};
use crate::widgets::{Rect, Ui};

/// `WidgetSprites`: enabled, disabled, highlighted.
#[derive(Clone, Copy)]
pub struct WidgetSprites {
    pub enabled: GuiSprite,
    pub disabled: GuiSprite,
    pub highlighted: GuiSprite,
}

impl WidgetSprites {
    /// `get(enabled, focused)`.
    #[must_use]
    pub fn get(&self, enabled: bool, highlighted: bool) -> GuiSprite {
        if !enabled {
            self.disabled
        } else if highlighted {
            self.highlighted
        } else {
            self.enabled
        }
    }
}

/// The sprites of the social interactions and report screens.
pub struct SocialSprites {
    /// `social_interactions/background`.
    pub background: GuiSprite,
    /// `icon/search`.
    pub search: GuiSprite,
    /// `PlayerEntry.REPORT_BUTTON_SPRITES`.
    pub report: WidgetSprites,
    /// `MUTE_BUTTON_SPRITES`: no disabled sprite of their own.
    pub mute: WidgetSprites,
    pub unmute: WidgetSprites,
    /// `icon/draft_report`.
    pub draft_report: GuiSprite,
    /// `icon/checkmark`.
    pub checkmark: GuiSprite,
    /// `icon/chat_modified`.
    pub chat_modified: GuiSprite,
}

impl SocialSprites {
    /// Every sprite, uploaded.
    ///
    /// # Errors
    ///
    /// When one is missing from the packs or can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let mut sprite = |name: &str| {
            GuiSprite::load(
                renderer,
                assets,
                &format!("minecraft:gui/sprites/{name}.png"),
            )
        };
        let report = WidgetSprites {
            enabled: sprite("social_interactions/report_button")?,
            disabled: sprite("social_interactions/report_button_disabled")?,
            highlighted: sprite("social_interactions/report_button_highlighted")?,
        };
        let mute = sprite("social_interactions/mute_button")?;
        let unmute = sprite("social_interactions/unmute_button")?;
        Ok(Self {
            background: sprite("social_interactions/background")?,
            search: sprite("icon/search")?,
            report,
            mute: WidgetSprites {
                enabled: mute,
                disabled: mute,
                highlighted: sprite("social_interactions/mute_button_highlighted")?,
            },
            unmute: WidgetSprites {
                enabled: unmute,
                disabled: unmute,
                highlighted: sprite("social_interactions/unmute_button_highlighted")?,
            },
            draft_report: sprite("icon/draft_report")?,
            checkmark: sprite("icon/checkmark")?,
            chat_modified: sprite("icon/chat_modified")?,
        })
    }
}

/// `PlayerEntry.TOOLTIP_DELAY`.
pub(crate) const TOOLTIP_DELAY: Duration = Duration::from_millis(500);

/// `WidgetTooltipHolder`'s delay: which widget the mouse rests on, since when.
#[derive(Debug)]
pub(crate) struct TooltipDelay<K> {
    hovered: Option<(K, Instant)>,
}

impl<K> Default for TooltipDelay<K> {
    fn default() -> Self {
        Self { hovered: None }
    }
}

impl<K: PartialEq + Copy> TooltipDelay<K> {
    /// The mouse is now over `hovered`.
    pub(crate) fn hover(&mut self, hovered: Option<K>) {
        match (hovered, &self.hovered) {
            (Some(key), Some((old, _))) if *old == key => {}
            (Some(key), _) => self.hovered = Some((key, Instant::now())),
            (None, _) => self.hovered = None,
        }
    }

    /// The widget whose tooltip is due.
    pub(crate) fn due(&self, delay: Duration) -> Option<K> {
        self.hovered
            .filter(|(_, since)| since.elapsed() >= delay)
            .map(|(key, _)| key)
    }
}

/// A style with these formats on.
pub(crate) fn formatted(formats: &[Format]) -> TextStyle {
    let mut set = Formats::default();
    for &format in formats {
        set.set(format, true);
    }
    TextStyle {
        formats: set,
        ..TextStyle::default()
    }
}

/// `text` in one style.
pub(crate) fn styled(text: &str, style: &TextStyle) -> StyledText {
    let mut out = StyledText::default();
    out.push(text, style);
    out
}

/// `Component.withStyle(BOLD)` of a translation.
pub(crate) fn bold(text: &str) -> StyledText {
    styled(text, &formatted(&[Format::Bold]))
}

/// Styled text drawn in `color`, alpha included.
pub(crate) fn draw_styled(ui: &mut Ui, text: &StyledText, x: f32, y: f32, color: [f32; 4]) -> f32 {
    let paint = TextPaint {
        color: [color[0], color[1], color[2]],
        alpha: color[3],
        ..TextPaint::new(&ui.assets.font, &ui.assets.font_textures, ui.assets.white)
    };
    crate::text::draw(ui.draw_list, &paint, text, x, y)
}

/// `GuiGraphics.centeredText` for styled text.
pub(crate) fn draw_centered(ui: &mut Ui, text: &StyledText, center: f32, y: f32, color: [f32; 4]) {
    let width = crate::text::width(&ui.assets.font, text);
    draw_styled(ui, text, center - (width / 2.0).floor(), y, color);
}

/// `Font.substrByWidth(text, maxWidth - width(ELLIPSIS))` plus the ellipsis, when
/// `text` is wider than `max_width`; `None` when it fits.
pub(crate) fn substr_by_width(
    font: &Font,
    text: &StyledText,
    max_width: f32,
) -> Option<StyledText> {
    if crate::text::width(font, text) <= max_width {
        return None;
    }
    let budget = max_width - font.text_width("...");
    let mut out = StyledText::default();
    let mut used = 0.0;
    'spans: for span in &text.spans {
        let face = span.style.font.as_deref();
        let bold = span.style.formats.on(Format::Bold);
        let mut taken = String::new();
        for c in span.text.chars() {
            let advance = font.styled_advance_in(face, c, bold);
            if used + advance > budget {
                out.push(&taken, &span.style);
                break 'spans;
            }
            used += advance;
            taken.push(c);
        }
        out.push(&taken, &span.style);
    }
    out.push("...", &TextStyle::default());
    Some(out)
}

/// `GuiGraphics.outline`.
pub(crate) fn outline(ui: &mut Ui, rect: Rect, color: [f32; 4]) {
    ui.fill(Rect::new(rect.x, rect.y, rect.w, 1.0), color);
    ui.fill(Rect::new(rect.x, rect.bottom() - 1.0, rect.w, 1.0), color);
    ui.fill(Rect::new(rect.x, rect.y + 1.0, 1.0, rect.h - 2.0), color);
    ui.fill(
        Rect::new(rect.right() - 1.0, rect.y + 1.0, 1.0, rect.h - 2.0),
        color,
    );
}

/// A skin's front, flat: per part its place in a 16x32 figure, its size, and where its
/// base and overlay faces are in the 64x64 texture.
type Part = ([f32; 2], [f32; 2], [f32; 2], [f32; 2]);

/// The figure's parts; arms are 3 wide on a slim skin.
fn skin_parts(slim: bool) -> [Part; 6] {
    let arm = if slim { 3.0 } else { 4.0 };
    [
        ([4.0, 0.0], [8.0, 8.0], [8.0, 8.0], [40.0, 8.0]),
        ([4.0, 8.0], [8.0, 12.0], [20.0, 20.0], [20.0, 36.0]),
        ([4.0 - arm, 8.0], [arm, 12.0], [44.0, 20.0], [44.0, 36.0]),
        ([12.0, 8.0], [arm, 12.0], [36.0, 52.0], [52.0, 52.0]),
        ([4.0, 20.0], [4.0, 12.0], [4.0, 20.0], [4.0, 36.0]),
        ([8.0, 20.0], [4.0, 12.0], [20.0, 52.0], [4.0, 52.0]),
    ]
}

/// `PlayerSkinWidget`, flat: the skin's front with its overlay, centred in `area`.
///
/// Vanilla turns a 3D player model with the mouse; Melon draws the front as a picture.
pub(crate) fn draw_flat_skin(ui: &mut Ui, skin: SkinRef, area: Rect) {
    /// GUI pixels per skin pixel: the model's height, `0.97 * height / 2.125` per block.
    const SCALE: f32 = 3.5;
    draw_flat_skin_scaled(ui, skin, area, SCALE);
}

/// [`draw_flat_skin`] at `scale` GUI pixels per skin pixel.
pub(crate) fn draw_flat_skin_scaled(ui: &mut Ui, skin: SkinRef, area: Rect, scale: f32) {
    let left = area.x + ((area.w - 16.0 * scale) / 2.0).floor();
    let top = area.y + ((area.h - 32.0 * scale) / 2.0).floor();
    for layer in 0..2 {
        for ([x, y], [w, h], base, overlay) in skin_parts(skin.slim) {
            let [u, v] = if layer == 0 { base } else { overlay };
            let rect = [left + x * scale, top + y * scale, w * scale, h * scale];
            let uv = [u / 64.0, v / 64.0, (u + w) / 64.0, (v + h) / 64.0];
            ui.draw_list.push_rect(skin.texture, rect, uv, [1.0; 4]);
        }
    }
}

/// `-6250336`: the gray of loading dots and dividers.
pub(crate) const DIM_GRAY: [f32; 4] = melon_core::math::argb(0xFFA0_A0A0);

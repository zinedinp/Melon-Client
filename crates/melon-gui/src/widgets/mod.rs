//! What every widget shares.

pub mod bundle;
pub mod button;
pub mod checkbox;
pub(crate) mod cycle;
pub mod dialog;
pub mod edit_box;
pub mod layout;
pub mod multiline_edit;
pub mod options_list;
pub mod pad_hints;
pub mod pad_keyboard;
pub mod progress_bar;
pub mod row_icon;
pub mod scroll_list;
pub mod set;
pub mod slider;
pub mod tab_bar;
pub mod text_input;
pub mod tooltip;

use crate::assets::GuiAssets;
use crate::screen::CursorKind;
use crate::text::font::Font;
use melon_assets::i18n::Lang;
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::DrawList;

/// A widget's area in GUI pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    #[must_use]
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// `AbstractWidget.isMouseOver`: the right and bottom edges are outside.
    #[must_use]
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    #[must_use]
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    #[must_use]
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

/// A widget's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Label {
    Key(&'static str),
    Text(String),
}

impl Label {
    /// The text in the current language.
    #[must_use]
    pub fn resolve<'a>(&'a self, lang: &'a Lang) -> &'a str {
        match self {
            Label::Key(key) => lang.get(key),
            Label::Text(text) => text,
        }
    }
}

impl Default for Label {
    fn default() -> Self {
        Label::Text(String::new())
    }
}

/// A `&'static str` is a translation key: widgets name their text by key.
impl From<&'static str> for Label {
    fn from(key: &'static str) -> Self {
        Label::Key(key)
    }
}

impl From<String> for Label {
    fn from(text: String) -> Self {
        Label::Text(text)
    }
}

/// The painter screens and widgets draw with.
pub struct Ui<'a> {
    pub draw_list: &'a mut DrawList,
    pub assets: &'a GuiAssets,
    pub lang: &'a Lang,
    /// The GUI's size in GUI pixels.
    pub width: f32,
    pub height: f32,
    /// What draws items, in a world (whose icons are prepared for the
    /// stacks a screen shows, `Screen::visit_stacks`); `None` in the menus.
    pub items: Option<crate::hud::item_slot::ItemPainter<'a>>,
    /// Where the widgets drawn say what a controller can go to
    /// ([`crate::nav::MenuNav`]); `None` draws only.
    pub targets: Option<&'a mut Vec<crate::nav::Target>>,
    /// What [`Self::clip`] clips to now.
    clip: Option<Rect>,
}

impl<'a> Ui<'a> {
    pub fn new(
        draw_list: &'a mut DrawList,
        assets: &'a GuiAssets,
        lang: &'a Lang,
        size: (f32, f32),
    ) -> Self {
        Self {
            draw_list,
            assets,
            lang,
            width: size.0,
            height: size.1,
            items: None,
            targets: None,
            clip: None,
        }
    }

    /// With the widgets drawn listed in `targets`, for a controller to go to.
    #[must_use]
    pub fn with_targets(mut self, targets: &'a mut Vec<crate::nav::Target>) -> Self {
        self.targets = Some(targets);
        self
    }

    /// A widget drawn at `rect` that takes clicks: a controller can go to it, and it
    /// is outlined while the controller's pointer is on it.
    pub fn target(&mut self, rect: Rect) {
        self.push_target(rect, None, false);
    }

    /// [`Self::target`] for a text field: the confirm button on it brings up the
    /// controller's keyboard.
    pub fn text_target(&mut self, rect: Rect) {
        self.push_target(rect, None, false);
        if let Some(target) = self.targets.as_mut().and_then(|targets| targets.last_mut())
            && target.full == rect
        {
            target.text = true;
        }
    }

    /// [`Self::target`] for a widget that shows the pointer on it itself.
    pub(crate) fn hover_target(&mut self, rect: Rect) {
        self.push_target(rect, None, true);
    }

    /// [`Self::hover_target`] for a tab of a tab bar, `selected` or not.
    pub(crate) fn tab_target(&mut self, rect: Rect, selected: bool) {
        self.push_target(rect, None, true);
        if let Some(target) = self.targets.as_mut().and_then(|targets| targets.last_mut())
            && target.full == rect
        {
            target.tab = Some(selected);
        }
    }

    /// [`Self::hover_target`] for a slider, whose handle left and right drag.
    pub(crate) fn slide_target(&mut self, rect: Rect, slide: crate::nav::Slide) {
        self.push_target(rect, Some(slide), true);
    }

    fn push_target(&mut self, full: Rect, slide: Option<crate::nav::Slide>, shows_hover: bool) {
        let Some(targets) = &mut self.targets else {
            return;
        };
        let rect = match self.clip {
            Some(clip) => {
                let (x, y) = (full.x.max(clip.x), full.y.max(clip.y));
                let right = full.right().min(clip.right());
                let bottom = full.bottom().min(clip.bottom());
                Rect::new(x, y, right - x, bottom - y)
            }
            None => full,
        };
        if rect.w > 0.0 && rect.h > 0.0 {
            targets.push(crate::nav::Target {
                rect,
                full,
                area: self.clip,
                slide,
                shows_hover,
                tab: None,
                text: false,
            });
        }
    }

    /// With items drawn by `painter`.
    #[must_use]
    pub fn with_items(mut self, painter: crate::hud::item_slot::ItemPainter<'a>) -> Self {
        self.items = Some(painter);
        self
    }

    #[must_use]
    pub fn font(&self) -> &'a Font {
        &self.assets.font
    }

    #[must_use]
    pub fn pages(&self) -> &'a [TextureId] {
        &self.assets.font_textures
    }

    /// The text for a translation key.
    #[must_use]
    pub fn tr(&self, key: &'static str) -> &'a str {
        self.lang.get(key)
    }

    #[must_use]
    pub fn text_width(&self, text: &str) -> f32 {
        self.assets.font.text_width(text)
    }

    /// Text with the drop shadow, top-left at `(x, y)`. Returns its width.
    pub fn text(&mut self, text: &str, x: f32, y: f32, color: [f32; 4]) -> f32 {
        self.assets.font.push_text(
            self.draw_list,
            &self.assets.font_textures,
            text,
            x,
            y,
            color,
        )
    }

    /// `text` cut with `...` so its width is at most `max_w`.
    pub(crate) fn ellipsize(&self, text: &str, max_w: f32) -> String {
        if self.text_width(text) <= max_w {
            return text.to_owned();
        }
        let dots = "...";
        let dw = self.text_width(dots);
        if max_w <= dw {
            return dots.to_owned();
        }
        let mut out = String::new();
        for c in text.chars() {
            let next = format!("{out}{c}");
            if self.text_width(&next) + dw > max_w {
                break;
            }
            out.push(c);
        }
        out.push_str(dots);
        out
    }

    /// The width of styled text: bold glyphs are a pixel wider.
    pub(crate) fn styled_width(&self, text: &crate::text::StyledText) -> f32 {
        crate::text::width(&self.assets.font, text)
    }

    /// A list's section header, as vanilla's `OptionsList.HeaderEntry` draws it.
    pub(crate) fn section_header(&mut self, text: &str, y: f32) {
        let style = crate::text::TextStyle {
            formats: melon_assets::text::Formats::default()
                .with(melon_assets::text::Format::Bold)
                .with(melon_assets::text::Format::Underlined),
            ..Default::default()
        };
        let mut styled = crate::text::StyledText::default();
        styled.push(text, &style);
        let padded = self.styled_width(&styled) + 8.0;
        let x = (self.width / 2.0).floor() - (padded / 2.0).floor() + 4.0;
        self.styled(&styled, x, y, crate::text::colors::WHITE);
    }

    /// `GuiGraphics.centeredText`: centred on `center_x`, on whole pixels.
    pub(crate) fn centered(&mut self, text: &str, center_x: f32, y: f32, color: [f32; 4]) {
        self.assets.font.push_centered(
            self.draw_list,
            &self.assets.font_textures,
            text,
            center_x,
            y,
            color,
        );
    }

    /// A white title centred across the screen.
    pub fn title(&mut self, text: &str, y: f32) {
        self.title_colored(text, y, [1.0; 4]);
    }

    /// A line centred across the screen.
    pub(crate) fn title_colored(&mut self, text: &str, y: f32, color: [f32; 4]) {
        let center = self.width / 2.0;
        self.centered(text, center, y, color);
    }

    /// A widget's `Tooltip`.
    pub(crate) fn widget_tooltip(&mut self, text: &str, mouse: (f32, f32), widget: Rect) {
        let lines: Vec<_> = self
            .assets
            .font
            .wrap(text, tooltip::MAX_WIDTH)
            .into_iter()
            .map(|line| crate::text::StyledText::plain(&line))
            .collect();
        let paint = self.paint(crate::text::colors::WHITE);
        let at = tooltip::by_widget(
            mouse,
            widget,
            tooltip::size(&paint, &lines),
            (self.width, self.height),
        );
        tooltip::draw(
            self.draw_list,
            self.assets.tooltip.as_ref(),
            &paint,
            &lines,
            at,
        );
    }

    /// [`Self::widget_tooltip`] for styled text, wrapped at `Tooltip.MAX_WIDTH`.
    pub(crate) fn widget_tooltip_styled(
        &mut self,
        text: &crate::text::StyledText,
        mouse: (f32, f32),
        widget: Rect,
    ) {
        let lines = self.wrap_styled(text, tooltip::MAX_WIDTH);
        let paint = self.paint(crate::text::colors::WHITE);
        let at = tooltip::by_widget(
            mouse,
            widget,
            tooltip::size(&paint, &lines),
            (self.width, self.height),
        );
        tooltip::draw(
            self.draw_list,
            self.assets.tooltip.as_ref(),
            &paint,
            &lines,
            at,
        );
    }

    fn paint(&self, color: [f32; 3]) -> crate::text::TextPaint<'a> {
        crate::text::TextPaint {
            color,
            ..crate::text::TextPaint::new(
                &self.assets.font,
                &self.assets.font_textures,
                self.assets.white,
            )
        }
    }

    /// Styled text, the runs without their own colour in `color`.
    pub fn styled(
        &mut self,
        text: &crate::text::StyledText,
        x: f32,
        y: f32,
        color: [f32; 3],
    ) -> f32 {
        let paint = self.paint(color);
        crate::text::draw(self.draw_list, &paint, text, x, y)
    }

    /// `Font.split`: styled text broken into lines at most `max_width` wide.
    pub(crate) fn wrap_styled(
        &self,
        text: &crate::text::StyledText,
        max_width: f32,
    ) -> Vec<crate::text::StyledText> {
        crate::text::wrap(&self.assets.font, text, max_width)
    }

    /// `GuiGraphics.setTooltipForNextFrame` with lines.
    pub(crate) fn mouse_tooltip(&mut self, lines: &[crate::text::StyledText], mouse: (f32, f32)) {
        let paint = self.paint(crate::text::colors::WHITE);
        let at = tooltip::beside_mouse(
            mouse,
            tooltip::size(&paint, lines),
            (self.width, self.height),
        );
        tooltip::draw(
            self.draw_list,
            self.assets.tooltip.as_ref(),
            &paint,
            lines,
            at,
        );
    }

    /// [`Self::mouse_tooltip`] with a picture above the lines.
    pub(crate) fn mouse_tooltip_image(
        &mut self,
        lines: &[crate::text::StyledText],
        image: Option<tooltip::TooltipImage>,
        mouse: (f32, f32),
    ) {
        let paint = self.paint(crate::text::colors::WHITE);
        let at = tooltip::beside_mouse(
            mouse,
            tooltip::size_with_image(&paint, lines, image),
            (self.width, self.height),
        );
        tooltip::draw_with_image(
            self.draw_list,
            self.assets.tooltip.as_ref(),
            &paint,
            lines,
            image,
            at,
        );
    }

    /// A sprite over a rectangle, scaled as its `.mcmeta` says.
    pub fn sprite(&mut self, sprite: impl Into<crate::sprite::GuiSprite>, rect: Rect) {
        sprite
            .into()
            .draw(self.draw_list, rect.x, rect.y, rect.w, rect.h);
    }

    /// `Screen.extractBackground`: the dimmed menu background.
    pub(crate) fn menu_background(&mut self) {
        crate::background::push_menu_overlay(
            self.draw_list,
            self.assets.white,
            self.width,
            self.height,
        );
    }

    /// `AbstractScrollArea.extractListBackground`/`extractListSeparators`
    pub(crate) fn list_background(&mut self, top: f32, bottom: f32) {
        crate::background::push_list_background(
            self.draw_list,
            self.assets,
            top,
            bottom,
            self.width,
        );
    }

    /// A solid colour over a rectangle.
    pub fn fill(&mut self, rect: Rect, color: [f32; 4]) {
        self.draw_list.push_rect(
            self.assets.white,
            [rect.x, rect.y, rect.w, rect.h],
            [0.0, 0.0, 1.0, 1.0],
            color,
        );
    }

    /// Clips what follows to `rect`, until `Ui::unclip`.
    pub fn clip(&mut self, rect: Rect) {
        self.clip = Some(rect);
        self.draw_list
            .set_scissor(Some([rect.x, rect.y, rect.w, rect.h]));
    }

    pub(crate) fn unclip(&mut self) {
        self.clip = None;
        self.draw_list.set_scissor(None);
    }
}

/// A widget a screen lays out, hovers, draws and asks for its cursor.
pub trait Widget {
    fn rect(&self) -> Rect;
    fn set_position(&mut self, x: f32, y: f32);
    fn update_hover(&mut self, x: f32, y: f32);
    /// The cursor this widget asks for at the last hover position, if any.
    fn cursor(&self) -> Option<CursorKind>;
    fn draw(&self, ui: &mut Ui);

    /// Gains or loses the screen's keyboard focus.
    fn set_focused(&mut self, _focused: bool) {}

    fn contains(&self, x: f32, y: f32) -> bool {
        self.rect().contains(x, y)
    }
}

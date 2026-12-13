//! `PopupScreen` (its `Builder`) and `RealmsPopups`: a box over the screen below with a bold
//! title, an optional picture, messages and a row of buttons.

use miraculix::cast::Cast;

use super::screen::COLOR_RED;
use super::text::{RealmsText, bold, colored, key_component};
use super::texture;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::{self, StyledText};
use crate::widgets::button::Button;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Label, Rect, Ui};

/// `PopupScreen.SPACING`.
const SPACING: f32 = 12.0;
/// `PopupScreen.BG_BORDER_WITH_SPACING`.
const BORDER: f32 = 18.0;
/// `PopupScreen.BUTTON_SPACING`.
const BUTTON_SPACING: f32 = 6.0;
/// `PopupScreen.IMAGE_SIZE_X`, `IMAGE_SIZE_Y`.
const IMAGE_W: f32 = 130.0;
const IMAGE_H: f32 = 64.0;
/// `PopupScreen.POPUP_DEFAULT_WIDTH`.
pub const DEFAULT_WIDTH: f32 = 250.0;
/// `Button.DEFAULT_WIDTH`: `buildButtonRow`'s widest button.
const MAX_BUTTON_W: f32 = 150.0;
/// `RealmsPopups.COLOR_INFO` (8226750).
const COLOR_INFO: u32 = 0x7D_87BE;

/// What a popup button does.
pub enum PopupAction {
    /// `PopupScreen::onClose`: the popup's close action, then back to the screen below.
    Close,
    /// Its own action; `Back` returns to the screen below without the close action.
    Run(Box<dyn FnMut(&ScreenContext) -> ScreenAction>),
}

/// `PopupScreen.Builder`.
pub struct PopupBuilder {
    title: RealmsText,
    width: f32,
    image: Option<String>,
    messages: Vec<RealmsText>,
    buttons: Vec<(Label, PopupAction)>,
    on_close: Option<Box<dyn FnMut()>>,
}

impl PopupBuilder {
    /// `new PopupScreen.Builder(backgroundScreen, title)`: the popup shows over the screen
    /// below it.
    #[must_use]
    pub fn new(title: impl Into<RealmsText>) -> Self {
        Self {
            title: title.into(),
            width: DEFAULT_WIDTH,
            image: None,
            messages: Vec::new(),
            buttons: Vec::new(),
            on_close: None,
        }
    }

    /// `setWidth`: the box's width, borders included.
    #[must_use]
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// `setImage`: a texture, `namespace:path` (`textures/...png`), shown 130x64.
    #[must_use]
    pub fn image(mut self, id: impl Into<String>) -> Self {
        self.image = Some(id.into());
        self
    }

    /// `addMessage`.
    #[must_use]
    pub fn message(mut self, message: impl Into<RealmsText>) -> Self {
        self.messages.push(message.into());
        self
    }

    /// `addButton(message, action)`.
    #[must_use]
    pub fn button(
        mut self,
        label: impl Into<Label>,
        action: impl FnMut(&ScreenContext) -> ScreenAction + 'static,
    ) -> Self {
        self.buttons
            .push((label.into(), PopupAction::Run(Box::new(action))));
        self
    }

    /// `addButton(message, PopupScreen::onClose)`.
    #[must_use]
    pub fn close_button(mut self, label: impl Into<Label>) -> Self {
        self.buttons.push((label.into(), PopupAction::Close));
        self
    }

    /// `onClose`: run when the popup closes (Escape, or a [`PopupAction::Close`] button).
    #[must_use]
    pub fn on_close(mut self, on_close: impl FnMut() + 'static) -> Self {
        self.on_close = Some(Box::new(on_close));
        self
    }

    /// `build()`. Vanilla refuses a popup without buttons; this one gets an OK that closes it.
    #[must_use]
    pub fn build(mut self) -> PopupScreen {
        if self.buttons.is_empty() {
            self.buttons.push(("gui.ok".into(), PopupAction::Close));
        }
        let content_w = self.width - 2.0 * BORDER;
        let count = self.buttons.len().nearest_as::<f32>();
        // `buildButtonRow`.
        let button_w = ((content_w - BUTTON_SPACING * (count - 1.0)) / count)
            .trunc()
            .min(MAX_BUTTON_W);
        let mut widgets = WidgetSet::new();
        let mut actions = Vec::new();
        for (index, (label, action)) in self.buttons.into_iter().enumerate() {
            widgets = widgets.with_button(index, Button::sized(label, button_w, BUTTON_H));
            actions.push(action);
        }
        PopupScreen {
            title: self.title,
            image: self.image,
            messages: self.messages,
            actions,
            on_close: self.on_close,
            content_w,
            widgets,
            title_lines: Vec::new(),
            message_lines: Vec::new(),
            layout: Rect::default(),
        }
    }
}

/// `PopupScreen`: drawn over the screen below, without blur.
pub struct PopupScreen {
    title: RealmsText,
    image: Option<String>,
    messages: Vec<RealmsText>,
    actions: Vec<PopupAction>,
    on_close: Option<Box<dyn FnMut()>>,
    /// `contentWidth`: the width less the borders.
    content_w: f32,
    widgets: WidgetSet<usize>,
    /// The title and messages wrapped for the content width.
    title_lines: Vec<StyledText>,
    message_lines: Vec<Vec<StyledText>>,
    /// `layout`'s bounds.
    layout: Rect,
}

impl PopupScreen {
    /// `PopupScreen.onClose`.
    fn close(&mut self) -> ScreenAction {
        if let Some(on_close) = &mut self.on_close {
            on_close();
        }
        ScreenAction::Back
    }

    fn press(&mut self, index: usize, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match self.actions.get_mut(index) {
            Some(PopupAction::Close) => self.close(),
            Some(PopupAction::Run(action)) => action(ctx),
            None => ScreenAction::None,
        }
    }
}

/// Lines centred on `center` from `top`, 9 apart; the y after them.
fn draw_centered(ui: &mut Ui, lines: &[StyledText], center: f32, top: f32) -> f32 {
    let mut y = top;
    for line in lines {
        let width = ui.styled_width(line);
        ui.styled(line, center - (width / 2.0).trunc(), y, [1.0; 3]);
        y += 9.0;
    }
    y
}

fn lines_height(lines: &[StyledText]) -> f32 {
    lines.len().nearest_as::<f32>() * 9.0
}

impl Screen for PopupScreen {
    /// `PopupScreen.init` and `repositionElements`: a vertical layout with 12 between its
    /// children, centred on the screen.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let font = &ctx.assets.font;
        let title = bold(self.title.component(ctx.lang));
        self.title_lines = text::wrap(
            font,
            &StyledText::from_component(&title, ctx.lang),
            self.content_w,
        );
        self.message_lines = self
            .messages
            .iter()
            .map(|message| text::wrap(font, &message.styled(ctx.lang), self.content_w))
            .collect();
        let mut h = lines_height(&self.title_lines);
        if self.image.is_some() {
            h += SPACING + IMAGE_H;
        }
        for lines in &self.message_lines {
            h += SPACING + lines_height(lines);
        }
        h += SPACING + BUTTON_H;
        let x = ((width - self.content_w) / 2.0).trunc();
        let y = ((height - h) / 2.0).trunc();
        self.layout = Rect::new(x, y, self.content_w, h);
        let ids: Vec<usize> = (0..self.actions.len()).collect();
        let row_w: f32 = ids
            .iter()
            .map(|id| self.widgets.button(*id).w)
            .sum::<f32>()
            + BUTTON_SPACING * (ids.len().nearest_as::<f32>() - 1.0);
        let row_x = x + ((self.content_w - row_w) / 2.0).trunc();
        self.widgets
            .row(&ids, row_x, y + h - BUTTON_H, BUTTON_SPACING);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(index) => self.press(index, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(index) => self.press(index, ctx),
            _ => ScreenAction::None,
        }
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(self.close())
    }

    fn upload_images(
        &mut self,
        upload: &mut dyn FnMut(&image::RgbaImage) -> Option<melon_base::gfx::TextureId>,
    ) {
        texture::upload_pending(upload);
    }

    /// `PopupScreen.extractBackground` over its background screen: no blur.
    fn blurs_background(&self) -> bool {
        false
    }

    fn draws_screen_below(&self) -> bool {
        true
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        crate::background::push_transparent_background(
            ui.draw_list,
            ui.assets.white,
            ui.width,
            ui.height,
        );
        let layout = self.layout;
        ui.sprite(
            ui.assets.friends.popup,
            Rect::new(
                layout.x - BORDER,
                layout.y - BORDER,
                layout.w + 2.0 * BORDER,
                layout.h + 2.0 * BORDER,
            ),
        );
        let center = layout.x + (layout.w / 2.0).trunc();
        let mut y = draw_centered(ui, &self.title_lines, center, layout.y);
        if let Some(image) = &self.image {
            y += SPACING;
            if let Some(texture) = texture::asset(ctx.assets_root, image) {
                ui.draw_list.push_rect(
                    texture,
                    [center - IMAGE_W / 2.0, y, IMAGE_W, IMAGE_H],
                    [0.0, 0.0, 1.0, 1.0],
                    [1.0; 4],
                );
            }
            y += IMAGE_H;
        }
        for lines in &self.message_lines {
            y = draw_centered(ui, lines, center, y + SPACING);
        }
        self.widgets.draw(ui);
    }
}

/// `RealmsPopups.INFO`: `mco.info` in the info colour.
fn info_title() -> RealmsText {
    colored(key_component("mco.info"), COLOR_INFO).into()
}

/// `RealmsPopups.WARNING`: `mco.warning` in red.
fn warning_title() -> RealmsText {
    colored(key_component("mco.warning"), COLOR_RED).into()
}

/// `RealmsPopups.customPopupScreen`: Continue runs `on_continue`, Cancel closes.
#[must_use]
pub fn custom(
    title: impl Into<RealmsText>,
    message: impl Into<RealmsText>,
    on_continue: impl FnMut(&ScreenContext) -> ScreenAction + 'static,
) -> PopupScreen {
    PopupBuilder::new(title)
        .message(message)
        .button("gui.continue", on_continue)
        .close_button("gui.cancel")
        .build()
}

/// `RealmsPopups.infoPopupScreen`.
#[must_use]
pub fn info(
    message: impl Into<RealmsText>,
    on_continue: impl FnMut(&ScreenContext) -> ScreenAction + 'static,
) -> PopupScreen {
    custom(info_title(), message, on_continue)
}

/// `RealmsPopups.warningPopupScreen`.
#[must_use]
pub fn warning(
    message: impl Into<RealmsText>,
    on_continue: impl FnMut(&ScreenContext) -> ScreenAction + 'static,
) -> PopupScreen {
    custom(warning_title(), message, on_continue)
}

/// `RealmsPopups.warningAcknowledgePopupScreen`: OK runs `on_ok`.
#[must_use]
pub fn warning_acknowledge(
    message: impl Into<RealmsText>,
    on_ok: impl FnMut(&ScreenContext) -> ScreenAction + 'static,
) -> PopupScreen {
    PopupBuilder::new(warning_title())
        .message(message)
        .button("gui.ok", on_ok)
        .build()
}


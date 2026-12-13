//! `ReportingContext.draftReportHandled` and the `ConfirmScreen` it asks with, and
//! `DraftIconButton`.

use uuid::Uuid;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::social::feed::Feed;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, SPACING};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Label, Ui, Widget};
use miraculix::cast::Cast;

use super::context::context;
use super::form::ReportScreen;

/// What a [`ConfirmScreen`]'s answer does.
type Answer = Box<dyn FnMut(bool, &ScreenContext) -> ScreenAction>;

/// `draftReportHandled`: with a draft, asks to edit it or drop it first; else `on_discard`.
/// `quit_to_title` is the pause menu's Disconnect and the title screen's Quit.
pub(crate) fn draft_report_handled(
    feed: &Feed,
    quit_to_title: bool,
    ctx: &ScreenContext,
    on_discard: impl FnOnce(&ScreenContext) -> ScreenAction + 'static,
) -> ScreenAction {
    draft_report_handled_if(feed, quit_to_title, ctx, |_| true, on_discard)
}

/// [`draft_report_handled`] asking only about a draft `can_handle` takes, by whom
/// it reports (26.4's `canHandle`); another draft stays as it is.
pub(crate) fn draft_report_handled_if(
    feed: &Feed,
    quit_to_title: bool,
    ctx: &ScreenContext,
    can_handle: impl FnOnce(Uuid) -> bool,
    on_discard: impl FnOnce(&ScreenContext) -> ScreenAction + 'static,
) -> ScreenAction {
    let draft = context().draft_player();
    if !draft.is_some_and(can_handle) {
        return on_discard(ctx);
    }
    let (title, message) = if quit_to_title {
        (
            "gui.abuseReport.draft.quittotitle.title",
            "gui.abuseReport.draft.quittotitle.content",
        )
    } else {
        (
            "gui.abuseReport.draft.title",
            "gui.abuseReport.draft.content",
        )
    };
    let feed = feed.clone();
    let mut on_discard = Some(on_discard);
    let answer = move |edit: bool, ctx: &ScreenContext| {
        let draft = context().take_draft();
        if edit && let Some(draft) = draft {
            return ScreenAction::Replace(Box::new(ReportScreen::new(feed.clone(), draft)));
        }
        match on_discard.take().map(|discard| discard(ctx)) {
            // `setScreen` in the confirmation's place.
            Some(ScreenAction::Open(screen)) => ScreenAction::Replace(screen),
            Some(action) => action,
            None => ScreenAction::None,
        }
    };
    ScreenAction::open(ConfirmScreen::new(
        title,
        message,
        "gui.abuseReport.draft.edit",
        "gui.abuseReport.draft.discard",
        Box::new(answer),
    ))
}

/// `Report.isUnreportableLater`: the draft reports someone who isn't a friend, so
/// it can't be sent once gone.
pub(crate) fn unreportable_later(reported: Uuid) -> bool {
    !melon_net::friends::is_friend(reported)
}

/// `DraftIconButton`: `icon/draft_report` after `button`'s label while there is a
/// draft `is_relevant` takes (by whom it reports), and `tooltip` while hovered.
pub(crate) fn draw_draft_icon(
    ui: &mut Ui,
    button: &Button,
    mouse: (f32, f32),
    tooltip: &'static str,
    is_relevant: impl FnOnce(Uuid) -> bool,
) {
    let draft = context().draft_player();
    if !draft.is_some_and(is_relevant) {
        return;
    }
    let label_w = ui.text_width(button.label.resolve(ui.lang));
    let at = button.text_and_icon(label_w, (15.0, 15.0));
    let sprite = ui.assets.social.draft_report;
    ui.sprite(sprite, at);
    if Widget::contains(button, mouse.0, mouse.1) {
        let text = ui.tr(tooltip);
        ui.widget_tooltip(text, mouse, Widget::rect(button));
    }
}

/// Vanilla `ConfirmScreen`: a title, a message, two buttons; Escape answers no.
pub(crate) struct ConfirmScreen {
    title: &'static str,
    message: &'static str,
    widgets: WidgetSet<bool>,
    answer: Answer,
    /// The message wrapped, and where the title, message and buttons go.
    lines: Vec<String>,
    title_y: f32,
    width: f32,
}

impl ConfirmScreen {
    pub(crate) fn new(
        title: &'static str,
        message: &'static str,
        yes: impl Into<Label>,
        no: impl Into<Label>,
        answer: Answer,
    ) -> Self {
        Self {
            title,
            message,
            widgets: WidgetSet::new()
                .with_button(true, Button::sized(yes, BUTTON_W, BUTTON_H))
                .with_button(false, Button::sized(no, BUTTON_W, BUTTON_H)),
            answer,
            lines: Vec::new(),
            title_y: 0.0,
            width: 0.0,
        }
    }

    fn choose(&mut self, yes: bool, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        (self.answer)(yes, ctx)
    }
}

/// `ConfirmScreen`'s button row: 4 apart, 16 below the message.
const BUTTON_GAP: f32 = 4.0;
const BUTTONS_PADDING: f32 = 16.0;
/// `MultiLineTextWidget.setMaxRows(15)`.
const MAX_ROWS: usize = 15;

impl Screen for ConfirmScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let mut lines = ctx
            .assets
            .font
            .wrap(ctx.lang.get(self.message), width - 50.0);
        lines.truncate(MAX_ROWS);
        let message_h = lines.len().nearest_as::<f32>() * LINE_HEIGHT;
        let total = LINE_HEIGHT + SPACING + message_h + SPACING + BUTTONS_PADDING + BUTTON_H;
        self.title_y = ((height - total) / 2.0).floor();
        let buttons_y = self.title_y + total - BUTTON_H;
        self.lines = lines;
        self.widgets
            .centered_row(&[true, false], width, buttons_y, BUTTON_GAP);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(yes) => self.choose(yes, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(yes) => self.choose(yes, ctx),
            _ => ScreenAction::None,
        }
    }

    /// `keyPressed`: Escape is a no.
    fn on_escape(&mut self, ctx: &ScreenContext) -> Option<ScreenAction> {
        Some((self.answer)(false, ctx))
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        let title = ui.tr(self.title);
        ui.centered(title, center, self.title_y, [1.0; 4]);
        let mut y = self.title_y + LINE_HEIGHT + SPACING;
        for line in &self.lines {
            ui.centered(line, center, y, [1.0; 4]);
            y += LINE_HEIGHT;
        }
        self.widgets.draw(ui);
    }
}

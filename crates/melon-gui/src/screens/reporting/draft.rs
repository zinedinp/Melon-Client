//! `ReportingContext.draftReportHandled` and the `DiscardReportWarningScreen` it asks
//! with, and `DraftIconButton`.

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::social::feed::Feed;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, HeaderFooter, WIDE_BUTTON_W, centered_left};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Ui, Widget};
use miraculix::cast::Cast;

use super::context::context;
use super::form::ReportScreen;
use super::model::{Report, ReportKind};

/// What discarding the draft goes on to.
type OnDiscard = Box<dyn FnOnce(&ScreenContext) -> ScreenAction>;

/// `draftReportHandled`: with a draft, asks to edit it or drop it first; else `on_discard`.
/// `quit_to_title` is leaving the world or the game: Disconnect, the death screen's
/// Title Screen and the title screen's Quit.
pub(crate) fn draft_report_handled(
    feed: &Feed,
    quit_to_title: bool,
    ctx: &ScreenContext,
    on_discard: impl FnOnce(&ScreenContext) -> ScreenAction + 'static,
) -> ScreenAction {
    draft_report_handled_if(feed, quit_to_title, ctx, |_| true, on_discard)
}

/// [`draft_report_handled`] asking only about a draft `can_handle` takes (26.4's
/// `canHandle`); another draft stays as it is.
pub(crate) fn draft_report_handled_if(
    feed: &Feed,
    quit_to_title: bool,
    ctx: &ScreenContext,
    can_handle: impl FnOnce(&Report) -> bool,
    on_discard: impl FnOnce(&ScreenContext) -> ScreenAction + 'static,
) -> ScreenAction {
    // `draftReport.copy()`: the draft stays until discarded or sent.
    let draft = context().draft();
    match draft.filter(|draft| can_handle(draft)) {
        Some(report) => ScreenAction::open(DiscardReportWarningScreen::new(
            feed.clone(),
            report,
            quit_to_title,
            Box::new(on_discard),
        )),
        None => on_discard(ctx),
    }
}

/// `Report.isUnreportableLater`: a chat report can't be sent once gone, another
/// one only while whom it reports is a friend.
pub(crate) fn unreportable_later(report: &Report) -> bool {
    matches!(report.kind, ReportKind::Chat { .. })
        || !melon_net::friends::is_friend(report.reported)
}

/// `DraftIconButton`: `icon/draft_report` after `button`'s label while there is a
/// draft `is_relevant` takes, and `tooltip` while hovered.
pub(crate) fn draw_draft_icon(
    ui: &mut Ui,
    button: &Button,
    mouse: (f32, f32),
    tooltip: &'static str,
    is_relevant: impl FnOnce(&Report) -> bool,
) {
    let draft = context().draft();
    if !draft.is_some_and(|draft| is_relevant(&draft)) {
        return;
    }
    draw_icon(ui, button);
    if Widget::contains(button, mouse.0, mouse.1) {
        let text = ui.tr(tooltip);
        ui.widget_tooltip(text, mouse, Widget::rect(button));
    }
}

/// `SpriteIconButton`'s `TEXT_AND_ICON`: `icon/draft_report` after the label.
fn draw_icon(ui: &mut Ui, button: &Button) {
    let label_w = ui.text_width(button.label.resolve(ui.lang));
    let at = button.text_and_icon(label_w, (15.0, 15.0));
    let sprite = ui.assets.social.draft_report;
    ui.sprite(sprite, at);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Edit,
    Discard,
    Back,
}

/// `HeaderAndFooterLayout(this, 21, 33)`.
const LAYOUT: HeaderFooter = HeaderFooter::new(21.0, 33.0);
/// `FocusableTextWidget.maxWidth(300)` and its `DEFAULT_PADDING`.
const MESSAGE_W: f32 = 300.0;
const MESSAGE_PADDING: f32 = 4.0;
/// `LinearLayout.vertical().spacing(8)`.
const CONTENT_SPACING: f32 = 8.0;

/// 26.4 `DiscardReportWarningScreen`: the draft's title and message, Continue
/// Editing and the discard over each other, Back in the footer.
pub(crate) struct DiscardReportWarningScreen {
    feed: Feed,
    /// `draftReport.copy()`, what Continue Editing opens.
    report: Report,
    title: &'static str,
    message: &'static str,
    /// The discard button's `Tooltip`, quitting only.
    discard_tooltip: Option<&'static str>,
    on_discard: Option<OnDiscard>,
    widgets: WidgetSet<Id>,
    /// The message wrapped, and where it goes.
    lines: Vec<String>,
    message_at: (f32, f32),
    mouse: (f32, f32),
}

impl DiscardReportWarningScreen {
    fn new(feed: Feed, report: Report, quit_to_title: bool, on_discard: OnDiscard) -> Self {
        let chat = matches!(report.kind, ReportKind::Chat { .. });
        let (title, message, discard) = if quit_to_title {
            (
                "gui.abuseReport.draft.quittotitle.title.new",
                "gui.abuseReport.draft.quittotitle.content.new",
                "gui.abuseReport.draft.quittotitle.discard",
            )
        } else {
            (
                "gui.abuseReport.draft.title.new",
                "gui.abuseReport.draft.content",
                "gui.abuseReport.draft.restart",
            )
        };
        let discard_tooltip = quit_to_title.then_some(if chat {
            "gui.abuseReport.draft.quittotitle.tooltip.chat"
        } else {
            "gui.abuseReport.draft.quittotitle.tooltip"
        });
        let wide = |label| Button::sized(label, WIDE_BUTTON_W, BUTTON_H);
        Self {
            feed,
            report,
            title,
            message,
            discard_tooltip,
            on_discard: Some(on_discard),
            widgets: WidgetSet::new()
                .with_button(Id::Edit, wide("gui.abuseReport.draft.edit"))
                .with_button(Id::Discard, wide(discard))
                .with_button(Id::Back, wide("gui.back")),
            lines: Vec::new(),
            message_at: (0.0, 0.0),
            mouse: (0.0, 0.0),
        }
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Edit => ScreenAction::Replace(Box::new(ReportScreen::new(
                self.feed.clone(),
                self.report.clone(),
            ))),
            Id::Discard => {
                context().set_draft(None);
                match self.on_discard.take().map(|discard| discard(ctx)) {
                    // `setScreen` in the warning's place.
                    Some(ScreenAction::Open(screen)) => ScreenAction::Replace(screen),
                    Some(action) => action,
                    None => ScreenAction::None,
                }
            }
            // `onClose`: back to `lastScreen`, the draft kept.
            Id::Back => ScreenAction::Back,
        }
    }
}

impl Screen for DiscardReportWarningScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let lines = ctx.assets.font.wrap(
            ctx.lang.get(self.message),
            MESSAGE_W - MESSAGE_PADDING * 2.0,
        );
        let message_h = lines.len().nearest_as::<f32>() * LINE_HEIGHT + MESSAGE_PADDING * 2.0;
        self.lines = lines;
        // `FrameLayout.centerInRectangle` of the contents between header and footer.
        let contents_h = message_h + (CONTENT_SPACING + BUTTON_H) * 2.0;
        let top =
            LAYOUT.top() + ((LAYOUT.bottom(height) - LAYOUT.top() - contents_h) / 2.0).floor();
        let left = centered_left(width, MESSAGE_W);
        self.message_at = (left + MESSAGE_PADDING, top + MESSAGE_PADDING);
        let buttons_y = top + message_h + CONTENT_SPACING;
        self.widgets.column(
            &[Id::Edit, Id::Discard],
            centered_left(width, WIDE_BUTTON_W),
            buttons_y,
            BUTTON_H + CONTENT_SPACING,
        );
        self.widgets
            .centered_row(&[Id::Back], width, LAYOUT.footer_button_y(height), 0.0);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(id) => self.press(id, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    /// `shouldCloseOnEsc`: only Back leaves without an answer.
    fn closes_on_escape(&self) -> bool {
        false
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        ui.list_background(LAYOUT.top(), LAYOUT.bottom(ui.height));
        let title = ui.tr(self.title);
        ui.title(title, LAYOUT.title_y());
        let (x, mut y) = self.message_at;
        for line in &self.lines {
            ui.text(line, x, y, [1.0; 4]);
            y += LINE_HEIGHT;
        }
        self.widgets.draw(ui);
        draw_icon(ui, self.widgets.button(Id::Edit));
        let discard = self.widgets.button(Id::Discard);
        if let Some(tooltip) = self.discard_tooltip
            && (discard.contains(self.mouse.0, self.mouse.1) || discard.focused)
        {
            let text = ui.tr(tooltip);
            ui.widget_tooltip(text, self.mouse, Widget::rect(discard));
        }
    }
}

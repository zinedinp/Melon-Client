//! Vanilla `AbstractReportScreen` with its `ChatReportScreen`, `SkinReportScreen` and
//! `NameReportScreen` forms, and its `DiscardReportWarningScreen`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use melon_assets::i18n::Lang;
use melon_core::math::argb;
use melon_protocol::component::{Component, Style, TextColor};
use melon_services::AbuseReportLimits;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::social::feed::Feed;
use crate::text::StyledText;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::checkbox::Checkbox;
use crate::widgets::layout::{BUTTON_H, BUTTON_W};
use crate::widgets::multiline_edit::MultiLineEditBox;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Label, Rect, Ui, Widget};
use miraculix::cast::Cast;

use super::context::context;
use super::model::{Report, ReportKind, ReportReason};
use super::reason::ReasonScreen;
use super::selection::ChatSelectionScreen;
use super::ui::{bold, draw_centered, draw_flat_skin, draw_styled};
use super::waiting::WaitingScreen;

/// What a screen opened from the form hands back (`onSelected`, `onSelectedReason`).
pub(crate) enum Returned {
    Reason(ReportReason),
    Messages(BTreeSet<usize>),
}

/// Where it is handed back, read when the form shows again.
pub(crate) type Slot = Rc<RefCell<Option<Returned>>>;

/// `SCREEN_WIDTH`, `BUTTON_WIDTH`, `SPACING`.
const SCREEN_WIDTH: f32 = 280.0;
const BUTTON_WIDTH: f32 = 120.0;
const SPACING: f32 = 8.0;
/// `SkinReportScreen.SKIN_WIDTH`, `FORM_WIDTH`, and `PlayerSkinWidget`'s height.
const SKIN_WIDTH: f32 = 85.0;
const SKIN_HEIGHT: f32 = 120.0;
const FORM_WIDTH: f32 = 178.0;
/// `createCommentBox(width, 9 * 8)` and its cell's `paddingBottom(12)`.
const COMMENT_HEIGHT: f32 = 72.0;
const COMMENT_PADDING: f32 = 12.0;
/// `CommonLayouts.labeledElement`: the label, 4, the element.
const LABEL_GAP: f32 = 4.0;
const LABELED_EXTRA: f32 = LINE_HEIGHT + LABEL_GAP;
/// The labelled reason button's and comment box's heights.
const REASON_ROW_H: f32 = LABELED_EXTRA + BUTTON_H;
const COMMENT_ROW_H: f32 = LABELED_EXTRA + COMMENT_HEIGHT + COMMENT_PADDING;
/// `NameReportScreen`'s `padding(0, 8)` around the name.
const NAME_PADDING: f32 = 8.0;
/// `ATTESTATION_CHECKBOX`'s colour, `-2039584`.
const ATTESTATION_COLOR: TextColor = TextColor([0xE0, 0xE0, 0xE0]);
/// `MultiLineEditBox.PLACEHOLDER_TEXT_COLOR`: `ARGB.color(204, -2039584)`.
const PLACEHOLDER_COLOR: [f32; 4] = argb(0xCCE0_E0E0);
/// The character counter's `-6250336`.
const COUNTER_COLOR: [f32; 4] = argb(0xFFA0_A0A0);
/// `WarningScreen.MESSAGE_PADDING` and the message cell's `padding(12)`.
const WARNING_MARGIN: f32 = 100.0;
const WARNING_PADDING: f32 = 12.0;
/// `AbstractTextAreaWidget.INNER_PADDING`.
const INNER_PADDING: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    SelectMessages,
    SelectReason,
    Back,
    Send,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiscardId {
    Return,
    Draft,
    Discard,
}

/// `DiscardReportWarningScreen`, shown in the form's place.
struct Discard {
    widgets: WidgetSet<DiscardId>,
    title_y: f32,
    /// The message's frame and its lines.
    frame: Rect,
    lines: Vec<String>,
}

impl Discard {
    fn new() -> Self {
        let button = |key| Button::sized(key, BUTTON_W, BUTTON_H);
        Self {
            widgets: WidgetSet::new()
                .with_button(DiscardId::Return, button("gui.abuseReport.discard.return"))
                .with_button(DiscardId::Draft, button("gui.abuseReport.discard.draft"))
                .with_button(
                    DiscardId::Discard,
                    button("gui.abuseReport.discard.discard"),
                ),
            title_y: 0.0,
            frame: Rect::new(0.0, 0.0, 0.0, 0.0),
            lines: Vec::new(),
        }
    }

    /// `WarningScreen.init`: title, the framed message, two buttons and one below, centred.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let frame_w = width - WARNING_MARGIN;
        let message = ctx.lang.get("gui.abuseReport.discard.content");
        self.lines = ctx.assets.font.wrap(message, frame_w - INNER_PADDING * 2.0);
        let text_h = self.lines.len().nearest_as::<f32>() * LINE_HEIGHT;
        // `minimizeHeight`, unless it would scroll.
        let frame_h = (text_h + INNER_PADDING * 2.0).min(height - WARNING_MARGIN);
        let footer_h = BUTTON_H * 2.0 + SPACING;
        let total = LINE_HEIGHT + SPACING + frame_h + WARNING_PADDING * 2.0 + SPACING + footer_h;
        self.title_y = ((height - total) / 2.0).trunc();
        let frame_y = self.title_y + LINE_HEIGHT + SPACING + WARNING_PADDING;
        self.frame = Rect::new(((width - frame_w) / 2.0).trunc(), frame_y, frame_w, frame_h);
        let buttons_y = frame_y + frame_h + WARNING_PADDING + SPACING;
        self.widgets.centered_row(
            &[DiscardId::Return, DiscardId::Draft],
            width,
            buttons_y,
            SPACING,
        );
        self.widgets.set_position(
            DiscardId::Discard,
            ((width - BUTTON_W) / 2.0).trunc(),
            buttons_y + BUTTON_H + SPACING,
        );
    }

    fn draw(&self, ui: &mut Ui) {
        ui.menu_background();
        let title = bold(ui.tr("gui.abuseReport.discard.title"));
        draw_centered(ui, &title, (ui.width / 2.0).floor(), self.title_y, [1.0; 4]);
        let frame = self.frame;
        ui.sprite(ui.assets.text_field, frame);
        ui.clip(Rect::new(
            frame.x + 1.0,
            frame.y + 1.0,
            frame.w - 2.0,
            frame.h - 2.0,
        ));
        let mut y = frame.y + INNER_PADDING;
        for line in &self.lines {
            ui.text(line, frame.x + INNER_PADDING, y, [1.0; 4]);
            y += LINE_HEIGHT;
        }
        ui.unclip();
        self.widgets.draw(ui);
    }
}

/// Where the form's pieces went in the last layout.
#[derive(Default)]
struct Layout {
    title: (f32, f32),
    /// `labeledElement` labels.
    labels: Vec<(f32, f32, &'static str)>,
    /// `NameReportScreen`'s "You are reporting" line.
    name: Option<(f32, f32)>,
    /// `SkinReportScreen`'s `PlayerSkinWidget`.
    skin: Option<Rect>,
}

pub struct ReportScreen {
    feed: Feed,
    /// `reportBuilder`.
    report: Report,
    limits: AbuseReportLimits,
    widgets: WidgetSet<Id>,
    comments: MultiLineEditBox,
    /// Made with the font, at each layout.
    attestation: Option<Checkbox>,
    /// The comments put in the box yet.
    comments_shown: bool,
    slot: Slot,
    discard: Option<Discard>,
    /// Sent or dropped: no draft is kept when it goes.
    closed: Rc<Cell<bool>>,
    layout: Layout,
    mouse: (f32, f32),
}

impl ReportScreen {
    /// The report screen for `report`'s kind (`Report.createScreen` for a draft).
    #[must_use]
    pub fn new(feed: Feed, report: Report) -> Self {
        let limits = context().limits();
        let form_w = match report.kind {
            ReportKind::Skin { .. } => FORM_WIDTH,
            _ => SCREEN_WIDTH,
        };
        let mut widgets = WidgetSet::new()
            .with_button(
                Id::SelectMessages,
                Button::sized("gui.chatReport.select_chat", SCREEN_WIDTH, BUTTON_H),
            )
            .with_button(
                Id::SelectReason,
                Button::sized("gui.abuseReport.select_reason", form_w, BUTTON_H),
            )
            .with_button(Id::Back, Button::sized("gui.back", BUTTON_WIDTH, BUTTON_H))
            .with_button(
                Id::Send,
                Button::sized("gui.abuseReport.send", BUTTON_WIDTH, BUTTON_H),
            );
        let chat = matches!(report.kind, ReportKind::Chat { .. });
        let name = matches!(report.kind, ReportKind::Name { .. });
        widgets.set_visible(Id::SelectMessages, chat);
        widgets.set_visible(Id::SelectReason, !name);
        let comments = MultiLineEditBox::new(
            form_w,
            COMMENT_HEIGHT,
            limits.max_opinion_comments_length,
            None,
        );
        Self {
            feed,
            report,
            limits,
            widgets,
            comments,
            attestation: None,
            comments_shown: false,
            slot: Rc::new(RefCell::new(None)),
            discard: None,
            closed: Rc::new(Cell::new(false)),
            layout: Layout::default(),
            mouse: (-1.0, -1.0),
        }
    }

    fn title_key(&self) -> &'static str {
        match self.report.kind {
            ReportKind::Chat { .. } => "gui.chatReport.title",
            ReportKind::Skin { .. } => "gui.abuseReport.skin.title",
            ReportKind::Name { .. } => "gui.abuseReport.name.title",
        }
    }

    /// `onReportChanged`: the buttons' labels and whether Send is on.
    fn on_report_changed(&mut self, lang: &Lang) {
        if let ReportKind::Chat { messages } = &self.report.kind {
            let label = if messages.is_empty() {
                Label::Key("gui.chatReport.select_chat")
            } else {
                let count = messages.len().to_string();
                Label::Text(lang.format("gui.chatReport.selected_chat", &[&count]))
            };
            self.widgets.button_mut(Id::SelectMessages).label = label;
        }
        let reason = self
            .report
            .reason
            .map_or("gui.abuseReport.select_reason", ReportReason::title_key);
        self.widgets.button_mut(Id::SelectReason).label = Label::Key(reason);
        let attested = self.attestation.as_ref().is_some_and(|box_| box_.selected);
        let buildable = self.report.check_buildable(&self.limits).is_none();
        self.widgets.set_enabled(Id::Send, buildable && attested);
    }

    /// `saveDraft`: what is filled in, kept for later.
    fn save_draft(&self) {
        if self.report.has_content() {
            context().set_draft(Some(self.report.clone()));
        }
    }

    /// `onClose`: ask first when something would be lost.
    fn close(&mut self, ctx: &ScreenContext) -> ScreenAction {
        if !self.report.has_content() {
            return ScreenAction::Back;
        }
        // `removed`, as the warning takes the screen.
        self.save_draft();
        let mut discard = Discard::new();
        discard.resize(ctx);
        self.discard = Some(discard);
        ScreenAction::None
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        self.comments.set_focused(false);
        match id {
            Id::SelectMessages => {
                self.save_draft();
                ScreenAction::open(ChatSelectionScreen::new(
                    self.feed.clone(),
                    self.report.clone(),
                    self.slot.clone(),
                ))
            }
            Id::SelectReason => {
                self.save_draft();
                ScreenAction::open(ReasonScreen::new(
                    self.report.reason,
                    self.report.report_type(),
                    self.slot.clone(),
                ))
            }
            Id::Back => self.close(ctx),
            Id::Send => self.send(),
        }
    }

    /// `sendReport`.
    fn send(&mut self) -> ScreenAction {
        let built = {
            let reporting = context();
            self.report.build(reporting.log(), &self.limits)
        };
        // `removed`, as the waiting screen takes the screen.
        self.save_draft();
        match built {
            Ok(built) => {
                let answer = context().send(built);
                ScreenAction::open(WaitingScreen::sending(answer, self.closed.clone()))
            }
            Err(reason) => ScreenAction::open(WaitingScreen::failed(
                Component::translatable(reason.key(), Vec::new()),
                self.closed.clone(),
            )),
        }
    }

    fn press_discard(&mut self, id: DiscardId, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            DiscardId::Return => {
                self.discard = None;
                ScreenAction::None
            }
            DiscardId::Draft => {
                self.save_draft();
                self.closed.set(true);
                ScreenAction::Back
            }
            DiscardId::Discard => {
                context().set_draft(None);
                self.closed.set(true);
                ScreenAction::Back
            }
        }
    }

    /// The attestation checkbox's label.
    fn attestation_text(lang: &Lang) -> StyledText {
        let text = Component::translatable("gui.abuseReport.attestation", Vec::new())
            .with_style(Style::colored(ATTESTATION_COLOR));
        StyledText::from_component(&text, lang)
    }

    /// "You are reporting" with the name in yellow.
    fn name_line(&self, lang: &Lang) -> Option<StyledText> {
        let ReportKind::Name { name } = &self.report.kind else {
            return None;
        };
        let name = Component::text(name.clone()).with_style(Style::colored(TextColor::YELLOW));
        let line = Component::translatable("gui.abuseReport.name.reporting", vec![name]);
        Some(StyledText::from_component(&line, lang))
    }

    /// The comment box's label.
    fn comment_label(&self) -> &'static str {
        match self.report.kind {
            ReportKind::Name { .. } => "gui.abuseReport.name.comment_box_label",
            _ => "gui.abuseReport.more_comments",
        }
    }

    /// `addContent`'s rows between the title and the checkbox: width and height each.
    fn content_rows(&self, ctx: &ScreenContext) -> Vec<(f32, f32)> {
        let font = &ctx.assets.font;
        let lang = ctx.lang;
        let label_w = |key: &'static str| font.text_width(lang.get(key));
        let comment_label = self.comment_label();
        match &self.report.kind {
            ReportKind::Chat { .. } => vec![
                (SCREEN_WIDTH, BUTTON_H),
                (
                    label_w("gui.abuseReport.observed_what").max(SCREEN_WIDTH),
                    REASON_ROW_H,
                ),
                (label_w(comment_label).max(SCREEN_WIDTH), COMMENT_ROW_H),
            ],
            ReportKind::Skin { .. } => {
                let form_w = label_w("gui.abuseReport.observed_what")
                    .max(label_w(comment_label))
                    .max(FORM_WIDTH);
                let form_h = REASON_ROW_H + SPACING + COMMENT_ROW_H;
                vec![(SKIN_WIDTH + SPACING + form_w, form_h.max(SKIN_HEIGHT))]
            }
            ReportKind::Name { .. } => {
                let name_w = self
                    .name_line(lang)
                    .map_or(0.0, |line| crate::text::width(font, &line));
                vec![
                    (name_w, LINE_HEIGHT + NAME_PADDING * 2.0),
                    (label_w(comment_label).max(SCREEN_WIDTH), COMMENT_ROW_H),
                ]
            }
        }
    }

    /// `AbstractReportScreen.init`'s vertical layout, centred on the screen.
    fn lay_out(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let font = &ctx.assets.font;
        let title_w = font.text_width(ctx.lang.get(self.title_key()));
        // Made again for the language; ticked as the report is.
        let mut attestation = Checkbox::new(
            &Self::attestation_text(ctx.lang),
            self.report.attested,
            Some(SCREEN_WIDTH),
            font,
        );
        let check = attestation.rect();
        let buttons_w = BUTTON_WIDTH * 2.0 + SPACING;
        let comment_label = self.comment_label();
        let (comment_h, reason_h) = (COMMENT_ROW_H, REASON_ROW_H);
        let content = self.content_rows(ctx);
        let rows: Vec<(f32, f32)> = std::iter::once((title_w, LINE_HEIGHT))
            .chain(content.iter().copied())
            .chain([(check.w, check.h), (buttons_w, BUTTON_H)])
            .collect();
        let layout_w = rows.iter().map(|&(w, _)| w).fold(0.0, f32::max);
        let total_h = rows.iter().map(|&(_, h)| h).sum::<f32>()
            + SPACING * (rows.len() - 1).nearest_as::<f32>();
        let left = ((width - layout_w) / 2.0).trunc();
        let center = |w: f32| left + ((layout_w - w) / 2.0).trunc();
        let mut y = ((height - total_h) / 2.0).trunc();
        let mut layout = Layout {
            title: (center(title_w), y),
            ..Layout::default()
        };
        y += LINE_HEIGHT + SPACING;
        let comment_at = match &self.report.kind {
            ReportKind::Chat { .. } => {
                self.widgets
                    .set_position(Id::SelectMessages, center(SCREEN_WIDTH), y);
                y += BUTTON_H + SPACING;
                let x = center(content[1].0);
                layout.labels.push((x, y, "gui.abuseReport.observed_what"));
                self.widgets
                    .set_position(Id::SelectReason, x, y + LABELED_EXTRA);
                y += reason_h + SPACING;
                let x = center(content[2].0);
                layout.labels.push((x, y, comment_label));
                let at = (x, y + LABELED_EXTRA);
                y += comment_h + SPACING;
                at
            }
            ReportKind::Skin { .. } => {
                let (row_w, row_h) = content[0];
                let x = center(row_w);
                let skin_y = y + ((row_h - SKIN_HEIGHT) / 2.0).trunc();
                layout.skin = Some(Rect::new(x, skin_y, SKIN_WIDTH, SKIN_HEIGHT));
                let form_x = x + SKIN_WIDTH + SPACING;
                let form_h = reason_h + SPACING + comment_h;
                let form_y = y + ((row_h - form_h) / 2.0).trunc();
                layout
                    .labels
                    .push((form_x, form_y, "gui.abuseReport.observed_what"));
                self.widgets
                    .set_position(Id::SelectReason, form_x, form_y + LABELED_EXTRA);
                let comment_y = form_y + reason_h + SPACING;
                layout.labels.push((form_x, comment_y, comment_label));
                y += row_h + SPACING;
                (form_x, comment_y + LABELED_EXTRA)
            }
            ReportKind::Name { .. } => {
                layout.name = Some((center(content[0].0), y + NAME_PADDING));
                y += content[0].1 + SPACING;
                let x = center(content[1].0);
                layout.labels.push((x, y, comment_label));
                let at = (x, y + LABELED_EXTRA);
                y += comment_h + SPACING;
                at
            }
        };
        self.comments.set_position(comment_at.0, comment_at.1);
        attestation.set_position(center(check.w), y);
        self.attestation = Some(attestation);
        y += check.h + SPACING;
        let x = center(buttons_w);
        self.widgets.set_position(Id::Back, x, y);
        self.widgets
            .set_position(Id::Send, x + BUTTON_WIDTH + SPACING, y);
        self.layout = layout;
    }

    /// `MultiLineEditBox`'s placeholder and character counter.
    fn draw_comment_extras(&self, ui: &mut Ui) {
        let rect = self.comments.rect();
        let value = self.comments.value();
        if value.is_empty() && !self.comments.focused() {
            let placeholder = ui.tr("gui.abuseReport.describe");
            let lines = ui
                .assets
                .font
                .wrap(placeholder, rect.w - INNER_PADDING * 2.0);
            let mut y = rect.y + INNER_PADDING;
            for line in &lines {
                ui.text(line, rect.x + INNER_PADDING, y, PLACEHOLDER_COLOR);
                y += LINE_HEIGHT;
            }
        }
        // Java's `String.length`: UTF-16 units.
        let used = value.encode_utf16().count().to_string();
        let limit = self.limits.max_opinion_comments_length.to_string();
        let counter = ui
            .lang
            .format("gui.multiLineEditBox.character_limit", &[&used, &limit]);
        let x = rect.right() - ui.text_width(&counter);
        ui.text(&counter, x, rect.bottom() + 4.0, COUNTER_COLOR);
    }

    /// The hovered widget's tooltip: the attestation, or why Send is off.
    fn draw_tooltips(&self, ui: &mut Ui) {
        let (x, y) = self.mouse;
        if let Some(check) = &self.attestation
            && check.rect().contains(x, y)
        {
            let text = Self::attestation_text(ui.lang);
            ui.widget_tooltip_styled(&text, self.mouse, check.rect());
            return;
        }
        let send = self.widgets.button(Id::Send);
        let rect = Rect::new(send.x, send.y, send.w, send.h);
        if rect.contains(x, y)
            && let Some(reason) = self.report.check_buildable(&self.limits)
        {
            let text = ui.tr(reason.key());
            ui.widget_tooltip(text, self.mouse, rect);
        }
    }
}

impl Screen for ReportScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        if !self.comments_shown {
            self.comments
                .set_value(&self.report.comments, &ctx.assets.font);
            self.comments_shown = true;
        }
        self.lay_out(ctx);
        self.on_report_changed(ctx.lang);
        if let Some(discard) = &mut self.discard {
            discard.resize(ctx);
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        if let Some(discard) = &mut self.discard {
            discard.widgets.hover(x, y);
            return;
        }
        self.widgets.hover(x, y);
        self.comments.update_hover(x, y);
        if let Some(check) = &mut self.attestation {
            check.update_hover(x, y);
        }
    }

    fn cursor(&self) -> CursorKind {
        if let Some(discard) = &self.discard {
            return discard.widgets.cursor().unwrap_or_default();
        }
        self.widgets
            .cursor()
            .or_else(|| self.comments.cursor())
            .or_else(|| self.attestation.as_ref().and_then(Widget::cursor))
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(discard) = &mut self.discard {
            return match discard.widgets.click(x, y) {
                Some(id) => self.press_discard(id, ctx),
                None => ScreenAction::None,
            };
        }
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        let in_comments = self.comments.rect().contains(x, y);
        self.comments.set_focused(in_comments);
        if in_comments {
            self.widgets.blur();
            self.comments.click(x, y, &ctx.assets.font);
            return ScreenAction::None;
        }
        if let Some(check) = &mut self.attestation
            && check.rect().contains(x, y)
        {
            ctx.click();
            check.toggle();
            self.report.attested = check.selected;
            self.on_report_changed(ctx.lang);
        }
        ScreenAction::None
    }

    fn on_scroll(&mut self, delta: f32) {
        if self.discard.is_none() && self.comments.rect().contains(self.mouse.0, self.mouse.1) {
            self.comments.scroll_by(delta);
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if let Some(discard) = &mut self.discard {
            return match discard.widgets.key(&event) {
                KeyResult::Pressed(id) => self.press_discard(id, ctx),
                _ => ScreenAction::None,
            };
        }
        if self.comments.focused() {
            if let TextEvent::Tab { shift } = event {
                self.comments.set_focused(false);
                self.widgets.tab(shift);
            } else if self.comments.handle(&event, &ctx.assets.font) {
                self.report.comments = self.comments.value();
                self.on_report_changed(ctx.lang);
            }
            return ScreenAction::None;
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    /// `onClose`; the warning itself stays on Escape (`shouldCloseOnEsc`).
    fn on_escape(&mut self, ctx: &ScreenContext) -> Option<ScreenAction> {
        if self.discard.is_some() {
            return Some(ScreenAction::None);
        }
        Some(self.close(ctx))
    }

    /// Back from the chat selection or the reasons, with what was picked.
    fn on_resume(&mut self, ctx: &ScreenContext) {
        match self.slot.borrow_mut().take() {
            Some(Returned::Reason(reason)) => self.report.reason = Some(reason),
            Some(Returned::Messages(picked)) => {
                if let ReportKind::Chat { messages } = &mut self.report.kind {
                    *messages = picked;
                }
            }
            None => {}
        }
        self.on_report_changed(ctx.lang);
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        if let Some(discard) = &self.discard {
            discard.draw(ui);
            return;
        }
        ui.menu_background();
        let (x, y) = self.layout.title;
        let title = ui.tr(self.title_key());
        ui.text(title, x, y, [1.0; 4]);
        for &(x, y, key) in &self.layout.labels {
            let label = ui.tr(key);
            ui.text(label, x, y, [1.0; 4]);
        }
        if let Some((x, y)) = self.layout.name
            && let Some(line) = self.name_line(ui.lang)
        {
            draw_styled(ui, &line, x, y, [1.0; 4]);
        }
        if let Some(rect) = self.layout.skin {
            let skin = self.feed.borrow().skin(self.report.reported);
            if let Some(skin) = skin {
                draw_flat_skin(ui, skin, rect);
            }
        }
        self.widgets.draw(ui);
        self.comments.draw(ui);
        self.draw_comment_extras(ui);
        if let Some(check) = &self.attestation {
            check.draw(ui);
        }
        self.draw_tooltips(ui);
    }
}

/// `removed`: whatever is left unsent stays as the draft.
impl Drop for ReportScreen {
    fn drop(&mut self) {
        if !self.closed.get() {
            self.save_draft();
        }
    }
}

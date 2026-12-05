//! Vanilla `ChatSelectionScreen`: the reported player's messages, to tick for the report.

use std::collections::VecDeque;

use melon_core::math::argb;
use melon_net::play::chat::secure::VerifiedChat;
use melon_protocol::component::{Component, Style, TextColor};
use melon_services::AbuseReportLimits;
use uuid::Uuid;

use crate::face::draw_face;
use crate::overlay::chat::log::{Logged, Trust};
use crate::overlay::chat::{Tag, TagIcon};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::social::feed::Feed;
use crate::text::StyledText;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W};
use crate::widgets::scroll_list::{ListClick, ScrollList};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};
use miraculix::cast::Cast;

use super::context::context;
use super::form::{Returned, Slot};
use super::log::{Filled, LogFiller, LogView};
use super::model::Report;
use super::ui::{draw_centered, draw_styled, substr_by_width};

/// `ChatSelectionList.ITEM_HEIGHT` and its top.
const ROW_H: f32 = 16.0;
const LIST_TOP: f32 = 40.0;
/// `MessageEntry`: the checkmark's size, the indent, the tag's margin.
const CHECKMARK: [f32; 2] = [9.0, 8.0];
const INDENT: f32 = 11.0;
const TAG_MARGIN: f32 = 4.0;
/// `MessageHeadingEntry.FACE_SIZE`, `PADDING`.
const FACE_SIZE: f32 = 12.0;
const FACE_PADDING: f32 = 4.0;
/// A message that can't be reported: `-1593835521`.
const DIMMED: [f32; 4] = argb(0xA0FF_FFFF);
/// `DividerEntry`'s `-6250336`.
const DIVIDER_COLOR: [f32; 4] = argb(0xFFA0_A0A0);
/// `extractSelection`'s outline while unfocused, and the black inside.
const OUTLINE: [f32; 4] = argb(0xFF80_8080);
const BLACK: [f32; 4] = argb(0xFF00_0000);
/// `Mth.equal`'s and `setScrollAmount`'s tolerance.
const EPSILON: f32 = 1.0e-5;

/// `ChatSelectionList.Entry`.
enum Entry {
    /// `MessageHeadingEntry`: the sender's face, name and time.
    Heading {
        sender: Uuid,
        heading: Component,
        can_report: bool,
    },
    /// `MessageEntry`.
    Message {
        id: usize,
        content: Component,
        tag: Option<Tag>,
        can_report: bool,
    },
    /// `DividerEntry`.
    Divider(Component),
    /// `PaddingEntry`.
    Padding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Back,
    Done,
}

pub struct ChatSelectionScreen {
    feed: Feed,
    /// `report`: a copy, handed back on Done.
    report: Report,
    limits: AbuseReportLimits,
    filler: LogFiller,
    entries: VecDeque<Entry>,
    /// `previousHeading`'s sender: the heading just above the newest entry added.
    previous_heading: Option<Uuid>,
    list: ScrollList,
    widgets: WidgetSet<Id>,
    slot: Slot,
    /// `contextInfoLabel`'s lines.
    context_lines: Vec<String>,
    filled: bool,
    size: (f32, f32),
    mouse: (f32, f32),
}

impl ChatSelectionScreen {
    #[must_use]
    pub(crate) fn new(feed: Feed, report: Report, slot: Slot) -> Self {
        let reporting = context();
        let limits = reporting.limits();
        let filler = LogFiller::new(
            reporting.log(),
            report.reported,
            limits.leading_context_message_count,
        );
        drop(reporting);
        let button = |key| Button::sized(key, BUTTON_W, BUTTON_H);
        let mut widgets = WidgetSet::new()
            .with_button(Id::Back, button("gui.back"))
            .with_button(Id::Done, button("gui.done"));
        widgets.set_enabled(Id::Done, report.reported_messages() > 0);
        Self {
            feed,
            report,
            limits,
            filler,
            entries: VecDeque::new(),
            previous_heading: None,
            list: ScrollList::new(0.0, ROW_H),
            widgets,
            slot,
            context_lines: Vec::new(),
            filled: false,
            size: (0.0, 0.0),
            mouse: (-1.0, -1.0),
        }
    }

    /// `getRowWidth`.
    fn row_width(&self) -> f32 {
        (self.size.0 - 50.0).min(350.0)
    }

    /// `extendLog`: a page more of older messages.
    fn extend_log(&mut self) {
        let page = (self.list.viewport_height() / ROW_H)
            .ceil()
            .max(0.0)
            .saturating_as::<usize>();
        let reporting = context();
        let log = reporting.log();
        let mut out = Vec::new();
        self.filler.fill_next_page(log, page, &mut out);
        for filled in out {
            match filled {
                Filled::Message(id) => {
                    if let Some(Logged::Player {
                        name,
                        message,
                        trust,
                    }) = log.lookup(id)
                    {
                        self.accept_message(id, name, message, *trust);
                    }
                }
                Filled::Folded(count) => self.accept_divider(Component::translatable(
                    "gui.chatSelection.fold",
                    vec![Component::text(count.to_string())],
                )),
                Filled::Joined(name) => self.accept_divider(
                    Component::translatable("gui.chatSelection.join", vec![Component::text(name)])
                        .with_style(Style::colored(TextColor::YELLOW)),
                ),
            }
        }
    }

    /// `addEntryToTop`: the view keeps its distance from the bottom.
    fn add_to_top(&mut self, entry: Entry) {
        let from_bottom = self.list.max_scroll() - self.list.scroll();
        self.entries.push_front(entry);
        self.list.set_len(self.entries.len());
        self.list.set_scroll(self.list.max_scroll() - from_bottom);
    }

    /// `acceptMessage` and `updateHeading`.
    fn accept_message(&mut self, id: usize, name: &str, message: &VerifiedChat, trust: Trust) {
        let can_report = message.signature.is_some() && message.sender() == self.report.reported;
        self.add_to_top(Entry::Message {
            id,
            content: content_of(message),
            tag: trust.tag(&message.body.content),
            can_report,
        });
        let time = melon_net::singleplayer::datetime::short(message.body.timestamp_millis);
        let italic_gray = Style {
            italic: Some(true),
            ..Style::colored(TextColor::GRAY)
        };
        let heading = Component::translatable(
            "gui.chatSelection.heading",
            vec![
                Component::text(name),
                Component::text(time).with_style(italic_gray),
            ],
        );
        let sender = message.sender();
        self.add_to_top(Entry::Heading {
            sender,
            heading,
            can_report,
        });
        if self.previous_heading == Some(sender) {
            // `removeEntryFromTop(previousHeading.entry())`: under this heading and its
            // message.
            let from_bottom = self.list.max_scroll() - self.list.scroll();
            self.entries.remove(2);
            self.list.set_len(self.entries.len());
            self.list.set_scroll(self.list.max_scroll() - from_bottom);
        }
        self.previous_heading = Some(sender);
    }

    /// `acceptDivider`.
    fn accept_divider(&mut self, text: Component) {
        self.add_to_top(Entry::Padding);
        self.add_to_top(Entry::Divider(text));
        self.add_to_top(Entry::Padding);
        self.previous_heading = None;
    }

    /// `setScrollAmount`: reaching the top loads more.
    fn scroll_to(&mut self, target: f32) {
        let before = self.list.scroll();
        self.list.set_scroll(target);
        self.check_top(target, before);
    }

    fn check_top(&mut self, target: f32, before: f32) {
        if self.list.max_scroll() > EPSILON
            && target <= EPSILON
            && (target - before).abs() > EPSILON
        {
            self.extend_log();
        }
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        if id == Id::Done
            && let super::model::ReportKind::Chat { messages } = &self.report.kind
        {
            *self.slot.borrow_mut() = Some(Returned::Messages(messages.clone()));
        }
        ScreenAction::Back
    }

    /// The entry the mouse is over, if inside the list.
    fn hovered(&self) -> Option<usize> {
        self.list.row_at(self.mouse.0, self.mouse.1)
    }

    fn draw_entry(&self, ui: &mut Ui, index: usize, row: Rect) {
        let content = Rect::new(row.x + 2.0, row.y + 2.0, row.w - 4.0, row.h - 4.0);
        let hovered = self.hovered() == Some(index);
        let text_y = content.y + 1.0 + ((content.h - LINE_HEIGHT) / 2.0).trunc();
        match &self.entries[index] {
            Entry::Heading {
                sender,
                heading,
                can_report,
            } => {
                let face_x = content.x - FACE_SIZE + FACE_PADDING;
                let face_y = content.y + ((content.h - FACE_SIZE) / 2.0).trunc();
                if let Some(skin) = self.feed.borrow().skin(*sender) {
                    draw_face(
                        ui.draw_list,
                        skin.texture,
                        [face_x, face_y],
                        FACE_SIZE,
                        true,
                        false,
                        [1.0; 4],
                    );
                }
                let text = StyledText::from_component(heading, ui.lang);
                let color = if *can_report { [1.0; 4] } else { DIMMED };
                draw_styled(ui, &text, face_x + FACE_SIZE + FACE_PADDING, text_y, color);
            }
            Entry::Message {
                id,
                content: message,
                tag,
                can_report,
            } => {
                // `shouldHighlightEntry`: nothing is ever left selected, so the hover.
                if hovered && *can_report {
                    ui.fill(row, OUTLINE);
                    ui.fill(
                        Rect::new(row.x + 1.0, row.y + 1.0, row.w - 2.0, row.h - 2.0),
                        BLACK,
                    );
                }
                if *can_report && self.report.is_reported(*id) {
                    let top = content.y + ((content.h - CHECKMARK[1]) / 2.0).trunc();
                    let sprite = ui.assets.social.checkmark;
                    ui.sprite(
                        sprite,
                        Rect::new(content.x, top, CHECKMARK[0], CHECKMARK[1]),
                    );
                }
                self.draw_message(ui, content, message, tag.as_ref(), *can_report, hovered);
            }
            Entry::Divider(text) => {
                let text = StyledText::from_component(text, ui.lang);
                let right = content.right() - 8.0;
                let width = ui.styled_width(&text);
                let x = ((content.x + right - width) / 2.0).trunc();
                let y = content.y + (content.h / 2.0).trunc() - (LINE_HEIGHT / 2.0).trunc();
                draw_styled(ui, &text, x, y, DIVIDER_COLOR);
            }
            Entry::Padding => {}
        }
    }

    /// `MessageEntry.extractContent`: the text cut to fit, then its tag's icon.
    fn draw_message(
        &self,
        ui: &mut Ui,
        content: Rect,
        message: &Component,
        tag: Option<&Tag>,
        can_report: bool,
        hovered: bool,
    ) {
        let full = StyledText::from_component(message, ui.lang);
        let icon = tag.and_then(|tag| tag.icon);
        let tag_margin = if icon.is_some() {
            TagIcon::SIZE + TAG_MARGIN
        } else {
            0.0
        };
        let max_width = self.row_width() - INDENT - 4.0 - tag_margin;
        let shown = substr_by_width(&ui.assets.font, &full, max_width);
        let text_x = content.x + INDENT;
        let text_y = content.y + 1.0 + ((content.h - LINE_HEIGHT) / 2.0).trunc();
        let color = if can_report { [1.0; 4] } else { DIMMED };
        let text = shown.as_ref().unwrap_or(&full);
        let width = draw_styled(ui, text, text_x, text_y, color);
        if shown.is_some() && hovered {
            let lines = ui.wrap_styled(&full, self.row_width());
            ui.mouse_tooltip(&lines, self.mouse);
        }
        if let (Some(TagIcon::ChatModified), Some(tag)) = (icon, tag) {
            let left = text_x + width + TAG_MARGIN;
            let top = content.y + ((content.h - TagIcon::SIZE) / 2.0).trunc();
            let sprite = ui.assets.social.chat_modified;
            ui.sprite(sprite, Rect::new(left, top, TagIcon::SIZE, TagIcon::SIZE));
            let (x, y) = self.mouse;
            if x >= left && x <= left + TagIcon::SIZE && y >= top && y <= top + TagIcon::SIZE {
                let tooltip = tag.tooltip(ui.lang);
                let lines = ui.wrap_styled(&tooltip, self.row_width());
                ui.mouse_tooltip(&lines, self.mouse);
            }
        }
    }
}

/// `LoggedChatMessage.Player.toContentComponent`: filtered, else as decorated.
fn content_of(message: &VerifiedChat) -> Component {
    if message.filter.is_empty() {
        message
            .unsigned_content
            .clone()
            .unwrap_or_else(|| Component::text(message.body.content.clone()))
    } else {
        message
            .filter
            .apply_with_formatting(&message.body.content)
            .unwrap_or_else(Component::empty)
    }
}

impl Screen for ChatSelectionScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        self.size = ctx.size();
        let (width, height) = self.size;
        self.context_lines = ctx
            .assets
            .font
            .wrap(ctx.lang.get("gui.chatSelection.context"), width - 16.0);
        let upper_margin = (self.context_lines.len() + 1).nearest_as::<f32>() * LINE_HEIGHT;
        let list_h = height - upper_margin - 80.0;
        let from_bottom = self.list.max_scroll() - self.list.scroll();
        self.list = {
            let mut list = ScrollList::new(self.row_width(), ROW_H);
            list.set_bounds(LIST_TOP, LIST_TOP + list_h, width);
            list.set_len(self.entries.len());
            list
        };
        let center = (width / 2.0).floor();
        self.widgets
            .set_position(Id::Back, center - 155.0, height - 32.0);
        self.widgets
            .set_position(Id::Done, center - 155.0 + 160.0, height - 32.0);
        if self.filled {
            self.list.set_scroll(self.list.max_scroll() - from_bottom);
        } else {
            self.filled = true;
            self.extend_log();
            self.list.set_scroll(self.list.max_scroll());
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
        let before = self.list.scroll();
        self.list.on_mouse_move(x, y);
        let after = self.list.scroll();
        self.check_top(after, before);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets
            .cursor()
            .or_else(|| self.list.cursor())
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        if let ListClick::Row { index, .. } = self.list.on_click(x, y) {
            // `MessageEntry.mouseClicked`: `setSelected(null)`, then the tick toggles.
            self.list.select(None);
            if let Some(Entry::Message {
                id,
                can_report: true,
                ..
            }) = self.entries.get(index)
            {
                self.report.toggle_reported(*id, &self.limits);
                let any = self.report.reported_messages() > 0;
                self.widgets.set_enabled(Id::Done, any);
            }
        }
        ScreenAction::None
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
    }

    /// `AbstractScrollArea.defaultSettings(ITEM_HEIGHT / 2)`.
    fn on_scroll(&mut self, delta: f32) {
        let target = self.list.scroll() - delta * ROW_H / 2.0;
        self.scroll_to(target);
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        self.list
            .draw(ui, |ui, index, row| self.draw_entry(ui, index, row));
        self.widgets.draw(ui);
        let center = (self.size.0 / 2.0).floor();
        let title = ui.tr("gui.chatSelection.title");
        ui.centered(title, center, 10.0, [1.0; 4]);
        let count = self.report.reported_messages().to_string();
        let max = self.limits.max_reported_message_count.to_string();
        let selected = Component::translatable(
            "gui.chatSelection.selected",
            vec![Component::text(count), Component::text(max)],
        );
        let selected = StyledText::from_component(&selected, ui.lang);
        draw_centered(ui, &selected, center, 26.0, [1.0; 4]);
        let mut y = self.list.bottom() + LINE_HEIGHT;
        for line in &self.context_lines {
            ui.centered(line, center, y, [1.0; 4]);
            y += LINE_HEIGHT;
        }
    }
}

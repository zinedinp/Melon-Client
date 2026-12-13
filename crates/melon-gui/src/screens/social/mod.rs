//! Vanilla `SocialInteractionsScreen`: the players of this server, hidden and blocked
//! players, and where reports start.

pub mod feed;
pub mod list;
pub mod options;
#[cfg(test)]
mod tests;

use std::collections::HashSet;

use melon_assets::i18n::Lang;
use melon_protocol::component::{Component, Style, TextColor};
use melon_settings::input::{Action, InputBind};
use uuid::Uuid;

use crate::face::draw_face;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::menu::confirm_link::confirm_link_screen;
use crate::screens::reporting::context::context;
use crate::screens::reporting::draft::draft_report_handled;
use crate::screens::reporting::player::ReportPlayerScreen;
use crate::screens::reporting::ui::{
    TOOLTIP_DELAY, TooltipDelay, draw_centered, draw_styled, formatted, styled,
};
use crate::text::{Format, StyledText};
use crate::widgets::button::Button;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::HeaderFooter;
use crate::widgets::scroll_list::{ListClick, ScrollList};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};
use feed::Feed;
use list::{Page, PlayerList, PlayerRow, Social};
use melon_core::math::argb;

/// `BG_WIDTH`, `IMAGE_WIDTH`, `MARGIN_Y`, `SEARCH_START`, `LIST_START`, `ITEM_HEIGHT`.
const BG_WIDTH: f32 = 236.0;
const IMAGE_WIDTH: f32 = 238.0;
const MARGIN_Y: f32 = 64.0;
const SEARCH_START: f32 = 72.0;
/// The search box's top.
const SEARCH_Y: f32 = 74.0;
const LIST_START: f32 = 88.0;
const ITEM_HEIGHT: f32 = 36.0;
/// `ContainerObjectSelectionList.getRowWidth`.
const ROW_WIDTH: f32 = 220.0;
/// The tabs' row.
const TABS_Y: f32 = 45.0;
/// `CommonLinks.BLOCKING_HELP`.
const BLOCKING_HELP: &str = "https://aka.ms/javablocking";
/// `PlayerEntry`'s colours.
const SKIN_SHADE: [f32; 4] = argb(0xBE00_0000);
const PLAYER_STATUS_COLOR: [f32; 4] = argb(0x8CFF_FFFF);
/// `BG_FILL`, `BG_FILL_REMOVED`.
const BG_FILL: [f32; 4] = argb(0xFF4A_4A4A);
const BG_FILL_REMOVED: [f32; 4] = argb(0xFF30_3030);
/// `PlayerEntry`'s sizes: the face, the padding, the buttons.
const SKIN_SIZE: f32 = 24.0;
const PADDING: f32 = 4.0;
const ICON: f32 = 20.0;

/// The game's social manager, and whom the reporting context's draft reports.
pub(crate) struct LiveSocial {
    pub(crate) draft_for: Option<Uuid>,
}

impl Social for LiveSocial {
    fn hidden(&self) -> Vec<Uuid> {
        melon_net::social::manager()
            .hidden()
            .iter()
            .copied()
            .collect()
    }

    fn is_blocked(&self, id: Uuid) -> bool {
        melon_net::social::manager().is_blocked(id)
    }

    fn has_draft_for(&self, id: Uuid) -> bool {
        self.draft_for == Some(id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    All,
    Hidden,
    Blocked,
    Search,
    BlockingHint,
    Done,
}

/// A row's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowButton {
    /// Hide or show, as the player is now.
    Mute,
    Report,
}

pub struct SocialInteractionsScreen {
    feed: Feed,
    list: PlayerList,
    scroll: ScrollList,
    page: Page,
    widgets: WidgetSet<Id>,
    /// `lastSearch`.
    last_search: String,
    /// The online players as last seen, for `onAddPlayer`/`onRemovePlayer`.
    online: HashSet<Uuid>,
    tooltip: TooltipDelay<(Uuid, RowButton)>,
    size: (f32, f32),
    mouse: (f32, f32),
}

impl SocialInteractionsScreen {
    #[must_use]
    pub fn new(feed: Feed) -> Self {
        let mut search = EditBox::new_search("gui.socialInteractions.search_hint", 200.0, 15.0);
        search.set_max_length(16);
        search.set_text_color(Some([1.0; 4]));
        let tab = |key| Button::sized(key, 0.0, 20.0);
        let mut widgets = WidgetSet::new()
            .with_button(Id::All, tab("gui.socialInteractions.tab_all"))
            .with_button(Id::Hidden, tab("gui.socialInteractions.tab_hidden"))
            .with_button(Id::Blocked, tab("gui.socialInteractions.tab_blocked"))
            .with_field(Id::Search, search)
            .with_button(
                Id::BlockingHint,
                Button::sized("gui.socialInteractions.blocking_hint", 200.0, 20.0),
            )
            .with_button(Id::Done, Button::sized("gui.done", 200.0, 20.0));
        widgets.focus(Id::Search);
        let online = feed
            .borrow()
            .online
            .iter()
            .map(|player| player.id)
            .collect();
        let mut screen = Self {
            feed,
            list: PlayerList::default(),
            scroll: ScrollList::new(ROW_WIDTH, ITEM_HEIGHT),
            page: Page::All,
            widgets,
            last_search: String::new(),
            online,
            tooltip: TooltipDelay::default(),
            size: (0.0, 0.0),
            mouse: (-1.0, -1.0),
        };
        screen.show_page(Page::All);
        screen
    }

    /// `windowHeight`.
    fn window_height(&self) -> f32 {
        (self.size.1 - 128.0 - 16.0).max(52.0)
    }

    /// `listEnd`.
    fn list_end(&self) -> f32 {
        80.0 + self.window_height() - 8.0
    }

    /// `marginX`.
    fn margin_x(&self) -> f32 {
        ((self.size.0 - IMAGE_WIDTH) / 2.0).floor()
    }

    /// `showPage`.
    fn show_page(&mut self, page: Page) {
        self.page = page;
        let feed = self.feed.borrow();
        let reporting = context();
        let social = LiveSocial {
            draft_for: reporting.draft_player(),
        };
        self.list.show_page(page, &feed, reporting.log(), &social);
        drop(reporting);
        drop(feed);
        self.scroll.set_len(self.list.rows.len());
        self.widgets
            .set_visible(Id::BlockingHint, page == Page::Blocked);
    }

    /// `checkSearchStringUpdate`.
    fn search_changed(&mut self) {
        let search = self.widgets.field(Id::Search).value().to_lowercase();
        if search != self.last_search {
            self.list.set_filter(search.clone());
            self.last_search = search;
            self.show_page(self.page);
        }
    }

    /// The row's area and its content area (`getContentX`...).
    fn content(&self, index: usize) -> Rect {
        let row = self.scroll.row_rect(index);
        Rect::new(row.x + 2.0, row.y + 2.0, row.w - 4.0, row.h - 4.0)
    }

    /// The list's clip: `enableScissor` starts 4 below its top.
    fn clip(&self) -> Rect {
        let top = LIST_START + 4.0;
        Rect::new(0.0, top, self.size.0, (self.list_end() - top).max(0.0))
    }

    /// `PlayerEntry`'s buttons: hide or show, then report.
    fn button_rect(&self, index: usize, button: RowButton) -> Rect {
        let content = self.content(index);
        let y = content.y + ((content.h - ICON) / 2.0).floor();
        let report_x = content.x + (content.w - ICON - PADDING);
        let x = match button {
            RowButton::Mute => report_x - ICON - PADDING,
            RowButton::Report => report_x,
        };
        Rect::new(x, y, ICON, ICON)
    }

    /// The row button under the mouse, if any.
    fn row_button_at(&self, x: f32, y: f32) -> Option<(usize, RowButton)> {
        if !self.clip().contains(x, y) {
            return None;
        }
        let own = self.feed.borrow().own;
        let index = (0..self.list.rows.len()).find(|&i| {
            let row = self.scroll.row_rect(i);
            y >= row.y && y < row.bottom()
        })?;
        if self.list.rows[index].id == own {
            return None;
        }
        [RowButton::Mute, RowButton::Report]
            .into_iter()
            .find(|&button| self.button_rect(index, button).contains(x, y))
            .map(|button| (index, button))
    }

    /// A row button pressed.
    fn press_row(&mut self, index: usize, button: RowButton, ctx: &ScreenContext) -> ScreenAction {
        let row = self.list.rows[index].clone();
        match button {
            RowButton::Mute => {
                let mut social = melon_net::social::manager();
                let hide = !social.is_hidden(row.id);
                let key = if hide {
                    social.hide(row.id);
                    "gui.socialInteractions.hidden_in_chat"
                } else {
                    social.show(row.id);
                    "gui.socialInteractions.shown_in_chat"
                };
                drop(social);
                // `onHiddenOrShown`: said in the chat.
                let message = Component::translatable(key, vec![Component::text(row.name)]);
                self.feed.borrow_mut().outbox.push(message);
                ctx.click();
                ScreenAction::None
            }
            RowButton::Report => {
                if !context().enabled() {
                    return ScreenAction::None;
                }
                ctx.click();
                let feed = self.feed.clone();
                let chat_disabled_or_blocked = !feed.borrow().receives_player_chat
                    || melon_net::social::manager().is_blocked(row.id);
                draft_report_handled(&self.feed, false, ctx, move |_| {
                    ScreenAction::open(ReportPlayerScreen::new(feed, row, chat_disabled_or_blocked))
                })
            }
        }
    }

    /// `onAddPlayer` / `onRemovePlayer` for the changes since the last look.
    fn follow_player_list(&mut self) {
        let feed = self.feed.borrow();
        let now: HashSet<Uuid> = feed.online.iter().map(|player| player.id).collect();
        if now == self.online {
            return;
        }
        let social = LiveSocial {
            draft_for: context().draft_player(),
        };
        for player in feed.online.iter().filter(|p| !self.online.contains(&p.id)) {
            self.list.add_player(
                player.id,
                &player.name,
                player.verifiable,
                self.page,
                &social,
            );
        }
        for &gone in self.online.difference(&now) {
            self.list.remove_player(gone);
        }
        drop(feed);
        self.online = now;
        self.scroll.set_len(self.list.rows.len());
    }

    /// `updateServerLabel`.
    fn server_label(&self, lang: &Lang) -> StyledText {
        let feed = self.feed.borrow();
        let count = feed.online.len();
        let key = if count > 1 {
            "gui.socialInteractions.server_label.multiple"
        } else {
            "gui.socialInteractions.server_label.single"
        };
        let label = Component::translatable(
            key,
            vec![
                Component::text(feed.server_name.clone()),
                Component::text(count.to_string()),
            ],
        );
        StyledText::from_component(&label, lang)
    }

    /// `getStatusComponent`.
    fn status_key(row: &PlayerRow) -> Option<&'static str> {
        let social = melon_net::social::manager();
        let hidden = social.is_hidden(row.id);
        let blocked = social.is_blocked(row.id);
        drop(social);
        match (blocked, hidden, row.removed) {
            (true, _, true) => Some("gui.socialInteractions.status_blocked_offline"),
            (false, true, true) => Some("gui.socialInteractions.status_hidden_offline"),
            (true, _, false) => Some("gui.socialInteractions.status_blocked"),
            (false, true, false) => Some("gui.socialInteractions.status_hidden"),
            (false, false, true) => Some("gui.socialInteractions.status_offline"),
            (false, false, false) => None,
        }
    }

    /// `PlayerEntry.extractContent`.
    fn draw_row(&self, ui: &mut Ui, index: usize, hovered: Option<(usize, RowButton)>) {
        let row = &self.list.rows[index];
        let content = self.content(index);
        let skin_x = content.x + PADDING;
        let skin_y = content.y + ((content.h - SKIN_SIZE) / 2.0).floor();
        let text_x = skin_x + SKIN_SIZE + PADDING;
        let text_y = if let Some(status) = Self::status_key(row) {
            ui.fill(content, BG_FILL_REMOVED);
            let y = content.y + ((content.h - 18.0) / 2.0).floor();
            let italic = styled(ui.lang.get(status), &formatted(&[Format::Italic]));
            draw_styled(ui, &italic, text_x, y + 12.0, PLAYER_STATUS_COLOR);
            y
        } else {
            ui.fill(content, BG_FILL);
            content.y + ((content.h - 9.0) / 2.0).floor()
        };
        let feed = self.feed.borrow();
        if let Some(skin) = feed.skin(row.id) {
            draw_face(
                ui.draw_list,
                skin.texture,
                [skin_x, skin_y],
                SKIN_SIZE,
                true,
                false,
                [1.0; 4],
            );
        }
        let own = feed.own;
        drop(feed);
        ui.text(&row.name, text_x, text_y, [1.0; 4]);
        if row.removed {
            ui.fill(Rect::new(skin_x, skin_y, SKIN_SIZE, SKIN_SIZE), SKIN_SHADE);
        }
        if row.id == own {
            return;
        }
        let sprites = &ui.assets.social;
        let hidden = melon_net::social::manager().is_hidden(row.id);
        let mute = if hidden { sprites.unmute } else { sprites.mute };
        let lit = |button| hovered == Some((index, button));
        let mute_rect = self.button_rect(index, RowButton::Mute);
        let report_rect = self.button_rect(index, RowButton::Report);
        let enabled = context().enabled();
        let mute_sprite = mute.get(true, lit(RowButton::Mute));
        let report_sprite = sprites
            .report
            .get(enabled, enabled && lit(RowButton::Report));
        ui.sprite(mute_sprite, mute_rect);
        ui.sprite(report_sprite, report_rect);
        if context().has_draft_for(row.id) {
            let draft = ui.assets.social.draft_report;
            ui.sprite(
                draft,
                Rect::new(report_rect.x + 5.0, report_rect.y + 1.0, 15.0, 15.0),
            );
        }
    }

    /// The tooltip of the row button the mouse rests on.
    fn draw_row_tooltip(&self, ui: &mut Ui) {
        let Some((id, button)) = self.tooltip.due(TOOLTIP_DELAY) else {
            return;
        };
        let Some(index) = self.list.rows.iter().position(|row| row.id == id) else {
            return;
        };
        let key = match button {
            RowButton::Mute if melon_net::social::manager().is_hidden(id) => {
                "gui.socialInteractions.tooltip.show"
            }
            RowButton::Mute => "gui.socialInteractions.tooltip.hide",
            RowButton::Report if context().enabled() => "gui.socialInteractions.tooltip.report",
            RowButton::Report => "gui.socialInteractions.tooltip.report.disabled",
        };
        let text = ui.tr(key);
        ui.widget_tooltip(text, self.mouse, self.button_rect(index, button));
    }
}

impl Screen for SocialInteractionsScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        self.size = ctx.size();
        let (width, height) = self.size;
        self.scroll.set_bounds(LIST_START, self.list_end(), width);
        let left = self.scroll.row_left();
        let right = left + ROW_WIDTH;
        let tab_w = (ROW_WIDTH / 3.0).floor();
        for id in [Id::All, Id::Hidden, Id::Blocked] {
            self.widgets.button_mut(id).w = tab_w;
        }
        let margin_x = self.margin_x();
        let hint_y = MARGIN_Y + self.window_height();
        let w = &mut self.widgets;
        w.set_position(Id::All, left, TABS_Y);
        w.set_position(
            Id::Hidden,
            ((left + right - tab_w) / 2.0).floor() + 1.0,
            TABS_Y,
        );
        w.set_position(Id::Blocked, right - tab_w + 1.0, TABS_Y);
        w.set_position(Id::Search, margin_x + 28.0, SEARCH_Y);
        w.set_position(Id::BlockingHint, (width / 2.0).floor() - 100.0, hint_y);
        let footer = HeaderFooter::DEFAULT;
        w.set_position(
            Id::Done,
            ((width - 200.0) / 2.0).floor(),
            footer.footer_button_y(height),
        );
    }

    fn tick(&mut self) {
        self.follow_player_list();
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
        self.scroll.on_mouse_move(x, y);
        let hovered = self
            .row_button_at(x, y)
            .map(|(index, button)| (self.list.rows[index].id, button));
        self.tooltip.hover(hovered);
    }

    fn cursor(&self) -> CursorKind {
        if let Some(cursor) = self.widgets.cursor().or_else(|| self.scroll.cursor()) {
            return cursor;
        }
        let enabled = context().enabled();
        match self.row_button_at(self.mouse.0, self.mouse.1) {
            Some((_, RowButton::Report)) if !enabled => CursorKind::Default,
            Some(_) => CursorKind::Pointer,
            None => CursorKind::Default,
        }
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.widgets.click(x, y) {
            let page = match id {
                Id::All => Page::All,
                Id::Hidden => Page::Hidden,
                Id::Blocked => Page::Blocked,
                Id::Search => return ScreenAction::None,
                Id::BlockingHint => {
                    ctx.click();
                    return ScreenAction::open(confirm_link_screen(BLOCKING_HELP.to_owned()));
                }
                Id::Done => {
                    ctx.click();
                    return ScreenAction::Back;
                }
            };
            ctx.click();
            self.show_page(page);
            return ScreenAction::None;
        }
        if y < LIST_START || y >= self.list_end() {
            return ScreenAction::None;
        }
        if self.scroll.on_click(x, y) == ListClick::Scrollbar {
            return ScreenAction::None;
        }
        self.scroll.select(None);
        match self.row_button_at(x, y) {
            Some((index, button)) => self.press_row(index, button, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.scroll.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.scroll.on_scroll(delta);
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Edited(Id::Search) => {
                self.search_changed();
                ScreenAction::None
            }
            KeyResult::Pressed(id) => {
                ctx.click();
                match id {
                    Id::All => self.show_page(Page::All),
                    Id::Hidden => self.show_page(Page::Hidden),
                    Id::Blocked => self.show_page(Page::Blocked),
                    Id::BlockingHint => {
                        return ScreenAction::open(confirm_link_screen(BLOCKING_HELP.to_owned()));
                    }
                    Id::Done => return ScreenAction::Back,
                    Id::Search => {}
                }
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    /// `keyPressed`: the social interactions key closes it, unless typing.
    fn on_key(&mut self, bind: &InputBind, ctx: &ScreenContext) -> Option<ScreenAction> {
        let typing = self.widgets.focused() == Some(Id::Search);
        let matches = ctx
            .config
            .input
            .binds
            .actions_for(bind)
            .any(|action| action == Action::SocialInteractions);
        (!typing && matches).then_some(ScreenAction::Back)
    }

    fn on_resume(&mut self, _ctx: &ScreenContext) {
        // `added`: drafts may have come or gone.
        self.show_page(self.page);
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let (width, _) = self.size;
        let margin_x = self.margin_x() + 3.0;
        let sprites = &ui.assets.social;
        let (background, search) = (sprites.background, sprites.search);
        ui.sprite(
            background,
            Rect::new(margin_x, MARGIN_Y, BG_WIDTH, self.window_height() + 16.0),
        );
        ui.sprite(search, Rect::new(margin_x + 10.0, 76.0, 12.0, 12.0));
        let title = ui.tr("gui.socialInteractions.title");
        ui.title(title, HeaderFooter::DEFAULT.title_y());
        let lang = ui.lang;
        // The tab of the page shown is underlined (`TAB_*_SELECTED`).
        let selected = match self.page {
            Page::All => Id::All,
            Page::Hidden => Id::Hidden,
            Page::Blocked => Id::Blocked,
        };
        let underline = formatted(&[Format::Underlined]);
        for id in [
            Id::All,
            Id::Hidden,
            Id::Blocked,
            Id::Search,
            Id::BlockingHint,
            Id::Done,
        ] {
            if id == Id::BlockingHint && self.page != Page::Blocked {
                continue;
            }
            if id == selected {
                let button = self.widgets.button(id);
                let text = styled(button.label.resolve(lang), &underline);
                button.draw_styled(ui, &text);
            } else {
                self.widgets.widget(id).draw(ui);
            }
        }
        let label = self.server_label(lang);
        ui.styled(&label, self.margin_x() + 8.0, 35.0, [1.0; 3]);
        let empty_y = f32::midpoint(SEARCH_START, self.list_end()).floor();
        if self.list.rows.is_empty() {
            let key = if !self.widgets.field(Id::Search).value().is_empty() {
                Some("gui.socialInteractions.search_empty")
            } else if self.page == Page::Hidden {
                Some("gui.socialInteractions.empty_hidden")
            } else if self.page == Page::Blocked {
                Some("gui.socialInteractions.empty_blocked")
            } else {
                None
            };
            if let Some(key) = key {
                let text = Component::translatable(key, Vec::new())
                    .with_style(Style::colored(TextColor::GRAY));
                let text = StyledText::from_component(&text, lang);
                draw_centered(ui, &text, (width / 2.0).floor(), empty_y, [1.0; 4]);
            }
        } else {
            let hovered = self.row_button_at(self.mouse.0, self.mouse.1);
            ui.clip(self.clip());
            for index in 0..self.list.rows.len() {
                let row = self.scroll.row_rect(index);
                if row.bottom() >= LIST_START && row.y <= self.list_end() {
                    self.draw_row(ui, index, hovered);
                }
            }
            ui.unclip();
            self.scroll.draw_scrollbar(ui);
        }
        self.draw_row_tooltip(ui);
    }

    /// `isPauseScreen`.
    fn is_pause_screen(&self) -> bool {
        false
    }
}

//! `SocialInteractionsScreen` (26.4's Other Players): the players of this server, and
//! the muted and blocked ones, in a panel like the friends overlay's. A player's row
//! opens their Player Options.

pub mod feed;
pub mod list;
pub mod options;
mod popup;
#[cfg(test)]
mod tests;

use std::collections::HashSet;

use melon_assets::i18n::Lang;
use melon_protocol::component::{ClickEvent, Component, Style, TextColor};
use melon_settings::input::{Action, InputBind};
use miraculix::cast::Cast;
use uuid::Uuid;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::friends::panel::{
    BUTTON, ENTRY_H, EntryRects, EntryState, IconButton, LIST_MARGIN, LIST_W, Look, OVERLAY_W,
    PanelLayout, RowHighlight, SEPARATOR_H, draw_entry, draw_icon_button, draw_light_background,
    draw_separator, draw_tab,
};
use crate::screens::friends::scroll::{ScrollArea, lines_height};
use crate::screens::reporting::context::context;
use crate::text::font::Font;
use crate::text::{self, StyledText};
use crate::widgets::dialog::DialogScreen;
use crate::widgets::edit_box::EditBox;
use crate::widgets::{Rect, Ui, Widget};
use feed::Feed;
use list::{Page, PlayerList, Shown, Social};
use options::PlayerOptionsScreen;

/// `TAB_BUTTON_WIDTH_2`, `TAB_BUTTON_WIDTH`, `TAB_BUTTON_WIDTH`.
const TAB_WIDTHS: [f32; 3] = [74.0, 73.0, 73.0];
/// `PlayerInteractionsTab.HEADER_VERTICAL_PADDING` and `WIDGET_SPACING`.
const HEADER_PADDING: f32 = 5.0;
const WIDGET_SPACING: f32 = 3.0;
/// The tab's header: the sort button and the search box padded, the separator.
pub(crate) const HEADER_H: f32 = HEADER_PADDING + BUTTON + HEADER_PADDING + SEPARATOR_H;
/// The search box: `getListContentWidth() - 20 - 3`.
pub(crate) const SEARCH_W: f32 = LIST_W - BUTTON - WIDGET_SPACING;
/// `SpacerElement.height(3)` above the rows.
const ROWS_TOP: f32 = 3.0;
/// `AbstractFriendsTab.MANAGE_ACCOUNT_FOOTER_MARGIN`.
const FOOTER_MARGIN: f32 = 6.0;
/// `FocusableTextWidget.DEFAULT_PADDING`.
const TEXT_PADDING: f32 = 4.0;
/// `EditBox`'s default `maxLength`.
const SEARCH_MAX: usize = 32;
/// `CommonLinks.BLOCKING_HELP`.
const BLOCKING_HELP: &str = "https://aka.ms/javablocking";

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

    fn is_hidden(&self, id: Uuid) -> bool {
        melon_net::social::manager().is_hidden(id)
    }

    fn has_draft_for(&self, id: Uuid) -> bool {
        self.draft_for == Some(id)
    }
}

/// The tabs' texts in the current language, wrapped for the list.
#[derive(Default)]
struct Texts {
    /// `EMPTY`, `EMPTY_MUTED`, `EMPTY_BLOCKED`, by page.
    empty: [Vec<StyledText>; 3],
    /// `EMPTY_SEARCH`.
    no_results: Vec<StyledText>,
    /// `MANAGE_ACCOUNT_FOOTER`.
    manage_footer: Vec<StyledText>,
}

impl Texts {
    fn new(lang: &Lang, font: &Font) -> Self {
        let gray = || Style::colored(TextColor::GRAY);
        // `MICROSOFT_ACCOUNT_LINK`.
        let link = Component::translatable("gui.player_interactions.empty_blocked.link", vec![])
            .with_style(Style {
                underlined: Some(true),
                click_event: Some(ClickEvent::OpenUrl {
                    url: BLOCKING_HELP.to_owned(),
                }),
                ..gray()
            });
        let lines = |key: &'static str, args: Vec<Component>| {
            let text = Component::translatable(key, args).with_style(gray());
            let text = StyledText::from_component(&text, lang);
            text::wrap(font, &text, LIST_W - TEXT_PADDING * 2.0)
        };
        Self {
            empty: [
                lines("gui.player_interactions.empty", vec![]),
                lines("gui.player_interactions.empty_muted", vec![]),
                lines("gui.player_interactions.empty_blocked", vec![link.clone()]),
            ],
            no_results: lines("gui.player_interactions.search.no_results", vec![]),
            manage_footer: lines("gui.player_interactions.manage_account_footer", vec![link]),
        }
    }
}

/// A text element's height: its lines inside the padding.
fn text_height(lines: &[StyledText]) -> f32 {
    lines_height(lines.len()) + TEXT_PADDING * 2.0
}

/// What the mouse is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Tab(Page),
    Sort,
    Search,
    /// `FriendEntry.profileButton`: the player's options.
    Profile(Uuid),
    /// A row elsewhere than its button.
    Row(Uuid),
    /// The text's link; `footer`: the manage account footer's.
    Link {
        footer: bool,
    },
}

pub struct SocialInteractionsScreen {
    feed: Feed,
    /// Opened from the pause menu, drawn over it (`backgroundScreen`).
    has_background: bool,
    list: PlayerList,
    page: Page,
    layout: PanelLayout,
    scroll: ScrollArea,
    texts: Texts,
    search: EditBox,
    /// `titleWidget`'s text.
    title: String,
    /// `allTabButton`'s count (`countAllPlayersExceptMe`).
    all_count: usize,
    /// The online players as last seen, for `onAddPlayer`/`onRemovePlayer`.
    online: HashSet<Uuid>,
    /// The player whose profile button has the focus (clicked on their row).
    focused: Option<Uuid>,
    mouse: (f32, f32),
}

impl SocialInteractionsScreen {
    /// `new SocialInteractionsScreen(backgroundScreen)`; `has_background`: over the
    /// pause menu.
    #[must_use]
    pub fn new(feed: Feed, has_background: bool) -> Self {
        let mut search = EditBox::new("gui.player_interactions.search", SEARCH_W, BUTTON);
        search.set_max_length(SEARCH_MAX);
        let online = feed
            .borrow()
            .online
            .iter()
            .map(|player| player.id)
            .collect();
        let mut screen = Self {
            feed,
            has_background,
            list: PlayerList::default(),
            page: Page::All,
            layout: PanelLayout::default(),
            scroll: ScrollArea::default(),
            texts: Texts::default(),
            search,
            title: String::new(),
            all_count: 0,
            online,
            focused: None,
            mouse: (-1.0, -1.0),
        };
        screen.refresh_lists();
        screen
    }

    /// `refreshLists`: `showPage`, and the All tab's count.
    fn refresh_lists(&mut self) {
        let feed = self.feed.borrow();
        let social = LiveSocial {
            draft_for: context().draft_player(),
        };
        let reporting = context();
        self.list
            .show_page(self.page, &feed, reporting.log(), &social);
        self.all_count = PlayerList::count_all_except_me(&feed, reporting.log());
        drop(reporting);
        drop(feed);
        if self
            .focused
            .is_some_and(|id| self.list.rows.iter().all(|row| row.id != id))
        {
            self.focused = None;
        }
        self.place_list();
    }

    /// The list's area: the tab's content under its header.
    fn list_area(&self) -> Rect {
        Rect::new(
            self.layout.x,
            self.layout.content_y + HEADER_H,
            OVERLAY_W,
            self.layout.content_h - HEADER_H,
        )
    }

    /// The text the list shows (instead of the rows, or the footer under them).
    fn text(&self) -> Option<(&[StyledText], bool)> {
        match self.list.shown {
            Shown::Empty => Some((&self.texts.empty[self.page.index()], false)),
            Shown::NoResults => Some((&self.texts.no_results, false)),
            Shown::Rows if self.page == Page::Blocked && self.list.filter_empty() => {
                Some((&self.texts.manage_footer, true))
            }
            Shown::Rows => None,
        }
    }

    /// The scrolled content's height, and its text's top in it.
    fn content(&self) -> (f32, f32) {
        let text_h = self.text().map_or(0.0, |(lines, _)| text_height(lines));
        if self.list.shown == Shown::Rows {
            let rows_h = ROWS_TOP + self.list.rows.len().nearest_as::<f32>() * ENTRY_H;
            if self.text().is_none() {
                return (rows_h, 0.0);
            }
            let top = rows_h + FOOTER_MARGIN;
            return (top + text_h, top);
        }
        // `showCenteredContent`: in the middle of the list.
        let height = self.list_area().h.max(text_h);
        (height, ((height - text_h) / 2.0).trunc())
    }

    /// The scroll area for the list as it is.
    fn place_list(&mut self) {
        let (height, _) = self.content();
        self.scroll.set(self.list_area(), height);
    }

    /// Row `index` on the screen.
    fn row_rect(&self, index: usize) -> Rect {
        let area = self.scroll.area();
        Rect::new(
            area.x + LIST_MARGIN,
            area.y - self.scroll.offset() + ROWS_TOP + index.nearest_as::<f32>() * ENTRY_H,
            LIST_W,
            ENTRY_H,
        )
    }

    /// The text element on the screen.
    fn text_rect(&self, lines: &[StyledText]) -> Rect {
        let area = self.scroll.area();
        let (_, top) = self.content();
        Rect::new(
            area.x + LIST_MARGIN,
            area.y - self.scroll.offset() + top,
            LIST_W,
            text_height(lines),
        )
    }

    fn tab_rect(&self, page: Page) -> Rect {
        self.layout.tab(&TAB_WIDTHS, page.index())
    }

    /// The header's row: the sort button, then the search box.
    fn sort_rect(&self) -> Rect {
        Rect::new(
            self.layout.x + LIST_MARGIN,
            self.layout.content_y + HEADER_PADDING,
            BUTTON,
            BUTTON,
        )
    }

    /// What is under `(x, y)`; links only with a `font` to find them.
    fn target_at(&self, x: f32, y: f32, font: Option<&Font>) -> Option<Target> {
        if let Some(page) = Page::ALL
            .into_iter()
            .find(|&page| self.tab_rect(page).contains(x, y))
        {
            return Some(Target::Tab(page));
        }
        if self.sort_rect().contains(x, y) {
            return Some(Target::Sort);
        }
        if self.search.contains(x, y) {
            return Some(Target::Search);
        }
        if !self.scroll.area().contains(x, y) {
            return None;
        }
        if self.list.shown == Shown::Rows {
            let row = self
                .list
                .rows
                .iter()
                .enumerate()
                .find(|&(index, _)| self.row_rect(index).contains(x, y));
            if let Some((index, row)) = row {
                let profile = EntryRects::of(self.row_rect(index), true).profile;
                return Some(if profile.contains(x, y) {
                    Target::Profile(row.id)
                } else {
                    Target::Row(row.id)
                });
            }
        }
        let (lines, footer) = self.text()?;
        let rect = self.text_rect(lines);
        (rect.contains(x, y) && link_at(font?, lines, rect, x, y))
            .then_some(Target::Link { footer })
    }

    /// `TabManager.setCurrentTab(tab, true)`: `selectTab`, the page shown.
    fn select_tab(&mut self, page: Page, ctx: &ScreenContext) {
        if self.page != page {
            ctx.click();
            self.page = page;
            self.focused = None;
            self.refresh_lists();
        }
    }

    /// `PlayerEntry`'s profile button: the player's Player Options over this.
    fn open_options(&self, id: Uuid) -> ScreenAction {
        self.list
            .rows
            .iter()
            .find(|row| row.id == id)
            .map_or(ScreenAction::None, |row| {
                ScreenAction::open(PlayerOptionsScreen::for_player(self.feed.clone(), row))
            })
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
        // `updateAllTabCount`.
        self.all_count = PlayerList::count_all_except_me(&feed, context().log());
        drop(feed);
        self.online = now;
        self.place_list();
    }

    /// `initializeTitleWidget`: the server's name in the title.
    fn title(&self, lang: &Lang) -> String {
        let feed = self.feed.borrow();
        if feed.server_name.is_empty() {
            lang.get("gui.player_interactions.title").to_owned()
        } else {
            lang.format("gui.player_interactions.title.full", &[&feed.server_name])
        }
    }

    /// The tab button's label.
    fn tab_label(&self, page: Page, lang: &Lang) -> String {
        match page {
            Page::All => lang.format(
                "gui.player_interactions.tab_all",
                &[&self.all_count.to_string()],
            ),
            Page::Muted => lang.get("gui.player_interactions.tab_muted").to_owned(),
            Page::Blocked => lang.get("gui.player_interactions.tab_blocked").to_owned(),
        }
    }

    /// `isInputCaptured`: the search box takes what is typed.
    fn typing(&self) -> bool {
        self.search.focused()
    }

    /// `PlayerInteractionsTab`'s header: the light background, sort button, search
    /// box and separator.
    fn draw_header(&self, ui: &mut Ui, hovered: Option<Target>) {
        let (x, y) = (self.layout.x, self.layout.content_y);
        draw_light_background(ui, Rect::new(x, y, OVERLAY_W, HEADER_H - SEPARATOR_H));
        let sort = self.list.sort();
        draw_icon_button(
            ui,
            self.sort_rect(),
            IconButton {
                look: Look::of(true, hovered == Some(Target::Sort), false),
                icon: sort.sprite(ui),
                size: (16.0, 16.0),
            },
        );
        self.search.draw(ui);
        draw_separator(ui, x, y + HEADER_H - SEPARATOR_H, OVERLAY_W);
    }

    /// The rows, or the text, clipped to the list.
    fn draw_list(&self, ui: &mut Ui, hovered: Option<Target>) {
        let area = self.scroll.area();
        ui.clip(area);
        if self.list.shown == Shown::Rows {
            let mouse_in = area.contains(self.mouse.0, self.mouse.1);
            for (index, row) in self.list.rows.iter().enumerate() {
                let y = ROWS_TOP + index.nearest_as::<f32>() * ENTRY_H;
                if !self.scroll.shows(y, ENTRY_H) {
                    continue;
                }
                let rect = self.row_rect(index);
                draw_entry(
                    ui,
                    rect,
                    (row.id, &row.name),
                    Some(row.status()),
                    EntryState {
                        highlight: RowHighlight::of(
                            mouse_in && rect.contains(self.mouse.0, self.mouse.1),
                            self.focused == Some(row.id),
                        ),
                        profile_hovered: hovered == Some(Target::Profile(row.id)),
                        removed: row.removed,
                    },
                );
            }
        }
        if let Some((lines, _)) = self.text() {
            draw_text(ui, lines, self.text_rect(lines));
        }
        ui.unclip();
        self.scroll.draw_scrollbar(ui);
    }
}

/// `PrivacyConfirmLinkScreen.confirmLinkNow(BLOCKING_HELP)`.
fn blocking_help_screen() -> DialogScreen {
    const BUTTON_W: f32 = 100.0;
    DialogScreen::new()
        .line("gui.privacy_link.title", [1.0, 1.0, 0.0, 1.0])
        .line("gui.privacy_link.message", [1.0; 4])
        .line(BLOCKING_HELP.to_owned(), [1.0; 4])
        .button("chat.link.open", BUTTON_W, |_| {
            ScreenAction::OpenUrl(BLOCKING_HELP.to_owned())
        })
        .button("chat.copy", BUTTON_W, |_| {
            ScreenAction::Copy(BLOCKING_HELP.to_owned())
        })
        .button("gui.cancel", BUTTON_W, |_| ScreenAction::Back)
}

/// Centred lines inside a `FocusableTextWidget`'s padding.
fn draw_text(ui: &mut Ui, lines: &[StyledText], rect: Rect) {
    let center = rect.x + (rect.w / 2.0).trunc();
    for (i, line) in lines.iter().enumerate() {
        let width = ui.styled_width(line);
        let y = rect.y + TEXT_PADDING + lines_height(i);
        ui.styled(line, center - (width / 2.0).trunc(), y, [1.0; 3]);
    }
}

/// Whether `(x, y)` is on a link of a text element at `rect`.
fn link_at(font: &Font, lines: &[StyledText], rect: Rect, x: f32, y: f32) -> bool {
    let row = ((y - rect.y - TEXT_PADDING) / 9.0).floor();
    if row < 0.0 {
        return false;
    }
    let Some(line) = lines.get(row.saturating_as::<usize>()) else {
        return false;
    };
    let center = rect.x + (rect.w / 2.0).trunc();
    let left = center - (text::width(font, line) / 2.0).trunc();
    text::style_at(font, line, x - left).is_some_and(|style| style.click.is_some())
}

impl Screen for SocialInteractionsScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        self.layout = PanelLayout::new(ctx.size());
        self.texts = Texts::new(ctx.lang, &ctx.assets.font);
        self.title = self.title(ctx.lang);
        self.search.set_position(
            self.layout.x + LIST_MARGIN + BUTTON + WIDGET_SPACING,
            self.layout.content_y + HEADER_PADDING,
        );
        self.place_list();
    }

    fn tick(&mut self) {
        self.follow_player_list();
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.search.update_hover(x, y);
        self.scroll.on_mouse_move(x, y);
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.scroll.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.scroll.on_scroll(delta);
    }

    fn cursor(&self) -> CursorKind {
        if let Some(cursor) = self.scroll.cursor() {
            return cursor;
        }
        match self.target_at(self.mouse.0, self.mouse.1, None) {
            Some(Target::Search) => CursorKind::Text,
            Some(Target::Tab(_) | Target::Sort | Target::Profile(_)) => CursorKind::Pointer,
            _ => CursorKind::Default,
        }
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        let target = self.target_at(x, y, Some(&ctx.assets.font));
        // `mouseClicked`: a click outside the panel closes it.
        if target.is_none() && self.layout.closes_at(x, y) {
            return ScreenAction::Back;
        }
        if target != Some(Target::Search) {
            self.search.set_focused(false);
        }
        if !matches!(target, Some(Target::Row(_) | Target::Profile(_))) {
            self.focused = None;
        }
        if self.scroll.on_click(x, y) {
            return ScreenAction::None;
        }
        match target {
            Some(Target::Tab(page)) => self.select_tab(page, ctx),
            Some(Target::Sort) => {
                ctx.click();
                let sort = self.list.sort().next();
                if self.list.set_sort(sort) {
                    self.refresh_lists();
                }
            }
            Some(Target::Search) => {
                self.search.click(x, y);
            }
            Some(Target::Profile(id)) => {
                ctx.click();
                return self.open_options(id);
            }
            // `FriendEntry.mouseClicked`: elsewhere on the row, its profile button
            // takes the focus.
            Some(Target::Row(id)) => self.focused = Some(id),
            Some(Target::Link { footer }) => {
                if footer {
                    ctx.click();
                }
                return ScreenAction::open(blocking_help_screen());
            }
            None => {}
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if let TextEvent::Tab { shift } = event
            && ctx.modifiers.control
        {
            // `TabNavigationBar.keyPressed`: Control+Tab cycles the tabs.
            let index = self.page.index() + if shift { 2 } else { 1 };
            self.select_tab(Page::ALL[index % Page::ALL.len()], ctx);
            return ScreenAction::None;
        }
        if matches!(event, TextEvent::Enter)
            && let Some(id) = self.focused
            && !self.typing()
        {
            ctx.click();
            return self.open_options(id);
        }
        if self.search.focused() && self.search.handle(&event) {
            // The responder: `FriendsListFilter.updateSearchFilter(value.trim())`.
            let filter = self.search.value();
            if self.list.update_filter(filter.trim()) {
                self.refresh_lists();
            }
        }
        ScreenAction::None
    }

    /// `keyPressed`: the Other Players key closes it unless typing; Control and
    /// a number selects a tab (`TabNavigationBar.keyPressed`).
    fn on_key(&mut self, bind: &InputBind, ctx: &ScreenContext) -> Option<ScreenAction> {
        let other_players = ctx
            .config
            .input
            .binds
            .actions_for(bind)
            .any(|action| action == Action::OtherPlayers);
        if !self.typing() && other_players {
            return Some(ScreenAction::Back);
        }
        if !ctx.modifiers.control {
            return None;
        }
        let digit = bind
            .name()
            .strip_prefix("key.keyboard.")
            .and_then(|key| key.parse::<usize>().ok())
            .filter(|&digit| digit <= 9)?;
        // `Math.floorMod(n - 1, 10)`, clamped to the tabs.
        let index = (digit + 9) % 10;
        self.select_tab(Page::ALL[index.min(Page::ALL.len() - 1)], ctx);
        Some(ScreenAction::None)
    }

    /// `added`: back from a player's options, the lists again.
    fn on_resume(&mut self, _ctx: &ScreenContext) {
        self.refresh_lists();
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        if !self.has_background {
            ui.menu_background();
        }
        ui.title(&self.title, PanelLayout::title_y());
        self.layout.draw_background(ui);
        let hovered = self.target_at(self.mouse.0, self.mouse.1, Some(ui.font()));
        for page in Page::ALL {
            let label = self.tab_label(page, ui.lang);
            draw_tab(
                ui,
                self.tab_rect(page),
                &label,
                self.page == page,
                hovered == Some(Target::Tab(page)),
            );
        }
        self.draw_header(ui, hovered);
        self.draw_list(ui, hovered);
        let (key, rect) = match hovered {
            Some(Target::Sort) => (self.list.sort().key(), self.sort_rect()),
            Some(Target::Profile(id)) => {
                let Some(index) = self.list.rows.iter().position(|row| row.id == id) else {
                    return;
                };
                let profile = EntryRects::of(self.row_rect(index), true).profile;
                ("gui.friends.player_options", profile)
            }
            _ => return,
        };
        let text = ui.tr(key);
        ui.widget_tooltip(text, self.mouse, rect);
    }

    fn draws_screen_below(&self) -> bool {
        self.has_background
    }
}

#[cfg(test)]
impl SocialInteractionsScreen {
    pub(super) fn layout(&self) -> PanelLayout {
        self.layout
    }

    pub(super) fn set_size(&mut self, size: (f32, f32)) {
        self.layout = PanelLayout::new(size);
        self.place_list();
    }

    pub(super) fn search_rect(&self) -> Rect {
        Rect::new(
            self.layout.x + LIST_MARGIN + BUTTON + WIDGET_SPACING,
            self.layout.content_y + HEADER_PADDING,
            SEARCH_W,
            BUTTON,
        )
    }

    pub(super) fn sort_at(&self) -> Rect {
        self.sort_rect()
    }

    pub(super) fn list_rect(&self) -> Rect {
        self.list_area()
    }

    pub(super) fn first_row(&self) -> Rect {
        self.row_rect(0)
    }

    pub(super) fn closes_at(&self, x: f32, y: f32) -> bool {
        self.target_at(x, y, None).is_none() && self.layout.closes_at(x, y)
    }
}

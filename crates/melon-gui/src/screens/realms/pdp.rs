//! `RealmsPdpScreen`: what Realms offers (the trial, friends, minigames, a private server), with
//! Buy or Try for Free under it, and the Realms header over it.

use std::sync::Arc;

use melon_protocol::component::{Component, Style};
use melon_services::realms::dto::RealmsNews;
use melon_services::realms::{ServerListData, Subscribed};
use miraculix::cast::Cast;

use super::common::FlowDone;
use super::common::header::{HeaderButton, RealmsHeader};
use super::common::list::{RowClick, RowList, content};
use super::common::screen::confirm_link;
use super::common::session::Realms;
use super::common::sprites::RealmsSprites;
use super::common::text::key_component;
use super::join_code::RealmsJoinRealmWithCodeScreen;
use super::main_screen::RealmsMainScreen;
use super::pending_invites::RealmsPendingInvitesScreen;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::sprite::GuiSprite;
use crate::text::{self, StyledText};
use crate::widgets::button::{Button, TexturesFn};
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

/// `CommonLinks.START_REALMS_TRIAL` and `BUY_REALMS`.
pub const START_REALMS_TRIAL_URL: &str = "https://aka.ms/startjavarealmstrial";
pub const BUY_REALMS_URL: &str = "https://aka.ms/BuyJavaRealms";

/// `RealmsPdpScreen.HEADER_HEIGHT`, `ROW_WIDTH`, `IMAGE_WIDTH`, `IMAGE_HEIGHT`, `SPACING`,
/// `TEXT_WIDTH`, `HEADER_BUTTON_SPACING`.
const HEADER_HEIGHT: f32 = 44.0;
const ROW_WIDTH: f32 = 290.0;
const IMAGE_WIDTH: f32 = 80.0;
const IMAGE_HEIGHT: f32 = 45.0;
const SPACING: f32 = 16.0;
const TEXT_WIDTH: f32 = 182.0;
const HEADER_BUTTON_SPACING: f32 = 4.0;
/// `PdpHeaderEntry.DESCRIPTION_ICON_SIZE`.
const DESCRIPTION_ICON_SIZE: f32 = 8.0;

/// A row of the list.
enum PdpEntry {
    /// `PdpHeaderEntry`: the trial title, its description with the trial icon when available.
    Header {
        title: Vec<StyledText>,
        subtitle: Option<Vec<StyledText>>,
        /// The unwrapped widths, for centring (`min(182, width)`).
        title_w: f32,
        subtitle_w: f32,
    },
    /// `PdpFeatureEntry`: a picture, a bold title, descriptions.
    Feature {
        image: fn(&crate::assets::GuiAssets) -> GuiSprite,
        title: Vec<StyledText>,
        descriptions: Vec<Vec<StyledText>>,
    },
}

fn height(lines: &[StyledText]) -> f32 {
    lines.len().nearest_as::<f32>() * 9.0
}

impl PdpEntry {
    /// `entryHeight()`.
    fn entry_height(&self) -> f32 {
        match self {
            Self::Header {
                title, subtitle, ..
            } => {
                let mut h = height(title) + 4.0;
                if let Some(subtitle) = subtitle {
                    h += 2.0 + height(subtitle);
                }
                h + SPACING
            }
            Self::Feature {
                title,
                descriptions,
                ..
            } => {
                let text = height(title)
                    + 4.0
                    + descriptions
                        .iter()
                        .map(|lines| 2.0 + height(lines))
                        .sum::<f32>();
                text.max(IMAGE_HEIGHT) + SPACING
            }
        }
    }

    fn draw(&self, ui: &mut Ui, rect: Rect) {
        let content = content(rect);
        let draw_lines = |ui: &mut Ui, lines: &[StyledText], x: f32, y: f32| -> f32 {
            let mut y = y;
            for line in lines {
                ui.styled(line, x, y, [1.0; 3]);
                y += 9.0;
            }
            y
        };
        match self {
            Self::Header {
                title,
                subtitle,
                title_w,
                subtitle_w,
            } => {
                let middle = content.x + (content.w / 2.0).floor();
                let title_x = middle - (title_w.min(TEXT_WIDTH) / 2.0).floor();
                let y = draw_lines(ui, title, title_x, content.y + 4.0) + 4.0;
                if let Some(subtitle) = subtitle {
                    let x = middle - (subtitle_w.min(TEXT_WIDTH) / 2.0).floor();
                    ui.sprite(
                        ui.assets.realms.trial_available,
                        Rect::new(x - 12.0, y, DESCRIPTION_ICON_SIZE, DESCRIPTION_ICON_SIZE),
                    );
                    draw_lines(ui, subtitle, x, y);
                }
            }
            Self::Feature {
                image,
                title,
                descriptions,
            } => {
                let y = content.y + 4.0;
                let sprite = image(ui.assets);
                ui.sprite(
                    sprite,
                    Rect::new(content.x + 4.0, y, IMAGE_WIDTH, IMAGE_HEIGHT),
                );
                let x = content.x + 4.0 + IMAGE_WIDTH + SPACING;
                let mut text_y = draw_lines(ui, title, x, y) + 4.0;
                for lines in descriptions {
                    text_y = draw_lines(ui, lines, x, text_y) + 2.0;
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Purchase,
    Back,
}

/// `RealmsPdpScreen`.
pub struct RealmsPdpScreen {
    session: Arc<Realms>,
    trial_available: bool,
    /// `openRealmsScreenWhenAvailable`: opened from the main screen in its place because the
    /// player had no realms; the main screen comes back once there are some.
    redirect: bool,
    header: RealmsHeader,
    list: RowList,
    entries: Vec<PdpEntry>,
    widgets: WidgetSet<Id>,
    /// The server list, watched while redirected here until the player has realms.
    servers: Option<Subscribed<ServerListData>>,
    invites: Subscribed<usize>,
    trial: Subscribed<bool>,
    news: Subscribed<RealmsNews>,
    /// The join-with-code flow: back to the main screen when it fires.
    joined: FlowDone,
    /// Rebuild the list and buttons at the next layout.
    stale: bool,
}

impl RealmsPdpScreen {
    /// `new RealmsPdpScreen(lastScreen, trialAvailable, openJoinRealmScreen,
    /// openRealmsScreenWhenAvailable)`; `redirect` when the main screen was replaced by this.
    #[must_use]
    pub fn new(session: Arc<Realms>, trial_available: bool, redirect: bool) -> Self {
        let (servers, invites, trial, news) = {
            let fetcher = session.fetcher();
            (
                redirect.then(|| fetcher.server_list_update_task.subscribe()),
                fetcher.pending_invites_task.subscribe(),
                fetcher.trial_availability_task.subscribe(),
                fetcher.news_task.subscribe(),
            )
        };
        Self {
            session,
            trial_available,
            redirect,
            header: RealmsHeader::new(),
            list: RowList::new(ROW_WIDTH, IMAGE_HEIGHT),
            entries: Vec::new(),
            widgets: Self::buttons(trial_available),
            servers,
            invites,
            trial,
            news,
            joined: FlowDone::new(),
            stale: false,
        }
    }

    /// The footer: Try for Free (a `RealmsButton`) or Buy, then Back.
    fn buttons(trial_available: bool) -> WidgetSet<Id> {
        let purchase = if trial_available {
            Button::sized("mco.pdp.tryForFree", BUTTON_W, BUTTON_H)
        } else {
            Button::sized("mco.selectServer.purchase", BUTTON_W, BUTTON_H)
        };
        WidgetSet::new()
            .with_button(Id::Purchase, purchase)
            .with_button(Id::Back, Button::sized("gui.back", BUTTON_W, BUTTON_H))
    }

    /// `PdpList`'s entries.
    fn build_entries(&self, ctx: &ScreenContext) -> Vec<PdpEntry> {
        let font = &ctx.assets.font;
        let styled = |key: &str, style: Style| {
            StyledText::from_component(
                &Component::translatable(key, Vec::new()).with_style(style),
                ctx.lang,
            )
        };
        let wrap = |text: &StyledText| text::wrap(font, text, TEXT_WIDTH);
        let underlined = Style {
            underlined: Some(true),
            ..Style::default()
        };
        let bold = Style {
            bold: Some(true),
            ..Style::default()
        };
        let trial_title = styled("mco.pdp.trial.title", underlined);
        let trial_description =
            StyledText::from_component(&key_component("mco.pdp.trial.description"), ctx.lang);
        let feature = |image, title: &str, descriptions: &[&str]| PdpEntry::Feature {
            image,
            title: wrap(&styled(title, bold.clone())),
            descriptions: descriptions
                .iter()
                .map(|key| wrap(&styled(key, Style::default())))
                .collect(),
        };
        vec![
            PdpEntry::Header {
                title: wrap(&trial_title),
                title_w: text::width(font, &trial_title),
                subtitle_w: text::width(font, &trial_description),
                subtitle: self.trial_available.then(|| wrap(&trial_description)),
            },
            feature(
                |assets| assets.realms.pdp_friends,
                "mco.pdp.friends.title",
                &["mco.pdp.friends.description"],
            ),
            feature(
                |assets| assets.realms.pdp_minigames,
                "mco.pdp.minigames.title",
                &["mco.pdp.minigames.description"],
            ),
            feature(
                |assets| assets.realms.pdp_private_server,
                "mco.pdp.private.title",
                &[
                    "mco.pdp.private.backups",
                    "mco.pdp.private.easyToManage",
                    "mco.pdp.private.worldSlots",
                    "mco.pdp.private.secure",
                ],
            ),
        ]
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Purchase if self.trial_available => {
                ScreenAction::open(confirm_link(START_REALMS_TRIAL_URL))
            }
            Id::Purchase => ScreenAction::open(confirm_link(BUY_REALMS_URL)),
            Id::Back => ScreenAction::Back,
        }
    }

    fn press_header(&mut self, button: HeaderButton, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match button {
            HeaderButton::JoinRealm => {
                self.joined = FlowDone::new();
                ScreenAction::open(RealmsJoinRealmWithCodeScreen::new(
                    Arc::clone(&self.session),
                    self.joined.clone(),
                ))
            }
            HeaderButton::PendingInvites => {
                ScreenAction::open(RealmsPendingInvitesScreen::new(Arc::clone(&self.session)))
            }
            HeaderButton::News => open_news(&self.session, &mut self.header),
        }
    }

    /// The main screen again: in place of this one when it replaced the main screen.
    fn back_to_main(&self) -> ScreenAction {
        if self.redirect {
            ScreenAction::Replace(Box::new(RealmsMainScreen::with_session(
                Arc::clone(&self.session),
                false,
            )))
        } else {
            ScreenAction::Back
        }
    }
}

/// `RealmsHeader.openNews`: the news link to confirm, the news marked read.
pub(super) fn open_news(session: &Realms, header: &mut RealmsHeader) -> ScreenAction {
    let unread = header.has_unread_news();
    let Some(link) = header.open_news() else {
        return ScreenAction::None;
    };
    if unread {
        session.fetcher().news_manager.mark_read();
    }
    ScreenAction::open(confirm_link(link))
}

impl Screen for RealmsPdpScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        if self.stale {
            self.stale = false;
            self.widgets = Self::buttons(self.trial_available);
        }
        // Try for Free is a `RealmsButton`.
        let realms_button: TexturesFn = RealmsSprites::realms_button;
        self.widgets.button_mut(Id::Purchase).textures =
            self.trial_available.then_some(realms_button);
        let join_w = ctx
            .assets
            .font
            .text_width(ctx.lang.get("mco.selectServer.joinRealm"));
        self.header
            .layout(width, HEADER_HEIGHT, HEADER_BUTTON_SPACING, join_w);
        self.entries = self.build_entries(ctx);
        let layout = HeaderFooter::new(HEADER_HEIGHT, HeaderFooter::DEFAULT.footer);
        self.list
            .set_bounds(layout.top(), layout.bottom(height), width);
        self.list
            .set_heights(self.entries.iter().map(PdpEntry::entry_height).collect());
        self.widgets.centered_row(
            &[Id::Purchase, Id::Back],
            width,
            layout.footer_button_y(height),
            8.0,
        );
    }

    /// `tick`: the subscriptions; the widgets again when the trial changed; the main screen
    /// once the player has realms.
    fn poll(&mut self) -> ScreenAction {
        if self.joined.is_done() {
            self.joined = FlowDone::new();
            self.session.refresh_server_list();
            return self.back_to_main();
        }
        if let Some(servers) = self.servers.as_mut().and_then(Subscribed::poll)
            && (!servers.server_list.is_empty() || !servers.available_snapshot_servers.is_empty())
        {
            // `openRealmsScreenWhenAvailable`, once.
            self.servers = None;
            return self.back_to_main();
        }
        if let Some(count) = self.invites.poll() {
            self.header.set_pending_invites(*count);
        }
        if let Some(available) = self.trial.poll()
            && *available != self.trial_available
        {
            self.trial_available = *available;
            self.stale = true;
        }
        if let Some(news) = self.news.poll() {
            let mut fetcher = self.session.fetcher();
            fetcher.news_manager.update_unread_news(&news);
            let link = fetcher.news_manager.news_link().map(str::to_owned);
            let unread = fetcher.news_manager.has_unread_news();
            drop(fetcher);
            self.header.set_news(link, unread);
        }
        if self.stale {
            // `rebuildWidgets`; `resize` clears `stale`.
            return ScreenAction::Rebuild;
        }
        ScreenAction::None
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.header.hover(x, y);
        self.list.on_mouse_move(x, y);
        self.widgets.hover(x, y);
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.list.on_scroll(delta);
    }

    fn cursor(&self) -> CursorKind {
        self.header
            .cursor()
            .or_else(|| self.widgets.cursor())
            .or_else(|| self.list.cursor())
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(button) = self.header.click(x, y) {
            return self.press_header(button, ctx);
        }
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        if let RowClick::Row { index, .. } = self.list.on_click(x, y) {
            self.list.select(Some(index));
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if let Some(button) = self.header.key(&event) {
            return self.press_header(button, ctx);
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn on_resume(&mut self, ctx: &ScreenContext) {
        if self.stale {
            self.resize(ctx);
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        self.list.draw(
            ui,
            |_| true,
            |ui, index, rect, _| {
                if let Some(entry) = self.entries.get(index) {
                    entry.draw(ui, rect);
                }
            },
        );
        self.header.draw(ui);
        self.widgets.draw(ui);
    }
}

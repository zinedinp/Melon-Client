//! `RealmsHeader`: the main screen's header row. Join Realm on the left, the logo in the
//! middle, the pending invites and news buttons with their badges on the right.

use super::screen::{LOGO_HEIGHT, LOGO_WIDTH, draw_logo};
use crate::assets::GuiAssets;
use crate::screen::{CursorKind, TextEvent};
use crate::sprite::GuiSprite;
use crate::widgets::button::Button;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui, Widget};

/// `RealmsHeader.CONTENT_WIDTH`.
const CONTENT_WIDTH: f32 = 308.0;
/// `NotificationButton.SIZE`, `SPRITE_SIZE`, `NOTIFICATION_SIZE`, `NOTIFICATION_X_OFFSET`,
/// `NOTIFICATION_Y_OFFSET`.
const SIZE: f32 = 20.0;
const SPRITE_SIZE: f32 = 14.0;
const NOTIFICATION_SIZE: f32 = 8.0;
const NOTIFICATION_X_OFFSET: f32 = -5.0;
const NOTIFICATION_Y_OFFSET: f32 = -3.0;
/// `NotificationButton.UNKNOWN_COUNT`: the news badge (`notification/more`).
pub const UNKNOWN_COUNT: usize = usize::MAX;

/// The header's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderButton {
    /// `joinRealmButton`: `mco.selectServer.joinRealm`.
    JoinRealm,
    /// `pendingInvitesButton`: opens `RealmsPendingInvitesScreen`.
    PendingInvites,
    /// `newsButton`: `openNews`.
    News,
}

/// `RealmsHeader`.
pub struct RealmsHeader {
    widgets: WidgetSet<HeaderButton>,
    pending_invites: usize,
    /// `newsLink`; the news badge shows while unread.
    news_link: Option<String>,
    unread_news: bool,
    logo: (f32, f32),
    mouse: (f32, f32),
}

impl Default for RealmsHeader {
    fn default() -> Self {
        Self::new()
    }
}

/// `NotificationButton.NOTIFICATION_ICONS[min(count, 6) - 1]`'s index.
#[must_use]
pub fn badge_index(count: usize) -> Option<usize> {
    (count != 0).then(|| count.min(6) - 1)
}

impl RealmsHeader {
    /// `new RealmsHeader(screen, openJoinRealmScreen)`.
    #[must_use]
    pub fn new() -> Self {
        let notification = |icon: fn(&GuiAssets) -> GuiSprite| {
            Button::icon("", icon, SIZE).with_icon_size(SPRITE_SIZE)
        };
        Self {
            widgets: WidgetSet::new()
                .with_button(
                    HeaderButton::JoinRealm,
                    Button::sized("mco.selectServer.joinRealm", 0.0, BUTTON_H),
                )
                .with_button(
                    HeaderButton::PendingInvites,
                    notification(|assets| assets.realms.invite),
                )
                .with_button(
                    HeaderButton::News,
                    notification(|assets| assets.realms.news),
                ),
            pending_invites: 0,
            news_link: None,
            unread_news: false,
            logo: (0.0, 0.0),
            mouse: (-1.0, -1.0),
        }
    }

    /// `createLayout(logo, headerHeight, buttonSpacing)`, centred in a header `header_h`
    /// tall across `width`: the join button left in a side cell, the logo centred, the
    /// notification buttons right in the other side cell.
    pub fn layout(&mut self, width: f32, header_h: f32, spacing: f32, join_text_w: f32) {
        let side_w = ((CONTENT_WIDTH - LOGO_WIDTH) / 2.0).floor();
        let left = ((width - CONTENT_WIDTH) / 2.0).floor();
        let join = self.widgets.button_mut(HeaderButton::JoinRealm);
        join.w = (join_text_w + 16.0).min(side_w);
        let button_y = ((header_h - SIZE) / 2.0).floor();
        self.widgets
            .set_position(HeaderButton::JoinRealm, left, button_y);
        self.logo = (left + side_w, ((header_h - LOGO_HEIGHT) / 2.0).floor());
        let buttons_w = SIZE * 2.0 + spacing;
        self.widgets.row(
            &[HeaderButton::PendingInvites, HeaderButton::News],
            left + CONTENT_WIDTH - buttons_w,
            button_y,
            spacing,
        );
    }

    /// `setPendingInvites`.
    pub fn set_pending_invites(&mut self, count: usize) {
        self.pending_invites = count;
    }

    /// `setNews(newsLink, hasUnreadNews)`.
    pub fn set_news(&mut self, link: Option<String>, unread: bool) {
        self.news_link = link;
        self.unread_news = unread;
    }

    /// The news link to open, if any (`openNews`); its badge goes.
    pub fn open_news(&mut self) -> Option<String> {
        let link = self.news_link.clone()?;
        self.unread_news = false;
        Some(link)
    }

    /// Whether the news badge shows (the caller marks the news read when opening them).
    #[must_use]
    pub fn has_unread_news(&self) -> bool {
        self.unread_news
    }

    /// `setJoinRealmButtonActive`.
    pub fn set_join_active(&mut self, active: bool) {
        self.widgets.set_enabled(HeaderButton::JoinRealm, active);
    }

    pub fn hover(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
    }

    #[must_use]
    pub fn cursor(&self) -> Option<CursorKind> {
        self.widgets.cursor()
    }

    /// The button clicked, if any.
    pub fn click(&mut self, x: f32, y: f32) -> Option<HeaderButton> {
        self.widgets.click(x, y)
    }

    /// Enter on a focused header button.
    pub fn key(&mut self, event: &TextEvent) -> Option<HeaderButton> {
        match self.widgets.key(event) {
            KeyResult::Pressed(button) => Some(button),
            _ => None,
        }
    }

    /// The badges' counts: invites, news (`Integer.MAX_VALUE` while unread).
    fn counts(&self) -> [(HeaderButton, usize); 2] {
        [
            (HeaderButton::PendingInvites, self.pending_invites),
            (
                HeaderButton::News,
                if self.unread_news { UNKNOWN_COUNT } else { 0 },
            ),
        ]
    }

    /// The logo, the buttons, their badges and tooltips.
    pub fn draw(&self, ui: &mut Ui) {
        draw_logo(ui, self.logo.0, self.logo.1);
        self.widgets.draw(ui);
        for (id, count) in self.counts() {
            let button = self.widgets.button(id);
            // `extractContents`: only on an active button.
            if !button.enabled {
                continue;
            }
            if let Some(index) = badge_index(count) {
                let sprite = ui.assets.friends.notifications[index];
                ui.sprite(
                    sprite,
                    Rect::new(
                        button.x + button.w + NOTIFICATION_X_OFFSET,
                        button.y + NOTIFICATION_Y_OFFSET,
                        NOTIFICATION_SIZE,
                        NOTIFICATION_SIZE,
                    ),
                );
            }
        }
        let tooltip = |id| match id {
            HeaderButton::PendingInvites if self.pending_invites == 0 => {
                Some("mco.invites.nopending")
            }
            HeaderButton::PendingInvites => Some("mco.invites.pending"),
            HeaderButton::News => Some("mco.news"),
            HeaderButton::JoinRealm => None,
        };
        for id in [HeaderButton::PendingInvites, HeaderButton::News] {
            let button = self.widgets.button(id);
            if Widget::rect(button).contains(self.mouse.0, self.mouse.1)
                && let Some(key) = tooltip(id)
            {
                let text = ui.tr(key).to_owned();
                ui.widget_tooltip(&text, self.mouse, Widget::rect(button));
            }
        }
    }

    /// The pending invite count shown.
    #[must_use]
    pub fn pending_invites(&self) -> usize {
        self.pending_invites
    }

    /// For tests: the join button's width.
    #[cfg(test)]
    fn join_width(&self) -> f32 {
        self.widgets.button(HeaderButton::JoinRealm).w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_count_up_to_more() {
        assert_eq!(badge_index(0), None);
        assert_eq!(badge_index(1), Some(0));
        assert_eq!(badge_index(5), Some(4));
        assert_eq!(badge_index(6), Some(5));
        assert_eq!(badge_index(UNKNOWN_COUNT), Some(5));
    }

    #[test]
    fn the_layout_centres_the_logo_between_the_side_cells() {
        let mut header = RealmsHeader::new();
        header.layout(428.0, 44.0, 4.0, 200.0);
        assert!(
            (header.join_width() - 90.0).abs() < f32::EPSILON,
            "capped at the side cell"
        );
        assert_eq!(header.logo, (60.0 + 90.0, 5.0));
        let invites = header.widgets.button(HeaderButton::PendingInvites);
        assert_eq!((invites.x, invites.y), (60.0 + 308.0 - 44.0, 12.0));
        header.layout(428.0, 44.0, 4.0, 50.0);
        assert!((header.join_width() - 66.0).abs() < f32::EPSILON);
        header.set_news(Some("https://news".into()), true);
        assert_eq!(header.counts()[1].1, UNKNOWN_COUNT);
        assert_eq!(header.open_news().as_deref(), Some("https://news"));
        assert!(!header.has_unread_news());
    }
}

//! `RealmsNotificationsScreen`: the icons the title screen draws on its Realms button (unseen
//! notifications, unread news, pending invites, a trial), and whether that button is active
//! (`TitleScreen.getMultiplayerDisabledReason`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use melon_services::realms::dto::{RealmsNews, RealmsNotification};
use melon_services::realms::{AvailabilityResult, Subscribed};
use melon_services::{BanDetails, UserFlags, UserProperties};

use super::common::session::{self, Realms};
use super::common::util::Pending;
use crate::screen::ScreenContext;
use crate::widgets::{Rect, Ui};

/// `RealmsNotificationsScreen.trialAvailable`, `hasUnreadNews`, `hasUnseenNotifications`:
/// static in vanilla, kept across title screens.
static TRIAL_AVAILABLE: AtomicBool = AtomicBool::new(false);
static HAS_UNREAD_NEWS: AtomicBool = AtomicBool::new(false);
static HAS_UNSEEN_NOTIFICATIONS: AtomicBool = AtomicBool::new(false);

/// `showAll`'s subscriptions (`Options.realmsNotifications`, which Melon doesn't have, taken
/// as on).
struct Subscriptions {
    invites: Subscribed<usize>,
    trial: Subscribed<bool>,
    news: Subscribed<RealmsNews>,
    notifications: Subscribed<Vec<RealmsNotification>>,
}

/// `RealmsNotificationsScreen`, owned by the title screen.
#[derive(Default)]
pub struct RealmsNotificationsScreen {
    session: Option<Arc<Realms>>,
    /// `validClient`: the availability check, then its answer.
    availability: Option<Pending<AvailabilityResult>>,
    valid_client: bool,
    subscriptions: Option<Subscriptions>,
    /// `numberOfPendingInvites`.
    pending_invites: usize,
}

impl RealmsNotificationsScreen {
    /// `new RealmsNotificationsScreen()`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `init` (and the session made on first use): the availability checked once;
    /// `forceUpdate` of the subscriptions.
    pub fn init(&mut self, ctx: &ScreenContext) {
        if self.session.is_none() {
            self.session = session::session(ctx);
            self.availability = self
                .session
                .as_ref()
                .map(|realms| realms.check_availability());
        }
        if let Some(subscriptions) = &mut self.subscriptions
            && let Some(count) = subscriptions.invites.force()
        {
            self.pending_invites = *count;
        }
    }

    /// `added()`: the notifications fetched again whenever the title screen shows.
    pub fn added(&self) {
        if let Some(realms) = &self.session {
            realms.fetcher().notifications_task.reset();
        }
    }

    /// `tick`: the subscriptions made once the client is known valid, then polled.
    pub fn tick(&mut self) {
        if let Some(result) = self.availability.as_mut().and_then(Pending::poll) {
            self.availability = None;
            self.valid_client = result.is_ok_and(|result| result.is_success());
        }
        if !self.valid_client {
            return;
        }
        let Some(realms) = &self.session else {
            return;
        };
        let subscriptions = self.subscriptions.get_or_insert_with(|| {
            let fetcher = realms.fetcher();
            Subscriptions {
                invites: fetcher.pending_invites_task.subscribe(),
                trial: fetcher.trial_availability_task.subscribe(),
                news: fetcher.news_task.subscribe(),
                notifications: fetcher.notifications_task.subscribe(),
            }
        });
        if let Some(count) = subscriptions.invites.poll() {
            self.pending_invites = *count;
        }
        if let Some(trial) = subscriptions.trial.poll() {
            TRIAL_AVAILABLE.store(*trial, Ordering::Relaxed);
        }
        if let Some(news) = subscriptions.news.poll() {
            let mut fetcher = realms.fetcher();
            fetcher.news_manager.update_unread_news(&news);
            HAS_UNREAD_NEWS.store(fetcher.news_manager.has_unread_news(), Ordering::Relaxed);
        }
        if let Some(notifications) = subscriptions.notifications.poll() {
            HAS_UNSEEN_NOTIFICATIONS.store(
                notifications.iter().any(|notification| !notification.seen),
                Ordering::Relaxed,
            );
        }
    }

    /// The session, once made (for the Realms button).
    #[must_use]
    pub fn session(&self) -> Option<Arc<Realms>> {
        self.session.clone()
    }

    /// `extractIcons`, right-aligned in the Realms button `button`.
    pub fn draw(&self, ui: &mut Ui, button: Rect) {
        if !self.valid_client {
            return;
        }
        let state = IconState {
            unseen_notifications: HAS_UNSEEN_NOTIFICATIONS.load(Ordering::Relaxed),
            unread_news: HAS_UNREAD_NEWS.load(Ordering::Relaxed),
            pending_invites: self.pending_invites,
            trial_available: TRIAL_AVAILABLE.load(Ordering::Relaxed),
        };
        let sprites = &ui.assets.realms;
        let placed: Vec<_> = icons(state, button)
            .into_iter()
            .map(|(icon, rect)| {
                let sprite = match icon {
                    Icon::UnseenNotification => sprites.unseen_notification,
                    Icon::News => sprites.news,
                    Icon::Invite => sprites.invite,
                    Icon::TrialAvailable => sprites.trial_available,
                };
                (sprite, rect)
            })
            .collect();
        for (sprite, rect) in placed {
            ui.sprite(sprite, rect);
        }
    }
}

/// What the icons show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IconState {
    pub unseen_notifications: bool,
    pub unread_news: bool,
    pub pending_invites: usize,
    pub trial_available: bool,
}

/// An icon on the Realms button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    UnseenNotification,
    News,
    Invite,
    TrialAvailable,
}

/// `extractIcons`' layout: from 3 inside the button's right edge leftwards, 16 apart; the
/// unseen dot 10x10 at `baseY + 3`, news and invites 14x14 at `baseY + 1`, the trial 8x8 at
/// `baseY + 4`, `baseY` being 2 below the button's top (`showOldNotifications` is always on).
#[must_use]
pub fn icons(state: IconState, button: Rect) -> Vec<(Icon, Rect)> {
    let base_y = button.y + 2.0;
    let mut right = button.x + button.w - 3.0;
    let mut out = Vec::new();
    if state.unseen_notifications {
        out.push((
            Icon::UnseenNotification,
            Rect::new(right - 12.0, base_y + 3.0, 10.0, 10.0),
        ));
        right -= 16.0;
    }
    if state.unread_news {
        out.push((
            Icon::News,
            Rect::new(right - 14.0, base_y + 1.0, 14.0, 14.0),
        ));
        right -= 16.0;
    }
    if state.pending_invites != 0 {
        out.push((
            Icon::Invite,
            Rect::new(right - 14.0, base_y + 1.0, 14.0, 14.0),
        ));
        right -= 16.0;
    }
    if state.trial_available {
        out.push((
            Icon::TrialAvailable,
            Rect::new(right - 10.0, base_y + 4.0, 8.0, 8.0),
        ));
    }
    out
}

/// `TitleScreen.getMultiplayerDisabledReason`: why Multiplayer and Realms are off, if they
/// are (`Minecraft.allowsMultiplayer`: the `SERVERS_ALLOWED` flag, no multiplayer ban). Name
/// bans aren't known to Melon. Without properties (not fetched yet, or none) they are on.
#[must_use]
pub fn multiplayer_disabled_reason(properties: Option<&UserProperties>) -> Option<&'static str> {
    let properties = properties?;
    if let Some(ban) = properties.banned_scopes.get(BanDetails::MULTIPLAYER_SCOPE) {
        return Some(if ban.expires.is_some() {
            "title.multiplayer.disabled.banned.temporary"
        } else {
            "title.multiplayer.disabled.banned.permanent"
        });
    }
    (!properties.flag(UserFlags::SERVERS_ALLOWED)).then_some("title.multiplayer.disabled")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn icons_line_up_from_the_right() {
        let button = Rect::new(100.0, 50.0, 200.0, 20.0);
        assert_eq!(icons(IconState::default(), button), Vec::new());
        let all = IconState {
            unseen_notifications: true,
            unread_news: true,
            pending_invites: 2,
            trial_available: true,
        };
        assert_eq!(
            icons(all, button),
            vec![
                (Icon::UnseenNotification, Rect::new(285.0, 55.0, 10.0, 10.0)),
                (Icon::News, Rect::new(267.0, 53.0, 14.0, 14.0)),
                (Icon::Invite, Rect::new(251.0, 53.0, 14.0, 14.0)),
                (Icon::TrialAvailable, Rect::new(239.0, 56.0, 8.0, 8.0)),
            ]
        );
        let trial = IconState {
            trial_available: true,
            ..IconState::default()
        };
        assert_eq!(
            icons(trial, button),
            vec![(Icon::TrialAvailable, Rect::new(287.0, 56.0, 8.0, 8.0))]
        );
    }

    #[test]
    fn multiplayer_needs_the_flag_and_no_ban() {
        assert_eq!(multiplayer_disabled_reason(None), None);
        let allowed = UserProperties::offline();
        assert_eq!(multiplayer_disabled_reason(Some(&allowed)), None);
        let flagless = UserProperties {
            flags: UserFlags::empty(),
            banned_scopes: HashMap::new(),
        };
        assert_eq!(
            multiplayer_disabled_reason(Some(&flagless)),
            Some("title.multiplayer.disabled")
        );
        let mut banned = UserProperties::offline();
        banned.banned_scopes.insert(
            BanDetails::MULTIPLAYER_SCOPE.to_owned(),
            BanDetails {
                id: None,
                expires: None,
                reason: None,
                reason_message: None,
            },
        );
        assert_eq!(
            multiplayer_disabled_reason(Some(&banned)),
            Some("title.multiplayer.disabled.banned.permanent")
        );
    }
}

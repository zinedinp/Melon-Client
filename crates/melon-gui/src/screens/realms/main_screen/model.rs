//! `RealmsMainScreen`'s model, apart from drawing: the rows (`RealmSelectionList`), the
//! selection kept across refreshes, the footer's button states, the status lights, the renew
//! link and the notifications to mark seen or show as a popup.

use std::collections::HashSet;
use std::hash::BuildHasher;

use melon_protocol::component::Component;
use melon_services::realms::RealmsMessage;
use melon_services::realms::dto::{
    InfoPopup, NotificationKind, RealmsNotification, RealmsServer, State,
};
use uuid::Uuid;

use super::super::common::screen::{COLOR_RED, EXPIRATION_NOTIFICATION_DAYS};
use super::super::common::text::{colored, key_component, key_with};
use crate::widgets::Rect;

/// `RealmsMainScreen.LayoutState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutState {
    /// The server list not in yet: `LoadingDotsWidget`.
    Loading,
    /// No realms, no snapshot realms to make, no notifications: the picture and
    /// `mco.selectServer.noRealms`.
    NoRealms,
    /// The list and every footer button.
    List,
}

/// `updateLayout()`: the list unless there is nothing at all to show.
#[must_use]
pub fn layout_state(
    loaded: bool,
    servers: usize,
    snapshot_servers: usize,
    notifications: usize,
) -> LayoutState {
    if !loaded {
        LayoutState::Loading
    } else if servers == 0 && snapshot_servers == 0 && notifications == 0 {
        LayoutState::NoRealms
    } else {
        LayoutState::List
    }
}

/// A row of `RealmSelectionList`.
#[derive(Clone, Debug)]
pub enum Entry {
    /// `NotificationMessageEntry`: a `VisitUrl` notification with its link button.
    Notification {
        uuid: Uuid,
        /// `VisitUrl.getMessage()`.
        message: RealmsMessage,
        /// `buildOpenLinkButton`'s label.
        button: RealmsMessage,
        url: String,
        dismissable: bool,
    },
    /// `AvailableSnapshotEntry`: a release realm whose snapshot realm can be made.
    AvailableSnapshot(RealmsServer),
    /// `ParentEntry`: a release realm in a snapshot client, not playable from here.
    Parent(RealmsServer),
    /// `ServerEntry`.
    Server(RealmsServer),
}

impl Entry {
    /// `getSelectedServer()`'s part: only a [`Entry::Server`] is a server to act on.
    #[must_use]
    pub fn server(&self) -> Option<&RealmsServer> {
        match self {
            Self::Server(server) => Some(server),
            _ => None,
        }
    }

    /// What a refresh selects the row again by.
    #[must_use]
    pub fn key(&self) -> Option<SelectionKey> {
        match self {
            Self::Notification { message, .. } => Some(SelectionKey::Notification(message.clone())),
            Self::Server(server) => Some(SelectionKey::Server(server.id)),
            Self::AvailableSnapshot(_) | Self::Parent(_) => None,
        }
    }
}

/// `refreshEntries`' `previouslySelected`: a notification by its text, a server by its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionKey {
    Notification(RealmsMessage),
    Server(i64),
}

/// `RealmSelectionList.refreshEntries`: the first `VisitUrl` notification, an
/// `AvailableSnapshotEntry` per snapshot realm to make, then the realms; a snapshot client
/// shows its release realms as parents and leaves out uninitialized ones. Also the
/// notification shown, to mark seen.
#[must_use]
pub fn build_entries(
    notifications: &[RealmsNotification],
    snapshot_servers: &[RealmsServer],
    servers: &[RealmsServer],
    snapshot: bool,
) -> (Vec<Entry>, Option<Uuid>) {
    let mut entries = Vec::new();
    let mut shown = None;
    let visit_url = notifications
        .iter()
        .find_map(|notification| match &notification.kind {
            NotificationKind::VisitUrl(visit_url) => Some((notification, visit_url)),
            _ => None,
        });
    if let Some((notification, visit_url)) = visit_url {
        entries.push(Entry::Notification {
            uuid: notification.uuid,
            message: visit_url.message(),
            button: visit_url.button_label(),
            url: visit_url.url.clone(),
            dismissable: notification.dismissable,
        });
        shown = Some(notification.uuid);
    }
    entries.extend(
        snapshot_servers
            .iter()
            .cloned()
            .map(Entry::AvailableSnapshot),
    );
    for server in servers {
        if snapshot && !server.is_snapshot_realm() {
            if server.state == State::Uninitialized {
                continue;
            }
            entries.push(Entry::Parent(server.clone()));
        } else {
            entries.push(Entry::Server(server.clone()));
        }
    }
    (entries, shown)
}

/// The row a refresh selects again, if the previously selected one is still there.
#[must_use]
pub fn restore_selection(entries: &[Entry], previous: Option<&SelectionKey>) -> Option<usize> {
    let previous = previous?;
    entries
        .iter()
        .position(|entry| entry.key().as_ref() == Some(previous))
}

/// `markNotificationsAsSeen`: the unseen ones not already marked (or being marked).
#[must_use]
pub fn notifications_to_mark<'a, S: BuildHasher>(
    notifications: impl IntoIterator<Item = &'a RealmsNotification>,
    handled: &HashSet<Uuid, S>,
) -> Vec<Uuid> {
    notifications
        .into_iter()
        .filter(|notification| !notification.seen && !handled.contains(&notification.uuid))
        .map(|notification| notification.uuid)
        .collect()
}

/// The `InfoPopup` the notifications callback opens: the first whose title the language has
/// (`buildScreen` returns `null` for the others).
#[must_use]
pub fn first_info_popup(
    notifications: &[RealmsNotification],
    has_key: impl Fn(&str) -> bool,
) -> Option<(&RealmsNotification, &InfoPopup)> {
    notifications
        .iter()
        .find_map(|notification| match &notification.kind {
            NotificationKind::InfoPopup(popup) if has_key(&popup.title.translation_key) => {
                Some((notification, popup))
            }
            NotificationKind::InfoPopup(popup) => {
                melon_base::warn!(
                    "Realms info popup had title with no available translation: {}",
                    popup.title.translation_key
                );
                None
            }
            _ => None,
        })
}

/// `updateButtonStates`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "one per footer button")]
pub struct ButtonStates {
    pub play: bool,
    /// The play button's `RealmsServer.WORLD_CLOSED_COMPONENT` tooltip.
    pub play_closed_tooltip: bool,
    pub renew: bool,
    pub leave: bool,
    pub configure: bool,
    /// The add realm and join realm buttons: off while loading.
    pub add_realm: bool,
}

/// `updateButtonStates` for the selected server (`None` when the selection is no server).
#[must_use]
pub fn button_states(
    selected: Option<&RealmsServer>,
    local_player: Uuid,
    state: LayoutState,
) -> ButtonStates {
    let add_realm = state != LayoutState::Loading;
    let Some(server) = selected else {
        return ButtonStates {
            add_realm,
            ..ButtonStates::default()
        };
    };
    let owned = server.owner_uuid == local_player;
    let play = server.should_play_button_be_active(local_player);
    ButtonStates {
        play,
        play_closed_tooltip: !play && server.state == State::Closed,
        // `shouldRenewButtonBeActive`, `shouldLeaveButtonBeActive`,
        // `shouldConfigureButtonBeActive`.
        renew: server.expired && owned,
        leave: !owned,
        configure: owned && server.state != State::Uninitialized,
        add_realm,
    }
}

/// `Entry.extractStatusLights`' light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusLight {
    Expired,
    Closed,
    /// An owned realm with fewer than 7 days left.
    ExpiresSoon {
        days_left: i32,
    },
    Open,
}

/// The light a realm shows, if any.
#[must_use]
pub fn status_light(server: &RealmsServer, local_player: Uuid) -> Option<StatusLight> {
    if server.expired {
        Some(StatusLight::Expired)
    } else if server.state == State::Closed {
        Some(StatusLight::Closed)
    } else if server.owner_uuid == local_player && server.days_left < EXPIRATION_NOTIFICATION_DAYS {
        Some(StatusLight::ExpiresSoon {
            days_left: server.days_left,
        })
    } else if server.state == State::Open {
        Some(StatusLight::Open)
    } else {
        None
    }
}

impl StatusLight {
    /// Its tooltip.
    #[must_use]
    pub fn tooltip(self) -> Component {
        match self {
            Self::Expired => key_component("mco.selectServer.expired"),
            Self::Closed => key_component("mco.selectServer.closed"),
            Self::ExpiresSoon { days_left } if days_left <= 0 => {
                key_component("mco.selectServer.expires.soon")
            }
            Self::ExpiresSoon { days_left: 1 } => key_component("mco.selectServer.expires.day"),
            Self::ExpiresSoon { days_left } => key_with(
                "mco.selectServer.expires.days",
                vec![Component::text(days_left.to_string())],
            ),
            Self::Open => key_component("mco.selectServer.open"),
        }
    }
}

/// `CommonLinks.EXTEND_REALMS_LINK`.
pub const EXTEND_REALMS_URL: &str = "https://aka.ms/ExtendJavaRealms";

/// `CommonLinks.extendRealms(subscriptionId, profileId, reference)`: `onRenew`'s link, `ref`
/// telling an expired trial from an expired realm.
#[must_use]
pub fn extend_realms_url(
    subscription_id: Option<&str>,
    profile: Uuid,
    expired_trial: bool,
) -> String {
    let Some(subscription_id) = subscription_id else {
        return EXTEND_REALMS_URL.to_owned();
    };
    let reference = if expired_trial {
        "expiredTrial"
    } else {
        "expiredRealm"
    };
    format!(
        "{EXTEND_REALMS_URL}?subscriptionId={subscription_id}&profileId={}&ref={reference}",
        profile.simple()
    )
}

/// `getOwnedNonExpiredRealmIds`: the realms whose regions the ping results are for.
#[must_use]
pub fn owned_non_expired_ids(servers: &[RealmsServer], local_player: Uuid) -> Vec<i64> {
    servers
        .iter()
        .filter(|server| server.owner_uuid == local_player && !server.expired)
        .map(|server| server.id)
        .collect()
}

/// `RealmsMainScreen.getGameModeComponent`: `None` for an id `GameType` doesn't know.
#[must_use]
pub fn game_mode_component(game_mode: i32, hardcore: bool) -> Option<Component> {
    let name = match game_mode {
        0 => "survival",
        1 => "creative",
        2 => "adventure",
        3 => "spectator",
        _ => return None,
    };
    Some(if hardcore {
        colored(key_component("gameMode.hardcore"), COLOR_RED)
    } else {
        key_component(&format!("gameMode.{name}"))
    })
}

/// `GameType.isValidId`.
#[must_use]
pub fn is_valid_game_mode(game_mode: i32) -> bool {
    (0..=3).contains(&game_mode)
}

/// `NotificationMessageEntry.HEIGHT_WITHOUT_TEXT`, `PADDING`, `SIDE_MARGINS`.
pub const NOTIFICATION_HEIGHT_WITHOUT_TEXT: f32 = 38.0;
const NOTIFICATION_PADDING: f32 = 7.0;
const NOTIFICATION_SIDE_MARGINS: f32 = 40.0;
/// `CrossButton`'s size; `ImageWidget.sprite(20, 20, INFO_SPRITE)`; a `Button.builder`'s
/// default width.
const CROSS_SIZE: f32 = 14.0;
const INFO_SIZE: f32 = 20.0;
const LINK_BUTTON_W: f32 = 150.0;

/// `NotificationMessageEntry.textWidth(rowWidth)`.
#[must_use]
pub fn notification_text_width(row_width: f32) -> f32 {
    row_width - 2.0 * NOTIFICATION_SIDE_MARGINS
}

/// Where `NotificationMessageEntry`'s grid puts its parts, from the content's top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotificationLayout {
    pub info: Rect,
    /// The text's column: lines centred in it from its top.
    pub text: Rect,
    pub cross: Rect,
    pub button: Rect,
}

impl NotificationLayout {
    /// The grid: the info icon (padded 7 left and top) and a 40 spacer in column 0, the text
    /// (padded 7 on top) in column 1, a 40 spacer and the cross (right-aligned, padded 7 top
    /// and right) in column 2; the link button centred under the text, padded 4.
    #[must_use]
    pub fn new(content: Rect, row_width: f32, message_h: f32) -> Self {
        let text_w = notification_text_width(row_width);
        let row0_h = (NOTIFICATION_PADDING + INFO_SIZE)
            .max(NOTIFICATION_PADDING + message_h)
            .max(NOTIFICATION_PADDING + CROSS_SIZE);
        let text_x = content.x + NOTIFICATION_SIDE_MARGINS;
        let cross_right = text_x + text_w + NOTIFICATION_SIDE_MARGINS - NOTIFICATION_PADDING;
        Self {
            info: Rect::new(
                content.x + NOTIFICATION_PADDING,
                content.y + NOTIFICATION_PADDING,
                INFO_SIZE,
                INFO_SIZE,
            ),
            text: Rect::new(text_x, content.y + NOTIFICATION_PADDING, text_w, message_h),
            cross: Rect::new(
                cross_right - CROSS_SIZE,
                content.y + NOTIFICATION_PADDING,
                CROSS_SIZE,
                CROSS_SIZE,
            ),
            button: Rect::new(
                text_x + ((text_w - LINK_BUTTON_W) / 2.0).floor(),
                content.y + row0_h + 4.0,
                LINK_BUTTON_W,
                20.0,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::dto::Compatibility;

    const ME: Uuid = Uuid::from_u128(1);
    const FRIEND: Uuid = Uuid::from_u128(2);

    fn server(id: i64, owner: Uuid, state: State) -> RealmsServer {
        let mut server = RealmsServer::parse("{}");
        server.id = id;
        server.owner_uuid = owner;
        server.state = state;
        server.name = Some(format!("realm {id}"));
        server
    }

    fn notifications() -> Vec<RealmsNotification> {
        RealmsNotification::parse_list(
            r#"{"notifications":[
            {"notificationUuid":"00000000-0000-0000-0000-000000000001","seen":true,"type":"plain"},
            {"notificationUuid":"00000000-0000-0000-0000-000000000002","dismissable":false,"type":"infoPopup",
             "title":{"translationKey":"missing.key"},"message":{"translationKey":"m"},"image":"minecraft:a.png"},
            {"notificationUuid":"00000000-0000-0000-0000-000000000003","type":"infoPopup",
             "title":{"translationKey":"mco.info"},"message":{"translationKey":"m"},"image":"minecraft:a.png"},
            {"notificationUuid":"00000000-0000-0000-0000-000000000004","type":"visitUrl","url":"https://example.com",
             "buttonText":{"translationKey":"b"},"message":{"translationKey":"m"}},
            {"notificationUuid":"00000000-0000-0000-0000-000000000005","type":"visitUrl","url":"https://example.org",
             "buttonText":{"translationKey":"b"},"message":{"translationKey":"n"}}
            ]}"#,
        )
    }

    #[test]
    fn layout_state_is_loading_until_the_list_is_in() {
        assert_eq!(layout_state(false, 3, 0, 0), LayoutState::Loading);
        assert_eq!(layout_state(true, 0, 0, 0), LayoutState::NoRealms);
        assert_eq!(layout_state(true, 0, 0, 1), LayoutState::List);
        assert_eq!(layout_state(true, 0, 1, 0), LayoutState::List);
    }

    #[test]
    fn entries_put_the_first_link_notification_and_snapshot_offers_first() {
        let notifications = notifications();
        assert_eq!(notifications.len(), 5);
        let servers = [
            server(1, ME, State::Open),
            server(2, ME, State::Uninitialized),
        ];
        let offers = [server(9, ME, State::Open)];
        let (entries, shown) = build_entries(&notifications, &offers, &servers, false);
        assert_eq!(shown, Some(Uuid::from_u128(4)));
        assert!(
            matches!(&entries[0], Entry::Notification { url, .. } if url == "https://example.com")
        );
        assert!(matches!(&entries[1], Entry::AvailableSnapshot(parent) if parent.id == 9));
        assert!(matches!(&entries[2], Entry::Server(server) if server.id == 1));
        assert!(matches!(&entries[3], Entry::Server(server) if server.id == 2));
        assert_eq!(entries.len(), 4);
    }

    #[test]
    fn a_snapshot_client_shows_release_realms_as_parents() {
        let mut snapshot_realm = server(3, ME, State::Open);
        snapshot_realm.parent_realm_id = 1;
        let servers = [
            server(1, ME, State::Open),
            server(2, ME, State::Uninitialized),
            snapshot_realm,
        ];
        let (entries, shown) = build_entries(&[], &[], &servers, true);
        assert_eq!(shown, None);
        assert!(matches!(&entries[0], Entry::Parent(server) if server.id == 1));
        assert!(matches!(&entries[1], Entry::Server(server) if server.id == 3));
        assert_eq!(entries.len(), 2);
        assert!(entries[0].server().is_none());
        assert_eq!(entries[1].server().map(|server| server.id), Some(3));
    }

    #[test]
    fn selection_follows_the_server_and_the_notification_text() {
        let servers = [server(1, ME, State::Open), server(2, FRIEND, State::Open)];
        let (entries, _) = build_entries(&notifications(), &[], &servers, false);
        assert_eq!(
            restore_selection(&entries, Some(&SelectionKey::Server(2))),
            Some(2)
        );
        assert_eq!(
            restore_selection(&entries, Some(&SelectionKey::Server(7))),
            None
        );
        let key = entries[0].key();
        assert_eq!(restore_selection(&entries, key.as_ref()), Some(0));
        assert_eq!(restore_selection(&entries, None), None);
        assert_eq!(Entry::Parent(server(1, ME, State::Open)).key(), None);
    }

    #[test]
    fn unseen_notifications_are_marked_once() {
        let notifications = notifications();
        let mut handled = HashSet::new();
        handled.insert(Uuid::from_u128(2));
        assert_eq!(
            notifications_to_mark(&notifications, &handled),
            [3, 4, 5].map(Uuid::from_u128).to_vec()
        );
    }

    #[test]
    fn the_popup_is_the_first_with_a_known_title() {
        let notifications = notifications();
        let (notification, popup) =
            first_info_popup(&notifications, |key| key == "mco.info").expect("a popup");
        assert_eq!(notification.uuid, Uuid::from_u128(3));
        assert_eq!(popup.image, "minecraft:a.png");
        assert!(first_info_popup(&notifications, |_| false).is_none());
    }

    #[test]
    fn buttons_follow_the_selected_realm() {
        let none = button_states(None, ME, LayoutState::List);
        assert_eq!(
            none,
            ButtonStates {
                add_realm: true,
                ..ButtonStates::default()
            }
        );
        assert!(!button_states(None, ME, LayoutState::Loading).add_realm);

        let mine = server(1, ME, State::Open);
        let states = button_states(Some(&mine), ME, LayoutState::List);
        assert!(states.play && states.configure && !states.leave && !states.renew);

        let mut expired = server(1, ME, State::Open);
        expired.expired = true;
        let states = button_states(Some(&expired), ME, LayoutState::List);
        assert!(!states.play && states.renew && states.configure);

        let mut closed = server(2, FRIEND, State::Closed);
        closed.compatibility = Compatibility::Compatible;
        let states = button_states(Some(&closed), ME, LayoutState::List);
        assert!(!states.play && states.play_closed_tooltip && states.leave && !states.configure);

        let fresh = server(3, ME, State::Uninitialized);
        assert!(!button_states(Some(&fresh), ME, LayoutState::List).configure);
    }

    #[test]
    fn status_lights_in_vanilla_order() {
        let mut realm = server(1, ME, State::Open);
        realm.days_left = 30;
        assert_eq!(status_light(&realm, ME), Some(StatusLight::Open));
        realm.days_left = 3;
        assert_eq!(
            status_light(&realm, ME),
            Some(StatusLight::ExpiresSoon { days_left: 3 })
        );
        assert_eq!(status_light(&realm, FRIEND), Some(StatusLight::Open));
        realm.state = State::Closed;
        assert_eq!(status_light(&realm, ME), Some(StatusLight::Closed));
        realm.expired = true;
        assert_eq!(status_light(&realm, ME), Some(StatusLight::Expired));
        let fresh = server(2, FRIEND, State::Uninitialized);
        assert_eq!(status_light(&fresh, ME), None);

        assert_eq!(
            StatusLight::ExpiresSoon { days_left: 0 }.tooltip(),
            key_component("mco.selectServer.expires.soon")
        );
        assert_eq!(
            StatusLight::ExpiresSoon { days_left: 1 }.tooltip(),
            key_component("mco.selectServer.expires.day")
        );
        assert_eq!(
            StatusLight::ExpiresSoon { days_left: 4 }.tooltip(),
            key_with(
                "mco.selectServer.expires.days",
                vec![Component::text("4".to_owned())]
            )
        );
    }

    #[test]
    fn renew_link_carries_the_subscription() {
        assert_eq!(extend_realms_url(None, ME, true), EXTEND_REALMS_URL);
        assert_eq!(
            extend_realms_url(Some("sub"), ME, true),
            "https://aka.ms/ExtendJavaRealms?subscriptionId=sub&profileId=00000000000000000000000000000001&ref=expiredTrial"
        );
        assert!(extend_realms_url(Some("sub"), ME, false).ends_with("&ref=expiredRealm"));
    }

    #[test]
    fn owned_unexpired_realms_are_pinged_for() {
        let mut expired = server(2, ME, State::Open);
        expired.expired = true;
        let servers = [
            server(1, ME, State::Open),
            expired,
            server(3, FRIEND, State::Open),
        ];
        assert_eq!(owned_non_expired_ids(&servers, ME), vec![1]);
    }

    #[test]
    fn game_modes() {
        assert_eq!(
            game_mode_component(1, false),
            Some(key_component("gameMode.creative"))
        );
        assert_eq!(
            game_mode_component(0, true),
            Some(colored(key_component("gameMode.hardcore"), COLOR_RED))
        );
        assert_eq!(game_mode_component(7, false), None);
        assert!(is_valid_game_mode(3) && !is_valid_game_mode(-1));
    }

    #[test]
    fn notification_grid() {
        let layout = NotificationLayout::new(Rect::new(52.0, 48.0, 296.0, 61.0), 300.0, 27.0);
        assert_eq!(layout.info, Rect::new(59.0, 55.0, 20.0, 20.0));
        assert_eq!(layout.text, Rect::new(92.0, 55.0, 220.0, 27.0));
        assert_eq!(layout.cross, Rect::new(331.0, 55.0, 14.0, 14.0));
        assert_eq!(layout.button, Rect::new(127.0, 86.0, 150.0, 20.0));
        let short = NotificationLayout::new(Rect::new(0.0, 0.0, 296.0, 43.0), 300.0, 9.0);
        assert_eq!(short.button.y, 31.0);
    }
}

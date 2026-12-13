//! `PresenceHandler`'s rules: what this player shares and when it is posted.

use std::time::Duration;

use melon_services::PresenceStatus;
use melon_settings::options::PresenceSharing;

/// `BACKUP_POLL_INTERVAL`: five minutes, without the service's interval.
const BACKUP_POLL_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// `MIN_PRESENCE_POST_INTERVAL`.
const MIN_PRESENCE_POST_INTERVAL: Duration = Duration::from_secs(5);

/// Where the player is, as `PresenceHandler.getPresenceStatus` tells it apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Whereabouts {
    /// No world: the menus.
    Menus,
    /// The integrated server, not opened to LAN.
    Singleplayer,
    /// The integrated server, opened to LAN (`MultiplayerScope.LAN`).
    Lan,
    /// A server elsewhere.
    Server,
    /// A realm (`ServerData.isRealm`).
    Realms,
}

/// `getPublicPresenceStatus`: what `sharing` lets friends see of `at`.
#[must_use]
pub fn public_status(sharing: PresenceSharing, at: Whereabouts) -> PresenceStatus {
    match sharing {
        PresenceSharing::None => PresenceStatus::Offline,
        PresenceSharing::Limited => PresenceStatus::Online,
        PresenceSharing::All => match at {
            Whereabouts::Menus => PresenceStatus::Online,
            Whereabouts::Singleplayer => PresenceStatus::PlayingOffline,
            Whereabouts::Lan => PresenceStatus::PlayingHostedServer,
            Whereabouts::Server => PresenceStatus::PlayingServer,
            Whereabouts::Realms => PresenceStatus::PlayingRealms,
        },
    }
}

/// `PresenceHandler.tick` once sharing is on: at least five seconds since the last
/// post (`None`: never posted), then posted when this player's status changed or the
/// service's interval (five minutes without one) has passed: friends' presence comes
/// by signaling in between.
#[must_use]
pub(super) fn presence_due(
    since_post: Option<Duration>,
    changed: bool,
    service: Option<Duration>,
) -> bool {
    let Some(since) = since_post else {
        return true;
    };
    since >= MIN_PRESENCE_POST_INTERVAL
        && (changed || since >= service.unwrap_or(BACKUP_POLL_INTERVAL))
}

/// `FriendEntry.presenceStatusSortOrder`: hosting first, offline last.
#[must_use]
pub fn sort_order(status: Option<PresenceStatus>) -> u8 {
    match status.unwrap_or(PresenceStatus::Offline) {
        PresenceStatus::PlayingHostedServer => 0,
        PresenceStatus::PlayingServer => 1,
        PresenceStatus::PlayingRealms => 2,
        PresenceStatus::PlayingOffline => 3,
        PresenceStatus::Online => 4,
        PresenceStatus::Offline => 5,
    }
}

/// `FriendEntry.presenceStatusComponent`'s key: `None` is offline.
#[must_use]
pub fn status_key(status: Option<PresenceStatus>) -> Option<&'static str> {
    Some(match status? {
        PresenceStatus::Offline => return None,
        PresenceStatus::Online => "gui.friends.presence.status.online",
        PresenceStatus::PlayingOffline => "gui.friends.presence.status.playing_offline",
        PresenceStatus::PlayingRealms => "gui.friends.presence.status.playing_realms",
        PresenceStatus::PlayingServer => "gui.friends.presence.status.playing_server",
        PresenceStatus::PlayingHostedServer => "gui.friends.presence.status.playing_hosted_server",
    })
}

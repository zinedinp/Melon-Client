//! `RemoteFriendListUpdateHandler`'s rules: the state a result code gives, how
//! often the list is asked for, and the toasts a new list shows.

use std::collections::HashSet;
use std::time::Duration;

use melon_services::{FriendData, FriendDto, ResultCode};
use uuid::Uuid;

/// `FOREGROUND_INTERVAL_NANOS`: one minute.
pub(super) const FOREGROUND_INTERVAL: Duration = Duration::from_secs(60);
/// `BACKGROUND_INTERVAL_MULTIPLIER`.
pub(super) const BACKGROUND_INTERVAL_MULTIPLIER: u32 = 5;
/// `POLL_INTERVAL_SECONDS`: the background tick.
pub(super) const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// `RemoteFriendListUpdateHandler.State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ListState {
    #[default]
    Loading,
    UpgradeNeeded,
    ConnectionIssue,
    UserMayLackActiveProfile,
    Unauthorized,
    TemporaryUnavailable,
    GenericError,
    Success,
}

impl ListState {
    /// `mapResultCodeToState`.
    #[must_use]
    pub fn from_result(code: ResultCode) -> Self {
        match code {
            ResultCode::TemporaryUnavailable
            | ResultCode::Forbidden
            | ResultCode::ServiceNotAvailable
            | ResultCode::TooManyRequests => Self::TemporaryUnavailable,
            ResultCode::ConnectionIssue => Self::ConnectionIssue,
            ResultCode::UpgradeNeeded => Self::UpgradeNeeded,
            ResultCode::UnknownProfile => Self::UserMayLackActiveProfile,
            ResultCode::Unauthorized => Self::Unauthorized,
            ResultCode::GenericError | ResultCode::Error => Self::GenericError,
            ResultCode::Success => Self::Success,
        }
    }

    /// `FriendsOverlayScreen.refreshLists`' message for an error state; `None` loading or loaded.
    #[must_use]
    pub fn error_key(self) -> Option<&'static str> {
        Some(match self {
            Self::Loading | Self::Success => return None,
            Self::UpgradeNeeded => "gui.friends.error.upgrade_needed",
            Self::ConnectionIssue => "gui.friends.error.connection_issue",
            Self::TemporaryUnavailable => "gui.friends.error.temporary_unavailable",
            Self::UserMayLackActiveProfile => "gui.friends.error.user_may_lack_active_profile",
            Self::Unauthorized => "gui.friends.error.unauthorized",
            Self::GenericError => "gui.friends.error.generic",
        })
    }
}

/// `getUpdateIntervalNanos`: the service's interval (a minute without one), five
/// times longer unless the friends overlay is the screen.
#[must_use]
pub(super) fn update_interval(service: Option<Duration>, foreground: bool) -> Duration {
    let interval = service.unwrap_or(FOREGROUND_INTERVAL);
    if foreground {
        interval
    } else {
        interval.saturating_mul(BACKGROUND_INTERVAL_MULTIPLIER)
    }
}

/// `runBackgroundTick`'s test: never updated, or the interval has passed.
#[must_use]
pub(super) fn update_due(since_last: Option<Duration>, interval: Duration) -> bool {
    since_last.is_none_or(|since| since >= interval)
}

/// `FriendToast`'s four messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FriendToastKind {
    /// `showFriendAdded`: an outgoing request was accepted.
    FriendAdded,
    /// `showFriendRequestReceived`.
    RequestReceived,
    /// `showFriendRequestAccepted`: this player accepted one.
    RequestAccepted,
    /// `showFriendRequestSent`: without a face.
    RequestSent,
}

impl FriendToastKind {
    /// The message's translation key; the player's name fills it.
    #[must_use]
    pub fn message_key(self) -> &'static str {
        match self {
            Self::FriendAdded => "gui.friends.toast.friend_added.message",
            Self::RequestReceived => "gui.friends.toast.request_received.message",
            Self::RequestAccepted => "gui.friends.toast.request_accepted.message",
            Self::RequestSent => "gui.friends.toast.request_sent.message",
        }
    }
}

/// What the game thread is to show (vanilla's `minecraft.execute` toasts).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// A `FriendToast`; `face` is whose skin it shows, if any.
    Toast {
        kind: FriendToastKind,
        name: String,
        face: Option<Uuid>,
    },
    /// `PlayerSocialManager.showFailureToast`: its title's translation key.
    Failure(&'static str),
}

/// `showFailureToast`'s title for a failed action; `None` shows nothing.
#[must_use]
pub fn failure_key(code: ResultCode) -> Option<&'static str> {
    Some(match code {
        ResultCode::TooManyRequests => "gui.friends.error.rateLimited.message",
        ResultCode::UnknownProfile => "gui.friends.error.user_may_lack_active_profile",
        ResultCode::Unauthorized => "gui.friends.error.unauthorized",
        ResultCode::Forbidden => "gui.friends.error.forbidden.message",
        ResultCode::ServiceNotAvailable => "gui.friends.error.unavailable.message",
        ResultCode::Error => "gui.friends.error.failed.message",
        ResultCode::Success
        | ResultCode::UpgradeNeeded
        | ResultCode::ConnectionIssue
        | ResultCode::TemporaryUnavailable
        | ResultCode::GenericError => return None,
    })
}

/// `knownFriends`, `knownIncoming`, `knownOutgoing`.
#[derive(Debug, Default)]
pub(super) struct Known {
    friends: HashSet<FriendDto>,
    incoming: HashSet<FriendDto>,
    outgoing: HashSet<FriendDto>,
}

/// `detectChangesAndShowToast`: remembers `data` and whether it changed; the toasts
/// for what is new go to `out` unless `toasts` is off (`isInGameAndToastsDisabled`).
/// The first list after any other state only counts as a change.
pub(super) fn detect_changes(
    known: &mut Known,
    data: &FriendData,
    previous: ListState,
    toasts: bool,
    out: &mut Vec<Notice>,
) -> bool {
    let current = Known {
        friends: data.friends.iter().cloned().collect(),
        incoming: data.incoming_requests.iter().cloned().collect(),
        outgoing: data.outgoing_requests.iter().cloned().collect(),
    };
    if previous != ListState::Success {
        *known = current;
        return true;
    }
    if toasts {
        let toast = |kind, dto: &FriendDto, face: bool| Notice::Toast {
            kind,
            name: dto.name.clone(),
            face: face.then_some(dto.profile_id),
        };
        for dto in &data.friends {
            if !known.friends.contains(dto) {
                let kind = if known.outgoing.contains(dto) || known.incoming.contains(dto) {
                    FriendToastKind::RequestAccepted
                } else {
                    FriendToastKind::FriendAdded
                };
                out.push(toast(kind, dto, true));
            }
        }
        for dto in &data.incoming_requests {
            if !known.incoming.contains(dto) && !current.friends.contains(dto) {
                out.push(toast(FriendToastKind::RequestReceived, dto, true));
            }
        }
        for dto in &data.outgoing_requests {
            if !known.outgoing.contains(dto) && !current.friends.contains(dto) {
                out.push(toast(FriendToastKind::RequestSent, dto, false));
            }
        }
    }
    let changed = known.friends != current.friends
        || known.incoming != current.incoming
        || known.outgoing != current.outgoing;
    *known = current;
    changed
}

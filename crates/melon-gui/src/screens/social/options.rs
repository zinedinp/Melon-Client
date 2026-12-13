//! `PlayerOptionsScreen` and `FriendOptionsScreen` (26.4): one player's profile,
//! portrait, and what can be done with them.

use uuid::Uuid;

use crate::screen::ScreenAction;

/// `FriendOptionsScreen`: a friend's Player Options, opened from the friends overlay.
#[must_use]
pub(crate) fn friend_options(_id: Uuid, _name: &str) -> ScreenAction {
    ScreenAction::None
}

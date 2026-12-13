//! `PlayerSocialManager`'s chat part: hidden players, this account's block list and
//! the names seen in player lists. It lives as long as the game, like vanilla's.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use melon_services::{BlockList, UserApi};
use uuid::Uuid;

static MANAGER: Mutex<Option<PlayerSocial>> = Mutex::new(None);

/// The game's social manager, made on first use.
pub fn manager() -> SocialGuard {
    let mut guard = MANAGER.lock().unwrap_or_else(PoisonError::into_inner);
    guard.get_or_insert_with(PlayerSocial::default);
    SocialGuard(guard)
}

/// [`manager`]'s lock.
pub struct SocialGuard(MutexGuard<'static, Option<PlayerSocial>>);

impl std::ops::Deref for SocialGuard {
    type Target = PlayerSocial;

    fn deref(&self) -> &PlayerSocial {
        self.0
            .as_ref()
            .unwrap_or_else(|| unreachable!("made by `manager`"))
    }
}

impl std::ops::DerefMut for SocialGuard {
    fn deref_mut(&mut self) -> &mut PlayerSocial {
        self.0
            .as_mut()
            .unwrap_or_else(|| unreachable!("made by `manager`"))
    }
}

/// `PlayerSocialManager.Visibility`: how a player's chat is kept from this one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Visibility {
    #[default]
    Normal,
    /// Hidden for this game (`hidePlayer`).
    Muted,
    /// On the account's block list.
    Blocked,
}

/// `PlayerSocialManager`.
#[derive(Default)]
pub struct PlayerSocial {
    /// `hiddenPlayers`: muted for this game.
    hidden: HashSet<Uuid>,
    /// `discoveredNamesToUUID`.
    discovered: HashMap<String, Uuid>,
    /// The Mojang account's block list, fetched off the main thread.
    blocked: Arc<Mutex<BlockList>>,
    /// The account's services; `None` offline.
    api: Option<Arc<UserApi>>,
    /// `onlineMode`: on a remote server.
    online: bool,
}

impl PlayerSocial {
    /// The account whose block list counts, from its Mojang access token.
    pub fn set_account(&mut self, access_token: Option<&str>) {
        self.api =
            access_token.map(|token| Arc::new(UserApi::new(token, crate::services::discovery())));
        self.blocked = Arc::default();
    }

    /// `startOnlineMode` (`Minecraft.prepareForMultiplayer`): refreshes the block list.
    pub fn start_online_mode(&mut self) {
        self.online = true;
        let Some(api) = self.api.clone() else {
            return;
        };
        let blocked = Arc::clone(&self.blocked);
        std::thread::Builder::new()
            .name("block list".into())
            .spawn(move || {
                blocked
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .refresh(&api);
            })
            .ok();
    }

    /// `stopOnlineMode`: the connection closed.
    pub fn stop_online_mode(&mut self) {
        self.online = false;
    }

    /// `hidePlayer`.
    pub fn hide(&mut self, id: Uuid) {
        self.hidden.insert(id);
    }

    /// `showPlayer`.
    pub fn show(&mut self, id: Uuid) {
        self.hidden.remove(&id);
    }

    /// `isHidden`.
    #[must_use]
    pub fn is_hidden(&self, id: Uuid) -> bool {
        self.hidden.contains(&id)
    }

    /// `getHiddenPlayers`.
    #[must_use]
    pub fn hidden(&self) -> &HashSet<Uuid> {
        &self.hidden
    }

    /// `isBlocked`. Vanilla waits for a running refresh; Melon counts the list as
    /// empty until it arrives, so the game never stalls on the network.
    #[must_use]
    pub fn is_blocked(&self, id: Uuid) -> bool {
        self.online
            && self
                .blocked
                .try_lock()
                .is_ok_and(|list| list.cached().is_some_and(|blocked| blocked.contains(&id)))
    }

    /// `getVisibility`: blocked before muted.
    #[must_use]
    pub fn visibility(&self, id: Uuid) -> Visibility {
        if self.is_blocked(id) {
            Visibility::Blocked
        } else if self.is_hidden(id) {
            Visibility::Muted
        } else {
            Visibility::Normal
        }
    }

    /// `shouldHideMessageFrom`.
    #[must_use]
    pub fn should_hide_message_from(&self, id: Uuid) -> bool {
        self.is_hidden(id) || self.is_blocked(id)
    }

    /// `Minecraft.isBlocked`: never this player or the nil id.
    #[must_use]
    pub fn hides_chat_of(&self, id: Uuid, own: Uuid) -> bool {
        !id.is_nil() && id != own && self.should_hide_message_from(id)
    }

    /// `addPlayer`: a player list entry's name.
    pub fn add_player(&mut self, name: &str, id: Uuid) {
        self.discovered.insert(name.to_owned(), id);
    }

    /// `getDiscoveredUUID`: nil for a name never seen.
    #[must_use]
    pub fn discovered_uuid(&self, name: &str) -> Uuid {
        self.discovered.get(name).copied().unwrap_or_default()
    }

    /// The account's services, for reports.
    #[must_use]
    pub fn api(&self) -> Option<Arc<UserApi>> {
        self.api.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_players_are_hidden_but_never_oneself() {
        let mut social = PlayerSocial::default();
        let (alex, own) = (Uuid::new_v4(), Uuid::new_v4());
        social.hide(alex);
        social.hide(own);
        assert!(social.hides_chat_of(alex, own));
        assert!(!social.hides_chat_of(own, own));
        assert!(!social.hides_chat_of(Uuid::nil(), own));
        social.show(alex);
        assert!(!social.hides_chat_of(alex, own));
        assert!(!social.is_blocked(alex), "offline nothing is blocked");
    }

    #[test]
    fn names_seen_map_to_their_ids() {
        let mut social = PlayerSocial::default();
        let alex = Uuid::new_v4();
        social.add_player("Alex", alex);
        assert_eq!(social.discovered_uuid("Alex"), alex);
        assert_eq!(social.discovered_uuid("Steve"), Uuid::nil());
    }
}

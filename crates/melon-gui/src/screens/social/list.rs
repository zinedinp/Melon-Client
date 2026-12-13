//! `SocialInteractionsPlayerList` (26.4): who each page of Other Players lists, in
//! what order, and what it shows when nobody is there.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use melon_net::social::Visibility;
use melon_services::PresenceStatus;
use uuid::Uuid;

use super::feed::SocialFeed;
use crate::screens::friends::panel::{PlayerStatus, SortBy, matches_filter};
use crate::screens::reporting::log::LogView;

/// `SocialInteractionsScreen.Page`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    All,
    Muted,
    Blocked,
}

impl Page {
    /// The tabs, left to right.
    pub const ALL: [Self; 3] = [Self::All, Self::Muted, Self::Blocked];

    /// The tab's place in [`Self::ALL`].
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Muted => 1,
            Self::Blocked => 2,
        }
    }
}

/// `PlayerEntry`: a listed player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerRow {
    pub id: Uuid,
    pub name: String,
    /// `isRemoved`: offline, the face shaded and the status `OFFLINE`.
    pub removed: bool,
    /// `hasRecentMessages`: signed messages in the chat log.
    pub recent_messages: bool,
    /// `chatReportable`: `hasVerifiableChat`.
    pub chat_reportable: bool,
    /// `getVisibility` when the entry was made.
    pub visibility: Visibility,
}

impl PlayerRow {
    /// The status its `FriendEntry` shows: `ONLINE`, or `OFFLINE` once removed.
    #[must_use]
    pub(crate) fn status(&self) -> PlayerStatus {
        PlayerStatus::online(!self.removed, self.visibility)
    }

    /// The presence [`SortBy::Presence`] sorts by.
    fn presence(&self) -> Option<PresenceStatus> {
        (!self.removed).then_some(PresenceStatus::Online)
    }
}

/// What the list asks of the social manager and the reporting context.
pub trait Social {
    /// `getHiddenPlayers`.
    fn hidden(&self) -> Vec<Uuid>;
    /// `isBlocked`.
    fn is_blocked(&self, id: Uuid) -> bool;
    /// `isHidden`.
    fn is_hidden(&self, id: Uuid) -> bool {
        self.hidden().contains(&id)
    }
    /// `getVisibility`: blocked before muted.
    fn visibility(&self, id: Uuid) -> Visibility {
        if self.is_blocked(id) {
            Visibility::Blocked
        } else if self.is_hidden(id) {
            Visibility::Muted
        } else {
            Visibility::Normal
        }
    }
    /// `shouldHideMessageFrom`.
    fn should_hide_message_from(&self, id: Uuid) -> bool {
        self.is_hidden(id) || self.is_blocked(id)
    }
    /// `ReportingContext.hasDraftReportFor`.
    fn has_draft_for(&self, id: Uuid) -> bool;
}

/// What a page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    /// `PlayerInteractionsTab.showEmpty`: nobody on the page at all.
    #[default]
    Empty,
    /// `EMPTY_SEARCH`: nobody whose name matches the search.
    NoResults,
    /// The rows (`replaceEntries`).
    Rows,
}

/// `SocialInteractionsPlayerList`'s entries, with its `FriendsListFilter` and
/// `FriendsListOrder`.
#[derive(Debug, Default)]
pub struct PlayerList {
    pub rows: Vec<PlayerRow>,
    pub shown: Shown,
    /// `FriendsListFilter.filter`: lower case.
    filter: String,
    sort: SortBy,
}

impl PlayerList {
    /// `FriendsListFilter.updateSearchFilter`: whether the filter changed (the
    /// list is then shown again).
    pub fn update_filter(&mut self, filter: &str) -> bool {
        if self.filter.to_lowercase() == filter.to_lowercase() {
            return false;
        }
        self.filter = filter.to_lowercase();
        true
    }

    /// `FriendsListFilter.isEmpty`.
    #[must_use]
    pub fn filter_empty(&self) -> bool {
        self.filter.is_empty()
    }

    /// `FriendsListOrder.updateSorting`: whether the order changed.
    pub(crate) fn set_sort(&mut self, sort: SortBy) -> bool {
        let changed = self.sort != sort;
        self.sort = sort;
        changed
    }

    pub(crate) fn sort(&self) -> SortBy {
        self.sort
    }

    /// `SocialInteractionsScreen.showPage`'s list: who `page` lists.
    pub fn show_page(
        &mut self,
        page: Page,
        feed: &SocialFeed,
        log: &impl LogView,
        social: &impl Social,
    ) {
        let online = || feed.online.iter().map(|player| player.id);
        let (ids, add_offline): (Vec<Uuid>, bool) = match page {
            Page::All => (online().collect(), true),
            Page::Muted => (social.hidden(), false),
            Page::Blocked => (
                online().filter(|&id| social.is_blocked(id)).collect(),
                false,
            ),
        };
        self.update_player_list(&ids, add_offline, feed, log, social);
    }

    /// `updatePlayerList`.
    fn update_player_list(
        &mut self,
        ids: &[Uuid],
        add_offline: bool,
        feed: &SocialFeed,
        log: &impl LogView,
        social: &impl Social,
    ) {
        let mut entries: HashMap<Uuid, PlayerRow> = HashMap::new();
        // `addOnlinePlayers`: not this player, only those with a `PlayerInfo`.
        for &id in ids.iter().filter(|&&id| id != feed.own) {
            if let Some(player) = feed.online_player(id) {
                let row = row(id, &player.name, player.verifiable, social);
                entries.insert(id, row);
            }
        }
        if add_offline {
            // `addSeenPlayers`.
            for player in &feed.departed {
                entries.entry(player.id).or_insert_with(|| PlayerRow {
                    removed: true,
                    ..row(player.id, &player.name, player.verifiable, social)
                });
            }
        }
        // `updatePlayersFromChatLog`.
        for (id, name) in SocialFeed::chat_profiles(log) {
            if id == feed.own {
                continue;
            }
            let entry = if add_offline {
                entries.entry(id).or_insert_with(|| PlayerRow {
                    removed: true,
                    ..row(id, &name, true, social)
                })
            } else if let Some(entry) = entries.get_mut(&id) {
                entry
            } else {
                continue;
            };
            entry.recent_messages = true;
        }
        self.update_filters_and_scroll(entries.into_values().collect(), social);
    }

    /// `updateFiltersAndScroll`: the entries filtered and sorted.
    fn update_filters_and_scroll(&mut self, entries: Vec<PlayerRow>, social: &impl Social) {
        if entries.is_empty() {
            self.rows.clear();
            self.shown = Shown::Empty;
            return;
        }
        let mut rows = entries;
        rows.retain(|row| matches_filter(&row.name, &self.filter));
        let sort = self.sort;
        rows.sort_by(|a, b| compare(sort, a, b, social));
        self.rows = rows;
        self.shown = if self.rows.is_empty() {
            Shown::NoResults
        } else {
            Shown::Rows
        };
    }

    /// `countAllPlayersExceptMe`: everyone online, seen or in the chat log, but
    /// this player.
    #[must_use]
    pub fn count_all_except_me(feed: &SocialFeed, log: &impl LogView) -> usize {
        let mut ids: HashSet<Uuid> = feed.online.iter().map(|player| player.id).collect();
        ids.extend(feed.departed.iter().map(|player| player.id));
        ids.extend(SocialFeed::chat_profiles(log).into_iter().map(|(id, _)| id));
        ids.remove(&feed.own);
        ids.len()
    }

    /// `addPlayer`: someone joined while the screen is open.
    pub fn add_player(
        &mut self,
        id: Uuid,
        name: &str,
        verifiable: bool,
        page: Page,
        social: &impl Social,
    ) {
        if let Some(row) = self.rows.iter_mut().find(|row| row.id == id) {
            row.removed = false;
            return;
        }
        if (page == Page::All || social.should_hide_message_from(id))
            && matches_filter(name, &self.filter)
        {
            self.rows.push(row(id, name, verifiable, social));
            // `addEntry`: the first one replaces the empty text.
            self.shown = Shown::Rows;
        }
    }

    /// `removePlayer`: someone left while the screen is open.
    pub fn remove_player(&mut self, id: Uuid) {
        if let Some(row) = self.rows.iter_mut().find(|row| row.id == id) {
            row.removed = true;
        }
    }
}

/// The list's comparator: `prioritySortOrder` (the draft's player first, version 2
/// ids last), then valid names first, then `sort`.
fn compare(sort: SortBy, a: &PlayerRow, b: &PlayerRow, social: &impl Social) -> Ordering {
    let priority = |row: &PlayerRow| {
        if social.has_draft_for(row.id) {
            0
        } else if row.id.get_version_num() == 2 {
            2
        } else {
            1
        }
    };
    priority(a)
        .cmp(&priority(b))
        .then_with(|| (!valid_player_name(&a.name)).cmp(&!valid_player_name(&b.name)))
        .then_with(|| sort.compare((&a.name, a.presence()), (&b.name, b.presence())))
}

/// `makePlayerEntry`: online, with the player's visibility now.
fn row(id: Uuid, name: &str, chat_reportable: bool, social: &impl Social) -> PlayerRow {
    PlayerRow {
        id,
        name: name.to_owned(),
        removed: false,
        recent_messages: false,
        chat_reportable,
        visibility: social.visibility(id),
    }
}

/// `isValidPlayerName`: not blank, starting with `_`, a letter or a digit of ASCII.
#[must_use]
pub fn valid_player_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c == '_' || c.is_ascii_alphanumeric())
}

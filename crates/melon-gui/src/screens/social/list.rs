//! `SocialInteractionsPlayerList`'s rules: who is listed on which page, in what order.

use std::cmp::Ordering;
use std::collections::HashMap;

use uuid::Uuid;

use super::feed::SocialFeed;
use crate::screens::reporting::log::LogView;

/// `SocialInteractionsScreen.Page`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    All,
    Hidden,
    Blocked,
}

/// `PlayerEntry`'s state, without its buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerRow {
    pub id: Uuid,
    pub name: String,
    /// `isRemoved`: offline.
    pub removed: bool,
    /// `hasRecentMessages`: signed messages in the chat log.
    pub recent_messages: bool,
    /// `chatReportable`: `hasVerifiableChat`.
    pub chat_reportable: bool,
}

/// What the list asks of the social manager and the reporting context.
pub trait Social {
    /// `getHiddenPlayers`.
    fn hidden(&self) -> Vec<Uuid>;
    /// `isBlocked`.
    fn is_blocked(&self, id: Uuid) -> bool;
    /// `shouldHideMessageFrom`.
    fn should_hide_message_from(&self, id: Uuid) -> bool {
        self.hidden().contains(&id) || self.is_blocked(id)
    }
    /// `ReportingContext.hasDraftReportFor`.
    fn has_draft_for(&self, id: Uuid) -> bool;
}

/// `SocialInteractionsPlayerList`'s entries.
#[derive(Debug, Default)]
pub struct PlayerList {
    pub rows: Vec<PlayerRow>,
    /// `filter`, lower case.
    filter: Option<String>,
}

impl PlayerList {
    /// `setFilter`.
    pub fn set_filter(&mut self, filter: String) {
        self.filter = Some(filter);
    }

    fn matches(&self, name: &str) -> bool {
        self.filter
            .as_deref()
            .is_none_or(|filter| name.to_lowercase().contains(filter))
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
            Page::Hidden => (social.hidden(), false),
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
        // `addOnlinePlayers`: only those with a `PlayerInfo`.
        for &id in ids {
            if let Some(player) = feed.online_player(id) {
                entries.insert(id, row(id, &player.name, player.verifiable, false));
            }
        }
        if add_offline {
            // `addSeenPlayers`.
            for player in &feed.departed {
                entries
                    .entry(player.id)
                    .or_insert_with(|| row(player.id, &player.name, player.verifiable, true));
            }
        }
        // `updatePlayersFromChatLog`.
        for (id, name) in SocialFeed::chat_profiles(log) {
            let entry = if add_offline {
                entries
                    .entry(id)
                    .or_insert_with(|| row(id, &name, true, true))
            } else if let Some(entry) = entries.get_mut(&id) {
                entry
            } else {
                continue;
            };
            entry.recent_messages = true;
        }
        self.rows = entries.into_values().collect();
        self.sort(feed.own, social);
        if let Some(filter) = &self.filter {
            self.rows
                .retain(|row| row.name.to_lowercase().contains(filter.as_str()));
        }
    }

    /// `sortPlayerEntries`.
    fn sort(&mut self, own: Uuid, social: &impl Social) {
        let rank = |row: &PlayerRow| {
            if row.id == own {
                0
            } else if social.has_draft_for(row.id) {
                1
            } else if row.id.get_version_num() == 2 {
                4
            } else if row.recent_messages {
                2
            } else {
                3
            }
        };
        let starts_plain = |row: &PlayerRow| {
            !row.name.trim().is_empty()
                && row
                    .name
                    .chars()
                    .next()
                    .is_some_and(|c| c == '_' || c.is_ascii_alphanumeric())
        };
        self.rows.sort_by(|a, b| {
            rank(a)
                .cmp(&rank(b))
                .then_with(|| starts_plain(b).cmp(&starts_plain(a)))
                .then_with(|| compare_ignore_case(&a.name, &b.name))
        });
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
        if (page == Page::All || social.should_hide_message_from(id)) && self.matches(name) {
            self.rows.push(row(id, name, verifiable, false));
        }
    }

    /// `removePlayer`: someone left while the screen is open.
    pub fn remove_player(&mut self, id: Uuid) {
        if let Some(row) = self.rows.iter_mut().find(|row| row.id == id) {
            row.removed = true;
        }
    }
}

fn row(id: Uuid, name: &str, chat_reportable: bool, removed: bool) -> PlayerRow {
    PlayerRow {
        id,
        name: name.to_owned(),
        removed,
        recent_messages: false,
        chat_reportable,
    }
}

/// Java's `String.compareToIgnoreCase`.
fn compare_ignore_case(a: &str, b: &str) -> Ordering {
    let fold = |c: char| {
        c.to_uppercase()
            .next()
            .unwrap_or(c)
            .to_lowercase()
            .next()
            .unwrap_or(c)
    };
    a.chars().map(fold).cmp(b.chars().map(fold))
}

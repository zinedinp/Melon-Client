//! `SocialInteractionsPlayerList`'s rules: who each page lists, in what order.

use std::collections::HashSet;

use melon_net::play::chat::secure::VerifiedChat;
use melon_net::play::chat::{BoundChatType, FilterMask};
use melon_protocol::component::Component;
use melon_protocol::signing::{Body, Link};
use uuid::{Builder, Uuid, Version};

use super::feed::{ListedPlayer, SocialFeed};
use super::list::{Page, PlayerList, Social};
use crate::overlay::chat::log::{ChatLog, Logged, Trust};
use crate::screens::reporting::log::LogSnapshot;

/// A version 4 (account) id.
fn id(n: u128) -> Uuid {
    Builder::from_u128(n)
        .with_version(Version::Random)
        .into_uuid()
}

/// A version 2 id, as servers give NPCs.
fn npc(n: u128) -> Uuid {
    Builder::from_u128(n).with_version(Version::Dce).into_uuid()
}

#[derive(Default)]
struct FakeSocial {
    hidden: Vec<Uuid>,
    blocked: HashSet<Uuid>,
    draft_for: Option<Uuid>,
}

impl Social for FakeSocial {
    fn hidden(&self) -> Vec<Uuid> {
        self.hidden.clone()
    }

    fn is_blocked(&self, id: Uuid) -> bool {
        self.blocked.contains(&id)
    }

    fn has_draft_for(&self, id: Uuid) -> bool {
        self.draft_for == Some(id)
    }
}

fn listed(id: Uuid, name: &str) -> ListedPlayer {
    ListedPlayer {
        id,
        name: name.to_owned(),
        verifiable: true,
        textures: None,
    }
}

fn chat_from(sender: Uuid, name: &str, signed: bool) -> Logged {
    Logged::Player {
        name: name.to_owned(),
        message: Box::new(VerifiedChat {
            link: Link::root(sender, Uuid::nil()),
            signature: signed.then(|| Box::new([1; 256])),
            body: Body {
                content: "hi".to_owned(),
                timestamp_millis: 0,
                salt: 0,
                last_seen: Vec::new(),
            },
            unsigned_content: None,
            filter: FilterMask::PassThrough,
            bound: BoundChatType {
                chat_type: 0,
                sender_name: Component::text(name),
                target_name: None,
            },
        }),
        trust: Trust::Secure,
    }
}

fn log_of(entries: Vec<Logged>) -> LogSnapshot {
    let mut chat = ChatLog::default();
    for entry in entries {
        chat.push(entry);
    }
    let mut log = LogSnapshot::default();
    log.sync(&chat);
    log
}

fn names(list: &PlayerList) -> Vec<&str> {
    list.rows.iter().map(|row| row.name.as_str()).collect()
}

fn feed() -> SocialFeed {
    SocialFeed {
        own: id(1),
        online: vec![
            listed(id(1), "Me"),
            listed(id(2), "bob"),
            listed(id(3), "Alice"),
            listed(npc(4), "Aaron"),
            listed(id(5), "_under"),
            listed(id(6), "!bang"),
        ],
        departed: vec![listed(id(7), "Gone")],
        ..SocialFeed::default()
    }
}

#[test]
fn all_lists_online_seen_and_chat_senders() {
    let log = log_of(vec![
        chat_from(id(8), "Chatter", true),
        chat_from(id(9), "Unsigned", false),
        chat_from(id(2), "bob", true),
    ]);
    let mut list = PlayerList::default();
    list.show_page(Page::All, &feed(), &log, &FakeSocial::default());
    // Self first; recent chat next; then the rest by name, plain first characters
    // before others; a version 2 id last.
    assert_eq!(
        names(&list),
        [
            "Me", "bob", "Chatter", "_under", "Alice", "Gone", "!bang", "Aaron"
        ]
    );
    let row = |name: &str| list.rows.iter().find(|row| row.name == name).expect(name);
    assert!(row("Gone").removed && row("Chatter").removed && !row("bob").removed);
    assert!(row("bob").recent_messages && !row("Alice").recent_messages);
    assert!(row("Chatter").chat_reportable);
    assert!(list.rows.iter().all(|row| row.name != "Unsigned"));
}

#[test]
fn a_draft_puts_its_player_right_after_self() {
    let social = FakeSocial {
        draft_for: Some(id(3)),
        ..FakeSocial::default()
    };
    let mut list = PlayerList::default();
    list.show_page(Page::All, &feed(), &log_of(Vec::new()), &social);
    assert_eq!(&names(&list)[..2], ["Me", "Alice"]);
}

#[test]
fn hidden_and_blocked_list_only_those_online() {
    let social = FakeSocial {
        hidden: vec![id(2), id(7)],
        blocked: HashSet::from([id(3), id(7)]),
        draft_for: None,
    };
    let log = log_of(vec![chat_from(id(3), "Alice", true)]);
    let mut list = PlayerList::default();
    list.show_page(Page::Hidden, &feed(), &log, &social);
    assert_eq!(names(&list), ["bob"]);
    list.show_page(Page::Blocked, &feed(), &log, &social);
    assert_eq!(names(&list), ["Alice"]);
    assert!(list.rows[0].recent_messages);
}

#[test]
fn the_search_filters_by_name_ignoring_case() {
    let mut list = PlayerList::default();
    list.set_filter("al".to_owned());
    list.show_page(
        Page::All,
        &feed(),
        &log_of(Vec::new()),
        &FakeSocial::default(),
    );
    assert_eq!(names(&list), ["Alice"]);
}

#[test]
fn players_joining_and_leaving_while_open() {
    let social = FakeSocial::default();
    let mut list = PlayerList::default();
    list.show_page(Page::All, &feed(), &log_of(Vec::new()), &social);
    list.remove_player(id(2));
    assert!(list.rows.iter().any(|row| row.id == id(2) && row.removed));
    list.add_player(id(2), "bob", true, Page::All, &social);
    assert!(list.rows.iter().any(|row| row.id == id(2) && !row.removed));
    list.add_player(id(10), "New", true, Page::All, &social);
    assert_eq!(list.rows.last().map(|row| row.name.as_str()), Some("New"));
    // On the hidden page only the hidden come in.
    list.show_page(Page::Hidden, &feed(), &log_of(Vec::new()), &social);
    list.add_player(id(11), "Shown", true, Page::Hidden, &social);
    assert_eq!(list.rows.len(), 0);
}

#[test]
fn chat_profiles_are_newest_first_named_as_in_their_oldest_message() {
    let log = log_of(vec![
        chat_from(id(2), "old name", true),
        chat_from(id(3), "Alice", true),
        chat_from(id(2), "bob", true),
    ]);
    assert_eq!(
        SocialFeed::chat_profiles(&log),
        vec![(id(2), "old name".to_owned()), (id(3), "Alice".to_owned())]
    );
}

#[test]
fn singleplayer_reporting_needs_someone_else() {
    let mut alone = SocialFeed {
        own: id(1),
        online: vec![listed(id(1), "Me")],
        ..SocialFeed::default()
    };
    assert!(!alone.anyone_to_report());
    alone.departed.push(listed(id(2), "Visitor"));
    assert!(alone.anyone_to_report());
}

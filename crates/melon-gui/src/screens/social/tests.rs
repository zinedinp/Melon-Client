//! Other Players (26.4): `SocialInteractionsPlayerList`'s rules, who each page lists
//! in what order, the screen's layout, and Player Options' buttons.

use std::collections::HashSet;

use melon_net::play::chat::secure::VerifiedChat;
use melon_net::play::chat::{BoundChatType, FilterMask};
use melon_protocol::component::Component;
use melon_protocol::signing::{Body, Link};
use uuid::{Builder, Uuid, Version};

use melon_net::friends::{FriendAction, FriendState};
use melon_net::social::Visibility;

use super::feed::{ListedPlayer, SocialFeed};
use super::list::{Page, PlayerList, Shown, Social, valid_player_name};
use super::options::{FriendButtons, FriendLabel, OptionsLayout, friend_buttons};
use super::{HEADER_H, SEARCH_W, SocialInteractionsScreen};
use crate::overlay::chat::log::{ChatLog, Logged, Trust};
use crate::screens::friends::panel::{ENTRY_H, LIST_W, OVERLAY_W, SortBy};
use crate::screens::reporting::log::LogSnapshot;
use crate::widgets::Rect;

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
fn all_lists_online_seen_and_chat_senders_but_me() {
    let log = log_of(vec![
        chat_from(id(8), "Chatter", true),
        chat_from(id(9), "Unsigned", false),
        chat_from(id(2), "bob", true),
    ]);
    let mut list = PlayerList::default();
    list.show_page(Page::All, &feed(), &log, &FakeSocial::default());
    assert_eq!(list.shown, Shown::Rows);
    // Valid names first, online before offline, then by name ignoring case; an
    // invalid name after those; a version 2 id last.
    assert_eq!(
        names(&list),
        [
            "_under", "Alice", "bob", "Chatter", "Gone", "!bang", "Aaron"
        ]
    );
    let row = |name: &str| list.rows.iter().find(|row| row.name == name).expect(name);
    assert!(row("Gone").removed && row("Chatter").removed && !row("bob").removed);
    assert!(row("bob").recent_messages && !row("Alice").recent_messages);
    assert!(row("Chatter").chat_reportable);
    assert!(list.rows.iter().all(|row| row.name != "Unsigned"));
}

#[test]
fn alphabetical_sorting_ignores_presence() {
    let log = log_of(vec![chat_from(id(8), "Chatter", true)]);
    let mut list = PlayerList::default();
    assert!(list.set_sort(SortBy::Alphabetical));
    assert!(!list.set_sort(SortBy::Alphabetical));
    list.show_page(Page::All, &feed(), &log, &FakeSocial::default());
    assert_eq!(
        names(&list),
        [
            "_under", "Alice", "bob", "Chatter", "Gone", "!bang", "Aaron"
        ]
    );
    let social = FakeSocial::default();
    list.set_sort(SortBy::Presence);
    list.show_page(Page::All, &feed(), &log_of(Vec::new()), &social);
    assert_eq!(names(&list)[3], "Gone");
}

#[test]
fn a_draft_puts_its_player_first_even_with_a_version_2_id() {
    let social = FakeSocial {
        draft_for: Some(npc(4)),
        ..FakeSocial::default()
    };
    let mut list = PlayerList::default();
    list.show_page(Page::All, &feed(), &log_of(Vec::new()), &social);
    assert_eq!(names(&list)[0], "Aaron");
    assert_eq!(names(&list).last(), Some(&"!bang"));
}

#[test]
fn valid_player_names_start_plainly() {
    assert!(valid_player_name("_under"));
    assert!(valid_player_name("9lives"));
    assert!(!valid_player_name("!bang"));
    assert!(!valid_player_name("  "));
    assert!(!valid_player_name("Ärger"));
}

#[test]
fn muted_and_blocked_list_only_those_online() {
    let social = FakeSocial {
        hidden: vec![id(2), id(7)],
        blocked: HashSet::from([id(3), id(7)]),
        draft_for: None,
    };
    let log = log_of(vec![chat_from(id(3), "Alice", true)]);
    let mut list = PlayerList::default();
    list.show_page(Page::Muted, &feed(), &log, &social);
    assert_eq!(names(&list), ["bob"]);
    assert_eq!(list.rows[0].visibility, Visibility::Muted);
    list.show_page(Page::Blocked, &feed(), &log, &social);
    assert_eq!(names(&list), ["Alice"]);
    assert!(list.rows[0].recent_messages);
    assert_eq!(list.rows[0].visibility, Visibility::Blocked);
}

#[test]
fn empty_pages_and_searches_without_results() {
    let social = FakeSocial::default();
    let log = log_of(Vec::new());
    let mut list = PlayerList::default();
    list.show_page(Page::Muted, &feed(), &log, &social);
    assert_eq!(list.shown, Shown::Empty);
    assert!(list.rows.is_empty());
    let alone = SocialFeed {
        own: id(1),
        online: vec![listed(id(1), "Me")],
        ..SocialFeed::default()
    };
    list.show_page(Page::All, &alone, &log, &social);
    assert_eq!(list.shown, Shown::Empty);
    assert!(list.update_filter("zzz"));
    list.show_page(Page::All, &feed(), &log, &social);
    assert_eq!(list.shown, Shown::NoResults);
    assert!(!list.filter_empty());
}

#[test]
fn the_search_filters_by_name_ignoring_case() {
    let mut list = PlayerList::default();
    assert!(list.update_filter("al"));
    // `equalsIgnoreCase`: the same filter in other case changes nothing.
    assert!(!list.update_filter("AL"));
    list.show_page(
        Page::All,
        &feed(),
        &log_of(Vec::new()),
        &FakeSocial::default(),
    );
    assert_eq!(names(&list), ["Alice"]);
}

#[test]
fn the_all_tab_counts_everyone_but_me() {
    let log = log_of(vec![
        chat_from(id(8), "Chatter", true),
        chat_from(id(9), "Unsigned", false),
        chat_from(id(2), "bob", true),
        chat_from(id(1), "Me", true),
    ]);
    // Five others online, one seen, one more in the chat log.
    assert_eq!(PlayerList::count_all_except_me(&feed(), &log), 7);
    let alone = SocialFeed {
        own: id(1),
        online: vec![listed(id(1), "Me")],
        ..SocialFeed::default()
    };
    assert_eq!(
        PlayerList::count_all_except_me(&alone, &log_of(Vec::new())),
        0
    );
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
    // On the muted page only the muted come in; the first replaces the empty text.
    list.show_page(Page::Muted, &feed(), &log_of(Vec::new()), &social);
    list.add_player(id(11), "Shown", true, Page::Muted, &social);
    assert_eq!((list.rows.len(), list.shown), (0, Shown::Empty));
    let muted = FakeSocial {
        hidden: vec![id(12)],
        ..FakeSocial::default()
    };
    list.add_player(id(12), "Muted", true, Page::Muted, &muted);
    assert_eq!((names(&list), list.shown), (vec!["Muted"], Shown::Rows));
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
fn friend_buttons_follow_the_friend_state() {
    let single = |label, active, loading| FriendButtons::Single {
        label,
        active,
        loading,
    };
    // Not loaded: the old label, off.
    assert_eq!(
        friend_buttons(None, FriendLabel::Unfriend),
        single(FriendLabel::Unfriend, false, false)
    );
    let listed = |state, pending| friend_buttons(Some((state, pending)), FriendLabel::default());
    assert_eq!(
        listed(FriendState::Friends, None),
        single(FriendLabel::Unfriend, true, false)
    );
    assert_eq!(
        listed(FriendState::NotFriends, None),
        single(FriendLabel::SendRequest, true, false)
    );
    assert_eq!(
        listed(FriendState::NotFriends, Some(FriendAction::AddFriend)),
        single(FriendLabel::SendRequest, false, true)
    );
    assert_eq!(
        listed(FriendState::RequestSent, Some(FriendAction::RevokeOutgoing)),
        single(FriendLabel::CancelRequest, false, true)
    );
    // Another action running: off, but not loading.
    assert_eq!(
        listed(FriendState::Friends, Some(FriendAction::AcceptIncoming)),
        single(FriendLabel::Unfriend, false, false)
    );
    assert_eq!(
        listed(FriendState::RequestReceived, None),
        FriendButtons::Incoming {
            active: true,
            accept_loading: false,
            decline_loading: false,
        }
    );
    assert_eq!(
        listed(
            FriendState::RequestReceived,
            Some(FriendAction::DeclineIncoming)
        ),
        FriendButtons::Incoming {
            active: false,
            accept_loading: false,
            decline_loading: true,
        }
    );
}

#[test]
fn player_options_layout() {
    let layout = OptionsLayout::new((427.0, 240.0), 120.0);
    // 110 + 10 + 200 wide, centred; the 160 high portrait between 21 and 207.
    assert_eq!(layout.portrait, Rect::new(53.0, 34.0, 110.0, 160.0));
    // The 118 high column in the middle of the row.
    assert_eq!(layout.profile, (173.0, 55.0));
    assert_eq!(layout.friend, Rect::new(173.0, 101.0, 200.0, 20.0));
    assert_eq!(layout.accept, Rect::new(173.0, 101.0, 98.0, 20.0));
    assert_eq!(layout.decline, Rect::new(275.0, 101.0, 98.0, 20.0));
    assert_eq!(layout.mute, Rect::new(173.0, 127.0, 200.0, 20.0));
    assert_eq!(layout.report, Rect::new(173.0, 153.0, 200.0, 20.0));
    assert_eq!(layout.done, Rect::new(113.0, 213.0, 200.0, 20.0));
    // A profile wider than the buttons widens the column.
    let wide = OptionsLayout::new((427.0, 240.0), 240.0);
    assert_eq!(wide.portrait.x, 33.0);
    assert_eq!(wide.friend.x, 153.0);
}

#[test]
fn other_players_layout() {
    let feed = std::rc::Rc::new(std::cell::RefCell::new(feed()));
    let mut screen = SocialInteractionsScreen::new(feed, false);
    screen.set_size((427.0, 240.0));
    let panel = screen.layout();
    assert_eq!(HEADER_H, 32.0);
    assert_eq!(SEARCH_W, 185.0);
    let sort = screen.sort_at();
    assert_eq!(
        sort,
        Rect::new(panel.x + 6.0, panel.content_y + 5.0, 20.0, 20.0)
    );
    let search = screen.search_rect();
    assert_eq!(search.x, sort.x + 23.0);
    assert_eq!(search.x + search.w, panel.x + 6.0 + LIST_W);
    let list = screen.list_rect();
    assert_eq!(
        list,
        Rect::new(
            panel.x,
            panel.content_y + 32.0,
            OVERLAY_W,
            panel.content_h - 32.0
        )
    );
    assert_eq!(
        screen.first_row(),
        Rect::new(panel.x + 6.0, list.y + 3.0, LIST_W, ENTRY_H)
    );
    // A click beside the panel and its border closes; on the border it doesn't.
    assert!(screen.closes_at(panel.x - 9.0, list.y));
    assert!(!screen.closes_at(panel.x - 8.0, list.y));
    assert!(!screen.closes_at(panel.x + 10.0, list.y + 10.0));
}

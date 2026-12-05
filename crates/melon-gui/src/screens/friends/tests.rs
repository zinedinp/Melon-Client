use melon_net::friends::ListState;
use melon_services::{FriendDto, PresenceResponse, PresenceStatus, PresenceStatusDto};
use uuid::Uuid;

use super::content::{
    Content, FriendRow, Item, Tab, Texts, View, friends_tab, loading_dots, pending_tab,
};
use super::overlay::{AddState, ENTRY_W, EntryButton};
use super::{FriendsOverlayScreen, toggle};
use crate::screen::{FriendsRole, ScreenAction};

/// A window of 420 by 280: the overlay at (100, 40), its tabs 200 high.
const SIZE: (f32, f32) = (420.0, 280.0);

fn dto(n: u128, name: &str) -> FriendDto {
    FriendDto {
        profile_id: Uuid::from_u128(n),
        name: name.to_owned(),
    }
}

fn presence(entries: &[(u128, PresenceStatus)]) -> PresenceResponse {
    PresenceResponse {
        presence: entries
            .iter()
            .map(|&(n, status)| PresenceStatusDto {
                profile_id: Uuid::from_u128(n),
                pmid: None,
                status: Some(status),
                last_updated: None,
            })
            .collect(),
    }
}

/// Lists of that many entries, ids from 100, 200 and 300.
fn lists(friends: u128, incoming: u128, outgoing: u128) -> View {
    let names = |offset: u128, count: u128| -> Vec<FriendDto> {
        (offset..offset + count).map(|n| dto(n, "x")).collect()
    };
    View::of(
        ListState::Success,
        names(100, friends),
        names(200, incoming),
        names(300, outgoing),
        &PresenceResponse::default(),
    )
}

fn names(view: &View) -> Vec<&str> {
    match view {
        View::Lists { friends, .. } => friends.iter().map(|row| row.dto.name.as_str()).collect(),
        View::Loading | View::Error(_) => Vec::new(),
    }
}

fn overlay(view: View) -> FriendsOverlayScreen {
    let mut screen = FriendsOverlayScreen::new(true);
    screen.set_view(view, Texts::default(), SIZE);
    screen
}

#[test]
fn view_maps_the_state_and_sorts_by_presence() {
    let none = PresenceResponse::default();
    assert_eq!(
        View::of(
            ListState::Loading,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            &none
        ),
        View::Loading
    );
    let key = ListState::ConnectionIssue
        .error_key()
        .expect("an error state");
    assert_eq!(
        View::of(
            ListState::ConnectionIssue,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            &none
        ),
        View::Error(key)
    );
    let friends = vec![
        dto(1, "offline"),
        dto(2, "online"),
        dto(3, "server"),
        dto(4, "hosting"),
        dto(5, "singleplayer"),
    ];
    let statuses = presence(&[
        (2, PresenceStatus::Online),
        (3, PresenceStatus::PlayingServer),
        (4, PresenceStatus::PlayingHostedServer),
        (5, PresenceStatus::PlayingOffline),
    ]);
    let mut view = View::of(
        ListState::Success,
        friends,
        Vec::new(),
        Vec::new(),
        &statuses,
    );
    assert_eq!(
        names(&view),
        ["hosting", "server", "singleplayer", "online", "offline"]
    );
    // A presence update changes the statuses, not the order.
    view.apply_presence(&presence(&[(1, PresenceStatus::PlayingHostedServer)]));
    assert_eq!(
        names(&view),
        ["hosting", "server", "singleplayer", "online", "offline"]
    );
    let View::Lists { friends, .. } = &view else {
        panic!("lists expected");
    };
    assert_eq!(
        friends[4],
        FriendRow {
            dto: dto(1, "offline"),
            status: Some(PresenceStatus::PlayingHostedServer),
        }
    );
    assert_eq!(friends[0].status, None);
}

#[test]
fn add_widget_follows_its_state() {
    let mut screen = overlay(lists(0, 0, 0));
    screen.apply(AddState::EmptyInput, Some(ListState::Success));
    assert_eq!(screen.add_state(), (true, false, false));
    screen.apply(AddState::Ready, Some(ListState::Success));
    assert_eq!(screen.add_state(), (true, true, false));
    screen.apply(AddState::Ready, Some(ListState::Loading));
    assert_eq!(screen.add_state(), (true, false, false));
    screen.apply(AddState::Sending, Some(ListState::Success));
    assert_eq!(screen.add_state(), (false, false, true));
    screen.apply(AddState::Disabled, Some(ListState::Success));
    assert_eq!(screen.add_state(), (false, false, false));
}

#[test]
fn clicks_outside_the_panel_close_it() {
    let screen = overlay(lists(0, 0, 0));
    // The panel: x 92..=328, from the tabs' top (13) to the frame's bottom (256).
    assert!(screen.closes_at(91.0, 100.0));
    assert!(!screen.closes_at(92.0, 100.0));
    assert!(!screen.closes_at(328.0, 100.0));
    assert!(screen.closes_at(329.0, 100.0));
    assert!(screen.closes_at(200.0, 12.0));
    assert!(!screen.closes_at(200.0, 13.0));
    assert!(!screen.closes_at(200.0, 256.0));
    assert!(screen.closes_at(200.0, 257.0));
}

#[test]
fn entry_buttons_hit_their_rows() {
    let mut screen = overlay(lists(2, 1, 1));
    // Friends: the list starts under the add widget at y 84, entries 28 high,
    // the button 20 square at the entry's right edge, 4 down.
    let right = 100.0 + 8.0 + ENTRY_W - 20.0;
    assert_eq!(
        screen.button_at(right + 1.0, 84.0 + 5.0),
        Some((Uuid::from_u128(100), EntryButton::Remove))
    );
    assert_eq!(
        screen.button_at(right + 1.0, 84.0 + 28.0 + 5.0),
        Some((Uuid::from_u128(101), EntryButton::Remove))
    );
    assert_eq!(screen.button_at(right - 1.0, 84.0 + 5.0), None);
    assert_eq!(screen.button_at(right + 1.0, 84.0 + 1.0), None);

    // Pending: a header (8 high without text), the request, a header, the sent one.
    screen.select(Tab::Pending);
    let incoming = 40.0 + 8.0 + 5.0;
    assert_eq!(
        screen.button_at(right + 1.0, incoming),
        Some((Uuid::from_u128(200), EntryButton::Decline))
    );
    assert_eq!(
        screen.button_at(right - 24.0 + 1.0, incoming),
        Some((Uuid::from_u128(200), EntryButton::Accept))
    );
    let outgoing = 40.0 + 8.0 + 28.0 + 8.0 + 5.0;
    assert_eq!(
        screen.button_at(right + 1.0, outgoing),
        Some((Uuid::from_u128(300), EntryButton::Revoke))
    );
}

#[test]
fn friends_key_toggles_like_vanilla() {
    assert!(matches!(
        toggle(Some(FriendsRole::Overlay { typing: false }), true),
        Some(ScreenAction::Back)
    ));
    assert!(toggle(Some(FriendsRole::Overlay { typing: true }), true).is_none());
    assert!(toggle(Some(FriendsRole::Other), true).is_none());
    assert!(toggle(None, false).is_none());
    // Without friends (none started here) neither a host nor the world opens it.
    assert!(toggle(Some(FriendsRole::Host), false).is_none());
    assert!(toggle(None, true).is_none());
}

fn heights(content: &Content) -> Vec<(f32, f32)> {
    content
        .items
        .iter()
        .map(|placed| (placed.y, placed.h))
        .collect()
}

#[test]
fn tab_contents_stack_and_centre() {
    let texts = Texts::default();
    // Loading: the dots widget centred in the frame.
    let loading = friends_tab(&View::Loading, &texts, 200.0);
    assert_eq!(loading.height, 200.0);
    assert_eq!(heights(&loading), [(86.0, 28.0)]);
    assert!(matches!(
        loading.items[0].item,
        Item::Loading("gui.friends.loading_friends")
    ));

    // Empty: the picture over the text, 8 apart, centred.
    let empty = friends_tab(&lists(0, 0, 0), &texts, 156.0);
    assert_eq!(empty.height, 156.0);
    assert_eq!(heights(&empty), [(46.0, 48.0), (102.0, 8.0)]);
    assert_eq!(empty.items[0].x, 38.0);

    // Friends, then the footer; taller than the frame it scrolls.
    let full = friends_tab(&lists(3, 0, 0), &texts, 50.0);
    assert_eq!(full.height, 3.0 * 28.0 + 8.0);
    assert!(matches!(
        full.items[3].item,
        Item::Text { footer: true, .. }
    ));

    let pending = pending_tab(&lists(0, 1, 2), &texts, 200.0);
    assert_eq!(
        heights(&pending),
        [
            (0.0, 8.0),
            (8.0, 28.0),
            (36.0, 8.0),
            (44.0, 28.0),
            (72.0, 28.0)
        ]
    );
    assert_eq!(pending.height, 100.0);
    let only_sent = pending_tab(&lists(0, 0, 1), &texts, 200.0);
    assert!(matches!(only_sent.items[1].item, Item::Outgoing(0)));
    let none = pending_tab(&lists(5, 0, 0), &texts, 200.0);
    assert_eq!(heights(&none), [(96.0, 8.0)]);
}

#[test]
fn loading_dots_cycle_every_300_ms() {
    assert_eq!(loading_dots(0), "O o o");
    assert_eq!(loading_dots(299), "O o o");
    assert_eq!(loading_dots(300), "o O o");
    assert_eq!(loading_dots(600), "o o O");
    assert_eq!(loading_dots(900), "o O o");
    assert_eq!(loading_dots(1200), "O o o");
}

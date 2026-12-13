use melon_net::friends::ListState;
use melon_net::social::Visibility;
use melon_services::{FriendDto, PresenceResponse, PresenceStatus, PresenceStatusDto};
use uuid::Uuid;

use super::content::{
    Content, Item, Tab, Texts, View, friends_tab, loading_dots, pending_tab, shown_friends,
};
use super::overlay::{AddState, EntryButton};
use super::panel::{PanelLayout, PlayerStatus, SortBy};
use super::{FriendsOverlayScreen, toggle};
use crate::screen::{FriendsRole, ScreenAction};

/// A window of 420 by 280: the panel at x 100, its tabs at y 19, its content
/// from y 47, 215 high.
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

fn view(friends: Vec<FriendDto>, presence: &PresenceResponse) -> View {
    View::of(
        ListState::Success,
        [friends, Vec::new(), Vec::new()],
        presence,
        true,
        |_| Visibility::Normal,
    )
}

/// Lists of that many entries, ids from 100, 200 and 300.
fn lists(friends: u128, incoming: u128, outgoing: u128) -> View {
    let names = |offset: u128, count: u128| -> Vec<FriendDto> {
        (offset..offset + count).map(|n| dto(n, "x")).collect()
    };
    View::of(
        ListState::Success,
        [
            names(100, friends),
            names(200, incoming),
            names(300, outgoing),
        ],
        &PresenceResponse::default(),
        true,
        |_| Visibility::Normal,
    )
}

fn shown_names(view: &View, filter: &str, sort: SortBy) -> Vec<String> {
    match view {
        View::Lists { friends, .. } => shown_friends(friends, filter, sort)
            .into_iter()
            .map(|i| friends[i].dto.name.clone())
            .collect(),
        View::Loading | View::Error(_) => Vec::new(),
    }
}

fn overlay(view: View) -> FriendsOverlayScreen {
    let mut screen = FriendsOverlayScreen::new(true);
    screen.set_view(view, Texts::default(), SIZE);
    screen
}

#[test]
fn panel_follows_the_window() {
    let layout = PanelLayout::new(SIZE);
    assert_eq!(
        layout,
        PanelLayout {
            x: 100.0,
            tabs_y: 19.0,
            content_y: 47.0,
            content_h: 215.0,
        }
    );
    // The panel takes what the window has; the tabs stay under the title.
    let short = PanelLayout::new((300.0, 100.0));
    assert_eq!((short.x, short.tabs_y, short.content_h), (40.0, 19.0, 35.0));
}

#[test]
fn view_maps_the_state_and_the_list_sorts_and_filters() {
    let none = PresenceResponse::default();
    let empty = || [Vec::new(), Vec::new(), Vec::new()];
    assert_eq!(
        View::of(ListState::Loading, empty(), &none, true, |_| {
            Visibility::Normal
        }),
        View::Loading
    );
    let key = ListState::ConnectionIssue
        .error_key()
        .expect("an error state");
    assert_eq!(
        View::of(ListState::ConnectionIssue, empty(), &none, true, |_| {
            Visibility::Normal
        }),
        View::Error(key)
    );
    let friends = vec![
        dto(1, "offline"),
        dto(2, "Online"),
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
    let mut view = view(friends, &statuses);
    assert_eq!(
        shown_names(&view, "", SortBy::Presence),
        ["hosting", "server", "singleplayer", "Online", "offline"]
    );
    // Case-insensitive, as `String.CASE_INSENSITIVE_ORDER`.
    assert_eq!(
        shown_names(&view, "", SortBy::Alphabetical),
        ["hosting", "offline", "Online", "server", "singleplayer"]
    );
    assert_eq!(
        shown_names(&view, "ON", SortBy::Alphabetical),
        ["Online"]
    );
    // A presence update changes the statuses.
    view.apply_presence(&presence(&[(1, PresenceStatus::PlayingHostedServer)]));
    let View::Lists { friends, .. } = &view else {
        panic!("lists expected");
    };
    assert_eq!(
        friends[0].status,
        PlayerStatus {
            presence: Some(PresenceStatus::PlayingHostedServer),
            visibility: Visibility::Normal,
        }
    );
    assert_eq!(friends[1].status.presence, None);
}

#[test]
fn the_visibility_comes_with_the_row() {
    let view = View::of(
        ListState::Success,
        [vec![dto(1, "a"), dto(2, "b")], Vec::new(), Vec::new()],
        &PresenceResponse::default(),
        true,
        |id| {
            if id == Uuid::from_u128(2) {
                Visibility::Blocked
            } else {
                Visibility::Normal
            }
        },
    );
    let View::Lists { friends, .. } = &view else {
        panic!("lists expected");
    };
    assert_eq!(friends[0].status.visibility, Visibility::Normal);
    assert_eq!(friends[1].status.visibility, Visibility::Blocked);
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
    // The content expanded by 8: x 92..328, y 39..270.
    assert!(screen.closes_at(91.0, 100.0));
    assert!(!screen.closes_at(92.0, 100.0));
    assert!(!screen.closes_at(327.0, 100.0));
    assert!(screen.closes_at(328.0, 100.0));
    assert!(!screen.closes_at(200.0, 269.0));
    assert!(screen.closes_at(200.0, 270.0));
    // The tab bar is above the panel but is no outside.
    assert!(!screen.closes_at(150.0, 25.0));
    assert!(screen.closes_at(330.0, 25.0));
}

#[test]
fn entry_buttons_hit_their_rows() {
    let mut screen = overlay(lists(2, 1, 1));
    // Friends: the list under the 62 high header, from y 109, rows 29 high; the
    // profile button over the face, at (107, row + 2), 24 square.
    assert_eq!(
        screen.button_at(107.0, 111.0),
        Some((Uuid::from_u128(100), EntryButton::Profile))
    );
    assert_eq!(
        screen.button_at(130.0, 138.0 + 2.0 + 23.0),
        Some((Uuid::from_u128(101), EntryButton::Profile))
    );
    assert_eq!(screen.button_at(131.0, 111.0), None);
    assert_eq!(screen.button_at(107.0, 110.0), None);

    // Pending: a header (8 high without text), the request, a header, the sent one;
    // no search bar under 15 requests. Buttons 20 square at the right edge (294),
    // the next 24 left of it.
    screen.select(Tab::Pending);
    let incoming = 47.0 + 8.0 + 4.0;
    assert_eq!(
        screen.button_at(294.0, incoming),
        Some((Uuid::from_u128(200), EntryButton::Decline))
    );
    assert_eq!(
        screen.button_at(270.0, incoming),
        Some((Uuid::from_u128(200), EntryButton::Accept))
    );
    assert_eq!(screen.button_at(293.0, incoming), None);
    let outgoing = 47.0 + 8.0 + 29.0 + 8.0 + 4.0;
    assert_eq!(
        screen.button_at(313.0, outgoing + 19.0),
        Some((Uuid::from_u128(300), EntryButton::Revoke))
    );
}

#[test]
fn the_box_filters_the_friends() {
    let friends = vec![dto(1, "Alex"), dto(2, "Steve"), dto(3, "alexa")];
    let mut screen = overlay(view(friends, &PresenceResponse::default()));
    assert_eq!(
        screen.shown("", SortBy::Alphabetical),
        ["Alex", "alexa", "Steve"]
    );
    screen.set_filter("alex");
    assert!(screen.has_item(Tab::Friends, |item| matches!(item, Item::Friend(0))));
    assert!(!screen.has_item(Tab::Friends, |item| matches!(item, Item::Friend(1))));
    // The manage account footer only without a filter.
    assert!(!screen.has_item(Tab::Friends, |item| matches!(
        item,
        Item::Text { footer: true, .. }
    )));
    screen.set_filter("");
    assert!(screen.has_item(Tab::Friends, |item| matches!(
        item,
        Item::Text { footer: true, .. }
    )));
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
    let unfiltered = ("", SortBy::Presence);
    // Loading: the dots widget centred in the frame.
    let loading = friends_tab(&View::Loading, &texts, 200.0, unfiltered);
    assert_eq!(loading.height, 200.0);
    assert_eq!(heights(&loading), [(86.0, 28.0)]);
    assert!(matches!(
        loading.items[0].item,
        Item::Loading("gui.friends.loading_friends")
    ));

    // Empty: the picture over the text, 8 apart, centred.
    let empty = friends_tab(&lists(0, 0, 0), &texts, 156.0, unfiltered);
    assert_eq!(empty.height, 156.0);
    assert_eq!(heights(&empty), [(46.0, 48.0), (102.0, 8.0)]);
    assert_eq!(empty.items[0].x, 40.0);

    // Friends, then the footer 6 below; taller than the frame it scrolls.
    let full = friends_tab(&lists(3, 0, 0), &texts, 50.0, unfiltered);
    assert_eq!(full.height, 3.0 * 29.0 + 6.0 + 8.0);
    assert!(matches!(
        full.items[3].item,
        Item::Text { footer: true, .. }
    ));
    // Nobody matching: the no results text, centred.
    let none = friends_tab(&lists(3, 0, 0), &texts, 200.0, ("y", SortBy::Presence));
    assert_eq!(heights(&none), [(96.0, 8.0)]);

    let pending = pending_tab(&lists(0, 1, 2), &texts, 200.0, "");
    assert_eq!(
        heights(&pending),
        [
            (0.0, 8.0),
            (8.0, 29.0),
            (37.0, 8.0),
            (45.0, 29.0),
            (74.0, 29.0)
        ]
    );
    assert_eq!(pending.height, 103.0);
    let only_sent = pending_tab(&lists(0, 0, 1), &texts, 200.0, "");
    assert!(matches!(only_sent.items[1].item, Item::Outgoing(0)));
    let empty = pending_tab(&lists(5, 0, 0), &texts, 200.0, "");
    assert_eq!(heights(&empty), [(96.0, 8.0)]);
    let filtered = pending_tab(&lists(0, 1, 2), &texts, 200.0, "y");
    assert_eq!(heights(&filtered), [(96.0, 8.0)]);
}

#[test]
fn pending_tab_is_off_without_requests_and_searchable_from_15() {
    let disabled = View::of(
        ListState::Success,
        [Vec::new(), vec![dto(1, "a")], Vec::new()],
        &PresenceResponse::default(),
        false,
        |_| Visibility::Normal,
    );
    let texts = Texts::default();
    let content = pending_tab(&disabled, &texts, 200.0, "");
    assert_eq!(content.items.len(), 1);
    assert!(!disabled.pending_searchable());
    assert!(!lists(0, 7, 7).pending_searchable());
    assert!(lists(0, 8, 7).pending_searchable());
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

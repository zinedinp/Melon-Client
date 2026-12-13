//! What the overlay's tabs show (`FriendsTab`, `PendingTab`): the friends state,
//! filtered and sorted, turned into elements placed one under the other in the
//! scrolled list.

use melon_assets::i18n::Lang;
use melon_net::friends::ListState;
use melon_net::social::Visibility;
use melon_services::{FriendDto, PresenceResponse, PresenceStatus};
use miraculix::cast::Cast;

use super::panel::{ENTRY_H, LIST_W, PlayerStatus, SortBy, matches_filter};
use super::scroll::lines_height;
use super::{GRAY, linked_text, styled_key};
use crate::text::font::Font;
use crate::text::{self, Format, StyledText};

/// `FocusableTextWidget.DEFAULT_PADDING`.
const TEXT_PADDING: f32 = 4.0;
/// `LoadingDotsWidget`'s height: two lines, their gap and padding.
const LOADING_H: f32 = 2.0 + 9.0 + 6.0 + 9.0 + 2.0;
/// `ILLUSTRATION`'s size and the empty state's spacing.
pub(super) const ILLUSTRATION_W: f32 = 128.0;
pub(super) const ILLUSTRATION_H: f32 = 48.0;
const EMPTY_SPACING: f32 = 8.0;
/// `MANAGE_ACCOUNT_FOOTER_MARGIN`.
const FOOTER_MARGIN: f32 = 6.0;
/// `SEARCH_BAR_REQUEST_THRESHOLD`: requests from which the Pending tab can be searched.
pub(super) const SEARCH_THRESHOLD: usize = 15;

/// The overlay's two tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Friends,
    Pending,
}

/// A friend with what they are doing (`FriendEntry`'s `PresenceStatusWidget`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FriendRow {
    pub(super) dto: FriendDto,
    pub(super) status: PlayerStatus,
}

/// `refreshLists`' outcome for one state of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum View {
    Loading,
    /// An error state's message key.
    Error(&'static str),
    Lists {
        /// Every friend, in the list's order.
        friends: Vec<FriendRow>,
        incoming: Vec<FriendDto>,
        outgoing: Vec<FriendDto>,
        /// `isAllowFriendRequests`.
        requests_allowed: bool,
    },
}

impl View {
    /// `refreshLists`: the state and lists; `visibility` is how each friend's chat
    /// is kept from this player.
    pub(super) fn of(
        state: ListState,
        lists: [Vec<FriendDto>; 3],
        presence: &PresenceResponse,
        requests_allowed: bool,
        visibility: impl Fn(uuid::Uuid) -> Visibility,
    ) -> Self {
        if state == ListState::Loading {
            return Self::Loading;
        }
        if let Some(key) = state.error_key() {
            return Self::Error(key);
        }
        let [friends, incoming, outgoing] = lists;
        let friends = friends
            .into_iter()
            .map(|dto| FriendRow {
                status: PlayerStatus {
                    presence: presence_of(presence, &dto),
                    visibility: visibility(dto.profile_id),
                },
                dto,
            })
            .collect();
        Self::Lists {
            friends,
            incoming,
            outgoing,
            requests_allowed,
        }
    }

    /// `FriendsTab.applyPresenceUpdate`: the statuses change, the order stays.
    pub(super) fn apply_presence(&mut self, presence: &PresenceResponse) {
        if let Self::Lists { friends, .. } = self {
            for row in friends {
                row.status.presence = presence_of(presence, &row.dto);
            }
        }
    }

    /// The incoming requests counted on the Pending tab's button.
    pub(super) fn incoming_count(&self) -> Option<usize> {
        match self {
            Self::Lists { incoming, .. } => Some(incoming.len()),
            Self::Loading | Self::Error(_) => None,
        }
    }

    /// Whether the Pending tab has its search bar (`showSearchBar`).
    pub(super) fn pending_searchable(&self) -> bool {
        match self {
            Self::Lists {
                incoming,
                outgoing,
                requests_allowed: true,
                ..
            } => incoming.len() + outgoing.len() >= SEARCH_THRESHOLD,
            _ => false,
        }
    }
}

/// `PresenceStatusWidget.applyPresenceForProfile`: the first presence of `dto`'s profile.
fn presence_of(presence: &PresenceResponse, dto: &FriendDto) -> Option<PresenceStatus> {
    presence
        .presence
        .iter()
        .find(|status| status.profile_id == dto.profile_id)
        .and_then(|status| status.status)
}

/// One element of a tab's list.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    /// `LoadingDotsWidget` with its message.
    Loading(&'static str),
    /// A `FocusableTextWidget`: centred lines, 4 pixels of padding around them.
    /// `footer`: the manage account footer, whose link clicks.
    Text {
        lines: Vec<StyledText>,
        footer: bool,
    },
    /// The empty Friends tab's picture.
    Illustration,
    /// A row of [`View::Lists`]' lists, by index.
    Friend(usize),
    Incoming(usize),
    Outgoing(usize),
}

/// An element and where it is: `x` and `y` from the list's top left.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Placed {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) item: Item,
}

/// A tab's list and its height.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Content {
    pub(super) items: Vec<Placed>,
    pub(super) height: f32,
}

impl Content {
    fn push(&mut self, h: f32, item: Item) {
        self.items.push(Placed {
            x: 0.0,
            y: self.height,
            w: LIST_W,
            h,
            item,
        });
        self.height += h;
    }

    /// `showCenteredContent`: the items `child_h` high centred in a list at
    /// least `frame_h` high (`alignVerticallyMiddle`).
    fn centered(frame_h: f32, child_h: f32, items: impl FnOnce(&mut Self, f32)) -> Self {
        let mut content = Self::default();
        let height = frame_h.max(child_h);
        items(&mut content, ((height - child_h) / 2.0).trunc());
        content.height = height;
        content
    }
}

/// `createCenteredText`: `text` wrapped inside the padding.
fn text_lines(font: &Font, text: &StyledText) -> Vec<StyledText> {
    text::wrap(font, text, LIST_W - TEXT_PADDING * 2.0)
}

/// The height of a text element of `lines`.
fn text_height(lines: &[StyledText]) -> f32 {
    lines_height(lines.len()) + TEXT_PADDING * 2.0
}

/// The tabs' texts, wrapped for the list's width in the current language.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Texts {
    /// Each error state's message, gray.
    errors: Vec<(&'static str, Vec<StyledText>)>,
    empty_state: Vec<StyledText>,
    manage_account: Vec<StyledText>,
    no_results: Vec<StyledText>,
    pending_empty: Vec<StyledText>,
    pending_disabled: Vec<StyledText>,
    pending_no_results: Vec<StyledText>,
    received: Vec<StyledText>,
    sent: Vec<StyledText>,
}

impl Texts {
    pub(super) fn new(lang: &Lang, font: &Font) -> Self {
        let gray = |key| text_lines(font, &styled_key(lang, key, Some(GRAY), &[]));
        let header = |key| {
            text_lines(
                font,
                &styled_key(lang, key, None, &[Format::Bold, Format::Underlined]),
            )
        };
        let link = |key| {
            text_lines(
                font,
                &linked_text(lang, key, "gui.friends.empty_state.link", Some(GRAY), GRAY),
            )
        };
        let errors = [
            ListState::UpgradeNeeded,
            ListState::ConnectionIssue,
            ListState::TemporaryUnavailable,
            ListState::UserMayLackActiveProfile,
            ListState::Unauthorized,
            ListState::GenericError,
        ]
        .into_iter()
        .filter_map(ListState::error_key)
        .map(|key| (key, gray(key)))
        .collect();
        Self {
            errors,
            empty_state: link("gui.friends.empty_state"),
            manage_account: link("gui.friends.manage_account_footer"),
            no_results: gray("gui.friends.search.no_results"),
            pending_empty: gray("gui.friends.pending.empty"),
            pending_disabled: gray("gui.friends.pending.disabled"),
            pending_no_results: gray("gui.friends.pending.search.no_results"),
            received: header("gui.friends.pending.received"),
            sent: header("gui.friends.pending.sent"),
        }
    }

    fn error(&self, key: &str) -> Vec<StyledText> {
        self.errors
            .iter()
            .find(|(k, _)| *k == key)
            .map_or_default(|(_, lines)| lines.clone())
    }
}

/// A text element alone, centred.
fn centered_text(frame_h: f32, lines: Vec<StyledText>) -> Content {
    let h = text_height(&lines);
    Content::centered(frame_h, h, |content, top| {
        content.items.push(Placed {
            x: 0.0,
            y: top,
            w: LIST_W,
            h,
            item: Item::Text {
                lines,
                footer: false,
            },
        });
    })
}

/// `LoadingDotsWidget` alone, centred.
fn centered_loading(frame_h: f32, key: &'static str) -> Content {
    Content::centered(frame_h, LOADING_H, |content, top| {
        content.items.push(Placed {
            x: 0.0,
            y: top,
            w: LIST_W,
            h: LOADING_H,
            item: Item::Loading(key),
        });
    })
}

/// The friends `updateEntries` shows: those matching `filter`, in `sort`'s order;
/// indices into `friends`.
pub(super) fn shown_friends(friends: &[FriendRow], filter: &str, sort: SortBy) -> Vec<usize> {
    let mut shown: Vec<usize> = (0..friends.len())
        .filter(|&i| matches_filter(&friends[i].dto.name, filter))
        .collect();
    shown.sort_by(|&a, &b| {
        let row = |i: usize| (friends[i].dto.name.as_str(), friends[i].status.presence);
        sort.compare(row(a), row(b))
    });
    shown
}

/// The Friends tab's list in a scrolled area `frame_h` high; `filter` is the
/// box's text, trimmed.
pub(super) fn friends_tab(
    view: &View,
    texts: &Texts,
    frame_h: f32,
    (filter, sort): (&str, SortBy),
) -> Content {
    match view {
        View::Loading => centered_loading(frame_h, "gui.friends.loading_friends"),
        View::Error(key) => centered_text(frame_h, texts.error(key)),
        View::Lists { friends, .. } if friends.is_empty() => {
            // `showEmpty`: the picture over the text, 8 apart.
            let lines = texts.empty_state.clone();
            let text_h = text_height(&lines);
            let child_h = ILLUSTRATION_H + EMPTY_SPACING + text_h;
            Content::centered(frame_h, child_h, |content, top| {
                content.items.push(Placed {
                    x: ((LIST_W - ILLUSTRATION_W) / 2.0).trunc(),
                    y: top,
                    w: ILLUSTRATION_W,
                    h: ILLUSTRATION_H,
                    item: Item::Illustration,
                });
                content.items.push(Placed {
                    x: 0.0,
                    y: top + ILLUSTRATION_H + EMPTY_SPACING,
                    w: LIST_W,
                    h: text_h,
                    item: Item::Text {
                        lines,
                        footer: false,
                    },
                });
            })
        }
        View::Lists { friends, .. } => {
            let shown = shown_friends(friends, filter, sort);
            if shown.is_empty() {
                return centered_text(frame_h, texts.no_results.clone());
            }
            let mut content = Content::default();
            for index in shown {
                content.push(ENTRY_H, Item::Friend(index));
            }
            if filter.is_empty() {
                let lines = texts.manage_account.clone();
                content.height += FOOTER_MARGIN;
                content.push(
                    text_height(&lines),
                    Item::Text {
                        lines,
                        footer: true,
                    },
                );
            }
            content
        }
    }
}

/// The Pending tab's list in a scrolled area `frame_h` high; `filter` is its
/// search bar's text, trimmed (empty without the bar).
pub(super) fn pending_tab(view: &View, texts: &Texts, frame_h: f32, filter: &str) -> Content {
    let (incoming, outgoing) = match view {
        View::Loading => return centered_loading(frame_h, "gui.friends.loading_requests"),
        View::Error(key) => return centered_text(frame_h, texts.error(key)),
        View::Lists {
            requests_allowed: false,
            ..
        } => return centered_text(frame_h, texts.pending_disabled.clone()),
        View::Lists {
            incoming, outgoing, ..
        } if incoming.is_empty() && outgoing.is_empty() => {
            return centered_text(frame_h, texts.pending_empty.clone());
        }
        View::Lists {
            incoming, outgoing, ..
        } => (incoming, outgoing),
    };
    let shown = |list: &[FriendDto]| -> Vec<usize> {
        (0..list.len())
            .filter(|&i| matches_filter(&list[i].name, filter))
            .collect()
    };
    let (incoming, outgoing) = (shown(incoming), shown(outgoing));
    if incoming.is_empty() && outgoing.is_empty() {
        return centered_text(frame_h, texts.pending_no_results.clone());
    }
    let mut content = Content::default();
    let mut section = |header: &[StyledText], rows: Vec<usize>, item: fn(usize) -> Item| {
        if rows.is_empty() {
            return;
        }
        content.push(
            text_height(header),
            Item::Text {
                lines: header.to_vec(),
                footer: false,
            },
        );
        for index in rows {
            content.push(ENTRY_H, item(index));
        }
    };
    section(&texts.received, incoming, Item::Incoming);
    section(&texts.sent, outgoing, Item::Outgoing);
    content
}

/// `LoadingDotsText.get`: the dots for `millis`.
pub(super) fn loading_dots(millis: u128) -> &'static str {
    const FRAMES: [&str; 4] = ["O o o", "o O o", "o o O", "o O o"];
    FRAMES[(millis / 300 % 4).wrapping_as::<usize>()]
}

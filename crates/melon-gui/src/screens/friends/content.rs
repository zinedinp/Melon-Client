//! What the overlay's tabs show (`FriendsTab`, `PendingTab`): the friends state
//! turned into elements placed one under the other in the scrolled area.

use melon_assets::i18n::Lang;
use melon_net::friends::{ListState, sort_order};
use melon_services::{FriendDto, PresenceResponse, PresenceStatus};
use miraculix::cast::Cast;

use super::scroll::lines_height;
use super::{GRAY, linked_text, styled_key};
use crate::text::font::Font;
use crate::text::{self, Format, StyledText};

/// `getListContentWidth`: the overlay's 220 less the scroll bar's room on both sides.
pub(super) const CONTENT_W: f32 = 204.0;
/// `AbstractFriendsEntryContainerWidget`'s height.
pub(super) const ENTRY_H: f32 = 28.0;
/// `FocusableTextWidget.DEFAULT_PADDING`.
const TEXT_PADDING: f32 = 4.0;
/// `LoadingDotsWidget`'s height: two lines, their gap and padding.
const LOADING_H: f32 = 2.0 + 9.0 + 6.0 + 9.0 + 2.0;
/// `ILLUSTRATION`'s size and the empty state's spacing.
pub(super) const ILLUSTRATION_W: f32 = 128.0;
pub(super) const ILLUSTRATION_H: f32 = 48.0;
const EMPTY_SPACING: f32 = 8.0;

/// The overlay's two tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Friends,
    Pending,
}

/// A friend with what they are doing (`FriendEntry`'s `presence`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FriendRow {
    pub(super) dto: FriendDto,
    pub(super) status: Option<PresenceStatus>,
}

/// `refreshLists`' outcome for one state of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum View {
    Loading,
    /// An error state's message key.
    Error(&'static str),
    Lists {
        friends: Vec<FriendRow>,
        incoming: Vec<FriendDto>,
        outgoing: Vec<FriendDto>,
    },
}

impl View {
    /// `refreshLists`: the state and lists, friends sorted by what they do.
    pub(super) fn of(
        state: ListState,
        friends: Vec<FriendDto>,
        incoming: Vec<FriendDto>,
        outgoing: Vec<FriendDto>,
        presence: &PresenceResponse,
    ) -> Self {
        if state == ListState::Loading {
            return Self::Loading;
        }
        if let Some(key) = state.error_key() {
            return Self::Error(key);
        }
        let mut friends: Vec<FriendRow> = friends
            .into_iter()
            .map(|dto| FriendRow {
                status: presence_of(presence, &dto),
                dto,
            })
            .collect();
        friends.sort_by_key(|row| sort_order(row.status));
        Self::Lists {
            friends,
            incoming,
            outgoing,
        }
    }

    /// `FriendsTab.applyPresenceUpdate`: the statuses change, the order stays.
    pub(super) fn apply_presence(&mut self, presence: &PresenceResponse) {
        if let Self::Lists { friends, .. } = self {
            for row in friends {
                row.status = presence_of(presence, &row.dto);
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
}

/// The first presence of `dto`'s profile.
fn presence_of(presence: &PresenceResponse, dto: &FriendDto) -> Option<PresenceStatus> {
    presence
        .presence
        .iter()
        .find(|status| status.profile_id == dto.profile_id)
        .and_then(|status| status.status)
}

/// One element of a tab's content.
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

/// An element and where it is: `x` and `y` from the content's top left.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Placed {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) item: Item,
}

/// A tab's content and its height.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Content {
    pub(super) items: Vec<Placed>,
    pub(super) height: f32,
}

impl Content {
    fn push(&mut self, x: f32, w: f32, h: f32, item: Item) {
        self.items.push(Placed {
            x,
            y: self.height,
            w,
            h,
            item,
        });
        self.height += h;
    }

    /// `createCenteredFrame(child, CONTENT_W, frame_h)`: the items `child_h`
    /// high centred in a frame at least `frame_h` high.
    fn framed(frame_h: f32, child_h: f32, items: impl FnOnce(&mut Self, f32)) -> Self {
        let mut content = Self::default();
        let height = frame_h.max(child_h);
        items(&mut content, ((height - child_h) / 2.0).trunc());
        content.height = height;
        content
    }
}

/// `createCenteredText`: `text` wrapped inside the padding.
fn text_lines(font: &Font, text: &StyledText) -> Vec<StyledText> {
    text::wrap(font, text, CONTENT_W - TEXT_PADDING * 2.0)
}

/// The height of a text element of `lines`.
fn text_height(lines: &[StyledText]) -> f32 {
    lines_height(lines.len()) + TEXT_PADDING * 2.0
}

/// The tabs' texts, wrapped for the content's width in the current language.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Texts {
    /// Each error state's message, gray.
    errors: Vec<(&'static str, Vec<StyledText>)>,
    empty_state: Vec<StyledText>,
    manage_account: Vec<StyledText>,
    pending_empty: Vec<StyledText>,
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
            pending_empty: gray("gui.friends.pending.empty"),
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

/// A text element alone in a frame.
fn framed_text(frame_h: f32, lines: Vec<StyledText>) -> Content {
    let h = text_height(&lines);
    Content::framed(frame_h, h, |content, top| {
        content.items.push(Placed {
            x: 0.0,
            y: top,
            w: CONTENT_W,
            h,
            item: Item::Text {
                lines,
                footer: false,
            },
        });
    })
}

/// `LoadingDotsWidget` alone in a frame.
fn framed_loading(frame_h: f32, key: &'static str) -> Content {
    Content::framed(frame_h, LOADING_H, |content, top| {
        content.items.push(Placed {
            x: 0.0,
            y: top,
            w: CONTENT_W,
            h: LOADING_H,
            item: Item::Loading(key),
        });
    })
}

/// The Friends tab's content in a scrolled area `frame_h` high.
pub(super) fn friends_tab(view: &View, texts: &Texts, frame_h: f32) -> Content {
    match view {
        View::Loading => framed_loading(frame_h, "gui.friends.loading_friends"),
        View::Error(key) => framed_text(frame_h, texts.error(key)),
        View::Lists { friends, .. } if friends.is_empty() => {
            // `showEmpty`: the picture over the text, 8 apart.
            let lines = texts.empty_state.clone();
            let text_h = text_height(&lines);
            let child_h = ILLUSTRATION_H + EMPTY_SPACING + text_h;
            Content::framed(frame_h, child_h, |content, top| {
                content.items.push(Placed {
                    x: ((CONTENT_W - ILLUSTRATION_W) / 2.0).trunc(),
                    y: top,
                    w: ILLUSTRATION_W,
                    h: ILLUSTRATION_H,
                    item: Item::Illustration,
                });
                content.items.push(Placed {
                    x: 0.0,
                    y: top + ILLUSTRATION_H + EMPTY_SPACING,
                    w: CONTENT_W,
                    h: text_h,
                    item: Item::Text {
                        lines,
                        footer: false,
                    },
                });
            })
        }
        View::Lists { friends, .. } => {
            let mut content = Content::default();
            for index in 0..friends.len() {
                content.push(0.0, CONTENT_W, ENTRY_H, Item::Friend(index));
            }
            let lines = texts.manage_account.clone();
            let h = text_height(&lines);
            content.push(
                0.0,
                CONTENT_W,
                h,
                Item::Text {
                    lines,
                    footer: true,
                },
            );
            content
        }
    }
}

/// The Pending tab's content in a scrolled area `frame_h` high.
pub(super) fn pending_tab(view: &View, texts: &Texts, frame_h: f32) -> Content {
    match view {
        View::Loading => framed_loading(frame_h, "gui.friends.loading_requests"),
        View::Error(key) => framed_text(frame_h, texts.error(key)),
        View::Lists {
            incoming, outgoing, ..
        } if incoming.is_empty() && outgoing.is_empty() => {
            framed_text(frame_h, texts.pending_empty.clone())
        }
        View::Lists {
            incoming, outgoing, ..
        } => {
            let mut content = Content::default();
            let section = |content: &mut Content,
                           header: &[StyledText],
                           rows: usize,
                           item: fn(usize) -> Item| {
                if rows == 0 {
                    return;
                }
                let h = text_height(header);
                content.push(
                    0.0,
                    CONTENT_W,
                    h,
                    Item::Text {
                        lines: header.to_vec(),
                        footer: false,
                    },
                );
                for index in 0..rows {
                    content.push(0.0, CONTENT_W, ENTRY_H, item(index));
                }
            };
            section(
                &mut content,
                &texts.received,
                incoming.len(),
                Item::Incoming,
            );
            section(&mut content, &texts.sent, outgoing.len(), Item::Outgoing);
            content
        }
    }
}

/// `LoadingDotsText.get`: the dots for `millis`.
pub(super) fn loading_dots(millis: u128) -> &'static str {
    const FRAMES: [&str; 4] = ["O o o", "o O o", "o o O", "o O o"];
    FRAMES[(millis / 300 % 4).wrapping_as::<usize>()]
}

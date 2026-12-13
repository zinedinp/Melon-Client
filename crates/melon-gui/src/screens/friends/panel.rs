//! What 26.4's friends overlay and Other Players screen share: the panel under a
//! title with its tab bar (`FriendsOverlayScreen`/`SocialInteractionsScreen`'s
//! layout, `AbstractFriendsTab`, `FriendsOverlayTabButton`), a player's row
//! (`AbstractFriendsEntryContainerWidget`, `FriendEntry`), the profile
//! (`PlayerProfileWidget`, `PresenceStatusWidget`) and the sort button
//! (`FriendsListOrder`).

use std::time::{SystemTime, UNIX_EPOCH};

use melon_assets::i18n::Lang;
use melon_core::math::argb;
use melon_net::social::Visibility;
use melon_services::PresenceStatus;
use miraculix::cast::Cast;
use uuid::Uuid;

use crate::sprite::GuiSprite;
use crate::text::{Format, StyledText, TextStyle};
use crate::widgets::{Rect, Ui};

/// `OVERLAY_WIDTH`: the panel and its tab bar.
pub(crate) const OVERLAY_W: f32 = 220.0;
/// `AbstractFriendsTab.LIST_MARGIN`: the list's inset on both sides.
pub(crate) const LIST_MARGIN: f32 = 6.0;
/// `getListContentWidth`.
pub(crate) const LIST_W: f32 = OVERLAY_W - 2.0 * LIST_MARGIN;
/// `HEADER_HEIGHT`, `HEADER_CONTENT_MARGIN`, `FOOTER_MARGIN`.
const HEADER_H: f32 = 21.0;
const HEADER_CONTENT_MARGIN: f32 = -2.0;
const FOOTER_MARGIN: f32 = 10.0;
/// `BG_BORDER_WIDTH`.
pub(crate) const BORDER: f32 = 8.0;
/// `TAB_BUTTON_HEIGHT` and the tab bar's gap to the panel (`spacing(8)`).
pub(crate) const TAB_H: f32 = 20.0;
const TAB_GAP: f32 = 8.0;
/// `AbstractFriendsTab.SEPARATOR_HEIGHT`.
pub(crate) const SEPARATOR_H: f32 = 2.0;
/// `AbstractFriendsEntryContainerWidget`'s height and `BUTTON_SIZE`.
pub(crate) const ENTRY_H: f32 = 29.0;
pub(crate) const BUTTON: f32 = 20.0;
/// `PlayerProfileWidget.FACE_SIZE`, `FACE_BORDER`, `NAME_LEFT_PADDING`,
/// `NAME_TOP_PADDING`, `LINE_SPACING`.
pub(crate) const FACE: f32 = 24.0;
const FACE_BORDER: f32 = 1.0;
/// The face with its border.
pub(crate) const FACE_BOX: f32 = FACE + 2.0 * FACE_BORDER;
const NAME_LEFT: f32 = 5.0;
const NAME_TOP: f32 = 1.0;
const LINE_SPACING: f32 = 2.0;
const LINE_H: f32 = 9.0;
/// `PlayerProfileWidget`'s height: the face, taller than its two lines.
pub(crate) const PROFILE_H: f32 = FACE_BOX;

/// `PresenceStatusWidget`'s colours: offline (`-6250336`), online (`-16711936`).
pub(crate) const OFFLINE_COLOR: [f32; 4] = argb(0xFFA0_A0A0);
pub(crate) const ONLINE_COLOR: [f32; 4] = argb(0xFF00_FF00);
/// `FriendEntry`'s profile button backdrop (`-1601138544`) and hover outline (`-8355712`).
const PROFILE_BACKDROP: [f32; 4] = argb(0xA090_9090);
const HOVER_OUTLINE: [f32; 4] = argb(0xFF80_8080);
/// `PlayerFaceWidget`'s border (`-16777216`).
const FACE_FILL: [f32; 4] = argb(0xFF00_0000);

/// `HeaderAndFooterLayout(screen, 21, 0)` holding the tab bar over the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PanelLayout {
    /// The panel's left edge, the tab bar's top, the tab's top and height.
    pub(crate) x: f32,
    pub(crate) tabs_y: f32,
    pub(crate) content_y: f32,
    pub(crate) content_h: f32,
}

impl PanelLayout {
    /// For a screen `size` big: the panel centred, as high as fits
    /// (`getTabContentHeight`).
    #[must_use]
    pub(crate) fn new((width, height): (f32, f32)) -> Self {
        let content_h = height - HEADER_H - HEADER_CONTENT_MARGIN - FOOTER_MARGIN - TAB_H - 16.0;
        let total = TAB_H + TAB_GAP + content_h;
        let tabs_y = (HEADER_H + HEADER_CONTENT_MARGIN).min(height - total);
        Self {
            x: ((width - OVERLAY_W) / 2.0).trunc(),
            tabs_y,
            content_y: tabs_y + TAB_H + TAB_GAP,
            content_h,
        }
    }

    /// The title's top: centred in the header.
    #[must_use]
    pub(crate) fn title_y() -> f32 {
        ((HEADER_H - LINE_H) / 2.0).trunc()
    }

    /// The tab button `index` of buttons `widths` wide, left to right.
    #[must_use]
    pub(crate) fn tab(&self, widths: &[f32], index: usize) -> Rect {
        let left: f32 = widths[..index].iter().sum();
        Rect::new(self.x + left, self.tabs_y, widths[index], TAB_H)
    }

    /// The selected tab's area (`contentLayout`).
    #[must_use]
    pub(crate) fn content(&self) -> Rect {
        Rect::new(self.x, self.content_y, OVERLAY_W, self.content_h)
    }

    /// `mouseClicked`: a left click elsewhere than the panel and its border closes
    /// the screen.
    #[must_use]
    pub(crate) fn closes_at(&self, x: f32, y: f32) -> bool {
        let content = self.content();
        !Rect::new(
            content.x - BORDER,
            content.y - BORDER,
            content.w + 2.0 * BORDER,
            content.h + 2.0 * BORDER,
        )
        .contains(x, y)
    }

    /// `BACKGROUND_SPRITE` around the tab's area.
    pub(crate) fn draw_background(&self, ui: &mut Ui) {
        let content = self.content();
        ui.sprite(
            ui.assets.friends.background,
            Rect::new(
                content.x - BORDER,
                content.y - BORDER,
                content.w + 2.0 * BORDER,
                content.h + 2.0 * BORDER + 1.0,
            ),
        );
    }
}

/// `FriendsOverlayTabButton.extractWidgetRenderState`.
pub(crate) fn draw_tab(ui: &mut Ui, rect: Rect, label: &str, selected: bool, hovered: bool) {
    ui.sprite(ui.assets.friends.tab.get(selected, hovered), rect);
    let width = ui.text_width(label);
    if selected {
        let underline = width.min(rect.w - 4.0);
        let left = rect.x + ((rect.w - underline) / 2.0).trunc();
        let color = [1.0; 4];
        ui.fill(Rect::new(left, rect.bottom() - 2.0, underline, 1.0), color);
    }
    let top = rect.y + if selected { 0.0 } else { 1.0 };
    let text_y = ((top + rect.bottom() - LINE_H) / 2.0).trunc() + 1.0;
    let inner = Rect::new(rect.x + 1.0, rect.y, rect.w - 2.0, rect.h);
    scrolling_text(ui, label, inner, text_y, [1.0; 4]);
}

/// `ImageWidget.sprite(width, 2, LIST_SEPARATOR_TOP)`.
pub(crate) fn draw_separator(ui: &mut Ui, x: f32, y: f32, w: f32) {
    ui.sprite(
        ui.assets.friends.list_separator_top,
        Rect::new(x, y, w, SEPARATOR_H),
    );
}

/// `BACKGROUND_LIGHT_SPRITE` behind a tab's header.
pub(crate) fn draw_light_background(ui: &mut Ui, rect: Rect) {
    ui.sprite(ui.assets.friends.background_light, rect);
}

/// `AbstractWidget.renderScrollingString`: `text` centred in `rect`, or sliding
/// back and forth when wider, at `y`.
pub(crate) fn scrolling_text(ui: &mut Ui, text: &str, rect: Rect, y: f32, color: [f32; 4]) {
    let width = ui.text_width(text);
    if width <= rect.w {
        let center = rect.x + (rect.w / 2.0).trunc();
        ui.text(text, center - (width / 2.0).trunc(), y, color);
        return;
    }
    let offset = scroll_offset(width - rect.w, now_seconds());
    ui.clip(rect);
    ui.text(text, rect.x - offset.trunc(), y, color);
    ui.unclip();
}

/// [`scrolling_text`] from the left: `StringWidget.TextOverflow.SCROLLING`.
pub(crate) fn scrolling_left(ui: &mut Ui, text: &StyledText, rect: Rect, y: f32) {
    let width = ui.styled_width(text);
    if width <= rect.w {
        ui.styled(text, rect.x, y, [1.0; 3]);
        return;
    }
    let offset = scroll_offset(width - rect.w, now_seconds());
    ui.clip(rect);
    ui.styled(text, rect.x - offset.trunc(), y, [1.0; 3]);
    ui.unclip();
}

fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64())
}

/// How far text `overflow` pixels too wide is slid at `time` seconds: there and back
/// over at least three seconds, resting at both ends.
#[must_use]
pub(crate) fn scroll_offset(overflow: f32, time: f64) -> f32 {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let overflow = f64::from(overflow);
    let period = (overflow * 0.5).max(3.0);
    let alpha = (FRAC_PI_2 * (TAU * time / period).cos()).sin() / 2.0 + 0.5;
    (alpha * overflow).nearest_as::<f32>()
}

/// `PlayerStatus`: what a player is doing and how this one sees their chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlayerStatus {
    /// `None` is offline.
    pub(crate) presence: Option<PresenceStatus>,
    pub(crate) visibility: Visibility,
}

impl PlayerStatus {
    /// Online or offline, as a player in the list is or isn't.
    #[must_use]
    pub(crate) fn online(online: bool, visibility: Visibility) -> Self {
        Self {
            presence: online.then_some(PresenceStatus::Online),
            visibility,
        }
    }

    /// `PresenceStatusWidget.statusComponent`: the text and its colour.
    #[must_use]
    pub(crate) fn text(self, lang: &Lang) -> (String, [f32; 4]) {
        let (presence, color) = match melon_net::friends::status_key(self.presence) {
            Some(key) => (lang.get(key), ONLINE_COLOR),
            None => (
                lang.get("gui.friends.presence.status.offline"),
                OFFLINE_COLOR,
            ),
        };
        let text = match self.visibility {
            Visibility::Normal => presence.to_owned(),
            Visibility::Muted => lang.format("gui.player_options.status.muted", &[presence]),
            Visibility::Blocked => lang.format("gui.player_options.status.blocked", &[presence]),
        };
        (text, color)
    }
}

/// `FriendsListOrder.SortBy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum SortBy {
    /// Hosting first, offline last, then by name.
    #[default]
    Presence,
    Alphabetical,
}

impl SortBy {
    /// The button's next value (shift: the one before; with two, the same).
    #[must_use]
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Presence => Self::Alphabetical,
            Self::Alphabetical => Self::Presence,
        }
    }

    /// `getTranslation`: the button's tooltip.
    #[must_use]
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Presence => "gui.friends.sort.presence",
            Self::Alphabetical => "gui.friends.sort.alphabetical",
        }
    }

    /// `getSprites`.
    #[must_use]
    pub(crate) fn sprite(self, ui: &Ui) -> GuiSprite {
        let sprites = &ui.assets.friends;
        match self {
            Self::Presence => sprites.sort_presence,
            Self::Alphabetical => sprites.sort_alphabetical,
        }
    }

    /// `getComparator` over names and statuses.
    #[must_use]
    pub(crate) fn compare(
        self,
        (a_name, a_status): (&str, Option<PresenceStatus>),
        (b_name, b_status): (&str, Option<PresenceStatus>),
    ) -> std::cmp::Ordering {
        let names = || compare_names(a_name, b_name);
        match self {
            Self::Presence => melon_net::friends::sort_order(a_status)
                .cmp(&melon_net::friends::sort_order(b_status))
                .then_with(names),
            Self::Alphabetical => names(),
        }
    }
}

/// `String.CASE_INSENSITIVE_ORDER`.
#[must_use]
pub(crate) fn compare_names(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

/// `FriendsListFilter.matchesFilter`: `filter` is the search box's text, trimmed.
#[must_use]
pub(crate) fn matches_filter(name: &str, filter: &str) -> bool {
    filter.is_empty() || name.to_lowercase().contains(&filter.to_lowercase())
}

/// How a `SpriteIconButton` or cycle button looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    Normal,
    Hovered,
    Inactive,
    /// `LoadingButton`'s loading sprite over an inactive button.
    Loading,
}

impl Look {
    #[must_use]
    pub(crate) fn of(active: bool, hovered: bool, loading: bool) -> Self {
        if loading {
            Self::Loading
        } else if !active {
            Self::Inactive
        } else if hovered {
            Self::Hovered
        } else {
            Self::Normal
        }
    }
}

/// A `SpriteIconButton` (or `SpriteIconCycleButton`) as drawn.
#[derive(Clone, Copy)]
pub(crate) struct IconButton {
    pub(crate) look: Look,
    pub(crate) icon: GuiSprite,
    pub(crate) size: (f32, f32),
}

/// `SpriteIconButton.CenteredIcon.extractContents` and
/// `ScaledWidgetSprites.extractCenteredSprite`.
pub(crate) fn draw_icon_button(ui: &mut Ui, rect: Rect, button: IconButton) {
    let textures = ui.assets.button_textures;
    if button.look == Look::Loading {
        ui.sprite(textures.disabled, rect);
        let loading = ui.assets.friends.loading;
        let x = rect.x + ((rect.w - 5.0) / 2.0).trunc();
        let y = rect.y + ((rect.h - 2.0) / 2.0).trunc();
        ui.sprite(loading, Rect::new(x, y, 5.0, 2.0));
        return;
    }
    let background = match button.look {
        Look::Inactive | Look::Loading => textures.disabled,
        Look::Hovered => textures.highlighted,
        Look::Normal => textures.normal,
    };
    ui.sprite(background, rect);
    let (w, h) = button.size;
    let x = rect.x + (rect.w / 2.0).trunc() - (w / 2.0).trunc();
    let y = rect.y + (rect.h / 2.0).trunc() - (h / 2.0).trunc();
    ui.sprite(button.icon, Rect::new(x, y, w, h));
}

/// `PlayerFaceWidget(24, 1, profile)`: the face on black, `FACE_BOX` square at `(x, y)`.
pub(crate) fn draw_face_box(ui: &mut Ui, id: Uuid, x: f32, y: f32, tint: [f32; 4]) {
    ui.fill(Rect::new(x, y, FACE_BOX, FACE_BOX), FACE_FILL);
    let skin = crate::skin_cache::skin(id, ui.assets);
    crate::face::draw_face(
        ui.draw_list,
        skin,
        [x + FACE_BORDER, y + FACE_BORDER],
        FACE,
        true,
        false,
        tint,
    );
}

/// Where a player row's parts are (`AbstractFriendsEntryContainerWidget`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EntryRects {
    pub(crate) face: Rect,
    /// `FriendEntry.profileButton`, over the face.
    pub(crate) profile: Rect,
    /// The name's top left.
    pub(crate) name: (f32, f32),
    /// The status line, when the row has one.
    pub(crate) status: Rect,
}

impl EntryRects {
    /// The parts of a row at `rect`; `two_lines`: name and status
    /// (`getProfileInfoHeight` 20) or the name alone (9).
    #[must_use]
    pub(crate) fn of(rect: Rect, two_lines: bool) -> Self {
        let face = Rect::new(
            rect.x,
            rect.y + ((rect.h - FACE_BOX) / 2.0).trunc(),
            FACE_BOX,
            FACE_BOX,
        );
        let info_h = if two_lines {
            LINE_H * 2.0 + LINE_SPACING
        } else {
            LINE_H
        };
        let name_x = face.right() + NAME_LEFT;
        let name_y = rect.y + ((rect.h - info_h) / 2.0).trunc() + 1.0;
        Self {
            face,
            profile: Rect::new(face.x + 1.0, face.y + 1.0, FACE, FACE),
            name: (name_x, name_y),
            status: Rect::new(
                name_x,
                name_y + LINE_H + LINE_SPACING,
                rect.right() - name_x - 2.0,
                LINE_H,
            ),
        }
    }

    /// A button `BUTTON` square, `from_right` buttons (and their 4 pixel gaps)
    /// left of the row's right edge, centred.
    #[must_use]
    pub(crate) fn button(rect: Rect, from_right: usize) -> Rect {
        let index = from_right.nearest_as::<f32>();
        Rect::new(
            rect.right() - BUTTON - index * (BUTTON + 4.0),
            rect.y + ((rect.h - BUTTON) / 2.0).trunc(),
            BUTTON,
            BUTTON,
        )
    }
}

/// Whether a row is hovered, or focused (clicked on), which outlines it white.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RowHighlight {
    #[default]
    None,
    Hovered,
    Focused,
}

impl RowHighlight {
    /// Focused over hovered, as `FriendEntry` draws them.
    pub(crate) fn of(hovered: bool, focused: bool) -> Self {
        if focused {
            Self::Focused
        } else if hovered {
            Self::Hovered
        } else {
            Self::None
        }
    }
}

/// How a `FriendEntry` is drawn: hovered or focused, its profile button hovered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EntryState {
    pub(crate) highlight: RowHighlight,
    pub(crate) profile_hovered: bool,
    /// `PlayerEntry.isRemoved`: the face shaded, the player gone.
    pub(crate) removed: bool,
}

/// `PlayerEntry.SKIN_SHADE`.
const SKIN_SHADE: [f32; 4] = argb(0xBE00_0000);

/// `AbstractFriendsEntryContainerWidget.extractWidgetRenderState`: the face and the
/// name; with `status`, `FriendEntry`'s status line, profile button and outline.
pub(crate) fn draw_entry(
    ui: &mut Ui,
    rect: Rect,
    (id, name): (Uuid, &str),
    status: Option<PlayerStatus>,
    state: EntryState,
) {
    let rects = EntryRects::of(rect, status.is_some());
    draw_face_box(ui, id, rects.face.x, rects.face.y, [1.0; 4]);
    if state.removed {
        ui.fill(rects.profile, SKIN_SHADE);
    }
    ui.text(name, rects.name.0, rects.name.1, [1.0; 4]);
    let Some(status) = status else {
        return;
    };
    let focused = state.highlight == RowHighlight::Focused;
    if state.highlight != RowHighlight::None {
        ui.fill(rects.profile, PROFILE_BACKDROP);
        let sprites = &ui.assets.friends.profile;
        let sprite = sprites[usize::from(state.profile_hovered || focused)];
        ui.sprite(sprite, rects.profile);
    }
    let (text, color) = status.text(ui.lang);
    let mut styled = StyledText::default();
    styled.push(
        &text,
        &TextStyle {
            color: Some([color[0], color[1], color[2]]),
            ..TextStyle::default()
        },
    );
    scrolling_left(ui, &styled, rects.status, rects.status.y);
    let outline = match state.highlight {
        RowHighlight::Focused => Some([1.0; 4]),
        RowHighlight::Hovered => Some(HOVER_OUTLINE),
        RowHighlight::None => None,
    };
    if let Some(color) = outline {
        outline_rect(
            ui,
            Rect::new(rect.x - 1.0, rect.y, rect.w + 1.0, rect.h - 1.0),
            color,
        );
    }
}

/// `GuiGraphicsExtractor.outline`: a one pixel frame inside `rect`.
pub(crate) fn outline_rect(ui: &mut Ui, rect: Rect, color: [f32; 4]) {
    ui.fill(Rect::new(rect.x, rect.y, rect.w, 1.0), color);
    ui.fill(Rect::new(rect.x, rect.bottom() - 1.0, rect.w, 1.0), color);
    ui.fill(Rect::new(rect.x, rect.y + 1.0, 1.0, rect.h - 2.0), color);
    ui.fill(
        Rect::new(rect.right() - 1.0, rect.y + 1.0, 1.0, rect.h - 2.0),
        color,
    );
}

/// Where `PlayerProfileWidget`'s parts are, its top left at `(x, y)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ProfileRects {
    pub(crate) face: Rect,
    /// `profileNameButton`: copies the name.
    pub(crate) name: Rect,
    /// The status line's top left.
    pub(crate) status: (f32, f32),
}

impl ProfileRects {
    /// `name_w`: the name's width.
    #[must_use]
    pub(crate) fn of(x: f32, y: f32, name_w: f32) -> Self {
        let info_x = x + FACE_BOX + NAME_LEFT;
        let info_h = LINE_H * 2.0 + LINE_SPACING;
        let info_y = y + NAME_TOP + ((FACE_BOX - NAME_TOP - info_h) / 2.0).trunc();
        Self {
            face: Rect::new(x, y, FACE_BOX, FACE_BOX),
            name: Rect::new(info_x, info_y, name_w, LINE_H),
            status: (info_x, info_y + LINE_H + LINE_SPACING),
        }
    }

    /// The widget's width with a status `status_w` wide.
    #[must_use]
    pub(crate) fn width(name_w: f32, status_w: f32) -> f32 {
        FACE_BOX + NAME_LEFT + name_w.max(status_w)
    }
}

/// `PlayerProfileWidget`: face, name (underlined while hovered, a
/// `PlainTextButton`) and status.
pub(crate) fn draw_profile(
    ui: &mut Ui,
    rects: &ProfileRects,
    (id, name): (Uuid, &str),
    status: PlayerStatus,
    name_hovered: bool,
) {
    draw_face_box(ui, id, rects.face.x, rects.face.y, [1.0; 4]);
    let mut style = TextStyle::default();
    style.formats.set(Format::Underlined, name_hovered);
    let mut text = StyledText::default();
    text.push(name, &style);
    ui.styled(&text, rects.name.x, rects.name.y, [1.0; 3]);
    let (status, color) = status.text(ui.lang);
    ui.text(&status, rects.status.0, rects.status.1, color);
}

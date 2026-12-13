//! `RealmsMainScreen`'s rows drawn (`Entry.extractContent` and its helpers).

use melon_protocol::component::Component;
use melon_services::realms::dto::{RealmsServer, RealmsServerPlayerLists, State};
use miraculix::cast::Cast;
use uuid::Uuid;

use super::super::common::list::content;
use super::super::common::screen::{
    COLOR_GRAY, COLOR_GREEN, COLOR_SOFT_RED, COLOR_WHITE, HARDCORE_HEART_SIZE, SKIN_FACE_SIZE, rgb,
    rgb3,
};
use super::super::common::text::{colored, key_component, key_with};
use super::super::common::util::draw_player_face;
use super::model::{Entry, NotificationLayout, StatusLight, game_mode_component, status_light};
use crate::text::StyledText;
use crate::widgets::{Rect, Ui};

/// `Entry.STATUS_LIGHT_WIDTH`, `STATUS_LIGHT_HEIGHT`, `PADDING_X`, `PADDING_Y`.
const STATUS_LIGHT_WIDTH: f32 = 10.0;
const STATUS_LIGHT_HEIGHT: f32 = 28.0;
const PADDING_X: f32 = 7.0;
const PADDING_Y: f32 = 2.0;
/// `RealmsMainScreen.NEW_REALM_SPRITE_WIDTH`, `NEW_REALM_SPRITE_HEIGHT`.
const NEW_REALM_SPRITE_WIDTH: f32 = 40.0;
const NEW_REALM_SPRITE_HEIGHT: f32 = 20.0;
/// `ServerEntry.PLAYERS_ONLINE_SPRITE_SIZE`, `PLAYERS_ONLINE_SPRITE_SEPARATION`,
/// `SKIN_HEAD_LARGE_WIDTH`.
const PLAYERS_ONLINE_SPRITE_SIZE: f32 = 9.0;
const PLAYERS_ONLINE_SPRITE_SEPARATION: f32 = 3.0;
const SKIN_HEAD_LARGE_WIDTH: f32 = 36.0;
/// `ChatFormatting.GRAY`.
const FORMAT_GRAY: u32 = 0xAA_AAAA;
/// `-171`: `ChatFormatting.YELLOW`'s `withColor`.
const MINIGAME_YELLOW: u32 = 0xFF_FF55;
/// `Font.lineHeight`.
const LINE_HEIGHT: f32 = 9.0;

/// A tooltip a row asks for, drawn after the list (outside its clip).
pub enum RowTooltip {
    /// `setTooltipForNextFrame`: beside the mouse.
    Mouse(Vec<StyledText>),
    /// A `WidgetTooltipHolder`: by the row's content.
    Widget(StyledText, Rect),
}

/// What the rows need besides themselves.
pub struct RowContext<'a> {
    pub local_player: Uuid,
    pub snapshot: bool,
    pub online: &'a RealmsServerPlayerLists,
    pub mouse: (f32, f32),
    /// Whether the mouse is over the list (`realmSelectionList.isMouseOver`).
    pub over_list: bool,
    /// The notification row's wrapped text.
    pub notification_lines: &'a [StyledText],
    pub row_width: f32,
}

/// `entry.extractContent(graphics, hovered)`: the row, and the tooltip it wants.
pub fn draw_entry(
    ui: &mut Ui,
    entry: &Entry,
    rect: Rect,
    hovered: bool,
    row: &RowContext<'_>,
) -> Option<RowTooltip> {
    let content = content(rect);
    match entry {
        Entry::Notification { dismissable, .. } => {
            draw_notification(ui, content, *dismissable, row)
        }
        Entry::AvailableSnapshot(parent) => {
            draw_snapshot_offer(ui, content, parent);
            hovered.then(|| {
                RowTooltip::Widget(
                    StyledText::from_component(&key_component("mco.snapshot.tooltip"), ui.lang),
                    content,
                )
            })
        }
        Entry::Parent(server) => {
            let mut tooltip = draw_status_light(ui, server, content, row);
            draw_player_face(ui, content.x, content.y, SKIN_FACE_SIZE, server.owner_uuid);
            draw_lines(ui, server, content, COLOR_GRAY, row);
            if tooltip.is_none() && hovered && !server.expired {
                tooltip = Some(RowTooltip::Widget(
                    StyledText::from_component(
                        &key_component("mco.snapshot.parent.tooltip"),
                        ui.lang,
                    ),
                    content,
                ));
            }
            tooltip
        }
        Entry::Server(server) if server.state == State::Uninitialized => {
            draw_new_realm_sprite(ui, content);
            let text_y = middle(content) - (LINE_HEIGHT / 2.0).floor();
            ui.text(
                ui.tr("mco.selectServer.uninitialized"),
                content.x + NEW_REALM_SPRITE_WIDTH - 2.0,
                text_y,
                rgb(COLOR_GREEN),
            );
            None
        }
        Entry::Server(server) => {
            draw_player_face(ui, content.x, content.y, SKIN_FACE_SIZE, server.owner_uuid);
            draw_lines(ui, server, content, COLOR_WHITE, row);
            let light = draw_status_light(ui, server, content, row);
            let players = draw_online_players(ui, server, content, row);
            light.or(players).or_else(|| {
                hovered
                    .then(|| server_tooltip(server, row))
                    .flatten()
                    .map(|tooltip| {
                        RowTooltip::Widget(StyledText::from_component(&tooltip, ui.lang), content)
                    })
            })
        }
    }
}

/// `getContentYMiddle()`.
fn middle(content: Rect) -> f32 {
    content.y + (content.h / 2.0).floor()
}

/// `NEW_REALM_SPRITE` left of the text, centred on the row.
fn draw_new_realm_sprite(ui: &mut Ui, content: Rect) {
    ui.sprite(
        ui.assets.realms.new_realm,
        Rect::new(
            content.x - 5.0,
            middle(content) - 10.0,
            NEW_REALM_SPRITE_WIDTH,
            NEW_REALM_SPRITE_HEIGHT,
        ),
    );
}

/// `AvailableSnapshotEntry.extractContent`.
fn draw_snapshot_offer(ui: &mut Ui, content: Rect, parent: &RealmsServer) {
    draw_new_realm_sprite(ui, content);
    let text_y = middle(content) - (LINE_HEIGHT / 2.0).floor();
    let x = content.x + NEW_REALM_SPRITE_WIDTH - 2.0;
    ui.text(
        ui.tr("mco.snapshot.start"),
        x,
        text_y - 5.0,
        rgb(COLOR_GREEN),
    );
    let description = StyledText::from_component(
        &key_with(
            "mco.snapshot.description",
            vec![Component::text(parent_name(parent))],
        ),
        ui.lang,
    );
    ui.styled(&description, x, text_y + 5.0, rgb3(COLOR_GRAY));
}

/// `Objects.requireNonNullElse(server.name, "unknown server")`.
fn parent_name(server: &RealmsServer) -> String {
    server
        .name
        .clone()
        .unwrap_or_else(|| "unknown server".to_owned())
}

/// `ServerEntry`'s tooltip: a snapshot realm's pairing, or a friend's realm to downgrade.
fn server_tooltip(server: &RealmsServer, row: &RowContext<'_>) -> Option<Component> {
    let owned = server.owner_uuid == row.local_player;
    if row.snapshot && owned && server.is_snapshot_realm() {
        Some(key_with(
            "mco.snapshot.paired",
            vec![Component::text(
                server.parent_world_name.clone().unwrap_or_default(),
            )],
        ))
    } else if !owned && server.needs_downgrade() {
        Some(key_with(
            "mco.snapshot.friendsRealm.downgrade",
            vec![Component::text(server.active_version.clone())],
        ))
    } else {
        None
    }
}

/// `extractStatusLights`: the light at the row's right, its tooltip when hovered.
fn draw_status_light(
    ui: &mut Ui,
    server: &RealmsServer,
    content: Rect,
    row: &RowContext<'_>,
) -> Option<RowTooltip> {
    let light = status_light(server, row.local_player)?;
    let x = content.right() - STATUS_LIGHT_WIDTH - PADDING_X;
    let y = content.y + PADDING_Y;
    let sprites = &ui.assets.realms;
    let sprite = match light {
        StatusLight::Expired => sprites.status_expired,
        StatusLight::Closed => sprites.status_closed,
        StatusLight::ExpiresSoon { .. } => sprites.status_expires_soon,
        StatusLight::Open => sprites.status_open,
    };
    ui.sprite(
        sprite,
        Rect::new(x, y, STATUS_LIGHT_WIDTH, STATUS_LIGHT_HEIGHT),
    );
    let (mx, my) = row.mouse;
    let over = row.over_list
        && mx >= x
        && mx <= x + STATUS_LIGHT_WIDTH
        && my >= y
        && my <= y + STATUS_LIGHT_HEIGHT;
    over.then(|| RowTooltip::Mouse(vec![StyledText::from_component(&light.tooltip(), ui.lang)]))
}

/// `extractFirstLine`, `extractSecondLine`, `extractThirdLine`.
fn draw_lines(
    ui: &mut Ui,
    server: &RealmsServer,
    content: Rect,
    name_color: u32,
    row: &RowContext<'_>,
) {
    let text_x = content.x + SKIN_HEAD_LARGE_WIDTH + 2.0;
    let first_y = content.y + 1.0;
    let line = LINE_HEIGHT + 2.0;
    let (second_y, third_y) = (first_y + line, first_y + 2.0 * line);
    let right = content.x + content.w;

    // `getVersionComponent`: nothing for a blank version.
    let version = (!server.active_version.trim().is_empty()).then(|| {
        let color = if server.is_compatible() {
            COLOR_GRAY
        } else {
            COLOR_SOFT_RED
        };
        StyledText::from_component(
            &colored(Component::text(server.active_version.clone()), color),
            ui.lang,
        )
    });
    let version_w = version
        .as_ref()
        .map_or(0.0, |version| ui.styled_width(version));
    let version_x = right - version_w - 20.0;
    if let Some(name) = &server.name {
        draw_clamped(ui, name, text_x, first_y, version_x, name_color);
    }
    if let Some(version) = version.filter(|_| !server.is_minigame_active()) {
        ui.styled(&version, version_x, first_y, rgb3(COLOR_GRAY));
    }

    let minigame = server
        .minigame_name
        .as_ref()
        .filter(|_| server.is_minigame_active());
    if let Some(minigame) = minigame {
        {
            let name = colored(Component::text(minigame.clone()), FORMAT_GRAY);
            let text = colored(
                key_with("mco.selectServer.minigameName", vec![name]),
                MINIGAME_YELLOW,
            );
            ui.styled(
                &StyledText::from_component(&text, ui.lang),
                text_x,
                second_y,
                [1.0; 3],
            );
        }
    } else {
        {
            // `extractGameMode`.
            let mut max_x = content.x;
            if let Some(mode) = game_mode_component(server.game_mode, server.is_hardcore) {
                let mode = StyledText::from_component(&mode, ui.lang);
                max_x = right - ui.styled_width(&mode) - 20.0;
                ui.styled(&mode, max_x, second_y, rgb3(COLOR_GRAY));
            }
            if server.is_hardcore {
                max_x -= 10.0;
                ui.sprite(
                    ui.assets.realms.hardcore,
                    Rect::new(max_x, second_y, HARDCORE_HEART_SIZE, HARDCORE_HEART_SIZE),
                );
            }
            draw_clamped(ui, &server.motd, text_x, second_y, max_x, COLOR_GRAY);
        }
    }

    if server.owner_uuid != row.local_player {
        if let Some(owner) = &server.owner {
            ui.text(owner, text_x, third_y, rgb(COLOR_GRAY));
        }
    } else if server.expired {
        let key = if server.expired_trial {
            "mco.selectServer.expiredTrial"
        } else {
            "mco.selectServer.expiredList"
        };
        ui.text(ui.tr(key), text_x, third_y, rgb(COLOR_SOFT_RED));
    }
}

/// `extractClampedString`: cut to `max_x` with `...`, room kept for `"... "`.
fn draw_clamped(ui: &mut Ui, text: &str, x: f32, y: f32, max_x: f32, color: u32) {
    let available = max_x - x;
    if ui.text_width(text) > available {
        let room = available - ui.text_width("... ");
        let mut cut = String::new();
        for c in text.chars() {
            cut.push(c);
            if ui.text_width(&cut) > room {
                cut.pop();
                break;
            }
        }
        cut.push_str("...");
        ui.text(&cut, x, y, rgb(color));
    } else {
        ui.text(text, x, y, rgb(color));
    }
}

/// `extractOnlinePlayers`: the faces of who is on, right-aligned at the bottom; over them the
/// `mco.onlinePlayers` tooltip (vanilla lists the faces in it too).
fn draw_online_players(
    ui: &mut Ui,
    server: &RealmsServer,
    content: Rect,
    row: &RowContext<'_>,
) -> Option<RowTooltip> {
    let players = row.online.servers.get(&server.id)?;
    if players.is_empty() {
        return None;
    }
    let count = players.len().nearest_as::<f32>();
    let end = content.x + content.w - 21.0;
    let y = content.y + content.h - PLAYERS_ONLINE_SPRITE_SIZE - 2.0;
    let width =
        PLAYERS_ONLINE_SPRITE_SIZE * count + PLAYERS_ONLINE_SPRITE_SEPARATION * (count - 1.0);
    let start = end - width;
    let mut x = start;
    for player in players {
        draw_player_face(ui, x, y, PLAYERS_ONLINE_SPRITE_SIZE, *player);
        x += PLAYERS_ONLINE_SPRITE_SIZE + PLAYERS_ONLINE_SPRITE_SEPARATION;
    }
    let (mx, my) = row.mouse;
    let over = mx >= start && mx <= end && my >= y && my <= y + PLAYERS_ONLINE_SPRITE_SIZE;
    over.then(|| {
        RowTooltip::Mouse(vec![StyledText::from_component(
            &key_component("mco.onlinePlayers"),
            ui.lang,
        )])
    })
}

/// `NotificationMessageEntry`'s icon, centred text and cross (the link button is the
/// screen's, placed by [`NotificationLayout`]).
fn draw_notification(
    ui: &mut Ui,
    content: Rect,
    dismissable: bool,
    row: &RowContext<'_>,
) -> Option<RowTooltip> {
    let message_h = row.notification_lines.len().nearest_as::<f32>() * LINE_HEIGHT;
    let layout = NotificationLayout::new(content, row.row_width, message_h);
    ui.sprite(ui.assets.realms.info, layout.info);
    let mut y = layout.text.y;
    for line in row.notification_lines {
        let width = ui.styled_width(line);
        let x = layout.text.x + ((layout.text.w - width) / 2.0).floor();
        ui.styled(line, x, y, [1.0; 3]);
        y += LINE_HEIGHT;
    }
    if !dismissable {
        return None;
    }
    let hovered = row.over_list && layout.cross.contains(row.mouse.0, row.mouse.1);
    let sprite = ui.assets.realms.cross_button[usize::from(hovered)];
    ui.sprite(sprite, layout.cross);
    hovered.then(|| {
        RowTooltip::Widget(
            StyledText::plain(ui.tr("mco.notification.dismiss")),
            layout.cross,
        )
    })
}

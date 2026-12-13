//! `RealmsPlayersTab`: the invited players (`InvitedObjectSelectionList`, a header row then a
//! row per player with their face, name and the operator and remove buttons) over Invite Player
//! and Invite Codes.

use std::sync::Arc;

use melon_protocol::component::{Component, Style};
use melon_services::realms::RealmsClient;
use melon_services::realms::dto::{Ops, PlayerInfo, RealmsServer};
use uuid::Uuid;

use super::super::common::list::{RowClick, RowList, content};
use super::super::common::screen::{COLOR_LIGHT_GRAY, COLOR_WHITE, SKIN_FACE_SIZE, rgb};
use super::super::common::text::key_with;
use super::super::common::util::{Pending, draw_player_face, supply_async};
use super::screen::Id;
use crate::screen::{CursorKind, ScreenContext};
use crate::sprite::GuiSprite;
use crate::text::StyledText;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W};
use crate::widgets::set::WidgetSet;
use crate::widgets::{Rect, Ui};

/// `RealmsPlayersTab.PADDING`: the grid's spacing and the gap between the entry's buttons.
const PADDING: f32 = 8.0;
/// `InvitedObjectSelectionList.PLAYER_ENTRY_HEIGHT` and `getRowWidth()`.
const PLAYER_ENTRY_HEIGHT: f32 = 36.0;
const ROW_WIDTH: f32 = 300.0;
/// `FocusableTextWidget.DEFAULT_PADDING`: the header entry's text widget.
const TEXT_PADDING: f32 = 4.0;
/// `HeaderEntry.height(9)`.
const HEADER_ENTRY_HEIGHT: f32 = 9.0 + TEXT_PADDING * 2.0;
/// `PlayerEntry.ICON_WIDTH`, `ICON_HEIGHT`.
const ICON_W: f32 = 8.0;
const ICON_H: f32 = 7.0;
/// The online player's name colour (`-16711936`).
const COLOR_ONLINE: u32 = 0x00_FF00;
/// The tab's buttons, left to right.
pub const BUTTONS: [Id; 2] = [Id::Invite, Id::InviteCodes];

/// `PlayerEntry.NORMAL_USER_TEXT`, `OP_TEXT`, `REMOVE_TEXT`.
const NORMAL_USER_TEXT: &str = "mco.configure.world.invites.normal.tooltip";
const OP_TEXT: &str = "mco.configure.world.invites.ops.tooltip";
const REMOVE_TEXT: &str = "mco.configure.world.invites.remove.tooltip";

/// A player row's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerAction {
    /// `makeOpButton`: `op(index)`.
    Op(usize),
    /// `removeOpButton`: `deop(index)`.
    Deop(usize),
    /// `removeButton`: `uninvite(index)`.
    Remove(usize),
}

/// `PlayerEntry.updateOps`: each player is an operator if `ops` names them.
pub fn update_ops(players: &mut [PlayerInfo], ops: &Ops) {
    for player in players {
        player.operator = ops.ops.contains(&player.name);
    }
}

/// `serverData.players.remove(index)` after the uninvite confirm: the player at `index` if it
/// is still `player`, else wherever they are now. Whether one was removed.
pub fn remove_player(players: &mut Vec<PlayerInfo>, index: usize, player: Uuid) -> bool {
    let at = if players.get(index).is_some_and(|p| p.uuid == player) {
        Some(index)
    } else {
        players.iter().position(|p| p.uuid == player)
    };
    at.map(|at| players.remove(at)).is_some()
}

/// `PlayerEntry.extractContent`'s name colour: light gray until accepted, green online.
#[must_use]
pub fn name_color(player: &PlayerInfo) -> u32 {
    if !player.accepted {
        COLOR_LIGHT_GRAY
    } else if player.online {
        COLOR_ONLINE
    } else {
        COLOR_WHITE
    }
}

/// `HeaderEntry`'s text: `mco.configure.world.invited.number`, underlined.
fn invited_text(count: usize) -> Component {
    let style = Style {
        underlined: Some(true),
        ..Style::default()
    };
    key_with(
        "mco.configure.world.invited.number",
        vec![Component::text(count.to_string())],
    )
    .with_style(style)
}

/// `RealmsPlayersTab`.
pub struct PlayersTab {
    list: RowList,
    /// The calls `op` and `deop` made.
    ops: Vec<Pending<Ops>>,
    /// The make-op, remove-op and remove buttons' widths (`16 + font.width(text)`).
    button_w: [f32; 3],
    mouse: (f32, f32),
}

impl PlayersTab {
    /// `new RealmsPlayersTab(configurationScreen, minecraft, serverData)`.
    #[must_use]
    pub fn new(server: &RealmsServer) -> Self {
        let mut tab = Self {
            list: RowList::new(ROW_WIDTH, PLAYER_ENTRY_HEIGHT).bare(),
            ops: Vec::new(),
            button_w: [0.0; 3],
            mouse: (-1.0, -1.0),
        };
        tab.update_data(server);
        tab
    }

    /// `updateData`: `invitedList.updateList`, the header and a row per player.
    pub fn update_data(&mut self, server: &RealmsServer) {
        let mut heights = vec![HEADER_ENTRY_HEIGHT];
        heights.extend(std::iter::repeat_n(
            PLAYER_ENTRY_HEIGHT,
            server.players.len(),
        ));
        self.list.set_heights(heights);
    }

    /// `doLayout` in `area`, `content_h` being the screen's content height: the list as wide as
    /// the screen and `content_h - 20 - 16` high, the buttons 8 under it.
    pub(crate) fn layout(&mut self, ctx: &ScreenContext, area: Rect, widgets: &mut WidgetSet<Id>) {
        let font = &ctx.assets.font;
        self.button_w = [NORMAL_USER_TEXT, OP_TEXT, REMOVE_TEXT]
            .map(|key| 16.0 + font.text_width(ctx.lang.get(key)));
        let list_h = (area.h - 20.0 - 16.0).max(0.0);
        let grid_h = list_h + PADDING + BUTTON_H;
        let top = area.y + ((area.h - grid_h) / 6.0).trunc();
        self.list.set_bounds(top, top + list_h, area.w);
        let row_w = BUTTON_W * 2.0 + PADDING;
        let x = area.x + ((area.w - row_w) * 0.5).trunc();
        widgets.row(&BUTTONS, x, top + list_h + PADDING, PADDING);
    }

    /// The operator button and the remove button of player row `index`.
    fn buttons(&self, index: usize, operator: bool) -> (Rect, Rect) {
        let row = content(self.list.row_rect(index));
        let y = row.y + (row.h / 2.0).trunc() - 10.0;
        let remove_w = self.button_w[2];
        let remove = Rect::new(row.right() - remove_w, y, remove_w, BUTTON_H);
        let op_w = if operator {
            self.button_w[1]
        } else {
            self.button_w[0]
        };
        let op = Rect::new(remove.x - op_w - PADDING, y, op_w, BUTTON_H);
        (op, remove)
    }

    /// A click on the list: a row's button pressed.
    pub fn click(&mut self, x: f32, y: f32, server: &RealmsServer) -> Option<PlayerAction> {
        let RowClick::Row { index, .. } = self.list.on_click(x, y) else {
            return None;
        };
        let player = index.checked_sub(1)?;
        let info = server.players.get(player)?;
        let (op, remove) = self.buttons(index, info.operator);
        if remove.contains(x, y) {
            Some(PlayerAction::Remove(player))
        } else if op.contains(x, y) {
            Some(if info.operator {
                PlayerAction::Deop(player)
            } else {
                PlayerAction::Op(player)
            })
        } else {
            None
        }
    }

    /// `op(index)` / `deop(index)`: the call made off the GUI thread.
    pub fn set_operator(
        &mut self,
        client: &Arc<RealmsClient>,
        server: &RealmsServer,
        player: usize,
        operator: bool,
    ) {
        let Some(info) = server.players.get(player) else {
            return;
        };
        let (realm, profile) = (server.id, info.uuid);
        self.ops.push(if operator {
            supply_async(client, "Couldn't op the user", move |client| {
                client.op(realm, profile)
            })
        } else {
            supply_async(client, "Couldn't deop the user", move |client| {
                client.deop(realm, profile)
            })
        });
    }

    /// The `op`/`deop` answers: `updateOps`, `updateOpButtons`. Whether a row changed.
    pub fn poll(&mut self, server: &mut RealmsServer) -> bool {
        let mut changed = false;
        self.ops.retain_mut(|pending| match pending.poll() {
            None => true,
            Some(answer) => {
                if let Ok(ops) = answer {
                    update_ops(&mut server.players, &ops);
                    changed = true;
                }
                false
            }
        });
        changed
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.list.on_mouse_move(x, y);
    }

    pub fn on_mouse_up(&mut self) {
        self.list.on_mouse_up();
    }

    pub fn on_scroll(&mut self, delta: f32) {
        self.list.on_scroll(delta);
    }

    /// The pointer over a row's button or the scrollbar.
    #[must_use]
    pub fn cursor(&self, server: &RealmsServer) -> Option<CursorKind> {
        if let Some(cursor) = self.list.cursor() {
            return Some(cursor);
        }
        let index = self.list.hovered()?;
        let info = server.players.get(index.checked_sub(1)?)?;
        let (op, remove) = self.buttons(index, info.operator);
        (op.contains(self.mouse.0, self.mouse.1) || remove.contains(self.mouse.0, self.mouse.1))
            .then_some(CursorKind::Pointer)
    }

    /// The list: the header entry, then each `PlayerEntry`.
    pub fn draw(&self, ui: &mut Ui, server: &RealmsServer) {
        let labels = [NORMAL_USER_TEXT, OP_TEXT, REMOVE_TEXT].map(|key| ui.tr(key).to_owned());
        let assets = ui.assets;
        let sprites = [
            assets.realms.make_operator,
            assets.realms.remove_operator,
            assets.realms.remove_player,
        ];
        let mouse = self.mouse;
        let over_list = self.list.row_at(mouse.0, mouse.1).is_some();
        self.list.draw(
            ui,
            |_| false,
            |ui, index, rect, _hovered| {
                if index == 0 {
                    self.draw_header(ui, rect, server.players.len());
                    return;
                }
                let Some(player) = server.players.get(index - 1) else {
                    return;
                };
                let row = content(rect);
                let middle = row.y + (row.h / 2.0).trunc();
                draw_player_face(ui, row.x, middle - 16.0, SKIN_FACE_SIZE, player.uuid);
                ui.text(
                    &player.name,
                    row.x + PADDING + SKIN_FACE_SIZE,
                    middle - 4.0,
                    rgb(name_color(player)),
                );
                let (op, remove) = self.buttons(index, player.operator);
                let op_kind = usize::from(player.operator);
                for (rect, kind) in [(remove, 2), (op, op_kind)] {
                    draw_icon_button(
                        ui,
                        rect,
                        &labels[kind],
                        sprites[kind],
                        over_list && rect.contains(mouse.0, mouse.1),
                    );
                }
            },
        );
    }

    /// `HeaderEntry.extractContent`: the count centred in the row.
    fn draw_header(&self, ui: &mut Ui, rect: Rect, count: usize) {
        let header = StyledText::from_component(&invited_text(count), ui.lang);
        let text_w = ui.styled_width(&header);
        let widget_w = text_w + TEXT_PADDING * 2.0;
        let x =
            self.list.row_left() + (self.list.row_width() / 2.0).trunc() - (widget_w / 2.0).trunc();
        let y = rect.y + (rect.h / 2.0).trunc() - (HEADER_ENTRY_HEIGHT / 2.0).trunc();
        ui.styled(&header, x + TEXT_PADDING, y + TEXT_PADDING, [1.0; 3]);
    }
}

/// `SpriteIconButton` (`TEXT_AND_OFFSET_ICON`): the label centred, the icon at the right edge.
fn draw_icon_button(ui: &mut Ui, rect: Rect, label: &str, icon: GuiSprite, hovered: bool) {
    let mut button = Button::new(label.to_owned(), rect.x, rect.y, rect.w, rect.h);
    button.hovered = hovered;
    button.draw(ui);
    let x = rect.right() - ICON_W - 2.0;
    let y = rect.y + (rect.h / 2.0).trunc() - (ICON_H / 2.0).trunc();
    ui.sprite(icon, Rect::new(x, y, ICON_W, ICON_H));
}

/// The rows' count, for tests.
#[cfg(test)]
impl PlayersTab {
    fn rows(&self) -> usize {
        self.list.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn player(name: &str, id: u128) -> PlayerInfo {
        PlayerInfo {
            name: name.into(),
            uuid: Uuid::from_u128(id),
            operator: false,
            accepted: true,
            online: false,
        }
    }

    #[test]
    fn ops_follow_the_answer() {
        let mut players = vec![player("Alex", 1), player("Steve", 2)];
        players[1].operator = true;
        update_ops(
            &mut players,
            &Ops {
                ops: BTreeSet::from(["Alex".to_owned()]),
            },
        );
        assert!(players[0].operator);
        assert!(!players[1].operator);
    }

    #[test]
    fn uninvites_remove_the_right_player() {
        let mut players = vec![player("Alex", 1), player("Steve", 2), player("Kai", 3)];
        assert!(remove_player(&mut players, 1, Uuid::from_u128(2)));
        assert_eq!(players.len(), 2);
        // The list moved under the confirm: found by id.
        assert!(remove_player(&mut players, 0, Uuid::from_u128(3)));
        assert_eq!(players[0].name, "Alex");
        assert!(!remove_player(&mut players, 5, Uuid::from_u128(9)));
    }

    #[test]
    fn names_are_coloured_by_state() {
        let mut info = player("Alex", 1);
        assert_eq!(name_color(&info), COLOR_WHITE);
        info.online = true;
        assert_eq!(name_color(&info), COLOR_ONLINE);
        info.accepted = false;
        assert_eq!(name_color(&info), COLOR_LIGHT_GRAY);
    }

    #[test]
    fn the_list_has_a_header_row() {
        let mut server = RealmsServer::parse("{}");
        server.players = vec![player("Alex", 1), player("Steve", 2)];
        let mut tab = PlayersTab::new(&server);
        assert_eq!(tab.rows(), 3);
        server.players.pop();
        tab.update_data(&server);
        assert_eq!(tab.rows(), 2);
        assert_eq!(
            invited_text(2),
            key_with(
                "mco.configure.world.invited.number",
                vec![Component::text("2")]
            )
            .with_style(Style {
                underlined: Some(true),
                ..Style::default()
            })
        );
    }
}

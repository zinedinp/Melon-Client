//! `RealmsPendingInvitesScreen`: the invitations to other players' realms, each accepted or
//! rejected.

use std::sync::Arc;

use melon_services::realms::dto::PendingInvite;

use super::common::list::{RowClick, RowList, content};
use super::common::screen::{COLOR_LIGHT_GRAY, SKIN_FACE_SIZE, rgb3};
use super::common::session::Realms;
use super::common::text::message_component;
use super::common::util::{Pending, age_presentation_since, draw_player_face, spawn_named};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::StyledText;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, HeaderFooter, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

/// `PendingInvitationSelectionList.ITEM_HEIGHT` and `getRowWidth()`.
const ITEM_HEIGHT: f32 = 36.0;
const ROW_WIDTH: f32 = 280.0;
/// `Entry.SPRITE_TEXTURE_SIZE`, `SPRITE_SIZE`, `TEXT_LEFT`.
const SPRITE_TEXTURE_SIZE: f32 = 18.0;
const SPRITE_SIZE: f32 = 21.0;
const TEXT_LEFT: f32 = 38.0;

/// An invite's two buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteButton {
    Accept,
    Reject,
}

/// `Entry`'s accept and reject buttons for a row's content: `acceptButton` at
/// `contentRight - 16 - 42`, `rejectButton` at `contentRight - 8 - 21`, both centred.
#[must_use]
pub fn invite_buttons(content: Rect) -> [(InviteButton, Rect); 2] {
    let y = content.y + (content.h / 2.0).floor() - 10.0;
    [
        (
            InviteButton::Accept,
            Rect::new(
                content.x + content.w - 16.0 - 42.0,
                y,
                SPRITE_SIZE,
                SPRITE_SIZE,
            ),
        ),
        (
            InviteButton::Reject,
            Rect::new(
                content.x + content.w - 8.0 - 21.0,
                y,
                SPRITE_SIZE,
                SPRITE_SIZE,
            ),
        ),
    ]
}

/// `RealmsPendingInvitesScreen`.
pub struct RealmsPendingInvitesScreen {
    session: Arc<Realms>,
    /// `pendingInvites`: the list, fetched when the screen opens.
    fetching: Option<Pending<Vec<PendingInvite>>>,
    invites: Vec<PendingInvite>,
    /// `handleInvitation`s in flight: the invitation, accepted or not, the call.
    handling: Vec<(String, bool, Pending<()>)>,
    list: RowList,
    done: WidgetSet<()>,
    width: f32,
    height: f32,
    started: bool,
}

impl RealmsPendingInvitesScreen {
    /// `new RealmsPendingInvitesScreen(lastScreen, mco.invites.title)`.
    #[must_use]
    pub fn new(session: Arc<Realms>) -> Self {
        Self {
            session,
            fetching: None,
            invites: Vec::new(),
            handling: Vec::new(),
            list: RowList::new(ROW_WIDTH, ITEM_HEIGHT),
            done: WidgetSet::new()
                .with_button((), Button::sized("gui.done", WIDE_BUTTON_W, BUTTON_H)),
            width: 0.0,
            height: 0.0,
            started: false,
        }
    }

    /// `handleInvitation(accept)`, off the GUI thread.
    fn handle(&mut self, index: usize, accept: bool) {
        let Some(invite) = self.invites.get(index) else {
            return;
        };
        let id = invite.invitation_id.clone();
        if self.handling.iter().any(|(handled, ..)| *handled == id) {
            return;
        }
        let client = self.session.client();
        let call_id = id.clone();
        let call = spawn_named("Realms invite", move || {
            let result = if accept {
                client.accept_invitation(&call_id)
            } else {
                client.reject_invitation(&call_id)
            };
            if let Err(error) = &result {
                melon_base::warn!("Couldn't handle invite: {error}");
            }
            result
        });
        self.handling.push((id, accept, call));
    }

    /// An answer in: the invite leaves the list, the lists are fetched again.
    fn handled(&mut self, id: &str, accept: bool) {
        self.invites.retain(|invite| invite.invitation_id != id);
        self.list.set_heights(vec![ITEM_HEIGHT; self.invites.len()]);
        if accept {
            self.session.refresh_server_list();
        }
        self.session.refresh_pending_invites();
    }

    /// The realm's name, its owner's, and how long ago the invite came.
    fn row_text(invite: &PendingInvite, ctx: &ScreenContext) -> [StyledText; 3] {
        let age = message_component(&age_presentation_since(invite.date), ctx.lang);
        [
            StyledText::plain(&invite.realm_name),
            StyledText::plain(&invite.realm_owner_name),
            StyledText::from_component(&age, ctx.lang),
        ]
    }
}

impl Screen for RealmsPendingInvitesScreen {
    /// `init`: `refreshPendingInvites`, the title header, the list, Done 200 wide.
    fn resize(&mut self, ctx: &ScreenContext) {
        (self.width, self.height) = ctx.size();
        if !self.started {
            self.started = true;
            self.session.refresh_pending_invites();
            let client = self.session.client();
            // Vanilla shows an empty list when the call fails.
            self.fetching = Some(spawn_named("Realms invites", move || {
                Ok(client.pending_invites().map_or_else(
                    |error| {
                        melon_base::warn!("Couldn't list invites: {error}");
                        Vec::new()
                    },
                    |list| list.pending_invites,
                ))
            }));
        }
        let layout = HeaderFooter::DEFAULT;
        self.list
            .set_bounds(layout.top(), layout.bottom(self.height), self.width);
        self.list.set_heights(vec![ITEM_HEIGHT; self.invites.len()]);
        self.done.set_position(
            (),
            (self.width / 2.0).floor() - WIDE_BUTTON_W / 2.0,
            layout.footer_button_y(self.height),
        );
    }

    fn poll(&mut self) -> ScreenAction {
        if let Some(Ok(invites)) = self.fetching.as_mut().and_then(Pending::poll) {
            self.invites = invites;
            self.list.set_heights(vec![ITEM_HEIGHT; self.invites.len()]);
        }
        let mut answered = Vec::new();
        self.handling
            .retain_mut(|(id, accept, call)| match call.poll() {
                None => true,
                Some(Ok(())) => {
                    answered.push((id.clone(), *accept));
                    false
                }
                Some(Err(_)) => false,
            });
        for (id, accept) in answered {
            self.handled(&id, accept);
        }
        ScreenAction::None
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.list.on_mouse_move(x, y);
        self.done.hover(x, y);
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.list.on_scroll(delta);
    }

    fn cursor(&self) -> CursorKind {
        self.done
            .cursor()
            .or_else(|| self.list.cursor())
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.done.click(x, y).is_some() {
            ctx.click();
            return ScreenAction::Back;
        }
        if let RowClick::Row { index, .. } = self.list.on_click(x, y) {
            let row = content(self.list.row_rect(index));
            if let Some((button, _)) = invite_buttons(row)
                .into_iter()
                .find(|(_, rect)| rect.contains(x, y))
            {
                ctx.click();
                self.handle(index, button == InviteButton::Accept);
            }
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.done.key(&event) {
            KeyResult::Pressed(()) => {
                ctx.click();
                ScreenAction::Back
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let layout = HeaderFooter::DEFAULT;
        let title = ui.tr("mco.invites.title");
        ui.title(title, layout.title_y());
        let mouse = self.list.mouse();
        let mut tooltip = None;
        self.list.draw(
            ui,
            |_| false,
            |ui, index, rect, _| {
                let Some(invite) = self.invites.get(index) else {
                    return;
                };
                let row = content(rect);
                draw_player_face(ui, row.x, row.y, SKIN_FACE_SIZE, invite.realm_owner_uuid);
                let [name, owner, date] = Self::row_text(invite, ctx);
                // `maxTextWidth`: the row less the face, the buttons and their gaps.
                let max_w = ROW_WIDTH - 32.0 - 32.0 - 42.0;
                let text_x = row.x + TEXT_LEFT;
                let gray = rgb3(COLOR_LIGHT_GRAY);
                for (line, dy, color) in [
                    (name, 1.0, [1.0; 3]),
                    (owner, 12.0, gray),
                    (date, 24.0, gray),
                ] {
                    // `StringWidget.setMaxWidth`: cut to fit.
                    let plain = line.to_plain();
                    if ui.text_width(&plain) <= max_w {
                        ui.styled(&line, text_x, row.y + dy, color);
                    } else {
                        let cut = ui.ellipsize(&plain, max_w);
                        ui.text(
                            &cut,
                            text_x,
                            row.y + dy,
                            [color[0], color[1], color[2], 1.0],
                        );
                    }
                }
                for (button, area) in invite_buttons(row) {
                    let hovered = area.contains(mouse.0, mouse.1);
                    let sprites = match button {
                        InviteButton::Accept => ui.assets.realms.accept,
                        InviteButton::Reject => ui.assets.realms.reject,
                    };
                    // `SpriteIconButton`: the button frame, the 18x18 sprite centred on it.
                    let mut frame = Button::new("", area.x, area.y, area.w, area.h);
                    frame.hovered = hovered;
                    frame.draw(ui);
                    let offset = ((SPRITE_SIZE - SPRITE_TEXTURE_SIZE) / 2.0).floor();
                    ui.sprite(
                        sprites[usize::from(hovered)],
                        Rect::new(
                            area.x + offset,
                            area.y + offset,
                            SPRITE_TEXTURE_SIZE,
                            SPRITE_TEXTURE_SIZE,
                        ),
                    );
                    if hovered {
                        tooltip = Some((button, area));
                    }
                }
            },
        );
        if let Some((button, area)) = tooltip {
            let key = match button {
                InviteButton::Accept => "mco.invites.button.accept",
                InviteButton::Reject => "mco.invites.button.reject",
            };
            let text = ui.tr(key).to_owned();
            ui.widget_tooltip(&text, mouse, area);
        }
        // `extractRenderState`: `mco.invites.nopending` once the list came back empty.
        let fetched = self
            .fetching
            .as_ref()
            .is_none_or(|pending| !pending.is_running());
        if fetched && self.invites.is_empty() {
            let text = ui.tr("mco.invites.nopending");
            ui.centered(
                text,
                (self.width / 2.0).floor(),
                (self.height / 2.0).floor() - 20.0,
                [1.0; 4],
            );
        }
        self.done.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buttons_sit_at_the_right_of_the_row() {
        let [(accept, a), (reject, r)] = invite_buttons(Rect::new(10.0, 20.0, 276.0, 32.0));
        assert_eq!(accept, InviteButton::Accept);
        assert_eq!(a, Rect::new(10.0 + 276.0 - 58.0, 26.0, 21.0, 21.0));
        assert_eq!(reject, InviteButton::Reject);
        assert_eq!(r, Rect::new(10.0 + 276.0 - 29.0, 26.0, 21.0, 21.0));
    }
}

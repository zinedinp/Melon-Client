//! `RealmsInviteCodesScreen`: the realm's invite codes (up to five) to copy, edit or delete,
//! and Create Invite Code.

use std::sync::Arc;

use melon_protocol::component::Component;
use melon_services::realms::dto::{InviteCode, InviteCodeList};
use melon_services::realms::{RealmsClient, RealmsServiceError};
use miraculix::cast::Cast;

use super::super::common::FlowDone;
use super::super::common::error::RealmsGenericErrorScreen;
use super::super::common::list::{RowClick, RowList, content};
use super::super::common::screen::{COLOR_LIGHT_GRAY, draw_loading_dots};
use super::super::common::text::{colored, key_component, key_with};
use super::super::common::util::{Pending, supply_async};
use super::super::join_code::draw_code_background;
use super::edit_invite_code::RealmsEditInviteCodeScreen;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::{self, StyledText};
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, HeaderFooter};
use crate::widgets::set::{KeyResult, WidgetSet};

/// `RealmsInviteCodesScreen.MAX_INVITE_CODES`, `SPACING`, `CONTENT_WIDTH`,
/// `BOTTOM_BUTTON_WIDTH`, `TOP_BUTTON_WIDTH`, `FOOTER_HEIGHT`, `ENTRY_HEIGHT`.
pub const MAX_INVITE_CODES: usize = 5;
const SPACING: f32 = 8.0;
const CONTENT_WIDTH: f32 = 308.0;
const BOTTOM_BUTTON_WIDTH: f32 = 150.0;
const TOP_BUTTON_WIDTH: f32 = 97.0;
const FOOTER_HEIGHT: f32 = 64.0;
const ENTRY_HEIGHT: f32 = 28.0;
/// `init`'s header height without the subtitle.
const HEADER_HEIGHT: f32 = 33.0;
/// `HeaderAndFooterLayout.CONTENT_MARGIN_TOP`.
const CONTENT_MARGIN_TOP: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Copy,
    Delete,
    Edit,
    Create,
    Back,
}

/// `init`'s header: `mco.configure.world.invite_codes.title` with the count once fetched.
#[must_use]
pub fn title(fetched: bool, count: usize) -> Component {
    if fetched {
        key_with(
            "mco.configure.world.invite_codes.title",
            vec![
                Component::text(count.to_string()),
                Component::text(MAX_INVITE_CODES.to_string()),
            ],
        )
    } else {
        key_component("mco.configure.world.buttons.invite_codes")
    }
}

/// `updateButtonStates` under `setControlsActive(active)`: Copy, Edit and Delete with a
/// selection; Create while fewer than five codes.
#[must_use]
pub fn button_states(active: bool, selected: bool, fetched: bool, count: usize) -> (bool, bool) {
    (
        active && selected,
        active && fetched && count < MAX_INVITE_CODES,
    )
}

/// What the screen waits on.
enum Call {
    /// `fetchInviteCodes`; errors go back to the configure screen until a first fetch worked.
    Fetch {
        pending: Pending<InviteCodeList>,
        to_configure: bool,
    },
    /// `onCreate`, `onDelete`.
    Change(Pending<()>),
}

/// `RealmsInviteCodesScreen`.
pub struct RealmsInviteCodesScreen {
    client: Arc<RealmsClient>,
    realm_id: i64,
    codes: Vec<InviteCode>,
    /// `fetchedInviteCodes`.
    fetched: bool,
    call: Option<Call>,
    /// `setControlsActive`, and the back button's own `active`.
    controls_active: bool,
    back_active: bool,
    /// The edit screen saved or deleted: `refreshInviteCodes` when back.
    refresh: FlowDone,
    list: RowList,
    widgets: WidgetSet<Id>,
    header_lines: Vec<StyledText>,
    layout: HeaderFooter,
    size: (f32, f32),
}

impl RealmsInviteCodesScreen {
    /// `new RealmsInviteCodesScreen(configureScreen, serverData)`: the codes fetched at once.
    #[must_use]
    pub fn new(client: Arc<RealmsClient>, realm_id: i64) -> Self {
        let button = |key: &'static str, w| Button::sized(key, w, BUTTON_H);
        let mut screen = Self {
            client,
            realm_id,
            codes: Vec::new(),
            fetched: false,
            call: None,
            controls_active: true,
            back_active: true,
            refresh: FlowDone::new(),
            list: RowList::new(CONTENT_WIDTH, ENTRY_HEIGHT),
            widgets: WidgetSet::new()
                .with_button(
                    Id::Copy,
                    button("mco.configure.world.invite_codes.copy", TOP_BUTTON_WIDTH),
                )
                .with_button(
                    Id::Delete,
                    button("mco.configure.world.invite_codes.delete", TOP_BUTTON_WIDTH),
                )
                .with_button(
                    Id::Edit,
                    button("mco.configure.world.invite_codes.edit", TOP_BUTTON_WIDTH),
                )
                .with_button(
                    Id::Create,
                    button(
                        "mco.configure.world.invite_codes.create",
                        BOTTOM_BUTTON_WIDTH,
                    ),
                )
                .with_button(Id::Back, button("gui.back", BOTTOM_BUTTON_WIDTH)),
            header_lines: Vec::new(),
            layout: HeaderFooter::new(HEADER_HEIGHT, FOOTER_HEIGHT),
            size: (0.0, 0.0),
        };
        screen.fetch();
        screen
    }

    /// `fetchInviteCodes`.
    fn fetch(&mut self) {
        self.set_controls_active(false);
        let realm_id = self.realm_id;
        self.call = Some(Call::Fetch {
            pending: supply_async(&self.client, "Couldn't get invite codes", move |client| {
                client.invite_codes(realm_id)
            }),
            to_configure: !self.fetched,
        });
    }

    /// `refreshInviteCodes`.
    fn refresh_codes(&mut self) {
        self.list.select(None);
        self.fetch();
    }

    /// `updateButtonStates`, under `setControlsActive`.
    fn update_buttons(&mut self) {
        let selected = self.list.selected().is_some();
        let (selection, create) = button_states(
            self.controls_active,
            selected,
            self.fetched,
            self.codes.len(),
        );
        for id in [Id::Copy, Id::Edit, Id::Delete] {
            self.widgets.set_enabled(id, selection);
        }
        self.widgets.set_enabled(Id::Create, create);
        self.widgets.set_enabled(Id::Back, self.back_active);
    }

    fn set_controls_active(&mut self, active: bool) {
        self.controls_active = active;
        self.update_buttons();
    }

    fn set_back_active(&mut self, active: bool) {
        self.back_active = active;
        self.update_buttons();
    }

    /// `handleFailure`: the controls back, the error over `errorReturnScreen`.
    fn failure(&mut self, error: &RealmsServiceError, to_configure: bool) -> ScreenAction {
        self.set_controls_active(true);
        self.set_back_active(true);
        let screen = Box::new(RealmsGenericErrorScreen::service(error));
        if to_configure {
            ScreenAction::Replace(screen)
        } else {
            ScreenAction::Open(screen)
        }
    }

    fn selected(&self) -> Option<&InviteCode> {
        self.list.selected().and_then(|index| self.codes.get(index))
    }

    /// `onCreate`, `onDelete`: the call, everything off meanwhile.
    fn change(
        &mut self,
        what: &'static str,
        call: impl FnOnce(&RealmsClient) -> Result<(), RealmsServiceError> + Send + 'static,
    ) {
        self.set_controls_active(false);
        self.set_back_active(false);
        self.call = Some(Call::Change(supply_async(&self.client, what, call)));
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            // `onCopy`.
            Id::Copy => match self.selected() {
                Some(code) => ScreenAction::Clipboard(code.code.clone()),
                None => ScreenAction::None,
            },
            Id::Delete => {
                if let Some(code) = self.selected().map(|code| code.code.clone()) {
                    self.change("Couldn't delete invite code", move |client| {
                        client.delete_invite_code(&code)
                    });
                }
                ScreenAction::None
            }
            // `onEdit`.
            Id::Edit => match self.selected() {
                Some(code) => ScreenAction::open(RealmsEditInviteCodeScreen::new(
                    Arc::clone(&self.client),
                    self.realm_id,
                    code.clone(),
                    self.refresh.clone(),
                )),
                None => ScreenAction::None,
            },
            Id::Create => {
                if self.fetched && self.codes.len() < MAX_INVITE_CODES {
                    let realm_id = self.realm_id;
                    self.change("Couldn't create invite code", move |client| {
                        client.create_invite_code(realm_id, true, None)
                    });
                }
                ScreenAction::None
            }
            Id::Back => self.close(),
        }
    }

    /// `onClose`: only while Back is active.
    fn close(&self) -> ScreenAction {
        if self.back_active {
            ScreenAction::Back
        } else {
            ScreenAction::None
        }
    }
}

impl Screen for RealmsInviteCodesScreen {
    /// `init`: the title (and the subtitle with no codes), the footer's two rows, the list.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.size = (width, height);
        let font = &ctx.assets.font;
        let mut lines = vec![StyledText::from_component(
            &title(self.fetched, self.codes.len()),
            ctx.lang,
        )];
        let mut header = HEADER_HEIGHT;
        if self.fetched && self.codes.is_empty() {
            let subtitle = colored(
                key_with(
                    "mco.configure.world.invite_codes.subtitle",
                    vec![Component::text(MAX_INVITE_CODES.to_string())],
                ),
                COLOR_LIGHT_GRAY,
            );
            let wrapped = text::wrap(
                font,
                &StyledText::from_component(&subtitle, ctx.lang),
                CONTENT_WIDTH,
            );
            header += wrapped.len().nearest_as::<f32>() * 9.0;
            lines.extend(wrapped);
        }
        self.header_lines = lines;
        self.layout = HeaderFooter::new(header, FOOTER_HEIGHT);
        let left = ((width - CONTENT_WIDTH) / 2.0).floor();
        let footer_top = self.layout.footer_y(height, BUTTON_H * 2.0 + SPACING);
        self.widgets
            .row(&[Id::Copy, Id::Delete, Id::Edit], left, footer_top, SPACING);
        self.widgets.row(
            &[Id::Create, Id::Back],
            left,
            footer_top + BUTTON_H + SPACING,
            SPACING,
        );
        self.list.set_heights(vec![ENTRY_HEIGHT; self.codes.len()]);
        self.list
            .set_bounds(self.layout.top(), self.layout.bottom(height), width);
        self.update_buttons();
    }

    /// The calls' answers.
    fn poll(&mut self) -> ScreenAction {
        if self.refresh.is_done() {
            self.refresh = FlowDone::new();
            self.refresh_codes();
        }
        let answer = match &mut self.call {
            Some(Call::Fetch {
                pending,
                to_configure,
            }) => pending
                .poll()
                .map(|answer| (answer.map(Some), *to_configure)),
            Some(Call::Change(pending)) => {
                pending.poll().map(|answer| (answer.map(|()| None), false))
            }
            None => None,
        };
        let Some((answer, to_configure)) = answer else {
            return ScreenAction::None;
        };
        self.call = None;
        match answer {
            Ok(Some(list)) => {
                self.codes = list.invite_codes;
                self.fetched = true;
                self.list.select(None);
                self.set_controls_active(true);
                ScreenAction::Rebuild
            }
            Ok(None) => {
                self.set_back_active(true);
                self.refresh_codes();
                ScreenAction::None
            }
            Err(error) => self.failure(&error, to_configure),
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
        self.list.on_mouse_move(x, y);
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.list.on_scroll(delta);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets
            .cursor()
            .or_else(|| self.list.cursor())
            .unwrap_or_default()
    }

    /// `Entry.mouseClicked`: selected while the list is active.
    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        if !self.fetched || !self.controls_active {
            return ScreenAction::None;
        }
        if let RowClick::Row { index, .. } = self.list.on_click(x, y) {
            self.list.select(Some(index));
            self.update_buttons();
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => return self.press(id, ctx),
            KeyResult::Taken | KeyResult::Edited(_) => return ScreenAction::None,
            KeyResult::Ignored => {}
        }
        if let TextEvent::Up | TextEvent::Down = event
            && self.fetched
            && self.controls_active
        {
            let delta = if matches!(event, TextEvent::Up) {
                -1
            } else {
                1
            };
            if self.list.move_selection(delta, |_| true) {
                self.update_buttons();
            }
        }
        ScreenAction::None
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(self.close())
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        let (width, _) = self.size;
        let center = (width / 2.0).floor();
        if self.fetched {
            ui.menu_background();
            self.list.draw(
                ui,
                |_| true,
                |ui, index, rect, _hovered| {
                    if let Some(code) = self.codes.get(index) {
                        let row = content(rect);
                        let y = row.y + (row.h / 2.0).trunc() - 4.0;
                        ui.text(&code.code, row.x + 8.0, y, [1.0; 4]);
                    }
                },
            );
        } else {
            draw_code_background(ui, self.layout);
            let loading = StyledText::from_component(
                &key_component("mco.configure.world.invite_codes.loading"),
                ui.lang,
            );
            let top = self.layout.top() + CONTENT_MARGIN_TOP;
            draw_loading_dots(ui, &loading, center, top);
        }
        // The header's lines, 8 between the title and the subtitle, centred in the header.
        let lines = &self.header_lines;
        let text_h =
            lines.len().nearest_as::<f32>() * 9.0 + if lines.len() > 1 { SPACING } else { 0.0 };
        let mut y = ((self.layout.top() - text_h) / 2.0).floor();
        for (i, line) in lines.iter().enumerate() {
            let w = ui.styled_width(line);
            ui.styled(line, center - (w / 2.0).floor(), y, [1.0; 3]);
            y += 9.0 + if i == 0 { SPACING } else { 0.0 };
        }
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_counts_the_codes_once_fetched() {
        assert_eq!(
            title(false, 0),
            key_component("mco.configure.world.buttons.invite_codes")
        );
        assert_eq!(
            title(true, 2),
            key_with(
                "mco.configure.world.invite_codes.title",
                vec![Component::text("2"), Component::text("5")]
            )
        );
    }

    #[test]
    fn buttons_need_a_selection_and_room_for_a_code() {
        assert_eq!(button_states(true, true, true, 2), (true, true));
        assert_eq!(button_states(true, false, true, 2), (false, true));
        assert_eq!(button_states(true, true, true, 5), (true, false));
        assert_eq!(button_states(true, false, false, 0), (false, false));
        assert_eq!(button_states(false, true, true, 0), (false, false));
    }
}

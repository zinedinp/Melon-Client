//! Vanilla `DeathScreen`.

use std::time::{Duration, Instant};

use crate::effects;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::reporting::draft::{
    draft_report_handled_if, draw_draft_icon, unreportable_later,
};
use crate::screens::social::feed::Feed;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, WIDE_BUTTON_W, quarter, wide_column_left};
use crate::widgets::set::{KeyResult, WidgetSet};
use melon_base::gfx::quad::Transform2D;
use melon_core::math::argb;

const BUTTON_DELAY: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    Respawn,
    TitleScreen,
}

pub struct DeathScreen {
    /// A hardcore death offers spectating instead of respawning.
    hardcore: bool,
    widgets: WidgetSet<Id>,
    opened: Instant,
    /// Respawn was clicked; vanilla greys the button out until the server answers.
    respawning: bool,
    /// The world's players, for a draft report on Title Screen.
    social: Option<Feed>,
    mouse: (f32, f32),
}

impl DeathScreen {
    #[must_use]
    pub fn new(hardcore: bool) -> Self {
        let respawn = if hardcore {
            "deathScreen.spectate"
        } else {
            "deathScreen.respawn"
        };
        let mut screen = Self {
            hardcore,
            widgets: WidgetSet::new()
                .with_button(Id::Respawn, Button::sized(respawn, WIDE_BUTTON_W, BUTTON_H))
                .with_button(
                    Id::TitleScreen,
                    Button::sized("deathScreen.titleScreen", WIDE_BUTTON_W, BUTTON_H),
                ),
            opened: Instant::now(),
            respawning: false,
            social: None,
            mouse: (0.0, 0.0),
        };
        screen.tick();
        screen
    }

    /// Title Screen asks about a draft report of `feed`'s world first.
    #[must_use]
    pub fn with_social(mut self, feed: Feed) -> Self {
        self.social = Some(feed);
        self
    }
}

impl DeathScreen {
    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Respawn => {
                self.respawning = true;
                self.tick();
                ScreenAction::Respawn
            }
            // `DraftIconButton`'s `draftReportHandled(..., isUnreportableLater)`.
            Id::TitleScreen => {
                let hardcore = self.hardcore;
                let exit = move |_: &ScreenContext| exit_to_title(hardcore);
                match &self.social {
                    Some(feed) => {
                        draft_report_handled_if(feed, true, ctx, unreportable_later, exit)
                    }
                    None => exit(ctx),
                }
            }
        }
    }
}

/// `handleExitToTitleScreen`: a hardcore death leaves at once, another asks first.
fn exit_to_title(hardcore: bool) -> ScreenAction {
    if hardcore {
        ScreenAction::LeaveWorld
    } else {
        ScreenAction::open(TitleConfirmScreen::new())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Confirm {
    TitleScreen,
    Respawn,
}

/// `ConfirmScreen`'s title, empty message and button row: 8 apart, the row 16 lower.
const CONFIRM_SPACING: f32 = 8.0;
const CONFIRM_ROW_PADDING: f32 = 16.0;
const CONFIRM_GAP: f32 = 4.0;

/// `DeathScreen.TitleConfirmScreen`: leave for the title screen or respawn after all,
/// over the death screen's red, its buttons off for `setDelay(20)`.
pub(crate) struct TitleConfirmScreen {
    widgets: WidgetSet<Confirm>,
    opened: Instant,
    /// Respawn was clicked: both buttons stay off until the server answers.
    respawning: bool,
    title_y: f32,
}

impl TitleConfirmScreen {
    fn new() -> Self {
        let mut screen = Self {
            widgets: WidgetSet::new()
                .with_button(
                    Confirm::TitleScreen,
                    Button::sized("deathScreen.titleScreen", BUTTON_W, BUTTON_H),
                )
                .with_button(
                    Confirm::Respawn,
                    Button::sized("deathScreen.respawn", BUTTON_W, BUTTON_H),
                ),
            opened: Instant::now(),
            respawning: false,
            title_y: 0.0,
        };
        screen.tick();
        screen
    }

    /// The delay is over (`delayTicker <= 0`).
    fn ready(&self) -> bool {
        self.opened.elapsed() >= BUTTON_DELAY
    }

    fn press(&mut self, id: Confirm, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Confirm::TitleScreen => ScreenAction::LeaveWorld,
            // `player.respawn()`; the screens close once the server revives us.
            Confirm::Respawn => {
                self.respawning = true;
                self.tick();
                ScreenAction::Respawn
            }
        }
    }
}

impl Screen for TitleConfirmScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        // The title, the empty message (no lines), then the row 16 further down.
        let total = LINE_HEIGHT + CONFIRM_SPACING * 2.0 + CONFIRM_ROW_PADDING + BUTTON_H;
        self.title_y = ((height - total) / 2.0).floor();
        let row_y = self.title_y + total - BUTTON_H;
        self.widgets.centered_row(
            &[Confirm::TitleScreen, Confirm::Respawn],
            width,
            row_y,
            CONFIRM_GAP,
        );
    }

    fn tick(&mut self) {
        let enabled = self.ready() && !self.respawning;
        self.widgets.set_enabled(Confirm::TitleScreen, enabled);
        self.widgets.set_enabled(Confirm::Respawn, enabled);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(id) => self.press(id, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    /// `hasPressedEscape`: after the delay, Escape goes back to the death screen.
    fn closes_on_escape(&self) -> bool {
        self.ready() && !self.respawning
    }

    fn blurs_background(&self) -> bool {
        false
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        let (width, height) = (ui.width, ui.height);
        effects::death_veil(ui.draw_list, ui.assets.white, (width, height));
        let title = ui.tr("deathScreen.quit.confirm");
        ui.title(title, self.title_y);
        self.widgets.draw(ui);
    }
}

impl Screen for DeathScreen {
    fn is_pause_screen(&self) -> bool {
        false
    }

    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let left = wide_column_left(width);
        let anchor = quarter(height);
        self.widgets
            .column(&[Id::Respawn, Id::TitleScreen], left, anchor + 72.0, 24.0);
    }

    fn tick(&mut self) {
        let ready = self.opened.elapsed() >= BUTTON_DELAY;
        self.widgets
            .set_enabled(Id::Respawn, ready && !self.respawning);
        self.widgets.set_enabled(Id::TitleScreen, ready);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(id) => self.press(id, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn closes_on_escape(&self) -> bool {
        false
    }

    /// `extractDeathBackground`: a red gradient over the sharp world.
    fn blurs_background(&self) -> bool {
        false
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        let (width, height) = (ui.width, ui.height);
        let assets = ui.assets;
        effects::death_veil(ui.draw_list, assets.white, (width, height));
        let middle = (width / 2.0).floor();

        let title = ui.tr(if self.hardcore {
            "deathScreen.title.hardcore"
        } else {
            "deathScreen.title"
        });
        let title_width = ui.text_width(title);
        let scale = Transform2D {
            translate: [0.0, 0.0],
            sin_cos: (0.0, 1.0),
            scale: 2.0,
        };
        assets.font.push_text_transformed(
            ui.draw_list,
            &assets.font_textures,
            title,
            &scale,
            [((middle / 2.0) - title_width / 2.0).floor(), 30.0],
            [1.0; 4],
        );

        let score_label = ui.tr("deathScreen.score.value");
        let (before, after) = score_label.split_once("%s").unwrap_or((score_label, ""));
        let score = "0";
        let total = ui.text_width(before) + ui.text_width(score) + ui.text_width(after);
        let mut x = (middle - total / 2.0).floor();
        x += ui.text(before, x, 100.0, [1.0; 4]);
        x += ui.text(score, x, 100.0, argb(0xFFFF_FF55));
        ui.text(after, x, 100.0, [1.0; 4]);

        self.widgets.draw(ui);
        draw_draft_icon(
            ui,
            self.widgets.button(Id::TitleScreen),
            self.mouse,
            "menu.disconnect.draft_report.tooltip",
            unreportable_later,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `handleExitToTitleScreen`: only a death outside hardcore asks first.
    #[test]
    fn only_a_hardcore_death_leaves_without_asking() {
        assert!(matches!(exit_to_title(true), ScreenAction::LeaveWorld));
        assert!(matches!(exit_to_title(false), ScreenAction::Open(_)));
    }

    /// `setDelay(20)`: the buttons and Escape wait a second.
    #[test]
    fn the_confirmation_waits_before_it_answers() {
        let screen = TitleConfirmScreen::new();
        assert!(!screen.closes_on_escape());
        assert!(!screen.widgets.button(Confirm::Respawn).enabled);
    }
}

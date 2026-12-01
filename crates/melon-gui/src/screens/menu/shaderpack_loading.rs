//! While a shader pack loads: the bar over the frame that stays (the
//! world stands frozen behind it), then the pack or what went wrong.

use std::sync::Arc;

use crate::screen::{Screen, ScreenAction, ScreenContext};
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, SPACING};
use crate::widgets::{Rect, Ui, progress_bar};
use melon_shaderpack::load::Progress;
use miraculix::cast::Cast;

const SHADE: [f32; 4] = [0.0, 0.0, 0.0, 0.5];
const ERROR: [f32; 4] = [1.0, 0.33, 0.33, 1.0];
const BAR_W: f32 = 240.0;

pub struct ShaderPackLoadingScreen {
    name: String,
    progress: Arc<Progress>,
    /// The error, once the load failed.
    error: Option<String>,
    /// Puts the whole error on the clipboard (only its first lines show).
    copy: Button,
    done: Button,
}

impl ShaderPackLoadingScreen {
    pub fn new(name: String, progress: Arc<Progress>) -> Self {
        Self {
            name,
            progress,
            error: None,
            copy: Button::sized("melon.copyError", BUTTON_W, BUTTON_H),
            done: Button::sized("gui.done", BUTTON_W, BUTTON_H),
        }
    }
}

impl Screen for ShaderPackLoadingScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.copy.x = ((width - BUTTON_W) / 2.0).floor();
        self.copy.y = (height / 2.0 + 40.0).floor();
        self.done.x = self.copy.x;
        self.done.y = self.copy.y + BUTTON_H + SPACING;
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.copy.update_hover(x, y);
        self.done.update_hover(x, y);
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        let Some(error) = &self.error else {
            return ScreenAction::None;
        };
        if self.copy.clicked(x, y) {
            ctx.click();
            self.copy.label = "melon.copied".into();
            return ScreenAction::Clipboard(error.clone());
        }
        if self.done.clicked(x, y) {
            ctx.click();
            return ScreenAction::Back;
        }
        ScreenAction::None
    }

    fn poll(&mut self) -> ScreenAction {
        match self.progress.outcome() {
            Some(Ok(())) => ScreenAction::Back,
            Some(Err(e)) if self.error.is_none() => {
                self.error = Some(e);
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    fn closes_on_escape(&self) -> bool {
        self.error.is_some()
    }

    fn is_pause_screen(&self) -> bool {
        false
    }

    fn blurs_background(&self) -> bool {
        false
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        ui.fill(Rect::new(0.0, 0.0, width, height), SHADE);
        let center = (width / 2.0).floor();
        let y = (height / 2.0 - 20.0).floor();
        let title = format!(
            "{}: {}",
            ctx.lang.get("melon.shaderPacks.loading"),
            self.name
        );
        ui.centered(&title, center, y - 14.0, [1.0; 4]);
        match &self.error {
            None => {
                let bar = Rect::new(center - BAR_W / 2.0, y, BAR_W, 10.0);
                progress_bar::draw(ui, bar, self.progress.fraction());
                ui.centered(
                    &self.progress.step(),
                    center,
                    y + 16.0,
                    [0.8, 0.8, 0.8, 1.0],
                );
            }
            Some(error) => {
                ui.centered(ctx.lang.get("melon.shaderPacks.failed"), center, y, ERROR);
                for (i, line) in error.lines().take(4).enumerate() {
                    let line = ui.ellipsize(line, width - 40.0);
                    ui.centered(
                        &line,
                        center,
                        y + 14.0 + i.nearest_as::<f32>() * 10.0,
                        [0.9, 0.9, 0.9, 1.0],
                    );
                }
                self.copy.draw(ui);
                self.done.draw(ui);
            }
        }
    }
}

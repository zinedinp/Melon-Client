//! Before the title screen when the launcher did not: the zip mods
//! extracted and built (`pumpkin_mod::prepare`), again only what changed,
//! with a bar per mod. What they bring is read anew when something changed.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use crate::screen::{Screen, ScreenAction, ScreenContext};
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, SPACING};
use crate::widgets::{Rect, Ui, progress_bar};
use miraculix::cast::Cast;

const ERROR: [f32; 4] = [1.0, 0.33, 0.33, 1.0];
const STEP: [f32; 4] = [0.8, 0.8, 0.8, 1.0];
const BAR_W: f32 = 240.0;

/// How far the preparing thread is.
#[derive(Default)]
struct Status {
    /// Mods begun, of `total`.
    begun: usize,
    total: usize,
    step: String,
    /// `Ok(true)` when something was extracted anew.
    outcome: Option<Result<bool, String>>,
}

/// Extracts and builds the switched-on mods of `game_dir`; `true` when a
/// mod was extracted anew, so its assets and data have to be read again.
///
/// # Errors
///
/// When the mods do not fit together; a mod that fails alone is logged.
pub fn prepare_mods(game_dir: &Path, mut on_step: impl FnMut(&str, &str)) -> Result<bool, String> {
    let opts = pumpkin_mod::PrepareOpts::for_game_dir(game_dir);
    let report = pumpkin_mod::prepare(&opts, |event| on_step(&event.id, &event.message))
        .map_err(|e| e.to_string())?;
    Ok(report
        .steps
        .iter()
        .any(|step| step.step == "extract" && !step.cached))
}

pub struct ModsPreparingScreen {
    status: Arc<Mutex<Status>>,
    /// The reload asked for; the screen closes on the next poll.
    reloaded: bool,
    error: Option<String>,
    copy: Button,
    done: Button,
}

impl ModsPreparingScreen {
    /// Starts preparing the mods of `game_dir` in the background.
    #[must_use]
    pub fn new(game_dir: &Path) -> Self {
        let mods_dir = game_dir.join("mods");
        let status = Arc::new(Mutex::new(Status {
            total: pumpkin_mod::list_mods(&mods_dir).len(),
            ..Status::default()
        }));
        let shared = Arc::clone(&status);
        let game_dir = game_dir.to_path_buf();
        std::thread::spawn(move || {
            let lock = || shared.lock().unwrap_or_else(PoisonError::into_inner);
            let outcome = prepare_mods(&game_dir, |id, message| {
                let mut status = lock();
                if message == "extract" || message == "disabled" {
                    status.begun += 1;
                }
                status.step = format!("{id}: {message}");
            });
            if let Err(e) = &outcome {
                melon_base::warn!("Zip mods not prepared: {e}");
            }
            lock().outcome = Some(outcome);
        });
        Self {
            status,
            reloaded: false,
            error: None,
            copy: Button::sized("melon.copyError", BUTTON_W, BUTTON_H),
            done: Button::sized("gui.done", BUTTON_W, BUTTON_H),
        }
    }

    fn status(&self) -> std::sync::MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Screen for ModsPreparingScreen {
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
        if self.reloaded {
            return ScreenAction::Back;
        }
        let outcome = self.status().outcome.clone();
        match outcome {
            Some(Ok(true)) => {
                self.reloaded = true;
                ScreenAction::ReloadResources
            }
            Some(Ok(false)) => ScreenAction::Back,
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

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let (width, height) = ctx.size();
        let center = (width / 2.0).floor();
        let y = (height / 2.0 - 20.0).floor();
        ui.centered(
            ctx.lang.get("melon.mods.preparing"),
            center,
            y - 14.0,
            [1.0; 4],
        );
        match &self.error {
            None => {
                let status = self.status();
                let fraction = if status.total == 0 {
                    0.0
                } else {
                    status.begun.saturating_sub(1).nearest_as::<f32>()
                        / status.total.nearest_as::<f32>()
                };
                let bar = Rect::new(center - BAR_W / 2.0, y, BAR_W, 10.0);
                progress_bar::draw(ui, bar, fraction);
                let step = ui.ellipsize(&status.step, width - 40.0);
                ui.centered(&step, center, y + 16.0, STEP);
            }
            Some(error) => {
                ui.centered(ctx.lang.get("melon.mods.prepareFailed"), center, y, ERROR);
                for (i, line) in error.lines().take(4).enumerate() {
                    let line = ui.ellipsize(line, width - 40.0);
                    ui.centered(&line, center, y + 14.0 + i.nearest_as::<f32>() * 10.0, STEP);
                }
                self.copy.draw(ui);
                self.done.draw(ui);
            }
        }
    }
}

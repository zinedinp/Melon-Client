//! Mouse buttons, movement and the wheel in a world.

use super::WorldContext;
use crate::game::InWorld;
use crate::game::ModHooks;
use melon_gui::overlay::container_input::MouseButtonKind;
use melon_gui::screen::ScreenAction;

impl InWorld {
    /// A mouse button went down or up: the mouse leads again, and the keys go on
    /// from what it clicked.
    pub fn mouse_button(
        &mut self,
        button: MouseButtonKind,
        pressed: bool,
        bind: Option<&melon_settings::input::InputBind>,
        ui: &WorldContext,
    ) -> ScreenAction {
        if let Some(at) = self.nav.mouse_button() {
            self.pointer_moved(at, ui);
        }
        if pressed && self.overlay.is_some() {
            let at = self.keys.mouse;
            self.nav.clicked_at(at);
        }
        self.press_button(button, pressed, bind, ui)
    }

    /// `KeyMapping.releaseAll` as a screen opens, for the mouse's actions.
    pub fn release_buttons(&mut self) {
        self.keys.clear_clicks();
        self.keys.buttons = [false; 3];
    }

    /// A button at the pointer, the mouse's or the keys' (Enter).
    pub(super) fn press_button(
        &mut self,
        button: MouseButtonKind,
        pressed: bool,
        bind: Option<&melon_settings::input::InputBind>,
        ui: &WorldContext,
    ) -> ScreenAction {
        let index = match button {
            MouseButtonKind::Left => 0,
            MouseButtonKind::Right => 1,
            MouseButtonKind::Middle => 2,
        };
        self.keys.buttons[index] = pressed;
        if self.overlay.is_none() {
            if let Some(bind) = bind {
                self.keys.apply_bind(bind, pressed, &ui.config.input);
            }
        } else if !pressed && let Some(bind) = bind {
            self.keys.apply_bind(bind, false, &ui.config.input);
        }
        if self.mods_mouse_button(button, pressed) {
            return ScreenAction::None;
        }
        if let Some(action) = self.with_overlay(ui, |overlay, ctx| {
            overlay.mouse_button(button, pressed, ctx)
        }) {
            return self.apply_overlay_action(action, ui);
        }
        if pressed && button == MouseButtonKind::Left && self.game_mode.current.is_spectator() {
            let targets = self.teleport_targets();
            let action = self.spectator_menu.action_key(targets);
            self.spectator_action(&action);
        }
        ScreenAction::None
    }

    /// The mouse moved to `(x, y)` GUI pixels; while the keys lead, a move of a few
    /// pixels leaves the pointer on their focus.
    pub fn mouse_moved(&mut self, x: f32, y: f32, ui: &WorldContext) {
        if self.nav.mouse_moved((x, y)) {
            self.pointer_moved((x, y), ui);
        }
    }

    /// The pointer, the mouse's or at the keys' focus, moved to `(x, y)`.
    pub(super) fn pointer_moved(&mut self, (x, y): (f32, f32), ui: &WorldContext) {
        self.keys.mouse = (x, y);
        self.mods_mouse_moved(x, y);
        if self.mods_modal() {
            return;
        }
        let dragging = self.keys.buttons.iter().any(|&b| b);
        self.with_overlay(ui, |overlay, ctx| overlay.mouse_moved(x, y, dragging, ctx));
    }

    /// The wheel: the open overlay, else the hotbar.
    pub fn scroll(&mut self, lines: f32, ui: &WorldContext) {
        if self.mods_scroll(lines) {
            return;
        }
        if self
            .with_overlay(ui, |overlay, ctx| overlay.scroll(lines, ctx))
            .is_none()
        {
            self.scroll_hotbar(lines);
        }
    }
}

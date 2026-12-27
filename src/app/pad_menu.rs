//! A controller in the menus: the d-pad and the left stick take the pointer to the
//! widget that lies that way (`melon_gui::nav::MenuNav`, over what the top screen
//! drew), the confirm button clicks there, the right stick is the wheel. The mouse
//! takes the pointer back by moving away or clicking.

use std::time::Instant;

use melon_gui::input_state::set_left_held;
use melon_gui::nav::{Direction, MenuNav, MenuStep};
use melon_gui::screen::{ScreenAction, TextEvent};
use winit::event_loop::ActiveEventLoop;

use super::RunningState;
use super::pads::Pads;

impl Pads {
    /// Where the top screen's widgets are listed as it is drawn, and the pointer to
    /// outline the widget under, if a controller `leads`.
    pub(super) fn menu_targets(&mut self, leads: bool) -> (&mut MenuNav, Option<(f32, f32)>) {
        let pointer = leads.then_some(self.pointer);
        (&mut self.menu, pointer)
    }
}

impl RunningState {
    /// A controller was used: it leads, from where the pointer is.
    pub(super) fn pad_takes_over(&mut self) {
        if !self.input.pad_leads() {
            self.input.pad_used();
            self.pads.pointer = self.gui_cursor();
        }
    }

    /// Once a frame: the pointer stays on a widget as the top screen changes, and an
    /// arrow that scrolled a list goes on.
    pub(super) fn menu_settle(&mut self, event_loop: &ActiveEventLoop) {
        if !self.input.pad_leads() || self.screens.top().is_none() || self.screens.capturing_bind()
        {
            return;
        }
        let step = self.pads.menu.settle(self.pads.pointer);
        self.menu_step(step, event_loop);
    }

    /// The d-pad or the left stick on the top screen.
    pub(super) fn menu_arrow(&mut self, dir: Direction, event_loop: &ActiveEventLoop) {
        self.pad_takes_over();
        let step = self.pads.menu.arrow(self.pads.pointer, dir);
        self.menu_step(step, event_loop);
    }

    /// The sticks on the top screen: the left one as arrows, the right one as the
    /// wheel, both repeating while held.
    pub(super) fn menu_sticks(
        &mut self,
        left: [f32; 2],
        right: [f32; 2],
        now: Instant,
        event_loop: &ActiveEventLoop,
    ) {
        if let Some(dir) = self.pads.stick.update(left, now) {
            self.menu_arrow(dir, event_loop);
        }
        let lines = match self.pads.wheel.update(right, now) {
            Some(Direction::Up) => 1.0,
            Some(Direction::Down) => -1.0,
            Some(Direction::Left | Direction::Right) | None => return,
        };
        self.menu_step(MenuStep::Scroll { lines }, event_loop);
    }

    /// The confirm button: a click on the widget under the pointer, else Enter.
    pub(super) fn menu_confirm(&mut self, event_loop: &ActiveEventLoop) {
        let on_widget =
            self.input.pad_leads() && self.pads.menu.focused(self.pads.pointer).is_some();
        let (x, y) = self.gui_cursor();
        let ctx = self.env.ctx(self.scale());
        let Some(screen) = self.screens.top_mut() else {
            return;
        };
        let action = if on_widget {
            let action = screen.on_click(x, y, &ctx);
            screen.on_mouse_up(x, y, &ctx);
            action
        } else {
            screen.on_text_event(TextEvent::Enter, &ctx)
        };
        self.apply(action, event_loop);
    }

    fn menu_step(&mut self, step: MenuStep, event_loop: &ActiveEventLoop) {
        match step {
            MenuStep::Move { at } => {
                self.pads.pointer = at;
                self.input.set_pad_pointer(self.scale().to_physical(at));
                self.cursor_moved();
            }
            MenuStep::Scroll { lines } => {
                if let Some(screen) = self.screens.top_mut() {
                    screen.on_scroll(lines);
                }
                // What is under the pointer now hovers.
                self.cursor_moved();
            }
            MenuStep::Slide { from, to } => {
                let ctx = self.env.ctx(self.scale());
                let Some(screen) = self.screens.top_mut() else {
                    return;
                };
                // A drag of the handle, as the mouse does it.
                set_left_held(true);
                let action = screen.on_click(from.0, from.1, &ctx);
                screen.on_mouse_move(to.0, to.1);
                set_left_held(false);
                screen.on_mouse_up(to.0, to.1, &ctx);
                if !matches!(action, ScreenAction::None) {
                    self.apply(action, event_loop);
                }
                self.cursor_moved();
            }
            MenuStep::None => {}
        }
    }
}

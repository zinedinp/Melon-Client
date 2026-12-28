//! A controller in the menus: the d-pad and the left stick take the pointer to the
//! widget that lies that way (`melon_gui::nav::MenuNav`, over what the top screen
//! drew), the confirm button clicks there, the right stick is the wheel. The mouse
//! takes the pointer back by moving away or clicking.

use std::time::Instant;

use melon_gui::input_state::set_left_held;
use melon_gui::nav::{Direction, MenuStep};
use melon_gui::screen::{ScreenAction, TextEvent};
use melon_gui::widgets::pad_hints::PadHint;
use melon_settings::input::pad::{PadAction, PadBind, PadBinds, PadSettings, PadToggle};
use winit::event_loop::ActiveEventLoop;

use super::RunningState;
use super::pads::Pads;
use crate::game::PadScene;

/// The hints shown at once.
pub(super) type Hints = [Option<PadHint>; 4];

/// What the buttons do on the top screen: select what the pointer is on, go back
/// if the screen `closes`, the bumpers through its tabs.
fn menu_hints(pads: &Pads, closes: bool) -> Hints {
    let (confirm, back) = pads.menu_buttons;
    let on = pads.menu.focused(pads.pointer);
    let held = pads.menu.holds(pads.pointer);
    let select = if held {
        "melon.controller.hint.done"
    } else {
        "melon.controller.hint.select"
    };
    [
        on.map(|_| PadHint::new(confirm.name(), select)),
        held.then(|| PadHint::pair("dpad_left", "dpad_right", "melon.controller.hint.change")),
        closes.then(|| PadHint::new(back.name(), "melon.controller.hint.back")),
        pads.menu.has_tabs().then(|| {
            PadHint::pair(
                "left_shoulder",
                "right_shoulder",
                "melon.controller.hint.tab",
            )
        }),
    ]
}

/// What the buttons do in an open inventory, with a stack `carried` or not, by the
/// player's binds.
fn inventory_hints(binds: &PadBinds, carried: bool) -> Hints {
    let hint = |action, text| match binds.get(action) {
        PadBind::Button(button) => Some(PadHint::new(button.name(), text)),
        PadBind::Unbound | PadBind::Extra(_) => None,
    };
    if carried {
        [
            hint(PadAction::Pickup, "melon.controller.hint.place"),
            hint(PadAction::PickupHalf, "melon.controller.hint.placeOne"),
            hint(PadAction::DropItem, "melon.controller.hint.drop"),
            hint(PadAction::Close, "melon.controller.hint.back"),
        ]
    } else {
        [
            hint(PadAction::Pickup, "melon.controller.hint.take"),
            hint(PadAction::PickupHalf, "melon.controller.hint.takeHalf"),
            hint(PadAction::QuickMove, "melon.controller.hint.quickMove"),
            hint(PadAction::Close, "melon.controller.hint.close"),
        ]
    }
}

/// The hints beside the hotbar while playing: left of it and right of it.
pub(super) struct HudHints {
    pub(super) left: [Option<PadHint>; HUD_LEFT.len()],
    /// Its actions, then the hotbar's bumpers.
    pub(super) right: [Option<PadHint>; HUD_RIGHT.len() + 1],
}

/// What the HUD's hints name left of the hotbar, the first nearest the bottom:
/// the left hand's, as the triggers sit.
const HUD_LEFT: [(PadAction, &str); 6] = [
    (PadAction::Use, "melon.pad.action.use"),
    (PadAction::Inventory, "melon.pad.action.inventory"),
    (PadAction::Sneak, "melon.pad.action.sneak"),
    (PadAction::Sprint, "melon.pad.action.sprint"),
    (PadAction::Crafting, "melon.pad.action.crafting"),
    (PadAction::SwapOffhand, "melon.pad.action.swapOffhand"),
];

/// And right of it.
const HUD_RIGHT: [(PadAction, &str); 4] = [
    (PadAction::Attack, "melon.pad.action.attack"),
    (PadAction::Jump, "melon.pad.action.jump"),
    (PadAction::Drop, "melon.pad.action.drop"),
    (PadAction::Chat, "melon.pad.action.chat"),
];

/// What the buttons do while playing, by the player's binds; an action without a
/// button is left out.
fn hud_hints(binds: &PadBinds) -> HudHints {
    let button = |action| match binds.get(action) {
        PadBind::Button(button) => Some(button.name()),
        PadBind::Unbound | PadBind::Extra(_) => None,
    };
    let hint = |&(action, text): &(PadAction, &'static str)| {
        button(action).map(|button| PadHint::new(button, text))
    };
    HudHints {
        left: std::array::from_fn(|index| hint(&HUD_LEFT[index])),
        right: std::array::from_fn(|index| {
            if let Some(action) = HUD_RIGHT.get(index) {
                return hint(action);
            }
            let prev = button(PadAction::HotbarPrev)?;
            let next = button(PadAction::HotbarNext)?;
            Some(PadHint::pair(prev, next, "melon.controller.hint.hotbar"))
        }),
    }
}

/// What the frame's draw needs of the controller.
pub(super) struct PadDraw<'a> {
    /// The top screen's widgets are listed in its [`Pads::menu`].
    pub(super) pads: &'a mut Pads,
    /// Whether a controller leads: its pointer's widget is outlined, the hints show.
    pub(super) leads: bool,
    /// What the hints are about in the world; `None` in the menus.
    scene: Option<PadScene>,
}

impl PadDraw<'_> {
    /// The hints to show: the top screen's (which `closes` on back or not), else the
    /// open inventory's; `None` while playing.
    pub(super) fn into_hints(
        self,
        closes: Option<bool>,
        binds: &PadBinds,
        size: (f32, f32),
    ) -> Option<Hints> {
        if let Some(keyboard) = &self.pads.keyboard {
            if !keyboard.keys.leaves_hints(size) {
                return None;
            }
            return Some(super::pad_keyboard::keyboard_hints(
                self.pads.menu_buttons,
                keyboard.keys.completes(),
            ));
        }
        match closes {
            Some(closes) => Some(menu_hints(self.pads, closes)),
            None => match self.scene? {
                PadScene::Inventory { carried } => Some(inventory_hints(binds, carried)),
                PadScene::Playing | PadScene::Other => None,
            },
        }
    }

    /// The hints beside the HUD while playing, no screen open (`screen`) and the
    /// player wanting them.
    pub(super) fn hud_hints(&self, screen: bool, settings: &PadSettings) -> Option<HudHints> {
        let playing = self.scene == Some(PadScene::Playing) && self.pads.keyboard.is_none();
        (playing && !screen && settings.toggles.on(PadToggle::HudHints))
            .then(|| hud_hints(&settings.binds))
    }
}

impl Pads {
    /// The right stick as the wheel: the lines to scroll now, up positive.
    pub(super) fn wheel_lines(&mut self, right: [f32; 2], now: Instant) -> Option<f32> {
        match self.wheel.update(right, now)? {
            Direction::Up => Some(1.0),
            Direction::Down => Some(-1.0),
            Direction::Left | Direction::Right => None,
        }
    }

    /// For the frame's draw, a controller leading or not, in the world's `scene` or
    /// the menus.
    pub(super) fn draw(
        &mut self,
        input: &super::input::InputState,
        scene: Option<PadScene>,
    ) -> PadDraw<'_> {
        PadDraw {
            pads: self,
            leads: input.pad_leads(),
            scene,
        }
    }
}

impl RunningState {
    /// A controller was used: it leads, from where the pointer is.
    pub(super) fn pad_takes_over(&mut self) {
        if !self.input.pad_leads() {
            self.input.pad_used();
            self.pads.pointer = self.gui_cursor();
            self.pads.menu.release();
        }
    }

    /// Once a frame: the pointer stays on a widget as the top screen changes, and an
    /// arrow that scrolled a list goes on.
    pub(super) fn menu_settle(&mut self, event_loop: &ActiveEventLoop) {
        if !self.input.pad_leads() || self.screens.top().is_none() || self.screens.capturing_bind()
        {
            return;
        }
        let step = if self.pads.fresh {
            // A new screen starts at its top left, once it is drawn.
            let Some(at) = self.pads.menu.first() else {
                return;
            };
            self.pads.fresh = false;
            MenuStep::Move { at }
        } else {
            self.pads.menu.settle(self.pads.pointer)
        };
        self.menu_step(step, event_loop);
    }

    /// Once a frame: follows the screens opening and closing. A screen come back
    /// to has the pointer where it was left, a new one at its first widget.
    pub(super) fn menu_trail(&mut self, event_loop: &ActiveEventLoop) {
        let leads = self.input.pad_leads();
        let pointer = self.pads.pointer;
        let open = self.screens.len();
        let trail = &mut self.pads.trail;
        let same = self
            .screens
            .ids()
            .zip(trail.iter())
            .take_while(|(id, seen)| *id == seen.0)
            .count();
        if same == open && same == trail.len() {
            match trail.last_mut() {
                Some(top) if leads => top.1 = pointer,
                Some(_) | None => self.pads.fresh = false,
            }
            return;
        }
        let back = same == open;
        trail.truncate(same);
        trail.extend(self.screens.ids().skip(same).map(|id| (id, pointer)));
        // The button assignments wait for a button on their own screen only.
        melon_gui::input_state::set_pad_capture(None);
        // The old screen's widgets are nothing to go to.
        self.pads.menu.clear();
        self.pads.fresh = leads && !back && open > 0;
        if let (true, true, Some(&(_, at))) = (leads, back, self.pads.trail.last()) {
            self.menu_step(MenuStep::Move { at }, event_loop);
        }
    }

    /// The d-pad or the left stick on the top screen.
    pub(super) fn menu_arrow(&mut self, dir: Direction, event_loop: &ActiveEventLoop) {
        self.pad_takes_over();
        let step = self.pads.menu.arrow(self.pads.pointer, dir);
        if step != MenuStep::None {
            self.env.audio.play_focus();
        }
        self.menu_step(step, event_loop);
    }

    /// A bumper: a click on the tab after the selected one (`next`) or before it;
    /// the pointer stays.
    pub(super) fn menu_tab(&mut self, next: bool, event_loop: &ActiveEventLoop) {
        let Some((x, y)) = self.pads.menu.tab(next) else {
            return;
        };
        let ctx = self.env.ctx(self.scale());
        let Some(screen) = self.screens.top_mut() else {
            return;
        };
        let action = screen.on_click(x, y, &ctx);
        screen.on_mouse_up(x, y, &ctx);
        self.apply(action, event_loop);
        self.cursor_moved();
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
        if let Some(lines) = self.pads.wheel_lines(right, now) {
            self.menu_step(MenuStep::Scroll { lines }, event_loop);
        }
    }

    /// The confirm button: takes hold of a slider under the pointer or lets go of
    /// it, clicks on another widget there, else Enter.
    pub(super) fn menu_confirm(&mut self, event_loop: &ActiveEventLoop) {
        if self.input.pad_leads() && self.pads.menu.hold(self.pads.pointer) {
            self.env.audio.play_focus();
            return;
        }
        let on = self
            .pads
            .menu
            .focused(self.pads.pointer)
            .filter(|_| self.input.pad_leads());
        let on_widget = on.is_some();
        let field = on.filter(|target| target.text).map(|target| target.rect);
        if let Some(field) = field {
            // Before the click: a screen it opens is not the field's.
            self.keyboard_for_screen(field);
        }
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

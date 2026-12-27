//! A controller types by a keyboard on screen (`melon_gui::widgets::pad_keyboard`):
//! it comes up when the confirm button is pressed on a text field of a menu or an
//! inventory, and with the chat; what it types goes where the keys' text goes. It
//! leaves with its field, on back, and when the mouse or the keys take over.
//!
//! The buttons follow the consoles' keyboards: west is backspace (with the left
//! bumper held it clears the field), north is space, the bumpers move the field's
//! cursor, the left trigger is shift and the right one the symbols, the sticks'
//! buttons paste and copy, the back button changes the layout, start is done.

// TODO(mobile): a phone or tablet has its own keyboard: bring that up through the
// window's input method there in place of this one.

use automatix::Button;
use melon_gui::screen::TextEvent;
use melon_gui::widgets::Rect;
use melon_gui::widgets::pad_hints::PadHint;
use melon_gui::widgets::pad_keyboard::{KeyPress, PadKeyboard};
use melon_settings::input::pad::PAUSE;
use winit::event_loop::ActiveEventLoop;

use super::RunningState;
use super::pad_menu::Hints;
use crate::game::{InWorld, PadText};

/// Whose field the keyboard types into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    /// The screen of this id ([`super::screen_stack::ScreenStack::ids`]) on top.
    Screen(usize),
    /// The chat: the keyboard is up as long as it is, and done sends the line.
    Chat,
    /// An inventory's field (a search, the anvil's name).
    Overlay,
}

/// The keyboard on screen and its field.
pub(super) struct Keyboard {
    pub(super) keys: PadKeyboard,
    owner: Owner,
    /// The left bumper is down: west clears the field.
    pub(super) left_bumper: bool,
}

/// What the buttons do on the keyboard, `confirm` and `back` being the menus';
/// one that `completes` (the chat's) says so in place of clearing.
pub(super) fn keyboard_hints((confirm, back): (Button, Button), completes: bool) -> Hints {
    let third = if completes {
        PadHint::new(Button::RightStick.name(), "melon.controller.hint.complete")
    } else {
        PadHint::pair(
            Button::LeftShoulder.name(),
            Button::West.name(),
            "melon.controller.hint.clear",
        )
    };
    [
        Some(PadHint::new(confirm.name(), "melon.controller.hint.select")),
        Some(PadHint::new(
            Button::West.name(),
            "melon.controller.hint.delete",
        )),
        Some(third),
        Some(PadHint::new(back.name(), "melon.controller.hint.close")),
    ]
}

impl RunningState {
    /// What a controller would type into in the world, no screen over it.
    fn pad_text(&self) -> Option<PadText> {
        self.world
            .as_ref()
            .filter(|_| self.screens.is_empty())
            .and_then(InWorld::pad_text)
    }

    /// Once a frame: the keyboard goes with its field or when the controller no
    /// longer leads, and comes up with the chat.
    pub(super) fn keyboard_sync(&mut self) {
        let leads = self.input.pad_leads();
        let chat = self.pad_text() == Some(PadText::Chat);
        let stays = self.pads.keyboard.as_ref().is_some_and(|keyboard| {
            leads
                && match keyboard.owner {
                    Owner::Screen(id) => self.screens.top_id() == Some(id),
                    Owner::Chat => chat,
                    Owner::Overlay => {
                        self.screens.is_empty()
                            && self.world.as_ref().is_some_and(InWorld::overlay_typing)
                    }
                }
        });
        if !stays {
            // The chat's field is at the bottom: the keyboard at the top.
            let layout = self.env.config.input.pad.keyboard;
            self.pads.keyboard = (leads && chat).then(|| Keyboard {
                keys: PadKeyboard::new(true, layout).completing(),
                owner: Owner::Chat,
                left_bumper: false,
            });
        }
    }

    /// The keyboard for the text field at `field` of the top screen, away from it.
    pub(super) fn keyboard_for_screen(&mut self, field: Rect) {
        let Some(id) = self.screens.top_id() else {
            return;
        };
        self.keyboard_open(field, Owner::Screen(id));
    }

    /// The confirm button was pressed in an inventory: on its text field, the
    /// keyboard comes up.
    pub(super) fn keyboard_for_overlay(&mut self) {
        if let Some(PadText::Field(field)) = self.pad_text() {
            self.keyboard_open(field, Owner::Overlay);
        }
    }

    fn keyboard_open(&mut self, field: Rect, owner: Owner) {
        let height = self.scale().virtual_size().1;
        let layout = self.env.config.input.pad.keyboard;
        self.pads.keyboard = Some(Keyboard {
            keys: PadKeyboard::new(field.y + field.h / 2.0 > height / 2.0, layout),
            owner,
            left_bumper: false,
        });
    }

    /// The d-pad or the left stick on the open keyboard.
    pub(super) fn keyboard_arrow(&mut self, dir: melon_gui::nav::Direction) {
        if let Some(keyboard) = &mut self.pads.keyboard {
            keyboard.keys.arrow(dir);
            self.env.audio.play_focus();
        }
    }

    /// A button down while the keyboard is open: confirm presses the key the
    /// controller is on, back closes it (and the chat), the others are the keys'
    /// shortcuts.
    pub(super) fn keyboard_button(&mut self, button: Button, event_loop: &ActiveEventLoop) {
        let (confirm, back) = self.pads.menu_buttons;
        if let Some(dir) = super::pads::dpad_arrow(button) {
            self.keyboard_arrow(dir);
            return;
        }
        let Some(keyboard) = &mut self.pads.keyboard else {
            return;
        };
        let owner = keyboard.owner;
        let press = if button == confirm {
            keyboard.keys.press()
        } else if button == back {
            self.pads.keyboard = None;
            if owner == Owner::Chat {
                self.world_escape(event_loop);
            }
            return;
        } else if button == PAUSE {
            KeyPress::Done
        } else if button == Button::West && keyboard.left_bumper {
            self.env.audio.play_click();
            let clear = vec![TextEvent::SelectAll, TextEvent::Backspace { word: false }];
            return self.typed(clear, event_loop);
        } else if button == Button::West {
            KeyPress::Backspace
        } else if button == Button::North {
            KeyPress::Char(' ')
        } else if button == Button::LeftShoulder {
            KeyPress::Left
        } else if button == Button::RightShoulder {
            KeyPress::Right
        } else if button == Button::LeftTrigger {
            keyboard.keys.shift();
            KeyPress::Layer
        } else if button == Button::RightTrigger {
            keyboard.keys.symbols();
            KeyPress::Layer
        } else if button == Button::LeftStick {
            KeyPress::Paste
        } else if button == Button::RightStick && keyboard.keys.completes() {
            // The chat's suggestions, one on with each press, as Tab.
            self.env.audio.play_click();
            return self.typed(vec![TextEvent::Tab { shift: false }], event_loop);
        } else if button == Button::RightStick {
            KeyPress::Copy
        } else if button == Button::Back {
            KeyPress::Layout(keyboard.keys.next_layout())
        } else {
            return;
        };
        self.env.audio.play_click();
        let events = match press {
            KeyPress::Char(c) => vec![TextEvent::Char(c)],
            KeyPress::Backspace => vec![TextEvent::Backspace { word: false }],
            KeyPress::Left => vec![TextEvent::Left {
                shift: false,
                word: false,
            }],
            KeyPress::Right => vec![TextEvent::Right {
                shift: false,
                word: false,
            }],
            // All of the field, the cursor back at its end.
            KeyPress::Copy => vec![
                TextEvent::SelectAll,
                TextEvent::Copy,
                TextEvent::End { shift: false },
            ],
            KeyPress::Paste => match melon_base::platform::clipboard_text() {
                Some(text) => vec![TextEvent::Paste(text)],
                None => return,
            },
            KeyPress::Return => vec![TextEvent::Enter],
            KeyPress::Done => return self.keyboard_done(owner, event_loop),
            KeyPress::Layout(layout) => {
                return self.change_config(Box::new(move |config| {
                    config.input.pad.keyboard = layout;
                }));
            }
            KeyPress::Layer => return,
        };
        self.typed(events, event_loop);
    }

    /// Done: the chat's line is sent, any other field keeps its text.
    fn keyboard_done(&mut self, owner: Owner, event_loop: &ActiveEventLoop) {
        self.pads.keyboard = None;
        match owner {
            Owner::Chat => {
                self.typed(vec![TextEvent::Enter], event_loop);
                // Done closes the chat, whatever Enter did: once for open
                // suggestions, once for the chat.
                for _ in 0..2 {
                    if self.pad_text() == Some(PadText::Chat) {
                        self.world_escape(event_loop);
                    }
                }
            }
            Owner::Screen(_) | Owner::Overlay => {}
        }
    }
}

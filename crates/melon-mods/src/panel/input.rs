//! Input on panels, decided on the main thread at once: a field under the
//! mouse or with focus, a region, a key binding, a modal panel. Only what
//! a panel takes goes to its module, as an event.

use melon_gui::nav::Node;
use melon_gui::screen::{Modifiers, TextEvent};
use pumpkin_data::item_stack::ItemStack;

use crate::bindings::events::{self, Event};
use crate::bindings::panel::KeyWhen;
use crate::client::ClientMods;
use crate::host::items::stack::to_wit;
use crate::panel::prepared::Bounds;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

fn modifiers(m: Modifiers) -> events::Modifiers {
    let mut out = events::Modifiers::empty();
    if m.shift {
        out |= events::Modifiers::SHIFT;
    }
    if m.control {
        out |= events::Modifiers::CONTROL;
    }
    if m.alt {
        out |= events::Modifiers::ALT;
    }
    out
}

const fn wit_button(button: MouseButton) -> events::MouseButton {
    match button {
        MouseButton::Left => events::MouseButton::Left,
        MouseButton::Right => events::MouseButton::Right,
        MouseButton::Middle => events::MouseButton::Middle,
    }
}

/// A part of a module's panel the keys and a controller can focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PanelNode {
    pub module: usize,
    /// 0 beside the menu, 1 over it.
    pub layer: usize,
    pub part: PanelPart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelPart {
    Region(u32),
    Field(u32),
}

impl ClientMods {
    /// The mouse moved to `(x, y)` GUI pixels.
    pub fn mouse_moved(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
    }

    /// Shift, Control and Alt as held now; Shift stops cycling slots.
    pub fn set_modifiers(&mut self, held: Modifiers) {
        self.shift = held.shift;
    }

    /// The stack under the mouse: a panel's, else `menu`'s.
    fn hovered(&self, menu: Option<&ItemStack>) -> Option<events::ItemStack> {
        self.panels
            .stack_at(self.mouse, self.clocks.cycle)
            .map(|stack| to_wit(stack))
            .or_else(|| menu.filter(|s| !s.is_empty()).map(to_wit))
    }

    /// Queues `event` for `module` and sends it.
    fn send(&mut self, module: usize, event: Event) {
        if let Some(pending) = self.pending.get_mut(module) {
            pending.push(event);
        }
        self.flush();
    }

    /// A button went down or up; whether a panel took it.
    pub fn mouse_button(
        &mut self,
        button: MouseButton,
        pressed: bool,
        held: Modifiers,
        menu_hovered: Option<&ItemStack>,
    ) -> bool {
        if self.panels.is_empty() {
            return false;
        }
        let over = self.panels.region_at(self.mouse, false);
        let modal = self.panels.modal().is_some();
        if !pressed {
            if let Some((module, down)) = self.pressed.take_if(|(_, b)| *b == button) {
                let region = over.filter(|(m, _)| *m == module).map(|(_, r)| r);
                let release = events::Release {
                    region,
                    x: self.mouse.0,
                    y: self.mouse.1,
                    button: wit_button(down),
                };
                self.send(module, Event::Release(release));
                return true;
            }
            return modal || over.is_some() || self.panels.field_at(self.mouse).is_some();
        }
        if let Some((field, rect)) = self.panels.field_at(self.mouse) {
            self.click_field(field, rect, button, held);
            return true;
        }
        if self.fields.focused().is_some() {
            self.fields.focus(&self.shared, None);
        }
        if let Some((module, region)) = over {
            let hovered = self.hovered(menu_hovered);
            let click = events::Click {
                region,
                x: self.mouse.0,
                y: self.mouse.1,
                button: wit_button(button),
                modifiers: modifiers(held),
                hovered,
            };
            self.pressed = Some((module, button));
            self.send(module, Event::Click(click));
            return true;
        }
        modal
    }

    /// `EditBox.onClick`; a right click empties it, as JEI's search does.
    fn click_field(&mut self, field: u32, [x, ..]: Bounds, button: MouseButton, held: Modifiers) {
        self.fields.focus(&self.shared, Some(field));
        let Some(ui) = self.fields.by_id.get_mut(&field) else {
            return;
        };
        if button == MouseButton::Right {
            if ui.input.is_empty() {
                return;
            }
            ui.input.clear();
            let owner = ui.owner;
            if let Some(f) = crate::shared::lock(&self.shared.fields)
                .by_id
                .get_mut(&field)
            {
                f.value.clear();
            }
            self.send(
                owner,
                Event::FieldChanged(events::FieldChanged {
                    field,
                    value: String::new(),
                }),
            );
            return;
        }
        ui.input.click(self.mouse.0 - x - 4.0, held.shift);
    }

    /// The wheel with Shift, Control and Alt as `held`; whether a panel took it.
    pub fn scroll(&mut self, lines: f32, held: Modifiers) -> bool {
        if let Some((module, region)) = self.panels.region_at(self.mouse, true) {
            let scroll = events::Scroll {
                region,
                x: self.mouse.0,
                y: self.mouse.1,
                lines,
                modifiers: modifiers(held),
            };
            self.send(module, Event::Scroll(scroll));
            return true;
        }
        self.panels.modal().is_some()
    }

    /// A key went down: `key` as vanilla names it (`key.keyboard.r`), `text`
    /// what it typed. Whether a panel took it.
    pub fn key(
        &mut self,
        key: Option<&str>,
        held: Modifiers,
        text: &[TextEvent],
        menu_hovered: Option<&ItemStack>,
    ) -> bool {
        if self.panels.is_empty() {
            return false;
        }
        if let Some((owner, events)) =
            self.fields
                .type_text(&self.shared, text, (key, modifiers(held)))
        {
            for event in events {
                if let Some(pending) = self.pending.get_mut(owner) {
                    pending.push(event);
                }
            }
            self.flush();
            return true;
        }
        let Some(key) = key else {
            return self.panels.modal().is_some();
        };
        let hovered = self.hovered(menu_hovered);
        let modal = self.panels.modal().map(|s| s.module);
        let typing = self.shared.snapshot().menu.is_some_and(|m| m.typing);
        let target = modal.or_else(|| {
            if typing {
                return None;
            }
            self.panels.taking_input().find_map(|s| {
                s.panel
                    .keys
                    .iter()
                    .any(|binding| {
                        binding.key == key
                            && binding.control == held.control
                            && match binding.when {
                                KeyWhen::Always => true,
                                KeyWhen::OverItem => hovered.is_some(),
                                KeyWhen::Modal => s.panel.modal,
                            }
                    })
                    .then_some(s.module)
            })
        });
        let Some(module) = target else {
            return false;
        };
        let event = events::Key {
            key: key.to_owned(),
            modifiers: modifiers(held),
            hovered,
        };
        self.send(module, Event::Key(event));
        true
    }

    /// Escape: leaves a focused field, else goes to a modal panel. Whether
    /// a panel took it; if not, the menu closes as usual.
    pub fn escape(&mut self) -> bool {
        if self.fields.focused().is_some() {
            self.fields.focus(&self.shared, None);
            return true;
        }
        if let Some(module) = self.panels.modal().map(|s| s.module) {
            self.send(module, Event::Escape);
            return true;
        }
        false
    }

    /// What the keys and a controller can focus on the panels taking input now
    /// (26.4's slot navigation, over the modules' panels too): each region not
    /// skipped, in the group its module named or grouped by Melon with the regions
    /// of its size beside it, and each text field.
    #[must_use]
    pub fn nav_nodes(&self) -> Vec<Node<PanelNode>> {
        self.panels.nav_nodes()
    }

    /// Whether a panel's field has focus: keys go to it, not to the game.
    #[must_use]
    pub fn typing(&self) -> bool {
        self.fields.focused().is_some()
    }

    /// Whether a modal panel covers the menu: the menu takes no mouse input.
    #[must_use]
    pub fn modal(&self) -> bool {
        self.panels.modal().is_some()
    }

    /// Whether a modal panel takes the menu's place: the menu is not drawn,
    /// a screen's background is (blur and menu background).
    #[must_use]
    pub fn hides_menu(&self) -> bool {
        self.panels.hides_menu()
    }
}

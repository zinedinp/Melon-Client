//! 26.4's gameplay screen keyboard navigation over everything open in a world: the
//! overlay's slots and buttons and the modules' panels share one focus
//! ([`melon_gui::nav`]), and the pointer goes to it, so the keys and a controller
//! click through the same path as the mouse (the panels first, then the menu).

use super::WorldContext;
use crate::game::{InWorld, ModHooks, PanelNode};
use melon_gui::nav::{self, NavKey, Node};
use melon_gui::overlay::{OverlayKind, OverlayNode};
use melon_gui::screen::ScreenAction;
use melon_gui::widgets::Rect;
use melon_settings::input::InputBind;

/// What the keys can focus in a world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum NavId {
    Overlay(OverlayNode),
    Panel(PanelNode),
}

impl InWorld {
    /// The overlay's nodes (unless a module's modal panel covers it) and the panels'.
    fn nav_nodes(&self) -> Vec<Node<NavId>> {
        let mut nodes = Vec::new();
        if !self.mods_modal()
            && let Some(overlay) = &self.overlay
        {
            let container = self.menus.open_container.as_ref();
            nodes.extend(
                overlay
                    .nav_nodes(&self.inventory, container)
                    .into_iter()
                    .map(|node| node.map_id(NavId::Overlay)),
            );
        }
        nodes.extend(
            self.mods_nav_nodes()
                .into_iter()
                .map(|node| node.map_id(NavId::Panel)),
        );
        nodes
    }

    /// A key down or up for the navigation, with Shift and Control as they count for
    /// it; `None` when it is not one of its keys, or a text field has them. A
    /// controller's keys (`pad`) are never a text field's: it cannot type, so a
    /// search field open by itself must not hold it.
    pub(crate) fn nav_key(
        &mut self,
        bind: &InputBind,
        pressed: bool,
        modifiers: (bool, bool),
        pad: bool,
        ui: &WorldContext,
    ) -> Option<ScreenAction> {
        if !pressed {
            let button = self.nav.released(bind)?;
            return Some(self.press_with(button, false, modifiers, ui));
        }
        let overlay = self.overlay.as_ref()?;
        // The chat keeps Tab too, for its completions.
        if overlay.kind() == OverlayKind::Chat && !self.mods_modal() {
            return None;
        }
        // So does a line while it lists completions.
        let tab = bind.name() == "key.keyboard.tab";
        if tab && !pad && overlay.takes_tab() && !self.mods_modal() {
            return None;
        }
        let typing = overlay.typing() || self.mods_typing();
        // A text field keeps its arrows, Space and Enter; Tab leaves it, and Enter
        // clicks once the keys have moved off it.
        let (x, y) = self.keys.mouse;
        let on_field = overlay
            .text_field()
            .is_some_and(|field| field.contains(x, y));
        let clicks = self.nav.leads() && nav::is_press(bind) && !on_field;
        if typing && !pad && !tab && !clicks {
            return None;
        }
        self.nav.rebuild(self.nav_nodes());
        if let (Some(NavId::Overlay(node)), Some(dir)) = (
            self.nav.focused().filter(|_| self.nav.leads()),
            nav::direction(bind),
        ) && self
            .with_overlay(ui, |overlay, ctx| overlay.nav_scroll(node, dir, ctx))
            .is_some_and(|scrolled| {
                // The list may have moved under the focus for the arrow to go on.
                self.nav.rebuild(self.nav_nodes());
                scrolled
            })
        {
            return Some(ScreenAction::None);
        }
        Some(match self.nav.key(bind, modifiers.0, modifiers.1)? {
            NavKey::Moved { at } => {
                self.pointer_moved(at, ui);
                ScreenAction::None
            }
            NavKey::Press(button) => self.press_with(button, true, modifiers, ui),
            NavKey::Taken => ScreenAction::None,
        })
    }

    /// While the keys lead, the pointer stays on the focus as the menu moves (a
    /// recipe book opening, the window resized).
    pub(crate) fn nav_follow(&mut self, ui: &WorldContext) {
        if !self.nav.leads() || self.overlay.is_none() {
            return;
        }
        self.nav.rebuild(self.nav_nodes());
        if let Some(at) = self.nav.cursor()
            && at != self.keys.mouse
        {
            self.pointer_moved(at, ui);
        }
    }

    /// `extractCarriedItem`'s keyboard branch: while the keys lead and something is
    /// carried, its top left this frame beside the focused widget (a slot's
    /// `SlotWidget` reaches a pixel past its item); `None` puts it at the mouse.
    pub(crate) fn carried_at(&mut self) -> Option<(f32, f32)> {
        let widget = (!self.inventory.carried().is_empty() && self.overlay.is_some())
            .then(|| {
                let rect = self.nav.focused_rect()?;
                Some(match self.nav.focused()? {
                    NavId::Overlay(OverlayNode::Slot(_)) => {
                        Rect::new(rect.x - 1.0, rect.y - 1.0, rect.w + 2.0, rect.h + 2.0)
                    }
                    _ => rect,
                })
            })
            .flatten();
        self.menus
            .carried_anim
            .update(widget, std::time::Instant::now())
    }

    /// A button at the pointer as the navigation means it, Shift and Control as given
    /// rather than as held.
    fn press_with(
        &mut self,
        button: melon_gui::overlay::container_input::MouseButtonKind,
        pressed: bool,
        modifiers: (bool, bool),
        ui: &WorldContext,
    ) -> ScreenAction {
        self.keys.nav_modifiers = Some(modifiers);
        let action = self.press_button(button, pressed, None, ui);
        self.keys.nav_modifiers = None;
        action
    }
}

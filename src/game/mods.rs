//! Zip mods' client modules in a world (`melon-mods`): what they see of the
//! open menu and the player, their turn at the input before the menu's, and
//! what they ask the game to do. Without the `mods` feature all of it is a no-op.

#[cfg(feature = "mods")]
mod actions;

use super::InWorld;
use crate::game::controls::WorldContext;
use melon_gui::nav::Node;
#[cfg(feature = "mods")]
use melon_gui::overlay::{Overlay, OverlayKind};
use melon_gui::screen::ScreenAction;
#[cfg(feature = "mods")]
pub use melon_mods::PanelNode;

/// A part of a module's panel; without modules there is none.
#[cfg(not(feature = "mods"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelNode {}

/// `EffectsInInventory`: the full column when 120 pixels fit, else the
/// compact one.
#[cfg(feature = "mods")]
fn effects_right(overlay: &dyn Overlay, width: f32) -> Option<f32> {
    let panel = overlay.effects_panel().filter(|p| p.fits(width))?;
    let x = panel.left + panel.width + 2.0;
    Some(x + if width - x >= 120.0 { 120.0 } else { 32.0 })
}

/// The menu and the free space left and right of it (after the effects
/// column ending at `effects_end`), as `[x, y, w, h]`, from `menu_rect`'s
/// `[left, top, right, bottom]`.
#[cfg(feature = "mods")]
fn menu_areas(
    [left, top, right, bottom]: [f32; 4],
    effects_end: Option<f32>,
    (width, height): (f32, f32),
) -> [[f32; 4]; 3] {
    let free = right.max(effects_end.unwrap_or(0.0));
    [
        [left, top, right - left, bottom - top],
        [0.0, 0.0, left.max(0.0), height],
        [free, 0.0, (width - free).max(0.0), height],
    ]
}

/// Shift, Control and Alt as held now.
#[cfg(feature = "mods")]
fn held() -> melon_gui::screen::Modifiers {
    use melon_gui::input_state::{alt_down, control_down, shift_down};
    melon_gui::screen::Modifiers {
        shift: shift_down(),
        alt: alt_down(),
        control: control_down(),
    }
}

/// What the world does with zip mods' client modules; all of it a no-op
/// without the `mods` feature.
pub trait ModHooks {
    /// The modules' tick: the game's state, then `tick`; then what they asked for.
    fn tick_mods(&mut self, ui: &WorldContext);

    /// A packet on an agreed mod channel, for the modules of its mod.
    fn mod_packet(&mut self, channel: &str, packet: pumpkin_mod::channel::Packet);

    /// A mouse button; whether a module's panel took it.
    fn mods_mouse_button(
        &mut self,
        button: melon_gui::overlay::container_input::MouseButtonKind,
        pressed: bool,
    ) -> bool;

    /// The mouse moved to `(x, y)` GUI pixels.
    fn mods_mouse_moved(&mut self, x: f32, y: f32);

    /// Whether a modal panel covers the menu.
    fn mods_modal(&self) -> bool;

    /// The wheel; whether a module's panel took it.
    fn mods_scroll(&mut self, lines: f32) -> bool;

    /// A key; whether a module's panel took it.
    fn mods_key(
        &mut self,
        bind: Option<&melon_settings::input::InputBind>,
        text: &[melon_gui::screen::TextEvent],
    ) -> bool;

    /// Escape; whether a module's panel took it.
    fn mods_escape(&mut self) -> bool;

    /// Whether module panels show over the open menu.
    fn mods_shown(&self) -> bool;

    /// The parts of the shown panels the keys and a controller can focus.
    fn mods_nav_nodes(&self) -> Vec<Node<PanelNode>>;

    /// Whether a panel's text field has the keys.
    fn mods_typing(&self) -> bool;

    /// Whether a modal panel takes the open menu's place: the menu is not
    /// drawn, a screen's background is.
    fn mods_hide_menu(&self) -> bool;

    /// The screen a module asked for (its mod's config screen), once.
    fn mods_screen(&mut self, ctx: &melon_gui::screen::ScreenContext) -> Option<ScreenAction>;

    /// The modules' panels over the open menu, and the tooltip under the mouse.
    fn draw_mods(
        &mut self,
        list: &mut melon_base::gfx::quad::DrawList,
        assets: &super::world_resources::WorldResources,
        painter: melon_gui::hud::item_slot::ItemPainter,
        lang: &melon_assets::i18n::Lang,
        size: (f32, f32),
    );

    /// The stacks the panels show, for baking their icons; `false` to stop.
    fn visit_mod_stacks(
        &self,
        visit: &mut dyn FnMut(&dyn melon_world::item_model::StackKey) -> bool,
    ) -> bool;

    /// Takes up what modules changed, loads the textures their panels name
    /// and makes the icons they asked for ahead; once a frame.
    fn prepare_mods(
        &mut self,
        renderer: &mut dyn melon_render::Resources,
        assets: &melon_assets::assets::Assets,
        resources: &mut super::world_resources::WorldResources,
    );
}

/// The client modules for a world `joined`, told the mod channels agreed on
/// at login. `InWorld::enter` calls it before `joined` moves into the world.
/// Mods without `server.remote` run only on the player's own server.
#[cfg(feature = "mods")]
pub(super) fn start(
    game_dir: &std::path::Path,
    joined: &melon_net::join::Joined,
) -> melon_mods::ClientMods {
    let mut mods = melon_mods::ClientMods::start(game_dir, !joined.is_integrated());
    mods.set_channels(
        joined
            .session
            .mod_channels()
            .iter()
            .map(|c| c.agreed.clone()),
    );
    mods
}

#[cfg(feature = "mods")]
impl InWorld {
    /// The open menu as modules see it; `None` without one.
    fn mods_menu(&self, ui: &WorldContext) -> Option<melon_mods::Menu> {
        let overlay = self.overlay.as_deref()?;
        let (kind, title, container, slots) = match overlay.kind() {
            OverlayKind::Inventory => (
                "minecraft:inventory".to_owned(),
                ui.lang.get("container.crafting").to_owned(),
                0,
                46,
            ),
            OverlayKind::Creative => ("minecraft:creative".to_owned(), String::new(), 0, 46),
            OverlayKind::Container => {
                let menu = self.menus.open_container.as_ref()?;
                (
                    menu.kind
                        .menu_id()
                        .unwrap_or("minecraft:generic_9x3")
                        .to_owned(),
                    menu.title.to_plain(),
                    menu.id,
                    menu.slots.len(),
                )
            }
            OverlayKind::Chat | OverlayKind::Switcher | OverlayKind::CommandBlock => return None,
        };
        let effects = (!self.status_effects.is_empty())
            .then(|| effects_right(overlay, ui.size.0))
            .flatten();
        let [rect, left, right] = menu_areas(overlay.menu_rect()?, effects, ui.size);
        Some(melon_mods::Menu {
            kind,
            title,
            container,
            slot_count: slots,
            rect,
            left,
            right,
            typing: overlay.typing(),
        })
    }

    /// The stack under the mouse in the open menu.
    fn menu_hovered(&self) -> Option<pumpkin_data::item_stack::ItemStack> {
        self.overlay
            .as_deref()?
            .hovered_stack(&self.inventory, self.menus.open_container.as_ref())
    }

    /// The menu's state right now, so a click is routed with the panels as drawn.
    fn refresh_mods(&mut self) {
        self.mods.refresh();
        self.mods.set_modifiers(held());
    }
}

#[cfg(feature = "mods")]
impl ModHooks for InWorld {
    fn mod_packet(&mut self, channel: &str, packet: pumpkin_mod::channel::Packet) {
        self.mods.packet(channel, packet);
    }

    fn tick_mods(&mut self, ui: &WorldContext) {
        if !self.mods.running() {
            return;
        }
        let menu = self.mods_menu(ui);
        let slots = self.inventory.slots();
        let main: Vec<_> = slots[melon_world::inventory::HOTBAR_SLOTS]
            .iter()
            .chain(&slots[9..melon_world::inventory::HOTBAR_SLOTS.start])
            .map(|s| (**s).clone())
            .collect();
        let commands = &self.commands;
        let roots = || commands.root_names();
        let menu_slots: Vec<_> = match (&self.overlay, &self.menus.open_container) {
            (Some(o), Some(open)) if o.kind() == OverlayKind::Container => {
                open.slots.iter().map(|s| (**s).clone()).collect()
            }
            (Some(_), _) => slots.iter().map(|s| (**s).clone()).collect(),
            (None, _) => Vec::new(),
        };
        self.mods.tick(&melon_mods::ClientState {
            menu,
            size: ui.size,
            gui_scale: ui.gui_scale,
            binds: &ui.config.input.binds,
            main: &main,
            menu_slots: &menu_slots,
            carried: self.inventory.carried(),
            mode: self.game_mode.current,
            commands_key: commands.nodes.len(),
            commands: &roots,
            lang: ui.lang,
            font: ui.font,
            book: &self.recipes,
        });
        self.apply_mod_actions();
        for id in self.mods.take_failures() {
            let text = melon_gui::text::StyledText::plain;
            melon_gui::toast::manager().add(melon_gui::toast::SystemToast::new(
                melon_gui::toast::SystemToastId::PeriodicNotification,
                text(ui.lang.get("melon.mods.moduleFailed")),
                Some(text(
                    &ui.lang.format("melon.mods.moduleFailed.detail", &[&id]),
                )),
            ));
        }
    }

    fn mods_mouse_button(
        &mut self,
        button: melon_gui::overlay::container_input::MouseButtonKind,
        pressed: bool,
    ) -> bool {
        use melon_gui::overlay::container_input::MouseButtonKind;
        if self.overlay.is_none() || !self.mods.shown() {
            return false;
        }
        self.refresh_mods();
        let button = match button {
            MouseButtonKind::Left => melon_mods::MouseButton::Left,
            MouseButtonKind::Right => melon_mods::MouseButton::Right,
            MouseButtonKind::Middle => melon_mods::MouseButton::Middle,
        };
        let hovered = self.menu_hovered();
        let held = held();
        let taken = self
            .mods
            .mouse_button(button, pressed, held, hovered.as_ref());
        self.apply_mod_actions();
        taken
    }

    fn mods_mouse_moved(&mut self, x: f32, y: f32) {
        self.mods.mouse_moved(x, y);
    }

    fn mods_modal(&self) -> bool {
        self.overlay.is_some() && self.mods.modal()
    }

    fn mods_scroll(&mut self, lines: f32) -> bool {
        self.overlay.is_some() && self.mods.shown() && self.mods.scroll(lines, held())
    }

    fn mods_key(
        &mut self,
        bind: Option<&melon_settings::input::InputBind>,
        text: &[melon_gui::screen::TextEvent],
    ) -> bool {
        if self.overlay.is_none() || !self.mods.shown() {
            return false;
        }
        self.refresh_mods();
        let hovered = self.menu_hovered();
        let held = held();
        let name = bind.map(melon_settings::input::InputBind::name);
        let taken = self.mods.key(name, held, text, hovered.as_ref());
        self.apply_mod_actions();
        taken
    }

    fn mods_escape(&mut self) -> bool {
        self.overlay.is_some() && self.mods.escape()
    }

    fn mods_shown(&self) -> bool {
        self.overlay.is_some() && self.mods.shown()
    }

    fn mods_nav_nodes(&self) -> Vec<Node<PanelNode>> {
        if self.mods.shown() {
            self.mods.nav_nodes()
        } else {
            Vec::new()
        }
    }

    fn mods_typing(&self) -> bool {
        self.mods.typing()
    }

    fn mods_hide_menu(&self) -> bool {
        self.mods_shown() && self.mods.hides_menu()
    }

    fn mods_screen(&mut self, ctx: &melon_gui::screen::ScreenContext) -> Option<ScreenAction> {
        let id = self.mods.take_config_request()?;
        let screen = melon_gui::screens::mods::config_screen(ctx, &id)?;
        Some(ScreenAction::open(screen))
    }

    fn draw_mods(
        &mut self,
        list: &mut melon_base::gfx::quad::DrawList,
        assets: &super::world_resources::WorldResources,
        painter: melon_gui::hud::item_slot::ItemPainter,
        lang: &melon_assets::i18n::Lang,
        size: (f32, f32),
    ) {
        if !self.mods_shown() {
            return;
        }
        let partial = self.partial_tick();
        let entity = self.preview.panel.current.as_ref();
        self.mods.draw(
            &mut melon_mods::PanelDraw {
                list,
                painter,
                textures: &assets.mod_textures,
                lang,
                size,
                entity: entity.map(|(name, rect, picture)| (name.as_str(), *rect, *picture)),
            },
            partial,
        );
    }

    fn visit_mod_stacks(
        &self,
        visit: &mut dyn FnMut(&dyn melon_world::item_model::StackKey) -> bool,
    ) -> bool {
        !self.mods_shown() || self.mods.visit_stacks(visit)
    }

    fn prepare_mods(
        &mut self,
        renderer: &mut dyn melon_render::Resources,
        assets: &melon_assets::assets::Assets,
        resources: &mut super::world_resources::WorldResources,
    ) {
        if !self.mods.running() {
            return;
        }
        self.mods.set_assets_root(assets.root());
        self.mods.refresh();
        resources
            .mod_textures
            .prepare(renderer, assets, self.mods.texture_ids());
        let warm = self.mods.take_warm();
        if !warm.is_empty() {
            resources.icons.warm(move || warm);
        }
    }
}

#[cfg(not(feature = "mods"))]
impl ModHooks for InWorld {
    fn tick_mods(&mut self, _ui: &WorldContext) {}

    fn mod_packet(&mut self, _channel: &str, _packet: pumpkin_mod::channel::Packet) {}

    fn mods_mouse_button(
        &mut self,
        _button: melon_gui::overlay::container_input::MouseButtonKind,
        _pressed: bool,
    ) -> bool {
        false
    }

    fn mods_mouse_moved(&mut self, _x: f32, _y: f32) {}

    fn mods_modal(&self) -> bool {
        false
    }

    fn mods_scroll(&mut self, _lines: f32) -> bool {
        false
    }

    fn mods_key(
        &mut self,
        _bind: Option<&melon_settings::input::InputBind>,
        _text: &[melon_gui::screen::TextEvent],
    ) -> bool {
        false
    }

    fn mods_escape(&mut self) -> bool {
        false
    }

    fn mods_shown(&self) -> bool {
        false
    }

    fn mods_nav_nodes(&self) -> Vec<Node<PanelNode>> {
        Vec::new()
    }

    fn mods_typing(&self) -> bool {
        false
    }

    fn mods_hide_menu(&self) -> bool {
        false
    }

    fn mods_screen(&mut self, _ctx: &melon_gui::screen::ScreenContext) -> Option<ScreenAction> {
        None
    }

    fn draw_mods(
        &mut self,
        _list: &mut melon_base::gfx::quad::DrawList,
        _assets: &super::world_resources::WorldResources,
        _painter: melon_gui::hud::item_slot::ItemPainter,
        _lang: &melon_assets::i18n::Lang,
        _size: (f32, f32),
    ) {
    }

    fn visit_mod_stacks(
        &self,
        _visit: &mut dyn FnMut(&dyn melon_world::item_model::StackKey) -> bool,
    ) -> bool {
        true
    }

    fn prepare_mods(
        &mut self,
        _renderer: &mut dyn melon_render::Resources,
        _assets: &melon_assets::assets::Assets,
        _resources: &mut super::world_resources::WorldResources,
    ) {
    }
}

impl InWorld {
    /// [`ModHooks::mods_key`] as the action of a key press.
    pub(super) fn mods_took_key(
        &mut self,
        bind: Option<&melon_settings::input::InputBind>,
        text: &[melon_gui::screen::TextEvent],
    ) -> Option<ScreenAction> {
        self.mods_key(bind, text).then_some(ScreenAction::None)
    }
}

#[cfg(all(test, feature = "mods"))]
mod tests {
    use super::menu_areas;

    #[test]
    fn the_menu_and_its_sides_are_x_y_w_h() {
        // The inventory, 176x166, centred on a 480x320 GUI.
        let [rect, left, right] = menu_areas([152.0, 77.0, 328.0, 243.0], None, (480.0, 320.0));
        assert_eq!(rect, [152.0, 77.0, 176.0, 166.0]);
        assert_eq!(left, [0.0, 0.0, 152.0, 320.0]);
        assert_eq!(right, [328.0, 0.0, 152.0, 320.0]);
        // The effects column pushes the right side further.
        let [_, _, right] = menu_areas([152.0, 77.0, 328.0, 243.0], Some(360.0), (480.0, 320.0));
        assert_eq!(right, [360.0, 0.0, 120.0, 320.0]);
    }
}

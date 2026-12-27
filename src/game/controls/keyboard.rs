//! Keys in a world: movement, hotbar, F3 combos, the game mode switcher.

use super::WorldContext;
use crate::game::{GAMEMASTER_LEVEL, InWorld};
use melon_core::math::wrap_degrees;
use melon_gui::hud::item_slot;
use melon_gui::overlay::OverlayAction;
use melon_gui::screen::{ScreenAction, TextEvent};
use melon_gui::text::StyledText;
use melon_settings::input::{Action, InputBind};
use melon_world::game_mode::GameMode;
use melon_world::inventory::HOTBAR_SLOTS;
use pumpkin_data::item_stack::ItemStack;
use winit::keyboard::{Key, NamedKey};

use crate::game::keys::KeyFlag;
use melon_gui::hud::debug_entries::Entry;
use melon_settings::options::Toggle;
use miraculix::cast::Cast;

/// `VersionCommand.dumpVersion` for what Melon knows of its version: the
/// build time and the pack formats are not among it.
fn version_lines(lang: &melon_assets::i18n::Lang) -> Vec<String> {
    let version = env!("CARGO_PKG_VERSION");
    let minecraft = version.split_once("+mc").map_or("?", |(_, mc)| mc);
    let protocol = melon_net::PROTOCOL_VERSION;
    vec![
        lang.format("commands.version.id", &[minecraft]),
        lang.format("commands.version.name", &[minecraft]),
        lang.format(
            "commands.version.data",
            &[&melon_world::hotbars::DATA_VERSION.to_string()],
        ),
        lang.format("commands.version.series", &["main"]),
        lang.format(
            "commands.version.protocol",
            &[&protocol.to_string(), &format!("0x{protocol:x}")],
        ),
        lang.get("commands.version.stable.yes").to_owned(),
    ]
}

impl InWorld {
    pub(super) fn can_switch_game_mode(&self) -> bool {
        self.permission_level >= GAMEMASTER_LEVEL
    }

    /// `GameModeSwitcherScreen.switchToHoveredGameMode`.
    pub(crate) fn switch_game_mode(&mut self, mode: GameMode) {
        if mode != self.game_mode.current && self.can_switch_game_mode() {
            self.joined.session.send_change_game_mode(mode);
        }
    }

    /// A key went down or up. `text` is what it typed, as text events.
    pub fn key(
        &mut self,
        key: &Key,
        bind: Option<&InputBind>,
        pressed: bool,
        text: &[TextEvent],
        ui: &WorldContext,
    ) -> ScreenAction {
        let debug_combo = pressed && self.keys.flags.on(KeyFlag::F3Held);
        if let Some(bind) = bind
            && !debug_combo
        {
            self.keys.apply_bind(bind, pressed, &ui.config.input);
        }

        if let Key::Named(NamedKey::F3) = key {
            if pressed {
                if !self.keys.flags.on(KeyFlag::F3Held) {
                    self.keys.flags.set(KeyFlag::F3Used, false);
                }
                self.keys.flags.set(KeyFlag::F3Held, true);
            } else {
                self.keys.flags.set(KeyFlag::F3Held, false);
                let mode = self
                    .overlay
                    .as_ref()
                    .and_then(|overlay| overlay.released_debug_key());
                if let Some(mode) = mode {
                    return self.apply_overlay_action(OverlayAction::SwitchGameMode(mode), ui);
                } else if !self.keys.flags.on(KeyFlag::F3Used) {
                    self.debug.toggle();
                    self.save_debug_settings();
                }
            }
            return ScreenAction::None;
        }
        let held = (
            melon_gui::input_state::shift_down(),
            melon_gui::input_state::control_down(),
        );
        if !pressed {
            // Enter or Space held as a mouse button by the keys' navigation.
            if let Some(bind) = bind
                && let Some(action) = self.nav_key(bind, false, held, false, ui)
            {
                return action;
            }
            return ScreenAction::None;
        }
        if !self.keys.flags.on(KeyFlag::F3Held) {
            self.pie_key(key);
        }
        if debug_combo {
            let action = self.debug_key(key, ui);
            // `KeyboardHandler.keyPress`: a debug action lets go of its key's binds.
            if let Some(bind) = bind {
                self.keys
                    .apply_bind(bind, action.is_none(), &ui.config.input);
            }
            if let Some(action) = action {
                self.keys.flags.set(KeyFlag::F3Used, true);
                return action;
            }
        }

        if let Some(action) = self.mods_took_key(bind, text) {
            return action;
        }
        if let Some(bind) = bind
            && let Some(action) = self.nav_key(bind, true, held, false, ui)
        {
            return action;
        }
        if let Some(actions) = self.with_overlay(ui, |overlay, ctx| overlay.key(bind, text, ctx)) {
            return self.apply_overlay_actions(actions, ui);
        }

        let binds = &ui.config.input.binds;
        let mut quick_actions = false;
        let mut other_players = false;
        if let Some(bind) = bind {
            for action in binds.actions_for(bind) {
                if action == Action::QuickActions {
                    quick_actions = true;
                } else if action == Action::OtherPlayers {
                    other_players = true;
                } else {
                    self.play_action(action, ui);
                }
            }
        }
        if quick_actions {
            // `Minecraft.handleKeybinds`: `keyQuickActions` shows the dialog.
            return ScreenAction::Dialog(melon_gui::screens::dialog::DialogRequest::QuickActions);
        }
        if other_players {
            return self.other_players_key(ui);
        }
        ScreenAction::None
    }

    /// `Minecraft.handleKeybinds`' `keyOtherPlayers`: the Other Players screen, in
    /// multiplayer only; opened without a screen below.
    fn other_players_key(&mut self, ui: &WorldContext) -> ScreenAction {
        if !self.is_multiplayer_server() {
            let text = ui.lang.get("multiplayer.other_players.not_available");
            self.hud.set_overlay_message(StyledText::plain(text));
            return ScreenAction::None;
        }
        melon_gui::tutorial::hide_other_players_toast(&mut melon_gui::toast::manager());
        let feed = self.social_feed(ui.config);
        ScreenAction::open(melon_gui::screens::social::SocialInteractionsScreen::new(
            feed, false,
        ))
    }

    /// A matching bind pressed while playing, no overlay.
    pub(super) fn play_action(&mut self, action: Action, ui: &WorldContext) {
        let mode = self.game_mode.current;
        match action {
            Action::TogglePerspective => self.cycle_camera_mode(),
            // `Minecraft.handleKeybinds`: `keyToggleSpectatorShaderEffects`.
            Action::ToggleSpectatorShaderEffects => self.toggle_spectator_post_effect(),
            // `Gui.handleKeybinds`: `keyToggleGui` toggles `Hud.isHidden`.
            Action::ToggleGui => self.hud_hidden = !self.hud_hidden,
            Action::LookToggle => self.toggle_look(),
            Action::Inventory if self.rides_with_inventory() => self.open_mount_inventory(),
            Action::Inventory => self.open_inventory(ui),
            Action::Chat => self.open_chat(false, ui),
            Action::Command => self.open_chat(true, ui),
            Action::Drop if !mode.is_spectator() => {
                let whole = self.keys.flags.on(KeyFlag::Sprint);
                self.drop_selected(whole);
            }
            Action::SwapOffhand if !mode.is_spectator() => self.swap_offhand(),
            other => {
                if let Some(n) = other.hotbar_index() {
                    self.hotbar_key(n, ui);
                }
            }
        }
    }

    /// `KeyboardHandler.handleDebugKeys` for what Melon has.
    pub(super) fn debug_key(&mut self, key: &Key, ui: &WorldContext) -> Option<ScreenAction> {
        let feedback =
            |this: &mut Self, key: &'static str| this.debug_feedback(ui.lang, ui.font, key);
        let mut action = ScreenAction::None;
        match key {
            Key::Named(NamedKey::F4) => {
                if let Some(overlay) = &mut self.overlay {
                    overlay.cycle_game_mode();
                } else if self.can_switch_game_mode() {
                    self.open_switcher(ui);
                } else {
                    feedback(self, "debug.gamemodes.error");
                }
            }
            // `keyDebugDebugOptions`: the screen choosing the entries.
            Key::Named(NamedKey::F6) => {
                action = ScreenAction::open(
                    melon_gui::screens::options::debug::debug_options_screen(self.debug.shared()),
                );
            }
            Key::Character(c) => action = self.debug_letter(&c.to_ascii_lowercase(), ui)?,
            _ => return None,
        }
        self.save_debug_settings();
        Some(action)
    }

    /// F3 + X: `improvedTransparency` flipped and saved.
    fn toggle_improved_transparency(&mut self, ui: &WorldContext) -> ScreenAction {
        let on = !ui.config.toggles.on(Toggle::ImprovedTransparency);
        let key = if on {
            "debug.improvedTransparency.on"
        } else {
            "debug.improvedTransparency.off"
        };
        self.debug_feedback(ui.lang, ui.font, key);
        ScreenAction::ChangeConfig(Box::new(move |config| {
            config.toggles.set(Toggle::ImprovedTransparency, on);
        }))
    }

    /// `KeyboardHandler.keyPress`: a digit without F3 looks into the
    /// profiler's pie while it shows (and goes on to the hotbar).
    fn pie_key(&mut self, key: &Key) {
        let Key::Character(c) = key else {
            return;
        };
        let digit = c.chars().next().and_then(|c| c.to_digit(10));
        if let Some(digit) = digit
            && self.debug.shown_charts().0
        {
            let (total, phases) = self.profiler.smoothed();
            let phases = phases.to_vec();
            self.debug
                .charts_mut()
                .pie_key(digit.wrapping_as::<u8>(), (total, &phases));
        }
    }

    /// F3 + C: the command that puts the player where they are, looking where they look.
    fn location_command(&self) -> ScreenAction {
        let feet = self.player.pos();
        ScreenAction::Clipboard(format!(
            "/execute in {} run tp @s {:.2} {:.2} {:.2} {:.2} {:.2}",
            self.level_info.dimension,
            feet.x,
            feet.y,
            feet.z,
            wrap_degrees(self.player.y_rot()),
            wrap_degrees(self.player.pitch()),
        ))
    }

    /// F3 + I for an operator: asks the server for the tag of what the
    /// crosshair is on.
    fn query_inspected(&mut self) {
        if let Some(hit) = self.hit_block() {
            let [x, y, z] = hit.pos;
            let state = self.level.block_state(x, y, z).unwrap_or(0);
            let setblock = super::super::debug::info::setblock_command(hit.pos, state);
            self.query_block_tag(hit.pos, setblock);
            return;
        }
        let Some(hit) = self.hit_entity() else {
            return;
        };
        let Some(entity) = self.entities.get(hit.id) else {
            return;
        };
        let (kind, at) = (entity.ty.resource_name, entity.tick_pos());
        self.query_entity_tag(hit.id, kind, at);
    }

    /// F3 + I: the command that makes what the crosshair is on again, and
    /// the message saying so.
    fn inspect_command(&self) -> Option<(String, &'static str)> {
        if let Some(hit) = self.hit_block() {
            let [x, y, z] = hit.pos;
            let state = self.level.block_state(x, y, z).unwrap_or(0);
            let command = super::super::debug::info::setblock_command(hit.pos, state);
            return Some((command, "debug.inspect.client.block"));
        }
        let entity = self
            .hit_entity()
            .and_then(|hit| self.entities.get(hit.id))?;
        let at = entity.tick_pos();
        let command = format!(
            "/summon minecraft:{} {:.2} {:.2} {:.2}",
            entity.ty.resource_name, at.x, at.y, at.z
        );
        Some((command, "debug.inspect.client.entity"))
    }

    /// F3 with the letter or digit key `letter`; `None` for one without a
    /// combination.
    fn debug_letter(&mut self, letter: &str, ui: &WorldContext) -> Option<ScreenAction> {
        let feedback =
            |this: &mut Self, key: &'static str| this.debug_feedback(ui.lang, ui.font, key);
        let on_off = |on: bool, on_key: &'static str, off_key: &'static str| {
            if on { on_key } else { off_key }
        };
        let mut action = ScreenAction::None;
        match letter {
            "a" => {
                self.level.remesh_all();
                feedback(self, "debug.reload_chunks.message");
            }
            "b" => {
                let on = self
                    .debug
                    .entries_mut()
                    .toggle_status(Entry::EntityHitboxes);
                let key = on_off(on, "debug.show_hitboxes.on", "debug.show_hitboxes.off");
                feedback(self, key);
            }
            "c" => {
                action = self.location_command();
                feedback(self, "debug.copy_location.message");
            }
            "d" => self.chat.clear_messages(),
            // `keyDebugPofilingChart`, `keyDebugFpsCharts`, `keyDebugNetworkCharts`.
            "1" => self.debug.toggle_profiler_chart(),
            "2" => self.debug.toggle_fps_charts(),
            "3" => self.debug.toggle_network_charts(),
            // `keyDebugLightmapTexture`.
            "4" => self.debug.entries_mut().toggle_lightmap_texture(),
            // `keyDebugSwitchTranslucencyMode`.
            "x" => action = self.toggle_improved_transparency(ui),
            "g" => {
                let on = self.debug.entries_mut().toggle_status(Entry::ChunkBorders);
                let key = on_off(
                    on,
                    "debug.chunk_boundaries.on",
                    "debug.chunk_boundaries.off",
                );
                feedback(self, key);
            }
            // `keyDebugFocusPause`.
            "p" => {
                let on = !ui.config.toggles.on(Toggle::PauseOnLostFocus);
                action = ScreenAction::ChangeConfig(Box::new(move |config| {
                    config.toggles.set(Toggle::PauseOnLostFocus, on);
                }));
                feedback(
                    self,
                    on_off(on, "debug.pause_focus.on", "debug.pause_focus.off"),
                );
            }
            // `keyDebugReloadResourcePacks`.
            "t" => {
                feedback(self, "debug.reload_resourcepacks.message");
                action = ScreenAction::ReloadResources;
            }
            // `keyDebugDumpVersion`: `VersionCommand.dumpVersion`.
            "v" => {
                feedback(self, "debug.version.header");
                for line in version_lines(ui.lang) {
                    self.show_client_message(StyledText::plain(&line), ui.font);
                }
            }
            "h" => {
                let on = !item_slot::advanced_tooltips();
                item_slot::set_advanced_tooltips(on);
                feedback(
                    self,
                    on_off(
                        on,
                        "debug.advanced_tooltips.on",
                        "debug.advanced_tooltips.off",
                    ),
                );
            }
            // `copyRecreateCommand`: an operator gets the server's NBT,
            // unless Shift asks for the client's (which Melon lacks).
            "i" if self.can_switch_game_mode() && !melon_gui::input_state::shift_down() => {
                self.query_inspected();
            }
            "i" => {
                if let Some((command, message)) = self.inspect_command() {
                    action = ScreenAction::Clipboard(command);
                    feedback(self, message);
                }
            }
            "n" if self.overlay.is_none() => {
                if !self.can_switch_game_mode() {
                    feedback(self, "debug.creative_spectator.error");
                } else if self.game_mode.current.is_spectator() {
                    let back = self.game_mode.previous.unwrap_or(GameMode::Creative);
                    self.joined.session.send_change_game_mode(back);
                } else {
                    self.joined
                        .session
                        .send_change_game_mode(GameMode::Spectator);
                }
            }
            _ => return None,
        }
        Some(action)
    }

    /// Keeps what F3 and its combos switched on for the next run.
    fn save_debug_settings(&self) {
        self.debug_view.save(self.debug.visible());
    }

    /// A number key while playing.
    pub(super) fn hotbar_key(&mut self, index: u8, ui: &WorldContext) {
        let mode = self.game_mode.current;
        if mode.is_spectator() {
            let targets = self.teleport_targets();
            let action = self.spectator_menu.select_slot(usize::from(index), targets);
            self.spectator_action(&action);
            return;
        }
        let (load, save) = (
            self.keys.flags.on(KeyFlag::LoadHotbar),
            self.keys.flags.on(KeyFlag::SaveHotbar),
        );
        if mode == GameMode::Creative && (load || save) {
            let index = usize::from(index);
            if load {
                let items = self.hotbars.hotbars[index].clone();
                for (i, stack) in items.into_iter().enumerate() {
                    let slot = HOTBAR_SLOTS.start + i;
                    self.inventory.slots_mut()[slot] = stack.clone().into();
                    self.joined
                        .session
                        .send_creative_slot(slot.wrapping_as::<i16>(), &stack);
                }
            } else {
                let items = std::array::from_fn(|i| ItemStack::clone(self.inventory.hotbar(i)));
                self.hotbars.store(index, items);
                let message = ui
                    .lang
                    .format("inventory.hotbarSaved", &["X", &(index + 1).to_string()]);
                self.hud.set_overlay_message(StyledText::plain(&message));
            }
            return;
        }
        self.select_hotbar(index);
    }
}

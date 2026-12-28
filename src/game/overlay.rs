//! The open in-world overlay (inventory, creative inventory, chat, game mode switcher...).

use super::InWorld;
use crate::game::ModHooks;
use crate::game::controls::WorldContext;
use melon_assets::i18n::Lang;
use melon_audio::SoundInstance;
use melon_gui::overlay::chat::input::ChatInput;
use melon_gui::overlay::creative::{CreativeOverlay, has_permissions};
use melon_gui::overlay::game_mode_switcher::GameModeSwitcher;
use melon_gui::overlay::inventory::InventoryOverlay;
use melon_gui::overlay::recipe_book::RecipeAction;
use melon_gui::overlay::{ChatExit, Overlay, OverlayAction, OverlayContext, OverlayKind};
use melon_gui::screen::ScreenAction;
use melon_net::play::chat::command_suggestions::Known;
use melon_net::play::game::PlayerCommand;
use melon_settings::input::InputBind;
use melon_settings::options::ChatToggle;
use melon_world::pick::Hit;

/// Where a controller's keyboard types in a world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadText {
    Chat,
    /// An overlay's text field: where it is on screen, and whether it completes
    /// commands.
    Field {
        rect: melon_gui::widgets::Rect,
        completes: bool,
    },
}

/// What a controller's button hints are about in a world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadScene {
    /// An inventory's slots, with a stack carried or not.
    Inventory { carried: bool },
    /// Playing, the HUD showing.
    Playing,
    /// The chat, a module's panel, the HUD hidden: no hints.
    Other,
}

/// The menus the server opens and what the overlays keep of them.
#[derive(Default)]
pub(super) struct Menus {
    /// Server-opened menu (`OPEN_SCREEN`).
    pub(super) open_container: Option<melon_world::inventory::OpenContainer>,
    /// Open the container overlay on the next tick, once `WorldContext` exists.
    pub(super) pending_container_overlay: bool,
    /// Close the container/inventory overlay on the next tick without telling
    /// the server.
    pub(super) pending_container_close: bool,
    /// The command block just clicked, until its edit screen opens.
    pub(super) clicked_command: Option<super::command_blocks::Clicked>,
    /// The structure or jigsaw block just clicked, until its edit screen opens.
    pub(super) clicked_operator: Option<[i32; 3]>,
    /// The ghost items of the open menu: a recipe the server asked for, or a client mod's.
    pub(super) ghost_recipe: Option<(i32, melon_gui::overlay::recipe_book::Ghost)>,
    /// The creative inventory's last tab, to reopen on.
    pub(super) creative_tab: usize,
    /// The carried stack gliding to the focus while the keys lead.
    pub(super) carried_anim: melon_gui::nav::CarriedAnim,
}

impl InWorld {
    pub fn overlay_open(&self) -> bool {
        self.overlay.is_some()
    }

    /// Whether the open overlay stops a singleplayer world (`isPauseScreen`).
    pub fn overlay_pauses(&self) -> bool {
        self.overlay
            .as_ref()
            .is_some_and(|overlay| overlay.pauses())
    }

    /// The OS cursor the open overlay asks for.
    pub fn overlay_cursor(&self) -> Option<melon_gui::screen::CursorKind> {
        self.overlay.as_ref().map(|overlay| overlay.cursor())
    }

    /// Whether a controller's inventory buttons work now (slots are open, no module's
    /// panel over them), and if so whether a stack is carried.
    pub fn pad_inventory(&self) -> Option<bool> {
        let slots = match self.overlay_kind()? {
            OverlayKind::Inventory | OverlayKind::Creative | OverlayKind::Container => true,
            OverlayKind::Chat | OverlayKind::Switcher | OverlayKind::CommandBlock => false,
        };
        (slots && !self.mods_modal()).then(|| !self.inventory.carried().is_empty())
    }

    /// What a controller's keyboard would type into: a module's panel's field that
    /// has the keys (where the pointer clicked it), the chat, or the open
    /// inventory's text field with the pointer on it.
    pub fn pad_text(&self) -> Option<PadText> {
        if self.mods_typing() {
            let (x, y) = self.keys.mouse;
            return Some(PadText::Field {
                rect: melon_gui::widgets::Rect::new(x, y, 0.0, 0.0),
                completes: false,
            });
        }
        let overlay = self.overlay.as_ref().filter(|_| !self.mods_modal())?;
        if overlay.kind() == OverlayKind::Chat {
            return Some(PadText::Chat);
        }
        let (x, y) = self.keys.mouse;
        overlay
            .text_field()
            .filter(|field| field.contains(x, y))
            .map(|rect| PadText::Field {
                rect,
                completes: overlay.completes(),
            })
    }

    /// Whether a text field of the open overlay or of a module's panel has the keys.
    pub fn overlay_typing(&self) -> bool {
        self.mods_typing()
            || self
                .overlay
                .as_ref()
                .is_some_and(|overlay| overlay.typing())
    }

    /// What a controller's hints are about now.
    pub fn pad_scene(&self) -> PadScene {
        match self.pad_inventory() {
            Some(carried) => PadScene::Inventory { carried },
            None if self.overlay.is_none() && !self.toasts_hidden() => PadScene::Playing,
            None => PadScene::Other,
        }
    }

    /// Which overlay is open, if any.
    pub(super) fn overlay_kind(&self) -> Option<OverlayKind> {
        self.overlay.as_ref().map(|overlay| overlay.kind())
    }

    /// Runs `f` on the open overlay with what it may read and change of the world.
    pub(super) fn with_overlay<R>(
        &mut self,
        ui: &WorldContext,
        f: impl FnOnce(&mut dyn Overlay, &mut OverlayContext) -> R,
    ) -> Option<R> {
        let overlay = self.overlay.as_deref_mut()?;
        let (players, scoreboard, entities) = (&self.players, &self.scoreboard, &self.entities);
        let (levels, hit) = (&self.joined.session.info.levels, self.hit_result);
        let (shift, control) = self.keys.nav_modifiers.unwrap_or_else(|| {
            (
                melon_gui::input_state::shift_down(),
                melon_gui::input_state::control_down(),
            )
        });
        // `ClientSuggestionProvider`: the names, teams and levels, and what the player looks at.
        let known = || Known {
            players: players.values().map(|p| p.name.clone()).collect(),
            custom: Vec::new(),
            teams: scoreboard.team_names().map(str::to_owned).collect(),
            levels: levels.clone(),
            selected_entity: match hit {
                Some(Hit::Entity(entity)) => entities.get(entity.id).map(|e| e.uuid.to_string()),
                _ => None,
            },
            target_block: match hit {
                Some(Hit::Block(block)) => Some((block.pos, block.location.to_array())),
                _ => None,
            },
        };
        let mut ctx = OverlayContext {
            inventory: &mut self.inventory,
            container: self.menus.open_container.as_mut(),
            chat: &mut self.chat,
            recipes: &mut self.recipes,
            recipe_sets: &self.recipe_sets,
            hotbars: &self.hotbars,
            commands: &self.commands,
            registries: &self.registries,
            permission_level: self.permission_level,
            known: &known,
            creative_tab: &mut self.menus.creative_tab,
            game_mode: self.game_mode.current,
            experience_level: self.status.experience_level,
            asleep: self.player.bed().is_some(),
            lang: ui.lang,
            font: ui.font,
            chat_settings: &ui.config.chat,
            config: ui.config,
            size: ui.size,
            // Held keys, not the sneak and sprint binds (`hasShiftDown`), or what a
            // click of the keys' means.
            shift,
            control,
        };
        Some(f(overlay, &mut ctx))
    }

    /// A controller's button in the open overlay as the key it stands for (an arrow,
    /// Tab, Enter, the drop key): `down` or let go, with Shift and Control as the
    /// button means them, not as held on the keyboard.
    pub fn overlay_pad_key(
        &mut self,
        bind: &InputBind,
        down: bool,
        modifiers: (bool, bool),
        ui: &WorldContext,
    ) -> ScreenAction {
        if let Some(action) = self.nav_key(bind, down, modifiers, true, ui) {
            return action;
        }
        if !down {
            return ScreenAction::None;
        }
        self.keys.nav_modifiers = Some(modifiers);
        let actions = self.with_overlay(ui, |overlay, ctx| overlay.key(Some(bind), &[], ctx));
        self.keys.nav_modifiers = None;
        actions.map_or(ScreenAction::None, |actions| {
            self.apply_overlay_actions(actions, ui)
        })
    }

    /// Opens `overlay`.
    pub(super) fn open_overlay(&mut self, overlay: Box<dyn Overlay>, ui: &WorldContext) {
        let recenter = self.overlay.is_none();
        self.open_overlay_with(overlay, recenter, ui);
    }

    /// Opens `overlay`, the mouse at the centre if `recenter`.
    pub(super) fn open_overlay_with(
        &mut self,
        overlay: Box<dyn Overlay>,
        recenter: bool,
        ui: &WorldContext,
    ) {
        self.keys.clear_clicks();
        self.abort_destroy();
        self.overlay = Some(overlay);
        if recenter {
            self.keys.mouse = (ui.size.0 / 2.0, ui.size.1 / 2.0);
        }
        self.nav.reset();
        self.nav.mouse_moved(self.keys.mouse);
        let (x, y) = self.keys.mouse;
        self.with_overlay(ui, |overlay, ctx| {
            overlay.opened(ctx);
            overlay.mouse_moved(x, y, false, ctx);
        });
    }

    /// Closes whatever overlay is open, as if something else interrupted it.
    pub fn close_overlay(&mut self, ui: &WorldContext) {
        self.close_overlay_with(ChatExit::Interrupted, ui);
    }

    pub(super) fn close_overlay_with(&mut self, exit: ChatExit, ui: &WorldContext) {
        self.finish_overlay(exit, ui, true);
    }

    /// Drops the overlay. `notify_server` is `AbstractContainerScreen.onClose`
    pub(super) fn finish_overlay(
        &mut self,
        exit: ChatExit,
        ui: &WorldContext,
        notify_server: bool,
    ) {
        self.with_overlay(ui, |overlay, ctx| overlay.closed(exit, ctx));
        self.menus.ghost_recipe = None;
        self.nav.reset();
        if let Some(overlay) = self.overlay.take() {
            if notify_server {
                let id = match overlay.kind() {
                    OverlayKind::Inventory | OverlayKind::Creative => Some(0),
                    OverlayKind::Container => {
                        self.menus.open_container.as_ref().map(|menu| menu.id)
                    }
                    OverlayKind::Chat | OverlayKind::Switcher | OverlayKind::CommandBlock => None,
                };
                if let Some(id) = id {
                    self.joined.session.send_container_close(id);
                }
            }
            if overlay.kind() == OverlayKind::Container {
                self.menus.open_container = None;
            }
        }
    }

    /// Escape over an overlay.
    pub fn escape(&mut self, ui: &WorldContext) -> bool {
        if self.mods_escape() {
            return true;
        }
        let Some(action) = self.overlay.as_mut().map(|overlay| overlay.escape()) else {
            return false;
        };
        self.apply_overlay_action(action, ui);
        true
    }

    pub fn resize_overlay(&mut self, width: f32, height: f32) {
        if let Some(overlay) = &mut self.overlay {
            overlay.resize(width, height);
        }
    }

    pub fn refresh_lang(&mut self, lang: &Lang) {
        melon_gui::item_index::rebuild(lang);
        if let Some(overlay) = &mut self.overlay {
            overlay.refresh_lang(lang);
        }
        self.entities.rename_all();
        self.entities.resolve_names(&|name| {
            melon_gui::text::StyledText::from_component(name, lang).to_plain()
        });
    }

    /// `keyInventory`.
    pub(super) fn open_inventory(&mut self, ui: &WorldContext) {
        let mode = self.game_mode.current;
        if mode.is_spectator() {
            return;
        }
        self.tutorial_open_inventory();
        let overlay: Box<dyn Overlay> = if mode.has_infinite_materials() {
            Box::new(self.creative_overlay(ui))
        } else {
            Box::new(InventoryOverlay::new(ui.lang, ui.size.0, ui.size.1))
        };
        self.open_overlay(overlay, ui);
    }

    pub(super) fn creative_overlay(&self, ui: &WorldContext) -> CreativeOverlay {
        CreativeOverlay::new(
            ui.size,
            &self.hotbars,
            self.menus.creative_tab,
            has_permissions(ui.config, self.permission_level),
        )
    }

    /// `Gui.openChatScreen`: a restorable draft, or the prefix.
    pub(super) fn open_chat(&mut self, command: bool, ui: &WorldContext) {
        self.open_chat_screen(ChatInput::new, command, ui);
    }

    /// `Gui.tick`'s `InBedChatScreen`.
    pub(super) fn open_in_bed_chat(&mut self, ui: &WorldContext) {
        self.open_chat_screen(ChatInput::in_bed, false, ui);
    }

    /// `ChatComponent.createScreen`: `make` gets the text, whether it is a draft, and the
    /// history's length.
    fn open_chat_screen(
        &mut self,
        make: fn(&str, bool, usize) -> ChatInput,
        command: bool,
        ui: &WorldContext,
    ) {
        let draft = self
            .chat
            .draft
            .take()
            .filter(|draft| !command || draft.starts_with('/'));
        let history = self.chat.history.len();
        let screen = match draft {
            Some(draft) => make(&draft, true, history),
            None => make(if command { "/" } else { "" }, false, history),
        };
        self.open_overlay(Box::new(screen), ui);
    }

    /// F3+F4: opens the game mode switcher.
    pub(super) fn open_switcher(&mut self, ui: &WorldContext) {
        self.open_overlay(Box::new(GameModeSwitcher::new(self.game_mode)), ui);
    }

    /// Does what the overlay asked for. What the app has to do on top.
    pub(super) fn apply_overlay_action(
        &mut self,
        action: OverlayAction,
        ui: &WorldContext,
    ) -> ScreenAction {
        match action {
            OverlayAction::None => {}
            OverlayAction::Close(exit) => self.close_overlay_with(exit, ui),
            OverlayAction::Clicks { container, clicks } => {
                for click in clicks {
                    self.click_menu(container, click.slot_id, click.button, click.kind);
                }
            }
            OverlayAction::Sequence(actions) => return self.apply_overlay_actions(actions, ui),
            OverlayAction::MenuButton { container, button } => {
                self.joined.session.send_container_button(container, button);
            }
            OverlayAction::Recipe(action) => self.apply_recipe_action(action),
            OverlayAction::Sound(event) => self.audio.push(SoundInstance::for_ui(event)),
            OverlayAction::RenameItem(name) => self.joined.session.send_rename_item(&name),
            OverlayAction::SelectTrade(index) => self.joined.session.send_select_trade(index),
            OverlayAction::SetBeacon { primary, secondary } => {
                self.joined.session.send_set_beacon(primary, secondary);
            }
            OverlayAction::SetCommand(edit) => self.set_command(&edit),
            OverlayAction::CreativeSlots(sets) => {
                for (slot, stack) in sets {
                    self.joined.session.send_creative_slot(slot, &stack);
                }
            }
            OverlayAction::LeaveBed => {
                self.joined
                    .session
                    .send_player_command(PlayerCommand::StopSleeping);
            }
            OverlayAction::Send { message, close } => {
                if close {
                    self.close_overlay_with(ChatExit::Done, ui);
                }
                self.send_chat(&message, ui);
            }
            OverlayAction::RequestSuggestions { transaction, text } => {
                self.joined
                    .session
                    .send_command_suggestion(transaction, &text);
            }
            OverlayAction::RunCommand(command) => return self.run_command(&command, ui.lang),
            OverlayAction::OpenUrl(url) => {
                return if ui.config.chat.toggles.on(ChatToggle::LinksPrompt) {
                    ScreenAction::open(melon_gui::screens::menu::confirm_link::confirm_link_screen(
                        url,
                    ))
                } else {
                    ScreenAction::OpenUrl(url)
                };
            }
            OverlayAction::OpenFile(path) => return ScreenAction::OpenUrl(path),
            OverlayAction::Restrictions => {
                return ScreenAction::open(
                    melon_gui::screens::ingame::restrictions::RestrictionsScreen::new(
                        melon_gui::overlay::chat::abilities::ChatAbilities::current(
                            ui.config.chat.visibility,
                        ),
                    ),
                );
            }
            OverlayAction::Dialog(click) => {
                return ScreenAction::Dialog(melon_gui::screens::dialog::DialogRequest::Run {
                    click: Some(click),
                    then: melon_net::dialog::AfterAction::None,
                });
            }
            OverlayAction::Copy(text) => return ScreenAction::Copy(text),
            OverlayAction::SwitchGameMode(mode) => {
                self.close_overlay_with(ChatExit::Interrupted, ui);
                self.switch_game_mode(mode);
            }
        }
        ScreenAction::None
    }

    /// What the recipe book asked for.
    fn apply_recipe_action(&mut self, action: RecipeAction) {
        match action {
            RecipeAction::Place {
                container,
                recipe,
                max,
            } => {
                self.menus.ghost_recipe = None;
                self.joined
                    .session
                    .send_place_recipe(container, recipe, max);
            }
            RecipeAction::Settings {
                book,
                open,
                filtering,
            } => self
                .joined
                .session
                .send_recipe_book_settings(book, open, filtering),
            RecipeAction::Seen(recipe) => self.joined.session.send_recipe_seen(recipe),
            RecipeAction::ClearGhost => self.menus.ghost_recipe = None,
            RecipeAction::ShowGhost { container, display } => {
                self.menus.ghost_recipe = Some((
                    container,
                    melon_gui::overlay::recipe_book::Ghost::Recipe(display),
                ));
            }
        }
    }

    /// Several actions in order; the first one the app has to act on wins.
    pub(super) fn apply_overlay_actions(
        &mut self,
        actions: Vec<OverlayAction>,
        ui: &WorldContext,
    ) -> ScreenAction {
        for action in actions {
            match self.apply_overlay_action(action, ui) {
                ScreenAction::None => {}
                other => return other,
            }
        }
        ScreenAction::None
    }
}

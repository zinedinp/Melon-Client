//! What opens over a world and keeps it running.

pub mod chat;
pub mod command_block;
mod command_line;
pub mod container;
pub mod container_input;
pub mod creative;
pub mod game_mode_switcher;
pub mod inventory;
pub mod menu_layout;
pub mod menus;
pub mod recipe_book;
pub mod spectator_menu;
pub mod widgets;

use pumpkin_data::item_stack::ItemStack;

use crate::hud::item_slot::ItemPainter;
use crate::nav::{Direction, Node};
use crate::screen::{CursorKind, TextEvent};
use crate::text::font::Font;
use chat::Chat;
use container::ContainerTextures;
use container_input::{MouseButtonKind, SlotClick};
use creative::CreativeTextures;
use game_mode_switcher::SwitcherTextures;
use inventory::InventoryTextures;
use melon_assets::i18n::Lang;
use melon_base::gfx::quad::DrawList;
use melon_net::play::chat::Suggestions;
use melon_net::play::chat::commands::CommandTree;
use melon_settings::input::InputBind;
use melon_settings::options::{ChatSettings, Config};
use melon_world::command_block::{CommandBlock, Options};
use melon_world::game_mode::GameMode;
use melon_world::hotbars::Hotbars;
use melon_world::inventory::{Inventory, OpenContainer};

/// Which overlay it is, for what the world treats differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    Inventory,
    Creative,
    Chat,
    Switcher,
    /// A server-opened menu (`OPEN_SCREEN`).
    Container,
    /// A command block's edit screen.
    CommandBlock,
}

/// `ChatScreen.ExitReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatExit {
    /// Escape: kept only with "Save Chat Drafts" on.
    Intentional,
    /// Interrupted by something else (death): kept.
    Interrupted,
    /// Sent: gone.
    Done,
}

/// What the keys can focus in an overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverlayNode {
    /// A menu slot.
    Slot(usize),
    /// The `n`th of what the menu's screen adds ([`menus::MenuScreen::nav_nodes`]).
    Widget(usize),
    /// The `n`th part of the recipe book beside the menu.
    Book(usize),
}

/// A menu's nodes on screen: `slots` slots of `layout` and its screen's `widgets`,
/// both relative to the panel.
pub(crate) fn menu_nodes(
    layout: &menu_layout::MenuLayout,
    slots: usize,
    widgets: Vec<Node<()>>,
) -> Vec<Node<OverlayNode>> {
    let (left, top) = (layout.left(), layout.top());
    let place = |rect: crate::widgets::Rect| {
        crate::widgets::Rect::new(left + rect.x, top + rect.y, rect.w, rect.h)
    };
    layout
        .nav_nodes(slots)
        .map(|node| Node {
            id: OverlayNode::Slot(node.id),
            rect: place(node.rect),
            group: node.group,
            enabled: node.enabled,
        })
        .chain(widgets.into_iter().enumerate().map(|(index, node)| Node {
            id: OverlayNode::Widget(index),
            rect: place(node.rect),
            group: node.group,
            enabled: node.enabled,
        }))
        .collect()
}

/// What an overlay asks the world to do.
pub enum OverlayAction {
    None,
    /// A chat link's `show_dialog` or `custom`: for the app's dialogs.
    Dialog(melon_net::dialog::DialogClick),
    /// Close the overlay.
    Close(ChatExit),
    /// Inventory clicks.
    Clicks {
        container: i32,
        clicks: Vec<SlotClick>,
    },
    /// Several actions, in order.
    Sequence(Vec<OverlayAction>),
    /// A button of the open menu (a stonecutter recipe, a loom pattern...).
    MenuButton {
        container: i32,
        button: i32,
    },
    /// The anvil's name field changed.
    RenameItem(String),
    /// The villager's offer to trade, by index.
    SelectTrade(usize),
    /// The beacon's chosen effects, by `MobEffect` registry id.
    SetBeacon {
        primary: Option<i32>,
        secondary: Option<i32>,
    },
    /// A command block edit screen's Done.
    SetCommand(command_block::CommandEdit),
    /// Creative inventory slots the client set (`ServerboundSetCreativeModeSlotPacket`).
    CreativeSlots(Vec<(i16, ItemStack)>),
    /// Send this chat message or `/command`, and close unless the chat stays open.
    Send {
        message: String,
        close: bool,
    },
    /// `InBedChatScreen.sendWakeUp`.
    LeaveBed,
    /// Ask the server for completions of this text.
    RequestSuggestions {
        transaction: i32,
        text: String,
    },
    /// Run a command from a clicked text.
    RunCommand(String),
    /// A link was clicked.
    OpenUrl(String),
    /// The chat's restricted prompt: `RestrictionsScreen` over the chat.
    Restrictions,
    /// A file of the client's own was clicked: opened at once, as
    /// `ClickEvent.OpenFile` is (`Util.getPlatform().openFile`).
    OpenFile(String),
    Copy(String),
    /// Close and switch to this game mode.
    SwitchGameMode(GameMode),
    /// A sound of the GUI (`SimpleSoundInstance.forUI`), by event name.
    Sound(&'static str),
    /// The recipe book: place a recipe, a setting changed, a recipe seen.
    Recipe(recipe_book::RecipeAction),
}

/// The sound of any button (`AbstractButton.playDownSound`).
pub const CLICK: &str = "ui.button.click";

impl OverlayAction {
    /// This action after the sound `event`.
    pub(crate) fn with_sound(self, event: &'static str) -> Self {
        Self::Sequence(vec![Self::Sound(event), self])
    }
}

/// What an overlay may read and change of the world it covers.
pub struct OverlayContext<'a> {
    pub inventory: &'a mut Inventory,
    pub container: Option<&'a mut OpenContainer>,
    pub chat: &'a mut Chat,
    /// The recipe book the server filled.
    pub recipes: &'a mut melon_world::recipes::RecipeBook,
    /// What the server's machines accept and the stonecutter cuts.
    pub recipe_sets: &'a melon_world::recipes::RecipeSets,
    pub hotbars: &'a Hotbars,
    pub commands: &'a CommandTree,
    /// The registries' ids, for completing command arguments.
    pub registries: &'a melon_net::play::chat::command_suggestions::Registries,
    /// `EntityEvent.PERMISSION_LEVEL_*`: whether `@` selectors complete.
    pub permission_level: u8,
    /// What the world adds to completing chat; only gathered when asked.
    pub known: &'a dyn Fn() -> melon_net::play::chat::command_suggestions::Known,
    /// `CreativeModeInventoryScreen.selectedTab`, static in vanilla.
    pub creative_tab: &'a mut usize,
    pub game_mode: GameMode,
    /// The player's experience level, which the anvil and the enchanting table show.
    pub experience_level: i32,
    /// The player sleeps in a bed.
    pub asleep: bool,
    pub lang: &'a Lang,
    pub font: &'a Font,
    pub chat_settings: &'a ChatSettings,
    pub config: &'a Config,
    /// The GUI's size in GUI pixels.
    pub size: (f32, f32),
    /// Shift and Control as held (`hasShiftDown`, `hasControlDown`).
    pub shift: bool,
    pub control: bool,
}

/// The sprites the overlays draw with.
#[derive(Clone, Copy)]
pub struct OverlayTextures<'a> {
    pub inventory: &'a InventoryTextures,
    pub creative: &'a CreativeTextures,
    pub switcher: &'a SwitcherTextures,
    pub container: &'a ContainerTextures,
    pub chat: &'a chat::sprites::ChatTextures,
    pub widgets: &'a widgets::WidgetTextures,
}

/// What an overlay draws with and shows.
pub struct OverlayDraw<'a> {
    pub draw_list: &'a mut DrawList,
    pub textures: OverlayTextures<'a>,
    pub painter: ItemPainter<'a>,
    pub inventory: &'a Inventory,
    pub container: Option<&'a OpenContainer>,
    pub chat: &'a Chat,
    pub chat_settings: &'a ChatSettings,
    pub lang: &'a Lang,
    pub size: (f32, f32),
    pub recipes: &'a melon_world::recipes::RecipeBook,
    pub recipe_sets: &'a melon_world::recipes::RecipeSets,
    /// The recipe the server asked the menu to show as ghost items.
    pub ghost: Option<&'a (i32, recipe_book::Ghost)>,
    /// The player's experience level and whether materials are free (creative).
    pub experience_level: i32,
    pub infinite_materials: bool,
    /// The texture of the entity the overlay asked to show.
    pub entity_preview: Option<melon_base::gfx::TextureId>,
    /// The carried stack's top left while the keys lead (`extractCarriedItem`'s
    /// keyboard branch); `None`: at the mouse.
    pub carried_at: Option<(f32, f32)>,
    /// The pointer is at the keys' or a controller's focus, not the mouse's.
    pub keys_lead: bool,
}

/// A screen over the running world (vanilla's in-game `Screen`s that don't pause it).
pub trait Overlay {
    fn kind(&self) -> OverlayKind;

    /// What carries the command it edits, for a command block's edit screen.
    fn command_holder(&self) -> Option<command_block::CommandHolder> {
        None
    }

    /// `Screen.isPauseScreen`: a singleplayer world stands still behind it.
    fn pauses(&self) -> bool {
        false
    }

    /// It just opened (`Screen.init`).
    fn opened(&mut self, _ctx: &mut OverlayContext) {}

    /// The GUI was resized.
    fn resize(&mut self, _width: f32, _height: f32) {}

    /// The language changed.
    fn refresh_lang(&mut self, _lang: &Lang) {}

    /// The mouse moved to `(x, y)`, `dragging` with a button held.
    fn mouse_moved(&mut self, x: f32, y: f32, dragging: bool, ctx: &mut OverlayContext);

    fn mouse_button(
        &mut self,
        _button: MouseButtonKind,
        _pressed: bool,
        _ctx: &mut OverlayContext,
    ) -> OverlayAction {
        OverlayAction::None
    }

    /// The wheel, `lines` up.
    fn scroll(&mut self, _lines: f32, _ctx: &mut OverlayContext) {}

    /// A key went down.
    fn key(
        &mut self,
        _bind: Option<&InputBind>,
        _text: &[TextEvent],
        _ctx: &mut OverlayContext,
    ) -> Vec<OverlayAction> {
        Vec::new()
    }

    /// What the keys and a controller can focus, on screen (26.4's slot navigation,
    /// [`crate::nav`]): the game puts the pointer on the focus and clicks there with
    /// Enter, so the overlay needs nothing else for it.
    fn nav_nodes(
        &self,
        _inventory: &Inventory,
        _container: Option<&OpenContainer>,
    ) -> Vec<Node<OverlayNode>> {
        Vec::new()
    }

    /// An arrow `dir` from `node`: `true` when the overlay scrolled a list instead,
    /// the focus staying where it is.
    fn nav_scroll(&mut self, _node: OverlayNode, _dir: Direction, _ctx: &OverlayContext) -> bool {
        false
    }

    /// A client tick passed.
    fn tick(&mut self, _ctx: &mut OverlayContext) -> Vec<OverlayAction> {
        Vec::new()
    }

    /// Escape: closes the overlay, unless it has something of its own to close.
    fn escape(&mut self) -> OverlayAction {
        OverlayAction::Close(ChatExit::Intentional)
    }

    /// It is closing, for `exit`: hand back what it held.
    fn closed(&mut self, _exit: ChatExit, _ctx: &mut OverlayContext) {}

    /// F3+F4 while it is open (the game mode switcher picks the next mode).
    fn cycle_game_mode(&mut self) {}

    /// F3 let go: the game mode to switch to, if this overlay chooses one.
    fn released_debug_key(&self) -> Option<GameMode> {
        None
    }

    /// Command completions the server sent.
    fn receive_suggestions(&mut self, _suggestions: Suggestions, _lang: &Lang) {}

    /// What the command block it edits holds and how it runs `now`, from the server.
    fn receive_command_block(&mut self, _block: &CommandBlock, _now: Options, _lang: &Lang) {}

    fn draw(&mut self, ui: &mut OverlayDraw);

    /// Where to show the player turned toward the mouse, if anywhere.
    fn entity_preview(&self) -> Option<crate::entity_preview::EntityPreview> {
        None
    }

    /// `[left, top, right, bottom]` of the menu and its recipe book, for
    /// the panels beside it.
    fn menu_rect(&self) -> Option<[f32; 4]> {
        None
    }

    /// The stack under the mouse, for R, U and A.
    fn hovered_stack(
        &self,
        _inventory: &Inventory,
        _container: Option<&OpenContainer>,
    ) -> Option<ItemStack> {
        None
    }

    /// A text field of the overlay has the keys.
    fn typing(&self) -> bool {
        false
    }

    /// Tab is its own now, for completing a command, and moves no focus (the
    /// chat keeps all its keys as it is).
    fn takes_tab(&self) -> bool {
        false
    }

    /// Its text field completes commands: Tab lists and takes completions, Up and
    /// Down go through them.
    fn completes(&self) -> bool {
        false
    }

    /// Where the overlay's text field is on screen, if it shows one: the confirm
    /// button on it brings up a controller's keyboard.
    fn text_field(&self) -> Option<crate::widgets::Rect> {
        None
    }

    /// The OS cursor it asks for (`GuiGraphicsExtractor.requestCursor`).
    fn cursor(&self) -> CursorKind {
        CursorKind::Default
    }

    /// Where the panel is, for the list of status effects beside it.
    fn effects_panel(&self) -> Option<crate::hud::effects::EffectsPanel> {
        None
    }

    /// Hands the stacks it shows to `visit`, for baking their icons; stops when `visit` says
    /// so.
    fn visit_stacks(
        &self,
        _inventory: &Inventory,
        _visit: &mut dyn FnMut(&dyn melon_world::item_model::StackKey) -> bool,
    ) -> bool {
        true
    }
}

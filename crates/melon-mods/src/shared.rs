//! What the main thread and the module thread share: snapshots the main
//! thread writes, panels and fields both write, and the actions modules ask
//! for. Every lock is held for a copy only, never across a WASM call.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use melon_assets::i18n::Lang;
use melon_gui::text::widths::WidthTable;
use melon_input::KeyBinds;
use melon_world::recipes::book::RecipeBook;
use pumpkin_data::item_stack::ItemStack;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::bindings::{inventory, menu, panel};

/// Locks `mutex`, taking over a poisoned one.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads `lock`, taking over a poisoned one.
pub(crate) fn read<T: Clone>(lock: &RwLock<T>) -> T {
    lock.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The client's state as modules read it, set by the main thread.
#[derive(Clone)]
pub(crate) struct Snapshot {
    pub menu: Option<menu::MenuInfo>,
    /// What the open menu's slots hold.
    pub menu_slots: Arc<[ItemStack]>,
    /// The 36 main slots, hotbar first.
    pub main: Arc<[ItemStack]>,
    pub mode: inventory::GameMode,
    /// The roots of the server's command tree.
    pub commands: Arc<FxHashSet<String>>,
    /// `None` until the first tick.
    pub lang: Option<Arc<Lang>>,
    pub book: Arc<RecipeBook>,
    pub widths: Arc<WidthTable>,
    /// The key mappings as the controls screen binds them.
    pub binds: Arc<KeyBinds>,
    /// The stack on the mouse in the open menu.
    pub carried: Option<Arc<ItemStack>>,
    /// The game's assets, for the icons' colours; `None` until the first frame.
    pub assets_root: Option<Arc<Path>>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            menu: None,
            menu_slots: Arc::from([]),
            main: Arc::from([]),
            mode: inventory::GameMode::Survival,
            commands: Arc::default(),
            lang: None,
            book: Arc::new(RecipeBook::default()),
            widths: Arc::default(),
            binds: Arc::default(),
            carried: None,
            assets_root: None,
        }
    }
}

/// A text field a module made; the main thread edits it.
pub(crate) struct Field {
    pub owner: usize,
    pub hint: String,
    pub max_length: usize,
    pub value: String,
    pub focused: bool,
    /// ARGB.
    pub color: u32,
    /// Bumped when the module sets the value or focus, for the main thread to follow.
    pub set_by_module: u64,
}

#[derive(Default)]
pub(crate) struct Fields {
    pub next: u32,
    pub by_id: FxHashMap<u32, Field>,
}

/// What modules ask the game to do, checked against their permissions.
#[derive(Clone)]
pub enum Action {
    /// `ServerboundPlaceRecipePacket`.
    PlaceRecipe {
        container: i32,
        recipe: i32,
        max: bool,
    },
    /// Ghost items in the open menu, by slot.
    Ghost {
        container: i32,
        slots: Vec<(usize, Vec<ItemStack>)>,
    },
    /// `ServerboundSetCreativeModeSlotPacket`.
    CreativeSlot { slot: i16, stack: ItemStack },
    /// A stack onto the creative menu's carried one (JEI's `mousePickupItemStack`).
    Carry(ItemStack),
    /// The creative menu's carried stack deleted.
    ClearCarried,
    /// A packet on an agreed mod channel, already encoded: a custom payload.
    Payload { channel: String, data: Vec<u8> },
    /// `/command`, without the slash.
    Command(String),
    /// A UI sound by event id.
    Sound(String),
}

/// A module's panels by layer: beside, then over the menu.
pub(crate) type Layers = [Option<Arc<panel::Content>>; 2];

#[derive(Default)]
pub(crate) struct Shared {
    pub snapshot: RwLock<Snapshot>,
    /// By module; `revision` moves on every change.
    pub panels: Mutex<(Vec<Layers>, u64)>,
    pub fields: Mutex<Fields>,
    pub actions: Mutex<Vec<Action>>,
    /// Stacks whose icons modules asked to make ahead.
    pub warm: Mutex<Vec<ItemStack>>,
    /// Characters a module measured that the width table lacks.
    pub missing_widths: Mutex<FxHashSet<char>>,
    /// Modules that failed, with why, for a toast.
    pub failures: Mutex<Vec<String>>,
    /// The mod whose config screen a module asked for, until the game opens it.
    pub config_request: Mutex<Option<String>>,
    /// The mod channels agreed on with the server; empty outside a world.
    pub channels: RwLock<Arc<[crate::host::channels::Active]>>,
    /// Item icons' main colours, made when first asked for.
    pub colors: Mutex<crate::host::items::colors::Colors>,
}

impl Shared {
    pub(crate) fn snapshot(&self) -> Snapshot {
        read(&self.snapshot)
    }

    /// Replaces `module`'s content on `layer`.
    pub(crate) fn set_panel(&self, module: usize, layer: usize, content: Option<panel::Content>) {
        let mut panels = lock(&self.panels);
        if panels.0.len() <= module {
            panels.0.resize_with(module + 1, Default::default);
        }
        panels.0[module][layer] = content.map(Arc::new);
        panels.1 += 1;
    }
}

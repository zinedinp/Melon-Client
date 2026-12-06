//! [`ClientMods`]: the zip mods' client modules as the game sees them. The
//! game hands it its state each tick and its input as it comes; modules get
//! both as batched events on their own thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use melon_assets::i18n::Lang;
use melon_gui::text::font::Font;
use melon_gui::text::widths::WidthTable;
use melon_world::game_mode::GameMode;
use melon_world::recipes::book::RecipeBook;
use miraculix::cast::Cast;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_mod::config::Values;

use crate::bindings::events::Event;
use crate::bindings::types::{Rect, Size};
use crate::bindings::{inventory, menu};
use crate::panel::draw::{Clocks, EntityRequest, PanelDraw};
use crate::panel::fields::FieldInputs;
use crate::panel::prepared::Prepared;
use crate::panel::{Panels, Shown};
use crate::runtime::state::ModuleSpec;
use crate::runtime::{Job, Worker};
use crate::shared::{Action, Shared, lock};

/// The open menu, as panels beside it see it.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    /// `minecraft:crafting`; `minecraft:inventory` and `minecraft:creative` for the player's own.
    pub kind: String,
    pub title: String,
    /// 0 for the player's inventory.
    pub container: i32,
    pub slot_count: usize,
    /// `[x, y, w, h]` of the menu with its recipe book.
    pub rect: [f32; 4],
    /// The free space left of it.
    pub left: [f32; 4],
    /// The free space right of it, after the effects column.
    pub right: [f32; 4],
    /// A text field of the menu has focus.
    pub typing: bool,
}

/// The game's state for modules, once a tick.
pub struct ClientState<'a> {
    pub menu: Option<Menu>,
    /// The GUI's size in GUI pixels.
    pub size: (f32, f32),
    /// The 36 main slots, hotbar first.
    pub main: &'a [ItemStack],
    /// What the open menu's slots hold, by slot index.
    pub menu_slots: &'a [ItemStack],
    pub mode: GameMode,
    /// Changes when the command tree does; `commands` is asked only then.
    pub commands_key: usize,
    pub commands: &'a dyn Fn() -> Vec<String>,
    pub lang: &'a Lang,
    pub font: &'a Font,
    pub book: &'a RecipeBook,
}

/// What the game last told modules, to send only changes.
#[derive(Default)]
struct Sent {
    menu: Option<Menu>,
    size: (f32, f32),
    catalog: u64,
    book: Option<u64>,
    commands: Option<usize>,
    config: Vec<Option<Values>>,
    /// The main slots last put in the snapshot, as modules see them.
    main: Vec<crate::bindings::stack::ItemStack>,
    /// The same of the open menu's slots.
    menu_slots: Vec<crate::bindings::stack::ItemStack>,
}

pub struct ClientMods {
    pub(crate) shared: Arc<Shared>,
    worker: Option<Worker>,
    specs: Vec<ModuleSpec>,
    /// Events not yet sent, by module.
    pub(crate) pending: Vec<Vec<Event>>,
    pub(crate) panels: Panels,
    pub(crate) fields: FieldInputs,
    pub(crate) mouse: (f32, f32),
    pub(crate) clocks: Clocks,
    pub(crate) shift: bool,
    /// The module whose region a held button went down on, for its release.
    pub(crate) pressed: Option<(usize, crate::panel::input::MouseButton)>,
    sent: Sent,
    widths: Arc<WidthTable>,
    entities: Vec<EntityRequest>,
}

/// The client modules of the mods extracted under `game_dir`.
fn find_modules(game_dir: &Path, extracted: &[PathBuf]) -> Vec<ModuleSpec> {
    let mut specs = Vec::new();
    for dir in extracted {
        let Ok(text) = std::fs::read_to_string(dir.join("melon-mod.toml")) else {
            continue;
        };
        let manifest = match pumpkin_mod::manifest::Manifest::parse(&text) {
            Ok(manifest) => manifest,
            Err(e) => {
                melon_base::warn!("{}: {e}", dir.display());
                continue;
            }
        };
        let id = manifest.info.id.clone();
        for name in &manifest.provides.wasm.client {
            let wasm = dir.join("wasm").join("client").join(format!("{name}.wasm"));
            if !wasm.is_file() {
                melon_base::warn!("Mod {id}: client module {name} is not built ({})", wasm.display());
                continue;
            }
            specs.push(ModuleSpec {
                id: id.clone(),
                name: name.clone(),
                wasm,
                permissions: manifest
                    .info
                    .permissions
                    .iter()
                    .map(|p| p.as_str().to_owned())
                    .collect(),
                data_dir: game_dir.join("config").join(&id),
            });
        }
    }
    specs
}

const fn rect([x, y, width, height]: [f32; 4]) -> Rect {
    Rect { x, y, width, height }
}

fn menu_info(menu: &Menu, (width, height): (f32, f32)) -> menu::MenuInfo {
    menu::MenuInfo {
        kind: menu.kind.clone(),
        title: menu.title.clone(),
        container: menu.container.saturating_as::<u32>(),
        slot_count: menu.slot_count.saturating_as::<u32>(),
        rect: rect(menu.rect),
        screen: Size { width, height },
        left: rect(menu.left),
        right: rect(menu.right),
        typing: menu.typing,
    }
}

const fn game_mode(mode: GameMode) -> inventory::GameMode {
    match mode {
        GameMode::Survival => inventory::GameMode::Survival,
        GameMode::Creative => inventory::GameMode::Creative,
        GameMode::Adventure => inventory::GameMode::Adventure,
        GameMode::Spectator => inventory::GameMode::Spectator,
    }
}

impl ClientMods {
    /// Starts the client modules of the mods extracted under `game_dir`; none
    /// start without any.
    #[must_use]
    pub fn start(game_dir: &Path) -> Self {
        let cache = game_dir.join("mods").join(".cache");
        let extracted = pumpkin_mod::prepare::extracted_mods(&cache);
        let specs = find_modules(game_dir, &extracted);
        let shared = Arc::new(Shared::default());
        let worker = (!specs.is_empty()).then(|| {
            Worker::start(specs.clone(), extracted, cache.join("wasmtime"), shared.clone())
        });
        Self {
            pending: vec![Vec::new(); specs.len()],
            sent: Sent {
                config: vec![None; specs.len()],
                ..Sent::default()
            },
            shared,
            worker,
            specs,
            panels: Panels::default(),
            fields: FieldInputs::default(),
            mouse: (0.0, 0.0),
            clocks: Clocks {
                ticks: 0,
                cycle: 0,
                partial: 0.0,
            },
            shift: false,
            pressed: None,
            widths: Arc::default(),
            entities: Vec::new(),
        }
    }

    /// Whether any client module runs.
    #[must_use]
    pub fn running(&self) -> bool {
        self.worker.is_some()
    }

    /// Whether a panel shows now.
    #[must_use]
    pub fn shown(&self) -> bool {
        !self.panels.is_empty()
    }

    /// Queues `event` for every module.
    pub(crate) fn broadcast(&mut self, event: &Event) {
        for pending in &mut self.pending {
            pending.push(event.clone());
        }
    }

    /// Sends the queued events to the modules' thread.
    pub(crate) fn flush(&mut self) {
        let Some(worker) = &self.worker else { return };
        for (module, pending) in self.pending.iter_mut().enumerate() {
            if !pending.is_empty() {
                worker.send(Job::Handle {
                    module,
                    events: std::mem::take(pending),
                });
            }
        }
    }

    /// Takes the game's state once a tick, and ticks the modules.
    pub fn tick(&mut self, state: &ClientState) {
        if !self.running() {
            return;
        }
        self.update(state);
        self.clocks.ticks = self.clocks.ticks.wrapping_add(1);
        if !self.shift {
            self.clocks.cycle = self.clocks.cycle.wrapping_add(1);
        }
        self.broadcast(&Event::Tick);
        self.flush();
    }

    /// Puts `state` in the snapshot and queues what changed.
    pub fn update(&mut self, state: &ClientState) {
        if !self.running() {
            return;
        }
        let mut events = Vec::new();
        let mut language = false;
        let catalog = melon_gui::item_index::revision();
        let mut snapshot = self.shared.snapshot();
        let mut changed = false;
        if catalog != self.sent.catalog || snapshot.widths.is_empty() {
            self.sent.catalog = catalog;
            snapshot.lang = Some(Arc::new(state.lang.clone()));
            self.widths = Arc::new(WidthTable::of(state.font));
            snapshot.widths = self.widths.clone();
            changed = true;
            language = true;
        }
        let missing: Vec<char> = lock(&self.shared.missing_widths).drain().collect();
        if !missing.is_empty() {
            let mut widths = (*self.widths).clone();
            widths.add(state.font, missing);
            self.widths = Arc::new(widths);
            snapshot.widths = self.widths.clone();
            changed = true;
            language = true;
        }
        if language {
            events.push(Event::Language);
        }
        if self.sent.book != Some(state.book.revision()) {
            let first = self.sent.book.is_none();
            self.sent.book = Some(state.book.revision());
            snapshot.book = Arc::new(state.book.clone());
            changed = true;
            if !first {
                events.push(Event::Recipes);
            }
        }
        if self.sent.commands != Some(state.commands_key) {
            self.sent.commands = Some(state.commands_key);
            snapshot.commands = Arc::new((state.commands)().into_iter().collect());
            changed = true;
        }
        let main: Vec<_> = state.main.iter().map(crate::host::items::stack::to_wit).collect();
        if self.sent.main != main {
            self.sent.main = main;
            snapshot.main = state.main.into();
            changed = true;
        }
        let menu_slots: Vec<_> = state
            .menu_slots
            .iter()
            .map(crate::host::items::stack::to_wit)
            .collect();
        if self.sent.menu_slots != menu_slots {
            self.sent.menu_slots = menu_slots;
            snapshot.menu_slots = state.menu_slots.into();
            changed = true;
        }
        let mode = game_mode(state.mode);
        if snapshot.mode != mode {
            snapshot.mode = mode;
            changed = true;
        }
        if self.sent.menu != state.menu || (state.menu.is_some() && self.sent.size != state.size) {
            snapshot.menu = state.menu.as_ref().map(|m| menu_info(m, state.size));
            changed = true;
            events.push(match &snapshot.menu {
                Some(info) => Event::Menu(info.clone()),
                None => Event::MenuClosed,
            });
            if state.menu.is_none() {
                self.fields.focus(&self.shared, None);
            }
            self.sent.menu.clone_from(&state.menu);
        }
        if self.sent.size != state.size {
            self.sent.size = state.size;
            events.push(Event::Resized(Size {
                width: state.size.0,
                height: state.size.1,
            }));
        }
        if changed {
            *self.shared.snapshot.write().unwrap_or_else(std::sync::PoisonError::into_inner) = snapshot;
        }
        for event in &events {
            self.broadcast(event);
        }
        self.config_events();
    }

    /// `config` for each module whose mod's values changed.
    fn config_events(&mut self) {
        for (module, spec) in self.specs.iter().enumerate() {
            let values = pumpkin_mod::live::values(&spec.id);
            let Some(sent) = self.sent.config.get_mut(module) else {
                continue;
            };
            if *sent != values {
                let first = sent.is_none();
                *sent = values;
                if !first && let Some(pending) = self.pending.get_mut(module) {
                    pending.push(Event::Config);
                }
            }
        }
    }

    /// What modules asked the game to do since the last call.
    #[must_use]
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut *lock(&self.shared.actions))
    }

    /// Stacks whose icons modules asked to make ahead.
    #[must_use]
    pub fn take_warm(&mut self) -> Vec<ItemStack> {
        std::mem::take(&mut *lock(&self.shared.warm))
    }

    /// The mods whose modules failed since the last call.
    #[must_use]
    pub fn take_failures(&mut self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.shared.failures))
    }

    /// Takes up panels and fields modules changed; once a frame, before drawing.
    pub fn refresh(&mut self) {
        if !self.running() {
            return;
        }
        let shared = self.shared.clone();
        {
            let panels = lock(&shared.panels);
            if panels.1 != self.panels.revision {
                let old = std::mem::take(&mut self.panels.shown);
                let mut shown = Vec::new();
                for layer in 0..2 {
                    for (module, layers) in panels.0.iter().enumerate() {
                        let Some(content) = &layers[layer] else { continue };
                        // Unchanged contents keep what was made of them.
                        let panel = old
                            .iter()
                            .find(|s| s.module == module && s.layer == layer && Arc::ptr_eq(&s.source, content))
                            .map_or_else(|| Arc::new(Prepared::new(content)), |s| s.panel.clone());
                        shown.push(Shown {
                            module,
                            layer,
                            panel,
                            source: content.clone(),
                        });
                    }
                }
                self.panels.shown = shown;
                self.panels.revision = panels.1;
            }
        }
        self.fields.sync(&shared);
    }

    /// The sprite and texture ids panels draw, for [`crate::panel::textures::PanelTextures::prepare`].
    pub fn texture_ids(&self) -> impl Iterator<Item = &str> {
        self.panels
            .shown
            .iter()
            .flat_map(|s| s.panel.texture_ids())
            .chain(crate::panel::draw::FIELD_SPRITES)
    }

    /// Hands the stacks panels show to `visit`, for baking their icons;
    /// `false` when `visit` asked to stop.
    pub fn visit_stacks(&self, visit: &mut dyn FnMut(&dyn melon_world::item_model::StackKey) -> bool) -> bool {
        use crate::panel::prepared::{Op, cycled};
        for shown in &self.panels.shown {
            for op in &shown.panel.ops {
                let stack = match op {
                    Op::Item { stack, .. } => Some(stack),
                    Op::Cycle { stacks, period, .. } => cycled(stacks, *period, self.clocks.cycle),
                    _ => None,
                };
                if let Some(stack) = stack.filter(|s| !s.is_empty())
                    && !visit(stack)
                {
                    return false;
                }
            }
        }
        true
    }

    /// Draws every panel, beside the menu first; the tooltip under the
    /// mouse goes last, over them all. `partial` is the tick's progress.
    pub fn draw(&mut self, d: &mut PanelDraw, partial: f32) {
        self.entities.clear();
        if self.panels.is_empty() {
            return;
        }
        self.clocks.partial = partial;
        let mut drawn = crate::panel::draw::Drawn::default();
        for shown in &self.panels.shown {
            crate::panel::draw::draw(d, &shown.panel, (self.mouse, self.clocks, &self.fields), &mut drawn);
        }
        self.entities = drawn.entities;
        if let Some(lines) = drawn.tooltip {
            d.painter.tooltip_lines(d.list, &lines, self.mouse, d.size);
        }
    }

    /// The mouse in GUI pixels.
    #[must_use]
    pub const fn mouse(&self) -> (f32, f32) {
        self.mouse
    }

    /// The entities panels showed in the last frame, for the entity preview.
    #[must_use]
    pub fn entities(&self) -> &[EntityRequest] {
        &self.entities
    }
}

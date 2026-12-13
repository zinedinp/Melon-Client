//! `RealmsSlotOptionsScreen`: the active world's name, difficulty, game mode, Force Game Mode
//! and spawn protection, saved through the configure screen (`saveSlotSettings`).

use melon_services::realms::dto::{RealmsSlot, RealmsWorldOptions, WorldType};
use miraculix::cast::Cast;

use super::super::common::Inbox;
use super::super::common::screen::{COLOR_LIGHT_GRAY, COLOR_RED, rgb};
use super::super::common::text::RealmsText;
use super::model::Message;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::options::{on_off_label, value_label};
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, SPACING};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::slider::Slider;
use crate::widgets::{Ui, Widget};

/// `RealmsSlotOptionsScreen.DIFFICULTIES` (`Difficulty.getDisplayName`), indexed by id.
pub const DIFFICULTIES: [&str; 4] = [
    "options.difficulty.peaceful",
    "options.difficulty.easy",
    "options.difficulty.normal",
    "options.difficulty.hard",
];
/// `DEFAULT_DIFFICULTY`.
pub const DEFAULT_DIFFICULTY: usize = 2;
/// `GAME_MODES` (`GameType.getShortDisplayName`), indexed by id.
pub const GAME_MODES: [&str; 3] = [
    "selectWorld.gameMode.survival",
    "selectWorld.gameMode.creative",
    "selectWorld.gameMode.adventure",
];
/// `DEFAULT_GAME_MODE`.
pub const DEFAULT_GAME_MODE: usize = 0;
/// `SettingsSlider(…, 0.0F, 16.0F)`.
pub const MAX_SPAWN_PROTECTION: i32 = 16;
/// The two columns: 150, 8, 150.
const CONTENT_WIDTH: f32 = BUTTON_W * 2.0 + SPACING;
/// `CommonLayouts.labeledElement`: the label, 4, the element.
const LABEL_OFFSET: f32 = LINE_HEIGHT + 4.0;
/// The grid: the labelled name, then two rows of two.
const CONTENT_HEIGHT: f32 = LABEL_OFFSET + BUTTON_H + (SPACING + BUTTON_H) * 2.0;
/// `HeaderAndFooterLayout.DEFAULT_CONTENT_MARGIN_TOP`.
const CONTENT_MARGIN_TOP: f32 = 30.0;
/// `setHeaderHeight(41 + 9 + 8)` with a warning.
const WARNING_HEADER_HEIGHT: f32 = 41.0 + LINE_HEIGHT + 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Name,
    Difficulty,
    GameMode,
    ForceGameMode,
    Continue,
    Cancel,
}

/// `findByIndex(values, index, defaultIndex)`: `index` when in range.
#[must_use]
pub fn find_by_index(len: usize, index: i32, default: usize) -> usize {
    usize::try_from(index)
        .ok()
        .filter(|&index| index < len)
        .unwrap_or(default)
}

/// `init`'s warning for a world that came from a template.
#[must_use]
pub fn warning(world_type: WorldType) -> Option<&'static str> {
    match world_type {
        WorldType::Adventuremap => Some("mco.configure.world.edit.subscreen.adventuremap"),
        WorldType::Inspiration => Some("mco.configure.world.edit.subscreen.inspiration"),
        WorldType::Experience => Some("mco.configure.world.edit.subscreen.experience"),
        _ => None,
    }
}

/// Which of `init`'s widgets are active: spawn protection and Force Game Mode only for a
/// normal world; difficulty, game mode and Force Game Mode not for a hardcore one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveWidgets {
    normal: bool,
    hardcore: bool,
}

impl ActiveWidgets {
    #[must_use]
    pub fn of(world_type: WorldType, hardcore: bool) -> Self {
        Self {
            normal: world_type == WorldType::Normal,
            hardcore,
        }
    }

    /// `difficultyCycleButton.active` and `gameTypeCycleButton.active`.
    #[must_use]
    pub fn difficulty_and_game_mode(self) -> bool {
        !self.hardcore
    }

    /// `forceGameModeButton.active`.
    #[must_use]
    pub fn force_game_mode(self) -> bool {
        self.normal && !self.hardcore
    }

    /// `spawnProtectionButton.active`.
    #[must_use]
    pub fn spawn_protection(self) -> bool {
        self.normal
    }

    /// All four, for tests.
    #[cfg(test)]
    fn all(self) -> [bool; 3] {
        [
            self.difficulty_and_game_mode(),
            self.force_game_mode(),
            self.spawn_protection(),
        ]
    }
}

/// The screen's values: what `saveSettings` builds the slot from.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotOptions {
    slot: RealmsSlot,
    world_type: WorldType,
    /// `defaultSlotName`, resolved.
    default_slot_name: String,
    /// `worldName`: blank for the default name.
    pub world_name: String,
    /// Indices into [`DIFFICULTIES`] and [`GAME_MODES`].
    pub difficulty: usize,
    pub game_mode: usize,
    pub force_game_mode: bool,
    pub spawn_protection: i32,
}

impl SlotOptions {
    /// `new RealmsSlotOptionsScreen(…, slot, worldType, activeSlot)`: `slot_name` and
    /// `default_slot_name` are `getSlotName(activeSlot)` and `getDefaultSlotName(activeSlot)`
    /// as shown.
    #[must_use]
    pub fn new(
        slot: RealmsSlot,
        world_type: WorldType,
        slot_name: &str,
        default_slot_name: String,
    ) -> Self {
        let options = &slot.options;
        let (spawn_protection, force_game_mode) = if world_type == WorldType::Normal {
            (options.spawn_protection, options.force_game_mode)
        } else {
            (0, false)
        };
        let mut this = Self {
            difficulty: find_by_index(DIFFICULTIES.len(), options.difficulty, DEFAULT_DIFFICULTY),
            game_mode: find_by_index(GAME_MODES.len(), options.game_mode, DEFAULT_GAME_MODE),
            slot,
            world_type,
            default_slot_name,
            world_name: String::new(),
            force_game_mode,
            spawn_protection,
        };
        this.set_world_name(slot_name);
        this
    }

    /// `setWorldName`: the default name is kept blank.
    pub fn set_world_name(&mut self, value: &str) {
        self.world_name = if value == self.default_slot_name {
            String::new()
        } else {
            value.to_owned()
        };
    }

    /// `saveSettings`'s slot: a template's world keeps its spawn protection and Force Game
    /// Mode.
    #[must_use]
    pub fn slot(&self) -> RealmsSlot {
        let original = &self.slot.options;
        let template = matches!(
            self.world_type,
            WorldType::Adventuremap | WorldType::Experience | WorldType::Inspiration
        );
        let (spawn_protection, force_game_mode) = if template {
            (original.spawn_protection, original.force_game_mode)
        } else {
            (self.spawn_protection, self.force_game_mode)
        };
        RealmsSlot {
            slot_id: self.slot.slot_id,
            options: RealmsWorldOptions::new(
                spawn_protection,
                self.difficulty.saturating_as::<i32>(),
                self.game_mode.saturating_as::<i32>(),
                force_game_mode,
                self.world_name.clone(),
                original.version.clone(),
                original.compatibility,
            ),
            settings: self.slot.settings.clone(),
        }
    }
}

/// `CycleButton`'s next (or, with shift, previous) value.
fn cycle(index: usize, len: usize, backwards: bool) -> usize {
    if backwards {
        (index + len - 1) % len
    } else {
        (index + 1) % len
    }
}

/// `RealmsSlotOptionsScreen`.
pub struct RealmsSlotOptionsScreen {
    options: SlotOptions,
    active: ActiveWidgets,
    warning: Option<&'static str>,
    /// `saveSlotSettings` on the configure screen.
    configure: Inbox<Message>,
    widgets: WidgetSet<Id>,
    /// `spawnProtectionButton`.
    spawn: Slider,
    /// The grid's top left.
    content: (f32, f32),
    width: f32,
    /// The name is set from the slot once the language is known.
    named: bool,
    slot_name: RealmsText,
    default_slot_name: RealmsText,
}

impl RealmsSlotOptionsScreen {
    /// `new RealmsSlotOptionsScreen(configureWorldScreen, slot, worldType, activeSlot)`.
    #[must_use]
    pub fn new(
        configure: Inbox<Message>,
        slot: RealmsSlot,
        world_type: WorldType,
        active_slot: i32,
    ) -> Self {
        let active = ActiveWidgets::of(world_type, slot.is_hardcore());
        let slot_name = RealmsText::from(slot.options.slot_name(active_slot));
        let default_slot_name =
            RealmsText::from(RealmsWorldOptions::default_slot_name(active_slot));
        let options = SlotOptions::new(slot, world_type, "", String::new());
        let cycle = |key| Button::sized(key, BUTTON_W, BUTTON_H);
        let mut widgets = WidgetSet::new()
            .with_field(Id::Name, EditBox::new("", BUTTON_W, BUTTON_H))
            .with_button(Id::Difficulty, cycle("options.difficulty"))
            .with_button(Id::GameMode, cycle("selectWorld.gameMode"))
            .with_button(
                Id::ForceGameMode,
                cycle("mco.configure.world.forceGameMode"),
            )
            .with_button(Id::Continue, cycle("gui.continue"))
            .with_button(Id::Cancel, cycle("gui.cancel"));
        widgets.set_enabled(Id::Difficulty, active.difficulty_and_game_mode());
        widgets.set_enabled(Id::GameMode, active.difficulty_and_game_mode());
        widgets.set_enabled(Id::ForceGameMode, active.force_game_mode());
        let spawn = Slider::new(
            MAX_SPAWN_PROTECTION.unsigned_abs(),
            options
                .spawn_protection
                .clamp(0, MAX_SPAWN_PROTECTION)
                .unsigned_abs(),
            BUTTON_W,
            BUTTON_H,
        );
        Self {
            options,
            active,
            warning: warning(world_type),
            configure,
            widgets,
            spawn,
            content: (0.0, 0.0),
            width: 0.0,
            named: false,
            slot_name,
            default_slot_name,
        }
    }

    /// `SettingsSlider.applyValue`: only while active.
    fn apply_spawn(&mut self) {
        if self.active.spawn_protection() {
            self.options.spawn_protection = self.spawn.step().saturating_as::<i32>();
        }
    }

    fn header_height(&self) -> f32 {
        if self.warning.is_some() {
            WARNING_HEADER_HEIGHT
        } else {
            HeaderFooter::DEFAULT.header
        }
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        let backwards = ctx.modifiers.shift;
        match id {
            Id::Name => return ScreenAction::None,
            Id::Difficulty => {
                self.options.difficulty =
                    cycle(self.options.difficulty, DIFFICULTIES.len(), backwards);
            }
            Id::GameMode => {
                self.options.game_mode = cycle(self.options.game_mode, GAME_MODES.len(), backwards);
            }
            Id::ForceGameMode => self.options.force_game_mode = !self.options.force_game_mode,
            Id::Continue => {
                ctx.click();
                // `saveSettings` → `parentScreen.saveSlotSettings(slot)`, which shows the
                // configure screen again.
                self.configure.send(Message::SaveSlot(self.options.slot()));
                return ScreenAction::Back;
            }
            Id::Cancel => {
                ctx.click();
                return ScreenAction::Back;
            }
        }
        ctx.click();
        ScreenAction::None
    }

    /// The cycle buttons' labels: `options.generic_value` of the caption and the value.
    fn label(&self, id: Id, ui: &Ui) -> Option<String> {
        let lang = ui.lang;
        let options = &self.options;
        match id {
            Id::Difficulty => DIFFICULTIES
                .get(options.difficulty)
                .map(|key| value_label(lang, "options.difficulty", lang.get(key))),
            Id::GameMode => GAME_MODES
                .get(options.game_mode)
                .map(|key| value_label(lang, "selectWorld.gameMode", lang.get(key))),
            Id::ForceGameMode => Some(on_off_label(
                lang,
                "mco.configure.world.forceGameMode",
                options.force_game_mode,
            )),
            Id::Name | Id::Continue | Id::Cancel => None,
        }
    }

    /// `SettingsSlider.updateMessage`: OFF at 0.
    fn spawn_label(&self, ui: &Ui) -> String {
        let lang = ui.lang;
        let value = match self.options.spawn_protection {
            0 => lang.get("options.off").to_owned(),
            n => n.to_string(),
        };
        value_label(lang, "mco.configure.world.spawnProtection", &value)
    }
}

impl Screen for RealmsSlotOptionsScreen {
    /// `init` and `repositionElements`: the grid under the header (higher with a warning),
    /// Continue and Cancel in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        if !self.named {
            self.named = true;
            let default = self.default_slot_name.plain(ctx.lang);
            let name = self.slot_name.plain(ctx.lang);
            self.options.default_slot_name = default;
            self.options.set_world_name(&name);
            let value = self.options.world_name.clone();
            self.widgets.field_mut(Id::Name).set_value(&value);
        }
        let (width, height) = ctx.size();
        self.width = width;
        let footer = HeaderFooter::DEFAULT.footer;
        let x = ((width - CONTENT_WIDTH) / 2.0).floor();
        let y = (self.header_height() + CONTENT_MARGIN_TOP).min(height - footer - CONTENT_HEIGHT);
        self.content = (x, y);
        let name_x = x + ((CONTENT_WIDTH - BUTTON_W) / 2.0).floor();
        self.widgets
            .set_position(Id::Name, name_x, y + LABEL_OFFSET);
        let row = y + LABEL_OFFSET + BUTTON_H + SPACING;
        self.widgets
            .row(&[Id::Difficulty, Id::GameMode], x, row, SPACING);
        let row = row + BUTTON_H + SPACING;
        self.widgets.set_position(Id::ForceGameMode, x, row);
        self.spawn.set_position(x + BUTTON_W + SPACING, row);
        let layout = HeaderFooter::new(self.header_height(), footer);
        self.widgets.centered_row(
            &[Id::Continue, Id::Cancel],
            width,
            layout.footer_button_y(height),
            SPACING,
        );
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
        if self.active.spawn_protection() {
            self.spawn.update_hover(x, y);
        }
        if self.spawn.drag(x) {
            self.apply_spawn();
        }
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        if self.spawn.release() {
            self.apply_spawn();
        }
    }

    fn cursor(&self) -> CursorKind {
        self.widgets
            .cursor()
            .or_else(|| Widget::cursor(&self.spawn))
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.active.spawn_protection() && self.spawn.press(x, y).is_some() {
            self.widgets.blur();
            ctx.click();
            self.apply_spawn();
            return ScreenAction::None;
        }
        match self.widgets.click(x, y) {
            Some(id) => self.press(id, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            KeyResult::Edited(Id::Name) => {
                // `setResponder(this::setWorldName)`.
                let value = self.widgets.field(Id::Name).value();
                self.options.set_world_name(&value);
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(ScreenAction::Back)
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let lang = ui.lang;
        let center = (self.width / 2.0).floor();
        // The header's column: the title, 8, the warning in red, centred in the header.
        let lines = if self.warning.is_some() { 2.0 } else { 1.0 };
        let column_h = LINE_HEIGHT * lines + SPACING * (lines - 1.0);
        let top = ((self.header_height() - column_h) / 2.0).floor();
        ui.centered(
            lang.get("mco.configure.world.buttons.options"),
            center,
            top,
            [1.0; 4],
        );
        if let Some(warning) = self.warning {
            ui.centered(
                lang.get(warning),
                center,
                top + LINE_HEIGHT + SPACING,
                rgb(COLOR_RED),
            );
        }
        let (x, y) = self.content;
        let name_x = x + ((CONTENT_WIDTH - BUTTON_W) / 2.0).floor();
        ui.text(
            lang.get("mco.configure.world.edit.slot.name"),
            name_x,
            y,
            [1.0; 4],
        );
        let label = self.spawn_label(ui);
        if self.active.spawn_protection() {
            self.spawn.draw_labeled(ui, &label);
        } else {
            self.spawn.draw_labeled(ui, "");
            let tx = (self.spawn.x + (self.spawn.w - ui.text_width(&label)) / 2.0).round();
            let ty = (self.spawn.y + (self.spawn.h - 8.0) / 2.0).round();
            // An inactive widget's label: `-6250336`.
            ui.text(&label, tx, ty, rgb(COLOR_LIGHT_GRAY));
        }
        let labels =
            [Id::Difficulty, Id::GameMode, Id::ForceGameMode].map(|id| (id, self.label(id, ui)));
        self.widgets.draw_with(ui, |id| {
            labels
                .iter()
                .find(|(label_id, _)| *label_id == id)
                .and_then(|(_, label)| label.clone())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::dto::RealmsSetting;

    fn slot(hardcore: bool) -> RealmsSlot {
        let mut slot = RealmsSlot::defaults(1);
        slot.options.spawn_protection = 5;
        slot.options.force_game_mode = true;
        slot.options.difficulty = 3;
        slot.options.game_mode = 3;
        slot.options.version = "1.21".into();
        if hardcore {
            slot.settings = vec![RealmsSetting::hardcore_setting(true)];
        }
        slot
    }

    #[test]
    fn out_of_range_values_take_the_defaults() {
        assert_eq!(find_by_index(4, 3, 2), 3);
        assert_eq!(find_by_index(4, 4, 2), 2);
        assert_eq!(find_by_index(3, -1, 0), 0);
        let options = SlotOptions::new(slot(false), WorldType::Normal, "Slot 1", "Slot 1".into());
        assert_eq!(options.difficulty, 3);
        assert_eq!(
            options.game_mode, DEFAULT_GAME_MODE,
            "spectator isn't offered"
        );
    }

    #[test]
    fn the_default_name_stays_blank() {
        let mut options =
            SlotOptions::new(slot(false), WorldType::Normal, "World 1", "World 1".into());
        assert_eq!(options.world_name, "");
        options.set_world_name("My world");
        assert_eq!(options.world_name, "My world");
        options.set_world_name("World 1");
        assert_eq!(options.world_name, "");
    }

    #[test]
    fn widgets_depend_on_the_world_type_and_hardcore() {
        // Difficulty and game mode, Force Game Mode, spawn protection.
        assert_eq!(ActiveWidgets::of(WorldType::Normal, false).all(), [true; 3]);
        assert_eq!(
            ActiveWidgets::of(WorldType::Normal, true).all(),
            [false, false, true]
        );
        assert_eq!(
            ActiveWidgets::of(WorldType::Adventuremap, false).all(),
            [true, false, false]
        );
        assert_eq!(warning(WorldType::Normal), None);
        assert_eq!(
            warning(WorldType::Experience),
            Some("mco.configure.world.edit.subscreen.experience")
        );
    }

    #[test]
    fn a_template_world_keeps_its_spawn_protection() {
        let mut options = SlotOptions::new(slot(false), WorldType::Inspiration, "", "x".into());
        assert_eq!(
            (options.spawn_protection, options.force_game_mode),
            (0, false)
        );
        options.difficulty = 1;
        options.game_mode = 2;
        let saved = options.slot();
        assert_eq!(saved.slot_id, 1);
        assert_eq!(saved.options.spawn_protection, 5);
        assert!(saved.options.force_game_mode);
        assert_eq!((saved.options.difficulty, saved.options.game_mode), (1, 2));
        assert_eq!(saved.options.version, "1.21");

        let mut options = SlotOptions::new(slot(true), WorldType::Normal, "Mine", "x".into());
        options.spawn_protection = 0;
        options.force_game_mode = false;
        let saved = options.slot();
        assert_eq!(saved.options.spawn_protection, 0);
        assert!(!saved.options.force_game_mode);
        assert_eq!(saved.options.raw_slot_name, "Mine");
        assert!(saved.is_hardcore(), "the settings are kept");
    }

    #[test]
    fn cycles_wrap_both_ways() {
        assert_eq!(cycle(3, 4, false), 0);
        assert_eq!(cycle(0, 4, true), 3);
        assert_eq!(cycle(1, 3, false), 2);
    }
}

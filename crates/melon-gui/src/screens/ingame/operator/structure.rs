//! Vanilla `StructureBlockEditScreen`.

use super::{OperatorEdit, field, label, label_right, number, send};
use crate::background::push_transparent_background;
use crate::input_state;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::widgets::button::Button;
use crate::widgets::cycle::step;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Label, Ui};
use melon_assets::i18n::Lang;
use melon_world::operator_block::structure::{StructureBlock, StructureMode, StructureUpdate};
use pumpkin_data::block_rotation::{Mirror, Rotation};

/// `DEFAULT_MODES`: what the mode button goes through without Alt.
const USUAL_MODES: [StructureMode; 3] = [
    StructureMode::Save,
    StructureMode::Load,
    StructureMode::Corner,
];
const MIRRORS: [Mirror; 3] = [Mirror::None, Mirror::LeftRight, Mirror::FrontBack];
/// The rotation buttons, left to right, and what they say.
const ROTATIONS: [(Rotation, &str); 4] = [
    (Rotation::None, "0"),
    (Rotation::Clockwise90, "90"),
    (Rotation::Rotate180, "180"),
    (Rotation::CounterClockwise90, "270"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    Name,
    /// The relative position's and the size's x, y or z.
    Offset(usize),
    Size(usize),
    Integrity,
    Seed,
    Data,
    ShowAir,
    ShowBox,
    Detect,
    Strict,
    Entities,
    Mode,
    Rotate(Rotation),
    Mirror,
    Save,
    Load,
    Done,
    Cancel,
}

const ALL: [Id; 25] = [
    Id::Name,
    Id::Offset(0),
    Id::Offset(1),
    Id::Offset(2),
    Id::ShowAir,
    Id::ShowBox,
    Id::Size(0),
    Id::Size(1),
    Id::Size(2),
    Id::Integrity,
    Id::Seed,
    Id::Data,
    Id::Detect,
    Id::Strict,
    Id::Entities,
    Id::Mode,
    Id::Rotate(Rotation::None),
    Id::Rotate(Rotation::Clockwise90),
    Id::Mirror,
    Id::Rotate(Rotation::Rotate180),
    Id::Rotate(Rotation::CounterClockwise90),
    Id::Save,
    Id::Load,
    Id::Done,
    Id::Cancel,
];

impl Id {
    /// `updateMode`: whether the widget is there in `mode`.
    const fn shows_in(self, mode: StructureMode) -> bool {
        use StructureMode::{Corner, Data, Load, Save};
        match self {
            Self::Mode | Self::Done | Self::Cancel => true,
            Self::Name => matches!(mode, Save | Load | Corner),
            Self::Offset(_) | Self::Entities => matches!(mode, Save | Load),
            Self::Size(_) | Self::ShowAir | Self::Detect | Self::Save => matches!(mode, Save),
            Self::Integrity
            | Self::Seed
            | Self::ShowBox
            | Self::Strict
            | Self::Rotate(_)
            | Self::Mirror
            | Self::Load => matches!(mode, Load),
            Self::Data => matches!(mode, Data),
        }
    }

    /// The top left corner, from the middle of the screen.
    fn place(self) -> (f32, f32) {
        const COLUMNS: [f32; 3] = [-152.0, -72.0, 8.0];
        match self {
            Self::Name => (COLUMNS[0], 40.0),
            Self::Offset(axis) => (COLUMNS[axis], 80.0),
            Self::Size(axis) => (COLUMNS[axis], 120.0),
            Self::Integrity | Self::Data => (COLUMNS[0], 120.0),
            Self::Seed => (COLUMNS[1], 120.0),
            Self::ShowAir | Self::ShowBox => (104.0, 80.0),
            Self::Detect | Self::Strict => (104.0, 120.0),
            Self::Entities => (104.0, 160.0),
            Self::Save | Self::Load => (104.0, 185.0),
            Self::Mode => (-154.0, 185.0),
            Self::Mirror => (-20.0, 185.0),
            Self::Rotate(rotation) => {
                let x = match rotation {
                    Rotation::None => -102.0,
                    Rotation::Clockwise90 => -61.0,
                    Rotation::Rotate180 => 21.0,
                    Rotation::CounterClockwise90 => 62.0,
                };
                (x, 185.0)
            }
            Self::Done => (-154.0, 210.0),
            Self::Cancel => (4.0, 210.0),
        }
    }
}

pub(super) struct StructureScreen {
    pos: [i32; 3],
    /// What the buttons say; the fields' values are read as it is sent.
    block: StructureBlock,
    widgets: WidgetSet<Id>,
    mouse: (f32, f32),
}

/// `new DecimalFormat("0.0###")`.
fn decimal(value: f32) -> String {
    let text = format!("{value:.4}");
    let short = text.trim_end_matches('0');
    if short.ends_with('.') {
        format!("{short}0")
    } else {
        short.to_owned()
    }
}

/// `Screen.isValidCharacterForName`: whether `c` may be typed `cursor`
/// characters into `name`.
fn fits_name(name: &str, c: char, cursor: usize) -> bool {
    let find = |wanted| name.chars().position(|c| c == wanted);
    match c {
        ':' => find('/').is_none_or(|slash| cursor <= slash) && find(':').is_none(),
        '/' => find(':').is_none_or(|colon| cursor > colon),
        _ => matches!(c, '_' | '-' | 'a'..='z' | '0'..='9' | '.'),
    }
}

impl StructureScreen {
    pub(super) fn new(pos: [i32; 3], block: StructureBlock) -> Self {
        let button = |label: &'static str, w| Button::sized(label, w, BUTTON_H);
        let cycle = |w| Button::sized(Label::default(), w, BUTTON_H);
        let mut widgets = WidgetSet::new();
        for id in ALL {
            widgets = match id {
                Id::Name => widgets.with_field(id, field(&block.name, 300.0, 128)),
                Id::Offset(axis) => {
                    widgets.with_field(id, field(&block.offset[axis].to_string(), 80.0, 15))
                }
                Id::Size(axis) => {
                    widgets.with_field(id, field(&block.size[axis].to_string(), 80.0, 15))
                }
                Id::Integrity => widgets.with_field(id, field(&decimal(block.integrity), 80.0, 15)),
                Id::Seed => widgets.with_field(id, field(&block.seed.to_string(), 80.0, 31)),
                Id::Data => widgets.with_field(id, field(&block.data, 240.0, 128)),
                Id::ShowAir | Id::ShowBox | Id::Strict | Id::Entities | Id::Mode => {
                    widgets.with_button(id, cycle(50.0))
                }
                Id::Mirror | Id::Rotate(_) => widgets.with_button(id, cycle(40.0)),
                Id::Detect => {
                    widgets.with_button(id, button("structure_block.button.detect_size", 50.0))
                }
                Id::Save => widgets.with_button(id, button("structure_block.button.save", 50.0)),
                Id::Load => widgets.with_button(id, button("structure_block.button.load", 50.0)),
                Id::Done => widgets.with_button(id, button("gui.done", 150.0)),
                Id::Cancel => widgets.with_button(id, button("gui.cancel", 150.0)),
            };
        }
        widgets.focus(Id::Name);
        let mut screen = Self {
            pos,
            block,
            widgets,
            mouse: (0.0, 0.0),
        };
        screen.update();
        screen
    }

    /// `updateMode` and `updateDirectionButtons`.
    fn update(&mut self) {
        for id in ALL {
            self.widgets.set_visible(id, id.shows_in(self.block.mode));
        }
        for (rotation, _) in ROTATIONS {
            let other = rotation != self.block.rotation;
            self.widgets.set_enabled(Id::Rotate(rotation), other);
        }
    }

    /// `CycleButton.cycleValue`; `false` when `id` is no such button.
    fn cycle(&mut self, id: Id, delta: isize, alt: bool) -> bool {
        let block = &mut self.block;
        let flip = |on: &mut bool| *on = !*on;
        match id {
            Id::Mode => {
                let modes: &[_] = if alt {
                    &StructureMode::ALL
                } else {
                    &USUAL_MODES
                };
                block.mode = step(modes, block.mode, delta);
                self.update();
            }
            Id::Mirror => block.mirror = step(&MIRRORS, block.mirror, delta),
            Id::ShowAir => flip(&mut block.show_air),
            Id::ShowBox => flip(&mut block.show_bounding_box),
            Id::Strict => flip(&mut block.strict),
            Id::Entities => flip(&mut block.ignore_entities),
            Id::Name
            | Id::Offset(_)
            | Id::Size(_)
            | Id::Integrity
            | Id::Seed
            | Id::Data
            | Id::Detect
            | Id::Rotate(_)
            | Id::Save
            | Id::Load
            | Id::Done
            | Id::Cancel => return false,
        }
        true
    }

    /// `sendToServer`.
    fn edit(&self, update: StructureUpdate) -> OperatorEdit {
        let widgets = &self.widgets;
        let integrity = widgets.field(Id::Integrity).value();
        OperatorEdit::Structure {
            pos: self.pos,
            update,
            block: StructureBlock {
                name: widgets.field(Id::Name).value(),
                offset: [0, 1, 2].map(|axis| number(widgets, Id::Offset(axis))),
                size: [0, 1, 2].map(|axis| number(widgets, Id::Size(axis))),
                integrity: integrity
                    .trim()
                    .parse()
                    .ok()
                    .filter(|value: &f32| !value.is_nan())
                    .unwrap_or(1.0),
                seed: number(widgets, Id::Seed),
                data: widgets.field(Id::Data).value(),
                ..self.block.clone()
            },
        }
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        let update = match id {
            Id::Done => StructureUpdate::Data,
            Id::Save => StructureUpdate::Save,
            Id::Load => StructureUpdate::Load,
            Id::Detect => StructureUpdate::Scan,
            Id::Cancel => {
                ctx.click();
                return ScreenAction::Back;
            }
            Id::Rotate(rotation) => {
                ctx.click();
                self.block.rotation = rotation;
                self.update();
                return ScreenAction::None;
            }
            Id::Mode | Id::Mirror | Id::ShowAir | Id::ShowBox | Id::Strict | Id::Entities => {
                ctx.click();
                let delta = if ctx.modifiers.shift { -1 } else { 1 };
                self.cycle(id, delta, ctx.modifiers.alt);
                return ScreenAction::None;
            }
            Id::Name | Id::Offset(_) | Id::Size(_) | Id::Integrity | Id::Seed | Id::Data => {
                return ScreenAction::None;
            }
        };
        send(self.edit(update), ctx)
    }

    /// The value a button shows, where it isn't its own label.
    fn value(&self, id: Id, lang: &Lang) -> Option<String> {
        let block = &self.block;
        let on_off = |on| if on { "options.on" } else { "options.off" };
        let key = match id {
            Id::Mode => match block.mode {
                StructureMode::Save => "structure_block.mode.save",
                StructureMode::Load => "structure_block.mode.load",
                StructureMode::Corner => "structure_block.mode.corner",
                StructureMode::Data => "structure_block.mode.data",
            },
            Id::Mirror => match block.mirror {
                Mirror::None => "mirror.none",
                Mirror::LeftRight => "mirror.left_right",
                Mirror::FrontBack => "mirror.front_back",
            },
            Id::ShowAir => on_off(block.show_air),
            Id::ShowBox => on_off(block.show_bounding_box),
            Id::Strict => on_off(block.strict),
            Id::Entities => on_off(!block.ignore_entities),
            Id::Rotate(rotation) => {
                let text = ROTATIONS.iter().find(|(r, _)| *r == rotation)?.1;
                return Some(text.to_owned());
            }
            Id::Name
            | Id::Offset(_)
            | Id::Size(_)
            | Id::Integrity
            | Id::Seed
            | Id::Data
            | Id::Detect
            | Id::Save
            | Id::Load
            | Id::Done
            | Id::Cancel => return None,
        };
        Some(lang.get(key).to_owned())
    }

    fn draw_labels(&self, ui: &mut Ui) {
        let middle = (ui.width / 2.0).floor();
        let (left, right) = (middle - 153.0, middle + 154.0);
        let mode = self.block.mode;
        if Id::Name.shows_in(mode) {
            label(ui, "structure_block.structure_name", left, 30.0);
        }
        if Id::Entities.shows_in(mode) {
            label(ui, "structure_block.position", left, 70.0);
            label_right(ui, "structure_block.include_entities", right, 150.0);
        }
        let info = match mode {
            StructureMode::Save => {
                label(ui, "structure_block.size", left, 110.0);
                label_right(ui, "structure_block.detect_size", right, 110.0);
                label_right(ui, "structure_block.show_air", right, 70.0);
                "structure_block.mode_info.save"
            }
            StructureMode::Load => {
                label(ui, "structure_block.integrity", left, 110.0);
                label_right(ui, "structure_block.strict", right, 110.0);
                label_right(ui, "structure_block.show_boundingbox", right, 70.0);
                "structure_block.mode_info.load"
            }
            StructureMode::Corner => "structure_block.mode_info.corner",
            StructureMode::Data => {
                label(ui, "structure_block.custom_data", left, 110.0);
                "structure_block.mode_info.data"
            }
        };
        label(ui, info, left, 174.0);
    }

    /// Places the widgets on a screen `width` wide.
    fn lay_out(&mut self, width: f32) {
        let middle = (width / 2.0).floor();
        for id in ALL {
            let (x, y) = id.place();
            self.widgets.set_position(id, middle + x, y);
        }
    }

    /// `extractRenderState`.
    fn draw_screen(&self, ui: &mut Ui) {
        push_transparent_background(ui.draw_list, ui.assets.white, ui.width, ui.height);
        ui.title(ui.tr("block.minecraft.structure_block"), 10.0);
        self.draw_labels(ui);
        let lang = ui.lang;
        self.widgets.draw_with(ui, |id| self.value(id, lang));
    }
}

impl Screen for StructureScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        self.lay_out(ctx.width());
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(id) => self.press(id, ctx),
            None => ScreenAction::None,
        }
    }

    /// `CycleButton.mouseScrolled`: up steps back, down forward.
    fn on_scroll(&mut self, delta: f32) {
        if delta != 0.0
            && let Some((id, _)) = self.widgets.at(self.mouse.0, self.mouse.1)
        {
            let delta = if delta > 0.0 { -1 } else { 1 };
            self.cycle(id, delta, input_state::alt_down());
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if let TextEvent::Char(c) = event
            && self.widgets.focused() == Some(Id::Name)
        {
            let name = self.widgets.field(Id::Name);
            if !fits_name(&name.value(), c, name.cursor()) {
                return ScreenAction::None;
            }
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            KeyResult::Ignored if matches!(event, TextEvent::Enter) => self.press(Id::Done, ctx),
            KeyResult::Taken | KeyResult::Edited(_) | KeyResult::Ignored => ScreenAction::None,
        }
    }

    /// `isInGameUi`: the plain veil.
    fn blurs_background(&self) -> bool {
        false
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        self.draw_screen(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

    fn open(block: StructureBlock) -> StructureScreen {
        StructureScreen::new([1, 64, 2], block)
    }

    fn placed() -> StructureBlock {
        StructureBlock::placed(Block::STRUCTURE_BLOCK.default_state.id.as_u16())
    }

    fn sent(screen: &StructureScreen, update: StructureUpdate) -> StructureBlock {
        let OperatorEdit::Structure { block, .. } = screen.edit(update) else {
            panic!("a structure block stays one");
        };
        block
    }

    #[test]
    fn an_untouched_block_is_sent_as_it_was() {
        let block = StructureBlock {
            name: "melon:hut".into(),
            offset: [-3, 0, 12],
            size: [4, 5, 6],
            mirror: Mirror::LeftRight,
            rotation: Rotation::Rotate180,
            data: "chest".into(),
            integrity: 0.25,
            seed: -7,
            ..placed()
        };
        assert_eq!(sent(&open(block.clone()), StructureUpdate::Data), block);
    }

    #[test]
    fn each_mode_shows_its_own_widgets() {
        let shown = |mode| {
            let screen = open(StructureBlock { mode, ..placed() });
            ALL.into_iter()
                .filter(|&id| screen.widgets.is_visible(id))
                .count()
        };
        assert_eq!(shown(StructureMode::Save), 14);
        assert_eq!(shown(StructureMode::Load), 18);
        assert_eq!(shown(StructureMode::Corner), 4);
        assert_eq!(shown(StructureMode::Data), 4);
        // Two never share a place in one mode.
        for mode in StructureMode::ALL {
            let mut places: Vec<_> = ALL
                .into_iter()
                .filter(|id| id.shows_in(mode))
                .map(|id| {
                    let (x, y) = id.place();
                    (x.to_bits(), y.to_bits())
                })
                .collect();
            let all = places.len();
            places.sort_unstable();
            places.dedup();
            assert_eq!(places.len(), all, "{mode:?}");
        }
    }

    #[test]
    fn data_mode_needs_alt() {
        let mut screen = open(StructureBlock {
            mode: StructureMode::Corner,
            ..placed()
        });
        screen.cycle(Id::Mode, 1, false);
        assert_eq!(screen.block.mode, StructureMode::Save);
        screen.cycle(Id::Mode, -1, true);
        assert_eq!(screen.block.mode, StructureMode::Data);
        // Out of it goes on from the first of the usual ones, as vanilla's.
        screen.cycle(Id::Mode, 1, false);
        assert_eq!(screen.block.mode, StructureMode::Load);
    }

    #[test]
    fn what_is_no_number_falls_back() {
        let mut screen = open(placed());
        for (id, text) in [
            (Id::Offset(0), "x"),
            (Id::Offset(1), "-5"),
            (Id::Size(2), ""),
            (Id::Integrity, "NaN"),
            (Id::Seed, "abc"),
        ] {
            screen.widgets.field_mut(id).set_value(text);
        }
        let block = sent(&screen, StructureUpdate::Data);
        assert_eq!((block.offset, block.size), ([0, -5, 0], [0; 3]));
        assert!((block.integrity - 1.0).abs() < f32::EPSILON);
        assert_eq!(block.seed, 0);
    }

    #[test]
    fn the_integrity_shows_one_to_four_decimals() {
        for (value, text) in [
            (1.0, "1.0"),
            (0.25, "0.25"),
            (0.123_46, "0.1235"),
            (0.0, "0.0"),
        ] {
            assert_eq!(decimal(value), text);
        }
    }

    #[test]
    fn a_name_takes_only_what_an_identifier_can_hold() {
        assert!(fits_name("melon", ':', 5));
        assert!(!fits_name("melon:a", ':', 7), "one colon");
        assert!(!fits_name("a/b", ':', 3), "no colon after a slash");
        assert!(!fits_name("melon:a", '/', 2), "no slash in the namespace");
        assert!(fits_name("melon:a", '/', 7));
        assert!(fits_name("", 'z', 0) && !fits_name("", 'Z', 0) && !fits_name("", ' ', 0));
    }
}

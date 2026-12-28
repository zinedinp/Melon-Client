//! Vanilla `JigsawBlockEditScreen`.

use super::{Generate, OperatorEdit, field, label, number, send};
use crate::background::push_transparent_background;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::options::on_off_label;
use crate::widgets::button::Button;
use crate::widgets::cycle::step;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::slider::Slider;
use crate::widgets::{Label, Ui, Widget};
use melon_assets::i18n::Lang;
use melon_world::operator_block::identifier;
use melon_world::operator_block::jigsaw::{EMPTY_ID, JigsawBlock, Joint};
use miraculix::cast::Cast;

/// The most levels to generate (`clampedLerp(value, 0.0, 20.0)`).
const MAX_LEVELS: u32 = 20;
/// The levels slider's place from the middle.
const LEVELS: (f32, f32) = (-154.0, 185.0);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    Pool,
    Name,
    Target,
    FinalState,
    SelectionPriority,
    PlacementPriority,
    Joint,
    KeepJigsaws,
    Generate,
    Done,
    Cancel,
}

const ALL: [Id; 11] = [
    Id::Pool,
    Id::Name,
    Id::Target,
    Id::FinalState,
    Id::SelectionPriority,
    Id::PlacementPriority,
    Id::Joint,
    Id::KeepJigsaws,
    Id::Generate,
    Id::Done,
    Id::Cancel,
];

impl Id {
    /// The top left corner, from the middle of the screen.
    const fn place(self) -> (f32, f32) {
        match self {
            Self::Pool => (-153.0, 20.0),
            Self::Name => (-153.0, 55.0),
            Self::Target => (-153.0, 90.0),
            Self::FinalState => (-153.0, 125.0),
            Self::SelectionPriority => (-153.0, 160.0),
            Self::PlacementPriority => (-50.0, 160.0),
            Self::Joint => (54.0, 160.0),
            Self::KeepJigsaws => (-50.0, 185.0),
            Self::Generate => (54.0, 185.0),
            Self::Done => (-154.0, 210.0),
            Self::Cancel => (4.0, 210.0),
        }
    }

    /// `setTooltip`.
    const fn tooltip(self) -> Option<&'static str> {
        match self {
            Self::SelectionPriority => Some("jigsaw_block.selection_priority.tooltip"),
            Self::PlacementPriority => Some("jigsaw_block.placement_priority.tooltip"),
            Self::Pool
            | Self::Name
            | Self::Target
            | Self::FinalState
            | Self::Joint
            | Self::KeepJigsaws
            | Self::Generate
            | Self::Done
            | Self::Cancel => None,
        }
    }
}

pub(super) struct JigsawScreen {
    pos: [i32; 3],
    joint: Joint,
    keep_jigsaws: bool,
    /// The block faces up or down: the joint is a choice.
    vertical: bool,
    widgets: WidgetSet<Id>,
    levels: Slider,
    mouse: (f32, f32),
}

impl JigsawScreen {
    pub(super) fn new(pos: [i32; 3], block: &JigsawBlock, joint: Joint, vertical: bool) -> Self {
        let button = |label: &'static str, w| Button::sized(label, w, BUTTON_H);
        let cycle = || Button::sized(Label::default(), 100.0, BUTTON_H);
        let priority = |value: i32| field(&value.to_string(), 98.0, 3);
        let mut widgets = WidgetSet::new()
            .with_field(Id::Pool, field(&block.pool, 300.0, 128))
            .with_field(Id::Name, field(&block.name, 300.0, 128))
            .with_field(Id::Target, field(&block.target, 300.0, 128))
            .with_field(Id::FinalState, field(&block.final_state, 300.0, 256))
            .with_field(Id::SelectionPriority, priority(block.selection_priority))
            .with_field(Id::PlacementPriority, priority(block.placement_priority))
            .with_button(Id::Joint, cycle())
            .with_button(Id::KeepJigsaws, cycle())
            .with_button(Id::Generate, button("jigsaw_block.generate", 100.0))
            .with_button(Id::Done, button("gui.done", 150.0))
            .with_button(Id::Cancel, button("gui.cancel", 150.0));
        widgets.set_visible(Id::Joint, vertical);
        widgets.focus(Id::Pool);
        let mut screen = Self {
            pos,
            joint,
            keep_jigsaws: true,
            vertical,
            widgets,
            levels: Slider::new(MAX_LEVELS, 0, 100.0, BUTTON_H),
            mouse: (0.0, 0.0),
        };
        screen.update_validity();
        screen
    }

    /// What the fields say; `None` while one of the three names is no identifier.
    fn block(&self) -> Option<JigsawBlock> {
        let id = |id| identifier(&self.widgets.field(id).value());
        Some(JigsawBlock {
            name: id(Id::Name)?,
            target: id(Id::Target)?,
            pool: id(Id::Pool)?,
            final_state: self.widgets.field(Id::FinalState).value(),
            joint: Some(self.joint),
            selection_priority: number(&self.widgets, Id::SelectionPriority),
            placement_priority: number(&self.widgets, Id::PlacementPriority),
        })
    }

    fn update_validity(&mut self) {
        let valid = self.block().is_some();
        self.widgets.set_enabled(Id::Done, valid);
        self.widgets.set_enabled(Id::Generate, valid);
    }

    /// `CycleButton.cycleValue` of the two such buttons.
    fn cycle(&mut self, id: Id, delta: isize) {
        match id {
            Id::Joint => self.joint = step(&Joint::ALL, self.joint, delta),
            Id::KeepJigsaws => self.keep_jigsaws = !self.keep_jigsaws,
            Id::Pool
            | Id::Name
            | Id::Target
            | Id::FinalState
            | Id::SelectionPriority
            | Id::PlacementPriority
            | Id::Generate
            | Id::Done
            | Id::Cancel => {}
        }
    }

    /// What Done tells the server, or Generate; `None` while the names are invalid.
    ///
    /// The empty pool builds nothing, so Generate asks for nothing with it: Pumpkin
    /// up to 0.3.1 crashed on it, and a block just placed has it.
    fn edit(&self, generate: bool) -> Option<OperatorEdit> {
        let block = self.block()?;
        let builds = generate && block.pool != EMPTY_ID;
        Some(OperatorEdit::Jigsaw {
            pos: self.pos,
            block,
            generate: builds.then(|| Generate {
                levels: self.levels.step().saturating_as::<u8>(),
                keep_jigsaws: self.keep_jigsaws,
            }),
        })
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        match id {
            Id::Done | Id::Generate => self
                .edit(id == Id::Generate)
                .map_or(ScreenAction::None, |edit| send(edit, ctx)),
            Id::Cancel => {
                ctx.click();
                ScreenAction::Back
            }
            Id::Joint | Id::KeepJigsaws => {
                ctx.click();
                self.cycle(id, if ctx.modifiers.shift { -1 } else { 1 });
                ScreenAction::None
            }
            Id::Pool
            | Id::Name
            | Id::Target
            | Id::FinalState
            | Id::SelectionPriority
            | Id::PlacementPriority => ScreenAction::None,
        }
    }

    /// The value a button shows, where it isn't its own label.
    fn value(&self, id: Id, lang: &Lang) -> Option<String> {
        match id {
            Id::Joint => {
                let key = match self.joint {
                    Joint::Rollable => "jigsaw_block.joint.rollable",
                    Joint::Aligned => "jigsaw_block.joint.aligned",
                };
                Some(lang.get(key).to_owned())
            }
            Id::KeepJigsaws => Some(on_off_label(
                lang,
                "jigsaw_block.keep_jigsaws",
                self.keep_jigsaws,
            )),
            Id::Pool
            | Id::Name
            | Id::Target
            | Id::FinalState
            | Id::SelectionPriority
            | Id::PlacementPriority
            | Id::Generate
            | Id::Done
            | Id::Cancel => None,
        }
    }

    /// Places the widgets on a screen `width` wide.
    fn lay_out(&mut self, width: f32) {
        let middle = (width / 2.0).floor();
        for id in ALL {
            let (x, y) = id.place();
            self.widgets.set_position(id, middle + x, y);
        }
        self.levels.set_position(middle + LEVELS.0, LEVELS.1);
    }

    /// `extractRenderState`.
    fn draw_screen(&self, ui: &mut Ui) {
        push_transparent_background(ui.draw_list, ui.assets.white, ui.width, ui.height);
        let middle = (ui.width / 2.0).floor();
        for (key, x, y) in [
            ("jigsaw_block.pool", -153.0, 10.0),
            ("jigsaw_block.name", -153.0, 45.0),
            ("jigsaw_block.target", -153.0, 80.0),
            ("jigsaw_block.final_state", -153.0, 115.0),
            ("jigsaw_block.selection_priority", -153.0, 150.0),
            ("jigsaw_block.placement_priority", -50.0, 150.0),
        ] {
            label(ui, key, middle + x, y);
        }
        if self.vertical {
            label(ui, "jigsaw_block.joint_label", middle + 53.0, 150.0);
        }
        let lang = ui.lang;
        self.widgets.draw_with(ui, |id| self.value(id, lang));
        let levels = self.levels.step().to_string();
        let levels = lang.format("jigsaw_block.levels", &[&levels]);
        self.levels.draw_labeled(ui, &levels);
        if let Some((id, rect)) = self.widgets.at(self.mouse.0, self.mouse.1)
            && let Some(tooltip) = id.tooltip()
        {
            ui.widget_tooltip(lang.get(tooltip), self.mouse, rect);
        }
    }
}

impl Screen for JigsawScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        self.lay_out(ctx.width());
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
        self.levels.update_hover(x, y);
        self.levels.drag(x);
    }

    fn cursor(&self) -> CursorKind {
        self.levels
            .cursor()
            .or_else(|| self.widgets.cursor())
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        let hit = self.widgets.click(x, y);
        self.levels.press(x, y);
        hit.map_or(ScreenAction::None, |id| self.press(id, ctx))
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, ctx: &ScreenContext) {
        if self.levels.release() {
            ctx.click();
        }
    }

    /// `CycleButton.mouseScrolled`: up steps back, down forward.
    fn on_scroll(&mut self, delta: f32) {
        if delta != 0.0
            && let Some((id, _)) = self.widgets.at(self.mouse.0, self.mouse.1)
        {
            self.cycle(id, if delta > 0.0 { -1 } else { 1 });
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => return self.press(id, ctx),
            KeyResult::Edited(_) => self.update_validity(),
            KeyResult::Ignored if matches!(event, TextEvent::Enter) => {
                return self.press(Id::Done, ctx);
            }
            KeyResult::Taken | KeyResult::Ignored => {}
        }
        ScreenAction::None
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

    fn block() -> JigsawBlock {
        JigsawBlock {
            name: "melon:door".into(),
            target: "melon:frame".into(),
            pool: "melon:rooms".into(),
            final_state: "minecraft:stone".into(),
            joint: Some(Joint::Aligned),
            selection_priority: 7,
            placement_priority: -2,
        }
    }

    fn open(vertical: bool) -> JigsawScreen {
        JigsawScreen::new([1, 64, 2], &block(), Joint::Aligned, vertical)
    }

    #[test]
    fn an_untouched_block_is_sent_as_it_was() {
        let done = OperatorEdit::Jigsaw {
            pos: [1, 64, 2],
            block: block(),
            generate: None,
        };
        assert_eq!(open(true).edit(false), Some(done));
    }

    #[test]
    fn generate_carries_the_levels_and_whether_jigsaws_stay() {
        let mut screen = open(true);
        screen.levels.set_step(12);
        screen.cycle(Id::KeepJigsaws, 1);
        screen.cycle(Id::Joint, 1);
        let Some(OperatorEdit::Jigsaw {
            block, generate, ..
        }) = screen.edit(true)
        else {
            panic!("a valid jigsaw block");
        };
        assert_eq!(block.joint, Some(Joint::Rollable));
        let wanted = Generate {
            levels: 12,
            keep_jigsaws: false,
        };
        assert_eq!(generate, Some(wanted));
    }

    #[test]
    fn generate_asks_for_nothing_with_the_empty_pool() {
        let placed = JigsawBlock::default();
        let screen = JigsawScreen::new([1, 64, 2], &placed, Joint::Rollable, true);
        let done = screen.edit(false);
        assert!(done.is_some());
        assert_eq!(screen.edit(true), done);
    }

    #[test]
    fn invalid_names_turn_done_and_generate_off() {
        let mut screen = open(false);
        assert!(screen.widgets.button(Id::Done).enabled);
        screen.widgets.field_mut(Id::Target).set_value("Not Valid");
        screen.update_validity();
        assert!(!screen.widgets.button(Id::Done).enabled);
        assert!(!screen.widgets.button(Id::Generate).enabled);
        assert_eq!(screen.edit(false), None);
        screen.widgets.field_mut(Id::Target).set_value("empty");
        screen.update_validity();
        assert!(screen.widgets.button(Id::Done).enabled);
        let Some(OperatorEdit::Jigsaw { block, .. }) = screen.edit(false) else {
            panic!("a valid jigsaw block");
        };
        assert_eq!(block.target, "minecraft:empty");
    }

    #[test]
    fn only_a_jigsaw_facing_up_or_down_has_a_joint_to_choose() {
        assert!(open(true).widgets.is_visible(Id::Joint));
        assert!(!open(false).widgets.is_visible(Id::Joint));
    }
}

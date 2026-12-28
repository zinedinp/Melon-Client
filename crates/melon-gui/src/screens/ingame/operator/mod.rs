//! The edit screens of the structure block and the jigsaw block.

mod jigsaw;
mod structure;

use crate::screen::{Screen, ScreenAction, ScreenContext};
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::WidgetSet;
use crate::widgets::{Label, Ui};
use melon_world::operator_block::OperatorBlock;
use melon_world::operator_block::jigsaw::{JigsawBlock, Joint, is_vertical};
use melon_world::operator_block::structure::{StructureBlock, StructureUpdate};

/// The labels' `-6250336`.
const LABEL_COLOR: [f32; 4] = melon_core::math::argb(0xFFA0_A0A0);

/// What such a screen tells the server as it closes.
#[derive(Clone, Debug, PartialEq)]
pub enum OperatorEdit {
    Structure {
        pos: [i32; 3],
        update: StructureUpdate,
        block: StructureBlock,
    },
    Jigsaw {
        pos: [i32; 3],
        block: JigsawBlock,
        /// Build from it, too.
        generate: Option<Generate>,
    },
}

/// `ServerboundJigsawGeneratePacket`'s choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Generate {
    pub levels: u8,
    pub keep_jigsaws: bool,
}

/// `LocalPlayer.openStructureBlock` and `openJigsawBlock`: the screen for the
/// block at `pos`, which is `state` and holds `block`.
#[must_use]
pub fn screen(pos: [i32; 3], state: u16, block: OperatorBlock) -> Box<dyn Screen> {
    match block {
        OperatorBlock::Structure(block) => Box::new(structure::StructureScreen::new(pos, block)),
        OperatorBlock::Jigsaw(block) => {
            let joint = block.joint.unwrap_or_else(|| Joint::default_of(state));
            Box::new(jigsaw::JigsawScreen::new(
                pos,
                &block,
                joint,
                is_vertical(state),
            ))
        }
    }
}

/// An `EditBox` holding `value`, `w` wide, for at most `max` characters.
fn field(value: &str, w: f32, max: usize) -> EditBox {
    let mut field = EditBox::new(Label::default(), w, BUTTON_H);
    field.set_max_length(max);
    field.set_value(value);
    field
}

/// `edit` for the world, with the button's click.
fn send(edit: OperatorEdit, ctx: &ScreenContext) -> ScreenAction {
    ctx.click();
    ScreenAction::EditOperatorBlock(Box::new(edit))
}

/// A field's whole number, 0 for anything else (`parseCoordinate`, `parseSeed`).
fn number<Id, T>(widgets: &WidgetSet<Id>, id: Id) -> T
where
    Id: Copy + PartialEq + std::fmt::Debug,
    T: std::str::FromStr + Default,
{
    widgets.field(id).value().parse().unwrap_or_default()
}

/// A label left-aligned at `x`.
fn label(ui: &mut Ui, key: &'static str, x: f32, y: f32) {
    ui.text(ui.tr(key), x, y, LABEL_COLOR);
}

/// A label that ends at `right`.
fn label_right(ui: &mut Ui, key: &'static str, right: f32, y: f32) {
    let text = ui.tr(key);
    let width = ui.text_width(text).ceil();
    ui.text(text, right - width, y, LABEL_COLOR);
}

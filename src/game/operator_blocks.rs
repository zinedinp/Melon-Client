//! Structure blocks and jigsaw blocks: a click opens their edit screen, Done
//! tells the server, and a structure block's box is outlined in the world.

use glam::{DVec3, IVec3};

use super::InWorld;
use super::gizmos::{DEFAULT_WIDTH, Gizmos};
use melon_gui::screen::Screen;
use melon_gui::screens::ingame::operator::{self, OperatorEdit};
use melon_world::operator_block::{Kind, OperatorBlock};
use melon_world::physics::Aabb;

/// `BlockEntityWithBoundingBoxRenderer.getViewDistance`.
const VIEW_DISTANCE: f64 = 96.0;
/// The outline's `lineRGB`.
const LINE: f32 = 0.9;

impl InWorld {
    /// `StructureBlock.useWithoutItem` and `JigsawBlock.useWithoutItem`: the block
    /// at `pos` was clicked, by a player who may edit it if it is one.
    pub(super) fn click_operator_block(&mut self, [x, y, z]: [i32; 3]) {
        if self.level.block_state(x, y, z).and_then(Kind::of).is_some() {
            self.menus.clicked_operator = Some([x, y, z]);
        }
    }

    /// The edit screen of the structure or jigsaw block just clicked, once.
    pub fn operator_screen(&mut self) -> Option<Box<dyn Screen>> {
        let pos = self.menus.clicked_operator.take()?;
        let [x, y, z] = pos;
        let state = self.level.block_state(x, y, z)?;
        Some(operator::screen(
            pos,
            state,
            self.level.operator_block(pos)?,
        ))
    }

    /// What such a screen changed, for the server, which answers with the block's
    /// new tag.
    pub fn edit_operator_block(&self, edit: &OperatorEdit) {
        let session = &self.joined.session;
        match edit {
            OperatorEdit::Structure { pos, update, block } => {
                session.send_set_structure_block(*pos, *update, block);
            }
            OperatorEdit::Jigsaw {
                pos,
                block,
                generate,
            } => {
                session.send_set_jigsaw_block(*pos, block);
                if let Some(generate) = generate {
                    let levels = i32::from(generate.levels);
                    session.send_jigsaw_generate(*pos, levels, generate.keep_jigsaws);
                }
            }
        }
    }

    /// The structure boxes in view from `eye`, for a player who may edit them or
    /// a spectator (`BlockEntityWithBoundingBoxRenderer.extract`).
    fn structure_boxes(&self, eye: DVec3) -> impl Iterator<Item = Aabb> + '_ {
        let sees = self.may_edit_commands() || self.game_mode.current.is_spectator();
        self.level
            .operator_blocks()
            .filter(move |_| sees)
            .filter_map(move |(pos, block)| {
                let at = IVec3::from(pos).as_dvec3();
                let near = (at + 0.5).distance_squared(eye) < VIEW_DISTANCE * VIEW_DISTANCE;
                let OperatorBlock::Structure(block) = block else {
                    return None;
                };
                let [min, max] = block.shown_box().filter(|_| near)?;
                let corner = |corner| at + IVec3::from(corner).as_dvec3();
                Some(Aabb {
                    min: corner(min),
                    max: corner(max),
                })
            })
    }

    /// Whether a structure box is to be outlined.
    pub(super) fn shows_structure_box(&self, eye: DVec3) -> bool {
        self.structure_boxes(eye).next().is_some()
    }

    /// `BlockEntityWithBoundingBoxRenderer.submit`.
    pub(super) fn structure_box_gizmos(&self, gizmos: &mut Gizmos, eye: DVec3) {
        for bounds in self.structure_boxes(eye) {
            gizmos.cornered_cuboid(&bounds, [LINE, LINE, LINE, 1.0], DEFAULT_WIDTH);
        }
    }
}

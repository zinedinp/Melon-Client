//! Vanilla `LightEngine.shapeOccludes`: slabs, stairs and the other blocks
//! light passes by their shape (`useShapeForLightOcclusion`), not by
//! their light dampening alone.
//!
//! Every face of every shaped state is laid once on a 16×16 grid, sampled
//! at the cell centres, as Pumpkin's server light engine does
//! (`pumpkin_world::lighting::occlusion`). A light step then reads two
//! table entries, and only two partial faces meeting cost four `u64` ors.

use std::sync::LazyLock;

use miraculix::cast::Cast;
use pumpkin_data::block_properties::COLLISION_SHAPES;
use pumpkin_data::{Block, BlockStateId};

#[cfg(test)]
pub(super) mod exact;

/// A face on the 16×16 grid, one bit per cell.
type FaceMask = [u64; 4];
const FULL: FaceMask = [u64::MAX; 4];

/// The faces in the order of the light engine's steps (`STEPS`), as
/// `(axis, toward +axis)`: down, up, -z, +z, -x, +x. The face opposite
/// `face` is `face ^ 1`.
const FACES: [(usize, bool); 6] = [
    (1, false),
    (1, true),
    (2, false),
    (2, true),
    (0, false),
    (0, true),
];

struct Table {
    /// Per state: bit `face` a full face, bit `face + 8` a partial one.
    faces: Box<[u16]>,
    /// Per state and partial face, its index into `masks`.
    partial: Box<[[u16; 6]]>,
    /// The distinct partial faces, a few dozen in vanilla.
    masks: Vec<FaceMask>,
}

/// `BlockBehaviour.useShapeForLightOcclusion` of a state that can occlude:
/// only these take part (`LightEngine.isEmptyShape` is the rest).
pub(super) fn uses_shape(state: u16) -> bool {
    BlockStateId::new(state).is_some_and(|id| {
        let state = id.to_state();
        state.can_occlude() && state.use_shape_for_light_occlusion()
    })
}

/// `BlockState.getFaceOcclusionShape(face)` on the grid: the cells of the
/// face that the boxes of `getOcclusionShape` touching it cover. That shape
/// is the outline, but the collision shape for the lectern and the sculk
/// shrieker.
fn face_mask(id: BlockStateId, (axis, positive): (usize, bool)) -> FaceMask {
    let state = id.to_state();
    let block = Block::from_state_id(id);
    let shapes = if block == &Block::LECTERN || block == &Block::SCULK_SHRIEKER {
        state.collision_shapes
    } else {
        state.outline_shapes
    };
    let (u_axis, v_axis) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let mut mask = [0u64; 4];
    for &at in shapes {
        let shape = COLLISION_SHAPES[usize::from(at)];
        let min = [shape.min.x, shape.min.y, shape.min.z];
        let max = [shape.max.x, shape.max.y, shape.max.z];
        let touches = if positive {
            max[axis] > 0.999_999_9
        } else {
            min[axis] < 1.0e-7
        };
        if !touches {
            continue;
        }
        for u in 0..16u8 {
            let cu = (f64::from(u) + 0.5) / 16.0;
            if cu < min[u_axis] || cu > max[u_axis] {
                continue;
            }
            for v in 0..16u8 {
                let cv = (f64::from(v) + 0.5) / 16.0;
                if cv < min[v_axis] || cv > max[v_axis] {
                    continue;
                }
                let bit = usize::from(u) * 16 + usize::from(v);
                mask[bit / 64] |= 1 << (bit % 64);
            }
        }
    }
    mask
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let count = usize::from(BlockStateId::COUNT);
    let mut faces = vec![0u16; count].into_boxed_slice();
    let mut partial = vec![[0u16; 6]; count].into_boxed_slice();
    let mut masks: Vec<FaceMask> = Vec::new();
    for raw in 0..BlockStateId::COUNT {
        let Some(id) = BlockStateId::new(raw).filter(|_| uses_shape(raw)) else {
            continue;
        };
        let state = usize::from(raw);
        for (face, side) in FACES.into_iter().enumerate() {
            let mask = face_mask(id, side);
            if mask == FULL {
                faces[state] |= 1 << face;
            } else if mask != [0; 4] {
                faces[state] |= 1 << (face + 8);
                let at = masks.iter().position(|m| *m == mask).unwrap_or_else(|| {
                    masks.push(mask);
                    masks.len() - 1
                });
                partial[state][face] = at.wrapping_as::<u16>();
            }
        }
    }
    Table {
        faces,
        partial,
        masks,
    }
});

/// `LightEngine.shapeOccludes`: whether light leaving `from` through
/// `face` (the index of its step in `STEPS`) into `to` is stopped by the
/// two faces between: either whole, or both partial and together the
/// whole face.
pub(super) fn occludes(from: u16, to: u16, face: usize) -> bool {
    let table = &*TABLE;
    let faces = |state: u16| table.faces.get(usize::from(state)).copied().unwrap_or(0);
    let entered = face ^ 1;
    let (leaving, entering) = (faces(from), faces(to));
    if leaving & (1 << face) != 0 || entering & (1 << entered) != 0 {
        return true;
    }
    if leaving & (1 << (face + 8)) == 0 || entering & (1 << (entered + 8)) == 0 {
        return false;
    }
    let mask =
        |state: u16, face: usize| table.masks[usize::from(table.partial[usize::from(state)][face])];
    let (a, b) = (mask(from, face), mask(to, entered));
    a.iter().zip(b).all(|(a, b)| a | b == u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::light::STEPS;

    /// The stone slab's state of `kind` (`type`), not waterlogged.
    fn slab(kind: &str) -> u16 {
        Block::STONE_SLAB
            .states
            .iter()
            .map(|s| s.id.as_u16())
            .find(|&s| {
                let prop = |key| crate::particle::client::prop(s, key);
                prop("type").as_deref() == Some(kind)
                    && prop("waterlogged").as_deref() == Some("false")
            })
            .expect("the slab has that state")
    }

    #[test]
    fn a_bottom_slab_stops_light_through_its_bottom_only() {
        let slab = slab("bottom");
        assert!(uses_shape(slab));
        assert!(
            occludes(0, slab, 1),
            "light from below meets its full bottom"
        );
        assert!(!occludes(0, slab, 0), "light from above meets its open top");
        assert!(occludes(slab, 0, 0), "nor does it leave through its bottom");
        assert!(!occludes(slab, 0, 5), "its sides are half");
        assert!(!uses_shape(exact::slab_double()));
    }

    #[test]
    fn two_half_faces_together_cover_the_face() {
        let (bottom, top) = (slab("bottom"), slab("top"));
        assert!(!occludes(bottom, bottom, 5));
        assert!(
            occludes(bottom, top, 5) && occludes(top, bottom, 4),
            "a lower and an upper half together"
        );
        assert!(!occludes(0, top, 5));
    }

    #[test]
    fn plain_blocks_go_by_dampening() {
        assert!(!uses_shape(0));
        assert!(!occludes(0, 1, 0));
    }

    /// The states with a shape for light.
    fn shaped() -> Vec<u16> {
        (0..BlockStateId::COUNT)
            .filter(|&s| uses_shape(s))
            .collect()
    }

    /// `PistonBaseBlock` goes by its shape once extended, its head always:
    /// a list of names had missed both.
    #[test]
    fn an_extended_piston_and_its_head_go_by_their_shape() {
        let piston = |extended: &str| {
            Block::PISTON
                .states
                .iter()
                .map(|s| s.id.as_u16())
                .find(|&s| {
                    crate::particle::client::prop(s, "extended").as_deref() == Some(extended)
                })
                .expect("the piston has that state")
        };
        assert!(uses_shape(piston("true")));
        assert!(!uses_shape(piston("false")));
        assert!(uses_shape(Block::PISTON_HEAD.default_state.id.as_u16()));
    }

    /// The grid answers as the exact face cover does: each shaped state
    /// against air and against the slabs and one stair's states, each way.
    #[test]
    fn the_grid_agrees_with_the_exact_cover() {
        let partners: Vec<u16> = [0, slab("bottom"), slab("top")]
            .into_iter()
            .chain(Block::OAK_STAIRS.states.iter().map(|s| s.id.as_u16()))
            .collect();
        for state in shaped() {
            for &other in &partners {
                for (face, step) in STEPS.iter().enumerate() {
                    for (from, to) in [(state, other), (other, state)] {
                        assert_eq!(
                            occludes(from, to, face),
                            exact::occludes(from, to, *step),
                            "{from} -> {to} by {step:?}"
                        );
                    }
                }
            }
        }
    }
}

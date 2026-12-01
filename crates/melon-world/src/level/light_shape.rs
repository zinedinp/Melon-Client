//! Vanilla `LightEngine.shapeOccludes`: slabs, stairs and the other blocks
//! light passes by their shape (`useShapeForLightOcclusion`), not by
//! their light dampening alone.

use pumpkin_data::block_properties::COLLISION_SHAPES;
use pumpkin_data::{Block, BlockStateId};

/// `BlockBehaviour.useShapeForLightOcclusion` and its overrides.
pub(super) fn uses_shape(state: u16) -> bool {
    let Some(id) = BlockStateId::new(state) else {
        return false;
    };
    let name = Block::from_state_id(id).name;
    match name {
        "snow"
        | "farmland"
        | "dirt_path"
        | "daylight_detector"
        | "enchanting_table"
        | "end_portal_frame"
        | "lectern"
        | "sculk_sensor"
        | "calibrated_sculk_sensor"
        | "sculk_shrieker"
        | "stonecutter" => true,
        _ if name.ends_with("_stairs") || name.ends_with("_shelf") => true,
        // `SlabBlock`: a double slab is a full block.
        _ if name.ends_with("_slab") => {
            crate::particle::client::prop(state, "type").as_deref() != Some("double")
        }
        _ => false,
    }
}

/// `LightEngine.isEmptyShape`.
fn empty_shape(state: u16) -> bool {
    !BlockStateId::new(state).is_some_and(|id| id.to_state().can_occlude()) || !uses_shape(state)
}

/// The boxes of `getOcclusionShape`: the outline, but the collision shape
/// for the lectern and the sculk shrieker.
fn occlusion_boxes(state: u16) -> Vec<[[f64; 3]; 2]> {
    let Some(id) = BlockStateId::new(state) else {
        return Vec::new();
    };
    let block_state = id.to_state();
    let name = Block::from_state_id(id).name;
    let shapes = if matches!(name, "lectern" | "sculk_shrieker") {
        block_state.collision_shapes
    } else {
        block_state.outline_shapes
    };
    shapes
        .iter()
        .map(|&at| {
            let b = COLLISION_SHAPES[usize::from(at)];
            [[b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]]
        })
        .collect()
}

/// `BlockState.getFaceOcclusionShape(direction)` as rectangles on the face:
/// the boxes touching that side, in the two other axes. `axis` is 0, 1 or
/// 2 for x, y, z; `positive` the side toward +axis.
fn face_rects(state: u16, axis: usize, positive: bool) -> Vec<[f64; 4]> {
    const EPSILON: f64 = 1.0e-7;
    if empty_shape(state) {
        return Vec::new();
    }
    let (u, v) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    occlusion_boxes(state)
        .into_iter()
        .filter(|[min, max]| {
            if positive {
                max[axis] >= 1.0 - EPSILON
            } else {
                min[axis] <= EPSILON
            }
        })
        .map(|[min, max]| [min[u], min[v], max[u], max[v]])
        .collect()
}

/// Whether `rects` cover the whole unit square.
fn covers(rects: &[[f64; 4]]) -> bool {
    const EPSILON: f64 = 1.0e-7;
    let mut us = vec![0.0, 1.0];
    let mut vs = vec![0.0, 1.0];
    for r in rects {
        us.extend([r[0].clamp(0.0, 1.0), r[2].clamp(0.0, 1.0)]);
        vs.extend([r[1].clamp(0.0, 1.0), r[3].clamp(0.0, 1.0)]);
    }
    for list in [&mut us, &mut vs] {
        list.sort_by(f64::total_cmp);
        list.dedup_by(|a, b| (*a - *b).abs() < EPSILON);
    }
    us.windows(2).all(|u| {
        vs.windows(2).all(|v| {
            let (cu, cv) = (f64::midpoint(u[0], u[1]), f64::midpoint(v[0], v[1]));
            rects
                .iter()
                .any(|r| r[0] <= cu && cu <= r[2] && r[1] <= cv && cv <= r[3])
        })
    })
}

/// `LightEngine.shapeOccludes`: whether light going from `from` to `to` by
/// `step` (one of the six unit steps) is stopped by their faces between.
pub(super) fn occludes(from: u16, to: u16, step: [i32; 3]) -> bool {
    if !uses_shape(from) && !uses_shape(to) {
        return false;
    }
    let axis = step.iter().position(|&d| d != 0).unwrap_or(1);
    let positive = step[axis] > 0;
    let mut rects = face_rects(from, axis, positive);
    rects.extend(face_rects(to, axis, !positive));
    !rects.is_empty() && covers(&rects)
}

#[cfg(test)]
fn slab_double() -> u16 {
    Block::STONE_SLAB
        .states
        .iter()
        .map(|s| s.id.as_u16())
        .find(|&s| crate::particle::client::prop(s, "type").as_deref() == Some("double"))
        .expect("a double slab")
}

#[cfg(test)]
mod tests {
    use super::*;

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
            occludes(0, slab, [0, 1, 0]),
            "light from below meets its full bottom"
        );
        assert!(
            !occludes(0, slab, [0, -1, 0]),
            "light from above meets its open top"
        );
        assert!(
            occludes(slab, 0, [0, -1, 0]),
            "nor does it leave through its bottom"
        );
        assert!(!occludes(slab, 0, [1, 0, 0]), "its sides are half");
        assert!(!uses_shape(super::slab_double()));
    }

    #[test]
    fn two_half_faces_together_cover_the_face() {
        let (bottom, top) = (slab("bottom"), slab("top"));
        assert!(!occludes(bottom, bottom, [1, 0, 0]));
        assert!(!covers(&[[0.0, 0.0, 1.0, 0.5]]));
        assert!(covers(&[[0.0, 0.0, 1.0, 0.5], [0.0, 0.5, 1.0, 1.0]]));
        assert!(!occludes(0, top, [1, 0, 0]));
    }

    #[test]
    fn plain_blocks_go_by_dampening() {
        assert!(!uses_shape(0));
        assert!(!occludes(0, 1, [0, -1, 0]));
    }
}

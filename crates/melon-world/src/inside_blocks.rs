//! `Entity.checkInsideBlocks`: the blocks a box passes through over a tick's
//! moves, in vanilla's order, for `entityInside` effects.

use std::collections::HashSet;

use glam::DVec3;
use miraculix::cast::Cast;

use crate::physics::Aabb;

/// A block position.
pub type Cell = (i32, i32, i32);

/// `Entity.Movement`: one recorded step of a tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Movement {
    pub from: DVec3,
    pub to: DVec3,
    /// The move that was asked for, whose axis order the check follows.
    pub asked: Option<DVec3>,
}

/// `Entity.movementThisTick`, kept to 100 by merging the oldest two.
#[derive(Clone, Debug, Default)]
pub struct Movements(Vec<Movement>);

impl Movements {
    /// `Entity.addMovementThisTick`.
    pub fn push(&mut self, movement: Movement) {
        if self.0.len() >= 100 {
            let second = self.0.remove(1);
            self.0[0] = Movement {
                from: self.0[0].from,
                to: second.to,
                asked: None,
            };
        }
        self.0.push(movement);
    }

    /// `Entity.applyEffectsFromBlocks`' list: what was recorded, from `old` when nothing was,
    /// and a last step to `now` when the entity was put elsewhere since.
    pub fn take_final(&mut self, old: DVec3, now: DVec3) -> Vec<Movement> {
        let mut moves = std::mem::take(&mut self.0);
        match moves.last() {
            None => moves.push(Movement {
                from: old,
                to: now,
                asked: None,
            }),
            Some(last) if last.to.distance_squared(now) > f64::from(9.999_999_4e-11_f32) => {
                let from = last.to;
                moves.push(Movement {
                    from,
                    to: now,
                    asked: None,
                });
            }
            Some(_) => {}
        }
        moves
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// `Direction.axisStepOrder`: y first, then the smaller of x and z.
fn axis_step_order(v: DVec3) -> [usize; 3] {
    if v.x.abs() < v.z.abs() {
        [1, 2, 0]
    } else {
        [1, 0, 2]
    }
}

/// `BlockPos.betweenCornersInDirection`: every cell of the box between two
/// corners, walked from the side `direction` comes from; false once `visit` stops.
fn between_corners(
    a: Cell,
    b: Cell,
    direction: DVec3,
    visit: &mut impl FnMut(Cell) -> bool,
) -> bool {
    let min = [a.0.min(b.0), a.1.min(b.1), a.2.min(b.2)];
    let max = [a.0.max(b.0), a.1.max(b.1), a.2.max(b.2)];
    let start = [0, 1, 2].map(|i| if direction[i] >= 0.0 { min[i] } else { max[i] });
    let step = [0, 1, 2].map(|i| if direction[i] >= 0.0 { 1 } else { -1 });
    let [first, second, third] = axis_step_order(direction);
    let span = |axis: usize| max[axis] - min[axis];
    for i in 0..=span(first) {
        for j in 0..=span(second) {
            for k in 0..=span(third) {
                let mut cell = start;
                cell[first] += step[first] * i;
                cell[second] += step[second] * j;
                cell[third] += step[third] * k;
                if !visit((cell[0], cell[1], cell[2])) {
                    return false;
                }
            }
        }
    }
    true
}

/// The corner cells of `aabb`, `BlockPos.betweenCornersInDirection(aabb, ..)`'s.
fn corners(aabb: &Aabb) -> (Cell, Cell) {
    let floor = |v: f64| v.floor().saturating_as::<i32>();
    (
        (floor(aabb.min.x), floor(aabb.min.y), floor(aabb.min.z)),
        (floor(aabb.max.x), floor(aabb.max.y), floor(aabb.max.z)),
    )
}

/// `AABB.clip` for a box: where the segment first enters it, if it does.
pub(crate) fn clip(min: DVec3, max: DVec3, from: DVec3, to: DVec3) -> Option<DVec3> {
    let d = to - from;
    let mut scale = 1.0;
    let mut hit = false;
    // `getDirection`'s faces, axis by axis: (a, b, c) and the face's plane.
    for a in 0..3 {
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        let plane = if d[a] > 1.0e-7 {
            min[a]
        } else if d[a] < -1.0e-7 {
            max[a]
        } else {
            continue;
        };
        let s = (plane - from[a]) / d[a];
        let pb = from[b] + s * d[b];
        let pc = from[c] + s * d[c];
        if 0.0 < s
            && s < scale
            && min[b] - 1.0e-7 < pb
            && pb < max[b] + 1.0e-7
            && min[c] - 1.0e-7 < pc
            && pc < max[c] + 1.0e-7
        {
            scale = s;
            hit = true;
        }
    }
    hit.then(|| from + d * scale)
}

/// `AABB.contains` for a point: the max faces are outside.
fn contains(aabb: &Aabb, p: DVec3) -> bool {
    (0..3).all(|i| p[i] >= aabb.min[i] && p[i] < aabb.max[i])
}

/// `AABB.collidedAlongVector`: whether `body`, moved by `travel`, touches any of `shapes`.
#[must_use]
pub fn collided_along(body: &Aabb, travel: DVec3, shapes: &[Aabb]) -> bool {
    let from = (body.min + body.max) * 0.5;
    let to = from + travel;
    let half = (body.max - body.min) * 0.5 - DVec3::splat(1.0e-7);
    shapes.iter().any(|shape| {
        let inflated = Aabb {
            min: shape.min - half,
            max: shape.max + half,
        };
        contains(&inflated, to)
            || contains(&inflated, from)
            || clip(inflated.min, inflated.max, from, to).is_some()
    })
}

/// `BlockGetter.getFurthestCorner`.
fn furthest_corner(d: DVec3) -> [i32; 3] {
    let (x, y, z) = (d.x.abs(), d.y.abs(), d.z.abs());
    let sign = |v: f64| if v >= 0.0 { 1 } else { -1 };
    let (sx, sy, sz) = (sign(d.x), sign(d.y), sign(d.z));
    if x <= y && x <= z {
        [-sx, -sz, sy]
    } else if y <= z {
        [sz, -sy, -sx]
    } else {
        [-sy, sx, -sz]
    }
}

/// `BlockGetter.addCollisionsAlongTravel`: the cells the far corner's path
/// enters, each with the box behind it; the steps taken, `None` once `visit` stops.
fn collisions_along_travel(
    visited: &mut HashSet<Cell>,
    delta: DVec3,
    at_target: &Aabb,
    visit: &mut impl FnMut(Cell, i32) -> bool,
) -> Option<i32> {
    let size = at_target.max - at_target.min;
    let corner = furthest_corner(delta);
    let center = (at_target.min + at_target.max) * 0.5;
    let to_corner = DVec3::new(
        center.x + size.x * 0.5 * f64::from(corner[0]),
        center.y + size.y * 0.5 * f64::from(corner[1]),
        center.z + size.z * 0.5 * f64::from(corner[2]),
    );
    let from_corner = to_corner - delta;
    let mut cell = [0, 1, 2].map(|i| from_corner[i].floor().saturating_as::<i32>());
    let sign = [0, 1, 2].map(|i| {
        if delta[i] > 0.0 {
            1
        } else if delta[i] < 0.0 {
            -1
        } else {
            0
        }
    });
    let t_delta = [0, 1, 2].map(|i| {
        if sign[i] == 0 {
            f64::MAX
        } else {
            f64::from(sign[i]) / delta[i]
        }
    });
    let mut t = [0, 1, 2].map(|i| {
        let frac = from_corner[i] - from_corner[i].floor();
        t_delta[i] * if sign[i] > 0 { 1.0 - frac } else { frac }
    });
    let mut iterations = 0;
    while t[0] <= 1.0 || t[1] <= 1.0 || t[2] <= 1.0 {
        let axis = if t[0] < t[1] {
            if t[0] < t[2] { 0 } else { 2 }
        } else if t[1] < t[2] {
            1
        } else {
            2
        };
        cell[axis] += sign[axis];
        t[axis] += t_delta[axis];
        let min = DVec3::new(f64::from(cell[0]), f64::from(cell[1]), f64::from(cell[2]));
        let Some(hit) = clip(min, min + DVec3::ONE, from_corner, to_corner) else {
            continue;
        };
        iterations += 1;
        let edge = f64::from(1.0e-5_f32);
        let opposite = [0, 1, 2].map(|i| {
            let clamped = hit[i].clamp(min[i] + edge, min[i] + 1.0 - edge);
            (clamped - size[i] * f64::from(corner[i]))
                .floor()
                .saturating_as::<i32>()
        });
        let current = iterations;
        let go_on = between_corners(
            (cell[0], cell[1], cell[2]),
            (opposite[0], opposite[1], opposite[2]),
            delta,
            &mut |c| !visited.insert(c) || visit(c, current),
        );
        if !go_on {
            return None;
        }
    }
    Some(iterations)
}

/// `BlockGetter.forEachBlockIntersectedBetween`: the cells a box ending at
/// `at_target` passes through from `from` to `to`, each with its step; false once `visit` stops.
pub fn for_each_block_between(
    from: DVec3,
    to: DVec3,
    at_target: &Aabb,
    visit: &mut impl FnMut(Cell, i32) -> bool,
) -> bool {
    let travel = to - from;
    let (lo, hi) = corners(at_target);
    if travel.length_squared() < f64::from(1.0e-5_f32).powi(2) {
        for x in lo.0..=hi.0 {
            for y in lo.1..=hi.1 {
                for z in lo.2..=hi.2 {
                    if !visit((x, y, z), 0) {
                        return false;
                    }
                }
            }
        }
        return true;
    }
    let mut visited = HashSet::new();
    let start = Aabb {
        min: at_target.min - travel,
        max: at_target.max - travel,
    };
    let (start_lo, start_hi) = corners(&start);
    let go_on = between_corners(start_lo, start_hi, travel, &mut |c| {
        let go_on = visit(c, 0);
        visited.insert(c);
        go_on
    });
    if !go_on {
        return false;
    }
    let Some(iterations) = collisions_along_travel(&mut visited, travel, at_target, visit) else {
        return false;
    };
    between_corners(lo, hi, travel, &mut |c| {
        !visited.insert(c) || visit(c, iterations + 1)
    })
}

/// `Entity.checkInsideBlocks` over a tick's moves for a box of `width` by
/// `height`: `inside(cell, from, to, at_target)` is asked of each cell
/// passed, at most 16 steps a move, and says whether the box is inside it;
/// a cell it is inside is not asked again.
pub fn check_inside_blocks(
    movements: &[Movement],
    width: f64,
    height: f64,
    inside: &mut impl FnMut(Cell, DVec3, DVec3, &Aabb) -> bool,
) {
    let mut visited = HashSet::new();
    let mut segment = |from: DVec3, to: DVec3, max: i32| -> i32 {
        let at_target = Aabb::at_feet(to, width, height).deflate(f64::from(1.0e-5_f32));
        let mut steps = 0;
        for_each_block_between(from, to, &at_target, &mut |cell, step| {
            if step >= max {
                return false;
            }
            steps = step;
            if !visited.contains(&cell) && inside(cell, from, to, &at_target) {
                visited.insert(cell);
            }
            true
        });
        steps + 1
    };
    for movement in movements {
        let delta = movement.to - movement.from;
        let mut left = 16;
        match movement.asked {
            Some(asked) if delta.length_squared() > 0.0 => {
                let mut pos = movement.from;
                for axis in axis_step_order(asked) {
                    if delta[axis] != 0.0 {
                        let mut to = pos;
                        to[axis] += delta[axis];
                        left -= segment(pos, to, left);
                        pos = to;
                    }
                }
            }
            _ => left -= segment(movement.from, movement.to, 16),
        }
        if left <= 0 {
            segment(movement.to, movement.to, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fast_move_passes_through_the_cells_between_and_a_still_box_only_its_own() {
        let width = 0.6;
        let height = 1.8;
        let mut seen = Vec::new();
        let moves = [Movement {
            from: DVec3::new(0.5, 64.0, 0.5),
            to: DVec3::new(4.5, 64.0, 0.5),
            asked: Some(DVec3::new(4.0, 0.0, 0.0)),
        }];
        check_inside_blocks(&moves, width, height, &mut |cell, _, _, _| {
            seen.push(cell);
            true
        });
        for x in 0..=4 {
            assert!(seen.contains(&(x, 64, 0)), "{x}: {seen:?}");
        }
        let mut still = Vec::new();
        let stand = [Movement {
            from: DVec3::new(0.5, 64.0, 0.5),
            to: DVec3::new(0.5, 64.0, 0.5),
            asked: None,
        }];
        check_inside_blocks(&stand, width, height, &mut |cell, _, _, _| {
            still.push(cell);
            true
        });
        assert_eq!(still, [(0, 64, 0), (0, 65, 0)]);
    }
}

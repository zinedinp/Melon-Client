//! Moving by an arrow: `ContainerEventHandler.nextFocusPathInDirection`, then
//! `nextFocusPathVaguelyInDirection` when nothing lies straight that way.

use super::Direction;
use crate::widgets::Rect;

/// The candidate `rects` (index, rect) best reached from `from` going `dir`:
/// first those overlapping it across the way and wholly past its edge, nearest
/// edge first, then the most level with `from` (vanilla goes top or left), then
/// top or left; failing those, any past its edge, by the distance from the
/// middle of `from`'s edge to the middle of their facing edge.
#[must_use]
pub(super) fn best(
    from: Rect,
    dir: Direction,
    rects: impl Iterator<Item = (usize, Rect)>,
) -> Option<usize> {
    let past: Vec<(usize, Rect)> = rects.filter(|&(_, rect)| beyond(from, rect, dir)).collect();
    let straight = past
        .iter()
        .filter(|&&(_, rect)| overlaps_across(from, rect, dir))
        .min_by(|&&(_, a), &&(_, b)| {
            near_edge(a, dir)
                .total_cmp(&near_edge(b, dir))
                .then_with(|| off_level(from, a, dir).total_cmp(&off_level(from, b, dir)))
                .then_with(|| across(a, dir).total_cmp(&across(b, dir)))
        });
    if let Some(&(index, _)) = straight {
        return Some(index);
    }
    let (ex, ey) = edge_middle(from, dir);
    past.iter()
        .min_by(|&&(_, a), &&(_, b)| {
            distance((ex, ey), facing_middle(a, dir))
                .total_cmp(&distance((ex, ey), facing_middle(b, dir)))
        })
        .map(|&(index, _)| index)
}

/// Whether `rect` starts at or past `from`'s edge in `dir`.
fn beyond(from: Rect, rect: Rect, dir: Direction) -> bool {
    match dir {
        Direction::Up => rect.bottom() <= from.y,
        Direction::Down => rect.y >= from.bottom(),
        Direction::Left => rect.right() <= from.x,
        Direction::Right => rect.x >= from.right(),
    }
}

/// Whether the two overlap on the axis across `dir`.
fn overlaps_across(a: Rect, b: Rect, dir: Direction) -> bool {
    match dir {
        Direction::Up | Direction::Down => a.x < b.right() && b.x < a.right(),
        Direction::Left | Direction::Right => a.y < b.bottom() && b.y < a.bottom(),
    }
}

/// How far along `dir` the side of `rect` facing back is: smaller is nearer.
fn near_edge(rect: Rect, dir: Direction) -> f32 {
    match dir {
        Direction::Up => -rect.bottom(),
        Direction::Down => rect.y,
        Direction::Left => -rect.right(),
        Direction::Right => rect.x,
    }
}

/// The coordinate across `dir`: the tie-break, top or left first.
fn across(rect: Rect, dir: Direction) -> f32 {
    match dir {
        Direction::Up | Direction::Down => rect.x,
        Direction::Left | Direction::Right => rect.y,
    }
}

/// How far the middles of `a` and `b` are apart across `dir`.
fn off_level(a: Rect, b: Rect, dir: Direction) -> f32 {
    match dir {
        Direction::Up | Direction::Down => ((a.x + a.w / 2.0) - (b.x + b.w / 2.0)).abs(),
        Direction::Left | Direction::Right => ((a.y + a.h / 2.0) - (b.y + b.h / 2.0)).abs(),
    }
}

/// The middle of `rect`'s side towards `dir`.
fn edge_middle(rect: Rect, dir: Direction) -> (f32, f32) {
    let (cx, cy) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    match dir {
        Direction::Up => (cx, rect.y),
        Direction::Down => (cx, rect.bottom()),
        Direction::Left => (rect.x, cy),
        Direction::Right => (rect.right(), cy),
    }
}

/// The middle of `rect`'s side facing back against `dir`.
fn facing_middle(rect: Rect, dir: Direction) -> (f32, f32) {
    let opposite = match dir {
        Direction::Up => Direction::Down,
        Direction::Down => Direction::Up,
        Direction::Left => Direction::Right,
        Direction::Right => Direction::Left,
    };
    edge_middle(rect, opposite)
}

fn distance((ax, ay): (f32, f32), (bx, by): (f32, f32)) -> f32 {
    (ax - bx).powi(2) + (ay - by).powi(2)
}

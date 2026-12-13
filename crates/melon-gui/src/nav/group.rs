//! Sorting nodes into groups: the hinted ones by their hint, the rest by being
//! next to each other.

use std::cmp::Ordering;
use std::collections::HashMap;

use super::{Group, GroupHint, GroupKey, Node};
use crate::widgets::Rect;

/// Where automatic groups go: after the menus' parts (orders 0 to 11), before
/// nothing a mod could not still put after them.
pub(super) const AUTO_ORDER: i32 = 100;

/// How far apart two nodes may be, as a share of their smaller side, and still
/// be neighbours: slots are 16 pixels on an 18 pixel pitch (2 apart), the
/// hotbar 6 below the inventory.
const NEIGHBOUR_GAP: f32 = 0.25;

/// How much two sizes may differ and still be "the same size".
const SIZE_SLACK: f32 = 0.5;

/// The groups of `nodes`, in Tab order: by order, then top to bottom, left to right.
pub(super) fn groups<Id>(nodes: &[Node<Id>]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut by_key: HashMap<GroupKey, usize> = HashMap::new();
    let mut auto = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let (key, order) = match &node.group {
            GroupHint::Auto => {
                auto.push(index);
                continue;
            }
            GroupHint::Role { role, part } => (
                GroupKey::Role {
                    role: *role,
                    part: *part,
                },
                role.order(),
            ),
            GroupHint::Named { name, order } => (GroupKey::Named(name.clone()), *order),
        };
        let group = *by_key.entry(key.clone()).or_insert_with(|| {
            groups.push(Group {
                key,
                order,
                nodes: Vec::new(),
                bounds: node.rect,
            });
            groups.len() - 1
        });
        add(&mut groups[group], index, node.rect);
    }
    for cluster in clusters(nodes, &auto) {
        let first = cluster[0];
        let mut group = Group {
            key: GroupKey::Auto(first),
            order: AUTO_ORDER,
            nodes: Vec::new(),
            bounds: nodes[first].rect,
        };
        for index in cluster {
            add(&mut group, index, nodes[index].rect);
        }
        groups.push(group);
    }
    groups.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then_with(|| reading_order(a.bounds, b.bounds))
    });
    groups
}

fn add(group: &mut Group, index: usize, rect: Rect) {
    group.nodes.push(index);
    group.bounds = union(group.bounds, rect);
}

/// The smallest rectangle around both.
#[must_use]
pub(super) fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

/// Top to bottom, then left to right.
fn reading_order(a: Rect, b: Rect) -> Ordering {
    a.y.total_cmp(&b.y).then_with(|| a.x.total_cmp(&b.x))
}

/// `indices`' nodes joined to their neighbours, each cluster in list order, the
/// clusters by their first node.
fn clusters<Id>(nodes: &[Node<Id>], indices: &[usize]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..indices.len()).collect();
    for a in 0..indices.len() {
        for b in a + 1..indices.len() {
            if neighbours(nodes[indices[a]].rect, nodes[indices[b]].rect) {
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                if ra != rb {
                    parent[ra.max(rb)] = ra.min(rb);
                }
            }
        }
    }
    let mut clusters: Vec<Vec<usize>> = Vec::new();
    let mut of_root: HashMap<usize, usize> = HashMap::new();
    for (i, &node) in indices.iter().enumerate() {
        let r = root(&mut parent, i);
        let cluster = *of_root.entry(r).or_insert_with(|| {
            clusters.push(Vec::new());
            clusters.len() - 1
        });
        clusters[cluster].push(node);
    }
    clusters
}

/// Union-find's root of `i`, halving the path.
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Whether `a` and `b` are the same size, side by side or one over the other,
/// lined up, and close: cells of one grid or list.
#[must_use]
pub(super) fn neighbours(a: Rect, b: Rect) -> bool {
    if (a.w - b.w).abs() > SIZE_SLACK || (a.h - b.h).abs() > SIZE_SLACK {
        return false;
    }
    let gap_x = (b.x - a.right()).max(a.x - b.right());
    let gap_y = (b.y - a.bottom()).max(a.y - b.bottom());
    let reach = NEIGHBOUR_GAP * a.w.min(a.h);
    let lined_up = |offset: f32| offset.abs() <= SIZE_SLACK;
    (lined_up(a.y - b.y) && (-SIZE_SLACK..=reach).contains(&gap_x))
        || (lined_up(a.x - b.x) && (-SIZE_SLACK..=reach).contains(&gap_y))
}

//! `InterpolationHandler`: how an entity glides along what the server sent.

use std::collections::VecDeque;

use glam::DVec3;
use miraculix::cast::Cast;

use super::rot_lerp;
use crate::entity::wire::PositionPath;

/// `PositionAndRotation`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Placement {
    pub pos: DVec3,
    pub yaw: f32,
    pub pitch: f32,
}

impl Placement {
    fn lerp(self, to: Self, a: f32) -> Self {
        Self {
            pos: self.pos.lerp(to.pos, f64::from(a)),
            yaw: rot_lerp(a, self.yaw, to.yaw),
            pitch: self.pitch + (to.pitch - self.pitch) * a,
        }
    }
}

/// `SteppedInterpolationHandler.InterpolationData`; a linear glide is one step.
#[derive(Clone, Debug, Default)]
pub(super) struct Interpolation {
    target: Placement,
    current: Placement,
    /// Where it goes next, each with its share of the time left.
    steps: VecDeque<(Placement, f32)>,
    remaining_ticks: f32,
    total_weight: f32,
}

impl Interpolation {
    /// `target`: where it ends, while it runs.
    pub(super) fn target(&self) -> Option<Placement> {
        (self.remaining_ticks > 0.0).then_some(self.target)
    }

    pub(super) fn cancel(&mut self) {
        self.steps.clear();
        self.remaining_ticks = 0.0;
        self.total_weight = 0.0;
    }

    /// `LinearInterpolationHandler`: straight from `from` to `to` in `ticks`.
    pub(super) fn glide(&mut self, from: Placement, to: Placement, ticks: f32) {
        if self.target() == Some(to) {
            return;
        }
        self.cancel();
        self.current = from;
        self.add_step(to, ticks);
        self.target = to;
        self.remaining_ticks = ticks;
    }

    /// `SteppedInterpolationHandler`: after what is left of the last path, along `path` to
    /// `end`, all in `ticks`. A step without a time of its own weighs `interval`.
    pub(super) fn follow(
        &mut self,
        from: Placement,
        (path, end): (&PositionPath<DVec3>, Placement),
        interval: f32,
        ticks: f32,
    ) {
        let last = self.target();
        if last == Some(end) {
            return;
        }
        let last = last.unwrap_or(from);
        if matches!(path, PositionPath::Stepped { start_immediately, .. } if *start_immediately) {
            self.cancel();
        }
        if self.target().is_none() {
            self.current = from;
        }
        match path {
            PositionPath::Stepped { steps, .. } if end.pos != last.pos => {
                let total: f32 = steps.iter().map(|(_, t)| t.nearest_as::<f32>()).sum();
                let mut offset = 0.0;
                for &(pos, step_ticks) in steps {
                    let weight = step_ticks.nearest_as::<f32>();
                    offset += weight;
                    let turned = last.lerp(end, offset / total);
                    self.add_step(Placement { pos, ..turned }, weight);
                }
            }
            _ => self.add_step(end, interval),
        }
        self.target = end;
        self.remaining_ticks = ticks;
    }

    fn add_step(&mut self, to: Placement, weight: f32) {
        self.steps.push_back((to, weight));
        self.total_weight += weight;
    }

    /// `doInterpolate`: where it is `ticks` later, while it runs.
    pub(super) fn advance(&mut self, ticks: f32) -> Option<Placement> {
        self.target()?;
        let mut weight = ticks * self.total_weight / self.remaining_ticks;
        self.total_weight -= weight;
        self.remaining_ticks -= ticks;
        while let Some((to, left)) = self.steps.front_mut() {
            if weight < *left {
                self.current = self.current.lerp(*to, weight / *left);
                *left -= weight;
                return Some(self.current);
            }
            weight -= *left;
            self.current = *to;
            self.steps.pop_front();
        }
        self.cancel();
        Some(self.current)
    }
}

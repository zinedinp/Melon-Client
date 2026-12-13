//! A stick as arrows: a push past [`PUSH`] is one step, held it repeats like a key.

use std::time::{Duration, Instant};

use super::Direction;

/// How far a stick must go to count as an arrow.
pub(super) const PUSH: f32 = 0.5;
/// How long a held stick waits before it repeats, then between repeats.
pub(super) const FIRST_REPEAT: Duration = Duration::from_millis(400);
pub(super) const REPEAT: Duration = Duration::from_millis(120);

/// One stick's arrow, held and repeating.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StickArrows {
    held: Option<(Direction, Instant)>,
}

impl StickArrows {
    /// The stick at `[x, y]` (`y` down) at `now`: the arrow to press, if one is due.
    pub fn update(&mut self, [x, y]: [f32; 2], now: Instant) -> Option<Direction> {
        let Some(dir) = direction(x, y) else {
            self.held = None;
            return None;
        };
        match self.held {
            Some((held, due)) if held == dir => {
                if now < due {
                    return None;
                }
                self.held = Some((dir, now + REPEAT));
            }
            _ => self.held = Some((dir, now + FIRST_REPEAT)),
        }
        Some(dir)
    }

    /// Let go of (a screen closed).
    pub fn reset(&mut self) {
        self.held = None;
    }
}

/// The arrow the stick points along, the larger axis winning.
fn direction(x: f32, y: f32) -> Option<Direction> {
    if x.abs().max(y.abs()) < PUSH {
        None
    } else if x.abs() > y.abs() {
        Some(if x > 0.0 {
            Direction::Right
        } else {
            Direction::Left
        })
    } else {
        Some(if y > 0.0 {
            Direction::Down
        } else {
            Direction::Up
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_stick_steps_then_repeats() {
        let start = Instant::now();
        let mut stick = StickArrows::default();
        assert_eq!(stick.update([0.3, 0.0], start), None);
        assert_eq!(stick.update([0.9, 0.2], start), Some(Direction::Right));
        assert_eq!(stick.update([0.9, 0.2], start + REPEAT), None);
        let first = start + FIRST_REPEAT;
        assert_eq!(stick.update([0.9, 0.2], first), Some(Direction::Right));
        assert_eq!(stick.update([0.9, 0.2], first + REPEAT / 2), None);
        assert_eq!(
            stick.update([0.9, 0.2], first + REPEAT),
            Some(Direction::Right)
        );
    }

    #[test]
    fn a_new_direction_or_a_let_go_starts_over() {
        let start = Instant::now();
        let mut stick = StickArrows::default();
        assert_eq!(stick.update([0.0, -0.8], start), Some(Direction::Up));
        assert_eq!(stick.update([-0.1, 0.8], start), Some(Direction::Down));
        assert_eq!(stick.update([0.0, 0.0], start), None);
        assert_eq!(stick.update([-0.7, 0.0], start), Some(Direction::Left));
    }
}

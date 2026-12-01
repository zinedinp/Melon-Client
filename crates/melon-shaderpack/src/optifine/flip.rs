//! The buffers' ping-pong: each has two images. A full-screen pass reads
//! the newer one of each buffer and writes the other, which is the newer
//! after it; gbuffers programs draw into the newer one. Which image is
//! the newer carries over, so a frame starts as the last one ended, and
//! a frame that flips a buffer an odd number of times starts the next
//! one the other way round: two starts, taken in turn.

/// Bit `b` set: buffer `b`'s newer image is its second. Colour buffers
/// are `0..16`, shadow colour buffers `16..24` ([`key`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Parity(pub u32);

impl Parity {
    /// The image (0 or 1) holding buffer `key`'s newest contents.
    #[must_use]
    pub fn newer(self, key: u32) -> usize {
        (self.0 >> key & 1) as usize
    }

    /// The image a pass writing buffer `key` draws into.
    #[must_use]
    pub fn older(self, key: u32) -> usize {
        1 - self.newer(key)
    }
}

/// The bit of colour buffer `index`, or of shadow colour buffer `index`.
#[must_use]
pub fn key(shadow: bool, index: u32) -> u32 {
    if shadow { 16 + index } else { index }
}

/// The flips of one frame's full-screen passes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Per pass, the buffers it writes ([`key`] bits).
    writes: Vec<u32>,
}

impl Plan {
    /// The plan of passes writing these buffers, in order.
    pub fn new(writes: impl IntoIterator<Item = u32>) -> Self {
        Self {
            writes: writes.into_iter().collect(),
        }
    }

    /// The parity before pass `at` of a frame starting at `start`.
    #[must_use]
    pub fn before(&self, start: Parity, at: usize) -> Parity {
        Parity(self.writes[..at].iter().fold(start.0, |p, w| p ^ w))
    }

    /// Where a frame starting at `start` ends: the next one's start.
    #[must_use]
    pub fn end(&self, start: Parity) -> Parity {
        self.before(start, self.writes.len())
    }

    /// The starts frames take in turn: one, or two when a frame flips a
    /// buffer an odd number of times.
    #[must_use]
    pub fn starts(&self) -> Vec<Parity> {
        let first = Parity::default();
        let second = self.end(first);
        if second == first {
            vec![first]
        } else {
            vec![first, second]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_reads_the_newer_image_and_the_next_reads_what_it_wrote() {
        // composite writes 1, composite1 writes 0 and 1, final writes none.
        let plan = Plan::new([0b10, 0b11, 0]);
        let start = Parity::default();
        let first = plan.before(start, 0);
        assert_eq!((first.newer(1), first.older(1)), (0, 1));
        let second = plan.before(start, 1);
        assert_eq!(second.newer(1), 1, "composite's output");
        assert_eq!(second.newer(0), 0, "untouched");
        let last = plan.before(start, 2);
        assert_eq!((last.newer(0), last.newer(1)), (1, 0));
    }

    #[test]
    fn odd_flips_alternate_the_frames_start() {
        let plan = Plan::new([0b10, 0b11, 0]);
        let starts = plan.starts();
        assert_eq!(starts, [Parity(0), Parity(0b01)]);
        assert_eq!(plan.end(starts[1]), starts[0], "back to the first");
        let even = Plan::new([0b1, 0b1]);
        assert_eq!(even.starts(), [Parity(0)]);
    }

    #[test]
    fn shadow_buffers_have_their_own_bits() {
        assert_eq!(key(false, 3), 3);
        assert_eq!(key(true, 1), 17);
        assert_eq!(Parity(1 << 17).newer(key(true, 1)), 1);
    }
}

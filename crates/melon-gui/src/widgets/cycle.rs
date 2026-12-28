//! `CycleButton.cycleValue`: the next value of a button that goes through a list.

use miraculix::cast::Cast;

/// The value `delta` places on from `current` in `list`, wrapping; from the
/// first when `current` is not in it.
///
/// # Panics
///
/// When `list` is empty.
pub(crate) fn step<T: Copy + PartialEq>(list: &[T], current: T, delta: isize) -> T {
    let at = list.iter().position(|&v| v == current).unwrap_or(0);
    let next = at.wrapping_as::<isize>() + delta;
    list[next
        .rem_euclid(list.len().wrapping_as::<isize>())
        .wrapping_as::<usize>()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycling_wraps_at_both_ends() {
        assert_eq!(step(&['a', 'b', 'c'], 'c', 1), 'a');
        assert_eq!(step(&['a', 'b', 'c'], 'a', -1), 'c');
        assert_eq!(step(&['a', 'b', 'c'], 'x', 1), 'b');
    }
}

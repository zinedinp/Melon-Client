//! How much of a `progress` op shows: smooth or in steps, filling or
//! shrinking (JEI's `IDrawableAnimated`, inverted or with its own timer).

use miraculix::cast::Cast;

/// The length in GUI pixels of `full` that shows `time` ticks into a cycle of `ticks`.
pub(crate) fn shown_length(full: f32, time: f32, ticks: u32, shrink: bool, steps: &[f32]) -> f32 {
    let part = (time / ticks.max(1).nearest_as::<f32>()).clamp(0.0, 1.0);
    if let Some(last) = steps.len().checked_sub(1) {
        let index = (part * steps.len().nearest_as::<f32>())
            .floor()
            .saturating_as::<usize>()
            .min(last);
        let index = if shrink { last - index } else { index };
        return steps[index].clamp(0.0, full);
    }
    let part = if shrink { 1.0 - part } else { part };
    (full * part).ceil().clamp(0.0, full)
}

#[cfg(test)]
mod tests {
    use super::shown_length;

    #[test]
    fn a_smooth_fill_grows_and_a_shrinking_one_burns_down() {
        assert_eq!(shown_length(14.0, 0.0, 100, false, &[]), 0.0);
        assert_eq!(shown_length(14.0, 50.0, 100, false, &[]), 7.0);
        assert_eq!(shown_length(14.0, 99.9, 100, false, &[]), 14.0);
        // JEI's flame: full at the start of the cycle, empty at its end.
        assert_eq!(shown_length(14.0, 0.0, 100, true, &[]), 14.0);
        assert_eq!(shown_length(14.0, 50.0, 100, true, &[]), 7.0);
        assert_eq!(shown_length(14.0, 100.0, 100, true, &[]), 0.0);
    }

    #[test]
    fn steps_take_equal_shares_of_the_cycle() {
        // The brewing stand's bubbles: seven lengths over 14 ticks, 2 each.
        let bubbles = [0.0, 6.0, 11.0, 16.0, 20.0, 24.0, 29.0];
        let at = |time: f32, shrink| shown_length(29.0, time, 14, shrink, &bubbles);
        assert_eq!(at(0.0, false), 0.0);
        assert_eq!(at(1.9, false), 0.0);
        assert_eq!(at(2.5, false), 6.0);
        assert_eq!(at(13.9, false), 29.0);
        // Shrinking plays them backwards.
        assert_eq!(at(0.0, true), 29.0);
        assert_eq!(at(13.9, true), 0.0);
        // Lengths past the sprite are cut to it.
        assert_eq!(shown_length(10.0, 0.0, 10, false, &[40.0]), 10.0);
    }
}

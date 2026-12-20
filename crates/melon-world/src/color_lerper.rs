//! `ColorLerper`: colours that run through the dyes.

use miraculix::cast::Cast;
use pumpkin_data::dye_color::DyeColor;

/// `MUSIC_NOTE_DYES`.
const MUSIC_NOTE_DYES: [DyeColor; 12] = [
    DyeColor::White,
    DyeColor::LightGray,
    DyeColor::LightBlue,
    DyeColor::Blue,
    DyeColor::Cyan,
    DyeColor::Green,
    DyeColor::Lime,
    DyeColor::Yellow,
    DyeColor::Orange,
    DyeColor::Pink,
    DyeColor::Red,
    DyeColor::Magenta,
];

/// `getLerpedColor(MUSIC_NOTE, tick)`.
#[must_use]
pub fn music_note(tick: i32) -> [f32; 3] {
    let dye = |i: i32| MUSIC_NOTE_DYES[i.rem_euclid(12).unsigned_abs() as usize];
    lerped(tick.nearest_as::<f32>(), 30, |i| modified(dye(i), 1.25))
}

/// `getLerpedColor`: `color` gives the n-th colour, each lasting `duration` ticks.
pub(crate) fn lerped(tick: f32, duration: i32, color: impl Fn(i32) -> [f32; 3]) -> [f32; 3] {
    let whole = tick.floor().saturating_as::<i32>();
    let step = whole / duration;
    let sub_step = ((whole % duration).nearest_as::<f32>() + (tick - tick.floor()))
        / duration.nearest_as::<f32>();
    let (from, to) = (color(step), color(step + 1));
    std::array::from_fn(|i| {
        let (a, b) = (
            (from[i] * 255.0).round().saturating_as::<i32>(),
            (to[i] * 255.0).round().saturating_as::<i32>(),
        );
        (a + (sub_step * (b - a).nearest_as::<f32>())
            .floor()
            .saturating_as::<i32>())
        .nearest_as::<f32>()
            / 255.0
    })
}

/// `getModifiedColor`.
pub(crate) fn modified(color: DyeColor, brightness: f32) -> [f32; 3] {
    if color == DyeColor::White {
        return [230.0 / 255.0; 3];
    }
    let src = color.texture_diffuse_color();
    [16, 8, 0].map(|shift| {
        (((src >> shift) & 0xFF).nearest_as::<f32>() * brightness)
            .floor()
            .min(255.0)
            / 255.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_music_note_starts_white_and_comes_round() {
        assert_eq!(music_note(0), [230.0 / 255.0; 3]);
        assert_eq!(music_note(30), modified(DyeColor::LightGray, 1.25));
        assert_eq!(music_note(30 * 12), music_note(0));
    }
}

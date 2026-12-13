//! Vanilla `SplashManager` / `SplashRenderer` (rotated yellow text by the logo).

use melon_assets::assets::Assets;
use melon_base::gfx::quad::Transform2D;
use melon_core::math::angle::{self, PI, TAU};
use melon_core::util::random::{JavaRandom, java_string_hash};
use miraculix::cast::Cast;
use std::sync::{LazyLock, Mutex, PoisonError};

const FILTERED_HASH: i32 = 125_780_783;
const WIDTH_OFFSET: f32 = 123.0;
const HEIGHT_OFFSET: f32 = 69.0;
const TEXT_ANGLE: f32 = -PI / 9.0;

/// `SplashManager.prepare`: each line trimmed, the one with the filtered
/// hash left out.
#[must_use]
pub fn load_splashes(assets: &Assets) -> Vec<String> {
    let Some(bytes) = melon_assets::assets::resource(assets.root(), "texts", "splashes", "txt")
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    text.lines()
        .map(|line| line.trim().to_owned())
        .filter(|line| java_string_hash(line) != FILTERED_HASH)
        .collect()
}

/// `SplashManager.RANDOM`: one for the whole game.
static RANDOM: LazyLock<Mutex<JavaRandom>> = LazyLock::new(|| Mutex::new(JavaRandom::create()));

/// `SplashManager.getSplash` on `(month, day)` (`SpecialDates.dayNow`):
/// the holidays' own, else with a `username` first a 1-in-N
/// `"<PLAYERNAME> IS YOU"`, else a second draw for the line. `None` without
/// lines to pick from.
pub(crate) fn pick_splash(
    splashes: &[String],
    username: Option<&str>,
    (month, day): (u32, u32),
) -> Option<String> {
    let holiday = match (month, day) {
        (12, 24) => Some("Merry X-mas!"),
        (1, 1) => Some("Happy new year!"),
        (10, 31) => Some("OOoooOOOoooo! Spooky!"),
        _ => None,
    };
    if let Some(text) = holiday {
        return Some(text.to_owned());
    }
    let size = i32::try_from(splashes.len())
        .ok()
        .filter(|&size| size > 0)?;
    let mut random = RANDOM.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(name) = username
        && random.next_int(size) == 42
    {
        return Some(format!("{} IS YOU", name.to_uppercase()));
    }
    Some(splashes[usize::try_from(random.next_int(size)).unwrap_or(0)].clone())
}

/// Vanilla `1.8F - |sin(t)| * 0.1F` pulse (one cycle per second).
#[must_use]
pub fn transform(virtual_width: f32, text_width: f32, time_ms: u128) -> Transform2D {
    let t = (time_ms % 1000).nearest_as::<f32>() / 1000.0;
    let phase = 1.8 - angle::sin(t * TAU).abs() * 0.1;
    let scale = phase * 100.0 / (text_width + 32.0);
    Transform2D {
        translate: [virtual_width / 2.0 + WIDTH_OFFSET, HEIGHT_OFFSET],
        sin_cos: angle::sin_cos(TEXT_ANGLE),
        scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holidays_have_their_own_splash() {
        let lines = ["a".to_owned()];
        let pick = |date| pick_splash(&lines, Some("Steve"), date);
        assert_eq!(pick((12, 24)).as_deref(), Some("Merry X-mas!"));
        assert_eq!(pick((1, 1)).as_deref(), Some("Happy new year!"));
        assert_eq!(pick((10, 31)).as_deref(), Some("OOoooOOOoooo! Spooky!"));
        // Only Christmas Eve: the 25th is an ordinary day for the splash.
        assert_eq!(pick((12, 25)).as_deref(), Some("a"));
        assert_eq!(
            pick_splash(&[], None, (12, 24)).as_deref(),
            Some("Merry X-mas!")
        );
        assert_eq!(pick_splash(&[], None, (6, 1)), None);
    }

    /// With 43 or more lines and a name, the 43rd draw is the player.
    #[test]
    fn the_player_is_one_of_the_splashes() {
        let lines: Vec<String> = (0..50).map(|i| i.to_string()).collect();
        let named = (0..5000)
            .filter_map(|_| pick_splash(&lines, Some("Alex"), (6, 1)))
            .any(|splash| splash == "ALEX IS YOU");
        assert!(named);
        let unnamed = (0..5000)
            .filter_map(|_| pick_splash(&lines, None, (6, 1)))
            .any(|splash| splash.ends_with("IS YOU"));
        assert!(!unnamed);
    }
}

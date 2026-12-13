//! A Realm's worlds: what the Configure World screen (`configure/`) and the main flow open
//! through [`super::hooks`].
//!
//! - [`tasks`]: `RestoreTask`, `DownloadTask`, `ResettingTemplateWorldTask`, `SwitchSlotTask`,
//!   `SwitchMinigameTask`.
//! - [`reset`]: `RealmsResetWorldScreen` (`forNewRealm`, `forEmptySlot`, `forResetSlot`).
//! - [`create_flow`]: `RealmsCreateWorldFlow`, a new world made in Melon's Create World
//!   screen and uploaded.
//! - [`template`] has `RealmsSelectWorldTemplateScreen`.
//! - [`select_file`]: `RealmsSelectFileToUploadScreen`; [`upload`]: `RealmsUploadScreen`.
//!   (`UploadResult` is the service layer's.)
//! - [`download`] has `RealmsDownloadLatestWorldScreen`.
//! - [`backup`]: `RealmsBackupScreen`, `RealmsBackupInfoScreen`.
//! - [`broken`] has `RealmsBrokenWorldScreen`.

pub mod backup;
pub mod broken;
pub mod create_flow;
pub mod download;
pub mod reset;
pub mod select_file;
pub mod tasks;
pub mod template;
pub mod upload;

use std::time::Instant;

use melon_net::singleplayer::{Difficulty, WorldCreationMode};
use melon_services::realms::dto::{RealmsSetting, RealmsSlot, RealmsWorldOptions};
use miraculix::cast::Cast;

use crate::screen::ScreenAction;
use crate::screens::realms::common::screen::{COLOR_GRAY, rgb};
use crate::widgets::{Rect, Ui};

/// The progress screens' `BAR_WIDTH`, `BAR_TOP`, `BAR_BOTTOM` (and `BAR_BORDER` 1).
const BAR_WIDTH: f32 = 200.0;
const BAR_TOP: f32 = 80.0;
const BAR_BOTTOM: f32 = 95.0;
/// The progress screens' `DOTS`, one step every 10 ticks.
const DOTS: [&str; 4] = ["", ".", ". .", ". . ."];

/// `DOTS[tickCount / 10 % DOTS.length]` for a screen that opened at `since`.
#[must_use]
fn dots(since: Instant) -> &'static str {
    let steps = since.elapsed().as_millis() / 500;
    DOTS[(steps % 4).wrapping_as::<usize>()]
}

/// `String.format(Locale.ROOT, "%.1f", fraction * 100.0)`.
#[must_use]
fn percent(fraction: f64) -> String {
    format!("{:.1}", fraction * 100.0)
}

/// `extractProgressBar`: the white border and gray bar `fraction` of 200 across, centred, from
/// y 79 to 96; the caller centres the percentage on y 84.
fn draw_progress_bar(ui: &mut Ui, width: f32, fraction: f64) {
    let left = ((width - BAR_WIDTH) / 2.0).trunc();
    let filled = (f64::from(BAR_WIDTH) * fraction)
        .round()
        .nearest_as::<f32>();
    let right = left + filled;
    ui.fill(
        Rect::new(
            left - 1.0,
            BAR_TOP - 1.0,
            right - left + 2.0,
            BAR_BOTTOM - BAR_TOP + 2.0,
        ),
        [1.0; 4],
    );
    ui.fill(
        Rect::new(left, BAR_TOP, right - left, BAR_BOTTOM - BAR_TOP),
        rgb(COLOR_GRAY),
    );
}

/// `GameType.getId` of a Melon world's mode: Hardcore is Survival.
#[must_use]
fn game_type_id(mode: WorldCreationMode) -> i32 {
    match mode {
        WorldCreationMode::Survival | WorldCreationMode::Hardcore => 0,
        WorldCreationMode::Creative => 1,
        WorldCreationMode::Adventure => 2,
    }
}

/// `Difficulty.getId`.
#[must_use]
fn difficulty_id(difficulty: Difficulty) -> i32 {
    match difficulty {
        Difficulty::Peaceful => 0,
        Difficulty::Easy => 1,
        Difficulty::Normal => 2,
        Difficulty::Hard => 3,
    }
}

/// `new RealmsSlot(slot, RealmsWorldOptions.createFromSettings(levelSettings, version),
/// List.of(RealmsSetting.hardcoreSetting(hardcore)))`: a world's slot as it is uploaded. A
/// hardcore world is Hard (`WorldCreationUiState` locks it there).
#[must_use]
fn upload_slot(
    slot: i32,
    mode: WorldCreationMode,
    difficulty: Difficulty,
    name: &str,
    version: &str,
) -> RealmsSlot {
    let hardcore = mode == WorldCreationMode::Hardcore;
    let difficulty = if hardcore {
        Difficulty::Hard
    } else {
        difficulty
    };
    RealmsSlot {
        slot_id: slot,
        options: RealmsWorldOptions::create_defaults_with(
            game_type_id(mode),
            difficulty_id(difficulty),
            version,
            name,
        ),
        settings: vec![RealmsSetting::hardcore_setting(hardcore)],
    }
}

/// A screen opened over this one, opened in its place instead (vanilla's `setScreen` from a
/// screen that goes away).
#[must_use]
fn replacing(action: ScreenAction) -> ScreenAction {
    match action {
        ScreenAction::Open(screen) => ScreenAction::Replace(screen),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploaded_slots_carry_the_worlds_settings() {
        let slot = upload_slot(
            2,
            WorldCreationMode::Hardcore,
            Difficulty::Easy,
            "Home",
            "26.4",
        );
        assert_eq!(slot.slot_id, 2);
        assert_eq!(slot.options.game_mode, 0);
        assert_eq!(slot.options.difficulty, 3);
        assert_eq!(slot.options.raw_slot_name, "Home");
        assert_eq!(slot.options.version, "26.4");
        assert!(slot.is_hardcore());
        let creative = upload_slot(1, WorldCreationMode::Creative, Difficulty::Peaceful, "", "");
        assert_eq!(
            (creative.options.game_mode, creative.options.difficulty),
            (1, 0)
        );
        assert!(!creative.is_hardcore());
        assert_eq!(game_type_id(WorldCreationMode::Adventure), 2);
    }

    #[test]
    fn progress_reads_like_vanilla() {
        assert_eq!(percent(0.0), "0.0");
        assert_eq!(percent(0.4567), "45.7");
        assert_eq!(percent(1.0), "100.0");
        assert!(matches!(replacing(ScreenAction::Back), ScreenAction::Back));
    }
}

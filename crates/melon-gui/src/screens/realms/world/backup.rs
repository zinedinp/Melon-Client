//! `RealmsBackupScreen`: a slot's backups, each restorable and with what changed since the one
//! before it (`RealmsBackupInfoScreen`), and the latest world's download.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use melon_net::singleplayer::datetime;
use melon_services::realms::RealmsMessage;
use melon_services::realms::dto::{Backup, BackupList, RealmsServer, WorldType};
use miraculix::cast::Cast;

use super::download::RealmsDownloadLatestWorldScreen;
use super::tasks::{download_task, restore_task};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::realms::common::FlowDone;
use crate::screens::realms::common::error::RealmsGenericErrorScreen;
use crate::screens::realms::common::list::{RowClick, RowList, content};
use crate::screens::realms::common::popup;
use crate::screens::realms::common::screen::{
    COLOR_DARK_GRAY, COLOR_GREEN, COLOR_LIGHT_GRAY, COLOR_WHITE, rgb, rgb3,
};
use crate::screens::realms::common::session::Realms;
use crate::screens::realms::common::task::RealmsLongRunningMcoTaskScreen;
use crate::screens::realms::common::text::{RealmsText, message_component};
use crate::screens::realms::common::util::{Pending, age_presentation_since, spawn_named};
use crate::text::StyledText;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, SPACING};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

/// `UPLOADED_KEY`.
const UPLOADED_KEY: &str = "uploaded";
/// `HAS_CHANGES_TOOLTIP`, `RESTORE_TOOLTIP`.
const CHANGES: &str = "mco.backup.changes.tooltip";
const RESTORE: &str = "mco.backup.button.restore";
/// `BackupObjectSelectionList`'s row width and `ITEM_HEIGHT`.
const ROW_W: f32 = 300.0;
const ITEM_HEIGHT: f32 = 36.0;
/// `PADDING` between the row buttons, and their extra width.
const PADDING: f32 = 8.0;
/// `BackupInfoList`: `AbstractSelectionList`'s default row width, item height 36.
const INFO_ROW_W: f32 = 220.0;
/// The value's offset under the key in a backup info row.
const INFO_VALUE_Y: f32 = 12.0;

/// `lastModifiedDate()` in epoch milliseconds.
fn millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis().saturating_as::<i64>())
}

/// `SHORT_DATE_FORMAT.format(backup.lastModifiedDate())`.
fn short_date(backup: &Backup) -> String {
    datetime::short(millis(backup.last_modified))
}

/// `Entry.populateChangeList` for every backup, newest first: what changed against the next
/// older backup (an `uploaded` key always counts, with the backup's date as its value, and
/// marks it `uploadedVersion`). The oldest backup has no changes.
pub fn populate_change_lists(backups: &mut [Backup], date: impl Fn(&Backup) -> String) {
    for index in 0..backups.len() {
        let Some(older) = backups.get(index + 1).map(|older| older.metadata.clone()) else {
            continue;
        };
        let Some(backup) = backups.get_mut(index) else {
            continue;
        };
        let keys: Vec<String> = backup.metadata.keys().cloned().collect();
        for key in keys {
            let changed = key.contains(UPLOADED_KEY)
                || older
                    .get(&key)
                    .is_none_or(|old| backup.metadata.get(&key) != Some(old));
            if !changed {
                continue;
            }
            // `addToChangeList`.
            if key.contains(UPLOADED_KEY) {
                let uploaded = date(backup);
                backup.change_list.insert(key, uploaded);
                backup.uploaded_version = true;
            } else {
                let value = backup.metadata.get(&key).cloned().unwrap_or_default();
                backup.change_list.insert(key, value);
            }
        }
    }
}

/// `BackupInfoListEntry.translateKey`.
#[must_use]
pub fn info_key(key: &str) -> &'static str {
    match key {
        "template_name" => "mco.backup.entry.templateName",
        "game_difficulty" => "mco.backup.entry.gameDifficulty",
        "name" => "mco.backup.entry.name",
        "game_server_version" => "mco.backup.entry.gameServerVersion",
        "uploaded" => "mco.backup.entry.uploaded",
        "enabled_packs" => "mco.backup.entry.enabledPack",
        "description" => "mco.backup.entry.description",
        "game_mode" => "mco.backup.entry.gameMode",
        "seed" => "mco.backup.entry.seed",
        "world_type" => "mco.backup.entry.worldType",
        _ => "mco.backup.entry.undefined",
    }
}

/// `RealmsBackupInfoScreen.UNKNOWN`.
const UNKNOWN: &str = "mco.backup.unknown";
/// `RealmsSlotOptionsScreen.GAME_MODES`' short names.
const GAME_MODES: [&str; 3] = [
    "selectWorld.gameMode.survival",
    "selectWorld.gameMode.creative",
    "selectWorld.gameMode.adventure",
];
/// `RealmsSlotOptionsScreen.DIFFICULTIES`' names.
const DIFFICULTIES: [&str; 4] = [
    "options.difficulty.peaceful",
    "options.difficulty.easy",
    "options.difficulty.normal",
    "options.difficulty.hard",
];
/// `RealmsServer.WorldType.values()`.
const WORLD_TYPES: [WorldType; 6] = [
    WorldType::Normal,
    WorldType::Minigame,
    WorldType::Adventuremap,
    WorldType::Experience,
    WorldType::Inspiration,
    WorldType::Unknown,
];

/// `list[Integer.parseInt(value)]`, else `mco.backup.unknown`.
fn indexed(list: &[&'static str], value: &str) -> RealmsMessage {
    let key = value
        .parse::<i32>()
        .ok()
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| list.get(index).copied())
        .unwrap_or(UNKNOWN);
    RealmsMessage::translatable(key)
}

/// `checkForSpecificMetadata(key, value)`.
#[must_use]
pub fn info_value(key: &str, value: &str) -> RealmsMessage {
    let lower = key.to_lowercase();
    if lower.contains("game") && lower.contains("mode") {
        indexed(&GAME_MODES, value)
    } else if lower.contains("game") && lower.contains("difficulty") {
        indexed(&DIFFICULTIES, value)
    } else if key == "world_type" {
        let upper = value.to_uppercase();
        let kind = WORLD_TYPES
            .into_iter()
            .find(|kind| kind.name() == upper)
            .unwrap_or(WorldType::Unknown);
        RealmsMessage::translatable(kind.display_name_key())
    } else {
        RealmsMessage::literal(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Download,
    Back,
}

/// A row's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowButton {
    Restore,
    Changes,
}

/// `RealmsBackupScreen`.
pub struct RealmsBackupScreen {
    session: Arc<Realms>,
    server: RealmsServer,
    slot: i32,
    done: FlowDone,
    fetch: Option<Pending<BackupList>>,
    backups: Vec<Backup>,
    /// `noBackups`: the fetch answered with none.
    no_backups: bool,
    list: RowList,
    widgets: WidgetSet<Id>,
    /// `8 + font.width(HAS_CHANGES_TOOLTIP)`: both row buttons' width.
    row_button_w: f32,
    width: f32,
    height: f32,
}

impl RealmsBackupScreen {
    /// `new RealmsBackupScreen(lastScreen, serverData, slotId)`, fetching the backups
    /// ("Realms-fetch-backups"). `done` fires after a restore.
    #[must_use]
    pub fn new(session: Arc<Realms>, server: RealmsServer, slot: i32, done: FlowDone) -> Self {
        let client = session.client();
        let realm_id = server.id;
        let fetch = spawn_named("Realms-fetch-backups", move || client.backups_for(realm_id));
        let mut widgets = WidgetSet::new()
            .with_button(
                Id::Download,
                Button::sized("mco.backup.button.download", BUTTON_W, BUTTON_H),
            )
            .with_button(Id::Back, Button::sized("gui.back", BUTTON_W, BUTTON_H));
        widgets.set_enabled(Id::Download, false);
        Self {
            session,
            server,
            slot,
            done,
            fetch: Some(fetch),
            backups: Vec::new(),
            no_backups: false,
            list: RowList::new(ROW_W, ITEM_HEIGHT),
            widgets,
            row_button_w: 0.0,
            width: 0.0,
            height: 0.0,
        }
    }

    /// The fetch's backups in: their changes found, Download on when there are any.
    fn set_backups(&mut self, mut backups: Vec<Backup>) {
        populate_change_lists(&mut backups, short_date);
        self.no_backups = backups.is_empty();
        self.widgets.set_enabled(Id::Download, !self.no_backups);
        self.list.set_heights(vec![ITEM_HEIGHT; backups.len()]);
        self.backups = backups;
    }

    /// The row buttons that row `index` has, right to left: Restore unless the realm expired,
    /// then the changes button when there are changes.
    fn row_buttons(&self, index: usize) -> Vec<(RowButton, Rect)> {
        let Some(backup) = self.backups.get(index) else {
            return Vec::new();
        };
        let row = content(self.list.row_rect(index));
        let middle = row.y + (row.h / 2.0).floor();
        let y = middle - 10.0;
        let mut offset = 0.0;
        let mut buttons = Vec::new();
        if !self.server.expired {
            offset += self.row_button_w + PADDING;
            buttons.push((
                RowButton::Restore,
                Rect::new(row.right() - offset, y, self.row_button_w, BUTTON_H),
            ));
        }
        if !backup.change_list.is_empty() {
            offset += self.row_button_w + PADDING;
            buttons.push((
                RowButton::Changes,
                Rect::new(row.right() - offset, y, self.row_button_w, BUTTON_H),
            ));
        }
        buttons
    }

    /// `downloadClicked`: the info popup, then `DownloadTask` named `name (slot name)`.
    fn download_clicked(&self, ctx: &ScreenContext) -> ScreenAction {
        let session = Arc::clone(&self.session);
        let realm_id = self.server.id;
        let slot = self.slot;
        let active = self.server.active_slot;
        let slot_name =
            RealmsText::from(self.server.slot(active).options.slot_name(active)).plain(ctx.lang);
        let name = format!(
            "{} ({slot_name})",
            self.server.name.as_deref().unwrap_or_default()
        );
        ScreenAction::open(popup::info(
            "mco.configure.world.restore.download.question.line1",
            move |_| {
                let session = Arc::clone(&session);
                let name = name.clone();
                ScreenAction::Replace(Box::new(RealmsLongRunningMcoTaskScreen::new(
                    vec![download_task(session.client(), realm_id, slot)],
                    move |download| match download {
                        Ok(download) => ScreenAction::Replace(Box::new(
                            RealmsDownloadLatestWorldScreen::new(session, download, name, None),
                        )),
                        Err(error) => ScreenAction::Replace(Box::new(
                            RealmsGenericErrorScreen::service(&error),
                        )),
                    },
                )))
            },
        ))
    }

    /// `Entry.restoreClicked`: the warning, then `RestoreTask`; done (and its error screen)
    /// go back to the Configure World screen.
    fn restore_clicked(&self, backup: &Backup) -> ScreenAction {
        let age = age_presentation_since(backup.last_modified);
        let message = RealmsMessage::translatable_with(
            "mco.configure.world.restore.question.line1",
            vec![RealmsMessage::literal(short_date(backup)), age],
        );
        let session = Arc::clone(&self.session);
        let realm_id = self.server.id;
        let backup_id = backup.backup_id.clone();
        let done = self.done.clone();
        ScreenAction::open(popup::warning(message, move |_| {
            let done = done.clone();
            ScreenAction::Replace(Box::new(RealmsLongRunningMcoTaskScreen::new(
                vec![restore_task(session.client(), realm_id, backup_id.clone())],
                move |restored| match restored {
                    Ok(()) => {
                        done.finish();
                        ScreenAction::Back
                    }
                    Err(error) => ScreenAction::Replace(Box::new(
                        RealmsGenericErrorScreen::service(&error).then(move |_| {
                            done.finish();
                            ScreenAction::Back
                        }),
                    )),
                },
            )))
        }))
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Download => self.download_clicked(ctx),
            Id::Back => ScreenAction::Back,
        }
    }

    fn line(message: &RealmsMessage, ctx: &ScreenContext) -> StyledText {
        StyledText::from_component(&message_component(message, ctx.lang), ctx.lang)
    }
}

impl Screen for RealmsBackupScreen {
    /// The title header, the list, Download and Back 8 apart in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        self.height = height;
        self.row_button_w = PADDING + ctx.assets.font.text_width(ctx.lang.get(CHANGES));
        let layout = HeaderFooter::DEFAULT;
        self.list
            .set_bounds(layout.top(), layout.bottom(height), width);
        self.widgets.centered_row(
            &[Id::Download, Id::Back],
            width,
            layout.footer_button_y(height),
            SPACING,
        );
    }

    fn poll(&mut self) -> ScreenAction {
        if let Some(fetch) = &mut self.fetch
            && let Some(answer) = fetch.poll()
        {
            self.fetch = None;
            match answer {
                Ok(list) => self.set_backups(list.backups),
                Err(error) => melon_base::warn!("Couldn't request backups: {error}"),
            }
        }
        self.done.unwind()
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.list.on_mouse_move(x, y);
        self.widgets.hover(x, y);
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.list.on_scroll(delta);
    }

    fn cursor(&self) -> CursorKind {
        let (x, y) = self.list.mouse();
        let on_row_button = self.list.hovered().is_some_and(|index| {
            self.row_buttons(index)
                .iter()
                .any(|(_, rect)| rect.contains(x, y))
        });
        if on_row_button {
            return CursorKind::Pointer;
        }
        self.widgets
            .cursor()
            .or_else(|| self.list.cursor())
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        let RowClick::Row { index, .. } = self.list.on_click(x, y) else {
            return ScreenAction::None;
        };
        let hit = self
            .row_buttons(index)
            .into_iter()
            .find(|(_, rect)| rect.contains(x, y));
        let Some((button, _)) = hit else {
            return ScreenAction::None;
        };
        let Some(backup) = self.backups.get(index).cloned() else {
            return ScreenAction::None;
        };
        ctx.click();
        match button {
            RowButton::Restore => self.restore_clicked(&backup),
            RowButton::Changes => ScreenAction::open(RealmsBackupInfoScreen::new(&backup)),
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        let title = ui.tr("mco.configure.world.backup");
        ui.centered(title, center, HeaderFooter::DEFAULT.title_y(), [1.0; 4]);

        let (mouse_x, mouse_y) = self.list.mouse();
        self.list.draw(
            ui,
            |_| false,
            |ui, index, rect, _| {
                let Some(backup) = self.backups.get(index) else {
                    return;
                };
                // `Entry.extractContent`.
                let row = content(rect);
                let middle = row.y + (row.h / 2.0).floor();
                let color = if backup.uploaded_version {
                    COLOR_GREEN
                } else {
                    COLOR_WHITE
                };
                let entry = Self::line(
                    &RealmsMessage::translatable_with(
                        "mco.backup.entry",
                        vec![age_presentation_since(backup.last_modified)],
                    ),
                    ctx,
                );
                ui.styled(&entry, row.x, middle - LINE_HEIGHT - 2.0, rgb3(color));
                ui.text(
                    &short_date(backup),
                    row.x,
                    middle + 2.0,
                    rgb(COLOR_DARK_GRAY),
                );
                for (button, area) in self.row_buttons(index) {
                    let label = match button {
                        RowButton::Restore => RESTORE,
                        RowButton::Changes => CHANGES,
                    };
                    let mut widget = Button::new(label, area.x, area.y, area.w, area.h);
                    widget.hovered = area.contains(mouse_x, mouse_y);
                    widget.draw(ui);
                }
            },
        );
        if self.no_backups {
            let label = ui.tr("mco.backup.nobackups");
            let top = HeaderFooter::DEFAULT.top();
            let bottom = HeaderFooter::DEFAULT.bottom(self.height);
            let y = top + ((bottom - top) / 2.0).floor() - (LINE_HEIGHT / 2.0).floor();
            ui.centered(label, center, y, [1.0; 4]);
        }
        self.widgets.draw(ui);
    }
}

/// `RealmsBackupInfoScreen`: a backup's change list, key over value.
pub struct RealmsBackupInfoScreen {
    /// `(translateKey(key), checkForSpecificMetadata(key, value))` per change.
    entries: Vec<(&'static str, RealmsMessage)>,
    list: RowList,
    widgets: WidgetSet<()>,
    width: f32,
}

impl RealmsBackupInfoScreen {
    /// `new RealmsBackupInfoScreen(lastScreen, backup)`.
    #[must_use]
    pub fn new(backup: &Backup) -> Self {
        let entries = info_entries(&backup.change_list);
        let mut list = RowList::new(INFO_ROW_W, ITEM_HEIGHT);
        list.set_heights(vec![ITEM_HEIGHT; entries.len()]);
        Self {
            entries,
            list,
            widgets: WidgetSet::new()
                .with_button((), Button::sized("gui.back", BUTTON_W, BUTTON_H)),
            width: 0.0,
        }
    }
}

/// The info list's entries, in the change list's order.
#[must_use]
pub fn info_entries(changes: &BTreeMap<String, String>) -> Vec<(&'static str, RealmsMessage)> {
    changes
        .iter()
        .map(|(key, value)| (info_key(key), info_value(key, value)))
        .collect()
}

impl Screen for RealmsBackupInfoScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let layout = HeaderFooter::DEFAULT;
        self.list
            .set_bounds(layout.top(), layout.bottom(height), width);
        self.widgets.set_position(
            (),
            ((width - BUTTON_W) / 2.0).floor(),
            layout.footer_button_y(height),
        );
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.list.on_mouse_move(x, y);
        self.widgets.hover(x, y);
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.list.on_scroll(delta);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets
            .cursor()
            .or_else(|| self.list.cursor())
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.widgets.click(x, y).is_some() {
            ctx.click();
            return ScreenAction::Back;
        }
        if let RowClick::Row { index, .. } = self.list.on_click(x, y) {
            self.list.select(Some(index));
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        let delta = match event {
            TextEvent::Up => Some(-1),
            TextEvent::Down => Some(1),
            _ => None,
        };
        if let Some(delta) = delta {
            if self.list.move_selection(delta, |_| true) {
                self.widgets.blur();
            }
            return ScreenAction::None;
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(()) => {
                ctx.click();
                ScreenAction::Back
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let title = ui.tr("mco.configure.world.backup");
        ui.centered(
            title,
            (self.width / 2.0).floor(),
            HeaderFooter::DEFAULT.title_y(),
            [1.0; 4],
        );
        self.list.draw(
            ui,
            |_| true,
            |ui, index, rect, _| {
                let Some((key, value)) = self.entries.get(index) else {
                    return;
                };
                // `BackupInfoListEntry.extractContent`.
                let row = content(rect);
                let key = ui.tr(key);
                ui.text(key, row.x, row.y, rgb(COLOR_LIGHT_GRAY));
                let value = RealmsBackupScreen::line(value, ctx);
                ui.styled(&value, row.x, row.y + INFO_VALUE_Y, [1.0; 3]);
            },
        );
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn backup(id: &str, metadata: &[(&str, &str)]) -> Backup {
        Backup {
            backup_id: id.into(),
            last_modified: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            size: 0,
            uploaded_version: false,
            metadata: metadata
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            change_list: BTreeMap::new(),
        }
    }

    #[test]
    fn changes_are_against_the_next_older_backup() {
        let mut backups = vec![
            backup(
                "new",
                &[("game_mode", "1"), ("name", "Home"), ("seed", "42")],
            ),
            backup(
                "middle",
                &[("game_mode", "0"), ("name", "Home"), ("uploaded", "true")],
            ),
            backup("old", &[("game_mode", "0"), ("name", "Old")]),
        ];
        populate_change_lists(&mut backups, |backup| {
            format!("date of {}", backup.backup_id)
        });

        let newest = &backups[0].change_list;
        assert_eq!(newest.get("game_mode").map(String::as_str), Some("1"));
        // `seed` is new against the older backup; `name` didn't change.
        assert_eq!(newest.get("seed").map(String::as_str), Some("42"));
        assert!(!newest.contains_key("name"));
        assert!(!backups[0].uploaded_version);

        let middle = &backups[1];
        assert_eq!(
            middle.change_list.get("uploaded").map(String::as_str),
            Some("date of middle")
        );
        assert_eq!(
            middle.change_list.get("name").map(String::as_str),
            Some("Home")
        );
        assert!(!middle.change_list.contains_key("game_mode"));
        assert!(middle.uploaded_version);

        // The oldest has nothing to compare with.
        assert!(backups[2].change_list.is_empty());
    }

    #[test]
    fn the_info_screen_names_keys_and_values_like_vanilla() {
        assert_eq!(info_key("game_mode"), "mco.backup.entry.gameMode");
        assert_eq!(info_key("enabled_packs"), "mco.backup.entry.enabledPack");
        assert_eq!(info_key("mystery"), "mco.backup.entry.undefined");

        assert_eq!(
            info_value("game_mode", "1"),
            RealmsMessage::translatable("selectWorld.gameMode.creative")
        );
        assert_eq!(
            info_value("game_mode", "7"),
            RealmsMessage::translatable(UNKNOWN)
        );
        assert_eq!(
            info_value("game_difficulty", "3"),
            RealmsMessage::translatable("options.difficulty.hard")
        );
        assert_eq!(
            info_value("game_difficulty", "hard"),
            RealmsMessage::translatable(UNKNOWN)
        );
        assert_eq!(
            info_value("world_type", "adventureMap"),
            RealmsMessage::translatable("mco.backup.entry.worldType.adventureMap")
        );
        assert_eq!(
            info_value("world_type", "flat"),
            RealmsMessage::translatable("mco.backup.entry.worldType.unknown")
        );
        assert_eq!(info_value("seed", "42"), RealmsMessage::literal("42"));

        let mut changes = BTreeMap::new();
        changes.insert("seed".to_owned(), "42".to_owned());
        changes.insert("game_mode".to_owned(), "2".to_owned());
        assert_eq!(
            info_entries(&changes),
            vec![
                (
                    "mco.backup.entry.gameMode",
                    RealmsMessage::translatable("selectWorld.gameMode.adventure")
                ),
                ("mco.backup.entry.seed", RealmsMessage::literal("42")),
            ]
        );
    }
}

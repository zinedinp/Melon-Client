//! `RealmsSelectFileToUploadScreen`: the singleplayer worlds (`WorldSelectionList` in its
//! `UPLOAD_WORLD` mode), searchable, one of which goes up into the slot.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use image::RgbaImage;
use melon_base::gfx::TextureId;
use melon_net::singleplayer::{self, WorldEntry};

use super::upload::RealmsUploadScreen;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::menu::singleplayer::{clip, id_and_date, info_text, read_icons};
use crate::screens::realms::common::FlowDone;
use crate::screens::realms::common::session::Realms;
use crate::screens::realms::create_realm::RealmCreationTask;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, SPACING};
use crate::widgets::row_icon;
use crate::widgets::scroll_list::{ListClick, ScrollList};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

/// `new HeaderAndFooterLayout(this, 8 + 9 + 8 + 20 + 4, 33)`.
const LAYOUT: HeaderFooter = HeaderFooter::new(8.0 + 9.0 + 8.0 + 20.0 + 4.0, 33.0);
/// The header's `spacing(4)`.
const HEADER_SPACING: f32 = 4.0;
/// The search box: `new EditBox(font, width / 2 - 100, 22, 200, 20, ...)`.
const SEARCH_W: f32 = 200.0;
/// `WorldSelectionList`'s `getRowWidth()` and item height.
const ROW_W: f32 = 270.0;
const ROW_H: f32 = 36.0;
/// `WorldListEntry`'s text after the 32 icon and 3, and its right margin.
const TEXT_GAP: f32 = 3.0;
const TEXT_MARGIN: f32 = 2.0;
/// The info lines' gray (`-8355712`).
const DETAIL_COLOR: [f32; 4] = [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Search,
    Upload,
    Back,
}

/// `LevelSummary.canUpload` in Melon's terms: a world with a `level.dat` (one that was
/// played); vanilla's locked and manual-conversion worlds don't occur.
#[must_use]
pub fn can_upload(game_dir: &std::path::Path, entry: &WorldEntry) -> bool {
    singleplayer::world_dir(game_dir, &entry.folder)
        .join("level.dat")
        .is_file()
}

/// `WorldSelectionList.fillLevels(filter, levels)`'s filter: the name or folder contains the
/// search, ignoring case.
#[must_use]
pub fn matches_filter(entry: &WorldEntry, filter: &str) -> bool {
    let needle = filter.to_lowercase();
    needle.is_empty()
        || entry.name.to_lowercase().contains(&needle)
        || entry.folder.to_lowercase().contains(&needle)
}

/// `RealmsSelectFileToUploadScreen`.
pub struct RealmsSelectFileToUploadScreen {
    session: Arc<Realms>,
    creation: Option<RealmCreationTask>,
    realm_id: i64,
    slot: i32,
    done: FlowDone,
    game_dir: PathBuf,
    /// The worlds that can go up, the last played first.
    worlds: Vec<WorldEntry>,
    /// `worlds` indices the search leaves; the list's rows.
    filtered: Vec<usize>,
    list: ScrollList,
    widgets: WidgetSet<Id>,
    pending_icons: Vec<(String, RgbaImage)>,
    icons: HashMap<String, TextureId>,
    width: f32,
}

impl RealmsSelectFileToUploadScreen {
    /// `new RealmsSelectFileToUploadScreen(realmCreationTask, realmId, slotId, lastScreen)`:
    /// the worlds in `ctx.game_dir/saves`.
    #[must_use]
    pub fn new(
        session: Arc<Realms>,
        creation: Option<RealmCreationTask>,
        realm_id: i64,
        slot: i32,
        done: FlowDone,
        ctx: &ScreenContext,
    ) -> Self {
        let worlds: Vec<WorldEntry> = singleplayer::list_worlds(ctx.game_dir)
            .into_iter()
            .filter(|entry| can_upload(ctx.game_dir, entry))
            .collect();
        let pending_icons = read_icons(ctx.game_dir, worlds.iter().map(|w| w.folder.as_str()));
        let mut widgets = WidgetSet::new()
            .with_field(
                Id::Search,
                EditBox::new_search("selectWorld.search", SEARCH_W, BUTTON_H),
            )
            .with_button(
                Id::Upload,
                Button::sized("mco.upload.button.name", BUTTON_W, BUTTON_H),
            )
            .with_button(Id::Back, Button::sized("gui.back", BUTTON_W, BUTTON_H));
        // `setInitialFocus(searchBox)`.
        widgets.focus(Id::Search);
        let mut screen = Self {
            session,
            creation,
            realm_id,
            slot,
            done,
            game_dir: ctx.game_dir.to_path_buf(),
            worlds,
            filtered: Vec::new(),
            list: ScrollList::new(ROW_W, ROW_H),
            widgets,
            pending_icons,
            icons: HashMap::new(),
            width: 0.0,
        };
        screen.apply_filter();
        screen
    }

    fn apply_filter(&mut self) {
        let filter = self.widgets.field(Id::Search).value();
        self.filtered = self
            .worlds
            .iter()
            .enumerate()
            .filter(|(_, entry)| matches_filter(entry, &filter))
            .map(|(index, _)| index)
            .collect();
        self.list.set_len(self.filtered.len());
        self.list.select(None);
        self.update_button_state();
    }

    fn selected(&self) -> Option<&WorldEntry> {
        self.list
            .selected()
            .and_then(|row| self.filtered.get(row))
            .and_then(|index| self.worlds.get(*index))
    }

    /// `updateButtonState`.
    fn update_button_state(&mut self) {
        let any = self.selected().is_some();
        self.widgets.set_enabled(Id::Upload, any);
    }

    /// `upload(worldListEntry)`: the upload screen in place of this one.
    fn upload(&self) -> ScreenAction {
        let Some(entry) = self.selected() else {
            return ScreenAction::None;
        };
        ScreenAction::Replace(Box::new(RealmsUploadScreen::new(
            Arc::clone(&self.session),
            self.creation.clone(),
            self.realm_id,
            self.slot,
            self.done.clone(),
            entry.clone(),
            singleplayer::world_dir(&self.game_dir, &entry.folder),
        )))
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        match id {
            Id::Search => ScreenAction::None,
            Id::Upload => {
                ctx.click();
                self.upload()
            }
            Id::Back => {
                ctx.click();
                ScreenAction::Back
            }
        }
    }
}

impl Screen for RealmsSelectFileToUploadScreen {
    /// `init`: the title and the search box 4 apart in the header, the list, Upload and Back
    /// 8 apart in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let header_content = LINE_HEIGHT + HEADER_SPACING + BUTTON_H;
        let top = ((LAYOUT.header - header_content) / 2.0).floor();
        self.widgets.set_position(
            Id::Search,
            ((width - SEARCH_W) / 2.0).floor(),
            top + LINE_HEIGHT + HEADER_SPACING,
        );
        self.list
            .set_bounds(LAYOUT.top(), LAYOUT.bottom(height), width);
        self.widgets.centered_row(
            &[Id::Upload, Id::Back],
            width,
            LAYOUT.footer_button_y(height),
            SPACING,
        );
    }

    fn poll(&mut self) -> ScreenAction {
        self.done.unwind()
    }

    fn upload_images(&mut self, upload: &mut dyn FnMut(&RgbaImage) -> Option<TextureId>) {
        for (folder, image) in std::mem::take(&mut self.pending_icons) {
            if let Some(texture) = row_icon::upload_cached(&image, upload) {
                self.icons.insert(folder, texture);
            }
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
        self.list.on_mouse_move(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets
            .cursor()
            .or(self.list.cursor())
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        self.list.blur();
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        // `WorldListEntry.mouseClicked`: a double click uploads (no join arrow here).
        if let ListClick::Row { double, .. } = self.list.on_click(x, y) {
            self.update_button_state();
            if double {
                ctx.click();
                return self.upload();
            }
        }
        ScreenAction::None
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.list.on_scroll(delta);
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        let step = match event {
            TextEvent::Up => Some(-1),
            TextEvent::Down => Some(1),
            TextEvent::PageUp => Some(-self.list.page_rows()),
            TextEvent::PageDown => Some(self.list.page_rows()),
            _ => None,
        };
        if let Some(step) = step {
            if self.list.move_selection(step) {
                self.widgets.blur();
                self.update_button_state();
            }
            return ScreenAction::None;
        }
        // `WorldListEntry.keyPressed`: Enter on the selected world uploads it.
        if matches!(event, TextEvent::Enter)
            && self.list.is_focused()
            && self.list.selected().is_some()
        {
            ctx.click();
            return self.upload();
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            KeyResult::Edited(Id::Search) => {
                self.apply_filter();
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let header_content = LINE_HEIGHT + HEADER_SPACING + BUTTON_H;
        let top = ((LAYOUT.header - header_content) / 2.0).floor();
        let title = ui.tr("mco.upload.select.world.title");
        ui.centered(title, (self.width / 2.0).floor(), top, [1.0; 4]);

        if self.worlds.is_empty() {
            // `NoWorldsEntry`: `mco.upload.select.world.none` in the list.
            ui.list_background(self.list.top(), self.list.bottom());
            let text = ui.tr("mco.upload.select.world.none");
            let y = self.list.top() + 2.0 + (ROW_H / 2.0).floor() - 4.0;
            ui.centered(text, (self.width / 2.0).floor(), y, [1.0; 4]);
        } else {
            self.list.draw(ui, |ui, row, rect| {
                let Some(entry) = self
                    .filtered
                    .get(row)
                    .and_then(|index| self.worlds.get(*index))
                else {
                    return;
                };
                let icon = Rect::new(rect.x + 2.0, rect.y + 2.0, row_icon::SIZE, row_icon::SIZE);
                let text_x = icon.x + row_icon::SIZE + TEXT_GAP;
                let max_width = ROW_W - (text_x - rect.x) - TEXT_MARGIN;
                let name = clip(ui, &entry.name, max_width);
                ui.text(&name, text_x, icon.y + 1.0, [1.0; 4]);
                let id_line = clip(ui, &id_and_date(entry), max_width);
                ui.text(&id_line, text_x, icon.y + 12.0, DETAIL_COLOR);
                let info = info_text(ui, entry);
                if ui.styled_width(&info) > max_width {
                    let plain = clip(ui, &info.to_plain(), max_width);
                    ui.text(&plain, text_x, icon.y + 21.0, DETAIL_COLOR);
                } else {
                    let [r, g, b, _] = DETAIL_COLOR;
                    ui.styled(&info, text_x, icon.y + 21.0, [r, g, b]);
                }
                let texture = self
                    .icons
                    .get(&entry.folder)
                    .copied()
                    .unwrap_or(ui.assets.server_list.unknown_server);
                ui.sprite(texture, icon);
            });
        }
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_net::singleplayer::{Difficulty, WorldCreationMode, WorldType};

    fn entry(folder: &str, name: &str) -> WorldEntry {
        WorldEntry {
            last_played: -1,
            version: None,
            data_version: None,
            folder: folder.into(),
            name: name.into(),
            game_mode: WorldCreationMode::Survival,
            seed: String::new(),
            difficulty: Difficulty::Normal,
            allow_cheats: false,
            world_type: WorldType::Default,
            data_packs: Vec::new(),
        }
    }

    #[test]
    fn the_search_matches_names_and_folders() {
        let world = entry("survival_1", "My Island");
        assert!(matches_filter(&world, ""));
        assert!(matches_filter(&world, "island"));
        assert!(matches_filter(&world, "SURVIVAL"));
        assert!(!matches_filter(&world, "nether"));
    }

    #[test]
    fn only_played_worlds_can_go_up() {
        let game_dir =
            std::env::temp_dir().join(format!("melon-realms-upload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&game_dir);
        let played = singleplayer::world_dir(&game_dir, "played");
        std::fs::create_dir_all(&played).unwrap();
        std::fs::write(played.join("level.dat"), b"").unwrap();
        std::fs::create_dir_all(singleplayer::world_dir(&game_dir, "fresh")).unwrap();
        assert!(can_upload(&game_dir, &entry("played", "Played")));
        assert!(!can_upload(&game_dir, &entry("fresh", "Fresh")));
        let _ = std::fs::remove_dir_all(&game_dir);
    }
}

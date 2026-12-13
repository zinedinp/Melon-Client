//! Vanilla `SelectWorldScreen`.

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::menu::confirm_delete::confirm_delete_world;
use crate::screens::menu::connecting::ConnectingScreen;
use crate::screens::menu::create_world::CreateWorldScreen;
use crate::screens::menu::edit_world::EditWorldScreen;
use crate::text::font::LINE_HEIGHT;
use crate::text::{StyledText, TextStyle};
use crate::widgets::button::Button;
use crate::widgets::dialog::DialogScreen;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, SPACING, wide_column_left};
use crate::widgets::row_icon::{self, Layout, Moves};
use crate::widgets::scroll_list::{ListClick, ScrollList};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Label, Rect, Ui};
use image::RgbaImage;
use melon_base::gfx::TextureId;
use melon_net::join::Target;
use melon_net::singleplayer::{self, Upgrade, VersionStatus, WorldCreationMode, WorldEntry};
use std::collections::HashMap;
use std::path::Path;

const ROW_W: f32 = 270.0;
const ROW_H: f32 = 36.0;
/// `SelectWorldScreen`'s `HeaderAndFooterLayout(this, 8 + 9 + 8 + 20 + 4, 60)`.
const LAYOUT: HeaderFooter = HeaderFooter::new(49.0, 60.0);
/// Footer grid: 4 columns of 71 with `GridLayout.columnSpacing(8)`.
const COL_W: f32 = 71.0;
const GRID_W: f32 = COL_W * 4.0 + SPACING * 3.0;
/// `-8355712`: the grey of a world's folder line and its info line.
const DETAIL_RGB: [f32; 3] = [128.0 / 255.0; 3];
/// `Component.withColor(-65536)`: Hardcore in pure red.
const HARDCORE_RGB: [f32; 3] = [1.0, 0.0, 0.0];
/// `ChatFormatting.RED`: an older or incompatible world's version.
const RED_RGB: [f32; 3] = [1.0, 85.0 / 255.0, 85.0 / 255.0];
/// The backup prompt's question, like the delete prompt's.
const QUESTION_COLOR: [f32; 4] = [1.0, 0.5, 0.5, 1.0];
const WARNING_COLOR: [f32; 4] = [0.85, 0.85, 0.85, 1.0];
/// `BackupConfirmScreen`'s 150 wide buttons.
const BACKUP_BUTTON_W: f32 = 150.0;
const DETAIL_COLOR: [f32; 4] = [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0];
/// `WorldListEntry`.
const TEXT_GAP: f32 = 3.0;
const TEXT_MARGIN: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    Search,
    Play,
    Create,
    Edit,
    Delete,
    Recreate,
    Back,
}

/// The buttons that act on the selected world.
const NEEDS_SELECTION: [Id; 4] = [Id::Play, Id::Edit, Id::Delete, Id::Recreate];

pub(crate) struct SingleplayerScreen {
    entries: Vec<WorldEntry>,
    /// Visible `entries` indices after the search filter; the list's rows.
    filtered: Vec<usize>,
    list: ScrollList,
    widgets: WidgetSet<Id>,
    mouse: (f32, f32),
    /// `saves/<folder>/icon.png`s read but not yet on the GPU, by folder.
    pending_icons: Vec<(String, RgbaImage)>,
    /// The worlds' icon textures by folder; a world without one shows the default icon.
    icons: HashMap<String, TextureId>,
}

impl SingleplayerScreen {
    pub(crate) fn new(ctx: &ScreenContext) -> Self {
        let button = |label, w| Button::sized(label, w, BUTTON_H);
        let mut widgets = WidgetSet::new()
            .with_field(
                Id::Search,
                EditBox::new_search("gui.selectWorld.search", 200.0, BUTTON_H),
            )
            .with_button(Id::Play, button("selectWorld.select", BUTTON_W))
            .with_button(Id::Create, button("selectWorld.create", BUTTON_W))
            .with_button(Id::Edit, button("selectWorld.edit", COL_W))
            .with_button(Id::Delete, button("selectWorld.delete", COL_W))
            .with_button(Id::Recreate, button("selectWorld.recreate", COL_W))
            .with_button(Id::Back, button("gui.back", COL_W));
        widgets.focus(Id::Search);
        let mut screen = Self {
            entries: Vec::new(),
            filtered: Vec::new(),
            list: ScrollList::new(ROW_W, ROW_H),
            widgets,
            mouse: (-1.0, -1.0),
            pending_icons: Vec::new(),
            icons: HashMap::new(),
        };
        screen.reload(ctx);
        screen
    }

    /// Re-scans `saves/`, icons included.
    fn reload(&mut self, ctx: &ScreenContext) {
        self.entries = singleplayer::list_worlds(ctx.game_dir);
        self.icons.clear();
        let folders = self.entries.iter().map(|entry| entry.folder.as_str());
        self.pending_icons = read_icons(ctx.game_dir, folders);
        self.apply_filter();
    }

    fn selected(&self) -> Option<&WorldEntry> {
        self.list
            .selected()
            .map(|row| &self.entries[self.filtered[row]])
    }

    /// `SelectWorldScreen.joinWorld`: an older world asks to back up first, like
    /// `WorldOpenFlows.askForBackup` for `FILE_FIXING_REQUIRED`.
    fn play_selected(&self, ctx: &ScreenContext) -> ScreenAction {
        let Some(entry) = self.selected() else {
            return ScreenAction::None;
        };
        match entry.version_status() {
            VersionStatus::Current => join(entry, None, ctx),
            VersionStatus::Upgrade => ScreenAction::open(backup_prompt(entry)),
            VersionStatus::Incompatible => ScreenAction::None,
        }
    }

    /// `SelectWorldScreen.updateButtonStatus`: Play says `primaryActionMessage` and is off
    /// for an incompatible world.
    fn update_button_status(&mut self) {
        let status = self.selected().map(WorldEntry::version_status);
        for id in NEEDS_SELECTION {
            self.widgets.set_enabled(id, status.is_some());
        }
        self.widgets.set_enabled(
            Id::Play,
            status.is_some_and(|s| s != VersionStatus::Incompatible),
        );
        self.widgets.button_mut(Id::Play).label = Label::Key(play_label(status));
    }

    /// Row `row`'s 32x32 icon, inside `WorldListEntry`'s 2 px padding.
    fn icon_rect(&self, row: usize) -> Rect {
        let rect = self.list.row_rect(row);
        Rect::new(rect.x + 2.0, rect.y + 2.0, row_icon::SIZE, row_icon::SIZE)
    }

    /// The row whose join arrow the mouse is on.
    fn hovered_join(&self) -> Option<usize> {
        let row = self.list.row_at(self.mouse.0, self.mouse.1)?;
        row_icon::zone(self.icon_rect(row), self.mouse, Layout::Whole, Moves::NONE)?;
        Some(row)
    }

    fn apply_filter(&mut self) {
        let needle = self.widgets.field(Id::Search).value().to_lowercase();
        self.filtered = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                needle.is_empty()
                    || e.name.to_lowercase().contains(&needle)
                    || e.folder.to_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect();
        self.list.set_len(self.filtered.len());
        self.list.select(None);
        self.update_button_status();
    }

    fn press(&self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        if id == Id::Create {
            return ScreenAction::open(CreateWorldScreen::new_create(ctx));
        }
        if id == Id::Back {
            return ScreenAction::Back;
        }
        let Some(entry) = self.selected() else {
            return ScreenAction::None;
        };
        match id {
            Id::Play => self.play_selected(ctx),
            Id::Edit => ScreenAction::open(EditWorldScreen::new(entry, ctx)),
            Id::Delete => {
                let folder = entry.folder.clone();
                ScreenAction::open(confirm_delete_world(folder, &entry.name, ctx))
            }
            Id::Recreate => ScreenAction::open(CreateWorldScreen::new_recreate(entry, ctx)),
            Id::Search | Id::Create | Id::Back => ScreenAction::None,
        }
    }
}

/// `WorldListEntry.loadIcon` for each world in `folders`: its `icon.png` as on disk now.
pub(crate) fn read_icons<'a>(
    game_dir: &Path,
    folders: impl Iterator<Item = &'a str>,
) -> Vec<(String, RgbaImage)> {
    folders
        .filter_map(|folder| {
            let path = singleplayer::icon_path(game_dir, folder);
            if !path.is_file() {
                return None;
            }
            let image = image::open(&path)
                .ok()
                .map(image::DynamicImage::into_rgba8)
                .filter(row_icon::is_favicon);
            if image.is_none() {
                melon_base::warn!("Invalid icon for world {folder}");
            }
            Some((folder.to_owned(), image?))
        })
        .collect()
}

/// `LevelSummary.primaryActionMessage`.
fn play_label(status: Option<VersionStatus>) -> &'static str {
    if status == Some(VersionStatus::Upgrade) {
        "selectWorld.upgrade_and_play"
    } else {
        "selectWorld.select"
    }
}

/// Opens `entry` on the integrated server.
fn join(entry: &WorldEntry, upgrade: Option<Upgrade>, ctx: &ScreenContext) -> ScreenAction {
    let target = Target::World {
        save_path: singleplayer::world_dir(ctx.game_dir, &entry.folder),
        game_dir: ctx.game_dir.to_path_buf(),
        settings: entry.settings(),
        upgrade,
    };
    ScreenAction::open(ConnectingScreen::new(target, ctx))
}

/// `BackupConfirmScreen` for `FILE_FIXING_REQUIRED`: back up and upgrade, upgrade, or cancel.
fn backup_prompt(entry: &WorldEntry) -> DialogScreen {
    let choice = |upgrade| {
        let entry = entry.clone();
        move |ctx: &ScreenContext| match join(&entry, Some(upgrade), ctx) {
            ScreenAction::Open(screen) => ScreenAction::Replace(screen),
            other => other,
        }
    };
    DialogScreen::new()
        .line(
            "selectWorld.backupQuestion.file_fixing_required",
            QUESTION_COLOR,
        )
        .line(
            "selectWorld.backupWarning.file_fixing_required",
            WARNING_COLOR,
        )
        .button(
            "selectWorld.backupJoinConfirmButton",
            BACKUP_BUTTON_W,
            choice(Upgrade::BackUpFirst),
        )
        .button(
            "selectWorld.backupJoinSkipButton",
            BACKUP_BUTTON_W,
            choice(Upgrade::WithoutBackup),
        )
        .new_row()
        .button("gui.cancel", BACKUP_BUTTON_W, |_| ScreenAction::Back)
}

/// `StringWidget.setMaxWidth`'s clip.
pub(crate) fn clip(ui: &Ui, text: &str, width: f32) -> String {
    let font = ui.font();
    if font.text_width(text) <= width {
        return text.to_owned();
    }
    let room = width - font.text_width("...");
    let mut out = String::new();
    for c in text.chars() {
        out.push(c);
        if font.text_width(&out) > room {
            out.pop();
            break;
        }
    }
    out.push_str("...");
    out
}

/// The row's second line: `levelId (last played)`.
pub(crate) fn id_and_date(entry: &WorldEntry) -> String {
    if entry.last_played == -1 {
        entry.folder.clone()
    } else {
        format!(
            "{} ({})",
            entry.folder,
            singleplayer::datetime::short(entry.last_played)
        )
    }
}

/// `LevelSummary.createInfo`: an older world's version in red, an incompatible one only says so.
pub(crate) fn info_text(ui: &Ui, entry: &WorldEntry) -> StyledText {
    let grey = TextStyle::colored(DETAIL_RGB);
    let red = TextStyle::colored(RED_RGB);
    let mut text = StyledText::default();
    let status = entry.version_status();
    let version = entry
        .version
        .as_deref()
        .unwrap_or_else(|| ui.tr("selectWorld.versionUnknown"));
    if status == VersionStatus::Incompatible {
        let info = ui.lang.format("selectWorld.incompatible.info", &[version]);
        text.push(&info, &red);
        return text;
    }
    let mode = ui.tr(entry.game_mode.translation_key());
    if entry.game_mode == WorldCreationMode::Hardcore {
        text.push(mode, &TextStyle::colored(HARDCORE_RGB));
    } else {
        text.push(mode, &grey);
    }
    if entry.allow_cheats {
        text.push(", ", &grey);
        text.push(ui.tr("selectWorld.commands"), &grey);
    }
    if entry.version.is_some() {
        text.push(", ", &grey);
        text.push(ui.tr("selectWorld.version"), &grey);
        text.push(" ", &grey);
        let style = if status == VersionStatus::Upgrade {
            &red
        } else {
            &grey
        };
        text.push(version, style);
    }
    text
}

impl Screen for SingleplayerScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.widgets
            .set_position(Id::Search, wide_column_left(width), 8.0 + LINE_HEIGHT + 8.0);
        self.list
            .set_bounds(LAYOUT.top(), LAYOUT.bottom(height), width);

        let grid_x = ((width - GRID_W) / 2.0).floor();
        let row1_y = LAYOUT.footer_y(height, BUTTON_H * 2.0 + 4.0);
        let row2_y = row1_y + BUTTON_H + 4.0;
        self.widgets.set_position(Id::Play, grid_x, row1_y);
        self.widgets
            .set_position(Id::Create, grid_x + (COL_W + SPACING) * 2.0, row1_y);
        self.widgets.row(
            &[Id::Edit, Id::Delete, Id::Recreate, Id::Back],
            grid_x,
            row2_y,
            SPACING,
        );
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
        self.list.on_mouse_move(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets
            .cursor()
            .or(self.list.cursor())
            .or_else(|| self.hovered_join().map(|_| CursorKind::Pointer))
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        self.list.blur();
        match self.widgets.click(x, y) {
            Some(Id::Search) => return ScreenAction::None,
            Some(id) => return self.press(id, ctx),
            None => {}
        }
        let on_join_arrow = self.hovered_join().is_some();
        if let ListClick::Row { double, .. } = self.list.on_click(x, y) {
            self.update_button_status();
            if double || on_join_arrow {
                ctx.click();
                return self.play_selected(ctx);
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
                self.update_button_status();
            }
            return ScreenAction::None;
        }
        if matches!(event, TextEvent::Enter)
            && self.list.is_focused()
            && self.list.selected().is_some()
        {
            ctx.click();
            return self.play_selected(ctx);
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            KeyResult::Edited(_) => {
                self.apply_filter();
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let title = ui.tr("selectWorld.title");
        ui.title(title, 8.0);

        let hovered = self.list.row_at(self.mouse.0, self.mouse.1);
        self.list.draw(ui, |ui, row, rect| {
            let entry = &self.entries[self.filtered[row]];
            let icon = self.icon_rect(row);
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
                ui.styled(&info, text_x, icon.y + 21.0, DETAIL_RGB);
            }
            let texture = self
                .icons
                .get(&entry.folder)
                .copied()
                .unwrap_or(ui.assets.server_list.unknown_server);
            ui.sprite(texture, icon);
            if hovered == Some(row) {
                let zone = row_icon::zone(icon, self.mouse, Layout::Whole, Moves::NONE);
                let sprites = &ui.assets.world_row;
                row_icon::draw(ui, icon, sprites, zone, Moves::NONE);
            }
        });

        self.widgets.draw(ui);
    }

    fn upload_images(&mut self, upload: &mut dyn FnMut(&RgbaImage) -> Option<TextureId>) {
        for (folder, image) in std::mem::take(&mut self.pending_icons) {
            if let Some(texture) = row_icon::upload_cached(&image, upload) {
                self.icons.insert(folder, texture);
            }
        }
    }

    fn on_resume(&mut self, ctx: &ScreenContext) {
        self.reload(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_says_upgrade_for_an_older_world() {
        assert_eq!(
            play_label(Some(VersionStatus::Upgrade)),
            "selectWorld.upgrade_and_play"
        );
        assert_eq!(
            play_label(Some(VersionStatus::Current)),
            "selectWorld.select"
        );
        assert_eq!(play_label(None), "selectWorld.select");
    }

    #[test]
    fn a_reload_reads_the_icon_written_since() {
        let game_dir =
            std::env::temp_dir().join(format!("melon-world-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&game_dir);
        std::fs::create_dir_all(singleplayer::world_dir(&game_dir, "New World")).unwrap();
        std::fs::create_dir_all(singleplayer::world_dir(&game_dir, "Small")).unwrap();
        let folders = || ["New World", "Small", "Missing"].into_iter();
        assert_eq!(read_icons(&game_dir, folders()).len(), 0);

        let icon = |shade| RgbaImage::from_pixel(64, 64, image::Rgba([shade, shade, shade, 255]));
        let path = singleplayer::icon_path(&game_dir, "New World");
        icon(10).save(&path).unwrap();
        RgbaImage::new(32, 32)
            .save(singleplayer::icon_path(&game_dir, "Small"))
            .unwrap();
        let first = read_icons(&game_dir, folders());
        assert_eq!(first.len(), 1);
        assert_eq!(
            (first[0].0.as_str(), first[0].1.get_pixel(0, 0)[0]),
            ("New World", 10)
        );

        icon(200).save(&path).unwrap();
        let second = read_icons(&game_dir, folders());
        assert_eq!(second[0].1.get_pixel(0, 0)[0], 200);
        let mut uploads = 0;
        let mut upload = |_: &RgbaImage| {
            uploads += 1;
            Some(TextureId(uploads))
        };
        let old = row_icon::upload_cached(&first[0].1, &mut upload);
        let new = row_icon::upload_cached(&second[0].1, &mut upload);
        assert_ne!(old, new);
        let _ = std::fs::remove_dir_all(&game_dir);
    }
}

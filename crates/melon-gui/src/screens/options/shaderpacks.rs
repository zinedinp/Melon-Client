//! Melon Settings' shader packs: the packs in the instance's
//! `shaderpacks/`, one picked (or none), their options, Aperture's
//! experimental switch and the translation cache.

use std::path::PathBuf;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext};
use crate::screens::options::on_off_label;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, HeaderFooter, SPACING};
use crate::widgets::scroll_list::{ListClick, ScrollList};
use crate::widgets::set::WidgetSet;
use melon_settings::options::ShaderPackSettings;
use melon_shaderpack::discover::{Format, Found, discover};

const ROW_W: f32 = 270.0;
const ROW_H: f32 = 18.0;
const LAYOUT: HeaderFooter = HeaderFooter::new(33.0, 60.0);
const SMALL_W: f32 = 98.0;
const GREY: [f32; 4] = [0.63, 0.63, 0.63, 1.0];
const ACTIVE: [f32; 4] = [0.33, 1.0, 0.33, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    OpenFolder,
    Options,
    ClearCache,
    Aperture,
    Done,
}

/// The shader pack screen.
pub(crate) struct ShaderPacksScreen {
    folder: PathBuf,
    /// Row 0 is "off", the packs follow.
    packs: Vec<Found>,
    list: ScrollList,
    widgets: WidgetSet<Id>,
    /// What the options say now, and what this screen will set.
    current: ShaderPackSettings,
    aperture: bool,
    height: f32,
}

impl ShaderPacksScreen {
    pub(crate) fn new(ctx: &ScreenContext) -> Self {
        let folder = ctx.game_dir.join("shaderpacks");
        let packs = discover(&folder);
        let current = ctx.config.shader_pack.clone();
        let mut list = ScrollList::new(ROW_W, ROW_H);
        list.set_len(packs.len() + 1);
        let selected = current
            .pack
            .as_ref()
            .and_then(|name| packs.iter().position(|p| &p.name == name))
            .map_or(0, |at| at + 1);
        list.select(Some(selected));
        let mut screen = Self {
            folder,
            packs,
            list,
            widgets: WidgetSet::new()
                .with_button(
                    Id::OpenFolder,
                    Button::sized("melon.shaderPacks.openFolder", SMALL_W, BUTTON_H),
                )
                .with_button(
                    Id::Options,
                    Button::sized("melon.shaderPacks.options", SMALL_W, BUTTON_H),
                )
                .with_button(
                    Id::ClearCache,
                    Button::sized("melon.shaderPacks.clearCache", SMALL_W, BUTTON_H),
                )
                .with_button(
                    Id::Aperture,
                    Button::sized("melon.shaderPacks.aperture", 150.0, BUTTON_H),
                )
                .with_button(Id::Done, Button::sized("gui.done", 150.0, BUTTON_H)),
            aperture: current.aperture,
            current,
            height: ctx.height(),
        };
        screen.resize(ctx);
        screen.update_buttons();
        screen
    }

    /// The pack on the selected row (`None` for "off").
    fn selected(&self) -> Option<&Found> {
        self.list
            .selected()
            .and_then(|row| row.checked_sub(1))
            .and_then(|at| self.packs.get(at))
    }

    /// Whether `pack` can run with the switches as they are.
    fn runnable(&self, pack: &Found) -> bool {
        pack.format == Format::OptiFine || self.aperture
    }

    fn update_buttons(&mut self) {
        let options = self
            .selected()
            .is_some_and(|p| p.format == Format::OptiFine);
        self.widgets.set_enabled(Id::Options, options);
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::OpenFolder => {
                let _ = std::fs::create_dir_all(&self.folder);
                if let Err(e) = open::that(&self.folder) {
                    melon_base::warn!("Shader pack folder not opened: {e}");
                }
                ScreenAction::None
            }
            Id::Options => match self.selected() {
                Some(pack) => {
                    match super::shaderpack_options::ShaderPackOptionsScreen::new(pack, ctx) {
                        Ok(screen) => ScreenAction::open(screen),
                        Err(e) => {
                            melon_base::warn!("{}: options not read: {e:#}", pack.name);
                            ScreenAction::None
                        }
                    }
                }
                None => ScreenAction::None,
            },
            Id::ClearCache => ScreenAction::ClearShaderCache,
            Id::Aperture => {
                self.aperture = !self.aperture;
                ScreenAction::None
            }
            Id::Done => {
                let pack = self
                    .selected()
                    .filter(|p| self.runnable(p))
                    .map(|p| p.name.clone());
                let wanted = ShaderPackSettings {
                    pack,
                    aperture: self.aperture,
                };
                if wanted == self.current {
                    ScreenAction::Back
                } else {
                    ScreenAction::SetShaderPack(wanted)
                }
            }
        }
    }
}

impl Screen for ShaderPacksScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.height = height;
        self.list
            .set_bounds(LAYOUT.top(), LAYOUT.bottom(height), width);
        let y = LAYOUT.bottom(height) + 8.0;
        self.widgets.centered_row(
            &[Id::OpenFolder, Id::Options, Id::ClearCache],
            width,
            y,
            SPACING / 2.0,
        );
        self.widgets.centered_row(
            &[Id::Aperture, Id::Done],
            width,
            y + BUTTON_H + 4.0,
            SPACING,
        );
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
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        if let ListClick::Row { double, .. } = self.list.on_click(x, y) {
            self.update_buttons();
            if double {
                return self.press(Id::Done, ctx);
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

    fn on_files_dropped(&mut self, paths: Vec<PathBuf>, ctx: &ScreenContext) -> ScreenAction {
        let _ = std::fs::create_dir_all(&self.folder);
        for path in paths {
            if let Some(name) = path.file_name() {
                let to = self.folder.join(name);
                let copied = if path.is_dir() {
                    copy_dir(&path, &to)
                } else {
                    std::fs::copy(&path, &to).map(|_| ())
                };
                if let Err(e) = copied {
                    melon_base::warn!("{}: not copied: {e}", path.display());
                }
            }
        }
        let name = self.selected().map(|p| p.name.clone());
        self.packs = discover(&self.folder);
        self.list.set_len(self.packs.len() + 1);
        let row = name
            .and_then(|n| self.packs.iter().position(|p| p.name == n))
            .map_or(0, |at| at + 1);
        self.list.select(Some(row));
        self.resize(ctx);
        ScreenAction::None
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let title = ui.tr("melon.shaderPacks.title");
        ui.title(title, 8.0);
        let active = self.current.pack.as_deref();
        self.list.draw(ui, |ui, row, rect| {
            let (name, tag, runnable) = match row.checked_sub(1).and_then(|at| self.packs.get(at)) {
                None => (ui.tr("melon.shaderPacks.off").to_owned(), None, true),
                Some(pack) => {
                    let tag = (pack.format == Format::Aperture)
                        .then(|| ui.tr("melon.shaderPacks.experimental").to_owned());
                    (pack.name.clone(), tag, self.runnable(pack))
                }
            };
            let is_active = match row.checked_sub(1).and_then(|at| self.packs.get(at)) {
                Some(pack) => active == Some(pack.name.as_str()),
                None => active.is_none(),
            };
            let color = if !runnable {
                GREY
            } else if is_active {
                ACTIVE
            } else {
                [1.0; 4]
            };
            let name = ui.ellipsize(&name, ROW_W - 70.0);
            ui.text(&name, rect.x + 4.0, rect.y + 5.0, color);
            if let Some(tag) = tag {
                let w = ui.text_width(&tag);
                ui.text(&tag, rect.x + rect.w - w - 4.0, rect.y + 5.0, GREY);
            }
        });
        if self.packs.is_empty() {
            let hint = ui.tr("melon.shaderPacks.empty");
            ui.centered(hint, ui.width / 2.0, LAYOUT.top() + 30.0, GREY);
        }
        let aperture = on_off_label(ctx.lang, "melon.shaderPacks.aperture", self.aperture);
        self.widgets
            .draw_with(ui, |id| (id == Id::Aperture).then(|| aperture.clone()));
    }
}

/// Copies the folder `from` to `to`, files and subfolders.
fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

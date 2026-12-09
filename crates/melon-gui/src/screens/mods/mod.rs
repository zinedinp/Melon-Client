//! The Mods screen: the zip mods of `mods/` with their details, and the
//! config screen of each (after Fabric's Mod Menu; the launcher shows the same).

pub mod config;

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use image::RgbaImage;
use pumpkin_mod::config::ConfigSchema;
use pumpkin_mod::{Ai, InstalledMod, Manifest, OriginKind, Side, installed_mods};

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::menu::confirm_link::confirm_link_screen;
use crate::text::colors;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, SPACING};
use crate::widgets::row_icon;
use crate::widgets::scroll_list::{ListClick, ScrollList};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui, Widget};
use melon_assets::i18n::Lang;
use melon_base::gfx::TextureId;

const LAYOUT: HeaderFooter = HeaderFooter::DEFAULT;
const ROW_H: f32 = 36.0;
const MARGIN: f32 = 8.0;
const LINE: f32 = 10.0;
const GRAY: [f32; 4] = [colors::GRAY[0], colors::GRAY[1], colors::GRAY[2], 1.0];
const RED: [f32; 4] = [colors::RED[0], colors::RED[1], colors::RED[2], 1.0];

/// Whether `mods/` holds a readable mod that is switched on: the title and
/// pause screens show their Mods button then.
#[must_use]
pub fn any_enabled(game_dir: &Path) -> bool {
    installed_mods(game_dir)
        .iter()
        .any(|m| m.enabled && m.manifest.is_ok())
}

/// The config screen of the mod `id` in `mods/`, as its Config button
/// opens it; `None` for a mod without a readable config.
#[must_use]
pub fn config_screen(ctx: &ScreenContext, id: &str) -> Option<config::ModConfigScreen> {
    let installed = installed_mods(ctx.game_dir).into_iter().find(|m| {
        m.manifest
            .as_ref()
            .is_ok_and(|manifest| manifest.id() == id)
    })?;
    let schema = installed.config_schema()?.ok()?;
    let manifest = installed.manifest.as_ref().ok()?;
    Some(config::ModConfigScreen::new(
        ctx, &installed, manifest, schema,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    Config,
    Source,
    OpenFolder,
    Done,
}

/// One mod row.
struct Entry {
    installed: InstalledMod,
    /// The config schema, or why it does not read; `None` without one.
    schema: Option<Result<ConfigSchema, String>>,
    /// The icon to upload; `None` once uploaded or when missing.
    icon_image: Option<RgbaImage>,
    icon: Option<TextureId>,
}

impl Entry {
    fn new(installed: InstalledMod) -> Self {
        let schema = installed
            .config_schema()
            .map(|s| s.map_err(|e| e.to_string()));
        let icon_image = installed
            .icon_png()
            .and_then(|png| melon_assets::assets::decode_png(&png));
        Self {
            installed,
            schema,
            icon_image,
            icon: None,
        }
    }

    fn manifest(&self) -> Option<&Manifest> {
        self.installed.manifest.as_ref().ok()
    }

    fn title(&self) -> String {
        match self.manifest() {
            Some(m) => m.display_name().to_owned(),
            None => file_name(&self.installed.zip_path),
        }
    }

    /// The link the Source button opens; the manifest takes only `https://` links.
    fn source(&self) -> Option<&str> {
        self.manifest()?.info.source.as_deref()
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The details of the selected mod as drawn lines, made once per selection and width.
struct Details {
    row: usize,
    width: f32,
    lines: Vec<(String, [f32; 4])>,
}

pub struct ModsScreen {
    game_dir: PathBuf,
    entries: Vec<Entry>,
    list: ScrollList,
    widgets: WidgetSet<Id>,
    details: RefCell<Option<Details>>,
    unknown_icon: Option<RgbaImage>,
    unknown_texture: Option<TextureId>,
    mouse: (f32, f32),
    size: (f32, f32),
}

impl ModsScreen {
    #[must_use]
    pub fn new(ctx: &ScreenContext) -> Self {
        let entries: Vec<Entry> = installed_mods(ctx.game_dir)
            .into_iter()
            .map(Entry::new)
            .collect();
        let mut list = ScrollList::new(0.0, ROW_H);
        list.set_len(entries.len());
        list.select((!entries.is_empty()).then_some(0));
        let widgets = WidgetSet::new()
            .with_button(
                Id::Config,
                Button::sized("melon.mods.config", 0.0, BUTTON_H),
            )
            .with_button(
                Id::Source,
                Button::sized("melon.mods.source", 0.0, BUTTON_H),
            )
            .with_button(
                Id::OpenFolder,
                Button::sized("melon.mods.openFolder", BUTTON_W, BUTTON_H),
            )
            .with_button(Id::Done, Button::sized("gui.done", BUTTON_W, BUTTON_H));
        let mut screen = Self {
            game_dir: ctx.game_dir.to_path_buf(),
            entries,
            list,
            widgets,
            details: RefCell::new(None),
            unknown_icon: melon_assets::assets::texture_image(ctx.assets_root, "misc/unknown_pack"),
            unknown_texture: None,
            mouse: (-1.0, -1.0),
            size: (0.0, 0.0),
        };
        screen.refresh_buttons();
        screen
    }

    fn selected(&self) -> Option<&Entry> {
        self.entries.get(self.list.selected()?)
    }

    /// Config and Source follow the selected mod.
    fn refresh_buttons(&mut self) {
        let (config, source) = self.selected().map_or((false, false), |e| {
            (matches!(e.schema, Some(Ok(_))), e.source().is_some())
        });
        self.widgets.set_enabled(Id::Config, config);
        self.widgets.set_enabled(Id::Source, source);
    }

    /// The details panel: right of the list, above the panel buttons.
    fn panel(&self) -> Rect {
        let (width, height) = self.size;
        let left = (width / 2.0).floor() + MARGIN / 2.0;
        let top = LAYOUT.top() + 4.0;
        let bottom = LAYOUT.bottom(height) - BUTTON_H - 8.0;
        Rect::new(left, top, width - left - MARGIN, bottom - top)
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        match id {
            Id::Done => ScreenAction::Back,
            Id::OpenFolder => {
                let dir = self.game_dir.join("mods");
                let _ = std::fs::create_dir_all(&dir);
                if let Err(e) = open::that(&dir) {
                    melon_base::warn!("Mods folder not opened: {e}");
                }
                ScreenAction::None
            }
            Id::Source => match self.selected().and_then(Entry::source) {
                Some(url) => ScreenAction::open(confirm_link_screen(url.to_owned())),
                None => ScreenAction::None,
            },
            Id::Config => {
                let Some(entry) = self.selected() else {
                    return ScreenAction::None;
                };
                match (&entry.schema, entry.manifest()) {
                    (Some(Ok(schema)), Some(manifest)) => {
                        ScreenAction::open(config::ModConfigScreen::new(
                            ctx,
                            &entry.installed,
                            manifest,
                            schema.clone(),
                        ))
                    }
                    _ => ScreenAction::None,
                }
            }
        }
    }

    fn select(&mut self, row: Option<usize>) {
        self.list.select(row);
        self.refresh_buttons();
    }

    fn draw_row(&self, ui: &mut Ui, row: usize, rect: Rect) {
        let entry = &self.entries[row];
        let icon = Rect::new(rect.x + 2.0, rect.y + 2.0, row_icon::SIZE, row_icon::SIZE);
        if let Some(texture) = entry.icon.or(self.unknown_texture) {
            ui.sprite(texture, icon);
        }
        let text_x = icon.right() + 3.0;
        let text_w = rect.right() - text_x - 3.0;
        let title = ui.ellipsize(&entry.title(), text_w);
        ui.text(&title, text_x, icon.y + 1.0, [1.0; 4]);
        let (status, color) = match entry.manifest() {
            None => (ui.tr("melon.mods.broken").to_owned(), RED),
            Some(_) if !entry.installed.enabled => (ui.tr("melon.mods.disabled").to_owned(), GRAY),
            Some(m) => (m.info.version.to_string(), GRAY),
        };
        let status = ui.ellipsize(&status, text_w);
        ui.text(&status, text_x, icon.y + 12.0, color);
    }

    fn draw_details(&self, ui: &mut Ui) {
        let Some(row) = self.list.selected() else {
            return;
        };
        let entry = &self.entries[row];
        let panel = self.panel();
        let icon = Rect::new(panel.x, panel.y, row_icon::SIZE, row_icon::SIZE);
        if let Some(texture) = entry.icon.or(self.unknown_texture) {
            ui.sprite(texture, icon);
        }
        let text_x = icon.right() + 4.0;
        let text_w = panel.right() - text_x;
        let title = ui.ellipsize(&entry.title(), text_w);
        ui.text(&title, text_x, icon.y + 1.0, [1.0; 4]);
        if let Some(m) = entry.manifest() {
            let version = ui
                .lang
                .format("melon.mods.version", &[&m.info.version.to_string()]);
            ui.text(&ui.ellipsize(&version, text_w), text_x, icon.y + 12.0, GRAY);
            if !m.info.authors.is_empty() {
                let by = ui
                    .lang
                    .format("melon.mods.authors", &[&m.info.authors.join(", ")]);
                ui.text(&ui.ellipsize(&by, text_w), text_x, icon.y + 23.0, GRAY);
            }
        }

        let mut cache = self.details.borrow_mut();
        let fresh = cache
            .as_ref()
            .is_some_and(|d| d.row == row && (d.width - panel.w).abs() < f32::EPSILON);
        if !fresh {
            *cache = Some(Details {
                row,
                width: panel.w,
                lines: detail_lines(ui, entry, panel.w),
            });
        }
        let Some(details) = cache.as_ref() else {
            return;
        };
        ui.clip(Rect::new(
            panel.x,
            icon.bottom() + 6.0,
            panel.w,
            panel.bottom() - icon.bottom() - 6.0,
        ));
        let mut y = icon.bottom() + 8.0;
        for (line, color) in &details.lines {
            if y > panel.bottom() {
                break;
            }
            ui.text(line, panel.x, y, *color);
            y += LINE;
        }
        ui.unclip();
    }
}

/// The wrapped description and facts of `entry`, `width` wide.
fn detail_lines(ui: &Ui, entry: &Entry, width: f32) -> Vec<(String, [f32; 4])> {
    let lang = ui.lang;
    let font = ui.font();
    let mut out = Vec::new();
    let mut push = |text: &str, color: [f32; 4]| {
        for line in font.wrap(text, width) {
            out.push((line, color));
        }
    };
    let Some(m) = entry.manifest() else {
        if let Err(e) = &entry.installed.manifest {
            push(e, RED);
        }
        return out;
    };
    if let Some(description) = &m.info.description {
        push(description, [1.0; 4]);
        push("", GRAY);
    }
    for fact in facts(m, lang) {
        push(&fact, GRAY);
    }
    if let Some(Err(e)) = &entry.schema {
        push(&lang.format("melon.mods.configBroken", &[e]), RED);
    }
    out
}

/// The manifest's facts, one line each.
fn facts(m: &Manifest, lang: &Lang) -> Vec<String> {
    let mut out = Vec::new();
    out.push(lang.format("melon.mods.id", &[m.id()]));
    let side = match m.info.side {
        Side::Client => lang.get("melon.mods.side.client"),
        Side::Server => lang.get("melon.mods.side.server"),
        Side::Both => lang.get("melon.mods.side.both"),
    };
    out.push(lang.format("melon.mods.side", &[side]));
    if let Some(license) = &m.info.license {
        out.push(lang.format("melon.mods.license", &[license]));
    }
    let original = m.origin.original.as_deref().unwrap_or("?");
    out.push(match m.origin.kind {
        OriginKind::Original => lang.get("melon.mods.origin.original").to_owned(),
        OriginKind::Port => lang.format("melon.mods.origin.port", &[original]),
        OriginKind::Cleanroom => lang.format("melon.mods.origin.cleanroom", &[original]),
    });
    match m.origin.ai {
        Ai::None => {}
        Ai::Assisted => out.push(lang.get("melon.mods.ai.assisted").to_owned()),
        Ai::Generated => out.push(lang.get("melon.mods.ai.generated").to_owned()),
    }
    let provides = provides(m, lang);
    if !provides.is_empty() {
        out.push(lang.format("melon.mods.provides", &[&provides.join(", ")]));
    }
    let permissions: Vec<&str> = m
        .info
        .permissions
        .iter()
        .map(pumpkin_mod::Permission::as_str)
        .collect();
    out.push(if permissions.is_empty() {
        lang.get("melon.mods.permissions.none").to_owned()
    } else {
        lang.format("melon.mods.permissions", &[&permissions.join(", ")])
    });
    if let Some(source) = &m.info.source {
        out.push(lang.format("melon.mods.sourceLink", &[source]));
    }
    out
}

/// What the zip brings, in words.
fn provides(m: &Manifest, lang: &Lang) -> Vec<String> {
    let p = &m.provides;
    [
        (p.assets, "melon.mods.provides.assets"),
        (p.datapack, "melon.mods.provides.datapack"),
        (p.config, "melon.mods.provides.config"),
        (
            p.modules().any(|m| m.kind == pumpkin_mod::ModuleKind::Wasm),
            "melon.mods.provides.wasm",
        ),
        (
            p.modules()
                .any(|m| m.kind == pumpkin_mod::ModuleKind::Native),
            "melon.mods.provides.native",
        ),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, key)| lang.get(key).to_owned())
    .collect()
}

impl Screen for ModsScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.size = (width, height);
        let list_w = (width / 2.0).floor() - MARGIN * 1.5;
        let top = LAYOUT.top();
        let bottom = LAYOUT.bottom(height);
        self.list = {
            let mut list = ScrollList::new(list_w, ROW_H);
            list.set_len(self.entries.len());
            list.select(self.list.selected());
            list.set_area(MARGIN, top, bottom, list_w);
            list
        };
        let panel = self.panel();
        let half = ((panel.w - 4.0) / 2.0).floor();
        for id in [Id::Config, Id::Source] {
            self.widgets.button_mut(id).w = half;
        }
        let y = panel.bottom() + 4.0;
        self.widgets.set_position(Id::Config, panel.x, y);
        self.widgets
            .set_position(Id::Source, panel.right() - half, y);
        self.widgets.centered_row(
            &[Id::OpenFolder, Id::Done],
            width,
            LAYOUT.footer_button_y(height),
            SPACING,
        );
        self.details.borrow_mut().take();
    }

    fn refresh_lang(&mut self, _lang: &Lang) {
        self.details.borrow_mut().take();
    }

    fn upload_images(&mut self, upload: &mut dyn FnMut(&RgbaImage) -> Option<TextureId>) {
        if let Some(image) = self.unknown_icon.take() {
            self.unknown_texture = row_icon::upload_cached(&image, upload);
        }
        for entry in &mut self.entries {
            if let Some(image) = entry.icon_image.take() {
                entry.icon = row_icon::upload_cached(&image, upload);
            }
        }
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
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.widgets.click(x, y) {
            ctx.click();
            return self.press(id, ctx);
        }
        if let ListClick::Row { index, double } = self.list.on_click(x, y) {
            self.select(Some(index));
            if double && self.widgets.button(Id::Config).enabled {
                ctx.click();
                return self.press(Id::Config, ctx);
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
            self.list.move_selection(step);
            self.refresh_buttons();
            return ScreenAction::None;
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => {
                ctx.click();
                self.press(id, ctx)
            }
            _ => ScreenAction::None,
        }
    }

    fn on_resume(&mut self, _ctx: &ScreenContext) {
        self.details.borrow_mut().take();
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let title = ui.tr("melon.mods.title");
        ui.title(title, LAYOUT.title_y());
        ui.list_background(LAYOUT.top(), LAYOUT.bottom(ui.height));
        if self.entries.is_empty() {
            let text = ui.tr("melon.mods.empty");
            let center = (ui.width / 2.0).floor();
            ui.centered(text, center, LAYOUT.top() + 20.0, GRAY);
        } else {
            self.list
                .draw_rows(ui, |ui, row, rect| self.draw_row(ui, row, rect));
            self.draw_details(ui);
        }
        self.widgets.draw(ui);
        let config = self.widgets.button(Id::Config);
        if config.hovered
            && !config.enabled
            && let Some(Some(Err(e))) = self.selected().map(|e| &e.schema)
        {
            let text = ui.lang.format("melon.mods.configBroken", &[e]);
            ui.widget_tooltip(&text, self.mouse, config.rect());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(extra: &str) -> Manifest {
        Manifest::parse(&format!(
            "[mod]\nid = \"probe\"\nversion = \"1.2.0\"\napi = 1\n{extra}\n[origin]\nai = \"assisted\"\nkind = \"port\"\noriginal = \"https://example.org/probe\"\n"
        ))
        .unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn the_facts_name_side_origin_and_permissions() {
        let lang = Lang::from_pairs(&[
            ("melon.mods.id", "ID: %s"),
            ("melon.mods.license", "License: %s"),
            ("melon.mods.origin.port", "Port of %s"),
            ("melon.mods.permissions", "Permissions: %s"),
        ]);
        let m = manifest("side = \"client\"\nlicense = \"MIT\"\npermissions = [\"http.outbound\"]");
        let facts = facts(&m, &lang);
        assert!(facts.iter().any(|f| f.contains("probe")), "{facts:?}");
        assert!(facts.iter().any(|f| f.contains("MIT")), "{facts:?}");
        assert!(
            facts.iter().any(|f| f.contains("http.outbound")),
            "{facts:?}"
        );
        assert!(
            facts
                .iter()
                .any(|f| f.contains("https://example.org/probe")),
            "{facts:?}"
        );
        assert!(
            facts.iter().any(|f| f == "melon.mods.ai.assisted"),
            "{facts:?}"
        );
    }
}

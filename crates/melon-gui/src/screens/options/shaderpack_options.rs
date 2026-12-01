//! A shader pack's options, laid out as the pack's `screen=` says: options
//! cycle (Shift backwards) or slide (`sliders=`), `[NAME]` opens a page,
//! `<profile>` picks a profile, `<empty>` is a gap and `*` lists what no
//! page shows. Names come from the pack's `lang/` files. The values go
//! to `shaderpacks/<pack>.txt` on Done.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext};
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, SPACING};
use crate::widgets::set::WidgetSet;
use crate::widgets::slider::Slider;
use crate::widgets::{Rect, Ui};
use melon_shaderpack::discover::Found;
use melon_shaderpack::menu::{Entry, Lang, Menu};
use melon_shaderpack::options::{Options, Values, read_values, write_values};
use melon_shaderpack::pack::ShaderPack;
use miraculix::cast::Cast;

const LAYOUT: HeaderFooter = HeaderFooter::new(33.0, 33.0);
/// The grid's width and a row's step.
const GRID_W: f32 = 310.0;
const ROW_STEP: f32 = 24.0;

/// What the pages of one pack share.
struct State {
    pack: String,
    options: Options,
    menu: Menu,
    lang: Lang,
    values: Values,
    /// The values as the file has them.
    saved: Values,
    file: PathBuf,
}

/// One place on the grid.
enum Cell {
    Option(String, Button),
    Slider(String, Slider),
    Page(String, Button),
    Profile(Button),
    Gap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Footer {
    Reset,
    Done,
}

pub(crate) struct ShaderPackOptionsScreen {
    state: Rc<RefCell<State>>,
    /// The page shown, `None` for the main one.
    page: Option<String>,
    cells: Vec<Cell>,
    columns: u32,
    footer: WidgetSet<Footer>,
    scroll: f32,
    mouse: (f32, f32),
    width: f32,
    height: f32,
}

impl ShaderPackOptionsScreen {
    /// The main page of `pack`.
    pub(crate) fn new(pack: &Found, ctx: &ScreenContext) -> anyhow::Result<Self> {
        let opened = ShaderPack::open(&pack.path)?;
        let file = ctx
            .game_dir
            .join("shaderpacks")
            .join(format!("{}.txt", pack.name));
        let saved = std::fs::read_to_string(&file).map_or_default(|t| read_values(&t));
        let defaults = opened.defines(&saved);
        let menu = opened
            .source
            .read_text("shaders/shaders.properties")
            .and_then(|t| {
                melon_shaderpack::properties::Properties::parse(
                    "shaders/shaders.properties",
                    &t,
                    &defaults,
                )
                .ok()
            })
            .map_or_default(|p| Menu::read(&p));
        let state = State {
            pack: pack.name.clone(),
            lang: pack_lang(&opened, ctx.lang.language.code()),
            options: opened.options,
            menu,
            values: saved.clone(),
            saved,
            file,
        };
        Ok(Self::page(Rc::new(RefCell::new(state)), None, ctx))
    }

    fn page(state: Rc<RefCell<State>>, page: Option<String>, ctx: &ScreenContext) -> Self {
        let mut screen = Self {
            state,
            page,
            cells: Vec::new(),
            columns: 2,
            footer: WidgetSet::new()
                .with_button(
                    Footer::Reset,
                    Button::sized("controls.reset", BUTTON_W, BUTTON_H),
                )
                .with_button(Footer::Done, Button::sized("gui.done", BUTTON_W, BUTTON_H)),
            scroll: 0.0,
            mouse: (0.0, 0.0),
            width: ctx.width(),
            height: ctx.height(),
        };
        screen.build();
        screen.resize(ctx);
        screen
    }

    /// The cells of this page.
    fn build(&mut self) {
        let state = self.state.borrow();
        let screen = match &self.page {
            None => state.menu.main.clone(),
            Some(name) => state.menu.screens.get(name).cloned(),
        };
        // Without a `screen=`, every option on one page.
        let (entries, columns) = match screen {
            Some(s) => (s.entries, s.columns),
            None => (vec![Entry::Rest], 2),
        };
        self.columns = columns.max(1);
        let mut cells = Vec::new();
        for entry in entries {
            match entry {
                Entry::Rest => {
                    for name in state.menu.unplaced(&state.options) {
                        cells.push(option_cell(&state, name));
                    }
                }
                Entry::Option(name) if state.options.get(&name).is_some() => {
                    cells.push(option_cell(&state, &name));
                }
                Entry::Option(_) | Entry::Empty => cells.push(Cell::Gap),
                Entry::Screen(name) => {
                    cells.push(Cell::Page(name, Button::sized("", 0.0, BUTTON_H)));
                }
                Entry::Profile => cells.push(Cell::Profile(Button::sized("", 0.0, BUTTON_H))),
            }
        }
        drop(state);
        self.cells = cells;
    }

    /// Where cell `i` sits, scrolled.
    fn cell_rect(&self, i: usize, width: f32) -> Rect {
        let columns = self.columns as usize;
        let gap = 10.0;
        let cell_w = ((GRID_W - gap * (columns.nearest_as::<f32>() - 1.0))
            / columns.nearest_as::<f32>())
        .floor();
        let left = ((width - GRID_W) / 2.0).floor();
        let (row, col) = (i / columns, i % columns);
        Rect::new(
            left + col.nearest_as::<f32>() * (cell_w + gap),
            LAYOUT.top() + 4.0 + row.nearest_as::<f32>() * ROW_STEP - self.scroll,
            cell_w,
            BUTTON_H,
        )
    }

    fn content_height(&self) -> f32 {
        let rows = self.cells.len().div_ceil(self.columns as usize);
        rows.nearest_as::<f32>() * ROW_STEP + 8.0
    }

    fn place(&mut self, width: f32) {
        for i in 0..self.cells.len() {
            let rect = self.cell_rect(i, width);
            match &mut self.cells[i] {
                Cell::Option(_, b) | Cell::Page(_, b) | Cell::Profile(b) => {
                    (b.x, b.y, b.w, b.h) = (rect.x, rect.y, rect.w, rect.h);
                }
                Cell::Slider(_, s) => {
                    (s.x, s.y, s.w, s.h) = (rect.x, rect.y, rect.w, rect.h);
                }
                Cell::Gap => {}
            }
        }
    }

    /// Steps option `name` forward or back through its values.
    fn cycle(&self, name: &str, back: bool) {
        let mut state = self.state.borrow_mut();
        let Some(option) = state.options.get(name) else {
            return;
        };
        let values = option.values();
        let now = state
            .options
            .value(name, &state.values)
            .unwrap_or_default()
            .to_owned();
        let at = values.iter().position(|v| *v == now).unwrap_or(0);
        let next = if back {
            (at + values.len() - 1) % values.len()
        } else {
            (at + 1) % values.len()
        };
        let value = values[next].clone();
        state.values.insert(name.to_owned(), value);
    }

    /// The next profile's values.
    fn next_profile(&self) {
        let mut state = self.state.borrow_mut();
        let names: Vec<String> = state.menu.profiles.iter().map(|(n, _)| n.clone()).collect();
        if names.is_empty() {
            return;
        }
        let current = state
            .menu
            .current_profile(&state.options, &state.values)
            .map(str::to_owned);
        let at = current
            .and_then(|c| names.iter().position(|n| *n == c))
            .map_or(0, |i| (i + 1) % names.len());
        let (values, _) = state.menu.profile(&names[at], &state.options);
        state.values.extend(values);
    }

    fn sync_sliders(&mut self) {
        let state = self.state.borrow();
        for cell in &mut self.cells {
            if let Cell::Slider(name, slider) = cell {
                slider.set_step(step_of(&state, name));
            }
        }
    }

    fn done(&self) -> ScreenAction {
        if self.page.is_some() {
            return ScreenAction::Back;
        }
        let state = self.state.borrow();
        if state.values == state.saved {
            return ScreenAction::Back;
        }
        let text = write_values(&state.options, &state.values);
        if let Err(e) = std::fs::write(&state.file, text) {
            melon_base::warn!("{}: options not saved: {e}", state.file.display());
        }
        ScreenAction::ReloadShaderPack(state.pack.clone())
    }
}

/// The pack's language: the player's over US English.
fn pack_lang(pack: &ShaderPack, code: &str) -> Lang {
    let find = |wanted: &str| {
        pack.source
            .names()
            .into_iter()
            .find(|n| n.to_lowercase() == format!("shaders/lang/{}.lang", wanted.to_lowercase()))
            .and_then(|n| pack.source.read_text(&n))
            .map(|t| Lang::parse(&t))
    };
    let english = find("en_us").unwrap_or_default();
    match find(code) {
        Some(own) => own.over(&english),
        None => english,
    }
}

/// The value's place among the option's values.
fn step_of(state: &State, name: &str) -> u32 {
    let Some(option) = state.options.get(name) else {
        return 0;
    };
    let now = state.options.value(name, &state.values).unwrap_or_default();
    option
        .values()
        .iter()
        .position(|v| v == now)
        .unwrap_or(0)
        .wrapping_as::<u32>()
}

fn option_cell(state: &State, name: &str) -> Cell {
    let count = state.options.get(name).map_or(1, |o| o.values().len());
    if state.menu.sliders.contains(name) && count > 1 {
        Cell::Slider(
            name.to_owned(),
            Slider::new(
                count.wrapping_as::<u32>() - 1,
                step_of(state, name),
                0.0,
                BUTTON_H,
            ),
        )
    } else {
        Cell::Option(name.to_owned(), Button::sized("", 0.0, BUTTON_H))
    }
}

impl Screen for ShaderPackOptionsScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        self.height = height;
        let view = LAYOUT.bottom(height) - LAYOUT.top();
        self.scroll = self
            .scroll
            .clamp(0.0, (self.content_height() - view).max(0.0));
        self.place(width);
        self.footer.centered_row(
            &[Footer::Reset, Footer::Done],
            width,
            LAYOUT.footer_button_y(height),
            SPACING,
        );
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.footer.hover(x, y);
        let mut moved = None;
        for cell in &mut self.cells {
            match cell {
                Cell::Option(_, b) | Cell::Page(_, b) | Cell::Profile(b) => b.update_hover(x, y),
                Cell::Slider(name, s) => {
                    s.update_hover(x, y);
                    if s.drag(x) {
                        moved = Some((name.clone(), s.step()));
                    }
                }
                Cell::Gap => {}
            }
        }
        if let Some((name, step)) = moved {
            let mut state = self.state.borrow_mut();
            if let Some(value) = state
                .options
                .get(&name)
                .and_then(|o| o.values().get(step as usize).cloned())
            {
                state.values.insert(name, value);
            }
        }
    }

    fn cursor(&self) -> CursorKind {
        self.footer.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.footer.click(x, y) {
            ctx.click();
            return match id {
                Footer::Done => self.done(),
                Footer::Reset => {
                    self.state.borrow_mut().values.clear();
                    self.sync_sliders();
                    ScreenAction::None
                }
            };
        }
        let in_view = y >= LAYOUT.top() && y < LAYOUT.bottom(self.height);
        if !in_view {
            return ScreenAction::None;
        }
        let mut action = ScreenAction::None;
        let mut pressed = None;
        for (i, cell) in self.cells.iter_mut().enumerate() {
            match cell {
                Cell::Option(_, b) | Cell::Page(_, b) | Cell::Profile(b) if b.clicked(x, y) => {
                    pressed = Some(i);
                }
                Cell::Slider(name, s) => {
                    if let Some(changed) = s.press(x, y) {
                        ctx.click();
                        if changed {
                            let mut state = self.state.borrow_mut();
                            if let Some(value) = state
                                .options
                                .get(name)
                                .and_then(|o| o.values().get(s.step() as usize).cloned())
                            {
                                state.values.insert(name.clone(), value);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(i) = pressed {
            ctx.click();
            match &self.cells[i] {
                Cell::Option(name, _) => self.cycle(name, ctx.modifiers.shift),
                Cell::Page(name, _) => {
                    let page = Self::page(Rc::clone(&self.state), Some(name.clone()), ctx);
                    action = ScreenAction::open(page);
                }
                Cell::Profile(_) => {
                    self.next_profile();
                    self.sync_sliders();
                }
                Cell::Slider(..) | Cell::Gap => {}
            }
        }
        action
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        for cell in &mut self.cells {
            if let Cell::Slider(_, s) = cell {
                s.release();
            }
        }
    }

    fn on_scroll(&mut self, delta: f32) {
        let view = LAYOUT.bottom(self.height) - LAYOUT.top();
        self.scroll =
            (self.scroll - delta * ROW_STEP).clamp(0.0, (self.content_height() - view).max(0.0));
        self.place(self.width);
    }

    fn on_resume(&mut self, _ctx: &ScreenContext) {
        self.sync_sliders();
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let state = self.state.borrow();
        let title = match &self.page {
            Some(name) => state.lang.screen(name),
            None => state.pack.clone(),
        };
        ui.title(&title, 15.0);
        let (top, bottom) = (LAYOUT.top(), LAYOUT.bottom(self.height));
        ui.list_background(top, bottom);
        ui.clip(Rect::new(0.0, top, ui.width, bottom - top));
        let mut tooltip = None;
        for cell in &self.cells {
            match cell {
                Cell::Option(name, b) => {
                    let value = state.options.value(name, &state.values).unwrap_or_default();
                    let label = format!(
                        "{}: {}",
                        state.lang.option(name),
                        state.lang.value(name, value, &state.options)
                    );
                    let changed = state.options.get(name).is_some_and(|o| o.default != value);
                    let label = if changed { format!("*{label}") } else { label };
                    b.draw_labeled(ui, &ui.ellipsize(&label, b.w - 8.0));
                    if b.hovered {
                        tooltip = comment(&state, name).map(|c| (c, Rect::new(b.x, b.y, b.w, b.h)));
                    }
                }
                Cell::Slider(name, s) => {
                    let value = state.options.value(name, &state.values).unwrap_or_default();
                    let label = format!(
                        "{}: {}",
                        state.lang.option(name),
                        state.lang.value(name, value, &state.options)
                    );
                    s.draw_labeled(ui, &ui.ellipsize(&label, s.w - 8.0));
                    if s.hovered {
                        tooltip = comment(&state, name).map(|c| (c, Rect::new(s.x, s.y, s.w, s.h)));
                    }
                }
                Cell::Page(name, b) => {
                    b.draw_labeled(ui, &format!("{}...", state.lang.screen(name)));
                }
                Cell::Profile(b) => {
                    let current = state
                        .menu
                        .current_profile(&state.options, &state.values)
                        .map_or_else(
                            || ctx.lang.get("melon.shaderPacks.customProfile").to_owned(),
                            |p| {
                                state
                                    .lang
                                    .get(&format!("profile.{p}"))
                                    .unwrap_or(p)
                                    .to_owned()
                            },
                        );
                    b.draw_labeled(
                        ui,
                        &format!("{}: {current}", ctx.lang.get("melon.shaderPacks.profile")),
                    );
                }
                Cell::Gap => {}
            }
        }
        ui.unclip();
        self.footer.draw(ui);
        if let Some((text, rect)) = tooltip {
            ui.widget_tooltip(&text, self.mouse, rect);
        }
    }
}

/// An option's description: the pack's language, else its own comment.
fn comment(state: &State, name: &str) -> Option<String> {
    state
        .lang
        .get(&format!("option.{name}.comment"))
        .map(str::to_owned)
        .or_else(|| state.options.get(name).and_then(|o| o.comment.clone()))
}

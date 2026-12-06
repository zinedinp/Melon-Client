//! A mod's config screen, drawn from its `config.toml` (after YetAnotherConfigLib):
//! categories as tabs, groups that fold, a control per option type.
//! An option's image shows in its tooltip, above the description.

use std::path::PathBuf;

use image::RgbaImage;
use pumpkin_mod::{InstalledMod, Manifest};
use pumpkin_mod::config::{
    Apply, BoolControl, ChoiceControl, ConfigSchema, Kind, ListEntry, NumberControl, OptionSpec,
    Value, Values,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::{StyledText, colors};
use crate::widgets::button::Button;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::{BUTTON_H, HeaderFooter, SPACING};
use crate::widgets::scroll_list::ScrollList;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::row_icon;
use crate::widgets::slider::Slider;
use crate::widgets::tooltip::TooltipImage;
use crate::widgets::{Rect, Ui};
use melon_base::gfx::TextureId;
use melon_assets::i18n::Lang;
use melon_settings::input::InputBind;
use miraculix::cast::Cast;

const ROW_H: f32 = 24.0;
const ROW_W: f32 = 310.0;
const VALUE_W: f32 = 120.0;
const NAME_W: f32 = ROW_W - VALUE_W - 10.0;
const TOOLTIP_W: f32 = 200.0;
const FOOTER_BUTTON_W: f32 = 98.0;
/// Header: title, and the category tabs when there are several.
const LAYOUT: HeaderFooter = HeaderFooter::new(33.0, 33.0);
const LAYOUT_TABS: HeaderFooter = HeaderFooter::new(48.0, 33.0);
/// Slider steps for a float without its own step, and at most.
const FREE_STEPS: u32 = 100;
const MAX_STEPS: u32 = 10_000;
const SWATCH: f32 = 20.0;
const INVALID: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GRAY: [f32; 4] = [colors::GRAY[0], colors::GRAY[1], colors::GRAY[2], 1.0];
const YELLOW: [f32; 4] = [colors::YELLOW[0], colors::YELLOW[1], colors::YELLOW[2], 1.0];
/// An option image's box in the tooltip, and the most pixels kept of it.
const IMAGE_W: f32 = TOOLTIP_W;
const IMAGE_H: f32 = 112.0;
const IMAGE_KEEP: u32 = 512;
/// A dropdown's rows, and how many show before it scrolls.
const DROP_ROW_H: f32 = 12.0;
const DROP_ROWS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    Reset,
    Cancel,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    /// An index into the screen's groups.
    Group(usize),
    /// An index into the screen's options.
    Option(usize),
}

/// A group header, folded or not.
struct GroupRow {
    category: usize,
    name: String,
    description: Option<String>,
    collapsed: bool,
}

/// Where an option sits.
#[derive(Clone, Copy)]
struct Place {
    category: usize,
    group: Option<usize>,
}

/// An option's picture: decoded until uploaded, then a texture.
struct OptionImage {
    pending: Option<RgbaImage>,
    texture: Option<TextureId>,
    w: f32,
    h: f32,
}

/// An open `dropdown` choice: the option and its first shown value.
#[derive(Clone, Copy)]
struct Dropdown {
    index: usize,
    scroll: usize,
}

pub struct ModConfigScreen {
    game_dir: PathBuf,
    mod_id: String,
    title: String,
    schema: ConfigSchema,
    /// Every option in screen order, and where it sits.
    options: Vec<OptionSpec>,
    places: Vec<Place>,
    groups: Vec<GroupRow>,
    categories: Vec<String>,
    category: usize,
    work: Values,
    saved: Values,
    rows: Vec<Row>,
    list: ScrollList,
    /// Text boxes and sliders by option.
    fields: FxHashMap<usize, EditBox>,
    sliders: FxHashMap<usize, Slider>,
    /// Options whose box holds something they do not take.
    invalid: FxHashSet<usize>,
    typing: Option<usize>,
    dragging: Option<usize>,
    /// The key option waiting for a key.
    capturing: Option<usize>,
    dropdown: Option<Dropdown>,
    images: FxHashMap<usize, OptionImage>,
    tabs: Vec<Button>,
    widgets: WidgetSet<Id>,
    mouse: (f32, f32),
    width: f32,
    height: f32,
}

impl ModConfigScreen {
    #[must_use]
    pub fn new(
        ctx: &ScreenContext,
        installed: &InstalledMod,
        manifest: &Manifest,
        schema: ConfigSchema,
    ) -> Self {
        let mut options = Vec::new();
        let mut places = Vec::new();
        let mut groups = Vec::new();
        for (category, c) in schema.categories.iter().enumerate() {
            for option in &c.options {
                options.push(option.clone());
                places.push(Place {
                    category,
                    group: None,
                });
            }
            for g in &c.groups {
                let group = groups.len();
                groups.push(GroupRow {
                    category,
                    name: g.name.clone(),
                    description: g.description.clone(),
                    collapsed: g.collapsed,
                });
                for option in &g.options {
                    options.push(option.clone());
                    places.push(Place {
                        category,
                        group: Some(group),
                    });
                }
            }
        }
        let (saved, problems) = schema.load(ctx.game_dir, manifest.id());
        for problem in problems {
            melon_base::warn!("config/{}.toml: {problem}", manifest.id());
        }
        let images = options
            .iter()
            .enumerate()
            .filter_map(|(index, option)| {
                let name = option.image.as_deref()?;
                let image = option_image(installed, name);
                if image.is_none() {
                    melon_base::warn!("{}: option image {name} does not read", manifest.id());
                }
                Some((index, image?))
            })
            .collect();
        let categories = schema.categories.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        let tabs = categories
            .iter()
            .map(|name| Button::sized(tr(ctx.lang, name), 0.0, BUTTON_H))
            .collect();
        let widgets = WidgetSet::new()
            .with_button(Id::Reset, Button::sized("controls.reset", FOOTER_BUTTON_W, BUTTON_H))
            .with_button(Id::Cancel, Button::sized("gui.cancel", FOOTER_BUTTON_W, BUTTON_H))
            .with_button(Id::Done, Button::sized("gui.done", FOOTER_BUTTON_W, BUTTON_H));
        let mut screen = Self {
            game_dir: ctx.game_dir.to_path_buf(),
            mod_id: manifest.id().to_owned(),
            title: ctx.lang.format("melon.mods.config.title", &[manifest.display_name()]),
            schema,
            options,
            places,
            groups,
            categories,
            category: 0,
            work: saved.clone(),
            saved,
            rows: Vec::new(),
            list: ScrollList::new(ROW_W, ROW_H),
            fields: FxHashMap::default(),
            sliders: FxHashMap::default(),
            invalid: FxHashSet::default(),
            typing: None,
            dragging: None,
            capturing: None,
            dropdown: None,
            images,
            tabs,
            widgets,
            mouse: (-1.0, -1.0),
            width: 0.0,
            height: 0.0,
        };
        screen.make_controls();
        screen.sync_tabs();
        screen
    }

    /// The shown category's tab is the pressed one.
    fn sync_tabs(&mut self) {
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            tab.enabled = i != self.category;
        }
    }

    fn layout(&self) -> HeaderFooter {
        if self.categories.len() > 1 {
            LAYOUT_TABS
        } else {
            LAYOUT
        }
    }

    /// Text boxes and sliders for the values in [`Self::work`].
    fn make_controls(&mut self) {
        self.fields.clear();
        self.sliders.clear();
        self.invalid.clear();
        for (index, option) in self.options.iter().enumerate() {
            let value = self.work.get(&option.id);
            match (&option.kind, value) {
                (Kind::Int { control: NumberControl::Slider, .. }
                | Kind::Float { control: NumberControl::Slider, .. }, Some(value)) => {
                    let (steps, step) = slider_steps(&option.kind, value);
                    self.sliders
                        .insert(index, Slider::new(steps, step, VALUE_W, BUTTON_H));
                }
                (Kind::Int { .. } | Kind::Float { .. } | Kind::Text { .. } | Kind::List { .. }, Some(value)) => {
                    let mut field = EditBox::new("", VALUE_W, BUTTON_H);
                    if let Kind::Text { max_length: Some(max), .. } = option.kind {
                        field.set_max_length(max.saturating_as::<usize>());
                    }
                    field.set_value(&value_text(value));
                    self.fields.insert(index, field);
                }
                (Kind::Color { alpha, .. }, Some(value)) => {
                    let mut field = EditBox::new("", VALUE_W - SWATCH - 4.0, BUTTON_H);
                    field.set_max_length(if *alpha { 9 } else { 7 });
                    field.set_value(&value_text(value));
                    self.fields.insert(index, field);
                }
                _ => {}
            }
        }
        self.typing = None;
        self.dragging = None;
        self.capturing = None;
        self.dropdown = None;
    }

    /// The rows of the shown category: its loose options, then each group.
    fn populate(&mut self) {
        self.rows.clear();
        let category = self.category;
        let mut group = None;
        for (index, place) in self.places.iter().enumerate() {
            if place.category != category {
                continue;
            }
            if place.group != group {
                group = place.group;
                if let Some(g) = group {
                    self.rows.push(Row::Group(g));
                }
            }
            if place.group.is_none_or(|g| !self.groups[g].collapsed) {
                self.rows.push(Row::Option(index));
            }
        }
        // A group without options still shows its header.
        for (g, row) in self.groups.iter().enumerate() {
            if row.category == category && !self.rows.contains(&Row::Group(g)) {
                self.rows.push(Row::Group(g));
            }
        }
        self.list.set_len(0);
        self.list.set_len(self.rows.len());
        self.dropdown = None;
        self.layout_controls();
    }

    fn control_rect(&self, row: usize) -> Rect {
        let rect = self.list.row_rect(row);
        Rect::new(rect.right() - 2.0 - VALUE_W, rect.y + 2.0, VALUE_W, BUTTON_H)
    }

    /// Moves boxes and sliders to their rows, which follow the scrolling.
    fn layout_controls(&mut self) {
        for row in 0..self.rows.len() {
            if let Row::Option(index) = self.rows[row] {
                let rect = self.control_rect(row);
                if let Some(field) = self.fields.get_mut(&index) {
                    field.x = rect.right() - field.w;
                    field.y = rect.y;
                }
                if let Some(slider) = self.sliders.get_mut(&index) {
                    slider.x = rect.x;
                    slider.y = rect.y;
                }
            }
        }
    }

    fn option_row_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let row = self.list.row_at(x, y)?;
        match self.rows[row] {
            Row::Option(index) => Some((row, index)),
            Row::Group(_) => None,
        }
    }

    /// Off while its `enabled_if` option is off.
    fn editable(&self, index: usize) -> bool {
        self.options[index]
            .enabled_if
            .as_ref()
            .is_none_or(|other| self.work.get(other) != Some(&Value::Bool(false)))
    }

    fn set(&mut self, index: usize, value: &Value) {
        let option = &self.options[index];
        if let Ok(value) = option.check_value(value) {
            self.work.insert(option.id.clone(), value);
        }
    }

    /// A box changed: its value if the option takes it, red otherwise.
    fn edited(&mut self, index: usize) {
        let text = self.fields[&index].value();
        let option = &self.options[index];
        let parsed = parse(&option.kind, &text).and_then(|v| option.check_value(&v).ok());
        let field = self.fields.get_mut(&index);
        if let Some(value) = parsed {
            self.invalid.remove(&index);
            if let Some(field) = field {
                field.set_text_color(None);
            }
            self.work.insert(option.id.clone(), value);
        } else {
            self.invalid.insert(index);
            if let Some(field) = field {
                field.set_text_color(Some(INVALID));
            }
        }
        let valid = self.invalid.is_empty();
        self.widgets.set_enabled(Id::Done, valid);
    }

    /// A slider moved.
    fn slid(&mut self, index: usize) {
        let Some(step) = self.sliders.get(&index).map(Slider::step) else {
            return;
        };
        if let Some(value) = slider_value(&self.options[index].kind, step) {
            self.set(index, &value);
        }
    }

    /// A click on a button-like control: bool, choice, key.
    fn press_control(&mut self, index: usize, backwards: bool) {
        let option = &self.options[index];
        let current = self.work.get(&option.id).cloned();
        let next = match (&option.kind, current) {
            (Kind::Bool { .. }, Some(Value::Bool(on))) => Some(Value::Bool(!on)),
            (Kind::Choice { values, control: ChoiceControl::Dropdown, .. }, Some(Value::Text(now))) => {
                let at = values.iter().position(|v| *v == now).unwrap_or(0);
                self.dropdown = Some(Dropdown {
                    index,
                    scroll: at.saturating_sub(DROP_ROWS / 2).min(values.len().saturating_sub(DROP_ROWS)),
                });
                None
            }
            (Kind::Choice { values, .. }, Some(Value::Text(now))) => {
                let at = values.iter().position(|v| *v == now).unwrap_or(0);
                let len = values.len();
                let next = if backwards { (at + len - 1) % len } else { (at + 1) % len };
                Some(Value::Text(values[next].clone()))
            }
            (Kind::Key { .. }, _) => {
                self.capturing = Some(index);
                None
            }
            _ => None,
        };
        if let Some(next) = next {
            self.set(index, &next);
        }
    }

    /// The open dropdown's box below its control (above it near the bottom), its values and state.
    fn dropdown_box(&self) -> Option<(Rect, &[String], Dropdown)> {
        let open = self.dropdown?;
        let Kind::Choice { values, .. } = &self.options[open.index].kind else {
            return None;
        };
        let row = self.rows.iter().position(|r| *r == Row::Option(open.index))?;
        let control = self.control_rect(row);
        let h = values.len().min(DROP_ROWS).nearest_as::<f32>() * DROP_ROW_H + 2.0;
        let y = if control.bottom() + h <= self.height {
            control.bottom()
        } else {
            control.y - h
        };
        Some((Rect::new(control.x, y, VALUE_W, h), values, open))
    }

    /// The position in the values of the dropdown entry at `(x, y)`.
    fn dropdown_entry_at(&self, x: f32, y: f32) -> Option<usize> {
        let (rect, values, open) = self.dropdown_box()?;
        if !rect.contains(x, y) {
            return None;
        }
        let at = open.scroll + ((y - rect.y - 1.0) / DROP_ROW_H).max(0.0).floor().saturating_as::<usize>();
        (at < values.len()).then_some(at)
    }

    /// The option and value a click at `(x, y)` picks from the dropdown.
    fn dropdown_pick(&self, x: f32, y: f32) -> Option<(usize, Value)> {
        let at = self.dropdown_entry_at(x, y)?;
        let (_, values, open) = self.dropdown_box()?;
        Some((open.index, Value::Text(values[at].clone())))
    }

    /// The hovered option's image, once uploaded.
    fn tooltip_image(&self, index: usize) -> Option<TooltipImage> {
        let image = self.images.get(&index)?;
        Some(TooltipImage {
            texture: image.texture?,
            w: image.w,
            h: image.h,
        })
    }

    fn focus_box(&mut self, target: Option<usize>) {
        if let Some(old) = self.typing.and_then(|i| self.fields.get_mut(&i)) {
            old.set_focused(false);
        }
        self.typing = target;
        if let Some(field) = target.and_then(|i| self.fields.get_mut(&i)) {
            field.set_focused(true);
        }
    }

    fn select_category(&mut self, category: usize) {
        self.focus_box(None);
        self.category = category;
        self.sync_tabs();
        self.populate();
    }

    fn press(&mut self, id: Id) -> ScreenAction {
        match id {
            Id::Cancel => ScreenAction::Back,
            Id::Reset => {
                self.work = self.schema.defaults();
                self.make_controls();
                self.layout_controls();
                self.widgets.set_enabled(Id::Done, true);
                ScreenAction::None
            }
            Id::Done => {
                if self.work != self.saved
                    && let Err(e) = self.schema.save(&self.game_dir, &self.mod_id, &self.work)
                {
                    melon_base::warn!("config/{}.toml not saved: {e}", self.mod_id);
                }
                ScreenAction::Back
            }
        }
    }

    /// The label of a button-like control.
    fn control_label(&self, index: usize, lang: &Lang) -> String {
        let option = &self.options[index];
        let value = self.work.get(&option.id);
        match (&option.kind, value) {
            (Kind::Bool { control, .. }, Some(Value::Bool(on))) => {
                let key = match (control, on) {
                    (BoolControl::Tickbox | BoolControl::OnOff, true) => "options.on",
                    (BoolControl::Tickbox | BoolControl::OnOff, false) => "options.off",
                    (BoolControl::YesNo, true) => "gui.yes",
                    (BoolControl::YesNo, false) => "gui.no",
                    (BoolControl::TrueFalse, true) => "melon.mods.config.true",
                    (BoolControl::TrueFalse, false) => "melon.mods.config.false",
                };
                lang.get(key).to_owned()
            }
            (Kind::Choice { .. }, Some(Value::Text(choice))) => tr(lang, choice),
            (Kind::Key { .. }, Some(Value::Text(key))) => {
                let label = InputBind::parse(key).label(lang).into_owned();
                if self.capturing == Some(index) {
                    format!("> {label} <")
                } else {
                    label
                }
            }
            (_, Some(value)) => value_text(value),
            _ => String::new(),
        }
    }

    fn tooltip(&self, index: usize, ui: &Ui) -> Vec<StyledText> {
        let lang = ui.lang;
        let option = &self.options[index];
        let mut lines = vec![StyledText::colored(&tr(lang, &option.name), colors::YELLOW)];
        if let Some(description) = &option.description {
            for line in ui.font().wrap(&tr(lang, description), TOOLTIP_W) {
                lines.push(StyledText::plain(&line));
            }
        }
        let apply = match option.apply {
            Apply::Instant => None,
            Apply::Chunks => Some("melon.mods.config.apply.chunks"),
            Apply::Assets => Some("melon.mods.config.apply.assets"),
            Apply::World => Some("melon.mods.config.apply.world"),
            Apply::Restart => Some("melon.mods.config.apply.restart"),
        };
        if let Some(key) = apply {
            lines.push(StyledText::colored(lang.get(key), colors::GOLD));
        }
        if let Some(default) = option.default_value() {
            let text = lang.format("editGamerule.default", &[&value_text(&default)]);
            lines.push(StyledText::colored(&text, colors::GRAY));
        }
        lines
    }
}

/// A translation key's text, or the text itself.
fn tr(lang: &Lang, text: &str) -> String {
    if lang.has(text) {
        lang.get_dynamic(text).to_owned()
    } else {
        text.to_owned()
    }
}

/// How a value reads in a box or on a slider.
fn value_text(value: &Value) -> String {
    match value {
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => float_text(*f),
        Value::Text(s) => s.clone(),
        Value::List(items) => items.iter().map(value_text).collect::<Vec<_>>().join(", "),
    }
}

/// At most three decimals, without trailing zeros.
fn float_text(f: f64) -> String {
    let text = format!("{f:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_owned() } else { text.to_owned() }
}

/// A box's text as a value of `kind`; the option still checks limits.
fn parse(kind: &Kind, text: &str) -> Option<Value> {
    let text = text.trim();
    match kind {
        Kind::Int { .. } => text.parse().ok().map(Value::Int),
        Kind::Float { .. } => text
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(Value::Float),
        Kind::Text { .. } | Kind::Color { .. } => Some(Value::Text(text.to_owned())),
        Kind::List { entry, .. } => {
            let items = text
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| match entry {
                    ListEntry::Text => Some(Value::Text(s.to_owned())),
                    ListEntry::Int => s.parse().ok().map(Value::Int),
                    ListEntry::Float => s.parse::<f64>().ok().filter(|f| f.is_finite()).map(Value::Float),
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Value::List(items))
        }
        Kind::Bool { .. } | Kind::Choice { .. } | Kind::Key { .. } | Kind::Label => None,
    }
}

/// A number slider's steps and where `value` sits on them.
fn slider_steps(kind: &Kind, value: &Value) -> (u32, u32) {
    match (kind, value) {
        (Kind::Int { min, max, step, .. }, Value::Int(v)) => {
            let steps = ((max - min) / step.max(&1)).saturating_as::<u32>().clamp(1, MAX_STEPS);
            let at = (v - min).nearest_as::<f64>() / (max - min).max(1).nearest_as::<f64>();
            (steps, (at * f64::from(steps)).round().saturating_as::<u32>())
        }
        (Kind::Float { min, max, step, .. }, Value::Float(v)) => {
            let steps = if *step > 0.0 {
                ((max - min) / step).round().saturating_as::<u32>().clamp(1, MAX_STEPS)
            } else {
                FREE_STEPS
            };
            let range = max - min;
            let at = if range > 0.0 { (v - min) / range } else { 0.0 };
            (steps, (at * f64::from(steps)).round().saturating_as::<u32>())
        }
        _ => (1, 0),
    }
}

/// The value at a slider's `step`, on the option's own steps.
fn slider_value(kind: &Kind, step: u32) -> Option<Value> {
    let fraction = |steps: u32| f64::from(step) / f64::from(steps.max(1));
    match kind {
        Kind::Int { min, max, .. } => {
            let (steps, _) = slider_steps(kind, &Value::Int(*min));
            let v = min.nearest_as::<f64>() + fraction(steps) * (max - min).nearest_as::<f64>();
            Some(Value::Int(snap_int(v.round().saturating_as::<i64>(), kind)))
        }
        Kind::Float { min, max, step: own, .. } => {
            let (steps, _) = slider_steps(kind, &Value::Float(*min));
            let mut v = min + fraction(steps) * (max - min);
            if *own > 0.0 {
                v = min + ((v - min) / own).round() * own;
            }
            Some(Value::Float(v.clamp(*min, *max)))
        }
        _ => None,
    }
}

/// `v` on the option's grid of `min + n * step`.
fn snap_int(v: i64, kind: &Kind) -> i64 {
    match kind {
        Kind::Int { min, max, step, .. } => {
            let step = (*step).max(1);
            (min + ((v - min) + step / 2) / step * step).clamp(*min, *max)
        }
        _ => v,
    }
}

/// An option's PNG from the zip, kept at most [`IMAGE_KEEP`] pixels on its long side.
fn option_image(installed: &InstalledMod, name: &str) -> Option<OptionImage> {
    let bytes = installed.read(name)?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let mut image = reader.decode().ok()?.into_rgba8();
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let long = w.max(h);
    if long > IMAGE_KEEP {
        let scaled = |side: u32| (u64::from(side) * u64::from(IMAGE_KEEP) / u64::from(long)).saturating_as::<u32>().max(1);
        image = image::imageops::resize(&image, scaled(w), scaled(h), image::imageops::FilterType::Triangle);
    }
    let (w, h) = image_box(w, h);
    Some(OptionImage {
        pending: Some(image),
        texture: None,
        w,
        h,
    })
}

/// `w` x `h` fit into [`IMAGE_W`] x [`IMAGE_H`]; small images grow by whole steps.
fn image_box(w: u32, h: u32) -> (f32, f32) {
    let (w, h) = (w.nearest_as::<f32>(), h.nearest_as::<f32>());
    let fit = (IMAGE_W / w).min(IMAGE_H / h);
    let scale = if fit >= 1.0 { fit.floor() } else { fit };
    ((w * scale).floor().max(1.0), (h * scale).floor().max(1.0))
}

/// `#rrggbb` / `#aarrggbb` as a colour to fill with.
fn swatch_color(text: &str) -> Option<[f32; 4]> {
    let hex = text.strip_prefix('#')?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    let channel = |shift: u32| f32::from(u8::try_from((value >> shift) & 0xff).unwrap_or(0)) / 255.0;
    match hex.len() {
        6 => Some([channel(16), channel(8), channel(0), 1.0]),
        8 => Some([channel(16), channel(8), channel(0), channel(24)]),
        _ => None,
    }
}

impl Screen for ModConfigScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        self.height = height;
        let layout = self.layout();
        self.list
            .set_bounds(layout.top(), layout.bottom(height), width);
        if self.tabs.len() > 1 {
            let count = self.tabs.len().nearest_as::<f32>();
            let tab_w = ((width - 20.0 - 4.0 * (count - 1.0)) / count).clamp(40.0, 100.0).floor();
            let row_w = tab_w * count + 4.0 * (count - 1.0);
            let mut x = ((width - row_w) / 2.0).floor();
            for tab in &mut self.tabs {
                tab.w = tab_w;
                tab.x = x;
                tab.y = 20.0;
                x += tab_w + 4.0;
            }
        }
        self.populate();
        self.widgets.centered_row(
            &[Id::Reset, Id::Cancel, Id::Done],
            width,
            layout.footer_button_y(height),
            SPACING,
        );
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.list.on_mouse_move(x, y);
        self.widgets.hover(x, y);
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            tab.hovered = i != self.category && Rect::new(tab.x, tab.y, tab.w, tab.h).contains(x, y);
        }
        if let Some(index) = self.dragging
            && self.sliders.get_mut(&index).is_some_and(|s| s.drag(x))
        {
            self.slid(index);
        }
        for slider in self.sliders.values_mut() {
            slider.update_hover(x, y);
        }
        self.layout_controls();
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
        if let Some(index) = self.dragging.take()
            && let Some(slider) = self.sliders.get_mut(&index)
        {
            slider.release();
        }
    }

    fn on_scroll(&mut self, delta: f32) {
        let open = self
            .dropdown_box()
            .map(|(rect, values, open)| (rect.contains(self.mouse.0, self.mouse.1), values.len(), open));
        if let Some((inside, len, open)) = open {
            if inside {
                let scroll = if delta > 0.0 {
                    open.scroll.saturating_sub(1)
                } else {
                    (open.scroll + 1).min(len.saturating_sub(DROP_ROWS))
                };
                self.dropdown = Some(Dropdown { scroll, ..open });
                return;
            }
            self.dropdown = None;
        }
        self.list.on_scroll(delta);
        self.layout_controls();
    }

    fn cursor(&self) -> CursorKind {
        if self.dropdown_entry_at(self.mouse.0, self.mouse.1).is_some() {
            return CursorKind::Pointer;
        }
        if let Some((row, index)) = self.option_row_at(self.mouse.0, self.mouse.1)
            && self.control_rect(row).contains(self.mouse.0, self.mouse.1)
            && self.editable(index)
        {
            return if self.fields.contains_key(&index) {
                CursorKind::Text
            } else {
                CursorKind::Pointer
            };
        }
        self.list
            .cursor()
            .or(self.widgets.cursor())
            .unwrap_or_default()
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        self.dropdown.take().map(|_| ScreenAction::None)
    }

    fn upload_images(&mut self, upload: &mut dyn FnMut(&RgbaImage) -> Option<TextureId>) {
        for image in self.images.values_mut() {
            if let Some(pending) = image.pending.take() {
                image.texture = row_icon::upload_cached(&pending, upload);
            }
        }
    }

    fn capturing_bind(&self) -> bool {
        self.capturing.is_some()
    }

    fn on_bind(&mut self, bind: InputBind, ctx: &ScreenContext) -> ScreenAction {
        if let Some(index) = self.capturing.take() {
            ctx.click();
            self.set(index, &Value::Text(bind.name().to_owned()));
        }
        ScreenAction::None
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        self.capturing = None;
        if self.dropdown.is_some() {
            if let Some((index, value)) = self.dropdown_pick(x, y) {
                ctx.click();
                self.set(index, &value);
            }
            self.dropdown = None;
            return ScreenAction::None;
        }
        if let Some(id) = self.widgets.click(x, y) {
            ctx.click();
            return self.press(id);
        }
        if let Some(tab) = self
            .tabs
            .iter()
            .position(|t| Rect::new(t.x, t.y, t.w, t.h).contains(x, y))
        {
            if tab != self.category {
                ctx.click();
                self.select_category(tab);
            }
            return ScreenAction::None;
        }
        if let Some(row) = self.list.row_at(x, y)
            && let Row::Group(g) = self.rows[row]
        {
            ctx.click();
            self.groups[g].collapsed = !self.groups[g].collapsed;
            self.populate();
            return ScreenAction::None;
        }
        let hit = self
            .option_row_at(x, y)
            .filter(|&(row, index)| self.control_rect(row).contains(x, y) && self.editable(index));
        let Some((_, index)) = hit else {
            self.focus_box(None);
            self.list.on_click(x, y);
            self.list.select(None);
            return ScreenAction::None;
        };
        if self.fields.contains_key(&index) && self.fields[&index].contains(x, y) {
            self.focus_box(Some(index));
            if let Some(field) = self.fields.get_mut(&index) {
                field.click(x, y);
            }
        } else if self.sliders.contains_key(&index) {
            self.focus_box(None);
            if self.sliders.get_mut(&index).and_then(|s| s.press(x, y)).is_some() {
                self.dragging = Some(index);
                self.slid(index);
            }
        } else if !self.fields.contains_key(&index) {
            ctx.click();
            self.focus_box(None);
            self.press_control(index, ctx.modifiers.shift);
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if let Some(index) = self.typing {
            if matches!(event, TextEvent::Enter) {
                self.focus_box(None);
            } else if self.fields.get_mut(&index).is_some_and(|f| f.handle(&event)) {
                self.edited(index);
            }
            return ScreenAction::None;
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => {
                ctx.click();
                self.press(id)
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let layout = self.layout();
        let center = (self.width / 2.0).floor();
        ui.centered(&self.title, center, 6.0, [1.0; 4]);
        if self.tabs.len() > 1 {
            for tab in &self.tabs {
                tab.draw(ui);
            }
        }
        ui.list_background(layout.top(), layout.bottom(ui.height));
        let lang = ui.lang;
        self.list.draw_rows(ui, |ui, row, rect| match self.rows[row] {
            Row::Group(g) => {
                let group = &self.groups[g];
                let arrow = if group.collapsed { "+ " } else { "- " };
                let text = format!("{arrow}{}", tr(lang, &group.name));
                let text = ui.ellipsize(&text, rect.w - 8.0);
                let x = (rect.x + rect.w / 2.0 - ui.text_width(&text) / 2.0).floor();
                ui.text(&text, x, rect.y + 8.0, YELLOW);
            }
            Row::Option(index) => self.draw_option(ui, row, index, rect),
        });
        self.widgets.draw(ui);

        if self.dropdown.is_some() {
            self.draw_dropdown(ui);
        } else if let Some(row) = self.list.row_at(self.mouse.0, self.mouse.1) {
            let (lines, image) = match self.rows[row] {
                Row::Option(index) if !self.control_rect(row).contains(self.mouse.0, self.mouse.1) => {
                    (Some(self.tooltip(index, ui)), self.tooltip_image(index))
                }
                Row::Group(g) => (
                    self.groups[g].description.as_ref().map(|d| {
                        ui.font()
                            .wrap(&tr(lang, d), TOOLTIP_W)
                            .iter()
                            .map(|l| StyledText::plain(l))
                            .collect()
                    }),
                    None,
                ),
                Row::Option(_) => (None, None),
            };
            if let Some(lines) = lines {
                ui.mouse_tooltip_image(&lines, image, self.mouse);
            }
        }
    }
}

impl ModConfigScreen {
    fn draw_option(&self, ui: &mut Ui, row: usize, index: usize, rect: Rect) {
        let option = &self.options[index];
        let lang = ui.lang;
        let editable = self.editable(index);
        let name_color = if editable { [1.0; 4] } else { GRAY };
        if matches!(option.kind, Kind::Label) {
            for (i, line) in ui.font().wrap(&tr(lang, &option.name), rect.w - 8.0).iter().take(2).enumerate() {
                ui.text(line, rect.x + 4.0, rect.y + 3.0 + i.nearest_as::<f32>() * 10.0, GRAY);
            }
            return;
        }
        let name = ui.ellipsize(&tr(lang, &option.name), NAME_W);
        ui.text(&name, rect.x + 4.0, rect.y + 8.0, name_color);
        let control = self.control_rect(row);
        if let Some(field) = self.fields.get(&index) {
            if let Kind::Color { .. } = option.kind {
                let swatch = Rect::new(control.x, control.y, SWATCH, SWATCH);
                ui.fill(swatch, [0.0, 0.0, 0.0, 1.0]);
                if let Some(color) = swatch_color(&field.value()) {
                    ui.fill(Rect::new(swatch.x + 1.0, swatch.y + 1.0, SWATCH - 2.0, SWATCH - 2.0), color);
                }
            }
            field.draw(ui);
            return;
        }
        if let Some(slider) = self.sliders.get(&index) {
            let label = self
                .work
                .get(&option.id)
                .map_or_else(String::new, value_text);
            slider.draw_labeled(ui, &label);
            return;
        }
        let mut button = Button::sized("", VALUE_W, BUTTON_H);
        button.x = control.x;
        button.y = control.y;
        button.enabled = editable;
        button.hovered = editable && control.contains(self.mouse.0, self.mouse.1);
        let dropdown = matches!(option.kind, Kind::Choice { control: ChoiceControl::Dropdown, .. });
        let label = self.control_label(index, lang);
        let label = ui.ellipsize(&label, VALUE_W - if dropdown { 24.0 } else { 8.0 });
        if self.capturing == Some(index) {
            button.draw_labeled_colored(ui, &label, YELLOW);
        } else {
            button.draw_labeled(ui, &label);
        }
        if dropdown {
            let color = if editable { [1.0; 4] } else { GRAY };
            let (x, y) = (control.right() - 11.0, control.y + 9.0);
            for (i, w) in [5.0, 3.0, 1.0].into_iter().enumerate() {
                let i = i.nearest_as::<f32>();
                ui.fill(Rect::new(x + i, y + i, w, 1.0), color);
            }
        }
    }

    /// The open dropdown's list over the rows below its control.
    fn draw_dropdown(&self, ui: &mut Ui) {
        let Some((rect, values, open)) = self.dropdown_box() else {
            return;
        };
        let lang = ui.lang;
        let current = self.work.get(&self.options[open.index].id);
        let hovered = self.dropdown_entry_at(self.mouse.0, self.mouse.1);
        ui.fill(rect, [0.63, 0.63, 0.63, 1.0]);
        ui.fill(Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0), [0.0, 0.0, 0.0, 1.0]);
        for (i, value) in values.iter().enumerate().skip(open.scroll).take(DROP_ROWS) {
            let y = rect.y + 1.0 + (i - open.scroll).nearest_as::<f32>() * DROP_ROW_H;
            let entry = Rect::new(rect.x + 1.0, y, rect.w - 2.0, DROP_ROW_H);
            if hovered == Some(i) {
                ui.fill(entry, [1.0, 1.0, 1.0, 0.25]);
            }
            let color = if matches!(current, Some(Value::Text(now)) if now == value) {
                YELLOW
            } else {
                [1.0; 4]
            };
            let label = ui.ellipsize(&tr(lang, value), entry.w - 10.0);
            ui.text(&label, entry.x + 3.0, y + 2.0, color);
        }
        if values.len() > DROP_ROWS {
            let len = values.len().nearest_as::<f32>();
            let track = rect.h - 2.0;
            let thumb = Rect::new(
                rect.right() - 3.0,
                rect.y + 1.0 + track * open.scroll.nearest_as::<f32>() / len,
                2.0,
                track * DROP_ROWS.nearest_as::<f32>() / len,
            );
            ui.fill(thumb, GRAY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(text: &str) -> Kind {
        let schema = ConfigSchema::parse(&format!(
            "[[category]]\nid = \"c\"\nname = \"c\"\n[[category.option]]\nid = \"o\"\n{text}\n"
        ))
        .unwrap_or_else(|e| panic!("{e}"));
        schema.options().next().unwrap().kind.clone()
    }

    #[test]
    fn an_int_slider_lands_on_its_steps() {
        let k = kind("type = \"int\"\nmin = 0\nmax = 100\nstep = 5\ndefault = 35");
        let (steps, at) = slider_steps(&k, &Value::Int(35));
        assert_eq!((steps, at), (20, 7));
        assert_eq!(slider_value(&k, 7), Some(Value::Int(35)));
        assert_eq!(slider_value(&k, 20), Some(Value::Int(100)));
    }

    #[test]
    fn a_float_slider_keeps_its_step() {
        let k = kind("type = \"float\"\nmin = 0.5\nmax = 50\nstep = 0.5\ndefault = 5");
        let (steps, at) = slider_steps(&k, &Value::Float(5.0));
        assert_eq!((steps, at), (99, 9));
        assert_eq!(slider_value(&k, at), Some(Value::Float(5.0)));
        let free = kind("type = \"float\"\nmin = 0\nmax = 1");
        assert_eq!(slider_steps(&free, &Value::Float(0.25)), (FREE_STEPS, 25));
    }

    #[test]
    fn boxes_parse_as_their_type() {
        let list = kind("type = \"list\"\nentry = \"int\"");
        assert_eq!(
            parse(&list, "1, 2,3"),
            Some(Value::List(vec![Value::Int(1), Value::Int(2), Value::Int(3)]))
        );
        assert_eq!(parse(&list, "1, x"), None);
        let float = kind("type = \"float\"\nmin = 0\nmax = 1");
        assert_eq!(parse(&float, " 0.5 "), Some(Value::Float(0.5)));
        assert_eq!(parse(&float, "NaN"), None);
        assert_eq!(float_text(2.5), "2.5");
        assert_eq!(float_text(3.0), "3");
    }

    #[test]
    fn option_images_fit_the_tooltip() {
        assert_eq!(image_box(16, 16), (112.0, 112.0));
        assert_eq!(image_box(40, 20), (200.0, 100.0));
        assert_eq!(image_box(400, 100), (200.0, 50.0));
    }

    #[test]
    fn colours_fill_their_swatch() {
        assert_eq!(swatch_color("#ff0000"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(swatch_color("#80000000").map(|c| c[3] > 0.5), Some(true));
        assert_eq!(swatch_color("red"), None);
    }
}

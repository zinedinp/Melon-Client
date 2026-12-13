//! `RealmsSettingsTab`: the realm's name and description, its render and simulation distances,
//! its region preference and Close / Reopen Realm, in a `ScrollableLayout`.
//!
//! The tab keeps its own widgets ([`SettingsId`]): they scroll and are clipped to the layout.
//! What `save()` sends is [`model::settings_save`]; the configure screen sends it.

use melon_services::realms::dto::{
    RealmTierConfigurationDto, RealmTierRangeDto, RealmsRegion, RealmsServer,
    RegionSelectionPreference, ServiceQuality, State,
};
use miraculix::cast::Cast;

use super::super::common::screen::{COLOR_SOFT_RED, rgb};
use super::model::{self, RegionSelection, SettingsSave, quality_of};
use crate::screen::{CursorKind, ScreenContext, TextEvent};
use crate::screens::friends::scroll::ScrollArea;
use crate::screens::options::value_label;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::slider::Slider;
use crate::widgets::{Rect, Ui};

/// `RealmsSettingsTab.COMPONENT_WIDTH`.
const COMPONENT_WIDTH: f32 = 212.0;
/// `content.defaultCellSetting().padding(8)`.
const PADDING: f32 = 8.0;
/// `CommonLayouts.labeledElement`: the label, 4, the element.
const LABEL_OFFSET: f32 = LINE_HEIGHT + 4.0;
/// `ScrollableLayout`'s reserve on each side (`ReserveStrategy.BOTH`): the scrollbar and its
/// spacing.
const SCROLLBAR_RESERVE: f32 = 6.0 + 4.0;
/// `EditBox.setMaxLength(32)` of both boxes.
const MAX_LENGTH: usize = 32;
/// `StringWidget(192, 9)` and `ImageWidget.sprite(10, 8)` of the selected region.
const REGION_TEXT_W: f32 = 192.0;
const REGION_ICON_W: f32 = 10.0;
const REGION_ICON_H: f32 = 8.0;
/// `EditBox.DEFAULT_TEXT_COLOR` (`-2039584`).
const COLOR_TEXT: u32 = 0xE0_E0E0;
/// `ChatFormatting.GRAY`.
const COLOR_GRAY_FORMAT: u32 = 0xAA_AAAA;

/// The tab's widgets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsId {
    /// `nameEdit`.
    Name,
    /// `descEdit`.
    Description,
    /// `mco.configure.world.buttons.region_preference`: `openPreferenceSelector`.
    RegionPreference,
    /// `closeOpenButton`.
    CloseOpen,
}

/// What a click or key on the tab asks of the configure screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    /// `openPreferenceSelector`.
    SelectRegion,
    /// `closeOpenButton`'s press.
    CloseOpen,
}

/// `currentOrDefault(range)`.
#[must_use]
pub fn current_or_default(range: &RealmTierRangeDto) -> i32 {
    range.current.unwrap_or(range.default_value)
}

/// `isRealmNameValid`: not blank, no whitespace around it.
#[must_use]
pub fn name_valid(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty() && name.len() == trimmed.len()
}

/// `createDistanceOption`: an `OptionInstance` slider over the tier's range.
struct DistanceOption {
    caption: &'static str,
    tooltip: &'static str,
    min: i32,
    slider: Slider,
}

impl DistanceOption {
    fn new(
        caption: &'static str,
        tooltip: &'static str,
        range: &RealmTierRangeDto,
        value: i32,
    ) -> Self {
        let min = range.min;
        let steps = (range.max - min).max(1).unsigned_abs();
        let step = (value - min).clamp(0, range.max - min).unsigned_abs();
        Self {
            caption,
            tooltip,
            min,
            slider: Slider::new(steps, step, COMPONENT_WIDTH, BUTTON_H),
        }
    }

    /// `get()`.
    fn value(&self) -> i32 {
        self.min + self.slider.step().saturating_as::<i32>()
    }

    /// `options.generic_value` of the caption and `options.chunks`.
    fn label(&self, ctx_lang: &melon_assets::i18n::Lang) -> String {
        let chunks = ctx_lang.format("options.chunks", &[&self.value().to_string()]);
        value_label(ctx_lang, self.caption, &chunks)
    }
}

/// What `save()` found.
#[derive(Debug, PartialEq)]
pub enum SaveCheck {
    /// Nothing to send: saved already (`return true`).
    Saved,
    /// `saveSettings(...)`: send it; on failure the distances go back to `previous`.
    Send {
        save: Box<SettingsSave>,
        previous: (i32, i32),
    },
}

/// The tab's elements, relative to the top of its content.
#[derive(Clone, Copy, Debug, Default)]
struct Rows {
    name: f32,
    description: f32,
    render: Option<f32>,
    simulation: Option<f32>,
    region: f32,
    close_open: f32,
    height: f32,
}

impl Rows {
    /// `LinearLayout.vertical()` with each child padded 8: two labelled boxes, the labelled
    /// sliders, the labelled region (its text over its button), the close/open button.
    fn new(sliders: bool) -> Self {
        let labeled = PADDING + LABEL_OFFSET + BUTTON_H + PADDING;
        let mut y = 0.0;
        let mut next = |height: f32| {
            let top = y;
            y += height;
            top
        };
        let name = next(labeled);
        let description = next(labeled);
        let render = sliders.then(|| next(labeled));
        let simulation = sliders.then(|| next(labeled));
        let region = next(PADDING + LABEL_OFFSET + LINE_HEIGHT + BUTTON_H + PADDING);
        let close_open = next(PADDING + BUTTON_H + PADDING);
        Self {
            name,
            description,
            render,
            simulation,
            region,
            close_open,
            height: y,
        }
    }
}

/// `RealmsSettingsTab`.
pub struct SettingsTab {
    widgets: WidgetSet<SettingsId>,
    /// `regionServiceQuality`.
    qualities: Vec<(RealmsRegion, ServiceQuality)>,
    render: Option<DistanceOption>,
    simulation: Option<DistanceOption>,
    /// `initialRenderDistance`, `initialSimulationDistance`.
    initial_render: i32,
    initial_simulation: i32,
    /// `preferredRegionSelection`.
    selection: RegionSelection,
    scroll: ScrollArea,
    rows: Rows,
    /// The content's left edge and the slider being dragged.
    content_x: f32,
    dragging: Option<bool>,
    mouse: (f32, f32),
}

impl SettingsTab {
    /// `new RealmsSettingsTab(configurationScreen, minecraft, serverData, tierConfiguration,
    /// regionServiceQuality)`.
    #[must_use]
    pub fn new(
        server: &mut RealmsServer,
        tier: Option<&RealmTierConfigurationDto>,
        qualities: Vec<(RealmsRegion, ServiceQuality)>,
    ) -> Self {
        let (mut initial_render, mut initial_simulation) = (0, 0);
        let (render, simulation) = match tier {
            Some(tier) => {
                initial_render = current_or_default(&tier.render_distance);
                initial_simulation = current_or_default(&tier.sim_distance);
                (
                    Some(DistanceOption::new(
                        "mco.configure.world.renderDistance",
                        "mco.configure.world.renderDistance.tooltip",
                        &tier.render_distance,
                        initial_render,
                    )),
                    Some(DistanceOption::new(
                        "mco.configure.world.simulationDistance",
                        "mco.configure.world.simulationDistance.tooltip",
                        &tier.sim_distance,
                        initial_simulation,
                    )),
                )
            }
            None => (None, None),
        };
        let mut name = EditBox::new("mco.configure.world.name", COMPONENT_WIDTH, BUTTON_H);
        name.set_max_length(MAX_LENGTH);
        let mut description =
            EditBox::new("mco.configure.world.description", COMPONENT_WIDTH, BUTTON_H);
        description.set_max_length(MAX_LENGTH);
        let mut close_open = Button::sized("", COMPONENT_WIDTH, BUTTON_H);
        close_open.enabled = false;
        let widgets = WidgetSet::new()
            .with_field(SettingsId::Name, name)
            .with_field(SettingsId::Description, description)
            .with_button(
                SettingsId::RegionPreference,
                Button::sized(
                    "mco.configure.world.buttons.region_preference",
                    COMPONENT_WIDTH,
                    BUTTON_H,
                ),
            )
            .with_button(SettingsId::CloseOpen, close_open);
        let sliders = render.is_some() && simulation.is_some();
        let mut tab = Self {
            widgets,
            qualities,
            render,
            simulation,
            initial_render,
            initial_simulation,
            selection: RegionSelection::of(&server.region_selection_preference),
            scroll: ScrollArea::default(),
            rows: Rows::new(sliders),
            content_x: 0.0,
            dragging: None,
            mouse: (-1.0, -1.0),
        };
        tab.update_data(server);
        tab
    }

    /// `updateData` (and `onSelected`): a manual preference without a region takes the first
    /// one; the close/open button, the selection, the name and description from the realm.
    pub fn update_data(&mut self, server: &mut RealmsServer) {
        let preference = &mut server.region_selection_preference;
        if preference.region_selection_preference == RegionSelectionPreference::Manual
            && preference.preferred_region.is_none()
            && let Some((first, _)) = self.qualities.first()
        {
            preference.preferred_region = Some(*first);
        }
        let key = if server.state == State::Open {
            "mco.configure.world.buttons.close"
        } else {
            "mco.configure.world.buttons.open"
        };
        let close_open = self.widgets.button_mut(SettingsId::CloseOpen);
        close_open.label = key.into();
        close_open.enabled = true;
        self.selection = RegionSelection::of(&server.region_selection_preference);
        self.widgets
            .field_mut(SettingsId::Name)
            .set_value(server.name.as_deref().unwrap_or(""));
        self.widgets
            .field_mut(SettingsId::Description)
            .set_value(&server.motd);
        self.name_changed();
    }

    /// `nameEdit.setResponder`: soft red while the name isn't valid.
    fn name_changed(&mut self) {
        let valid = name_valid(&self.widgets.field(SettingsId::Name).value());
        let color = if valid { COLOR_TEXT } else { COLOR_SOFT_RED };
        self.widgets
            .field_mut(SettingsId::Name)
            .set_text_color(Some(rgb(color)));
    }

    /// `applyRegionPreferenceSelection`.
    pub fn apply_region(&mut self, selection: RegionSelection) {
        self.selection = selection;
    }

    /// `preferredRegionSelection`.
    #[must_use]
    pub fn selection(&self) -> RegionSelection {
        self.selection
    }

    /// `regionServiceQuality`.
    #[must_use]
    pub fn qualities(&self) -> &[(RealmsRegion, ServiceQuality)] {
        &self.qualities
    }

    /// `save()`'s check: nothing changed, or what `saveSettings` sends. The distances count as
    /// saved from here; [`Self::restore_distances`] undoes that when the call fails.
    pub fn save(&mut self, server: &RealmsServer) -> SaveCheck {
        let name = self.widgets.field(SettingsId::Name).value();
        let realm_name = name.trim();
        let description = self.widgets.field(SettingsId::Description).value();
        let render = self
            .render
            .as_ref()
            .map_or(self.initial_render, DistanceOption::value);
        let simulation = self
            .simulation
            .as_ref()
            .map_or(self.initial_simulation, DistanceOption::value);
        let updated_render = (render != self.initial_render).then_some(render);
        let updated_simulation = (simulation != self.initial_simulation).then_some(simulation);
        let current = &server.region_selection_preference;
        if server.name.as_deref() == Some(realm_name)
            && description == server.motd
            && self.selection.preference == current.region_selection_preference
            && self.selection.region == current.preferred_region
            && updated_render.is_none()
            && updated_simulation.is_none()
        {
            return SaveCheck::Saved;
        }
        let previous = (self.initial_render, self.initial_simulation);
        self.initial_render = render;
        self.initial_simulation = simulation;
        match model::settings_save(
            server,
            realm_name,
            &description,
            self.selection,
            updated_render,
            updated_simulation,
        ) {
            Some(save) => SaveCheck::Send {
                save: Box::new(save),
                previous,
            },
            None => SaveCheck::Saved,
        }
    }

    /// The save failed: the distances it would have set aren't the realm's.
    pub fn restore_distances(&mut self, previous: (i32, i32)) {
        (self.initial_render, self.initial_simulation) = previous;
    }

    /// `doLayout` in `area`: the scrollable layout as high as the area less 2, centred, a sixth
    /// of the free height above it.
    pub fn layout(&mut self, area: Rect) {
        let container_w = COMPONENT_WIDTH + PADDING * 2.0 + SCROLLBAR_RESERVE * 2.0;
        let container_h = self.rows.height.min((area.h - 2.0).max(0.0));
        let x = area.x + ((area.w - container_w) * 0.5).trunc();
        let y = area.y + ((area.h - container_h) / 6.0).trunc();
        self.scroll
            .set(Rect::new(x, y, container_w, container_h), self.rows.height);
        self.content_x = x + SCROLLBAR_RESERVE;
        self.place();
    }

    /// The widgets where the scroll puts them.
    fn place(&mut self) {
        let x = self.content_x + PADDING;
        let top = self.scroll.area().y - self.scroll.offset() + PADDING;
        let rows = self.rows;
        self.widgets
            .set_position(SettingsId::Name, x, top + rows.name + LABEL_OFFSET);
        self.widgets.set_position(
            SettingsId::Description,
            x,
            top + rows.description + LABEL_OFFSET,
        );
        self.widgets.set_position(
            SettingsId::RegionPreference,
            x,
            top + rows.region + LABEL_OFFSET + LINE_HEIGHT,
        );
        self.widgets
            .set_position(SettingsId::CloseOpen, x, top + rows.close_open);
        for (option, row) in [
            (&mut self.render, rows.render),
            (&mut self.simulation, rows.simulation),
        ] {
            if let (Some(option), Some(row)) = (option, row) {
                option.slider.x = x;
                option.slider.y = top + row + LABEL_OFFSET;
            }
        }
    }

    fn sliders_mut(&mut self) -> impl Iterator<Item = &mut DistanceOption> {
        self.render.iter_mut().chain(self.simulation.iter_mut())
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.scroll.on_mouse_move(x, y);
        self.place();
        let inside = self.scroll.area().contains(x, y);
        let (hx, hy) = if inside { (x, y) } else { (-1.0, -1.0) };
        self.widgets.hover(hx, hy);
        let dragging = self.dragging;
        for (i, option) in self.sliders_mut().enumerate() {
            option.slider.update_hover(hx, hy);
            if dragging == Some(i == 0) {
                option.slider.drag(x);
            }
        }
    }

    pub fn on_mouse_up(&mut self) {
        self.scroll.on_mouse_up();
        self.dragging = None;
        for option in self.sliders_mut() {
            option.slider.release();
        }
    }

    pub fn on_scroll(&mut self, delta: f32) {
        self.scroll.on_scroll(delta);
        self.place();
    }

    /// A click inside the layout.
    pub fn click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> Option<SettingsAction> {
        if !self.scroll.area().contains(x, y) {
            self.widgets.blur();
            return None;
        }
        if self.scroll.on_click(x, y) {
            return None;
        }
        let mut pressed = None;
        for (i, option) in self.sliders_mut().enumerate() {
            if option.slider.press(x, y).is_some() {
                pressed = Some(i == 0);
            }
        }
        if pressed.is_some() {
            self.dragging = pressed;
            self.widgets.blur();
            ctx.click();
            return None;
        }
        match self.widgets.click(x, y)? {
            SettingsId::RegionPreference => {
                ctx.click();
                Some(SettingsAction::SelectRegion)
            }
            SettingsId::CloseOpen => {
                ctx.click();
                Some(SettingsAction::CloseOpen)
            }
            SettingsId::Name | SettingsId::Description => None,
        }
    }

    /// A key: the focused box edited, or a focused button pressed. `None` when the tab doesn't
    /// take it.
    pub fn key(
        &mut self,
        event: &TextEvent,
        ctx: &ScreenContext,
    ) -> Option<Option<SettingsAction>> {
        match self.widgets.key(event) {
            KeyResult::Ignored => None,
            KeyResult::Edited(id) => {
                if id == SettingsId::Name {
                    self.name_changed();
                }
                Some(None)
            }
            KeyResult::Pressed(SettingsId::RegionPreference) => {
                ctx.click();
                Some(Some(SettingsAction::SelectRegion))
            }
            KeyResult::Pressed(SettingsId::CloseOpen) => {
                ctx.click();
                Some(Some(SettingsAction::CloseOpen))
            }
            KeyResult::Taken | KeyResult::Pressed(_) => Some(None),
        }
    }

    /// The tab lost the screen: no focus left in it.
    pub fn blur(&mut self) {
        self.widgets.blur();
        self.widgets.hover(-1.0, -1.0);
    }

    #[must_use]
    pub fn cursor(&self) -> Option<CursorKind> {
        self.scroll
            .cursor()
            .or_else(|| {
                self.render
                    .iter()
                    .chain(self.simulation.iter())
                    .find_map(|option| crate::widgets::Widget::cursor(&option.slider))
            })
            .or_else(|| self.widgets.cursor())
    }

    /// The layout, clipped to its area, its scrollbar and the hovered element's tooltip.
    pub fn draw(&self, ui: &mut Ui) {
        let lang = ui.lang;
        let area = self.scroll.area();
        let x = self.content_x + PADDING;
        let top = area.y - self.scroll.offset() + PADDING;
        let rows = self.rows;
        ui.clip(area);
        let mut labels = vec![
            ("mco.configure.world.name", rows.name),
            ("mco.configure.world.description", rows.description),
            ("mco.configure.world.region_preference", rows.region),
        ];
        for (option, row) in [
            (&self.render, rows.render),
            (&self.simulation, rows.simulation),
        ] {
            if let (Some(option), Some(row)) = (option, row) {
                labels.push((option.caption, row));
                option.slider.draw_labeled(ui, &option.label(lang));
            }
        }
        for (key, row) in labels {
            ui.text(lang.get(key), x, top + row, [1.0; 4]);
        }
        // `selectedRegionStringWidget` and `selectedRegionImageWidget`.
        let region_y = top + rows.region + LABEL_OFFSET;
        let region = ui.ellipsize(lang.get(self.selection.name_key()), REGION_TEXT_W);
        ui.text(&region, x, region_y, rgb(COLOR_GRAY_FORMAT));
        if self.selection.preference == RegionSelectionPreference::Manual {
            let quality = quality_of(&self.qualities, self.selection.region)
                .unwrap_or(ServiceQuality::Unknown);
            let sprite = ui.assets.realms.service_quality(quality);
            ui.sprite(
                sprite,
                Rect::new(
                    x + COMPONENT_WIDTH - REGION_ICON_W,
                    region_y,
                    REGION_ICON_W,
                    REGION_ICON_H,
                ),
            );
        }
        self.widgets.draw(ui);
        ui.unclip();
        self.scroll.draw_scrollbar(ui);
        self.draw_tooltip(ui);
    }

    /// The name's validation tooltip, a slider's tooltip.
    fn draw_tooltip(&self, ui: &mut Ui) {
        let mouse = self.mouse;
        if !self.scroll.area().contains(mouse.0, mouse.1) {
            return;
        }
        let name = self.widgets.field(SettingsId::Name);
        let name_rect = crate::widgets::Widget::rect(name);
        if name_rect.contains(mouse.0, mouse.1) && !name_valid(&name.value()) {
            let text = ui
                .tr("mco.configure.world.name.validation.whitespace")
                .to_owned();
            ui.widget_tooltip(&text, mouse, name_rect);
            return;
        }
        for option in self.render.iter().chain(self.simulation.iter()) {
            let rect = crate::widgets::Widget::rect(&option.slider);
            if rect.contains(mouse.0, mouse.1) {
                let text = ui.lang.get(option.tooltip).to_owned();
                ui.widget_tooltip(&text, mouse, rect);
                return;
            }
        }
    }
}

/// `getTranslatableFromPreference` as a component, for tests.
#[cfg(test)]
fn preference_component(selection: RegionSelection) -> melon_protocol::component::Component {
    super::super::common::text::colored(
        super::super::common::text::key_component(selection.name_key()),
        COLOR_GRAY_FORMAT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::dto::{RealmsSlot, RegionSelectionPreferenceDto};

    fn server() -> RealmsServer {
        let mut server = RealmsServer::parse("{}");
        for slot in 1..=3 {
            server.slots.insert(slot, RealmsSlot::defaults(slot));
        }
        server.active_slot = 1;
        server.name = Some("Realm".into());
        server.motd = "Hi".into();
        server.state = State::Open;
        server.region_selection_preference =
            RegionSelectionPreferenceDto::new(RegionSelectionPreference::AutomaticOwner, None);
        server
    }

    fn tier() -> RealmTierConfigurationDto {
        RealmTierConfigurationDto {
            render_distance: RealmTierRangeDto {
                min: 2,
                max: 32,
                default_value: 12,
                current: Some(10),
            },
            sim_distance: RealmTierRangeDto {
                min: 5,
                max: 12,
                default_value: 8,
                current: None,
            },
        }
    }

    #[test]
    fn names_must_not_be_padded() {
        assert!(name_valid("Realm"));
        assert!(name_valid("My Realm"));
        assert!(!name_valid(""));
        assert!(!name_valid("   "));
        assert!(!name_valid(" Realm"));
        assert!(!name_valid("Realm "));
    }

    #[test]
    fn the_tab_takes_the_realm_and_its_tier() {
        let mut server = server();
        let tab = SettingsTab::new(&mut server, Some(&tier()), Vec::new());
        assert_eq!((tab.initial_render, tab.initial_simulation), (10, 8));
        assert_eq!(tab.render.as_ref().map(DistanceOption::value), Some(10));
        assert_eq!(tab.widgets.field(SettingsId::Name).value(), "Realm");
        assert_eq!(
            tab.widgets.button(SettingsId::CloseOpen).label,
            "mco.configure.world.buttons.close".into()
        );
        assert!(tab.widgets.button(SettingsId::CloseOpen).enabled);
        assert!(tab.rows.render.is_some());
        let mut closed = server.clone();
        closed.state = State::Closed;
        let no_tier = SettingsTab::new(&mut closed, None, Vec::new());
        assert_eq!(
            no_tier.widgets.button(SettingsId::CloseOpen).label,
            "mco.configure.world.buttons.open".into()
        );
        assert!(no_tier.rows.render.is_none());
        assert!(no_tier.rows.height < tab.rows.height);
    }

    #[test]
    fn a_manual_preference_takes_the_first_region() {
        let mut server = server();
        server.region_selection_preference =
            RegionSelectionPreferenceDto::new(RegionSelectionPreference::Manual, None);
        let qualities = vec![
            (RealmsRegion::NorthEurope, ServiceQuality::Great),
            (RealmsRegion::EastUs, ServiceQuality::Poor),
        ];
        let tab = SettingsTab::new(&mut server, None, qualities);
        assert_eq!(
            server.region_selection_preference.preferred_region,
            Some(RealmsRegion::NorthEurope)
        );
        assert_eq!(tab.selection().region, Some(RealmsRegion::NorthEurope));
        assert_eq!(
            preference_component(tab.selection()),
            super::super::super::common::text::colored(
                super::super::super::common::text::key_component(
                    RealmsRegion::NorthEurope.translation_key()
                ),
                COLOR_GRAY_FORMAT
            )
        );
    }

    #[test]
    fn saving_sends_only_changes_and_can_be_undone() {
        let mut server = server();
        let mut tab = SettingsTab::new(&mut server, Some(&tier()), Vec::new());
        assert_eq!(tab.save(&server), SaveCheck::Saved);

        tab.widgets
            .field_mut(SettingsId::Name)
            .set_value("  New name ");
        let SaveCheck::Send { save, previous } = tab.save(&server) else {
            panic!("the name changed");
        };
        assert_eq!(save.name, "New name");
        assert!(save.configuration_changed);
        assert_eq!(save.render_distance, None);
        assert_eq!(previous, (10, 8));

        tab.widgets.field_mut(SettingsId::Name).set_value("Realm");
        if let Some(render) = &mut tab.render {
            render.slider.set_step(14);
        }
        let SaveCheck::Send { save, previous } = tab.save(&server) else {
            panic!("the distance changed");
        };
        assert_eq!(save.render_distance, Some(16));
        assert!(!save.configuration_changed);
        assert_eq!(tab.initial_render, 16);
        tab.restore_distances(previous);
        assert_eq!(tab.initial_render, 10);

        tab.apply_region(RegionSelection::new(
            RegionSelectionPreference::Manual,
            Some(RealmsRegion::EastUs),
        ));
        let SaveCheck::Send { save, .. } = tab.save(&server) else {
            panic!("the region changed");
        };
        assert_eq!(save.region.preferred_region, Some(RealmsRegion::EastUs));
    }

    #[test]
    fn the_layout_scrolls_inside_the_tab() {
        let mut server = server();
        let mut tab = SettingsTab::new(&mut server, Some(&tier()), Vec::new());
        // Two boxes, two sliders, the region, the button: 4 * 49 + 58 + 36.
        assert!((tab.rows.height - 290.0).abs() < f32::EPSILON);
        tab.layout(Rect::new(0.0, 24.0, 400.0, 183.0));
        let area = tab.scroll.area();
        assert_eq!((area.x, area.y, area.w, area.h), (76.0, 24.0, 248.0, 181.0));
        let name = tab.widgets.field(SettingsId::Name);
        assert_eq!((name.x, name.y), (94.0, 24.0 + 8.0 + 13.0));
    }
}

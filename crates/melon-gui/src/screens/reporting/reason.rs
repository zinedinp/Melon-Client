//! Vanilla `ReportReasonSelectionScreen`: the report categories and what each covers.

use melon_services::ReportType;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::menu::confirm_link::confirm_link_screen;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, SPACING};
use crate::widgets::scroll_list::{ListClick, ScrollList};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};
use miraculix::cast::Cast;

use super::form::{Returned, Slot};
use super::model::ReportReason;
use super::ui::outline;

/// `DESCRIPTION_BOX_WIDTH`, `DESCRIPTION_BOX_HEIGHT`, `PADDING`.
const BOX_W: f32 = 320.0;
const BOX_H: f32 = 62.0;
const PADDING: f32 = 4.0;
/// `ReasonSelectionList`'s row height and width.
const ROW_H: f32 = 18.0;
const ROW_W: f32 = 320.0;
/// `CommonLinks.REPORTING_HELP`.
const REPORTING_HELP: &str = "https://aka.ms/aboutjavareporting";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    ReadInfo,
    Done,
}

pub struct ReasonScreen {
    /// The reasons that fit the report's type.
    reasons: Vec<ReportReason>,
    list: ScrollList,
    widgets: WidgetSet<Id>,
    slot: Slot,
    size: (f32, f32),
}

impl ReasonScreen {
    /// `new ReportReasonSelectionScreen(lastScreen, selected, reportType, onSelected)`.
    #[must_use]
    pub(crate) fn new(selected: Option<ReportReason>, report_type: ReportType, slot: Slot) -> Self {
        let reasons: Vec<ReportReason> = ReportReason::ALL
            .into_iter()
            .filter(|reason| reason.fits(report_type))
            .collect();
        let mut list = ScrollList::new(ROW_W, ROW_H);
        list.set_len(reasons.len());
        list.select(selected.and_then(|selected| reasons.iter().position(|&r| r == selected)));
        let button = |key| Button::sized(key, BUTTON_W, BUTTON_H);
        Self {
            reasons,
            list,
            widgets: WidgetSet::new()
                .with_button(Id::ReadInfo, button("gui.abuseReport.read_info"))
                .with_button(Id::Done, button("gui.done")),
            slot,
            size: (0.0, 0.0),
        }
    }

    /// The description box: `descriptionLeft` .. `descriptionBottom`.
    fn description_box(&self) -> Rect {
        let (width, height) = self.size;
        let left = ((width - BOX_W) / 2.0).floor();
        let bottom = height - HeaderFooter::DEFAULT.footer - PADDING;
        Rect::new(left, bottom - BOX_H, BOX_W, BOX_H)
    }

    fn selected(&self) -> Option<ReportReason> {
        self.list.selected().map(|index| self.reasons[index])
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::ReadInfo => ScreenAction::open(confirm_link_screen(REPORTING_HELP.to_owned())),
            Id::Done => {
                if let Some(reason) = self.selected() {
                    *self.slot.borrow_mut() = Some(Returned::Reason(reason));
                }
                ScreenAction::Back
            }
        }
    }
}

impl Screen for ReasonScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        self.size = ctx.size();
        let (width, height) = self.size;
        let layout = HeaderFooter::DEFAULT;
        let content_h = height - layout.header - layout.footer;
        let list_h = content_h - BOX_H - SPACING;
        self.list
            .set_bounds(layout.header, layout.header + list_h, width);
        self.widgets.centered_row(
            &[Id::ReadInfo, Id::Done],
            width,
            layout.footer_button_y(height),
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
            .or_else(|| self.list.cursor())
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.widgets.click(x, y) {
            self.list.blur();
            return self.press(id, ctx);
        }
        if let ListClick::Row { .. } = self.list.on_click(x, y) {
            self.widgets.blur();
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
        if self.list.is_focused() {
            match event {
                TextEvent::Up => {
                    self.list.move_selection(-1);
                    return ScreenAction::None;
                }
                TextEvent::Down => {
                    self.list.move_selection(1);
                    return ScreenAction::None;
                }
                _ => {}
            }
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let layout = HeaderFooter::DEFAULT;
        let title = ui.tr("gui.abuseReport.reason.title");
        ui.title(title, layout.title_y());
        self.list.draw(ui, |ui, index, rect| {
            let title = ui.lang.get_dynamic(self.reasons[index].title_key());
            let content_h = rect.h - 4.0;
            let y = rect.y + 2.0 + ((content_h - LINE_HEIGHT) / 2.0).floor() + 1.0;
            ui.text(title, rect.x + 2.0 + 1.0, y, [1.0; 4]);
        });
        self.widgets.draw(ui);
        let area = self.description_box();
        ui.fill(area, [0.0, 0.0, 0.0, 1.0]);
        outline(ui, area, [1.0; 4]);
        let label = ui.tr("gui.abuseReport.reason.description");
        ui.text(label, area.x + PADDING, area.y + PADDING, [1.0; 4]);
        if let Some(reason) = self.selected() {
            let left = area.x + PADDING + 16.0;
            let right = area.right() - PADDING;
            let top = area.y + PADDING + LINE_HEIGHT + 2.0;
            let bottom = area.bottom() - PADDING;
            let description = ui.lang.get_dynamic(reason.description_key());
            let lines = ui.assets.font.wrap(description, right - left);
            let content_h = lines.len().nearest_as::<f32>() * LINE_HEIGHT;
            let mut y = top + ((bottom - top - content_h) / 2.0).trunc();
            for line in &lines {
                ui.text(line, left, y, [1.0; 4]);
                y += LINE_HEIGHT;
            }
        }
    }
}

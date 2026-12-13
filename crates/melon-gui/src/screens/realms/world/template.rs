//! `RealmsSelectWorldTemplateScreen`: the world templates (or minigames, adventures,
//! experiences, inspirations) of one kind, fetched page by page, each with its picture, its
//! links, and a Select that hands it to the screen that asked.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use melon_services::realms::dto::{WorldTemplate, WorldTemplatePaginatedList, WorldType};
use melon_services::realms::{RealmsClient, RealmsServiceError};
use miraculix::cast::Cast;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::realms::common::list::{RowClick, RowList, content};
use crate::screens::realms::common::screen::{
    COLOR_GRAY, COLOR_LIGHT_GRAY, COLOR_LINK, confirm_link, rgb, row,
};
use crate::screens::realms::common::session::Realms;
use crate::screens::realms::common::text::RealmsText;
use crate::screens::realms::common::text_utils::{Line, LineSegment, decompose};
use crate::screens::realms::common::texture::{self, world_template};
use crate::text::StyledText;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, HeaderFooter};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};
use melon_assets::i18n::Lang;

/// `BUTTON_WIDTH`.
const BUTTON_WIDTH: f32 = 100.0;
/// The footer row's `spacing(8)`.
const FOOTER_SPACING: f32 = 8.0;
/// `WorldTemplateList`'s item height and `getRowWidth()`.
const ITEM_HEIGHT: f32 = 46.0;
const ROW_WIDTH: f32 = 300.0;
/// The header's `spacing(4)` and each subtitle line's share of its height (`9 + 4`).
const HEADER_SPACING: f32 = 4.0;
const SUBTITLE_HEIGHT: f32 = 9.0 + HEADER_SPACING;
/// `new WorldTemplatePaginatedList(10)`: the page size asked for.
pub const PAGE_SIZE: i32 = 10;
/// The link buttons' size (`new ImageButton(15, 15, ...)`).
const LINK_SIZE: f32 = 15.0;
/// `CommonLinks.REALMS_CONTENT_CREATION`.
pub const REALMS_CONTENT_CREATION: &str = "https://aka.ms/MinecraftRealmsContentCreator";
/// `Entry.WEBSITE_LINK_SPRITES` and `TRAILER_LINK_SPRITES` (plain, highlighted), loaded as
/// pack textures.
const WEBSITE_LINK: [&str; 2] = [
    "minecraft:textures/gui/sprites/icon/link.png",
    "minecraft:textures/gui/sprites/icon/link_highlighted.png",
];
const TRAILER_LINK: [&str; 2] = [
    "minecraft:textures/gui/sprites/icon/video_link.png",
    "minecraft:textures/gui/sprites/icon/video_link_highlighted.png",
];

/// The `callback` (`Consumer<WorldTemplate>`): the template picked, or `None` for Cancel and
/// Escape (`onClose`); it says what the screen does next.
pub type TemplateCallback = Box<dyn FnMut(Option<WorldTemplate>, &ScreenContext) -> ScreenAction>;

/// Why the list shows `noTemplatesMessage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoTemplates {
    /// `mco.template.select.failure`: the first fetch failed.
    Failure,
    /// `mco.template.select.none` with its link: the category is empty.
    Empty,
}

impl NoTemplates {
    /// `TextRenderingUtils.decompose` of the message in `lang`.
    #[must_use]
    pub fn lines(self, lang: &Lang) -> Vec<Line> {
        match self {
            Self::Failure => decompose(lang.get("mco.template.select.failure"), &[]),
            Self::Empty => {
                let text = lang.format("mco.template.select.none", &["%link"]);
                let link = LineSegment::link(
                    lang.get("mco.template.select.none.linkTitle"),
                    REALMS_CONTENT_CREATION,
                );
                decompose(&text, &[link])
            }
        }
    }
}

/// The list's templates and its message, as `fetchTemplatesAsync`'s pages fill them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TemplatePages {
    pub templates: Vec<WorldTemplate>,
    pub no_templates: Option<NoTemplates>,
}

impl TemplatePages {
    /// `fetchTemplatesAsync`'s step on the GUI thread: a page's templates join the list; an
    /// empty page or a failure ends the fetching, with the message if the list is empty.
    /// Whether another page is asked for.
    pub fn apply(&mut self, page: Result<WorldTemplatePaginatedList, RealmsServiceError>) -> bool {
        match page {
            Err(_) => {
                if self.templates.is_empty() {
                    self.no_templates = Some(NoTemplates::Failure);
                }
                false
            }
            Ok(page) if page.templates.is_empty() => {
                if self.templates.is_empty() {
                    self.no_templates = Some(NoTemplates::Empty);
                }
                false
            }
            Ok(page) => {
                self.templates.extend(page.templates);
                true
            }
        }
    }
}

/// `fetchTemplates(paginatedList, client)`: the page after `page`, of its size.
#[must_use]
pub fn next_request(page: &WorldTemplatePaginatedList) -> (i32, i32) {
    (page.page + 1, page.size)
}

/// `fetchTemplatesAsync(startPage)` on a worker: page after page until one is empty or a call
/// fails; each answer goes to the screen, which stops the worker by going away.
fn fetch_pages(
    client: Arc<RealmsClient>,
    start: WorldTemplatePaginatedList,
    world_type: WorldType,
) -> Receiver<Result<WorldTemplatePaginatedList, RealmsServiceError>> {
    let (sender, receiver) = channel();
    let spawned = std::thread::Builder::new()
        .name("Realms templates".into())
        .spawn(move || {
            let mut page = start;
            loop {
                let (number, size) = next_request(&page);
                let answer = client.fetch_world_templates(number, size, world_type);
                if let Err(error) = &answer {
                    melon_base::warn!("Couldn't fetch templates: {error}");
                }
                let next = answer
                    .as_ref()
                    .ok()
                    .filter(|page| !page.templates.is_empty())
                    .cloned();
                if sender.send(answer).is_err() {
                    return;
                }
                match next {
                    Some(next) => page = next,
                    None => return,
                }
            }
        });
    if let Err(error) = spawned {
        melon_base::warn!("Realms templates not fetched: {error}");
    }
    receiver
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Trailer,
    Select,
    Cancel,
    Publisher,
}

/// An entry's link buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkButton {
    Website,
    Trailer,
}

/// `RealmsSelectWorldTemplateScreen`.
pub struct RealmsSelectWorldTemplateScreen {
    title: RealmsText,
    /// `subtitle`: lines under the title (the minigame warnings).
    subtitle: Vec<RealmsText>,
    callback: TemplateCallback,
    pages: TemplatePages,
    fetching: Option<Receiver<Result<WorldTemplatePaginatedList, RealmsServiceError>>>,
    list: RowList,
    widgets: WidgetSet<Id>,
    title_line: StyledText,
    subtitle_lines: Vec<StyledText>,
    /// `noTemplatesMessage` in the current language.
    message: Vec<Line>,
    layout: HeaderFooter,
    width: f32,
}

impl RealmsSelectWorldTemplateScreen {
    /// `new RealmsSelectWorldTemplateScreen(title, callback, worldType, alreadyFetched,
    /// subtitle)`: the templates fetched already are listed, and the fetching goes on after
    /// them (from the first page without them).
    #[must_use]
    pub fn new(
        session: &Realms,
        title: impl Into<RealmsText>,
        world_type: WorldType,
        already_fetched: Option<WorldTemplatePaginatedList>,
        subtitle: Vec<RealmsText>,
        callback: impl FnMut(Option<WorldTemplate>, &ScreenContext) -> ScreenAction + 'static,
    ) -> Self {
        let start = already_fetched.unwrap_or_else(|| WorldTemplatePaginatedList::empty(PAGE_SIZE));
        let pages = TemplatePages {
            templates: start.templates.clone(),
            no_templates: None,
        };
        let fetching = Some(fetch_pages(session.client(), start, world_type));
        let button = |label| Button::sized(label, BUTTON_WIDTH, BUTTON_H);
        let mut screen = Self {
            title: title.into(),
            subtitle,
            callback: Box::new(callback),
            pages,
            fetching,
            list: RowList::new(ROW_WIDTH, ITEM_HEIGHT),
            widgets: WidgetSet::new()
                .with_button(Id::Trailer, button("mco.template.button.trailer"))
                .with_button(Id::Select, button("mco.template.button.select"))
                .with_button(Id::Cancel, button("gui.cancel"))
                .with_button(Id::Publisher, button("mco.template.button.publisher")),
            title_line: StyledText::default(),
            subtitle_lines: Vec::new(),
            message: Vec::new(),
            layout: HeaderFooter::DEFAULT,
            width: 0.0,
        };
        screen
            .list
            .set_heights(vec![ITEM_HEIGHT; screen.pages.templates.len()]);
        screen.update_button_states();
        screen
    }

    /// `selectedTemplate`.
    fn selected(&self) -> Option<&WorldTemplate> {
        self.list
            .selected()
            .and_then(|index| self.pages.templates.get(index))
    }

    /// `updateButtonStates`.
    fn update_button_states(&mut self) {
        let selected = self.selected();
        let link = selected.is_some_and(|t| t.link.is_some());
        let trailer = selected.is_some_and(|t| t.trailer.is_some());
        let any = selected.is_some();
        self.widgets.set_visible(Id::Publisher, link);
        self.widgets.set_visible(Id::Trailer, trailer);
        self.widgets.set_enabled(Id::Select, any);
    }

    /// `callback.accept(template)`.
    fn answer(&mut self, template: Option<WorldTemplate>, ctx: &ScreenContext) -> ScreenAction {
        (self.callback)(template, ctx)
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        let selected = self.selected().cloned();
        match id {
            // `selectTemplate`.
            Id::Select => match selected {
                Some(template) => self.answer(Some(template), ctx),
                None => ScreenAction::None,
            },
            Id::Cancel => self.answer(None, ctx),
            // `onTrailer`, `onPublish`.
            Id::Trailer => open_link(selected.and_then(|t| t.trailer)),
            Id::Publisher => open_link(selected.and_then(|t| t.link)),
        }
    }

    /// An entry's link buttons (`websiteButton`, `trailerButton`) for its content, by its
    /// version's width: the website left of the version, the trailer left of that.
    fn link_buttons(
        template: &WorldTemplate,
        content: Rect,
        version_w: f32,
    ) -> Vec<(LinkButton, Rect)> {
        let right = content.x + content.w;
        let mut buttons = Vec::new();
        if template.link.is_some() {
            let x = right - version_w - LINK_SIZE - 10.0;
            buttons.push((
                LinkButton::Website,
                Rect::new(x, content.y, LINK_SIZE, LINK_SIZE),
            ));
        }
        if template.trailer.is_some() {
            let x = right - version_w - LINK_SIZE * 2.0 - 15.0;
            buttons.push((
                LinkButton::Trailer,
                Rect::new(x, content.y, LINK_SIZE, LINK_SIZE),
            ));
        }
        buttons
    }

    /// The link of `noTemplatesMessage` under `(x, y)` (`currentLink`), for a font measuring
    /// with `width`.
    fn message_link_at(&self, x: f32, y: f32, width: impl Fn(&str) -> f32) -> Option<String> {
        let center = (self.width / 2.0).floor();
        for (i, line) in self.message.iter().enumerate() {
            let line_y = row((4 + i).saturating_as::<i32>());
            let line_w: f32 = line.iter().map(|s| width(s.rendered_text())).sum();
            let mut start = center - (line_w / 2.0).floor();
            for segment in line {
                let end = start + width(segment.rendered_text());
                if let Some(url) = segment.link_url()
                    && x > start
                    && x < end
                    && y > line_y - 3.0
                    && y < line_y + 8.0
                {
                    return Some(url.to_owned());
                }
                start = end;
            }
        }
        None
    }
}

/// `ConfirmLinkScreen.confirmLinkNow` for a link that may be missing.
fn open_link(url: Option<String>) -> ScreenAction {
    match url {
        Some(url) => ScreenAction::open(confirm_link(url)),
        None => ScreenAction::None,
    }
}

impl Screen for RealmsSelectWorldTemplateScreen {
    /// `init` / `repositionElements`: the header 33 tall and 13 more per subtitle line, the
    /// list between it and the footer, the four buttons 8 apart in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let header = 33.0 + self.subtitle.len().nearest_as::<f32>() * SUBTITLE_HEIGHT;
        self.layout = HeaderFooter::new(header, 33.0);
        self.title_line = self.title.styled(ctx.lang);
        self.subtitle_lines = self.subtitle.iter().map(|s| s.styled(ctx.lang)).collect();
        if let Some(no_templates) = self.pages.no_templates {
            self.message = no_templates.lines(ctx.lang);
        }
        self.list
            .set_bounds(self.layout.top(), self.layout.bottom(height), width);
        let ids = [Id::Trailer, Id::Select, Id::Cancel, Id::Publisher];
        let row_w = BUTTON_WIDTH * 4.0 + FOOTER_SPACING * 3.0;
        self.widgets.row(
            &ids,
            ((width - row_w) / 2.0).floor(),
            self.layout.footer_button_y(height),
            FOOTER_SPACING,
        );
    }

    fn poll(&mut self) -> ScreenAction {
        let Some(receiver) = &self.fetching else {
            return ScreenAction::None;
        };
        let mut changed = false;
        loop {
            match receiver.try_recv() {
                Ok(page) => {
                    changed = true;
                    if !self.pages.apply(page) {
                        self.fetching = None;
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.fetching = None;
                    break;
                }
            }
        }
        if changed {
            self.list
                .set_heights(vec![ITEM_HEIGHT; self.pages.templates.len()]);
            if self.pages.no_templates.is_some() {
                // The message is laid out in the current language.
                return ScreenAction::Rebuild;
            }
        }
        ScreenAction::None
    }

    fn upload_images(
        &mut self,
        upload: &mut dyn FnMut(&image::RgbaImage) -> Option<melon_base::gfx::TextureId>,
    ) {
        texture::upload_pending(upload);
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
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        // `WorldTemplateList.mouseClicked`: the message's link first.
        let font = &ctx.assets.font;
        if let Some(url) = self.message_link_at(x, y, |text| font.text_width(text)) {
            return ScreenAction::open(confirm_link(url));
        }
        let RowClick::Row { index, double } = self.list.on_click(x, y) else {
            return ScreenAction::None;
        };
        // `Entry.mouseClicked`: selected; a double click picks it; its link buttons open.
        self.list.select(Some(index));
        self.update_button_states();
        let Some(template) = self.pages.templates.get(index).cloned() else {
            return ScreenAction::None;
        };
        if double {
            return self.answer(Some(template), ctx);
        }
        let row = content(self.list.row_rect(index));
        let version_w = font.text_width(&template.version);
        let hit = Self::link_buttons(&template, row, version_w)
            .into_iter()
            .find(|(_, rect)| rect.contains(x, y));
        match hit {
            Some((LinkButton::Website, _)) => {
                ctx.click();
                open_link(template.link)
            }
            Some((LinkButton::Trailer, _)) => {
                ctx.click();
                open_link(template.trailer)
            }
            None => ScreenAction::None,
        }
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
                self.update_button_states();
            }
            return ScreenAction::None;
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    /// `onClose`: `callback.accept(null)`.
    fn on_escape(&mut self, ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(self.answer(None, ctx))
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        // The header: the title and the subtitle lines 4 apart, centred in it.
        let lines = 1.0 + self.subtitle_lines.len().nearest_as::<f32>();
        let content_h = lines * 9.0 + (lines - 1.0) * HEADER_SPACING;
        let mut y = ((self.layout.header - content_h) / 2.0).floor();
        for line in std::iter::once(&self.title_line).chain(&self.subtitle_lines) {
            let w = ui.styled_width(line);
            ui.styled(line, center - (w / 2.0).floor(), y, [1.0; 3]);
            y += 9.0 + HEADER_SPACING;
        }

        let mouse = self.list.mouse();
        let mut tooltip = None;
        self.list.draw(
            ui,
            |_| true,
            |ui, index, rect, _| {
                if let Some(template) = self.pages.templates.get(index)
                    && let Some(hovered) = draw_entry(ui, ctx, template, content(rect), mouse)
                {
                    tooltip = Some(hovered);
                }
            },
        );
        if let Some((button, area)) = tooltip {
            let key = match button {
                LinkButton::Website => "mco.template.info.tooltip",
                LinkButton::Trailer => "mco.template.trailer.tooltip",
            };
            let text = ui.tr(key).to_owned();
            ui.widget_tooltip(&text, mouse, area);
        }

        // `extractMultilineMessage`: the lines on `row(4 + i)`, links in the link colour with
        // their address as a tooltip.
        let mut link_tooltip = None;
        for (i, line) in self.message.iter().enumerate() {
            let line_y = row((4 + i).saturating_as::<i32>());
            let line_w: f32 = line.iter().map(|s| ui.text_width(s.rendered_text())).sum();
            let mut x = center - (line_w / 2.0).floor();
            for segment in line {
                let color = if segment.link_url().is_some() {
                    rgb(COLOR_LINK)
                } else {
                    [1.0; 4]
                };
                let end = x + ui.text(segment.rendered_text(), x, line_y, color);
                if let Some(url) = segment.link_url()
                    && mouse.0 > x
                    && mouse.0 < end
                    && mouse.1 > line_y - 3.0
                    && mouse.1 < line_y + 8.0
                {
                    link_tooltip = Some(url.to_owned());
                }
                x = end;
            }
        }
        if let Some(url) = link_tooltip {
            ui.mouse_tooltip(&[StyledText::plain(&url)], mouse);
        }
        self.widgets.draw(ui);
    }
}

/// `Entry.extractContent`: the picture in the 40x40 frame, the link buttons, the name, version,
/// author and recommended players. The link button under the mouse, if any.
fn draw_entry(
    ui: &mut Ui,
    ctx: &ScreenContext,
    template: &WorldTemplate,
    row: Rect,
    mouse: (f32, f32),
) -> Option<(LinkButton, Rect)> {
    let picture = world_template(&template.id, template.image.as_deref());
    if let Some(texture) = texture::get(ctx.assets_root, picture) {
        ui.draw_list.push_rect(
            texture,
            [row.x + 1.0, row.y + 2.0, 38.0, 38.0],
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
        );
    }
    let frame = ui.assets.realms.slot_frame;
    ui.sprite(frame, Rect::new(row.x, row.y + 1.0, 40.0, 40.0));
    let version_w = ui.text_width(&template.version);
    let mut tooltip = None;
    for (button, area) in RealmsSelectWorldTemplateScreen::link_buttons(template, row, version_w) {
        let hovered = area.contains(mouse.0, mouse.1);
        let ids = match button {
            LinkButton::Website => WEBSITE_LINK,
            LinkButton::Trailer => TRAILER_LINK,
        };
        if let Some(texture) = texture::asset(ctx.assets_root, ids[usize::from(hovered)]) {
            ui.draw_list.push_rect(
                texture,
                [area.x, area.y, area.w, area.h],
                [0.0, 0.0, 1.0, 1.0],
                [1.0; 4],
            );
        }
        if hovered {
            tooltip = Some((button, area));
        }
    }
    let text_x = row.x + 45.0 + 20.0;
    let text_y = row.y + 5.0;
    ui.text(&template.name, text_x, text_y, [1.0; 4]);
    ui.text(
        &template.version,
        row.x + row.w - version_w - 5.0,
        text_y,
        rgb(COLOR_LIGHT_GRAY),
    );
    ui.text(
        &template.author,
        text_x,
        text_y + 9.0 + 5.0,
        rgb(COLOR_LIGHT_GRAY),
    );
    if !template.recommended_players.trim().is_empty() {
        ui.text(
            &template.recommended_players,
            text_x,
            row.y + row.h - 4.0 - 5.0,
            rgb(COLOR_GRAY),
        );
    }
    tooltip
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::RealmsError;

    fn page(number: i32, ids: &[&str]) -> WorldTemplatePaginatedList {
        WorldTemplatePaginatedList {
            templates: ids
                .iter()
                .map(|id| WorldTemplate {
                    id: (*id).to_owned(),
                    ..WorldTemplate::default()
                })
                .collect(),
            page: number,
            size: PAGE_SIZE,
            total: 30,
        }
    }

    #[test]
    fn pages_are_asked_for_one_after_the_other() {
        assert_eq!(
            next_request(&WorldTemplatePaginatedList::empty(PAGE_SIZE)),
            (1, 10)
        );
        assert_eq!(next_request(&page(2, &["a"])), (3, 10));

        let mut pages = TemplatePages::default();
        assert!(pages.apply(Ok(page(1, &["a", "b"]))));
        assert!(pages.apply(Ok(page(2, &["c"]))));
        assert!(!pages.apply(Ok(page(3, &[]))));
        let ids: Vec<_> = pages.templates.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert_eq!(
            pages.no_templates, None,
            "a list with templates shows no message"
        );
        assert!(!pages.apply(Err(RealmsServiceError::new(RealmsError::service_busy()))));
        assert_eq!(pages.no_templates, None);
    }

    #[test]
    fn an_empty_or_failed_category_says_so() {
        let mut empty = TemplatePages::default();
        assert!(!empty.apply(Ok(page(1, &[]))));
        assert_eq!(empty.no_templates, Some(NoTemplates::Empty));
        let mut failed = TemplatePages::default();
        assert!(!failed.apply(Err(RealmsServiceError::new(RealmsError::service_busy()))));
        assert_eq!(failed.no_templates, Some(NoTemplates::Failure));

        let lang = Lang::from_pairs(&[
            ("mco.template.select.none", "Empty.\nOr %s."),
            ("mco.template.select.none.linkTitle", "submit"),
            ("mco.template.select.failure", "Failed.\nTry again."),
        ]);
        let lines = NoTemplates::Empty.lines(&lang);
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[1],
            vec![
                LineSegment::Text("Or ".into()),
                LineSegment::link("submit", REALMS_CONTENT_CREATION),
                LineSegment::Text(".".into()),
            ]
        );
        assert_eq!(NoTemplates::Failure.lines(&lang).len(), 2);
    }

    #[test]
    fn link_buttons_sit_left_of_the_version() {
        let template = WorldTemplate {
            link: Some("https://a".into()),
            trailer: Some("https://b".into()),
            ..WorldTemplate::default()
        };
        let row = Rect::new(10.0, 20.0, 296.0, 42.0);
        let buttons = RealmsSelectWorldTemplateScreen::link_buttons(&template, row, 20.0);
        assert_eq!(
            buttons,
            vec![
                (
                    LinkButton::Website,
                    Rect::new(306.0 - 20.0 - 25.0, 20.0, 15.0, 15.0)
                ),
                (
                    LinkButton::Trailer,
                    Rect::new(306.0 - 20.0 - 45.0, 20.0, 15.0, 15.0)
                ),
            ]
        );
        assert_eq!(
            RealmsSelectWorldTemplateScreen::link_buttons(&WorldTemplate::default(), row, 0.0),
            Vec::<(LinkButton, Rect)>::new()
        );
    }
}

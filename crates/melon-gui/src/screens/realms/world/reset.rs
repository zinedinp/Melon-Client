//! `RealmsResetWorldScreen`: how a slot gets its world (a new one, an upload, or a template of
//! four kinds), for a new realm (`forNewRealm`), an empty slot (`forEmptySlot`) or the
//! active slot's reset (`forResetSlot`).

use std::sync::Arc;

use melon_services::realms::dto::{
    RealmsServer, WorldTemplate, WorldTemplatePaginatedList, WorldType,
};
use miraculix::cast::Cast;

use super::create_flow;
use super::select_file::RealmsSelectFileToUploadScreen;
use super::tasks::{resetting_template_world_task, switch_slot_task};
use super::template::{PAGE_SIZE, RealmsSelectWorldTemplateScreen};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::realms::common::screen::{COLOR_LIGHT_GRAY, COLOR_RED, rgb};
use crate::screens::realms::common::session::Realms;
use crate::screens::realms::common::task::{LongRunningTask, RealmsLongRunningMcoTaskScreen, Step};
use crate::screens::realms::common::text::{RealmsText, colored, key_component};
use crate::screens::realms::common::texture;
use crate::screens::realms::common::util::{Pending, spawn_named};
use crate::screens::realms::common::{FlowDone, Inbox};
use crate::screens::realms::create_realm::RealmCreationTask;
use crate::text::StyledText;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter};
use crate::widgets::set::{KeyResult, WidgetSet};

/// `FrameButton.FRAME_SIZE`, `FRAME_WIDTH`, `IMAGE_SIZE`; the button is 9 taller for its
/// label.
const FRAME_SIZE: f32 = 60.0;
const FRAME_WIDTH: f32 = 2.0;
const IMAGE_SIZE: f32 = 56.0;
const FRAME_BUTTON_H: f32 = FRAME_SIZE + 9.0;
/// The grid's `paddingHorizontal(16)`, its three columns, and the spacer row (16).
const CELL_PADDING: f32 = 16.0;
const CELL_W: f32 = FRAME_SIZE + CELL_PADDING * 2.0;
const GRID_W: f32 = CELL_W * 3.0;
const SPACER_H: f32 = 16.0;
const GRID_H: f32 = FRAME_BUTTON_H * 2.0 + SPACER_H;
/// The header's `padding(9 / 3)` around each line.
const HEADER_PADDING: f32 = 3.0;
/// `HeaderAndFooterLayout.DEFAULT_CONTENT_MARGIN_TOP`.
const CONTENT_MARGIN_TOP: f32 = 30.0;
/// `ARGB.colorFromFloat(1, 0.56, 0.56, 0.56)`: a highlighted frame's tint.
const HIGHLIGHT_TINT: [f32; 4] = [0.56, 0.56, 0.56, 1.0];

/// Which of the three screens it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetKind {
    /// `forNewRealm`.
    NewRealm,
    /// `forEmptySlot`.
    EmptySlot,
    /// `forResetSlot`.
    ResetSlot,
}

impl ResetKind {
    /// `CREATE_REALM_TITLE`, `CREATE_WORLD_TITLE`, `RESET_WORLD_TITLE`.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::NewRealm => "mco.selectServer.create",
            Self::EmptySlot => "mco.configure.world.switch.slot",
            Self::ResetSlot => "mco.reset.world.title",
        }
    }

    /// The subtitle and its colour: `CREATE_REALM_SUBTITLE` and `CREATE_WORLD_SUBTITLE` in
    /// light gray, `RESET_WORLD_SUBTITLE` (the warning) in red.
    #[must_use]
    pub fn subtitle(self) -> (&'static str, u32) {
        match self {
            Self::NewRealm => ("mco.selectServer.create.subtitle", COLOR_LIGHT_GRAY),
            Self::EmptySlot => ("mco.configure.world.switch.slot.subtitle", COLOR_LIGHT_GRAY),
            Self::ResetSlot => ("mco.reset.world.warning", COLOR_RED),
        }
    }

    /// `resetTaskTitle`: `CREATE_WORLD_RESET_TASK_TITLE` or `RESET_WORLD_RESET_TASK_TITLE`.
    #[must_use]
    pub fn reset_task_title(self) -> &'static str {
        match self {
            Self::NewRealm | Self::EmptySlot => "mco.create.world.reset.title",
            Self::ResetSlot => "mco.reset.world.resetting.screen.title",
        }
    }
}

/// The six frame buttons, in the grid's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Generate,
    Upload,
    Templates,
    Adventures,
    Experiences,
    Inspiration,
    Back,
}

const FRAMES: [Id; 6] = [
    Id::Generate,
    Id::Upload,
    Id::Templates,
    Id::Adventures,
    Id::Experiences,
    Id::Inspiration,
];

impl Id {
    /// The frame's label and picture (`NEW_WORLD_LOCATION`, `UPLOAD_LOCATION`,
    /// `SURVIVAL_SPAWN_LOCATION`, `ADVENTURE_MAP_LOCATION`, `EXPERIENCE_LOCATION`,
    /// `INSPIRATION_LOCATION`).
    fn frame(self) -> (&'static str, &'static str) {
        match self {
            Self::Generate => (
                "mco.reset.world.generate",
                "minecraft:textures/gui/realms/new_world.png",
            ),
            Self::Upload => (
                "mco.upload.select.world.title",
                "minecraft:textures/gui/realms/upload.png",
            ),
            Self::Templates => (
                "mco.reset.world.template",
                "minecraft:textures/gui/realms/survival_spawn.png",
            ),
            Self::Adventures => (
                "mco.reset.world.adventure",
                "minecraft:textures/gui/realms/adventure.png",
            ),
            Self::Experiences => (
                "mco.reset.world.experience",
                "minecraft:textures/gui/realms/experience.png",
            ),
            Self::Inspiration => (
                "mco.reset.world.inspiration",
                "minecraft:textures/gui/realms/inspiration.png",
            ),
            Self::Back => ("gui.back", ""),
        }
    }

    /// The template kind a template frame lists.
    fn world_type(self) -> Option<WorldType> {
        match self {
            Self::Templates => Some(WorldType::Normal),
            Self::Adventures => Some(WorldType::Adventuremap),
            Self::Experiences => Some(WorldType::Experience),
            Self::Inspiration => Some(WorldType::Inspiration),
            Self::Generate | Self::Upload | Self::Back => None,
        }
    }
}

/// `templates`, `adventuremaps`, `experiences`, `inspirations`, fetched when the screen opens.
type FetchedTemplates = [WorldTemplatePaginatedList; 4];

/// `RealmsResetWorldScreen`.
pub struct RealmsResetWorldScreen {
    session: Arc<Realms>,
    kind: ResetKind,
    server: RealmsServer,
    /// `slot`: the slot the world goes into.
    slot: i32,
    /// `realmCreationTask`: names the realm first, for a new one.
    creation: Option<RealmCreationTask>,
    /// `resetWorldRunnable`: fired once the world is made; every screen of the flow goes back.
    done: FlowDone,
    fetching: Option<Pending<FetchedTemplates>>,
    templates: Option<FetchedTemplates>,
    /// `templateSelectionCallback`'s answers from the template screen.
    picked: Inbox<Option<WorldTemplate>>,
    widgets: WidgetSet<Id>,
    title: StyledText,
    subtitle: StyledText,
    width: f32,
}

impl RealmsResetWorldScreen {
    fn new(
        session: Arc<Realms>,
        kind: ResetKind,
        server: RealmsServer,
        slot: i32,
        creation: Option<RealmCreationTask>,
        done: FlowDone,
    ) -> Self {
        let mut widgets = WidgetSet::new();
        for id in FRAMES {
            let (label, _) = id.frame();
            widgets = widgets.with_button(id, Button::sized(label, FRAME_SIZE, FRAME_BUTTON_H));
        }
        let widgets = widgets.with_button(Id::Back, Button::sized("gui.back", BUTTON_W, BUTTON_H));
        Self {
            session,
            kind,
            server,
            slot,
            creation,
            done,
            fetching: None,
            templates: None,
            picked: Inbox::new(),
            widgets,
            title: StyledText::default(),
            subtitle: StyledText::default(),
            width: 0.0,
        }
    }

    /// `forNewRealm(lastScreen, serverData, realmCreationTask, resetWorldRunnable)`: the
    /// active slot.
    #[must_use]
    pub fn for_new_realm(
        session: Arc<Realms>,
        server: RealmsServer,
        creation: RealmCreationTask,
        done: FlowDone,
    ) -> Self {
        let slot = server.active_slot;
        Self::new(
            session,
            ResetKind::NewRealm,
            server,
            slot,
            Some(creation),
            done,
        )
    }

    /// `forEmptySlot(lastScreen, slot, serverData, resetWorldRunnable)`.
    #[must_use]
    pub fn for_empty_slot(
        session: Arc<Realms>,
        slot: i32,
        server: RealmsServer,
        done: FlowDone,
    ) -> Self {
        Self::new(session, ResetKind::EmptySlot, server, slot, None, done)
    }

    /// `forResetSlot(lastScreen, serverData, resetWorldRunnable)`: the active slot.
    #[must_use]
    pub fn for_reset_slot(session: Arc<Realms>, server: RealmsServer, done: FlowDone) -> Self {
        let slot = server.active_slot;
        Self::new(session, ResetKind::ResetSlot, server, slot, None, done)
    }

    /// `runResetTasks(resetTask)`'s list: the realm named first for a new one, the slot
    /// switched to when it isn't the active one, then `reset`.
    fn reset_tasks(&self, reset: LongRunningTask<()>) -> Vec<LongRunningTask<()>> {
        let client = self.session.client();
        let mut tasks = Vec::new();
        if let Some(creation) = self.creation.clone() {
            tasks.push(creation.task(Arc::clone(&client)));
        }
        if self.slot != self.server.active_slot {
            tasks.push(switch_slot_task(
                client,
                self.server.id,
                self.slot,
                Step::Next,
            ));
        }
        tasks.push(reset);
        tasks
    }

    /// `templateSelectionCallback(template)`: a template picked resets the world to it in a
    /// task screen in place of this one (back to `lastScreen` when cancelled); the server
    /// list is refreshed either way.
    fn template_picked(&mut self, template: Option<WorldTemplate>) -> ScreenAction {
        self.session.refresh_server_list();
        let Some(template) = template else {
            return ScreenAction::None;
        };
        let reset = resetting_template_world_task(
            self.session.client(),
            self.server.id,
            template,
            self.kind.reset_task_title(),
        );
        let tasks = self.reset_tasks(reset);
        let done = self.done.clone();
        ScreenAction::Replace(Box::new(RealmsLongRunningMcoTaskScreen::new(
            tasks,
            move |()| {
                done.finish();
                ScreenAction::Back
            },
        )))
    }

    /// A frame's or Back's action.
    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Back => ScreenAction::Back,
            // `RealmsCreateWorldFlow.createWorld(minecraft, lastScreen, this, slot, ...)`.
            Id::Generate => create_flow::create_world(
                Arc::clone(&self.session),
                self.server.clone(),
                self.slot,
                self.creation.clone(),
                self.done.clone(),
                ctx,
            ),
            Id::Upload => ScreenAction::open(RealmsSelectFileToUploadScreen::new(
                Arc::clone(&self.session),
                self.creation.clone(),
                self.server.id,
                self.slot,
                self.done.clone(),
                ctx,
            )),
            Id::Templates | Id::Adventures | Id::Experiences | Id::Inspiration => {
                let index = FRAMES
                    .iter()
                    .position(|frame| *frame == id)
                    .map_or(0, |position| position - 2);
                let already = self
                    .templates
                    .as_ref()
                    .and_then(|fetched| fetched.get(index))
                    .cloned();
                let picked = self.picked.clone();
                let (title, _) = id.frame();
                ScreenAction::open(RealmsSelectWorldTemplateScreen::new(
                    &self.session,
                    title,
                    id.world_type().unwrap_or_default(),
                    already,
                    Vec::new(),
                    move |template, _| {
                        picked.send(template);
                        ScreenAction::Back
                    },
                ))
            }
        }
    }
}

impl Screen for RealmsResetWorldScreen {
    /// `init`: the templates fetched on `Realms-reset-world-fetcher` (once), the title and
    /// subtitle in the header, the 3 x 2 grid of frames under it, Back in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        if self.fetching.is_none() && self.templates.is_none() {
            let client = self.session.client();
            self.fetching = Some(spawn_named("Realms-reset-world-fetcher", move || {
                let fetch = |kind| client.fetch_world_templates(1, PAGE_SIZE, kind);
                let fetched = [
                    fetch(WorldType::Normal),
                    fetch(WorldType::Adventuremap),
                    fetch(WorldType::Experience),
                    fetch(WorldType::Inspiration),
                ];
                let [a, b, c, d] = fetched;
                let fetched = (|| Ok([a?, b?, c?, d?]))();
                if let Err(error) = &fetched {
                    melon_base::warn!("Couldn't fetch templates in reset world: {error}");
                }
                fetched
            }));
        }
        self.title = RealmsText::from(self.kind.title()).styled(ctx.lang);
        let (subtitle, color) = self.kind.subtitle();
        self.subtitle = RealmsText::from(colored(key_component(subtitle), color)).styled(ctx.lang);
        let layout = HeaderFooter::DEFAULT;
        let top = (layout.top() + CONTENT_MARGIN_TOP).min(layout.bottom(height) - GRID_H);
        let left = ((width - GRID_W) / 2.0).floor();
        for (index, id) in FRAMES.into_iter().enumerate() {
            let column = (index % 3).nearest_as::<f32>();
            let row = (index / 3).nearest_as::<f32>();
            self.widgets.set_position(
                id,
                left + CELL_W * column + CELL_PADDING,
                top + (FRAME_BUTTON_H + SPACER_H) * row,
            );
        }
        self.widgets.set_position(
            Id::Back,
            ((width - BUTTON_W) / 2.0).floor(),
            layout.footer_button_y(height),
        );
    }

    fn poll(&mut self) -> ScreenAction {
        if self.done.is_done() {
            return ScreenAction::Back;
        }
        if let Some(fetched) = self.fetching.as_mut().and_then(Pending::poll) {
            self.fetching = None;
            self.templates = fetched.ok();
        }
        let mut action = ScreenAction::None;
        for template in self.picked.take() {
            action = self.template_picked(template);
        }
        action
    }

    fn upload_images(
        &mut self,
        upload: &mut dyn FnMut(&image::RgbaImage) -> Option<melon_base::gfx::TextureId>,
    ) {
        texture::upload_pending(upload);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(id) => self.press(id, ctx),
            None => ScreenAction::None,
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
        // The header's two lines, each padded 3, centred in its 33.
        let header_top = ((HeaderFooter::DEFAULT.header - 30.0) / 2.0).floor();
        for (line, y) in [
            (&self.title, header_top + HEADER_PADDING),
            (&self.subtitle, header_top + 15.0 + HEADER_PADDING),
        ] {
            let w = ui.styled_width(line);
            ui.styled(line, center - (w / 2.0).floor(), y, [1.0; 3]);
        }
        for id in FRAMES {
            let button = self.widgets.button(id);
            draw_frame(ui, ctx, button, id.frame().1);
        }
        self.widgets.button(Id::Back).draw(ui);
    }
}

/// `FrameButton.extractContents`: the picture in the slot frame, both darkened while
/// highlighted, and the label 14 above, light gray while highlighted.
fn draw_frame(ui: &mut Ui, ctx: &ScreenContext, button: &Button, image: &str) {
    let highlighted = button.hovered || button.focused;
    let tint = if highlighted {
        HIGHLIGHT_TINT
    } else {
        [1.0; 4]
    };
    let (x, y) = (button.x, button.y);
    if let Some(texture) = texture::asset(ctx.assets_root, image) {
        ui.draw_list.push_rect(
            texture,
            [x + FRAME_WIDTH, y + FRAME_WIDTH, IMAGE_SIZE, IMAGE_SIZE],
            [0.0, 0.0, 1.0, 1.0],
            tint,
        );
    }
    let frame = ui.assets.realms.slot_frame;
    frame.draw_tinted(ui.draw_list, x, y, FRAME_SIZE, FRAME_SIZE, tint);
    let color = if highlighted {
        rgb(COLOR_LIGHT_GRAY)
    } else {
        [1.0; 4]
    };
    let label = button.label.resolve(ui.lang).to_owned();
    ui.centered(&label, x + 28.0, y - 14.0, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::realms::common::session::testing;
    use melon_services::realms::dto::RealmsSlot;

    fn server() -> RealmsServer {
        let mut server = RealmsServer::parse("{}");
        server.id = 7;
        for slot in 1..=3 {
            server.slots.insert(slot, RealmsSlot::defaults(slot));
        }
        server.active_slot = 1;
        server
    }

    fn titles(tasks: &[LongRunningTask<()>]) -> Vec<String> {
        tasks.iter().map(|task| task.title.to_string()).collect()
    }

    fn reset_task(screen: &RealmsResetWorldScreen) -> LongRunningTask<()> {
        resetting_template_world_task(
            screen.session.client(),
            screen.server.id,
            WorldTemplate::default(),
            screen.kind.reset_task_title(),
        )
    }

    #[test]
    fn the_three_screens_have_their_own_titles() {
        let realms = testing::realms();
        let creation = RealmCreationTask::new(7, "Home", "");
        let new_realm = RealmsResetWorldScreen::for_new_realm(
            Arc::clone(&realms),
            server(),
            creation,
            FlowDone::new(),
        );
        assert_eq!(new_realm.kind.title(), "mco.selectServer.create");
        assert_eq!(
            new_realm.kind.subtitle(),
            ("mco.selectServer.create.subtitle", COLOR_LIGHT_GRAY)
        );
        assert_eq!(new_realm.slot, 1);
        let empty = RealmsResetWorldScreen::for_empty_slot(
            Arc::clone(&realms),
            3,
            server(),
            FlowDone::new(),
        );
        assert_eq!(empty.kind.title(), "mco.configure.world.switch.slot");
        assert_eq!(
            empty.kind.reset_task_title(),
            "mco.create.world.reset.title"
        );
        assert_eq!(empty.slot, 3);
        let reset = RealmsResetWorldScreen::for_reset_slot(realms, server(), FlowDone::new());
        assert_eq!(reset.kind.title(), "mco.reset.world.title");
        assert_eq!(
            reset.kind.subtitle(),
            ("mco.reset.world.warning", COLOR_RED)
        );
        assert_eq!(
            reset.kind.reset_task_title(),
            "mco.reset.world.resetting.screen.title"
        );
    }

    #[test]
    fn reset_tasks_name_the_realm_and_switch_the_slot_first() {
        let realms = testing::realms();
        let new_realm = RealmsResetWorldScreen::for_new_realm(
            Arc::clone(&realms),
            server(),
            RealmCreationTask::new(7, "Home", ""),
            FlowDone::new(),
        );
        assert_eq!(
            titles(&new_realm.reset_tasks(reset_task(&new_realm))),
            ["mco.create.world.wait", "mco.create.world.reset.title"]
        );
        let empty = RealmsResetWorldScreen::for_empty_slot(
            Arc::clone(&realms),
            3,
            server(),
            FlowDone::new(),
        );
        assert_eq!(
            titles(&empty.reset_tasks(reset_task(&empty))),
            [
                "mco.minigame.world.slot.screen.title",
                "mco.create.world.reset.title"
            ]
        );
        let reset = RealmsResetWorldScreen::for_reset_slot(realms, server(), FlowDone::new());
        assert_eq!(
            titles(&reset.reset_tasks(reset_task(&reset))),
            ["mco.reset.world.resetting.screen.title"]
        );
    }

    #[test]
    fn the_flow_goes_back_once_done_and_a_cancelled_pick_stays() {
        let done = FlowDone::new();
        let mut screen =
            RealmsResetWorldScreen::for_reset_slot(testing::realms(), server(), done.clone());
        screen.picked.send(None);
        assert!(matches!(screen.poll(), ScreenAction::None));
        screen.picked.send(Some(WorldTemplate::default()));
        assert!(matches!(screen.poll(), ScreenAction::Replace(_)));
        done.finish();
        assert!(matches!(screen.poll(), ScreenAction::Back));
    }
}

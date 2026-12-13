//! `RealmsCreateRealmScreen` (a realm's name and description before its world is made) and
//! `RealmCreationTask` (the realm initialized with them).

use std::sync::Arc;

use melon_services::realms::RealmsClient;
use melon_services::realms::dto::RealmsServer;

use super::common::FlowDone;
use super::common::error::RealmsGenericErrorScreen;
use super::common::session::Realms;
use super::common::task::{LongRunningTask, Step};
use super::common::util::{Pending, supply_async};
use super::hooks;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::widgets::button::Button;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Label, Rect, Ui};

/// `RealmsCreateRealmScreen.CONTENT_WIDTH` and `BUTTON_SPACING`.
const CONTENT_WIDTH: f32 = 210.0;
const BUTTON_SPACING: f32 = 10.0;
/// `CommonLayouts.labeledElement`: the label, 4, the field.
const LABELED_HEIGHT: f32 = 9.0 + 4.0 + BUTTON_H;
/// `HeaderAndFooterLayout.CONTENT_MARGIN_TOP`.
const CONTENT_MARGIN_TOP: f32 = 30.0;

/// `RealmCreationTask`: `mco.create.world.wait`, the realm initialized with its name and
/// description (`RealmsClient.initializeRealm`). Run it before the world task of the flow it
/// was made for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealmCreationTask {
    /// `realmId`.
    pub realm_id: i64,
    pub name: String,
    pub motd: String,
}

impl RealmCreationTask {
    /// `new RealmCreationTask(realmId, name, motd)`.
    #[must_use]
    pub fn new(realm_id: i64, name: impl Into<String>, motd: impl Into<String>) -> Self {
        Self {
            realm_id,
            name: name.into(),
            motd: motd.into(),
        }
    }

    /// The task, to run in a `RealmsLongRunningMcoTaskScreen` before the next one.
    #[must_use]
    pub fn task<T: 'static>(self, client: Arc<RealmsClient>) -> LongRunningTask<T> {
        LongRunningTask::new("mco.create.world.wait", move |_| {
            client
                .initialize_realm(self.realm_id, &self.name, &self.motd)
                .map_err(|error| {
                    melon_base::warn!("Couldn't create world: {error}");
                    error.into()
                })
                .map(|()| Step::Next)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Name,
    Description,
    Create,
    Back,
}

/// `RealmsCreateRealmScreen`: over the main screen.
pub struct RealmsCreateRealmScreen {
    session: Arc<Realms>,
    server: RealmsServer,
    /// `isSnapshot`: a snapshot realm is made for `server` first.
    snapshot: bool,
    widgets: WidgetSet<Id>,
    /// `resetWorldRunnable` (and the snapshot realm's cancel or failure): back to the main
    /// screen, its list refreshed.
    done: FlowDone,
    width: f32,
    content_top: f32,
}

impl RealmsCreateRealmScreen {
    /// `new RealmsCreateRealmScreen(lastScreen, server, isSnapshot)`.
    #[must_use]
    pub fn new(session: Arc<Realms>, server: RealmsServer, snapshot: bool) -> Self {
        let mut create = Button::sized("gui.continue", BUTTON_W, BUTTON_H);
        create.enabled = false;
        let mut widgets = WidgetSet::new()
            .with_field(
                Id::Name,
                EditBox::new(Label::default(), CONTENT_WIDTH, BUTTON_H),
            )
            .with_field(
                Id::Description,
                EditBox::new(Label::default(), CONTENT_WIDTH, BUTTON_H),
            )
            .with_button(Id::Create, create)
            .with_button(Id::Back, Button::sized("gui.back", BUTTON_W, BUTTON_H));
        // `setInitialFocus(nameBox)`.
        widgets.focus(Id::Name);
        Self {
            session,
            server,
            snapshot,
            widgets,
            done: FlowDone::new(),
            width: 0.0,
            content_top: 0.0,
        }
    }

    fn value(&self, id: Id) -> String {
        self.widgets.field(id).value().trim().to_owned()
    }

    /// `createWorld(server, initializeSnapshotRealm)`.
    fn create(&mut self) -> ScreenAction {
        if !self.widgets.button(Id::Create).enabled {
            return ScreenAction::None;
        }
        if !self.server.is_snapshot_realm() && self.snapshot {
            let parent = self.server.id;
            let pending = supply_async(
                &self.session.client(),
                "Couldn't create snapshot realm",
                move |client| client.create_snapshot_realm(parent),
            );
            let session = Arc::clone(&self.session);
            let (name, description, done) = (
                self.value(Id::Name),
                self.value(Id::Description),
                self.done.clone(),
            );
            return ScreenAction::open(PreparingScreen {
                pending,
                done: self.done.clone(),
                reset_world: Some(Box::new(move |server| {
                    reset_world_screen(session, server, name, description, done)
                })),
                mouse: (-1.0, -1.0),
                width: 0.0,
                height: 0.0,
            });
        }
        ScreenAction::Open(self.reset_world_screen(self.server.clone()))
    }

    /// `showResetWorldScreen(server)`.
    fn reset_world_screen(&self, server: RealmsServer) -> Box<dyn Screen> {
        reset_world_screen(
            Arc::clone(&self.session),
            server,
            self.value(Id::Name),
            self.value(Id::Description),
            self.done.clone(),
        )
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Create => self.create(),
            Id::Back => ScreenAction::Back,
            Id::Name | Id::Description => ScreenAction::None,
        }
    }
}

/// `showResetWorldScreen(server)`: `RealmsResetWorldScreen.forNewRealm` with a
/// `RealmCreationTask` for the name and description.
fn reset_world_screen(
    session: Arc<Realms>,
    server: RealmsServer,
    name: String,
    description: String,
    done: FlowDone,
) -> Box<dyn Screen> {
    let creation = RealmCreationTask::new(server.id, name, description);
    hooks::reset_world_for_new_realm(session, server, creation, done)
}

impl Screen for RealmsCreateRealmScreen {
    /// `init`: the title header, the two labelled fields 10 apart, Continue and Back 10 apart
    /// in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let layout = HeaderFooter::DEFAULT;
        let content_h = LABELED_HEIGHT * 2.0 + BUTTON_SPACING;
        self.content_top =
            (layout.top() + CONTENT_MARGIN_TOP).min(layout.bottom(height) - content_h);
        let left = ((width - CONTENT_WIDTH) / 2.0).floor();
        self.widgets
            .set_position(Id::Name, left, self.content_top + 13.0);
        self.widgets.set_position(
            Id::Description,
            left,
            self.content_top + LABELED_HEIGHT + BUTTON_SPACING + 13.0,
        );
        self.widgets.centered_row(
            &[Id::Create, Id::Back],
            width,
            layout.footer_button_y(height),
            BUTTON_SPACING,
        );
    }

    /// The world flow's end: `resetWorldRunnable`.
    fn poll(&mut self) -> ScreenAction {
        if self.done.is_done() {
            self.session.refresh_server_list();
            return ScreenAction::Back;
        }
        ScreenAction::None
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(id @ (Id::Create | Id::Back)) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            KeyResult::Edited(Id::Name) => {
                // `nameBox.setResponder`: Continue needs a name.
                let named = !self.value(Id::Name).is_empty();
                self.widgets.set_enabled(Id::Create, named);
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let title = ui.tr("mco.selectServer.create");
        ui.title(title, HeaderFooter::DEFAULT.title_y());
        let left = ((self.width - CONTENT_WIDTH) / 2.0).floor();
        let name = ui.tr("mco.configure.world.name");
        ui.text(name, left, self.content_top, [1.0; 4]);
        let description = ui.tr("mco.configure.world.description");
        ui.text(
            description,
            left,
            self.content_top + LABELED_HEIGHT + BUTTON_SPACING,
            [1.0; 4],
        );
        self.widgets.draw(ui);
    }
}

/// Makes the reset world screen for the snapshot realm once it exists.
type ResetWorld = Box<dyn FnOnce(RealmsServer) -> Box<dyn Screen>>;

/// `new AlertScreen(onCancel, mco.upload.preparing, empty)` while the snapshot realm is made
/// (`createSnapshotRealm`): Back cancels; then the reset world screen, or the error.
struct PreparingScreen {
    pending: Pending<RealmsServer>,
    /// The create screen's flow: fired to go back to the main screen.
    done: FlowDone,
    reset_world: Option<ResetWorld>,
    mouse: (f32, f32),
    width: f32,
    height: f32,
}

impl PreparingScreen {
    /// `AlertScreen`'s button: 150 wide at `clamp(90 + 12, height / 6 + 96, height - 24)`.
    fn button(&self) -> Rect {
        let top = (self.height / 6.0).floor() + 96.0;
        let y = 102.0_f32.max(top).min(self.height - 24.0);
        Rect::new(((self.width - 150.0) / 2.0).floor(), y, 150.0, BUTTON_H)
    }

    /// The alert's callback: `canceled`, `lastScreen.resetScreen()`, the main screen.
    fn cancel(&self) -> ScreenAction {
        self.done.finish();
        ScreenAction::Back
    }
}

impl Screen for PreparingScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        (self.width, self.height) = ctx.size();
    }

    fn poll(&mut self) -> ScreenAction {
        match self.pending.poll() {
            None => ScreenAction::None,
            Some(Ok(server)) => match self.reset_world.take() {
                Some(reset_world) => ScreenAction::Replace(reset_world(server)),
                None => ScreenAction::None,
            },
            // `exceptionallyAsync`: the error, then the main screen.
            Some(Err(error)) => {
                self.done.finish();
                ScreenAction::Replace(Box::new(RealmsGenericErrorScreen::generic(
                    error.error_message(),
                )))
            }
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
    }

    fn cursor(&self) -> CursorKind {
        if self.button().contains(self.mouse.0, self.mouse.1) {
            CursorKind::Pointer
        } else {
            CursorKind::Default
        }
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.button().contains(x, y) {
            ctx.click();
            return self.cancel();
        }
        ScreenAction::None
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(self.cancel())
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let title = ui.tr("mco.upload.preparing");
        ui.centered(title, (self.width / 2.0).floor(), 70.0, [1.0; 4]);
        let rect = self.button();
        let mut button = Button::new("gui.back", rect.x, rect.y, rect.w, rect.h);
        button.hovered = rect.contains(self.mouse.0, self.mouse.1);
        button.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::realms::common::session::testing;

    #[test]
    fn continue_needs_a_name_and_the_flow_returns_to_the_main_screen() {
        let mut screen =
            RealmsCreateRealmScreen::new(testing::realms(), RealmsServer::parse("{}"), false);
        assert!(!screen.widgets.button(Id::Create).enabled);
        assert!(matches!(screen.create(), ScreenAction::None));
        assert!(matches!(screen.poll(), ScreenAction::None));
        screen.done.finish();
        assert!(matches!(screen.poll(), ScreenAction::Back));
    }

    #[test]
    fn the_creation_task_keeps_its_names() {
        let task = RealmCreationTask::new(7, "Home", "Our realm");
        assert_eq!(task.realm_id, 7);
        let task: LongRunningTask<()> = task.task(testing::realms().client());
        assert_eq!(task.title.to_string(), "mco.create.world.wait");
    }
}

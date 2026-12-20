//! `RealmsUploadScreen`: a singleplayer world packed and uploaded into a slot (the 26.4 path
//! with its phases: preparing, uploading, verifying, processing).
//!
//! Vanilla opens the task screen (the realm named, the slot switched) from `init` and comes
//! back once it ends. Here the screen opens it from its first poll; when the tasks end the
//! screen is back on top and starts the upload, and when they were cancelled or failed it goes
//! back to the reset world screen.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use melon_net::singleplayer::WorldEntry;
use melon_services::realms::RealmsMessage;
use melon_services::realms::transfer::{
    RealmsUploadError, RealmsWorldUpload, UploadPhase, UploadStatusTracker,
};
use melon_services::realms::unit::Unit;
use miraculix::cast::Cast;

use super::tasks::switch_slot_task;
use super::{dots, draw_progress_bar, percent, upload_slot};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::realms::common::FlowDone;
use crate::screens::realms::common::screen::{COLOR_RED, rgb3};
use crate::screens::realms::common::session::Realms;
use crate::screens::realms::common::task::{RealmsLongRunningMcoTaskScreen, Step};
use crate::screens::realms::common::text::message_component;
use crate::screens::realms::create_realm::RealmCreationTask;
use crate::text::StyledText;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter};
use crate::widgets::set::{KeyResult, WidgetSet};

/// The status line's y.
const STATUS_Y: f32 = 50.0;
/// The percentage's and speed's y.
const PERCENT_Y: f32 = 84.0;
/// The first error line's y and the step between them.
const ERROR_Y: f32 = 110.0;
const ERROR_STEP: f32 = 12.0;
/// `VERIFYING_TEXT`, `PROCESSING_TEXT`.
const VERIFYING: &str = "mco.upload.verifying";
const PROCESSING: &str = "mco.upload.processing";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Back,
    Cancel,
}

/// What the screen shows: vanilla's volatile fields, changed by the upload's phases and end.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::struct_excessive_bools, reason = "vanilla's flags, one each")]
pub struct UploadView {
    /// `status`.
    pub status: RealmsMessage,
    /// `errorMessage`.
    pub errors: Vec<RealmsMessage>,
    /// `cancelled`.
    pub cancelled: bool,
    /// `uploadFinished`.
    pub finished: bool,
    /// `showDots`.
    pub show_dots: bool,
    /// `showUploadProgress`.
    pub show_upload_progress: bool,
    /// The Cancel button's `active`.
    pub cancel_active: bool,
    /// The Back button's message: Back, or Done after a good upload.
    pub back_label: &'static str,
    /// The phase last applied.
    phase: UploadPhase,
}

impl Default for UploadView {
    fn default() -> Self {
        Self {
            status: RealmsMessage::translatable("mco.upload.preparing"),
            errors: Vec::new(),
            cancelled: false,
            finished: false,
            show_dots: true,
            show_upload_progress: true,
            cancel_active: true,
            back_label: "gui.back",
            phase: UploadPhase::Preparing,
        }
    }
}

impl UploadView {
    /// `setUploading`, `setCommitting`, `setProcessing` for the tracker's phase, once each.
    pub fn apply_phase(&mut self, phase: UploadPhase, level_name: &str) {
        if phase == self.phase {
            return;
        }
        self.phase = phase;
        match phase {
            UploadPhase::Preparing => {}
            UploadPhase::Uploading => {
                self.show_upload_progress = true;
                self.status = RealmsMessage::translatable_with(
                    "mco.upload.uploading",
                    vec![RealmsMessage::literal(level_name)],
                );
            }
            UploadPhase::Committing => self.post_upload_status(VERIFYING),
            UploadPhase::Processing => self.post_upload_status(PROCESSING),
        }
    }

    /// `setPostUploadStatus`.
    fn post_upload_status(&mut self, key: &str) {
        if !self.finished {
            self.show_upload_progress = false;
            self.status = RealmsMessage::translatable(key);
            if !self.cancelled {
                self.cancel_active = true;
            }
        }
    }

    /// The check at the top of `extractRenderState`: every byte sent, the server verifies.
    pub fn check_verifying(&mut self, started: bool, completed: bool) {
        if self.show_upload_progress && !self.finished && started && completed {
            self.status = RealmsMessage::translatable(VERIFYING);
            self.cancel_active = false;
        }
    }

    /// `packAndUpload().handleAsync(...)`.
    pub fn finish(&mut self, result: Result<(), RealmsUploadError>) {
        match result {
            Ok(()) => {
                self.status = RealmsMessage::translatable("mco.upload.done");
                self.back_label = "gui.done";
            }
            Err(error) => {
                if let Some(status) = error.status_message() {
                    self.status = status;
                }
                self.errors = error.error_messages().unwrap_or_default();
            }
        }
        self.finished = true;
        self.show_dots = false;
    }

    /// Whether the bar and speed show: `showUploadProgress && uploadStarted() && !cancelled`.
    #[must_use]
    pub fn shows_progress(&self, started: bool) -> bool {
        self.show_upload_progress && started && !self.cancelled
    }
}

/// Where the screen is in vanilla's `init`.
enum Stage {
    /// The task screen isn't open yet.
    Tasks,
    /// The task screen is open; `switched` says its tasks ended.
    Waiting(Rc<Cell<bool>>),
    /// `upload()` ran.
    Uploading {
        upload: Arc<RealmsWorldUpload>,
        result: Receiver<Result<(), RealmsUploadError>>,
    },
    /// The upload ended (`currentUpload` is null again).
    Finished,
}

/// `RealmsUploadScreen`.
pub struct RealmsUploadScreen {
    session: Arc<Realms>,
    creation: Option<RealmCreationTask>,
    realm_id: i64,
    slot: i32,
    done: FlowDone,
    level: WorldEntry,
    world_folder: PathBuf,
    tracker: Arc<UploadStatusTracker>,
    stage: Stage,
    view: UploadView,
    widgets: WidgetSet<Id>,
    opened: Instant,
    width: f32,
}

impl RealmsUploadScreen {
    /// `new RealmsUploadScreen(realmCreationTask, realmId, slotId, lastScreen, selectedLevel)`;
    /// `world_folder` is the level's folder in `saves`.
    #[must_use]
    pub fn new(
        session: Arc<Realms>,
        creation: Option<RealmCreationTask>,
        realm_id: i64,
        slot: i32,
        done: FlowDone,
        level: WorldEntry,
        world_folder: PathBuf,
    ) -> Self {
        let mut widgets = WidgetSet::new()
            .with_button(Id::Back, Button::sized("gui.back", BUTTON_W, BUTTON_H))
            .with_button(Id::Cancel, Button::sized("gui.cancel", BUTTON_W, BUTTON_H));
        widgets.set_visible(Id::Back, false);
        Self {
            session,
            creation,
            realm_id,
            slot,
            done,
            level,
            world_folder,
            tracker: Arc::new(UploadStatusTracker::new()),
            stage: Stage::Tasks,
            view: UploadView::default(),
            widgets,
            opened: Instant::now(),
            width: 0.0,
        }
    }

    /// The task screen of `init`: the realm named for a new one, then `SwitchSlotTask`, whose
    /// callback brings this screen back to upload.
    fn open_tasks(&mut self) -> ScreenAction {
        let client = self.session.client();
        let mut tasks = Vec::new();
        if let Some(creation) = &self.creation {
            tasks.push(creation.clone().task::<()>(Arc::clone(&client)));
        }
        tasks.push(switch_slot_task(
            client,
            self.realm_id,
            self.slot,
            Step::Done(()),
        ));
        let switched = Rc::new(Cell::new(false));
        let flag = Rc::clone(&switched);
        self.stage = Stage::Waiting(switched);
        ScreenAction::open(RealmsLongRunningMcoTaskScreen::new(tasks, move |()| {
            flag.set(true);
            ScreenAction::Back
        }))
    }

    /// `upload()`: the slot built from the level's settings, packed and uploaded on a worker.
    fn upload(&mut self) {
        let client = self.session.client();
        let slot = upload_slot(
            self.slot,
            self.level.game_mode,
            self.level.difficulty,
            &self.level.name,
            self.level.version.as_deref().unwrap_or_default(),
        );
        let upload = Arc::new(RealmsWorldUpload::new(
            client,
            self.world_folder.clone(),
            slot,
            self.realm_id,
            Arc::clone(&self.tracker),
            true,
        ));
        let (sender, result) = channel();
        let worker = Arc::clone(&upload);
        let spawned = std::thread::Builder::new()
            .name("Realms upload".into())
            .spawn(move || {
                let _ = sender.send(worker.pack_and_upload());
            });
        if let Err(error) = spawned {
            melon_base::warn!("Realms upload not started: {error}");
            self.finished(Err(RealmsUploadError::failed(error.to_string())));
            return;
        }
        self.stage = Stage::Uploading { upload, result };
    }

    /// The end of `handleAsync`: Back shown, Cancel hidden.
    fn finished(&mut self, result: Result<(), RealmsUploadError>) {
        self.view.finish(result);
        self.stage = Stage::Finished;
        self.widgets.set_visible(Id::Back, true);
        self.widgets.set_visible(Id::Cancel, false);
        self.widgets.button_mut(Id::Back).label = self.view.back_label.into();
    }

    /// `onBack`: vanilla opens a new Configure World screen over a new main screen; here the
    /// flow unwinds to the screen that started it, which shows the realm again.
    fn on_back(&self) -> ScreenAction {
        self.session.refresh_server_list();
        self.done.finish();
        ScreenAction::Back
    }

    /// `onCancel`.
    fn on_cancel(&mut self) -> ScreenAction {
        self.view.cancelled = true;
        match &self.stage {
            Stage::Uploading { upload, .. } => {
                upload.cancel();
                ScreenAction::None
            }
            _ => ScreenAction::Back,
        }
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Back => self.on_back(),
            Id::Cancel => self.on_cancel(),
        }
    }

    fn line(message: &RealmsMessage, ctx: &ScreenContext) -> StyledText {
        StyledText::from_component(&message_component(message, ctx.lang), ctx.lang)
    }
}

impl Screen for RealmsUploadScreen {
    /// The default header and footer, Back and Cancel in the same place in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let x = ((width - BUTTON_W) / 2.0).floor();
        let y = HeaderFooter::DEFAULT.footer_button_y(height);
        self.widgets.set_position(Id::Back, x, y);
        self.widgets.set_position(Id::Cancel, x, y);
    }

    fn poll(&mut self) -> ScreenAction {
        match &mut self.stage {
            Stage::Tasks => self.open_tasks(),
            Stage::Waiting(switched) => {
                if switched.get() {
                    self.upload();
                    ScreenAction::None
                } else {
                    // The tasks were cancelled or failed: vanilla's task screen goes back to
                    // the reset world screen.
                    ScreenAction::Back
                }
            }
            Stage::Uploading { result, .. } => {
                self.view
                    .apply_phase(self.tracker.phase(), &self.level.name);
                match result.try_recv() {
                    Ok(outcome) => self.finished(outcome),
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => {
                        self.finished(Err(RealmsUploadError::failed("The upload stopped")));
                    }
                }
                ScreenAction::None
            }
            Stage::Finished => ScreenAction::None,
        }
    }

    /// `tick`: `refreshBytesPerSecond`, and the verifying check of `extractRenderState`.
    fn tick(&mut self) {
        let status = self.tracker.upload_status();
        status.refresh_bytes_per_second();
        self.view
            .check_verifying(status.upload_started(), status.upload_completed());
        let active = self.view.cancel_active;
        self.widgets.set_enabled(Id::Cancel, active);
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

    /// `keyPressed(escape)`: Cancel while the dots show, else Back.
    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(if self.view.show_dots {
            self.on_cancel()
        } else {
            self.on_back()
        })
    }

    fn closes_on_escape(&self) -> bool {
        false
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        let status = Self::line(&self.view.status, ctx);
        let status_w = ui.styled_width(&status);
        ui.styled(
            &status,
            center - (status_w / 2.0).floor(),
            STATUS_Y,
            [1.0; 3],
        );
        if self.view.show_dots {
            let x = center + (status_w / 2.0).floor() + 5.0;
            ui.text(dots(self.opened), x, STATUS_Y, [1.0; 4]);
        }

        let upload_status = self.tracker.upload_status();
        if self.view.shows_progress(upload_status.upload_started()) {
            // `extractProgressBar` and `extractUploadSpeed`.
            let fraction = upload_status.percentage();
            draw_progress_bar(ui, self.width, fraction);
            let progress = percent(fraction);
            let text = ctx.lang.format("mco.upload.percent", &[&progress]);
            ui.centered(&text, center, PERCENT_Y, [1.0; 4]);
            let bytes_per_second = upload_status.bytes_per_second();
            if bytes_per_second > 0 {
                let progress_w = ui.text_width(&progress);
                let speed = format!("({}/s)", Unit::human_readable(bytes_per_second));
                let x = center + (progress_w / 2.0).floor() + 15.0;
                ui.text(&speed, x, PERCENT_Y, [1.0; 4]);
            }
        }

        for (i, message) in self.view.errors.iter().enumerate() {
            let line = Self::line(message, ctx);
            let w = ui.styled_width(&line);
            let y = ERROR_Y + ERROR_STEP * i.nearest_as::<f32>();
            ui.styled(&line, center - (w / 2.0).floor(), y, rgb3(COLOR_RED));
        }
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phases_change_the_status() {
        let mut view = UploadView::default();
        assert_eq!(
            view.status,
            RealmsMessage::translatable("mco.upload.preparing")
        );
        assert!(view.show_dots);
        view.apply_phase(UploadPhase::Uploading, "Island");
        assert_eq!(
            view.status,
            RealmsMessage::translatable_with(
                "mco.upload.uploading",
                vec![RealmsMessage::literal("Island")]
            )
        );
        assert!(view.shows_progress(true));
        assert!(!view.shows_progress(false));

        // Every byte sent: verifying, Cancel off.
        view.check_verifying(true, true);
        assert_eq!(view.status, RealmsMessage::translatable(VERIFYING));
        assert!(!view.cancel_active);

        view.apply_phase(UploadPhase::Committing, "Island");
        assert_eq!(view.status, RealmsMessage::translatable(VERIFYING));
        assert!(!view.show_upload_progress);
        assert!(view.cancel_active);
        view.apply_phase(UploadPhase::Processing, "Island");
        assert_eq!(view.status, RealmsMessage::translatable(PROCESSING));
        assert!(!view.shows_progress(true));
    }

    #[test]
    fn a_good_upload_is_done() {
        let mut view = UploadView::default();
        view.apply_phase(UploadPhase::Uploading, "Island");
        view.finish(Ok(()));
        assert_eq!(view.status, RealmsMessage::translatable("mco.upload.done"));
        assert_eq!(view.back_label, "gui.done");
        assert!(view.finished && !view.show_dots);
        assert_eq!(view.errors, Vec::<RealmsMessage>::new());
        // A late phase doesn't change a finished upload.
        view.apply_phase(UploadPhase::Processing, "Island");
        assert_eq!(view.status, RealmsMessage::translatable("mco.upload.done"));
    }

    #[test]
    fn failures_show_their_status_and_errors() {
        let mut cancelled = UploadView {
            cancelled: true,
            ..UploadView::default()
        };
        cancelled.finish(Err(RealmsUploadError::Canceled));
        assert_eq!(
            cancelled.status,
            RealmsMessage::translatable("mco.upload.cancelled")
        );
        assert_eq!(cancelled.back_label, "gui.back");
        assert!(!cancelled.shows_progress(true));

        let mut too_large = UploadView::default();
        too_large.finish(Err(RealmsUploadError::TooLarge {
            size_limit: 5_368_709_120,
        }));
        // No status message: the preparing line stays, the errors show under it.
        assert_eq!(
            too_large.status,
            RealmsMessage::translatable("mco.upload.preparing")
        );
        assert_eq!(too_large.errors.len(), 2);
        assert_eq!(
            too_large.errors[0],
            RealmsMessage::translatable("mco.upload.failed.too_big.title")
        );

        let mut failed = UploadView::default();
        failed.finish(Err(RealmsUploadError::failed("boom")));
        assert_eq!(
            failed.status,
            RealmsMessage::translatable_with(
                "mco.upload.failed",
                vec![RealmsMessage::literal("boom")]
            )
        );
    }
}

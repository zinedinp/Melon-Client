//! `RealmsDownloadLatestWorldScreen`: a slot's world (or a backup) downloaded into the saves
//! folder, after a warning when it is over 5 GiB, one download at a time.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use melon_services::realms::dto::WorldDownload;
use melon_services::realms::transfer::download::{DOWNLOAD_SIZE_WARNING, content_length};
use melon_services::realms::transfer::{
    DownloadError, DownloadLock, DownloadStatus, download_world,
};
use melon_services::realms::{Cancellation, RealmsMessage, Unit};
use miraculix::cast::Cast;

use super::{dots, draw_progress_bar, percent};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::realms::common::popup;
use crate::screens::realms::common::screen::{COLOR_RED, Inbox, rgb3};
use crate::screens::realms::common::session::Realms;
use crate::screens::realms::common::text::message_component;
use crate::screens::realms::common::util::{Pending, spawn_named};
use crate::text::StyledText;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};

/// `downloadTitle`'s y, the status line's y, the percentage's y, the error's y.
const TITLE_Y: f32 = 20.0;
const STATUS_Y: f32 = 50.0;
const PERCENT_Y: f32 = 84.0;
const ERROR_Y: f32 = 110.0;
/// The Cancel button: 200 wide, 42 above the bottom.
const CANCEL_FROM_BOTTOM: f32 = 42.0;
/// `extractDownloadSpeed` samples every 20 ticks.
const SPEED_SAMPLE: Duration = Duration::from_secs(1);

/// What the status line says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadStage {
    /// `mco.download.preparing`.
    Preparing,
    /// `DOWNLOAD_LOCK` not had in a second: `mco.download.failed`.
    LockFailed,
    /// `mco.download.downloading`.
    Downloading,
    /// `mco.download.extracting`.
    Extracting,
    /// `mco.download.done`.
    Done,
    /// `downloadCancelled`: `mco.download.cancelled`.
    Cancelled,
}

/// The screen's volatile fields.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "vanilla's flags, one each")]
pub struct DownloadView {
    /// `status`.
    pub stage: DownloadStage,
    /// `errorMessage` set (always `mco.download.failed`).
    pub error: bool,
    /// `cancelled`.
    pub cancelled: bool,
    /// `showDots`.
    pub show_dots: bool,
    /// `finished`.
    pub finished: bool,
    /// The Cancel button's message: Done once the download ended.
    pub button_label: &'static str,
}

impl Default for DownloadView {
    fn default() -> Self {
        Self {
            stage: DownloadStage::Preparing,
            error: false,
            cancelled: false,
            show_dots: true,
            finished: false,
            button_label: "gui.cancel",
        }
    }
}

impl DownloadView {
    /// The status line for `world_name`.
    #[must_use]
    pub fn status(&self, world_name: &str) -> RealmsMessage {
        match self.stage {
            DownloadStage::Preparing => RealmsMessage::translatable("mco.download.preparing"),
            DownloadStage::LockFailed => RealmsMessage::translatable("mco.download.failed"),
            DownloadStage::Downloading => RealmsMessage::translatable_with(
                "mco.download.downloading",
                vec![RealmsMessage::literal(world_name)],
            ),
            DownloadStage::Extracting => RealmsMessage::translatable("mco.download.extracting"),
            DownloadStage::Done => RealmsMessage::translatable("mco.download.done"),
            DownloadStage::Cancelled => RealmsMessage::translatable("mco.download.cancelled"),
        }
    }

    /// The monitor saw `fileDownload.isExtracting()`.
    pub fn extracting(&mut self) {
        if self.stage == DownloadStage::Downloading {
            self.stage = DownloadStage::Extracting;
        }
    }

    /// The download ended: the `finally` of `downloadSave` and what came before it.
    pub fn ended(&mut self, result: &Result<(), DownloadError>) {
        match result {
            Ok(()) => {
                self.stage = DownloadStage::Done;
                self.button_label = "gui.done";
            }
            Err(DownloadError::Cancelled) => self.stage = DownloadStage::Cancelled,
            Err(_) => {
                self.error = true;
                self.button_label = "gui.done";
            }
        }
        self.show_dots = false;
        self.finished = true;
    }

    /// `onClose`: whether the callback hears the world is down.
    pub fn close(&mut self) -> bool {
        self.cancelled = true;
        self.finished && !self.error
    }

    /// The bar and speed show: `bytesWritten != 0 && !cancelled`.
    #[must_use]
    pub fn shows_progress(&self, bytes_written: u64) -> bool {
        bytes_written != 0 && !self.cancelled
    }
}

/// `Math.min((double) bytesWritten / totalBytes, 1.0)`: a size not known is full.
#[must_use]
pub fn fraction(bytes_written: u64, total_bytes: u64) -> f64 {
    if total_bytes == 0 {
        return 1.0;
    }
    (bytes_written.nearest_as::<f64>() / total_bytes.nearest_as::<f64>()).min(1.0)
}

/// `checkDownloadSize`'s test: the download needs the oversized warning.
#[must_use]
pub fn is_oversized(content_length: u64) -> bool {
    content_length >= DOWNLOAD_SIZE_WARNING
}

/// The oversized warning: `mco.download.confirmation.oversized` with 5 GB.
#[must_use]
pub fn oversized_message() -> RealmsMessage {
    RealmsMessage::translatable_with(
        "mco.download.confirmation.oversized",
        vec![RealmsMessage::literal(Unit::human_readable(
            DOWNLOAD_SIZE_WARNING,
        ))],
    )
}

/// `extractDownloadSpeed`'s `previousWrittenBytes`, `previousTimeSnapshot`,
/// `bytesPersSecond`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpeedMeter {
    previous: Option<(u64, Instant)>,
    bytes_per_second: u64,
}

impl SpeedMeter {
    /// One sample: the speed since the last one (a zero interval counts as 1 ms).
    pub fn sample(&mut self, bytes_written: u64, now: Instant) {
        if let Some((bytes, time)) = self.previous {
            let elapsed = now
                .saturating_duration_since(time)
                .as_millis()
                .saturating_as::<u64>()
                .max(1);
            self.bytes_per_second =
                1000u64.saturating_mul(bytes_written.saturating_sub(bytes)) / elapsed;
        }
        self.previous = Some((bytes_written, now));
    }

    /// When the next sample is due.
    #[must_use]
    pub fn due(&self, now: Instant) -> bool {
        self.previous
            .is_none_or(|(_, time)| now.saturating_duration_since(time) >= SPEED_SAMPLE)
    }

    /// `bytesPersSecond`.
    #[must_use]
    pub fn bytes_per_second(&self) -> u64 {
        self.bytes_per_second
    }
}

/// `mco.download.speed` for `bytes_per_second`, nothing while it is 0.
#[must_use]
pub fn speed_message(bytes_per_second: u64) -> Option<RealmsMessage> {
    (bytes_per_second > 0).then(|| {
        RealmsMessage::translatable_with(
            "mco.download.speed",
            vec![RealmsMessage::literal(Unit::human_readable(
                bytes_per_second,
            ))],
        )
    })
}

/// What the download worker tells the screen.
enum Event {
    LockFailed,
    Downloading,
    Ended(Result<(), DownloadError>),
}

/// Where the size check is.
enum Check {
    /// `checked` is false: the first resize starts it.
    NotStarted,
    /// `getContentLength` runs.
    Running(Pending<u64>),
    /// The oversized warning is up; its OK starts the download.
    Warned,
    /// The download started (or the screen closed first).
    Done,
}

/// Called once the world is down and the screen closes (`callback.accept(true)`).
pub type Downloaded = Box<dyn FnOnce()>;

/// `RealmsDownloadLatestWorldScreen`.
pub struct RealmsDownloadLatestWorldScreen {
    session: Arc<Realms>,
    download: WorldDownload,
    world_name: String,
    callback: Option<Downloaded>,
    saves_dir: Option<PathBuf>,
    check: Check,
    acknowledged: Inbox<()>,
    status: Arc<DownloadStatus>,
    cancellation: Cancellation,
    events: Option<Receiver<Event>>,
    view: DownloadView,
    speed: SpeedMeter,
    widgets: WidgetSet<()>,
    opened: Instant,
    width: f32,
}

impl RealmsDownloadLatestWorldScreen {
    /// `new RealmsDownloadLatestWorldScreen(lastScreen, worldDownload, worldName, callback)`;
    /// the world goes into the game directory's `saves`.
    #[must_use]
    pub fn new(
        session: Arc<Realms>,
        download: WorldDownload,
        world_name: String,
        callback: Option<Downloaded>,
    ) -> Self {
        Self {
            session,
            download,
            world_name,
            callback,
            saves_dir: None,
            check: Check::NotStarted,
            acknowledged: Inbox::new(),
            status: Arc::new(DownloadStatus::new()),
            cancellation: Cancellation::new(),
            events: None,
            view: DownloadView::default(),
            speed: SpeedMeter::default(),
            widgets: WidgetSet::new()
                .with_button((), Button::sized("gui.cancel", WIDE_BUTTON_W, BUTTON_H)),
            opened: Instant::now(),
            width: 0.0,
        }
    }

    /// `checkDownloadSize`, off the GUI thread.
    fn start_check(&mut self) {
        let transport = self.session.client().transport();
        let url = self.download.download_link.clone();
        self.check = Check::Running(spawn_named("Realms download size", move || {
            Ok(content_length(&*transport, &url).unwrap_or(0))
        }));
    }

    /// `downloadSave`: the "Realms world download monitor" thread.
    fn download_save(&mut self) {
        self.check = Check::Done;
        let Some(saves_dir) = self.saves_dir.clone() else {
            return;
        };
        let transport = self.session.client().transport();
        let download = self.download.clone();
        let world_name = self.world_name.clone();
        let status = Arc::clone(&self.status);
        let cancellation = self.cancellation.clone();
        let (sender, events) = channel();
        let spawned = std::thread::Builder::new()
            .name("Realms world download monitor".into())
            .spawn(move || {
                let Some(_lock) = DownloadLock::try_acquire(Duration::from_secs(1)) else {
                    let _ = sender.send(Event::LockFailed);
                    return;
                };
                if cancellation.is_cancelled() {
                    let _ = sender.send(Event::Ended(Err(DownloadError::Cancelled)));
                    return;
                }
                let _ = sender.send(Event::Downloading);
                let result = download_world(
                    &*transport,
                    &download,
                    &world_name,
                    &saves_dir,
                    &status,
                    &cancellation,
                )
                .map(|_| ());
                if let Err(error) = &result
                    && !matches!(error, DownloadError::Cancelled)
                {
                    melon_base::warn!("Exception while downloading world: {error}");
                }
                let _ = sender.send(Event::Ended(result));
            });
        match spawned {
            Ok(_) => self.events = Some(events),
            Err(error) => {
                melon_base::warn!("Realms world download not started: {error}");
                self.view
                    .ended(&Err(DownloadError::Io(std::io::Error::other(error))));
                self.update_button();
            }
        }
    }

    fn update_button(&mut self) {
        self.widgets.button_mut(()).label = self.view.button_label.into();
    }

    /// `onClose`: the download stopped, the callback told, back.
    fn on_close(&mut self) -> ScreenAction {
        self.cancellation.cancel();
        self.check = Check::Done;
        if self.view.close()
            && let Some(callback) = self.callback.take()
        {
            callback();
        }
        ScreenAction::Back
    }

    fn line(message: &RealmsMessage, ctx: &ScreenContext) -> StyledText {
        StyledText::from_component(&message_component(message, ctx.lang), ctx.lang)
    }

    fn draw_centered(ui: &mut Ui, line: &StyledText, center: f32, y: f32, color: [f32; 3]) {
        let w = ui.styled_width(line);
        ui.styled(line, center - (w / 2.0).floor(), y, color);
    }
}

impl Screen for RealmsDownloadLatestWorldScreen {
    /// `init`: Cancel, and the size check the first time.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        self.widgets.set_position(
            (),
            ((width - WIDE_BUTTON_W) / 2.0).trunc(),
            height - CANCEL_FROM_BOTTOM,
        );
        if self.saves_dir.is_none() {
            self.saves_dir = Some(ctx.game_dir.join("saves"));
        }
        if matches!(self.check, Check::NotStarted) && !self.view.finished {
            self.start_check();
        }
    }

    fn poll(&mut self) -> ScreenAction {
        if let Check::Running(pending) = &mut self.check
            && let Some(answer) = pending.poll()
        {
            if is_oversized(answer.unwrap_or(0)) {
                self.check = Check::Warned;
                let acknowledged = self.acknowledged.clone();
                return ScreenAction::open(popup::warning_acknowledge(
                    oversized_message(),
                    move |_| {
                        acknowledged.send(());
                        ScreenAction::Back
                    },
                ));
            }
            self.download_save();
        }
        if !self.acknowledged.take().is_empty() && matches!(self.check, Check::Warned) {
            self.download_save();
        }
        let mut ended = false;
        if let Some(events) = &self.events {
            loop {
                match events.try_recv() {
                    Ok(Event::LockFailed) => self.view.stage = DownloadStage::LockFailed,
                    Ok(Event::Downloading) => self.view.stage = DownloadStage::Downloading,
                    Ok(Event::Ended(result)) => {
                        self.view.ended(&result);
                        ended = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        ended = true;
                        break;
                    }
                }
            }
        }
        if ended {
            self.events = None;
            self.update_button();
        }
        if self.status.is_extracting() {
            self.view.extracting();
        }
        ScreenAction::None
    }

    fn tick(&mut self) {
        let written = self.status.bytes_written();
        let now = Instant::now();
        if self.view.shows_progress(written) && self.speed.due(now) {
            self.speed.sample(written, now);
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.widgets.click(x, y).is_some() {
            ctx.click();
            return self.on_close();
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(()) => {
                ctx.click();
                self.on_close()
            }
            _ => ScreenAction::None,
        }
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(self.on_close())
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        let title = ui.tr("mco.download.title");
        ui.centered(title, center, TITLE_Y, [1.0; 4]);
        let status = Self::line(&self.view.status(&self.world_name), ctx);
        Self::draw_centered(ui, &status, center, STATUS_Y, [1.0; 3]);
        if self.view.show_dots {
            let x = center + (ui.styled_width(&status) / 2.0).floor() + 5.0;
            ui.text(dots(self.opened), x, STATUS_Y, [1.0; 4]);
        }

        let written = self.status.bytes_written();
        if self.view.shows_progress(written) {
            let fraction = fraction(written, self.status.total_bytes());
            draw_progress_bar(ui, self.width, fraction);
            let progress = percent(fraction);
            let text = ctx.lang.format("mco.download.percent", &[&progress]);
            ui.centered(&text, center, PERCENT_Y, [1.0; 4]);
            if let Some(speed) = speed_message(self.speed.bytes_per_second()) {
                let x = center + (ui.text_width(&progress) / 2.0).floor() + 15.0;
                let speed = Self::line(&speed, ctx);
                ui.styled(&speed, x, PERCENT_Y, [1.0; 3]);
            }
        }

        if self.view.error {
            let error = Self::line(&RealmsMessage::translatable("mco.download.failed"), ctx);
            Self::draw_centered(ui, &error, center, ERROR_Y, rgb3(COLOR_RED));
        }
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stages_read_like_vanilla() {
        let mut view = DownloadView::default();
        assert_eq!(
            view.status("Home"),
            RealmsMessage::translatable("mco.download.preparing")
        );
        view.extracting();
        assert_eq!(view.stage, DownloadStage::Preparing);
        view.stage = DownloadStage::Downloading;
        assert_eq!(
            view.status("Home"),
            RealmsMessage::translatable_with(
                "mco.download.downloading",
                vec![RealmsMessage::literal("Home")]
            )
        );
        view.extracting();
        assert_eq!(
            view.status("Home"),
            RealmsMessage::translatable("mco.download.extracting")
        );
        view.ended(&Ok(()));
        assert_eq!(view.stage, DownloadStage::Done);
        assert_eq!(view.button_label, "gui.done");
        assert!(view.finished && !view.show_dots && !view.error);
        assert!(view.close());
        assert!(!view.shows_progress(10));
    }

    #[test]
    fn failures_and_cancels_do_not_report_a_download() {
        let mut failed = DownloadView::default();
        failed.ended(&Err(DownloadError::Status(500)));
        assert!(failed.error);
        assert_eq!(failed.button_label, "gui.done");
        assert!(!failed.close());

        let mut cancelled = DownloadView::default();
        cancelled.ended(&Err(DownloadError::Cancelled));
        assert_eq!(cancelled.stage, DownloadStage::Cancelled);
        assert!(!cancelled.error);

        // The lock not had: the status says so, the dots go on, nothing finished.
        let mut locked = DownloadView {
            stage: DownloadStage::LockFailed,
            ..DownloadView::default()
        };
        assert_eq!(
            locked.status("Home"),
            RealmsMessage::translatable("mco.download.failed")
        );
        assert!(locked.show_dots);
        assert!(!locked.close());
    }

    #[test]
    fn progress_is_capped_and_unknown_sizes_are_full() {
        assert!(DownloadView::default().shows_progress(1));
        assert!(!DownloadView::default().shows_progress(0));
        assert!((fraction(50, 200) - 0.25).abs() < f64::EPSILON);
        assert!((fraction(300, 200) - 1.0).abs() < f64::EPSILON);
        assert!((fraction(5, 0) - 1.0).abs() < f64::EPSILON);
        assert_eq!(percent(fraction(1, 3)), "33.3");
    }

    #[test]
    fn the_speed_is_bytes_since_the_last_sample() {
        let mut meter = SpeedMeter::default();
        let start = Instant::now();
        assert!(meter.due(start));
        meter.sample(1000, start);
        assert_eq!(meter.bytes_per_second(), 0);
        assert!(speed_message(meter.bytes_per_second()).is_none());
        assert!(!meter.due(start + Duration::from_millis(500)));
        let later = start + Duration::from_secs(2);
        assert!(meter.due(later));
        meter.sample(5000, later);
        assert_eq!(meter.bytes_per_second(), 2000);
        assert_eq!(
            speed_message(2000),
            Some(RealmsMessage::translatable_with(
                "mco.download.speed",
                vec![RealmsMessage::literal(Unit::human_readable(2000))]
            ))
        );
        // The same instant twice counts as a millisecond.
        meter.sample(5001, later);
        assert_eq!(meter.bytes_per_second(), 1000);
    }

    #[test]
    fn worlds_from_five_gib_are_oversized() {
        assert!(!is_oversized(0));
        assert!(!is_oversized(DOWNLOAD_SIZE_WARNING - 1));
        assert!(is_oversized(DOWNLOAD_SIZE_WARNING));
        assert_eq!(
            oversized_message(),
            RealmsMessage::translatable_with(
                "mco.download.confirmation.oversized",
                vec![RealmsMessage::literal(Unit::human_readable(
                    DOWNLOAD_SIZE_WARNING
                ))]
            )
        );
    }
}

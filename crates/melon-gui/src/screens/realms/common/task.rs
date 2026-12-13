//! `LongRunningTask` and `RealmsLongRunningMcoTaskScreen`: work that calls the service, on a
//! thread of its own, behind the Realms logo, a title with loading dots, and Cancel.
//!
//! A task is a closure run on the `Realms-long-running-task` thread with a [`TaskContext`]:
//! its [`Cancellation`] (vanilla's `aborted()`), [`TaskContext::set_title`] and
//! [`TaskContext::pause`]. Tasks run in order; one that answers [`Step::Done`] ends the run
//! with its value, which the screen turns into its next screen on the GUI thread (vanilla's
//! tasks call `setScreen` themselves). A failure is vanilla's `LongRunningTask.error`: a
//! `RealmsGenericErrorScreen` with the message.
//!
//! ```ignore
//! let task = LongRunningTask::new("mco.configure.world.opening", move |ctx| {
//!     retry_until_true(ctx.cancellation(), || client.open(realm_id))?;
//!     Ok(Step::Done(()))
//! });
//! ScreenAction::open(RealmsLongRunningMcoTaskScreen::new(vec![task], |()| ScreenAction::Back))
//! ```

use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use melon_services::realms::task::TaskError;
use melon_services::realms::{Cancellation, RealmsMessage, RealmsServiceError};

use super::error::RealmsGenericErrorScreen;
use super::screen::{LOADING_DOTS_HEIGHT, LOGO_HEIGHT, LOGO_WIDTH, draw_loading_dots, draw_logo};
use super::text::message_component;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::StyledText;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};

/// What a task did.
#[derive(Debug, PartialEq, Eq)]
pub enum Step<T> {
    /// Done; the next task runs (the screen goes back when it was the last).
    Next,
    /// Done, and the run with it: the screen's `on_done` gets the value.
    Done(T),
}

/// Why a task stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskFailure {
    /// `aborted()`: Cancel was pressed; the screen is gone already.
    Cancelled,
    /// `LongRunningTask.error(message)`.
    Message(RealmsMessage),
}

impl From<RealmsServiceError> for TaskFailure {
    /// `error(RealmsServiceException)`: its `realmsError.errorMessage()`.
    fn from(error: RealmsServiceError) -> Self {
        Self::Message(error.error_message())
    }
}

impl From<TaskError> for TaskFailure {
    /// A retry loop's end: gave up is `mco.errorMessage.connectionFailure` (vanilla's
    /// `TimeoutException` in `GetServerDetailsTask`).
    fn from(error: TaskError) -> Self {
        match error {
            TaskError::Cancelled => Self::Cancelled,
            TaskError::Exhausted => Self::Message(RealmsMessage::translatable(
                "mco.errorMessage.connectionFailure",
            )),
            TaskError::Service(error) => error.into(),
        }
    }
}

/// What a task sees of its run.
pub struct TaskContext {
    cancel: Cancellation,
    titles: Sender<RealmsMessage>,
}

impl TaskContext {
    /// A context outside a run, for testing task bodies.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn for_tests(cancel: Cancellation, titles: Sender<RealmsMessage>) -> Self {
        Self { cancel, titles }
    }

    /// The run's token: cancelled by Cancel or Escape.
    #[must_use]
    pub fn cancellation(&self) -> &Cancellation {
        &self.cancel
    }

    /// `aborted()`.
    #[must_use]
    pub fn aborted(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// `RealmsLongRunningMcoTaskScreen.setTitle`.
    pub fn set_title(&self, title: RealmsMessage) {
        let _ = self.titles.send(title);
    }

    /// `LongRunningTask.pause(seconds)`, cut short by Cancel: false then.
    #[must_use]
    pub fn pause(&self, seconds: u32) -> bool {
        melon_services::realms::task::pause(seconds, &self.cancel)
    }
}

/// A task's body.
pub type TaskBody<T> = Box<dyn FnOnce(&TaskContext) -> Result<Step<T>, TaskFailure> + Send>;

/// `LongRunningTask`: a title and the work.
pub struct LongRunningTask<T> {
    /// `getTitle()`.
    pub title: RealmsMessage,
    run: TaskBody<T>,
}

impl<T> LongRunningTask<T> {
    /// A task titled with a translation key.
    pub fn new(
        title_key: &str,
        run: impl FnOnce(&TaskContext) -> Result<Step<T>, TaskFailure> + Send + 'static,
    ) -> Self {
        Self::titled(RealmsMessage::translatable(title_key), run)
    }

    /// A task with any title.
    pub fn titled(
        title: RealmsMessage,
        run: impl FnOnce(&TaskContext) -> Result<Step<T>, TaskFailure> + Send + 'static,
    ) -> Self {
        Self {
            title,
            run: Box::new(run),
        }
    }
}

/// How a run ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<T> {
    /// A task answered [`Step::Done`].
    Done(T),
    /// Every task answered [`Step::Next`].
    Finished,
    /// A task failed (`LongRunningTask.error`).
    Failed(RealmsMessage),
    /// Cancelled.
    Cancelled,
}

/// The run on the worker: each task's title, then the task, until one ends it.
fn run_tasks<T>(
    tasks: Vec<LongRunningTask<T>>,
    cancel: Cancellation,
    titles: Sender<RealmsMessage>,
) -> Outcome<T> {
    let ctx = TaskContext { cancel, titles };
    for task in tasks {
        ctx.set_title(task.title);
        if ctx.aborted() {
            return Outcome::Cancelled;
        }
        match (task.run)(&ctx) {
            Ok(Step::Next) => {}
            Ok(Step::Done(value)) => return Outcome::Done(value),
            Err(TaskFailure::Cancelled) => return Outcome::Cancelled,
            Err(TaskFailure::Message(message)) => {
                melon_base::warn!("Realms task failed: {message}");
                return Outcome::Failed(message);
            }
        }
        if ctx.aborted() {
            return Outcome::Cancelled;
        }
    }
    Outcome::Finished
}

/// The tasks on their thread: what [`RealmsLongRunningMcoTaskScreen`] and the connect screen
/// poll.
pub struct TaskRunner<T> {
    cancel: Cancellation,
    titles: Receiver<RealmsMessage>,
    outcome: Receiver<Outcome<T>>,
    /// The title shown: the running task's, or the last it set.
    title: RealmsMessage,
    finished: bool,
}

impl<T: Send + 'static> TaskRunner<T> {
    /// Starts `tasks` on the `Realms-long-running-task` thread.
    #[must_use]
    pub fn start(tasks: Vec<LongRunningTask<T>>) -> Self {
        let title = tasks
            .first()
            .map_or_else(|| RealmsMessage::literal(""), |task| task.title.clone());
        let cancel = Cancellation::new();
        let (title_sender, titles) = channel();
        let (outcome_sender, outcome) = channel();
        let worker_cancel = cancel.clone();
        let spawned = std::thread::Builder::new()
            .name("Realms-long-running-task".into())
            .spawn(move || {
                let _ = outcome_sender.send(run_tasks(tasks, worker_cancel, title_sender));
            });
        if let Err(error) = spawned {
            melon_base::warn!("Realms task not started: {error}");
        }
        Self {
            cancel,
            titles,
            outcome,
            title,
            finished: false,
        }
    }
}

impl<T> TaskRunner<T> {
    /// The title to show now.
    #[must_use]
    pub fn title(&self) -> &RealmsMessage {
        &self.title
    }

    /// `cancel()`: every task aborted.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Takes the titles set meanwhile; the outcome once the run ended (once).
    pub fn poll(&mut self) -> Option<Outcome<T>> {
        while let Ok(title) = self.titles.try_recv() {
            self.title = title;
        }
        if self.finished {
            return None;
        }
        let outcome = match self.outcome.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return None,
            // The worker panicked or never started.
            Err(TryRecvError::Disconnected) => Outcome::Failed(RealmsMessage::translatable(
                "mco.errorMessage.connectionFailure",
            )),
        };
        self.finished = true;
        Some(outcome)
    }
}

impl<T> Drop for TaskRunner<T> {
    /// A screen closed some other way stops its tasks too.
    fn drop(&mut self) {
        if !self.finished {
            self.cancel.cancel();
        }
    }
}

/// What to do with a run's value.
pub type OnDone<T> = Box<dyn FnOnce(T) -> ScreenAction>;

/// `RealmsLongRunningMcoTaskScreen`: the logo, the title with loading dots, Cancel.
pub struct RealmsLongRunningMcoTaskScreen<T> {
    runner: TaskRunner<T>,
    on_done: Option<OnDone<T>>,
    cancel: WidgetSet<()>,
    /// The centred layout's top and centre.
    top: f32,
    center: f32,
}

impl<T: Send + 'static> RealmsLongRunningMcoTaskScreen<T> {
    /// `new RealmsLongRunningMcoTaskScreen(lastScreen, tasks...)`: starts the tasks at once;
    /// `on_done` turns the value of the one that ends the run into the next screen.
    #[must_use]
    pub fn new(
        tasks: Vec<LongRunningTask<T>>,
        on_done: impl FnOnce(T) -> ScreenAction + 'static,
    ) -> Self {
        Self {
            runner: TaskRunner::start(tasks),
            on_done: Some(Box::new(on_done)),
            cancel: WidgetSet::new()
                .with_button((), Button::sized("gui.cancel", BUTTON_W, BUTTON_H)),
            top: 0.0,
            center: 0.0,
        }
    }
}

impl<T> RealmsLongRunningMcoTaskScreen<T> {
    /// `cancel()`: the tasks aborted, back to `lastScreen`.
    fn cancel(&mut self) -> ScreenAction {
        self.runner.cancel();
        ScreenAction::Back
    }
}

/// A task title in the current language.
#[must_use]
pub fn title_text(title: &RealmsMessage, ctx: &ScreenContext) -> StyledText {
    StyledText::from_component(&message_component(title, ctx.lang), ctx.lang)
}

/// The layout's height: the logo, the dots with 10 above and 30 below, the button.
const LAYOUT_HEIGHT: f32 = LOGO_HEIGHT + 10.0 + LOADING_DOTS_HEIGHT + 30.0 + BUTTON_H;

/// What an [`Outcome`] does to a task screen.
pub fn outcome_action<T>(outcome: Outcome<T>, on_done: &mut Option<OnDone<T>>) -> ScreenAction {
    match outcome {
        Outcome::Done(value) => match on_done.take() {
            Some(on_done) => on_done(value),
            None => ScreenAction::Back,
        },
        Outcome::Finished => ScreenAction::Back,
        Outcome::Failed(message) => {
            ScreenAction::Replace(Box::new(RealmsGenericErrorScreen::generic(message)))
        }
        Outcome::Cancelled => ScreenAction::None,
    }
}

impl<T: 'static> Screen for RealmsLongRunningMcoTaskScreen<T> {
    /// `init` / `repositionElements`: the column centred on the screen.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.center = (width / 2.0).floor();
        self.top = ((height - LAYOUT_HEIGHT) / 2.0).floor();
        let button_y = self.top + LAYOUT_HEIGHT - BUTTON_H;
        self.cancel
            .set_position((), self.center - BUTTON_W / 2.0, button_y);
    }

    fn poll(&mut self) -> ScreenAction {
        match self.runner.poll() {
            Some(outcome) => outcome_action(outcome, &mut self.on_done),
            None => ScreenAction::None,
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.cancel.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.cancel.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.cancel.click(x, y) {
            Some(()) => {
                ctx.click();
                self.cancel()
            }
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.cancel.key(&event) {
            KeyResult::Pressed(()) => {
                ctx.click();
                self.cancel()
            }
            _ => ScreenAction::None,
        }
    }

    /// `keyPressed(escape)`: cancel.
    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(self.cancel())
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        draw_logo(ui, self.center - LOGO_WIDTH / 2.0, self.top);
        let title = title_text(self.runner.title(), ctx);
        draw_loading_dots(ui, &title, self.center, self.top + LOGO_HEIGHT + 10.0);
        self.cancel.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::RealmsError;

    fn titles(receiver: &Receiver<RealmsMessage>) -> Vec<String> {
        receiver.try_iter().map(|title| title.to_string()).collect()
    }

    #[test]
    fn tasks_run_in_order_until_one_is_done() {
        let (sender, receiver) = channel();
        let tasks = vec![
            LongRunningTask::new("first", |ctx| {
                ctx.set_title(RealmsMessage::literal("halfway"));
                Ok(Step::Next)
            }),
            LongRunningTask::new("second", |_| Ok(Step::Done(2))),
            LongRunningTask::new("never", |_| Ok(Step::Done(3))),
        ];
        assert_eq!(
            run_tasks(tasks, Cancellation::new(), sender),
            Outcome::Done(2)
        );
        assert_eq!(titles(&receiver), ["first", "halfway", "second"]);
    }

    #[test]
    fn failures_and_cancels_end_the_run() {
        let (sender, _receiver) = channel();
        let failing: Vec<LongRunningTask<()>> = vec![
            LongRunningTask::new("a", |_| {
                Err(RealmsServiceError::new(RealmsError::service_busy()).into())
            }),
            LongRunningTask::new("b", |_| panic!("not run after a failure")),
        ];
        let Outcome::Failed(message) = run_tasks(failing, Cancellation::new(), sender.clone())
        else {
            panic!("the run should fail");
        };
        assert_eq!(message.to_string(), "mco.errorMessage.serviceBusy");

        let cancel = Cancellation::new();
        let token = cancel.clone();
        let cancelled: Vec<LongRunningTask<()>> = vec![
            LongRunningTask::new("a", move |_| {
                token.cancel();
                Ok(Step::Next)
            }),
            LongRunningTask::new("b", |_| panic!("not run after a cancel")),
        ];
        assert_eq!(
            run_tasks(cancelled, cancel, sender.clone()),
            Outcome::Cancelled
        );
        let all_next: Vec<LongRunningTask<()>> =
            vec![LongRunningTask::new("a", |_| Ok(Step::Next))];
        assert_eq!(
            run_tasks(all_next, Cancellation::new(), sender),
            Outcome::Finished
        );
    }

    #[test]
    fn retry_loop_errors_map_to_vanilla_messages() {
        assert_eq!(
            TaskFailure::from(TaskError::Cancelled),
            TaskFailure::Cancelled
        );
        assert_eq!(
            TaskFailure::from(TaskError::Exhausted),
            TaskFailure::Message(RealmsMessage::translatable(
                "mco.errorMessage.connectionFailure"
            ))
        );
    }

    #[test]
    fn the_runner_reports_its_outcome_once() {
        let mut runner = TaskRunner::start(vec![LongRunningTask::new("t", |_| Ok(Step::Done(5)))]);
        let outcome = loop {
            if let Some(outcome) = runner.poll() {
                break outcome;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert_eq!(outcome, Outcome::Done(5));
        assert!(runner.poll().is_none());
        let mut on_done: Option<OnDone<i32>> = Some(Box::new(|value| {
            assert_eq!(value, 5);
            ScreenAction::Quit
        }));
        assert!(matches!(
            outcome_action(Outcome::Done(5), &mut on_done),
            ScreenAction::Quit
        ));
        assert!(matches!(
            outcome_action::<i32>(Outcome::Cancelled, &mut None),
            ScreenAction::None
        ));
    }
}

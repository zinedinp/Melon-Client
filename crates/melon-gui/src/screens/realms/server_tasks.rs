//! `OpenServerTask` and `CloseServerTask`: a realm opened or closed, up to 25 calls, a retry
//! call pausing for its delay. The caller's `on_done` does vanilla's ending (the configure
//! screen's `stateChanged`, `RealmsMainScreen.play` when joining).

use std::sync::Arc;

use melon_services::realms::task::TASK_ATTEMPTS;
use melon_services::realms::{RealmsClient, RealmsServiceError};

use super::common::task::{LongRunningTask, Step, TaskContext, TaskFailure};

/// The loop both tasks share: `call` until it answers true.
fn until_true(
    ctx: &TaskContext,
    what: &str,
    mut call: impl FnMut() -> Result<bool, RealmsServiceError>,
) -> Result<Step<()>, TaskFailure> {
    for _ in 0..TASK_ATTEMPTS {
        if ctx.aborted() {
            return Err(TaskFailure::Cancelled);
        }
        match call() {
            Ok(true) => return Ok(Step::Done(())),
            Ok(false) => {}
            Err(_) if ctx.aborted() => return Err(TaskFailure::Cancelled),
            Err(error) => {
                let Some(delay) = error.retry_delay_seconds else {
                    melon_base::warn!("Failed to {what} server: {error}");
                    return Err(error.into());
                };
                if !ctx.pause(delay) {
                    return Err(TaskFailure::Cancelled);
                }
            }
        }
    }
    // Vanilla stays on the task screen once its attempts run out.
    Err(TaskFailure::Message(
        melon_services::realms::RealmsMessage::translatable("mco.errorMessage.connectionFailure"),
    ))
}

/// `new OpenServerTask(realmsServer, returnScreen, join, minecraft)`: `mco.configure.world.opening`;
/// done once the realm is open (set its state to `OPEN` in `on_done`, then go back or play).
#[must_use]
pub fn open_server_task(client: Arc<RealmsClient>, server_id: i64) -> LongRunningTask<()> {
    LongRunningTask::new("mco.configure.world.opening", move |ctx| {
        until_true(ctx, "open", || client.open(server_id))
    })
}

/// `new CloseServerTask(realmsServer, configureWorldScreen)`: `mco.configure.world.closing`;
/// done once the realm is closed (set its state to `CLOSED` in `on_done`).
#[must_use]
pub fn close_server_task(client: Arc<RealmsClient>, server_id: i64) -> LongRunningTask<()> {
    LongRunningTask::new("mco.configure.world.closing", move |ctx| {
        until_true(ctx, "close", || client.close(server_id))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::{Cancellation, RealmsError};
    use std::sync::mpsc::channel;

    fn ctx(cancel: &Cancellation) -> TaskContext {
        TaskContext::for_tests(cancel.clone(), channel().0)
    }

    #[test]
    fn the_loop_retries_until_the_service_says_yes() {
        let cancel = Cancellation::new();
        let mut answers = vec![
            Ok(false),
            Err(RealmsServiceError::retry_call(0, 503, None)),
            Ok(true),
        ];
        answers.reverse();
        let result = until_true(&ctx(&cancel), "open", || answers.pop().unwrap_or(Ok(false)));
        assert_eq!(result, Ok(Step::Done(())));
        assert_eq!(answers.len(), 0);
    }

    #[test]
    fn errors_and_cancels_stop_the_loop() {
        let cancel = Cancellation::new();
        let busy = RealmsServiceError::new(RealmsError::service_busy());
        assert_eq!(
            until_true(&ctx(&cancel), "open", || Err(busy.clone())),
            Err(TaskFailure::Message(busy.error_message()))
        );
        assert!(matches!(
            until_true(&ctx(&cancel), "open", || Ok(false)),
            Err(TaskFailure::Message(_))
        ));
        cancel.cancel();
        assert_eq!(
            until_true(&ctx(&cancel), "open", || Ok(true)),
            Err(TaskFailure::Cancelled)
        );
    }
}

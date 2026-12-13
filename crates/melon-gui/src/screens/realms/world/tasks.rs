//! The world tasks (`com.mojang.realmsclient.util.task`): `RestoreTask`, `DownloadTask`,
//! `ResettingWorldTask` with `ResettingTemplateWorldTask`, `SwitchSlotTask` and
//! `SwitchMinigameTask`, as [`LongRunningTask`]s for a `RealmsLongRunningMcoTaskScreen`.
//!
//! Vanilla's tasks call `setScreen` themselves; here a task ends its run with a value the task
//! screen's `on_done` turns into the next screen. `RestoreTask` and `DownloadTask` answer a
//! service error as a value ([`ServiceResult`]), since vanilla shows it in a
//! `RealmsGenericErrorScreen(realmsServiceException, lastScreen)`, not as a task error.

use std::sync::Arc;

use melon_services::realms::dto::{WorldDownload, WorldTemplate};
use melon_services::realms::task::{
    TASK_ATTEMPTS, TaskError, download_info_with_retries, retry_calls,
};
use melon_services::realms::{RealmsClient, RealmsMessage, RealmsServiceError};

use crate::screens::realms::common::task::{LongRunningTask, Step, TaskContext, TaskFailure};

/// What a task whose service error opens its own error screen ends with.
pub type ServiceResult<T> = Result<T, RealmsServiceError>;

/// The end of `RestoreTask`'s and `DownloadTask`'s retry loop: the value, or the service's
/// error to show (logged as `what`); a cancel or a give-up is a task failure.
fn service_ending<T>(
    result: Result<T, TaskError>,
    what: &str,
) -> Result<Step<ServiceResult<T>>, TaskFailure> {
    match result {
        Ok(value) => Ok(Step::Done(Ok(value))),
        Err(TaskError::Service(error)) => {
            melon_base::warn!("{what}: {error}");
            Ok(Step::Done(Err(error)))
        }
        Err(other) => Err(other.into()),
    }
}

/// `RestoreTask`: `mco.backup.restoring`; the realm's world restored to backup `backup_id`
/// (up to 25 calls, a retry call pausing for its delay), then a second's pause.
#[must_use]
pub fn restore_task(
    client: Arc<RealmsClient>,
    realm_id: i64,
    backup_id: String,
) -> LongRunningTask<ServiceResult<()>> {
    LongRunningTask::new("mco.backup.restoring", move |ctx| {
        let restored = retry_calls(TASK_ATTEMPTS, 1, ctx.cancellation(), || {
            client.restore_world(realm_id, &backup_id)
        })
        .and_then(|()| {
            if ctx.pause(1) {
                Ok(())
            } else {
                Err(TaskError::Cancelled)
            }
        });
        service_ending(restored, "Couldn't restore backup")
    })
}

/// `DownloadTask`: `mco.download.preparing`; the slot's download asked for
/// ([`download_info_with_retries`]); the run ends with it, for the download screen.
#[must_use]
pub fn download_task(
    client: Arc<RealmsClient>,
    realm_id: i64,
    slot: i32,
) -> LongRunningTask<ServiceResult<WorldDownload>> {
    LongRunningTask::new("mco.download.preparing", move |ctx| {
        let download = download_info_with_retries(&client, realm_id, slot, ctx.cancellation());
        service_ending(download, "Couldn't download world data")
    })
}

/// `ResettingTemplateWorldTask` (a `ResettingWorldTask`): the realm's world reset to
/// `template` under `title` (up to 25 calls, a retry call pausing for its delay); the run
/// ends (`callback.run()`) once the service took it.
#[must_use]
pub fn resetting_template_world_task(
    client: Arc<RealmsClient>,
    server_id: i64,
    template: WorldTemplate,
    title: &'static str,
) -> LongRunningTask<()> {
    LongRunningTask::new(title, move |ctx| {
        retry_calls(TASK_ATTEMPTS, 1, ctx.cancellation(), || {
            client.reset_world_with_template(server_id, &template.id)
        })
        .map_err(|error| {
            if let TaskError::Service(error) = &error {
                melon_base::warn!("Couldn't reset world: {error}");
            }
            TaskFailure::from(error)
        })?;
        Ok(Step::Done(()))
    })
}

/// `SwitchSlotTask`'s and `SwitchMinigameTask`'s loop: up to 25 calls until one answers true,
/// a retry call pausing for its delay. Vanilla stays on the task screen when every call says
/// no; this is `mco.errorMessage.connectionFailure`, as [`super::super::server_tasks`] does.
fn until_true(
    ctx: &TaskContext,
    what: &str,
    mut call: impl FnMut() -> Result<bool, RealmsServiceError>,
) -> Result<(), TaskFailure> {
    for _ in 0..TASK_ATTEMPTS {
        if ctx.aborted() {
            return Err(TaskFailure::Cancelled);
        }
        match call() {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(_) if ctx.aborted() => return Err(TaskFailure::Cancelled),
            Err(error) => {
                let Some(delay) = error.retry_delay_seconds else {
                    melon_base::warn!("{what}: {error}");
                    return Err(error.into());
                };
                if !ctx.pause(delay) {
                    return Err(TaskFailure::Cancelled);
                }
            }
        }
    }
    Err(TaskFailure::Message(RealmsMessage::translatable(
        "mco.errorMessage.connectionFailure",
    )))
}

/// `SwitchSlotTask`: `mco.minigame.world.slot.screen.title`; realm `realm_id` switched to
/// `slot`. Its `callback` is `ending`: [`Step::Next`] to go on with the next task, or the
/// run's value.
#[must_use]
pub fn switch_slot_task<T: Send + 'static>(
    client: Arc<RealmsClient>,
    realm_id: i64,
    slot: i32,
    ending: Step<T>,
) -> LongRunningTask<T> {
    LongRunningTask::new("mco.minigame.world.slot.screen.title", move |ctx| {
        until_true(ctx, "Couldn't switch world!", || {
            client.switch_slot(realm_id, slot)
        })?;
        Ok(ending)
    })
}

/// `SwitchMinigameTask`: `mco.minigame.world.starting.screen.title`; realm `realm_id` put into
/// the minigame `template`; the run ends once it runs.
#[must_use]
pub fn switch_minigame_task(
    client: Arc<RealmsClient>,
    realm_id: i64,
    template: WorldTemplate,
) -> LongRunningTask<()> {
    LongRunningTask::new("mco.minigame.world.starting.screen.title", move |ctx| {
        until_true(ctx, "Couldn't start mini game!", || {
            client.put_into_minigame_mode(realm_id, &template.id)
        })?;
        Ok(Step::Done(()))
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
    fn service_errors_end_the_run_with_their_own_screen() {
        let busy = RealmsServiceError::new(RealmsError::service_busy());
        assert_eq!(service_ending(Ok(5), "test"), Ok(Step::Done(Ok(5))));
        assert_eq!(
            service_ending::<()>(Err(TaskError::Service(busy.clone())), "test"),
            Ok(Step::Done(Err(busy)))
        );
        assert_eq!(
            service_ending::<()>(Err(TaskError::Cancelled), "test"),
            Err(TaskFailure::Cancelled)
        );
        assert!(matches!(
            service_ending::<()>(Err(TaskError::Exhausted), "test"),
            Err(TaskFailure::Message(_))
        ));
    }

    #[test]
    fn switching_waits_for_a_yes() {
        let cancel = Cancellation::new();
        let mut answers = vec![
            Ok(false),
            Err(RealmsServiceError::retry_call(0, 503, None)),
            Ok(true),
        ];
        answers.reverse();
        assert_eq!(
            until_true(&ctx(&cancel), "switch", || answers
                .pop()
                .unwrap_or(Ok(false))),
            Ok(())
        );
        assert_eq!(answers.len(), 0, "every answer used");
        let busy = RealmsServiceError::new(RealmsError::service_busy());
        assert_eq!(
            until_true(&ctx(&cancel), "switch", || Err(busy.clone())),
            Err(TaskFailure::Message(busy.error_message()))
        );
        assert!(matches!(
            until_true(&ctx(&cancel), "switch", || Ok(false)),
            Err(TaskFailure::Message(_))
        ));
        cancel.cancel();
        assert_eq!(
            until_true(&ctx(&cancel), "switch", || Ok(true)),
            Err(TaskFailure::Cancelled)
        );
    }

    #[test]
    fn tasks_carry_vanillas_titles() {
        fn title<T>(task: &LongRunningTask<T>) -> String {
            task.title.to_string()
        }
        let client = crate::screens::realms::common::session::testing::realms().client();
        assert_eq!(
            title(&restore_task(Arc::clone(&client), 1, "b".into())),
            "mco.backup.restoring"
        );
        assert_eq!(
            title(&download_task(Arc::clone(&client), 1, 1)),
            "mco.download.preparing"
        );
        assert_eq!(
            title(&switch_slot_task::<()>(
                Arc::clone(&client),
                1,
                2,
                Step::Next
            )),
            "mco.minigame.world.slot.screen.title"
        );
        assert_eq!(
            title(&switch_minigame_task(
                Arc::clone(&client),
                1,
                WorldTemplate::default()
            )),
            "mco.minigame.world.starting.screen.title"
        );
        assert_eq!(
            title(&resetting_template_world_task(
                client,
                1,
                WorldTemplate::default(),
                "mco.reset.world.resetting.screen.title"
            )),
            "mco.reset.world.resetting.screen.title"
        );
    }
}

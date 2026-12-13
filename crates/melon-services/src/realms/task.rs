//! The retry loops of vanilla's Realms `LongRunningTask`s (`GetServerDetailsTask`,
//! `DownloadTask`, `OpenServerTask`, …), without their screens: a `RetryCallException`
//! pauses for its delay and asks again, up to a number of attempts.

use super::cancel::Cancellation;
use super::client::RealmsClient;
use super::dto::{RealmsJoinInformation, WorldDownload};
use super::error::RealmsServiceError;
use std::fmt;
use std::time::Duration;

/// `GetServerDetailsTask.fetchServerAddress`'s attempts.
pub const JOIN_ATTEMPTS: u32 = 40;
/// The other tasks' attempts (`DownloadTask`, `OpenServerTask`, `RestoreTask`, …).
pub const TASK_ATTEMPTS: u32 = 25;

/// How a retrying task ended without a result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskError {
    /// `aborted()`: the token was cancelled.
    Cancelled,
    /// Every attempt asked to retry (`GetServerDetailsTask`'s `TimeoutException`; the
    /// other tasks just stop).
    Exhausted,
    /// The service failed otherwise.
    Service(RealmsServiceError),
}

impl fmt::Display for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Exhausted => f.write_str("Gave up retrying"),
            Self::Service(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for TaskError {}

/// `LongRunningTask.pause(seconds)`, cancellable: false when cancelled.
#[must_use]
pub fn pause(seconds: u32, cancel: &Cancellation) -> bool {
    cancel.sleep(Duration::from_secs(u64::from(seconds)))
}

/// Calls `call` up to `attempts` times; a retry call pauses `pauses_per_retry` times its delay
/// (vanilla pauses twice in most tasks) and tries again.
///
/// # Errors
///
/// See [`TaskError`].
pub fn retry_calls<T>(
    attempts: u32,
    pauses_per_retry: u32,
    cancel: &Cancellation,
    mut call: impl FnMut() -> Result<T, RealmsServiceError>,
) -> Result<T, TaskError> {
    for _ in 0..attempts {
        if cancel.is_cancelled() {
            return Err(TaskError::Cancelled);
        }
        match call() {
            Ok(value) => return Ok(value),
            Err(error) => match error.retry_delay_seconds {
                Some(delay) => {
                    for _ in 0..pauses_per_retry {
                        if !pause(delay, cancel) {
                            return Err(TaskError::Cancelled);
                        }
                    }
                }
                None if cancel.is_cancelled() => return Err(TaskError::Cancelled),
                None => return Err(TaskError::Service(error)),
            },
        }
    }
    Err(TaskError::Exhausted)
}

/// `OpenServerTask` / `CloseServerTask` / `SwitchSlotTask` / `SwitchMinigameTask`: up to
/// [`TASK_ATTEMPTS`] calls until one answers true; retry calls pause twice their delay.
///
/// # Errors
///
/// See [`TaskError`]; never `true` means [`TaskError::Exhausted`].
pub fn retry_until_true(
    cancel: &Cancellation,
    mut call: impl FnMut() -> Result<bool, RealmsServiceError>,
) -> Result<(), TaskError> {
    for _ in 0..TASK_ATTEMPTS {
        match retry_calls(1, 2, cancel, &mut call) {
            Ok(true) => return Ok(()),
            Ok(false) | Err(TaskError::Exhausted) => {}
            Err(error) => return Err(error),
        }
    }
    Err(TaskError::Exhausted)
}

/// `GetServerDetailsTask.fetchServerAddress`: [`RealmsClient::join`] with retries. A result
/// without an address is vanilla's "connection failure".
///
/// # Errors
///
/// See [`TaskError`].
pub fn join_with_retries(
    client: &RealmsClient,
    realm_id: i64,
    cancel: &Cancellation,
) -> Result<RealmsJoinInformation, TaskError> {
    retry_calls(JOIN_ATTEMPTS, 1, cancel, || client.join(realm_id))
}

/// `DownloadTask.run`: [`RealmsClient::request_download_info`] with retries, then the
/// one-second pause before the download screen.
///
/// # Errors
///
/// See [`TaskError`].
pub fn download_info_with_retries(
    client: &RealmsClient,
    realm_id: i64,
    slot_id: i32,
    cancel: &Cancellation,
) -> Result<WorldDownload, TaskError> {
    let download = retry_calls(TASK_ATTEMPTS, 1, cancel, || {
        client.request_download_info(realm_id, slot_id)
    })?;
    if pause(1, cancel) {
        Ok(download)
    } else {
        Err(TaskError::Cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::realms::error::RealmsError;

    #[test]
    fn retries_only_retry_calls() {
        let cancel = Cancellation::new();
        let mut calls = 0;
        let result = retry_calls(5, 1, &cancel, || {
            calls += 1;
            if calls < 3 {
                Err(RealmsServiceError::retry_call(0, 503, None))
            } else {
                Ok(calls)
            }
        });
        assert_eq!(result, Ok(3));

        let result: Result<(), _> = retry_calls(5, 1, &cancel, || {
            Err(RealmsServiceError::new(RealmsError::no_payload(500)))
        });
        assert!(matches!(result, Err(TaskError::Service(_))));

        let result: Result<(), _> = retry_calls(3, 2, &cancel, || {
            Err(RealmsServiceError::retry_call(0, 277, None))
        });
        assert_eq!(result, Err(TaskError::Exhausted));

        let mut answers = [false, false, true].into_iter();
        assert_eq!(
            retry_until_true(&cancel, || Ok(answers.next().unwrap_or(false))),
            Ok(())
        );
        assert_eq!(
            retry_until_true(&cancel, || Ok(false)),
            Err(TaskError::Exhausted)
        );

        cancel.cancel();
        let result: Result<(), _> = retry_calls(3, 1, &cancel, || Ok(()));
        assert_eq!(result, Err(TaskError::Cancelled));
    }
}

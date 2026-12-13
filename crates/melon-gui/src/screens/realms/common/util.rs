//! `RealmsUtil`: the "how long ago" texts, the player faces, and the calls run off the GUI
//! thread (`supplyAsync`, `runAsync`).

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::SystemTime;

use melon_services::realms::{RealmsClient, RealmsMessage, RealmsServiceError};
use miraculix::cast::Cast;
use uuid::Uuid;

use crate::widgets::Ui;

/// `RealmsUtil.MINUTES`, `HOURS`, `DAYS` in seconds.
const MINUTES: i64 = 60;
const HOURS: i64 = 3600;
const DAYS: i64 = 86_400;
/// `RealmsUtil.RIGHT_NOW`'s key. 26.4's language has `mco.time.now`, not this one, so vanilla
/// shows the key itself.
const RIGHT_NOW_KEY: &str = "mco.util.time.now";

/// `RealmsUtil.convertToAgePresentation(timeDiff)`: `time_diff_ms` milliseconds ago.
#[must_use]
pub fn age_presentation(time_diff_ms: i64) -> RealmsMessage {
    if time_diff_ms < 0 {
        return RealmsMessage::translatable(RIGHT_NOW_KEY);
    }
    let seconds = time_diff_ms / 1000;
    let (key, amount) = if seconds < MINUTES {
        ("mco.time.secondsAgo", seconds)
    } else if seconds < HOURS {
        ("mco.time.minutesAgo", seconds / MINUTES)
    } else if seconds < DAYS {
        ("mco.time.hoursAgo", seconds / HOURS)
    } else {
        ("mco.time.daysAgo", seconds / DAYS)
    };
    RealmsMessage::translatable_with(key, vec![RealmsMessage::literal(amount.to_string())])
}

/// `RealmsUtil.convertToAgePresentationFromInstant(date)`: from now.
#[must_use]
pub fn age_presentation_since(date: SystemTime) -> RealmsMessage {
    age_presentation(millis_between(date, SystemTime::now()))
}

/// `now - date` in milliseconds, negative when `date` is later.
fn millis_between(date: SystemTime, now: SystemTime) -> i64 {
    match now.duration_since(date) {
        Ok(ago) => ago.as_millis().saturating_as::<i64>(),
        Err(ahead) => -ahead.duration().as_millis().saturating_as::<i64>(),
    }
}

/// `RealmsUtil.extractPlayerFace`: `player`'s face (and hat) `size` square at `(x, y)`, the
/// default skin until theirs is in.
pub fn draw_player_face(ui: &mut Ui, x: f32, y: f32, size: f32, player: Uuid) {
    let skin = crate::skin_cache::skin(player, ui.assets);
    crate::face::draw_face(ui.draw_list, skin, [x, y], size, true, false, [1.0; 4]);
}

/// A call running on a worker thread: [`Self::poll`] it each frame until its answer is in.
#[derive(Debug)]
pub struct Pending<T> {
    answer: Option<Receiver<Result<T, RealmsServiceError>>>,
}

impl<T> Pending<T> {
    /// The answer, once: `None` while the call runs (and after the answer was taken). A worker
    /// that stopped without answering is a connectivity error.
    pub fn poll(&mut self) -> Option<Result<T, RealmsServiceError>> {
        let receiver = self.answer.as_ref()?;
        let answer = match receiver.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                Err(RealmsServiceError::connectivity("The call stopped"))
            }
        };
        self.answer = None;
        Some(answer)
    }

    /// Whether the answer is still to come.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.answer.is_some()
    }

    /// An answer known already (tests, and calls that need no worker).
    #[must_use]
    pub fn ready(answer: Result<T, RealmsServiceError>) -> Self {
        let (sender, receiver) = channel();
        let _ = sender.send(answer);
        Self {
            answer: Some(receiver),
        }
    }
}

/// Runs `call` on a thread named `name`; its answer comes through the [`Pending`].
pub fn spawn_named<T: Send + 'static>(
    name: &str,
    call: impl FnOnce() -> Result<T, RealmsServiceError> + Send + 'static,
) -> Pending<T> {
    let (sender, receiver) = channel();
    let spawned = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = sender.send(call());
        });
    if let Err(error) = spawned {
        melon_base::warn!("{name} not started: {error}");
    }
    Pending {
        answer: Some(receiver),
    }
}

/// `RealmsUtil.supplyAsync(function, onFailure)`: `call` with the shared client on a worker
/// (`Util.nonCriticalIoPool()`); a failure is logged as `what`.
pub fn supply_async<T: Send + 'static>(
    client: &Arc<RealmsClient>,
    what: &'static str,
    call: impl FnOnce(&RealmsClient) -> Result<T, RealmsServiceError> + Send + 'static,
) -> Pending<T> {
    let client = Arc::clone(client);
    spawn_named("Realms call", move || {
        let answer = call(&client);
        if let Err(error) = &answer {
            melon_base::warn!("{what}: {error}");
        }
        answer
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn ago(message: &RealmsMessage) -> String {
        message.to_string()
    }

    #[test]
    fn ages_pick_their_unit() {
        assert_eq!(ago(&age_presentation(-1)), "mco.util.time.now");
        assert_eq!(ago(&age_presentation(0)), "mco.time.secondsAgo[0]");
        assert_eq!(ago(&age_presentation(59_999)), "mco.time.secondsAgo[59]");
        assert_eq!(ago(&age_presentation(60_000)), "mco.time.minutesAgo[1]");
        assert_eq!(ago(&age_presentation(3_599_999)), "mco.time.minutesAgo[59]");
        assert_eq!(ago(&age_presentation(3_600_000)), "mco.time.hoursAgo[1]");
        assert_eq!(ago(&age_presentation(86_399_999)), "mco.time.hoursAgo[23]");
        assert_eq!(ago(&age_presentation(86_400_000)), "mco.time.daysAgo[1]");
        assert_eq!(
            ago(&age_presentation(10 * 86_400_000)),
            "mco.time.daysAgo[10]"
        );
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        assert_eq!(millis_between(now - Duration::from_secs(2), now), 2000);
        assert_eq!(millis_between(now + Duration::from_secs(2), now), -2000);
    }

    #[test]
    fn pending_answers_once() {
        let mut pending = spawn_named("test call", || Ok(7));
        let answer = loop {
            if let Some(answer) = pending.poll() {
                break answer;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(answer, Ok(7));
        assert!(!pending.is_running());
        assert_eq!(pending.poll(), None);
        let mut ready: Pending<()> = Pending::ready(Ok(()));
        assert_eq!(ready.poll(), Some(Ok(())));
    }
}

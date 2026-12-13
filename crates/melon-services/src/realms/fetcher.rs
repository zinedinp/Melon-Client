//! `DataFetcher`, `RepeatedDelayStrategy` and `RealmsDataFetcher`: the Realms screens' periodic
//! refreshes, polled from the GUI thread.
//!
//! The GUI never waits: each frame (vanilla's `tick`) it calls [`Subscribed::poll`] on its
//! subscriptions. A poll collects a finished fetch, starts the next one on the fetcher's
//! executor (a short-lived thread by default) when its period is up, and returns the newest
//! result the subscription hasn't seen yet.

use super::client::RealmsClient;
use super::dto::{RealmsNews, RealmsNotification, RealmsServer, RealmsServerPlayerLists};
use super::error::RealmsServiceError;
use super::news::{RealmsNewsManager, RealmsPersistence};
use miraculix::cast::Cast;
use std::fmt;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// `RepeatedDelayStrategy`: how many periods to wait after a success or a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatedDelayStrategy {
    /// `CONSTANT`: one period either way.
    Constant,
    /// `exponentialBackoff(maxBackoff)`: one period after a success; 2, 4, 8, … up to
    /// `max_backoff` after consecutive failures.
    ExponentialBackoff {
        /// `maxBackoff`.
        max_backoff: u32,
        /// `failureCount`.
        failure_count: u32,
    },
}

impl RepeatedDelayStrategy {
    /// `exponentialBackoff(maxBackoff)`.
    #[must_use]
    pub fn exponential_backoff(max_backoff: u32) -> Self {
        Self::ExponentialBackoff {
            max_backoff,
            failure_count: 0,
        }
    }

    /// `delayCyclesAfterSuccess`.
    pub fn delay_cycles_after_success(&mut self) -> u64 {
        if let Self::ExponentialBackoff { failure_count, .. } = self {
            *failure_count = 0;
        }
        1
    }

    /// `delayCyclesAfterFailure`.
    pub fn delay_cycles_after_failure(&mut self) -> u64 {
        match self {
            Self::Constant => 1,
            Self::ExponentialBackoff {
                max_backoff,
                failure_count,
            } => {
                *failure_count = failure_count.saturating_add(1);
                1u64.checked_shl(*failure_count)
                    .unwrap_or(u64::MAX)
                    .min(u64::from(*max_backoff))
            }
        }
    }
}

/// Runs a fetch somewhere off the GUI thread (`Util.nonCriticalIoPool()`).
pub type Executor = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;
/// The time source in milliseconds (`Util.timeSource` at `TimeUnit.MILLISECONDS`).
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;
/// What a task fetches.
type Updater<T> = Arc<dyn Fn() -> Result<T, RealmsServiceError> + Send + Sync>;

/// `DataFetcher`: makes tasks that share an executor and a clock.
#[derive(Clone)]
pub struct DataFetcher {
    executor: Executor,
    clock: Clock,
}

impl fmt::Debug for DataFetcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataFetcher").finish_non_exhaustive()
    }
}

impl Default for DataFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl DataFetcher {
    /// A fetch per thread, milliseconds since this fetcher was made.
    #[must_use]
    pub fn new() -> Self {
        let start = Instant::now();
        Self::with(
            Arc::new(|job: Box<dyn FnOnce() + Send>| {
                if let Err(error) = std::thread::Builder::new()
                    .name("Realms data fetcher".to_owned())
                    .spawn(job)
                {
                    melon_base::warn!("Could not start a Realms fetch: {error}");
                }
            }),
            Arc::new(move || start.elapsed().as_millis().saturating_as::<u64>()),
        )
    }

    /// `new DataFetcher(executor, MILLISECONDS, timeSource)`.
    #[must_use]
    pub fn with(executor: Executor, clock: Clock) -> Self {
        Self { executor, clock }
    }

    /// The clock's time.
    #[must_use]
    pub fn now(&self) -> u64 {
        (self.clock)()
    }

    /// `createTask(id, updater, period, repeatStrategy)`. A period under a millisecond is one
    /// (vanilla throws).
    #[must_use]
    pub fn create_task<T: Send + Sync + 'static>(
        &self,
        id: &'static str,
        updater: impl Fn() -> Result<T, RealmsServiceError> + Send + Sync + 'static,
        period: Duration,
        repeat_strategy: RepeatedDelayStrategy,
    ) -> Task<T> {
        Task {
            shared: Arc::new(TaskShared {
                id,
                updater: Arc::new(updater),
                period: period.as_millis().saturating_as::<u64>().max(1),
                fetcher: self.clone(),
                state: Mutex::new(TaskState {
                    pending: None,
                    last_result: None,
                    next_update: None,
                    repeat_strategy,
                }),
            }),
        }
    }
}

/// `ComputationResult`: what a fetch made and when it finished.
type Computation<T> = (Result<T, RealmsServiceError>, u64);

struct TaskState<T> {
    /// `pendingTask`.
    pending: Option<Receiver<Computation<T>>>,
    /// `lastResult`: the newest success and when it finished.
    last_result: Option<(Arc<T>, u64)>,
    /// `nextUpdate`; `None` is -1, due now.
    next_update: Option<u64>,
    repeat_strategy: RepeatedDelayStrategy,
}

struct TaskShared<T> {
    id: &'static str,
    updater: Updater<T>,
    period: u64,
    fetcher: DataFetcher,
    state: Mutex<TaskState<T>>,
}

/// `DataFetcher.Task`: one periodic fetch; clones share it.
pub struct Task<T> {
    shared: Arc<TaskShared<T>>,
}

impl<T> Clone for Task<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<T> fmt::Debug for Task<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Task")
            .field("id", &self.shared.id)
            .finish_non_exhaustive()
    }
}

impl<T: Send + Sync + 'static> Task<T> {
    /// The task's name.
    #[must_use]
    pub fn id(&self) -> &'static str {
        self.shared.id
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TaskState<T>> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// `updateIfNeeded`: takes a finished fetch, then starts the next if it's due.
    fn update_if_needed(&self, now: u64) {
        let mut state = self.lock();
        if let Some(pending) = &state.pending {
            let (result, completion_time) = match pending.try_recv() {
                Ok(computation) => computation,
                Err(TryRecvError::Empty) => return,
                // The executor dropped the fetch: a failure now.
                Err(TryRecvError::Disconnected) => (
                    Err(RealmsServiceError::connectivity("Fetch was dropped")),
                    now,
                ),
            };
            state.pending = None;
            match result {
                Ok(value) => {
                    state.last_result = Some((Arc::new(value), completion_time));
                    let cycles = state.repeat_strategy.delay_cycles_after_success();
                    state.next_update = Some(
                        completion_time.saturating_add(self.shared.period.saturating_mul(cycles)),
                    );
                }
                Err(error) => {
                    let cycles = state.repeat_strategy.delay_cycles_after_failure();
                    melon_base::warn!(
                        "Failed to process task {}, will repeat after {cycles} cycles: {error}",
                        self.shared.id
                    );
                    state.next_update = Some(
                        completion_time.saturating_add(self.shared.period.saturating_mul(cycles)),
                    );
                }
            }
        }
        if state.next_update.is_none_or(|next| next <= now) {
            let (sender, receiver) = mpsc::channel();
            state.pending = Some(receiver);
            drop(state);
            let updater = Arc::clone(&self.shared.updater);
            let clock = Arc::clone(&self.shared.fetcher.clock);
            (self.shared.fetcher.executor)(Box::new(move || {
                let result = updater();
                let _ = sender.send((result, clock()));
            }));
        }
    }

    /// `reset`: forgets the result and any fetch in flight; the next poll fetches again.
    pub fn reset(&self) {
        let mut state = self.lock();
        state.pending = None;
        state.last_result = None;
        state.next_update = None;
    }

    /// The newest result, if any.
    #[must_use]
    pub fn last_result(&self) -> Option<Arc<T>> {
        self.lock()
            .last_result
            .as_ref()
            .map(|(value, _)| Arc::clone(value))
    }

    /// A subscription to this task (`Subscription.subscribe(task, output)`).
    #[must_use]
    pub fn subscribe(&self) -> Subscribed<T> {
        Subscribed {
            task: self.clone(),
            last_check_time: None,
        }
    }
}

/// `DataFetcher.SubscribedTask`: one screen's view of a task. Vanilla's `Subscription` is a
/// list of these whose callbacks run in `tick`; here the screen polls each and applies what
/// comes back.
pub struct Subscribed<T> {
    task: Task<T>,
    /// `lastCheckTime`; `None` is -1.
    last_check_time: Option<u64>,
}

impl<T> fmt::Debug for Subscribed<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subscribed")
            .field("task", &self.task)
            .field("last_check_time", &self.last_check_time)
            .finish()
    }
}

impl<T: Send + Sync + 'static> Subscribed<T> {
    /// `SubscribedTask.update` (`Subscription.tick`): drives the task and returns a result
    /// newer than the last one returned.
    pub fn poll(&mut self) -> Option<Arc<T>> {
        let now = self.task.shared.fetcher.now();
        self.task.update_if_needed(now);
        let state = self.task.lock();
        let (value, time) = state.last_result.as_ref()?;
        if self.last_check_time.is_none_or(|last| last < *time) {
            self.last_check_time = Some(*time);
            Some(Arc::clone(value))
        } else {
            None
        }
    }

    /// `runCallback` (`Subscription.forceUpdate`): the newest result, seen or not.
    pub fn force(&mut self) -> Option<Arc<T>> {
        let state = self.task.lock();
        let (value, time) = state.last_result.as_ref()?;
        self.last_check_time = Some(*time);
        Some(Arc::clone(value))
    }

    /// `SubscribedTask.reset` (`Subscription.reset`): resets the task too.
    pub fn reset(&mut self) {
        self.task.reset();
        self.last_check_time = None;
    }

    /// The task.
    #[must_use]
    pub fn task(&self) -> &Task<T> {
        &self.task
    }
}

/// `RealmsDataFetcher.ServerListData`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerListData {
    /// `serverList`.
    pub server_list: Vec<RealmsServer>,
    /// `availableSnapshotServers`: Realms a snapshot Realm can be made from (snapshots only).
    pub available_snapshot_servers: Vec<RealmsServer>,
}

/// `RealmsDataFetcher`: the main screen's six refreshes and the news state.
#[derive(Debug)]
pub struct RealmsDataFetcher {
    /// `dataFetcher`.
    pub data_fetcher: DataFetcher,
    /// `notificationsTask`: every 5 minutes.
    pub notifications_task: Task<Vec<RealmsNotification>>,
    /// `serverListUpdateTask`: every minute.
    pub server_list_update_task: Task<ServerListData>,
    /// `pendingInvitesTask`: every 10 s, backing off to an hour.
    pub pending_invites_task: Task<usize>,
    /// `trialAvailabilityTask`: every minute, backing off to an hour.
    pub trial_availability_task: Task<bool>,
    /// `newsTask`: every 5 minutes.
    pub news_task: Task<RealmsNews>,
    /// `onlinePlayersTask`: every 10 s.
    pub online_players_task: Task<RealmsServerPlayerLists>,
    /// `newsManager`.
    pub news_manager: RealmsNewsManager,
}

impl RealmsDataFetcher {
    /// `new RealmsDataFetcher(realmsClient)` on a [`DataFetcher::new`], the news kept in
    /// `persistence`.
    #[must_use]
    pub fn new(client: Arc<RealmsClient>, persistence: RealmsPersistence) -> Self {
        Self::with_fetcher(client, persistence, DataFetcher::new())
    }

    /// The same on another fetcher.
    #[must_use]
    pub fn with_fetcher(
        client: Arc<RealmsClient>,
        persistence: RealmsPersistence,
        data_fetcher: DataFetcher,
    ) -> Self {
        let server_list_client = Arc::clone(&client);
        let server_list_update_task = data_fetcher.create_task(
            "server list",
            move || {
                let list = server_list_client.list_realms()?;
                let available_snapshot_servers = if server_list_client.version().snapshot {
                    server_list_client.list_snapshot_eligible_realms()?
                } else {
                    Vec::new()
                };
                Ok(ServerListData {
                    server_list: list.servers,
                    available_snapshot_servers,
                })
            },
            Duration::from_secs(60),
            RepeatedDelayStrategy::Constant,
        );
        let c = Arc::clone(&client);
        let pending_invites_task = data_fetcher.create_task(
            "pending invite count",
            move || c.pending_invites_count(),
            Duration::from_secs(10),
            RepeatedDelayStrategy::exponential_backoff(360),
        );
        let c = Arc::clone(&client);
        let trial_availability_task = data_fetcher.create_task(
            "trial availablity",
            move || c.trial_available(),
            Duration::from_secs(60),
            RepeatedDelayStrategy::exponential_backoff(60),
        );
        let c = Arc::clone(&client);
        let news_task = data_fetcher.create_task(
            "unread news",
            move || c.get_news(),
            Duration::from_secs(300),
            RepeatedDelayStrategy::Constant,
        );
        let c = Arc::clone(&client);
        let notifications_task = data_fetcher.create_task(
            "notifications",
            move || c.get_notifications(),
            Duration::from_secs(300),
            RepeatedDelayStrategy::Constant,
        );
        let c = client;
        let online_players_task = data_fetcher.create_task(
            "online players",
            move || c.get_live_stats(),
            Duration::from_secs(10),
            RepeatedDelayStrategy::Constant,
        );
        Self {
            data_fetcher,
            notifications_task,
            server_list_update_task,
            pending_invites_task,
            trial_availability_task,
            news_task,
            online_players_task,
            news_manager: RealmsNewsManager::new(persistence),
        }
    }

    /// `getTasks().forEach(Task::reset)`.
    pub fn reset_all(&self) {
        self.notifications_task.reset();
        self.server_list_update_task.reset();
        self.pending_invites_task.reset();
        self.trial_availability_task.reset();
        self.news_task.reset();
        self.online_players_task.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::realms::error::RealmsError;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    /// Runs fetches at once, on the calling thread, at a clock the test moves.
    fn inline(clock: &Arc<AtomicU64>) -> DataFetcher {
        let clock = Arc::clone(clock);
        DataFetcher::with(
            Arc::new(|job: Box<dyn FnOnce() + Send>| job()),
            Arc::new(move || clock.load(Ordering::SeqCst)),
        )
    }

    #[test]
    fn backoff() {
        let mut strategy = RepeatedDelayStrategy::exponential_backoff(10);
        assert_eq!(strategy.delay_cycles_after_failure(), 2);
        assert_eq!(strategy.delay_cycles_after_failure(), 4);
        assert_eq!(strategy.delay_cycles_after_failure(), 8);
        assert_eq!(strategy.delay_cycles_after_failure(), 10);
        assert_eq!(strategy.delay_cycles_after_success(), 1);
        assert_eq!(strategy.delay_cycles_after_failure(), 2);
        let mut constant = RepeatedDelayStrategy::Constant;
        assert_eq!(constant.delay_cycles_after_failure(), 1);
    }

    #[test]
    fn tasks_refresh_on_their_period() {
        let clock = Arc::new(AtomicU64::new(0));
        let fetcher = inline(&clock);
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let task = fetcher.create_task(
            "count",
            move || Ok(counter.fetch_add(1, Ordering::SeqCst)),
            Duration::from_millis(100),
            RepeatedDelayStrategy::Constant,
        );
        let mut first = task.subscribe();
        let mut second = task.subscribe();
        // The first poll starts the fetch; the result is taken on the next.
        assert_eq!(first.poll(), None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        clock.store(10, Ordering::SeqCst);
        assert_eq!(first.poll().as_deref(), Some(&0));
        assert_eq!(first.poll(), None);
        // Another subscriber sees the same result once.
        assert_eq!(second.poll().as_deref(), Some(&0));
        assert_eq!(second.poll(), None);
        // Not due until 0 + 100.
        clock.store(99, Ordering::SeqCst);
        assert_eq!(first.poll(), None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        clock.store(100, Ordering::SeqCst);
        assert_eq!(first.poll(), None);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        clock.store(101, Ordering::SeqCst);
        assert_eq!(first.poll().as_deref(), Some(&1));
        assert_eq!(first.force().as_deref(), Some(&1));
        assert_eq!(task.last_result().as_deref(), Some(&1));
        // A reset forgets it and fetches again at once.
        first.reset();
        assert_eq!(task.last_result(), None);
        assert_eq!(first.poll(), None);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn failures_back_off() {
        let clock = Arc::new(AtomicU64::new(0));
        let fetcher = inline(&clock);
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let task: Task<()> = fetcher.create_task(
            "failing",
            move || {
                counter.fetch_add(1, Ordering::SeqCst);
                Err(RealmsServiceError::new(RealmsError::no_payload(500)))
            },
            Duration::from_millis(10),
            RepeatedDelayStrategy::exponential_backoff(100),
        );
        let mut subscription = task.subscribe();
        assert_eq!(subscription.poll(), None);
        // The failure (at 0) waits 2 periods: due at 20.
        clock.store(19, Ordering::SeqCst);
        assert_eq!(subscription.poll(), None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        clock.store(20, Ordering::SeqCst);
        assert_eq!(subscription.poll(), None);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // The second failure (at 20) waits 4 periods: due at 60.
        clock.store(59, Ordering::SeqCst);
        subscription.poll();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        clock.store(60, Ordering::SeqCst);
        subscription.poll();
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn realms_data_fetcher_wires_its_tasks() {
        use crate::realms::client::{Environment, RealmsSession};
        use crate::realms::http::{HttpResponse, HttpTransport};
        use crate::realms::testing::{FakeTransport, TempDir};
        let transport = Arc::new(FakeTransport::new(|request| {
            Ok(HttpResponse::new(
                200,
                if request.url.ends_with("/worlds") {
                    r#"{"servers":[{"id":1},{"id":2}]}"#
                } else if request.url.ends_with("/trial") {
                    "true"
                } else {
                    "{}"
                },
            ))
        }));
        let client = Arc::new(
            RealmsClient::with_transport(
                RealmsSession::new("Steve", uuid::Uuid::nil(), "t"),
                Arc::clone(&transport) as Arc<dyn HttpTransport>,
                Environment::Production,
            )
            .with_feature_flags(Vec::new()),
        );
        let dir = TempDir::new("fetcher");
        let clock = Arc::new(AtomicU64::new(0));
        let fetcher =
            RealmsDataFetcher::with_fetcher(client, RealmsPersistence::new(&dir.0), inline(&clock));
        let mut servers = fetcher.server_list_update_task.subscribe();
        let mut trial = fetcher.trial_availability_task.subscribe();
        servers.poll();
        trial.poll();
        clock.store(1, Ordering::SeqCst);
        assert_eq!(servers.poll().map(|data| data.server_list.len()), Some(2));
        assert_eq!(trial.poll().as_deref(), Some(&true));
        fetcher.reset_all();
        assert_eq!(fetcher.server_list_update_task.last_result(), None);
    }
}

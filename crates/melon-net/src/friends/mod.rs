//! The friends feature's state: `PlayerSocialManager`'s friend part, the polled list
//! (`RemoteFriendListUpdateHandler`) and the presence (`PresenceHandler`). One
//! [`Friends`] lives as long as the game for the launcher's Microsoft account ([`get`]).
//!
//! Vanilla's listeners and `minecraft.execute` callbacks are counters and a queue here:
//! screens compare [`Friends::updates`] / [`Friends::presence_updates`] each tick, and
//! the game shows [`Friends::take_notices`] as toasts.

mod list;
mod presence;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use melon_core::bits::Bits;
use melon_services::{
    FriendData, FriendDto, FriendsService, PresenceResponse, PresenceStatus, ResultCode, UserApi,
    UserFlags, UserProperties,
};
use uuid::Uuid;

pub use list::{FriendToastKind, ListState, Notice, failure_key};
pub use presence::{Whereabouts, public_status, sort_order, status_key};

use list::{Known, POLL_INTERVAL, detect_changes, update_due, update_interval};
use presence::presence_due;

/// How long the game waits on quitting for the offline presence (`Util.shutdownExecutors`).
const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);

/// `FriendsService` as the friends feature calls it; the real one is
/// [`melon_services::FriendsService`], tests use fakes.
pub trait FriendsApi: Send + Sync {
    /// `getFriendData`.
    fn friend_data(&self) -> (ResultCode, FriendData);
    /// `getFriendsPollInterval`.
    fn friends_poll_interval(&self) -> Option<Duration>;
    /// `getPresencePollInterval`.
    fn presence_poll_interval(&self) -> Option<Duration>;
    /// `presence`: friends' presence, this player's posted.
    fn presence(&self, status: PresenceStatus) -> PresenceResponse;
    /// `sendFriendRequest(String)`.
    fn send_friend_request(&self, name: &str) -> ResultCode;
    /// `removeFriend`.
    fn remove_friend(&self, id: Uuid) -> ResultCode;
    /// `acceptIncomingFriendRequest`.
    fn accept_incoming_friend_request(&self, id: Uuid) -> ResultCode;
    /// `declineIncomingFriendRequest`.
    fn decline_incoming_friend_request(&self, id: Uuid) -> ResultCode;
    /// `revokeOutgoingFriendRequest`.
    fn revoke_outgoing_friend_request(&self, id: Uuid) -> ResultCode;
    /// `updateFriendSettings`.
    fn update_friend_settings(&self, friend_list: bool, invites: bool) -> ResultCode;
}

impl FriendsApi for FriendsService {
    fn friend_data(&self) -> (ResultCode, FriendData) {
        FriendsService::friend_data(self)
    }

    fn friends_poll_interval(&self) -> Option<Duration> {
        FriendsService::friends_poll_interval(self)
    }

    fn presence_poll_interval(&self) -> Option<Duration> {
        FriendsService::presence_poll_interval(self)
    }

    fn presence(&self, status: PresenceStatus) -> PresenceResponse {
        FriendsService::presence(self, status)
    }

    fn send_friend_request(&self, name: &str) -> ResultCode {
        self.send_friend_request_by_name(name)
    }

    fn remove_friend(&self, id: Uuid) -> ResultCode {
        FriendsService::remove_friend(self, id)
    }

    fn accept_incoming_friend_request(&self, id: Uuid) -> ResultCode {
        FriendsService::accept_incoming_friend_request(self, id)
    }

    fn decline_incoming_friend_request(&self, id: Uuid) -> ResultCode {
        FriendsService::decline_incoming_friend_request(self, id)
    }

    fn revoke_outgoing_friend_request(&self, id: Uuid) -> ResultCode {
        FriendsService::revoke_outgoing_friend_request(self, id)
    }

    fn update_friend_settings(&self, friend_list: bool, invites: bool) -> ResultCode {
        FriendsService::update_friend_settings(self, friend_list, invites)
    }
}

melon_core::bits! {
    /// The on/off parts of the friends state.
    enum Flag {
        /// `RemoteFriendListUpdateHandler.enabled`.
        Enabled,
        /// `updateInProgress`.
        UpdateInProgress,
        /// `close` ran: no more updates.
        Closed,
        /// `PlayerSocialManager.friendListEnabled`.
        ListEnabled,
        /// `PlayerSocialManager.allowFriendRequests`.
        AllowRequests,
        /// `UserFlag.CHAT_FRIENDS_ONLY` (`Minecraft.allowChatOnlyWithFriend`).
        ChatFriendsOnly,
        /// The friends overlay is the screen: the foreground interval.
        Foreground,
        /// `isInGameAndToastsDisabled`: in a world with In-Game Notification off.
        ToastsBlocked,
        /// `PresenceHandler.updatePresence`.
        PresenceWanted,
    }
}

/// What the threads share.
struct State {
    flags: Bits<Flag>,
    /// `latestFriendData`.
    data: FriendData,
    list: ListState,
    known: Known,
    /// `lastUpdateNanos`; `None` before the first.
    last_update: Option<Instant>,
    /// `PresenceHandler.latestPresence`.
    presence: PresenceResponse,
    /// `lastPresencePost`.
    last_presence_post: Instant,
}

/// The account's own profile (`Minecraft.getUser`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub id: Uuid,
    pub name: String,
}

/// A friend action on its way: its result once the list is up to date again.
pub struct PendingAction(Receiver<ResultCode>);

/// What a [`PendingAction`] came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionPoll {
    Running,
    Done(ResultCode),
    /// It failed without a result (vanilla's `exceptionally`).
    Failed,
}

impl PendingAction {
    /// The result, once there.
    #[must_use]
    pub fn poll(&self) -> ActionPoll {
        match self.0.try_recv() {
            Ok(code) => ActionPoll::Done(code),
            Err(TryRecvError::Empty) => ActionPoll::Running,
            Err(TryRecvError::Disconnected) => ActionPoll::Failed,
        }
    }

    /// Blocks for the result; `None` when it failed.
    #[must_use]
    pub fn wait(self) -> Option<ResultCode> {
        self.0.recv().ok()
    }
}

/// A message to the "Friends List" thread.
enum Command {
    /// `forceUpdate`: update now, then answer.
    Force(Sender<()>),
    Close,
}

/// `PlayerSocialManager`'s friends, with its `RemoteFriendListUpdateHandler` and
/// `PresenceHandler`.
pub struct Friends {
    api: Arc<dyn FriendsApi>,
    profile: Profile,
    state: Mutex<State>,
    /// The toasts to show, in order.
    notices: Mutex<Vec<Notice>>,
    /// Bumped where vanilla notifies the list's listeners.
    updates: AtomicU64,
    /// Bumped when a new presence came (`applyPresenceUpdate`).
    presence_updates: AtomicU64,
    /// The "Friends List" thread, once started.
    worker: Mutex<Option<Sender<Command>>>,
}

impl Friends {
    /// `PlayerSocialManager` for an account with `properties` (`friendsEnabled`,
    /// `allowFriendRequests`); its list isn't polled until [`Self::start`].
    #[must_use]
    pub fn new(api: Arc<dyn FriendsApi>, properties: &UserProperties, profile: Profile) -> Self {
        let flags = Bits::NONE
            .with(
                Flag::ListEnabled,
                properties.flag(UserFlags::FRIENDS_ENABLED),
            )
            .with(
                Flag::AllowRequests,
                properties.flag(UserFlags::ACCEPT_FRIEND_INVITES),
            )
            .with(
                Flag::ChatFriendsOnly,
                properties.flag(UserFlags::CHAT_FRIENDS_ONLY),
            )
            .with(Flag::PresenceWanted, true);
        Self {
            api,
            profile,
            state: Mutex::new(State {
                flags,
                data: FriendData::default(),
                list: ListState::Loading,
                known: Known::default(),
                last_update: None,
                presence: PresenceResponse::default(),
                last_presence_post: Instant::now(),
            }),
            notices: Mutex::new(Vec::new()),
            updates: AtomicU64::new(0),
            presence_updates: AtomicU64::new(0),
            worker: Mutex::new(None),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn flag(&self, flag: Flag) -> bool {
        self.state().flags.on(flag)
    }

    fn set_flag(&self, flag: Flag, on: bool) {
        self.state().flags.set(flag, on);
    }

    /// This account's profile.
    #[must_use]
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// `RemoteFriendListUpdateHandler.start`: polls the list every second's tick.
    pub fn start(self: &Arc<Self>) {
        let mut state = self.state();
        if state.flags.on(Flag::Closed) {
            melon_base::warn!(
                "Attempted to start Friends List updater but scheduler is already shut down"
            );
            return;
        }
        if state.flags.on(Flag::Enabled) {
            return;
        }
        state.flags.set(Flag::Enabled, true);
        drop(state);
        let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        if worker.is_none() {
            let (send, receive) = mpsc::channel();
            let friends = Arc::downgrade(self);
            let spawned = std::thread::Builder::new()
                .name("Friends List".into())
                .spawn(move || run_worker(&friends, &receive));
            match spawned {
                Ok(_) => *worker = Some(send),
                Err(error) => melon_base::warn!("Friends List thread not started: {error}"),
            }
        }
    }

    /// `stop`: no more background updates; forced ones finish at once.
    pub fn stop(&self) {
        self.set_flag(Flag::Enabled, false);
    }

    /// `close`: stops for good.
    pub fn close(&self) {
        {
            let mut state = self.state();
            state.flags.set(Flag::Enabled, false);
            state.flags.set(Flag::Closed, true);
        }
        if let Some(worker) = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = worker.send(Command::Close);
        }
    }

    /// `runBackgroundTick`.
    fn background_tick(&self) {
        let foreground = {
            let state = self.state();
            if state.flags.on(Flag::UpdateInProgress) || !state.flags.on(Flag::Enabled) {
                return;
            }
            let interval = update_interval(
                self.api.friends_poll_interval(),
                state.flags.on(Flag::Foreground),
            );
            let since = state.last_update.map(|at| at.elapsed());
            update_due(since, interval)
        };
        if foreground {
            self.run_update();
        }
    }

    /// `runUpdateFriendDataInternal`.
    fn run_update(&self) {
        {
            let mut state = self.state();
            if state.flags.on(Flag::UpdateInProgress) {
                return;
            }
            state.flags.set(Flag::UpdateInProgress, true);
        }
        let (code, data) = self.api.friend_data();
        let mut notices = Vec::new();
        let notify = {
            let mut state = self.state();
            let state = &mut *state;
            let new_state = ListState::from_result(code);
            let previous = state.list;
            state.list = new_state;
            let notify = if code == ResultCode::Success {
                let toasts = !state.flags.on(Flag::ToastsBlocked);
                let changed =
                    detect_changes(&mut state.known, &data, previous, toasts, &mut notices);
                state.data = data;
                changed || previous != new_state
            } else {
                melon_base::warn!("Friends List update failed with result code: {code:?}");
                true
            };
            state.flags.set(Flag::UpdateInProgress, false);
            state.last_update = Some(Instant::now());
            notify
        };
        if !notices.is_empty() {
            self.push_notices(notices);
        }
        if notify {
            self.updates.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn push_notices(&self, notices: Vec<Notice>) {
        self.notices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(notices);
    }

    /// A toast for the game thread to show, after those waiting.
    pub fn notify(&self, notice: Notice) {
        self.push_notices(vec![notice]);
    }

    /// The toasts the game thread is to show, oldest first.
    #[must_use]
    pub fn take_notices(&self) -> Vec<Notice> {
        std::mem::take(&mut *self.notices.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// `forceUpdate`: done at once unless the updater runs.
    fn force_update(&self) -> Receiver<()> {
        let (done, finished) = mpsc::channel();
        let running = {
            let state = self.state();
            state.flags.on(Flag::Enabled) && !state.flags.on(Flag::Closed)
        };
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match worker.filter(|_| running) {
            Some(worker) => {
                if let Err(mpsc::SendError(Command::Force(done))) =
                    worker.send(Command::Force(done))
                {
                    melon_base::warn!("Failed to schedule forced Friends List update");
                    let _ = done.send(());
                }
            }
            None => {
                let _ = done.send(());
            }
        }
        finished
    }

    /// `runAction`: `action` on a thread of its own; a failure shows its toast, a
    /// success updates the list before the result comes.
    fn run_action(
        self: &Arc<Self>,
        action: impl FnOnce(&dyn FriendsApi) -> ResultCode + Send + 'static,
    ) -> PendingAction {
        self.run_action_then(action, |_, _| {})
    }

    /// [`Self::run_action`] with `after` run on the result before it is handed on
    /// (vanilla's `whenCompleteAsync` on the game thread).
    fn run_action_then(
        self: &Arc<Self>,
        action: impl FnOnce(&dyn FriendsApi) -> ResultCode + Send + 'static,
        after: impl FnOnce(&Arc<Self>, ResultCode) + Send + 'static,
    ) -> PendingAction {
        let (send, receive) = mpsc::channel();
        let friends = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("Friends action".into())
            .spawn(move || {
                let code = action(friends.api.as_ref());
                if code == ResultCode::Success {
                    let _ = friends.force_update().recv();
                } else if let Some(key) = failure_key(code) {
                    friends.push_notices(vec![Notice::Failure(key)]);
                }
                after(&friends, code);
                let _ = send.send(code);
            });
        if let Err(error) = spawned {
            melon_base::warn!("Friend action not started: {error}");
        }
        PendingAction(receive)
    }

    /// `sendFriendRequest`.
    pub fn send_friend_request(self: &Arc<Self>, name: String) -> PendingAction {
        self.run_action(move |api| api.send_friend_request(&name))
    }

    /// `removeFriend`.
    pub fn remove_friend(self: &Arc<Self>, id: Uuid) -> PendingAction {
        self.run_action(move |api| api.remove_friend(id))
    }

    /// `acceptIncomingFriendRequest`.
    pub fn accept_incoming_friend_request(self: &Arc<Self>, id: Uuid) -> PendingAction {
        self.run_action(move |api| api.accept_incoming_friend_request(id))
    }

    /// `declineIncomingFriendRequest`.
    pub fn decline_incoming_friend_request(self: &Arc<Self>, id: Uuid) -> PendingAction {
        self.run_action(move |api| api.decline_incoming_friend_request(id))
    }

    /// `revokeOutgoingFriendRequest`.
    pub fn revoke_outgoing_friend_request(self: &Arc<Self>, id: Uuid) -> PendingAction {
        self.run_action(move |api| api.revoke_outgoing_friend_request(id))
    }

    /// `OnlineOptionsScreen.applyFriendSettings`: `updateFriendSettings`, the
    /// settings taken over when it succeeded.
    pub fn apply_friend_settings(
        self: &Arc<Self>,
        friend_list: bool,
        invites: bool,
    ) -> PendingAction {
        self.run_action_then(
            move |api| api.update_friend_settings(friend_list, invites),
            move |friends, code| {
                if code == ResultCode::Success {
                    friends.set_friend_list_enabled(friend_list);
                    friends.set_allow_friend_requests(invites);
                }
            },
        )
    }

    /// `getFriends`.
    #[must_use]
    pub fn friends(&self) -> Vec<FriendDto> {
        self.state().data.friends.clone()
    }

    /// `getIncomingRequests`.
    #[must_use]
    pub fn incoming_requests(&self) -> Vec<FriendDto> {
        self.state().data.incoming_requests.clone()
    }

    /// `getOutgoingRequests`.
    #[must_use]
    pub fn outgoing_requests(&self) -> Vec<FriendDto> {
        self.state().data.outgoing_requests.clone()
    }

    /// `getFriendListState`.
    #[must_use]
    pub fn list_state(&self) -> ListState {
        self.state().list
    }

    /// `isFriend`.
    #[must_use]
    pub fn is_friend(&self, id: Uuid) -> bool {
        self.state()
            .data
            .friends
            .iter()
            .any(|friend| friend.profile_id == id)
    }

    /// `isFriendListEnabled`.
    #[must_use]
    pub fn friend_list_enabled(&self) -> bool {
        self.flag(Flag::ListEnabled)
    }

    /// `setFriendListEnabled`: the updater starts or stops with it.
    pub fn set_friend_list_enabled(self: &Arc<Self>, enabled: bool) {
        self.set_flag(Flag::ListEnabled, enabled);
        if enabled {
            self.start();
        } else {
            self.stop();
        }
    }

    /// `isAllowFriendRequests`.
    #[must_use]
    pub fn allow_friend_requests(&self) -> bool {
        self.flag(Flag::AllowRequests)
    }

    /// `setAllowFriendRequests`.
    pub fn set_allow_friend_requests(&self, allow: bool) {
        self.set_flag(Flag::AllowRequests, allow);
    }

    /// `Minecraft.allowChatOnlyWithFriend`.
    #[must_use]
    pub fn allow_chat_only_with_friend(&self) -> bool {
        self.flag(Flag::ChatFriendsOnly)
    }

    /// `Minecraft.isFriendOnlyRestricted`: chat from `id` is limited to friends;
    /// `own` is the connection's own profile, never restricted.
    #[must_use]
    pub fn friend_only_restricted(&self, id: Uuid, own: Option<Uuid>) -> bool {
        if !self.allow_chat_only_with_friend() || own == Some(id) {
            return false;
        }
        !self.friend_list_enabled() || !self.is_friend(id)
    }

    /// Bumped whenever vanilla notifies the list's update listeners.
    #[must_use]
    pub fn updates(&self) -> u64 {
        self.updates.load(Ordering::Relaxed)
    }

    /// The friends overlay is the screen (or no longer): the foreground interval.
    pub fn set_foreground(&self, foreground: bool) {
        self.set_flag(Flag::Foreground, foreground);
    }

    /// `isInGameAndToastsDisabled`: in a world with In-Game Notification off.
    pub fn set_toasts_blocked(&self, blocked: bool) {
        self.set_flag(Flag::ToastsBlocked, blocked);
    }

    /// `PresenceHandler.tryUpdatePresence`.
    pub fn try_update_presence(&self) {
        self.set_flag(Flag::PresenceWanted, true);
    }

    /// `PresenceHandler.getLatestPresence`.
    #[must_use]
    pub fn latest_presence(&self) -> PresenceResponse {
        self.state().presence.clone()
    }

    /// Bumped when a different presence came.
    #[must_use]
    pub fn presence_updates(&self) -> u64 {
        self.presence_updates.load(Ordering::Relaxed)
    }

    /// `isPresenceSharingDisabled`.
    fn presence_sharing_disabled(state: &State) -> bool {
        !state.flags.on(Flag::ListEnabled) || state.data.friends.is_empty()
    }

    /// `PresenceHandler.tick`, once a frame: posts `status` when due.
    pub fn tick_presence(self: &Arc<Self>, status: PresenceStatus) {
        {
            let mut state = self.state();
            if Self::presence_sharing_disabled(&state) {
                return;
            }
            let since = state.last_presence_post.elapsed();
            let wanted = state.flags.on(Flag::PresenceWanted);
            if !presence_due(wanted, since, self.api.presence_poll_interval()) {
                return;
            }
            state.flags.set(Flag::PresenceWanted, false);
            state.last_presence_post = Instant::now();
        }
        let friends = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("Friends presence".into())
            .spawn(move || {
                let presence = friends.api.presence(status);
                let mut state = friends.state();
                if state.presence != presence {
                    state.presence = presence;
                    friends.presence_updates.fetch_add(1, Ordering::Relaxed);
                }
            });
        if let Err(error) = spawned {
            melon_base::warn!("Failed to post presence {status:?}: {error}");
        }
    }

    /// `sendOfflinePresence`: the thread posting it, if sharing is on.
    pub fn send_offline_presence(self: &Arc<Self>) -> Option<std::thread::JoinHandle<()>> {
        if Self::presence_sharing_disabled(&self.state()) {
            return None;
        }
        let friends = Arc::clone(self);
        std::thread::Builder::new()
            .name("Friends presence".into())
            .spawn(move || {
                friends.api.presence(PresenceStatus::Offline);
            })
            .ok()
    }
}

/// The "Friends List" thread: a tick a second after the last, forced updates between.
fn run_worker(friends: &Weak<Friends>, commands: &Receiver<Command>) {
    let mut next_tick = Instant::now();
    loop {
        let command = commands.recv_timeout(next_tick.saturating_duration_since(Instant::now()));
        let Some(friends) = friends.upgrade() else {
            return;
        };
        match command {
            Ok(Command::Force(done)) => {
                friends.run_update();
                let _ = done.send(());
            }
            Ok(Command::Close) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                friends.background_tick();
                next_tick = Instant::now() + POLL_INTERVAL;
            }
        }
    }
}

/// The game's friends: not there, being set up, or set up.
enum Slot {
    /// No Microsoft account (vanilla's offline developer mode).
    Offline,
    /// The account's attributes are being fetched.
    Pending,
    Ready(Arc<Friends>),
}

static SLOT: Mutex<Slot> = Mutex::new(Slot::Offline);

fn slot() -> MutexGuard<'static, Slot> {
    SLOT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The game's friends, once the account's attributes are in.
#[must_use]
pub fn get() -> Option<Arc<Friends>> {
    match &*slot() {
        Slot::Ready(friends) => Some(Arc::clone(friends)),
        Slot::Offline | Slot::Pending => None,
    }
}

/// Whether the account's attributes are still being fetched.
#[must_use]
pub fn pending() -> bool {
    matches!(*slot(), Slot::Pending)
}

/// Makes the game's friends for the launcher's account in `account_dir`: the
/// session refreshed if due, the attributes fetched (`Minecraft.userProperties`),
/// then the list polled if it is on. Offline accounts and other sign-in
/// services have none.
pub fn start(account_dir: &Path) {
    if crate::Identity::stored(account_dir)
        .mojang_token()
        .is_none()
    {
        return;
    }
    *slot() = Slot::Pending;
    let account_dir = account_dir.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("Friends setup".into())
        .spawn(move || {
            let identity = crate::Identity::saved(&account_dir);
            let Some(token) = identity.mojang_token() else {
                *slot() = Slot::Offline;
                return;
            };
            let discovery = crate::services::discovery();
            let properties = UserApi::new(token, Arc::clone(&discovery))
                .fetch_properties()
                .unwrap_or_else(|error| {
                    melon_base::warn!("Failed to fetch user properties: {error}");
                    UserProperties::offline()
                });
            let profile = Profile {
                id: identity.uuid(),
                name: identity.username().to_owned(),
            };
            let api = Arc::new(FriendsService::new(token, discovery));
            let friends = Arc::new(Friends::new(api, &properties, profile));
            if friends.friend_list_enabled() {
                friends.start();
            }
            *slot() = Slot::Ready(friends);
        });
    if let Err(error) = spawned {
        melon_base::warn!("Friends not set up: {error}");
        *slot() = Slot::Offline;
    }
}

/// `Minecraft.close`'s part: the offline presence posted (waiting a little for
/// it), the updater closed.
pub fn shutdown() {
    let Some(friends) = get() else {
        return;
    };
    if let Some(post) = friends.send_offline_presence() {
        let deadline = Instant::now() + SHUTDOWN_WAIT;
        while !post.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    friends.close();
}

/// `Minecraft.allowChatOnlyWithFriend`: false without the account's attributes.
#[must_use]
pub fn allow_chat_only_with_friend() -> bool {
    get().is_some_and(|friends| friends.allow_chat_only_with_friend())
}

/// `PlayerSocialManager.isFriend`.
#[must_use]
pub fn is_friend(id: Uuid) -> bool {
    get().is_some_and(|friends| friends.is_friend(id))
}

/// `Minecraft.isFriendOnlyRestricted`: chat from `id` is hidden, the account
/// chatting with friends only; `own` is the connection's own profile.
#[must_use]
pub fn is_friend_only_restricted(id: Uuid, own: Option<Uuid>) -> bool {
    get().is_some_and(|friends| friends.friend_only_restricted(id, own))
}

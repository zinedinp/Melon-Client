//! The friends rules against a fake service: no request leaves the machine.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use melon_services::{
    FriendData, FriendDto, FriendUpdateType, PresenceResponse, PresenceStatus, PresenceStatusDto,
    ResultCode, UserFlags, UserProperties,
};
use melon_settings::options::PresenceSharing;
use uuid::Uuid;

use super::list::{
    BACKGROUND_INTERVAL_MULTIPLIER, FOREGROUND_INTERVAL, Known, detect_changes, update_due,
    update_interval,
};
use super::presence::presence_due;
use super::*;

/// A scripted `FriendsService`: lists in turn (the last one repeats), counted calls.
#[derive(Default)]
struct FakeApi {
    lists: Mutex<VecDeque<(ResultCode, FriendData)>>,
    action: Mutex<Option<ResultCode>>,
    list_calls: AtomicUsize,
    presence_posts: Mutex<Vec<PresenceStatus>>,
}

impl FakeApi {
    fn with_lists(lists: impl IntoIterator<Item = (ResultCode, FriendData)>) -> Arc<Self> {
        Arc::new(Self {
            lists: Mutex::new(lists.into_iter().collect()),
            ..Self::default()
        })
    }

    fn action_result(&self) -> ResultCode {
        self.action.lock().unwrap().unwrap_or(ResultCode::Success)
    }
}

impl FriendsApi for FakeApi {
    fn friend_data(&self) -> (ResultCode, FriendData) {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        let mut lists = self.lists.lock().unwrap();
        if lists.len() > 1 {
            lists.pop_front().unwrap()
        } else {
            lists
                .front()
                .cloned()
                .unwrap_or((ResultCode::Success, FriendData::default()))
        }
    }

    fn friends_poll_interval(&self) -> Option<Duration> {
        None
    }

    fn presence_poll_interval(&self) -> Option<Duration> {
        None
    }

    fn presence(&self, status: PresenceStatus) -> PresenceResponse {
        self.presence_posts.lock().unwrap().push(status);
        PresenceResponse::default()
    }

    fn send_friend_request(&self, _name: &str) -> ResultCode {
        self.action_result()
    }

    fn send_friend_request_to(&self, _id: Uuid) -> ResultCode {
        self.action_result()
    }

    fn remove_friend(&self, _id: Uuid) -> ResultCode {
        self.action_result()
    }

    fn accept_incoming_friend_request(&self, _id: Uuid) -> ResultCode {
        self.action_result()
    }

    fn decline_incoming_friend_request(&self, _id: Uuid) -> ResultCode {
        self.action_result()
    }

    fn revoke_outgoing_friend_request(&self, _id: Uuid) -> ResultCode {
        self.action_result()
    }

    fn update_friend_settings(&self, _friend_list: bool, _invites: bool) -> ResultCode {
        self.action_result()
    }
}

fn dto(n: u128, name: &str) -> FriendDto {
    FriendDto {
        profile_id: Uuid::from_u128(n),
        name: name.to_owned(),
    }
}

fn data(friends: &[&FriendDto], incoming: &[&FriendDto], outgoing: &[&FriendDto]) -> FriendData {
    let owned = |list: &[&FriendDto]| list.iter().map(|&dto| dto.clone()).collect();
    FriendData {
        friends: owned(friends),
        incoming_requests: owned(incoming),
        outgoing_requests: owned(outgoing),
    }
}

fn properties(flags: UserFlags) -> UserProperties {
    UserProperties {
        flags,
        ..UserProperties::default()
    }
}

fn friends(api: Arc<FakeApi>, flags: UserFlags) -> Arc<Friends> {
    Arc::new(Friends::new(
        api,
        &properties(flags),
        Profile {
            id: Uuid::from_u128(1),
            name: "Me".into(),
        },
    ))
}

fn toast(kind: FriendToastKind, dto: &FriendDto, face: bool) -> Notice {
    Notice::Toast {
        kind,
        name: dto.name.clone(),
        face: face.then_some(dto.profile_id),
    }
}

#[test]
fn result_codes_map_to_vanillas_states() {
    use ListState as S;
    use ResultCode as R;
    for (code, state) in [
        (R::Success, S::Success),
        (R::TemporaryUnavailable, S::TemporaryUnavailable),
        (R::Forbidden, S::TemporaryUnavailable),
        (R::ServiceNotAvailable, S::TemporaryUnavailable),
        (R::TooManyRequests, S::TemporaryUnavailable),
        (R::ConnectionIssue, S::ConnectionIssue),
        (R::UpgradeNeeded, S::UpgradeNeeded),
        (R::UnknownProfile, S::UserMayLackActiveProfile),
        (R::Unauthorized, S::Unauthorized),
        (R::GenericError, S::GenericError),
        (R::Error, S::GenericError),
    ] {
        assert_eq!(ListState::from_result(code), state, "{code:?}");
    }
    assert_eq!(ListState::default(), S::Loading);
    assert_eq!(S::Loading.error_key(), None);
    assert_eq!(S::Success.error_key(), None);
    assert_eq!(
        S::Unauthorized.error_key(),
        Some("gui.friends.error.unauthorized")
    );
}

#[test]
fn failed_actions_toast_like_vanilla() {
    assert_eq!(
        failure_key(ResultCode::TooManyRequests),
        Some("gui.friends.error.rateLimited.message")
    );
    assert_eq!(
        failure_key(ResultCode::Error),
        Some("gui.friends.error.failed.message")
    );
    assert_eq!(failure_key(ResultCode::Success), None);
    assert_eq!(failure_key(ResultCode::ConnectionIssue), None);
}

#[test]
fn first_list_counts_as_change_without_toasts() {
    let mut known = Known::default();
    let mut out = Vec::new();
    let list = data(&[&dto(2, "A")], &[&dto(3, "B")], &[]);
    assert!(detect_changes(
        &mut known,
        &list,
        ListState::Loading,
        true,
        &mut out
    ));
    assert_eq!(out, []);
    assert!(!detect_changes(
        &mut known,
        &list,
        ListState::Success,
        true,
        &mut out
    ));
    assert_eq!(out, []);
}

#[test]
fn changes_pick_vanillas_toasts() {
    let [ann, ben, cat, dan, eve] = [2, 3, 4, 5, 6].map(|n| dto(n, &format!("P{n}")));
    let mut known = Known::default();
    let mut out = Vec::new();
    let first = data(&[], &[&ben], &[&ann]);
    detect_changes(&mut known, &first, ListState::Loading, true, &mut out);
    // Ann accepted ours, we accepted Ben, Cat is new, Dan asks us, we asked Eve.
    let next = data(&[&ann, &ben, &cat], &[&dan], &[&eve]);
    assert!(detect_changes(
        &mut known,
        &next,
        ListState::Success,
        true,
        &mut out
    ));
    assert_eq!(
        out,
        [
            toast(FriendToastKind::RequestAccepted, &ann, true),
            toast(FriendToastKind::RequestAccepted, &ben, true),
            toast(FriendToastKind::FriendAdded, &cat, true),
            toast(FriendToastKind::RequestReceived, &dan, true),
            toast(FriendToastKind::RequestSent, &eve, false),
        ]
    );
}

#[test]
fn requests_of_friends_and_blocked_toasts_stay_quiet() {
    let a = dto(2, "A");
    let mut known = Known::default();
    let mut out = Vec::new();
    detect_changes(
        &mut known,
        &data(&[&a], &[], &[]),
        ListState::Loading,
        true,
        &mut out,
    );
    // A request from someone already a friend shows nothing.
    assert!(detect_changes(
        &mut known,
        &data(&[&a], &[&a], &[&a]),
        ListState::Success,
        true,
        &mut out
    ));
    assert_eq!(out, []);
    // In a world with In-Game Notification off: a change, no toast.
    let b = dto(3, "B");
    assert!(detect_changes(
        &mut known,
        &data(&[&a, &b], &[], &[]),
        ListState::Success,
        false,
        &mut out
    ));
    assert_eq!(out, []);
}

#[test]
fn intervals_follow_the_overlay_and_the_service() {
    assert_eq!(update_interval(None, true), FOREGROUND_INTERVAL);
    assert_eq!(
        update_interval(None, false),
        FOREGROUND_INTERVAL * BACKGROUND_INTERVAL_MULTIPLIER
    );
    let service = Duration::from_secs(30);
    assert_eq!(update_interval(Some(service), true), service);
    assert_eq!(update_interval(Some(service), false), service * 5);
    assert!(update_due(None, FOREGROUND_INTERVAL));
    assert!(!update_due(
        Some(Duration::from_secs(59)),
        FOREGROUND_INTERVAL
    ));
    assert!(update_due(
        Some(Duration::from_secs(60)),
        FOREGROUND_INTERVAL
    ));
}

#[test]
fn presence_status_follows_sharing() {
    use PresenceStatus as P;
    use Whereabouts as W;
    for at in [W::Menus, W::Singleplayer, W::Lan, W::Server, W::Realms] {
        assert_eq!(public_status(PresenceSharing::None, at), P::Offline);
        assert_eq!(public_status(PresenceSharing::Limited, at), P::Online);
    }
    for (at, status) in [
        (W::Menus, P::Online),
        (W::Singleplayer, P::PlayingOffline),
        (W::Lan, P::PlayingHostedServer),
        (W::Server, P::PlayingServer),
        (W::Realms, P::PlayingRealms),
    ] {
        assert_eq!(public_status(PresenceSharing::All, at), status);
    }
}

#[test]
fn presence_posts_on_a_change_or_when_the_poll_is_due() {
    let second = Duration::from_secs(1);
    // Never posted: at once.
    assert!(presence_due(None, false, None));
    // Five seconds at least between posts, even when it changed.
    assert!(!presence_due(Some(second * 4), true, None));
    assert!(presence_due(Some(second * 5), true, None));
    // Unchanged: the service's interval, five minutes without one.
    assert!(!presence_due(Some(second * 299), false, None));
    assert!(presence_due(Some(second * 300), false, None));
    let service = Some(second * 30);
    assert!(!presence_due(Some(second * 29), false, service));
    assert!(presence_due(Some(second * 30), false, service));
}

#[test]
fn presence_ticks_post_only_what_changed() {
    let api = FakeApi::with_lists([(ResultCode::Success, data(&[&dto(2, "A")], &[], &[]))]);
    let friends = friends(Arc::clone(&api), UserFlags::FRIENDS_ENABLED);
    // Sharing is off without friends; the status is still what the overlay shows.
    friends.tick_presence(PresenceStatus::Online);
    assert_eq!(friends.public_presence(), PresenceStatus::Online);
    friends.run_update();
    friends.tick_presence(PresenceStatus::Online);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while api.presence_posts.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "not posted");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Too soon for another, changed or not.
    friends.tick_presence(PresenceStatus::PlayingServer);
    friends.tick_presence(PresenceStatus::Online);
    assert_eq!(
        *api.presence_posts.lock().unwrap(),
        [PresenceStatus::Online]
    );
}

#[test]
fn signaled_presence_replaces_only_older_news() {
    let api = FakeApi::with_lists([]);
    let friends = friends(api, UserFlags::FRIENDS_ENABLED);
    let at = |secs| Some(std::time::UNIX_EPOCH + Duration::from_secs(secs));
    let status = |status, last_updated| PresenceStatusDto {
        profile_id: Uuid::from_u128(2),
        pmid: None,
        status: Some(status),
        last_updated,
    };
    friends.update_presence_with(status(PresenceStatus::Online, at(10)));
    assert_eq!(friends.presence_updates(), 1);
    friends.update_presence_with(status(PresenceStatus::PlayingServer, at(5)));
    assert_eq!(friends.presence_updates(), 1);
    friends.update_presence_with(status(PresenceStatus::PlayingServer, at(20)));
    assert_eq!(friends.presence_updates(), 2);
    assert_eq!(
        friends.latest_presence().presence,
        [status(PresenceStatus::PlayingServer, at(20))]
    );
}

#[test]
fn signaled_friend_updates_change_the_lists() {
    let (a, b) = (dto(2, "A"), dto(3, "B"));
    let start = data(&[&a], &[], &[&b]);
    let add = updated_data(&start, FriendUpdateType::Add, b.clone());
    assert_eq!(add, data(&[&a], &[&b], &[&b]));
    assert_eq!(
        updated_data(&start, FriendUpdateType::Add, a.clone()),
        start
    );
    assert_eq!(
        updated_data(&start, FriendUpdateType::Accept, b.clone()),
        data(&[&a, &b], &[], &[])
    );
    assert_eq!(
        updated_data(&start, FriendUpdateType::Reject, b.clone()),
        data(&[&a], &[], &[])
    );
    assert_eq!(
        updated_data(&add, FriendUpdateType::Remove, b.clone()),
        data(&[&a], &[], &[])
    );
}

#[test]
fn signaled_friend_updates_wait_for_a_loaded_list() {
    let (a, b) = (dto(2, "A"), dto(3, "B"));
    let api = FakeApi::with_lists([(ResultCode::Success, data(&[&a], &[], &[&b]))]);
    let friends = friends(Arc::clone(&api), UserFlags::FRIENDS_ENABLED);
    friends.apply_friend_update(FriendUpdateType::Accept, b.clone());
    assert!(friends.friends().is_empty());
    friends.start();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while friends.list_state() != ListState::Success {
        assert!(std::time::Instant::now() < deadline, "no first update");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(friends.friend_state(b.profile_id), FriendState::RequestSent);
    let updates = friends.updates();
    friends.apply_friend_update(FriendUpdateType::Accept, b.clone());
    assert_eq!(friends.friends(), [a.clone(), b.clone()]);
    assert_eq!(friends.friend_state(b.profile_id), FriendState::Friends);
    assert!(friends.updates() > updates);
    assert_eq!(
        friends.take_notices(),
        [toast(FriendToastKind::RequestAccepted, &b, true)]
    );
    friends.close();
}

#[test]
fn presence_sorts_hosting_first() {
    let mut statuses = [
        None,
        Some(PresenceStatus::Online),
        Some(PresenceStatus::PlayingServer),
        Some(PresenceStatus::PlayingHostedServer),
    ];
    statuses.sort_by_key(|status| sort_order(*status));
    assert_eq!(
        statuses,
        [
            Some(PresenceStatus::PlayingHostedServer),
            Some(PresenceStatus::PlayingServer),
            Some(PresenceStatus::Online),
            None,
        ]
    );
    assert_eq!(status_key(Some(PresenceStatus::Offline)), None);
}

#[test]
fn successful_action_updates_the_list_before_answering() {
    let a = dto(2, "A");
    let api = FakeApi::with_lists([
        (ResultCode::Success, data(&[], &[], &[])),
        (ResultCode::Success, data(&[], &[], &[&a])),
    ]);
    let friends = friends(Arc::clone(&api), UserFlags::FRIENDS_ENABLED);
    friends.start();
    // The first background tick polls at once.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while friends.list_state() != ListState::Success {
        assert!(std::time::Instant::now() < deadline, "no first update");
        std::thread::sleep(Duration::from_millis(5));
    }
    let updates = friends.updates();
    let calls = api.list_calls.load(Ordering::SeqCst);
    let code = friends.send_friend_request("A".into()).wait();
    assert_eq!(code, Some(ResultCode::Success));
    assert_eq!(api.list_calls.load(Ordering::SeqCst), calls + 1);
    assert_eq!(friends.outgoing_requests(), std::slice::from_ref(&a));
    assert!(friends.updates() > updates);
    assert_eq!(
        friends.take_notices(),
        [toast(FriendToastKind::RequestSent, &a, false)]
    );
    friends.close();
}

#[test]
fn failed_action_toasts_and_skips_the_update() {
    let api = FakeApi::with_lists([]);
    *api.action.lock().unwrap() = Some(ResultCode::TooManyRequests);
    let friends = friends(Arc::clone(&api), UserFlags::FRIENDS_ENABLED);
    let code = friends.remove_friend(Uuid::from_u128(2)).wait();
    assert_eq!(code, Some(ResultCode::TooManyRequests));
    assert_eq!(api.list_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        friends.take_notices(),
        [Notice::Failure("gui.friends.error.rateLimited.message")]
    );
}

#[test]
fn stopped_updater_answers_actions_at_once() {
    let api = FakeApi::with_lists([]);
    let friends = friends(Arc::clone(&api), UserFlags::empty());
    assert!(!friends.friend_list_enabled());
    let code = friends
        .accept_incoming_friend_request(Uuid::from_u128(2))
        .wait();
    assert_eq!(code, Some(ResultCode::Success));
    assert_eq!(api.list_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn friend_settings_change_only_when_the_service_agrees() {
    let api = FakeApi::with_lists([]);
    let friends = friends(Arc::clone(&api), UserFlags::empty());
    *api.action.lock().unwrap() = Some(ResultCode::ServiceNotAvailable);
    let code = friends.apply_friend_settings(true, true).wait();
    assert_eq!(code, Some(ResultCode::ServiceNotAvailable));
    assert!(!friends.friend_list_enabled());
    assert!(!friends.allow_friend_requests());

    *api.action.lock().unwrap() = None;
    let code = friends.apply_friend_settings(true, true).wait();
    assert_eq!(code, Some(ResultCode::Success));
    assert!(friends.friend_list_enabled());
    assert!(friends.allow_friend_requests());
    friends.close();
}

#[test]
fn chat_restriction_follows_the_friend_list() {
    let a = dto(2, "A");
    let api = FakeApi::with_lists([(ResultCode::Success, data(&[&a], &[], &[]))]);
    let me = Uuid::from_u128(1);
    let stranger = Uuid::from_u128(9);

    let open = friends(Arc::clone(&api), UserFlags::FRIENDS_ENABLED);
    assert!(!open.friend_only_restricted(stranger, Some(me)));

    let only = friends(
        Arc::clone(&api),
        UserFlags::FRIENDS_ENABLED | UserFlags::CHAT_FRIENDS_ONLY,
    );
    only.run_update();
    assert!(only.is_friend(a.profile_id));
    assert!(!only.friend_only_restricted(a.profile_id, Some(me)));
    assert!(!only.friend_only_restricted(me, Some(me)));
    assert!(only.friend_only_restricted(stranger, Some(me)));
    only.set_friend_list_enabled(false);
    assert!(only.friend_only_restricted(a.profile_id, Some(me)));
}

#[test]
fn presence_needs_friends_and_posts_offline_on_quit() {
    let api = FakeApi::with_lists([(ResultCode::Success, data(&[&dto(2, "A")], &[], &[]))]);
    let friends = friends(Arc::clone(&api), UserFlags::FRIENDS_ENABLED);
    assert!(friends.send_offline_presence().is_none());
    friends.run_update();
    friends
        .send_offline_presence()
        .expect("posted")
        .join()
        .unwrap();
    assert_eq!(
        *api.presence_posts.lock().unwrap(),
        [PresenceStatus::Offline]
    );
}

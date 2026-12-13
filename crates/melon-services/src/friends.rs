//! `MinecraftServicesFriendsService`: the friend list, friend requests, presence.

use crate::client::MinecraftClient;
use crate::discovery::{Discovery, Service};
use crate::error::{ClientError, ErrorType};
use crate::json::{lenient, nullable};
use crate::user::{FriendsPreferences, ToggleValue, UserAttributesRequest, UserAttributesResponse};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

/// `FriendsService.ResultCode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResultCode {
    /// `SUCCESS`.
    Success,
    /// `ERROR`.
    Error,
    /// `SERVICE_NOT_AVAILABLE`.
    ServiceNotAvailable,
    /// `TOO_MANY_REQUESTS`.
    TooManyRequests,
    /// `FORBIDDEN`.
    Forbidden,
    /// `UPGRADE_NEEDED`; authlib never returns it.
    UpgradeNeeded,
    /// `CONNECTION_ISSUE`; authlib never returns it.
    ConnectionIssue,
    /// `TEMPORARY_UNAVAILABLE`; authlib never returns it.
    TemporaryUnavailable,
    /// `UNKNOWN_PROFILE`.
    UnknownProfile,
    /// `UNAUTHORIZED`.
    Unauthorized,
    /// `GENERIC_ERROR`; authlib never returns it.
    GenericError,
}

impl ResultCode {
    /// `MinecraftServicesFriendsService.handleHttpError`.
    #[must_use]
    pub fn from_http_status(status: u16) -> Self {
        match status {
            429 => Self::TooManyRequests,
            500.. => Self::ServiceNotAvailable,
            403 => Self::Forbidden,
            400 => Self::UnknownProfile,
            401 => Self::Unauthorized,
            _ => Self::Error,
        }
    }

    /// The `putFriendAction` / `updateFriendSettings` mapping of any client error.
    #[must_use]
    pub fn from_client_error(error: &ClientError) -> Self {
        match error {
            ClientError::Http(http) => Self::from_http_status(http.status),
            other if other.kind() == ErrorType::ServiceUnavailable => Self::ServiceNotAvailable,
            _ => Self::Error,
        }
    }
}

/// `FriendDto`: a friend or a friend request's other side.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendDto {
    /// `profileId`.
    #[serde(deserialize_with = "crate::json::uuid_undashed::deserialize")]
    pub profile_id: Uuid,
    /// `name`.
    #[serde(default, deserialize_with = "nullable")]
    pub name: String,
}

/// `FriendData`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FriendData {
    /// `friends`.
    pub friends: Vec<FriendDto>,
    /// `incomingRequests`.
    pub incoming_requests: Vec<FriendDto>,
    /// `outgoingRequests`.
    pub outgoing_requests: Vec<FriendDto>,
}

/// `FriendsListResponse`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FriendsListResponse {
    #[serde(default, deserialize_with = "nullable")]
    friends: Vec<FriendDto>,
    #[serde(default, deserialize_with = "nullable")]
    incoming_requests: Vec<FriendDto>,
    #[serde(default, deserialize_with = "nullable")]
    outgoing_requests: Vec<FriendDto>,
}

impl From<FriendsListResponse> for FriendData {
    fn from(response: FriendsListResponse) -> Self {
        Self {
            friends: response.friends,
            incoming_requests: response.incoming_requests,
            outgoing_requests: response.outgoing_requests,
        }
    }
}

/// `UpdateType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UpdateType {
    /// `ADD`.
    Add,
    /// `REMOVE`.
    Remove,
}

/// `FriendActionRequest`: the `updateFriends` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendActionRequest {
    /// `name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `profileId`.
    #[serde(
        serialize_with = "crate::json::uuid_undashed::serialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub profile_id: Option<Uuid>,
    /// `updateType`.
    pub update_type: UpdateType,
}

impl FriendActionRequest {
    /// `byId`.
    #[must_use]
    pub fn by_id(id: Uuid, update_type: UpdateType) -> Self {
        Self {
            name: None,
            profile_id: Some(id),
            update_type,
        }
    }

    /// `byName`.
    #[must_use]
    pub fn by_name(name: impl Into<String>, update_type: UpdateType) -> Self {
        Self {
            name: Some(name.into()),
            profile_id: None,
            update_type,
        }
    }
}

/// `FriendUpdateType`: what a signaling `FriendsUpdated` push says happened.
///
/// Not [`UpdateType`], which is what a friend action request asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FriendUpdateType {
    /// `ADD`.
    Add,
    /// `REMOVE`.
    Remove,
    /// `ACCEPT`.
    Accept,
    /// `REJECT`.
    Reject,
}

/// `FriendUpdate`: a friend list change pushed over signaling.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FriendUpdate {
    /// `friendDto`.
    pub friend: FriendDto,
    /// `updateType`.
    pub update_type: FriendUpdateType,
}

/// `PresenceStatus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PresenceStatus {
    /// `ONLINE`.
    Online,
    /// `PLAYING_OFFLINE`: singleplayer.
    PlayingOffline,
    /// `PLAYING_REALMS`.
    PlayingRealms,
    /// `PLAYING_SERVER`.
    PlayingServer,
    /// `PLAYING_HOSTED_SERVER`: a world opened to LAN.
    PlayingHostedServer,
    /// `OFFLINE`.
    Offline,
}

/// `PresenceRequest`: the `updatePresence` body.
#[derive(Serialize)]
struct PresenceRequest {
    status: PresenceStatus,
}

/// `PresenceStatusDto`: a friend's presence.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceStatusDto {
    /// `profileId`.
    #[serde(deserialize_with = "crate::json::uuid_undashed::deserialize")]
    pub profile_id: Uuid,
    /// `pmid`.
    #[serde(
        default,
        deserialize_with = "crate::json::uuid_undashed::deserialize_option"
    )]
    pub pmid: Option<Uuid>,
    /// `status`; `None` when missing or unknown.
    #[serde(default, deserialize_with = "lenient")]
    pub status: Option<PresenceStatus>,
    /// `lastUpdated`.
    #[serde(default, deserialize_with = "crate::json::instant::deserialize_option")]
    pub last_updated: Option<SystemTime>,
}

/// `PresenceResponse`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct PresenceResponse {
    /// `presence`.
    #[serde(default, deserialize_with = "nullable")]
    pub presence: Vec<PresenceStatusDto>,
}

/// What the service remembers between calls.
#[derive(Default)]
struct FriendsState {
    friends_etag: Option<String>,
    friends_cache: FriendData,
    presence_etag: Option<String>,
    presence_cache: PresenceResponse,
    friends_poll_interval: Option<Duration>,
    presence_poll_interval: Option<Duration>,
    request_cooldown: Option<Instant>,
}

impl FriendsState {
    fn can_make_request(&self, now: Instant) -> bool {
        self.request_cooldown.is_none_or(|cooldown| now > cooldown)
    }
}

/// `MinecraftServicesFriendsService`; share it between threads (`&self` methods, blocking).
pub struct FriendsService {
    client: MinecraftClient,
    discovery: Arc<Discovery>,
    state: Mutex<FriendsState>,
    /// Held while a `getFriendData` request runs (`requestPending`).
    request_pending: Mutex<()>,
}

impl std::fmt::Debug for FriendsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FriendsService")
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

impl FriendsService {
    /// `REQUEST_COOLDOWN_SECONDS`.
    pub const REQUEST_COOLDOWN: Duration = Duration::from_secs(10);

    /// `MinecraftServicesDiscoveryService.createFriendsService`.
    #[must_use]
    pub fn new(access_token: impl Into<String>, discovery: Arc<Discovery>) -> Self {
        Self {
            client: MinecraftClient::new(access_token),
            discovery,
            state: Mutex::new(FriendsState::default()),
            request_pending: Mutex::new(()),
        }
    }

    fn state(&self) -> MutexGuard<'_, FriendsState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `getFriendsPollInterval`: the last `Retry-After` of `getFriends`.
    #[must_use]
    pub fn friends_poll_interval(&self) -> Option<Duration> {
        self.state().friends_poll_interval
    }

    /// `getPresencePollInterval`: the last `Retry-After` of `updatePresence`.
    #[must_use]
    pub fn presence_poll_interval(&self) -> Option<Duration> {
        self.state().presence_poll_interval
    }

    /// The last friend data received.
    #[must_use]
    pub fn cached_friend_data(&self) -> FriendData {
        self.state().friends_cache.clone()
    }

    /// `getFriendData` (GET `player/getFriends`, `ETag`, 10 s cooldown); the data is the cache on any failure.
    pub fn friend_data(&self) -> (ResultCode, FriendData) {
        let pending = match self.request_pending.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        };
        let Some(_pending) = pending else {
            drop(
                self.request_pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            );
            return (ResultCode::Success, self.cached_friend_data());
        };
        let now = Instant::now();
        {
            let mut state = self.state();
            if !state.can_make_request(now) {
                return (ResultCode::Success, state.friends_cache.clone());
            }
            state.request_cooldown = Some(now + Self::REQUEST_COOLDOWN);
        }
        self.request_friend_data()
    }

    /// `requestFriendData`.
    fn request_friend_data(&self) -> (ResultCode, FriendData) {
        let etag = self.state().friends_etag.clone();
        let result = self
            .discovery
            .url(Service::Player, "getFriends")
            .and_then(|url| {
                self.client
                    .get_with_etag::<FriendsListResponse>(url, etag.as_deref())
            });
        let mut state = self.state();
        let code = match result {
            Ok(response) => {
                if let Some(retry_after) = response.retry_after {
                    state.friends_poll_interval = Some(retry_after);
                }
                if let Some(body) = response.body {
                    state.friends_cache = body.into();
                    state.friends_etag = response.etag;
                }
                ResultCode::Success
            }
            Err(ClientError::Http(error)) => ResultCode::from_http_status(error.status),
            Err(_) => ResultCode::Error,
        };
        (code, state.friends_cache.clone())
    }

    /// `removeFriend`.
    pub fn remove_friend(&self, id: Uuid) -> ResultCode {
        self.put_friend_action(&FriendActionRequest::by_id(id, UpdateType::Remove))
    }

    /// `acceptIncomingFriendRequest`.
    pub fn accept_incoming_friend_request(&self, id: Uuid) -> ResultCode {
        self.put_friend_action(&FriendActionRequest::by_id(id, UpdateType::Add))
    }

    /// `declineIncomingFriendRequest`.
    pub fn decline_incoming_friend_request(&self, id: Uuid) -> ResultCode {
        self.put_friend_action(&FriendActionRequest::by_id(id, UpdateType::Remove))
    }

    /// `sendFriendRequest(String)`.
    pub fn send_friend_request_by_name(&self, name: &str) -> ResultCode {
        self.put_friend_action(&FriendActionRequest::by_name(name, UpdateType::Add))
    }

    /// `sendFriendRequest(UUID)`.
    pub fn send_friend_request(&self, id: Uuid) -> ResultCode {
        self.put_friend_action(&FriendActionRequest::by_id(id, UpdateType::Add))
    }

    /// `revokeOutgoingFriendRequest`.
    pub fn revoke_outgoing_friend_request(&self, id: Uuid) -> ResultCode {
        self.put_friend_action(&FriendActionRequest::by_id(id, UpdateType::Remove))
    }

    /// `putFriendAction` (PUT `player/updateFriends`): an answer replaces the cache and restarts the cooldown.
    fn put_friend_action(&self, request: &FriendActionRequest) -> ResultCode {
        let result = self
            .discovery
            .url(Service::Player, "updateFriends")
            .and_then(|url| self.client.put::<_, FriendsListResponse>(url, request));
        match result {
            Ok(Some(body)) => {
                let mut state = self.state();
                state.request_cooldown = Some(Instant::now() + Self::REQUEST_COOLDOWN);
                state.friends_etag = None;
                state.friends_cache = body.into();
                ResultCode::Success
            }
            Ok(None) => ResultCode::Success,
            Err(error) => ResultCode::from_client_error(&error),
        }
    }

    /// `updateFriendSettings` (POST `player/updateAttributes` with `friendsPreferences`).
    pub fn update_friend_settings(
        &self,
        enable_friend_list: bool,
        enable_friend_invites: bool,
    ) -> ResultCode {
        let request = UserAttributesRequest {
            profanity_filter_preferences: None,
            friends_preferences: Some(FriendsPreferences {
                friends: ToggleValue::from_bool(enable_friend_list),
                accept_invites: ToggleValue::from_bool(enable_friend_invites),
            }),
        };
        let result = self
            .discovery
            .url(Service::Player, "updateAttributes")
            .and_then(|url| self.client.post::<_, UserAttributesResponse>(url, &request));
        match result {
            Ok(_) => ResultCode::Success,
            Err(error) => ResultCode::from_client_error(&error),
        }
    }

    /// `presence` (POST `player/updatePresence` with the `ETag`): friends' presence, the cache on failure.
    pub fn presence(&self, status: PresenceStatus) -> PresenceResponse {
        let etag = self.state().presence_etag.clone();
        let result = self
            .discovery
            .url(Service::Player, "updatePresence")
            .and_then(|url| {
                self.client.post_with_etag::<_, PresenceResponse>(
                    url,
                    &PresenceRequest { status },
                    etag.as_deref(),
                )
            });
        let mut state = self.state();
        if let Ok(response) = result {
            if let Some(retry_after) = response.retry_after {
                state.presence_poll_interval = Some(retry_after);
            }
            state.presence_etag = response.etag;
            if let Some(body) = response.body {
                state.presence_cache = body;
            }
        }
        state.presence_cache.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::HttpError;
    use std::time::UNIX_EPOCH;

    #[test]
    fn http_status_mapping() {
        assert_eq!(
            ResultCode::from_http_status(429),
            ResultCode::TooManyRequests
        );
        assert_eq!(
            ResultCode::from_http_status(500),
            ResultCode::ServiceNotAvailable
        );
        assert_eq!(
            ResultCode::from_http_status(503),
            ResultCode::ServiceNotAvailable
        );
        assert_eq!(ResultCode::from_http_status(403), ResultCode::Forbidden);
        assert_eq!(
            ResultCode::from_http_status(400),
            ResultCode::UnknownProfile
        );
        assert_eq!(ResultCode::from_http_status(401), ResultCode::Unauthorized);
        assert_eq!(ResultCode::from_http_status(404), ResultCode::Error);
        assert_eq!(ResultCode::from_http_status(426), ResultCode::Error);
        assert_eq!(
            ResultCode::from_client_error(&ClientError::ServiceUnavailable(String::new())),
            ResultCode::ServiceNotAvailable
        );
        assert_eq!(
            ResultCode::from_client_error(&ClientError::Json(String::new())),
            ResultCode::Error
        );
        assert_eq!(
            ResultCode::from_client_error(&ClientError::Http(Box::new(HttpError {
                status: 403,
                response: None,
                retry_after: None,
            }))),
            ResultCode::Forbidden
        );
    }

    #[test]
    fn friend_list_response() {
        let response: FriendsListResponse = serde_json::from_str(
            r#"{
              "friends": [{"profileId": "069a79f444e94726a5befca90e38aaf5", "name": "Notch"}],
              "incomingRequests": [{"profileId": "853c80ef-3c37-49fd-aa49-938b674adae6", "name": "jeb_"}],
              "outgoingRequests": null
            }"#,
        )
        .unwrap();
        let data = FriendData::from(response);
        assert_eq!(data.friends.len(), 1);
        assert_eq!(data.friends[0].name, "Notch");
        assert_eq!(
            data.incoming_requests[0].profile_id,
            Uuid::parse_str("853c80ef3c3749fdaa49938b674adae6").unwrap()
        );
        assert_eq!(data.outgoing_requests, Vec::new());
    }

    #[test]
    fn friend_action_request_shape() {
        let id = Uuid::parse_str("853c80ef-3c37-49fd-aa49-938b674adae6").unwrap();
        assert_eq!(
            serde_json::to_string(&FriendActionRequest::by_id(id, UpdateType::Remove)).unwrap(),
            r#"{"profileId":"853c80ef3c3749fdaa49938b674adae6","updateType":"REMOVE"}"#
        );
        assert_eq!(
            serde_json::to_string(&FriendActionRequest::by_name("jeb_", UpdateType::Add)).unwrap(),
            r#"{"name":"jeb_","updateType":"ADD"}"#
        );
    }

    #[test]
    fn presence_shapes() {
        assert_eq!(
            serde_json::to_string(&PresenceRequest {
                status: PresenceStatus::PlayingHostedServer
            })
            .unwrap(),
            r#"{"status":"PLAYING_HOSTED_SERVER"}"#
        );
        let response: PresenceResponse = serde_json::from_str(
            r#"{"presence":[
              {"profileId":"069a79f444e94726a5befca90e38aaf5","pmid":"853c80ef3c3749fdaa49938b674adae6","status":"PLAYING_REALMS","lastUpdated":"2026-12-07T10:00:00Z"},
              {"profileId":"853c80ef3c3749fdaa49938b674adae6","status":"DANCING"}
            ]}"#,
        )
        .unwrap();
        let first = &response.presence[0];
        assert_eq!(first.status, Some(PresenceStatus::PlayingRealms));
        assert_eq!(
            first.pmid,
            Some(Uuid::parse_str("853c80ef3c3749fdaa49938b674adae6").unwrap())
        );
        assert_eq!(
            first.last_updated,
            Some(UNIX_EPOCH + Duration::new(1_796_637_600, 0))
        );
        assert_eq!(response.presence[1].status, None);
        assert_eq!(response.presence[1].last_updated, None);
        let empty: PresenceResponse = serde_json::from_str(r#"{"presence":null}"#).unwrap();
        assert_eq!(empty, PresenceResponse::default());
    }

    #[test]
    fn offline_discovery_fails_without_network() {
        let service = FriendsService::new("token", Arc::new(Discovery::offline()));
        assert_eq!(
            service.friend_data(),
            (ResultCode::Error, FriendData::default())
        );
        // Within the cooldown the cache comes back as success.
        assert_eq!(
            service.friend_data(),
            (ResultCode::Success, FriendData::default())
        );
        assert_eq!(
            service.remove_friend(Uuid::from_u128(1)),
            ResultCode::ServiceNotAvailable
        );
        assert_eq!(
            service.update_friend_settings(true, false),
            ResultCode::ServiceNotAvailable
        );
        assert_eq!(
            service.presence(PresenceStatus::Online),
            PresenceResponse::default()
        );
        assert_eq!(service.friends_poll_interval(), None);
    }
}

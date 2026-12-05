//! `MinecraftServicesUserApiService`: attributes, block list, abuse reports, key pair.

use crate::client::MinecraftClient;
use crate::discovery::{Discovery, Service};
use crate::error::ClientError;
use crate::json::{lenient_or_default, nullable};
use crate::keys::{KeyPairError, ProfileKeyPair, fetch_key_pair};
use crate::report::AbuseReportRequest;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::{BitOr, BitOrAssign};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

/// `UserApiService.UserFlag` as a set.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct UserFlags(u16);

impl UserFlags {
    /// `SERVERS_ALLOWED`.
    pub const SERVERS_ALLOWED: Self = Self(1);
    /// `REALMS_ALLOWED`.
    pub const REALMS_ALLOWED: Self = Self(1 << 1);
    /// `CHAT_ALLOWED`.
    pub const CHAT_ALLOWED: Self = Self(1 << 2);
    /// `CHAT_FRIENDS_ONLY`.
    pub const CHAT_FRIENDS_ONLY: Self = Self(1 << 3);
    /// `TELEMETRY_ENABLED`.
    pub const TELEMETRY_ENABLED: Self = Self(1 << 4);
    /// `PROFANITY_FILTER_ENABLED`.
    pub const PROFANITY_FILTER_ENABLED: Self = Self(1 << 5);
    /// `OPTIONAL_TELEMETRY_AVAILABLE`.
    pub const OPTIONAL_TELEMETRY_AVAILABLE: Self = Self(1 << 6);
    /// `FRIENDS_ENABLED`.
    pub const FRIENDS_ENABLED: Self = Self(1 << 7);
    /// `ACCEPT_FRIEND_INVITES`.
    pub const ACCEPT_FRIEND_INVITES: Self = Self(1 << 8);

    const NAMES: [(Self, &'static str); 9] = [
        (Self::SERVERS_ALLOWED, "SERVERS_ALLOWED"),
        (Self::REALMS_ALLOWED, "REALMS_ALLOWED"),
        (Self::CHAT_ALLOWED, "CHAT_ALLOWED"),
        (Self::CHAT_FRIENDS_ONLY, "CHAT_FRIENDS_ONLY"),
        (Self::TELEMETRY_ENABLED, "TELEMETRY_ENABLED"),
        (Self::PROFANITY_FILTER_ENABLED, "PROFANITY_FILTER_ENABLED"),
        (
            Self::OPTIONAL_TELEMETRY_AVAILABLE,
            "OPTIONAL_TELEMETRY_AVAILABLE",
        ),
        (Self::FRIENDS_ENABLED, "FRIENDS_ENABLED"),
        (Self::ACCEPT_FRIEND_INVITES, "ACCEPT_FRIEND_INVITES"),
    ];

    /// No flag.
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Every flag in `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Sets `other`'s flags when `on`.
    pub fn set(&mut self, other: Self, on: bool) {
        if on {
            self.0 |= other.0;
        } else {
            self.0 &= !other.0;
        }
    }
}

impl BitOr for UserFlags {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for UserFlags {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl fmt::Debug for UserFlags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set()
            .entries(
                Self::NAMES
                    .iter()
                    .filter(|(flag, _)| self.contains(*flag))
                    .map(|(_, name)| name),
            )
            .finish()
    }
}

/// `BanDetails` (read from `UserAttributesResponse.BanStatus.BannedScope`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BanDetails {
    /// `banId`.
    #[serde(
        default,
        rename = "banId",
        deserialize_with = "crate::json::uuid_undashed::deserialize_option"
    )]
    pub id: Option<Uuid>,
    /// `expires`; `None` for a permanent ban.
    #[serde(default, deserialize_with = "crate::json::instant::deserialize_option")]
    pub expires: Option<SystemTime>,
    /// `reason`: a ban reason id.
    #[serde(default)]
    pub reason: Option<String>,
    /// `reasonMessage`.
    #[serde(default)]
    pub reason_message: Option<String>,
}

impl BanDetails {
    /// `BanDetails.MULTIPLAYER_SCOPE`.
    pub const MULTIPLAYER_SCOPE: &'static str = "MULTIPLAYER";
}

/// `UserApiService.UserProperties`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserProperties {
    /// `flags`.
    pub flags: UserFlags,
    /// `bannedScopes` by scope (see [`BanDetails::MULTIPLAYER_SCOPE`]).
    pub banned_scopes: HashMap<String, BanDetails>,
}

impl UserProperties {
    /// `UserApiService.OFFLINE_PROPERTIES`.
    #[must_use]
    pub fn offline() -> Self {
        Self {
            flags: UserFlags::CHAT_ALLOWED | UserFlags::REALMS_ALLOWED | UserFlags::SERVERS_ALLOWED,
            banned_scopes: HashMap::new(),
        }
    }

    /// `flag`.
    #[must_use]
    pub fn flag(&self, flag: UserFlags) -> bool {
        self.flags.contains(flag)
    }

    /// `fetchProperties` over the `getAttributes` answer.
    #[must_use]
    pub fn from_response(response: Option<UserAttributesResponse>) -> Self {
        let mut flags = UserFlags::empty();
        let mut banned_scopes = HashMap::new();
        if let Some(response) = response {
            if let Some(privileges) = &response.privileges {
                let has = |privilege: Option<Privilege>| privilege.is_some_and(|p| p.enabled);
                flags.set(UserFlags::CHAT_ALLOWED, has(privileges.online_chat));
                flags.set(
                    UserFlags::SERVERS_ALLOWED,
                    has(privileges.multiplayer_server),
                );
                flags.set(
                    UserFlags::REALMS_ALLOWED,
                    has(privileges.multiplayer_realms),
                );
                flags.set(UserFlags::TELEMETRY_ENABLED, has(privileges.telemetry));
                flags.set(
                    UserFlags::OPTIONAL_TELEMETRY_AVAILABLE,
                    has(privileges.optional_telemetry),
                );
            }
            if response
                .profanity_filter_preferences
                .is_some_and(|preferences| preferences.enabled)
            {
                flags |= UserFlags::PROFANITY_FILTER_ENABLED;
            }
            if let Some(preferences) = response.friends_preferences {
                if preferences.friends.is_enabled() {
                    flags |= UserFlags::FRIENDS_ENABLED;
                }
                if preferences.accept_invites.is_enabled() {
                    flags |= UserFlags::ACCEPT_FRIEND_INVITES;
                }
            }
            if let Some(preferences) = response.chat_preferences {
                match preferences.text_communication {
                    ChatToggleValue::Enabled => flags |= UserFlags::CHAT_ALLOWED,
                    ChatToggleValue::FriendsOnly => {
                        flags |= UserFlags::CHAT_ALLOWED | UserFlags::CHAT_FRIENDS_ONLY;
                    }
                    ChatToggleValue::Disabled => {}
                }
            }
            if let Some(ban_status) = response.ban_status {
                banned_scopes = ban_status.banned_scopes;
            }
        }
        Self {
            flags,
            banned_scopes,
        }
    }
}

/// `ToggleValue`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ToggleValue {
    /// `DISABLED`; also what an unknown or missing value reads as.
    #[default]
    Disabled,
    /// `ENABLED`.
    Enabled,
}

impl ToggleValue {
    /// `isEnabled`.
    #[must_use]
    pub fn is_enabled(self) -> bool {
        self == Self::Enabled
    }

    /// `ENABLED` when `on`, else `DISABLED`.
    #[must_use]
    pub fn from_bool(on: bool) -> Self {
        if on { Self::Enabled } else { Self::Disabled }
    }
}

/// `ChatToggleValue`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChatToggleValue {
    /// `DISABLED`; also what an unknown or missing value reads as.
    #[default]
    Disabled,
    /// `FRIENDS_ONLY`.
    FriendsOnly,
    /// `ENABLED`.
    Enabled,
}

/// `UserAttributesResponse.Privileges.Privilege`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Privilege {
    /// `enabled`.
    #[serde(default, deserialize_with = "nullable")]
    pub enabled: bool,
}

/// `UserAttributesResponse.Privileges`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Privileges {
    /// `onlineChat`.
    #[serde(default)]
    pub online_chat: Option<Privilege>,
    /// `multiplayerServer`.
    #[serde(default)]
    pub multiplayer_server: Option<Privilege>,
    /// `multiplayerRealms`.
    #[serde(default)]
    pub multiplayer_realms: Option<Privilege>,
    /// `telemetry`.
    #[serde(default)]
    pub telemetry: Option<Privilege>,
    /// `optionalTelemetry`.
    #[serde(default)]
    pub optional_telemetry: Option<Privilege>,
}

/// `ProfanityFilterPreferences` (request and response).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfanityFilterPreferences {
    /// `profanityFilterOn`.
    #[serde(rename = "profanityFilterOn", default, deserialize_with = "nullable")]
    pub enabled: bool,
}

/// `FriendsPreferences` (request and response).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendsPreferences {
    /// `friends`: the friend list is on.
    #[serde(default, deserialize_with = "lenient_or_default")]
    pub friends: ToggleValue,
    /// `acceptInvites`: friend requests are accepted.
    #[serde(default, deserialize_with = "lenient_or_default")]
    pub accept_invites: ToggleValue,
}

/// `UserAttributesResponse.ChatPreferences`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPreferences {
    /// `textCommunication`.
    #[serde(default, deserialize_with = "lenient_or_default")]
    pub text_communication: ChatToggleValue,
}

/// `UserAttributesResponse.BanStatus`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BanStatus {
    /// `bannedScopes`.
    #[serde(default, deserialize_with = "nullable")]
    pub banned_scopes: HashMap<String, BanDetails>,
}

/// `UserAttributesResponse`: the `player/attributes` answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserAttributesResponse {
    /// `privileges`.
    #[serde(default)]
    pub privileges: Option<Privileges>,
    /// `profanityFilterPreferences`.
    #[serde(default)]
    pub profanity_filter_preferences: Option<ProfanityFilterPreferences>,
    /// `friendsPreferences`.
    #[serde(default)]
    pub friends_preferences: Option<FriendsPreferences>,
    /// `chatPreferences`.
    #[serde(default)]
    pub chat_preferences: Option<ChatPreferences>,
    /// `banStatus`.
    #[serde(default)]
    pub ban_status: Option<BanStatus>,
}

/// `UserAttributesRequest`: the `updateAttributes` body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserAttributesRequest {
    /// `profanityFilterPreferences`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profanity_filter_preferences: Option<ProfanityFilterPreferences>,
    /// `friendsPreferences`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub friends_preferences: Option<FriendsPreferences>,
}

/// `BlockListResponse`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlockListResponse {
    #[serde(
        default,
        deserialize_with = "crate::json::uuid_undashed::deserialize_set"
    )]
    blocked_profiles: HashSet<Uuid>,
}

/// `MinecraftServicesUserApiService`: an access token's player endpoints.
#[derive(Clone, Debug)]
pub struct UserApi {
    client: MinecraftClient,
    discovery: Arc<Discovery>,
}

impl UserApi {
    /// `MinecraftServicesDiscoveryService.createUserApiService`.
    #[must_use]
    pub fn new(access_token: impl Into<String>, discovery: Arc<Discovery>) -> Self {
        Self {
            client: MinecraftClient::new(access_token),
            discovery,
        }
    }

    /// The client the calls go through.
    #[must_use]
    pub fn client(&self) -> &MinecraftClient {
        &self.client
    }

    /// The discovery document the calls look up.
    #[must_use]
    pub fn discovery(&self) -> &Discovery {
        &self.discovery
    }

    /// `getKeyPair` (POST `player/getCertificates`), checked as `AccountProfileKeyPairManager` does.
    ///
    /// # Errors
    ///
    /// See [`KeyPairError`].
    pub fn key_pair(&self) -> Result<ProfileKeyPair, KeyPairError> {
        fetch_key_pair(&self.client, &self.discovery)
    }

    /// `fetchProperties` (GET `player/getAttributes`).
    ///
    /// # Errors
    ///
    /// The client error; vanilla turns it into an `AuthenticationException`
    /// ([`ClientError::authentication_error`]).
    pub fn fetch_properties(&self) -> Result<UserProperties, ClientError> {
        let url = self.discovery.url(Service::Player, "getAttributes")?;
        Ok(UserProperties::from_response(self.client.get(url)?))
    }

    /// `forceFetchBlockList` (GET `player/getBlocklist`) without the cooldown; no body is an empty list.
    ///
    /// # Errors
    ///
    /// See [`ClientError`]; [`BlockList`] treats any error as "no list".
    pub fn fetch_block_list(&self) -> Result<HashSet<Uuid>, ClientError> {
        let url = self.discovery.url(Service::Player, "getBlocklist")?;
        Ok(self
            .client
            .get::<BlockListResponse>(url)?
            .map_or_default(|response| response.blocked_profiles))
    }

    /// `reportAbuse` (POST `player/sendReport`).
    ///
    /// # Errors
    ///
    /// See [`ClientError`]; [`crate::ReportSendError::from_client_error`] maps it for the screen.
    pub fn report_abuse(&self, request: &AbuseReportRequest) -> Result<(), ClientError> {
        let url = self.discovery.url(Service::Player, "sendReport")?;
        self.client.post_ignoring_response(url, request)
    }
}

/// `MinecraftServicesUserApiService`'s block-list cache: `isBlockedPlayer` and `refreshBlockList`.
#[derive(Clone, Debug, Default)]
pub struct BlockList {
    blocked: Option<HashSet<Uuid>>,
    next_acceptable_request: Option<Instant>,
}

impl BlockList {
    /// `REQUEST_COOLDOWN_SECONDS`.
    pub const REQUEST_COOLDOWN: Duration = Duration::from_secs(120);

    /// No list fetched yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `isBlockedPlayer`: fetches the list first if there's none and the cooldown allows.
    pub fn is_blocked(&mut self, api: &UserApi, id: Uuid) -> bool {
        self.is_blocked_with(id, Instant::now(), || api.fetch_block_list().ok())
    }

    /// `refreshBlockList`: refetches when there's no list or the cooldown has passed.
    pub fn refresh(&mut self, api: &UserApi) {
        self.refresh_with(Instant::now(), || api.fetch_block_list().ok());
    }

    /// The cached list, if one was fetched.
    #[must_use]
    pub fn cached(&self) -> Option<&HashSet<Uuid>> {
        self.blocked.as_ref()
    }

    pub(crate) fn is_blocked_with(
        &mut self,
        id: Uuid,
        now: Instant,
        fetch: impl FnOnce() -> Option<HashSet<Uuid>>,
    ) -> bool {
        if id.is_nil() {
            return false;
        }
        if self.blocked.is_none() && self.can_make_request(now) {
            self.blocked = self.force_fetch(now, fetch);
        }
        self.blocked
            .as_ref()
            .is_some_and(|blocked| blocked.contains(&id))
    }

    pub(crate) fn refresh_with(
        &mut self,
        now: Instant,
        fetch: impl FnOnce() -> Option<HashSet<Uuid>>,
    ) {
        if self.blocked.is_none() || self.can_make_request(now) {
            self.blocked = self.force_fetch(now, fetch);
        }
    }

    fn can_make_request(&self, now: Instant) -> bool {
        self.next_acceptable_request.is_none_or(|next| now > next)
    }

    fn force_fetch(
        &mut self,
        now: Instant,
        fetch: impl FnOnce() -> Option<HashSet<Uuid>>,
    ) -> Option<HashSet<Uuid>> {
        self.next_acceptable_request = Some(now + Self::REQUEST_COOLDOWN);
        fetch()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn properties(json: &str) -> UserProperties {
        UserProperties::from_response(serde_json::from_str(json).unwrap())
    }

    #[test]
    fn flags_from_attributes() {
        let props = properties(
            r#"{
              "privileges": {
                "onlineChat": {"enabled": true},
                "multiplayerServer": {"enabled": true},
                "multiplayerRealms": {"enabled": false},
                "telemetry": {"enabled": true},
                "optionalTelemetry": {"enabled": true}
              },
              "profanityFilterPreferences": {"profanityFilterOn": true},
              "friendsPreferences": {"friends": "ENABLED", "acceptInvites": "DISABLED"},
              "banStatus": {"bannedScopes": {"MULTIPLAYER": {
                "banId": "1f2e3d4c5b6a79881f2e3d4c5b6a7988",
                "expires": "2027-01-01T00:00:00Z",
                "reason": "hate_speech",
                "reasonMessage": "Be nice"
              }}}
            }"#,
        );
        assert_eq!(
            props.flags,
            UserFlags::CHAT_ALLOWED
                | UserFlags::SERVERS_ALLOWED
                | UserFlags::TELEMETRY_ENABLED
                | UserFlags::OPTIONAL_TELEMETRY_AVAILABLE
                | UserFlags::PROFANITY_FILTER_ENABLED
                | UserFlags::FRIENDS_ENABLED
        );
        let ban = &props.banned_scopes[BanDetails::MULTIPLAYER_SCOPE];
        assert_eq!(
            ban.id,
            Some(Uuid::parse_str("1f2e3d4c-5b6a-7988-1f2e-3d4c5b6a7988").unwrap())
        );
        assert_eq!(
            ban.expires,
            Some(UNIX_EPOCH + Duration::new(1_798_761_600, 0))
        );
        assert_eq!(ban.reason.as_deref(), Some("hate_speech"));
        assert_eq!(ban.reason_message.as_deref(), Some("Be nice"));
    }

    #[test]
    fn chat_preferences_grant_chat() {
        let friends_only =
            properties(r#"{"chatPreferences":{"textCommunication":"FRIENDS_ONLY"}}"#);
        assert_eq!(
            friends_only.flags,
            UserFlags::CHAT_ALLOWED | UserFlags::CHAT_FRIENDS_ONLY
        );
        let enabled = properties(
            r#"{"privileges":{"onlineChat":{"enabled":false}},"chatPreferences":{"textCommunication":"ENABLED"}}"#,
        );
        assert_eq!(enabled.flags, UserFlags::CHAT_ALLOWED);
        let disabled = properties(
            r#"{"privileges":{"onlineChat":{"enabled":true}},"chatPreferences":{"textCommunication":"DISABLED"}}"#,
        );
        assert_eq!(disabled.flags, UserFlags::CHAT_ALLOWED);
        let unknown = properties(r#"{"chatPreferences":{"textCommunication":"SOMETIMES"}}"#);
        assert_eq!(unknown.flags, UserFlags::empty());
    }

    #[test]
    fn empty_attributes() {
        assert_eq!(
            UserProperties::from_response(None),
            UserProperties::default()
        );
        assert_eq!(properties("{}").flags, UserFlags::empty());
        assert!(UserProperties::offline().flag(UserFlags::SERVERS_ALLOWED));
        assert!(!UserProperties::offline().flag(UserFlags::TELEMETRY_ENABLED));
        assert_eq!(
            format!("{:?}", UserFlags::CHAT_ALLOWED | UserFlags::FRIENDS_ENABLED),
            r#"{"CHAT_ALLOWED", "FRIENDS_ENABLED"}"#
        );
    }

    #[test]
    fn update_attributes_request() {
        let request = UserAttributesRequest {
            profanity_filter_preferences: None,
            friends_preferences: Some(FriendsPreferences {
                friends: ToggleValue::from_bool(true),
                accept_invites: ToggleValue::from_bool(false),
            }),
        };
        assert_eq!(
            serde_json::to_string(&request).unwrap(),
            r#"{"friendsPreferences":{"friends":"ENABLED","acceptInvites":"DISABLED"}}"#
        );
        let profanity = UserAttributesRequest {
            profanity_filter_preferences: Some(ProfanityFilterPreferences { enabled: true }),
            friends_preferences: None,
        };
        assert_eq!(
            serde_json::to_string(&profanity).unwrap(),
            r#"{"profanityFilterPreferences":{"profanityFilterOn":true}}"#
        );
    }

    #[test]
    fn block_list_response() {
        let response: BlockListResponse = serde_json::from_str(
            r#"{"blockedProfiles":["069a79f444e94726a5befca90e38aaf5","853c80ef-3c37-49fd-aa49-938b674adae6"]}"#,
        )
        .unwrap();
        assert_eq!(response.blocked_profiles.len(), 2);
        assert!(
            response
                .blocked_profiles
                .contains(&Uuid::parse_str("069a79f4-44e9-4726-a5be-fca90e38aaf5").unwrap())
        );
        let empty: BlockListResponse = serde_json::from_str(r#"{"blockedProfiles":null}"#).unwrap();
        assert!(empty.blocked_profiles.is_empty());
    }

    #[test]
    fn block_list_zero_uuid_and_cooldown() {
        let blocked = Uuid::from_u128(7);
        let start = Instant::now();
        let mut list = BlockList::new();

        // The zero UUID is never blocked and never fetches.
        assert!(!list.is_blocked_with(Uuid::nil(), start, || panic!("fetched")));

        // A failed fetch leaves no list and starts the cooldown.
        assert!(!list.is_blocked_with(blocked, start, || None));
        assert!(
            !list.is_blocked_with(blocked, start + Duration::from_secs(60), || {
                panic!("fetched within the cooldown")
            })
        );
        assert!(
            list.is_blocked_with(blocked, start + Duration::from_secs(121), || {
                Some(HashSet::from([blocked]))
            })
        );
        assert!(!list.is_blocked_with(
            Uuid::from_u128(8),
            start + Duration::from_secs(122),
            || { panic!("fetched with a list") }
        ));

        // `refresh` respects the cooldown while there is a list.
        list.refresh_with(start + Duration::from_secs(130), || panic!("fetched"));
        list.refresh_with(start + Duration::from_secs(242), || Some(HashSet::new()));
        assert!(
            !list.is_blocked_with(blocked, start + Duration::from_secs(243), || panic!(
                "fetched"
            ))
        );

        // Without a list `refresh` ignores the cooldown.
        let mut empty = BlockList::new();
        assert!(!empty.is_blocked_with(blocked, start, || None));
        empty.refresh_with(start + Duration::from_secs(1), || {
            Some(HashSet::from([blocked]))
        });
        assert!(
            empty.is_blocked_with(blocked, start + Duration::from_secs(2), || panic!(
                "fetched"
            ))
        );
    }
}

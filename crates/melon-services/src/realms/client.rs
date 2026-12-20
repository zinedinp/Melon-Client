//! `RealmsClient` and `Request`: every call to the Realms service, blocking.

use super::dto::{
    BackupList, DownloadSessionResponseDto, InviteCodeList, InviteCodeRequestDto, Ops,
    OutboundPlayer, PendingInvitesList, PingResult, PlayerInfo, PreferredRegionsDto,
    RealmTierConfigurationDto, RealmsConfigurationDto, RealmsDescriptionDto, RealmsJoinInformation,
    RealmsNews, RealmsNotification, RealmsServer, RealmsServerList, RealmsServerPlayerLists,
    RealmsSetting, RealmsSlotUpdateDto, RealmsWorldOptions, RealmsWorldResetDto,
    RegionSelectionPreference, RegionSelectionPreferenceDto, Subscription, UploadInfo,
    WorldDownload, WorldTemplatePaginatedList, WorldType,
};
use super::error::{RealmsError, RealmsServiceError};
use super::http::{
    HttpMethod, HttpRequest, HttpResponse, HttpTransport, RequestBody, UreqTransport,
};
use super::message::RealmsMessage;
use super::token_cache;
use super::url;
use serde::Serialize;
use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, SystemTime};
use uuid::Uuid;

/// The environment variable that picks the Realms environment (vanilla's `realms.environment`
/// system property): `production`, `stage`/`staging` or `local`.
pub const ENVIRONMENT_VARIABLE: &str = "MELON_REALMS_ENVIRONMENT";

/// `SharedConstants.RELEASE_NETWORK_PROTOCOL_VERSION` for 26.4.1 (melon-net's `PROTOCOL_VERSION`).
pub const NETWORK_PROTOCOL_VERSION: i32 = 779;

/// `Request.DEFAULT_CONNECT_TIMEOUT`.
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// `Request.DEFAULT_READ_TIMEOUT`.
const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(60);

/// `RealmsClient.CONTENT_V2_UPLOAD_FLAG`.
pub const CONTENT_V2_UPLOAD_FLAG: &str = "v2upload";
/// `RealmsClient.CONTENT_V2_DOWNLOAD_FLAG`.
pub const CONTENT_V2_DOWNLOAD_FLAG: &str = "download_v2";
/// The flag that moves the legacy API to its alternative host.
pub const ALTERNATIVE_URL_FLAG: &str = "realms_in_aks";

/// `RealmsClient.Environment`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Environment {
    /// `PRODUCTION`.
    #[default]
    Production,
    /// `STAGE`.
    Stage,
    /// `LOCAL`: `http://localhost:8080`.
    Local,
}

impl Environment {
    /// `baseUrl`.
    #[must_use]
    pub fn base_url(self) -> &'static str {
        match self {
            Self::Production => "pc.realms.minecraft.net",
            Self::Stage => "pc-stage.realms.minecraft.net",
            Self::Local => "localhost:8080",
        }
    }

    /// `alternativeUrl`: the legacy API's host under the `realms_in_aks` flag.
    #[must_use]
    pub fn alternative_url(self) -> &'static str {
        match self {
            Self::Production => "java.frontendlegacy.realms.minecraft-services.net",
            Self::Stage => "java.frontendlegacy.stage-c2a40e62.realms.minecraft-services.net",
            Self::Local => "localhost:8080",
        }
    }

    /// `frontendV2Url`: invite codes and `ContentV2`.
    #[must_use]
    pub fn frontend_v2_url(self) -> &'static str {
        match self {
            Self::Production => "java.frontend.realms.minecraft-services.net",
            Self::Stage => "java.frontend.stage-c2a40e62.realms.minecraft-services.net",
            Self::Local => "localhost:8080",
        }
    }

    /// `protocol`.
    #[must_use]
    pub fn protocol(self) -> &'static str {
        match self {
            Self::Production | Self::Stage => "https",
            Self::Local => "http",
        }
    }

    /// `byName`.
    #[must_use]
    pub fn by_name(name: &str) -> Option<Self> {
        match name.to_lowercase().as_str() {
            "production" => Some(Self::Production),
            "local" => Some(Self::Local),
            "stage" | "staging" => Some(Self::Stage),
            _ => None,
        }
    }

    /// `ENVIRONMENT`: [`ENVIRONMENT_VARIABLE`], else production.
    #[must_use]
    pub fn current() -> Self {
        static CURRENT: LazyLock<Environment> = LazyLock::new(|| {
            std::env::var(ENVIRONMENT_VARIABLE)
                .ok()
                .and_then(|name| Environment::by_name(&name))
                .unwrap_or_default()
        });
        *CURRENT
    }

    /// `"/" + path` on the legacy host (`url(path, query, useAlternativeURL)`).
    #[must_use]
    pub fn url(self, path: &str, query: Option<&str>, alternative: bool) -> String {
        let host = if alternative {
            self.alternative_url()
        } else {
            self.base_url()
        };
        url::build(self.protocol(), host, &format!("/{path}"), query)
    }

    /// `frontendV2Url(path, query)`.
    #[must_use]
    pub fn frontend_v2(self, path: &str, query: Option<&str>) -> String {
        url::build(
            self.protocol(),
            self.frontend_v2_url(),
            &format!("/{path}"),
            query,
        )
    }
}

/// `RealmsClient.CompatibleVersionResponse`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompatibleVersionResponse {
    /// `COMPATIBLE`.
    Compatible,
    /// `OUTDATED`.
    Outdated,
    /// `OTHER`.
    Other,
}

/// The signed-in account: `User.getName`, its UUID and access token.
#[derive(Clone, PartialEq, Eq)]
pub struct RealmsSession {
    /// The player name.
    pub name: String,
    /// The profile UUID.
    pub uuid: Uuid,
    /// The Minecraft access token.
    pub access_token: String,
}

impl RealmsSession {
    /// A session.
    #[must_use]
    pub fn new(name: impl Into<String>, uuid: Uuid, access_token: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            uuid,
            access_token: access_token.into(),
        }
    }

    /// `User.getSessionId`: `token:<access token>:<undashed uuid>`, the `sid` cookie.
    #[must_use]
    pub fn session_id(&self) -> String {
        format!("token:{}:{}", self.access_token, self.uuid.simple())
    }
}

impl fmt::Debug for RealmsSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealmsSession")
            .field("name", &self.name)
            .field("uuid", &self.uuid)
            .finish_non_exhaustive()
    }
}

/// `SharedConstants.getCurrentVersion()` as the Realms requests carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientVersion {
    /// `WorldVersion.id` (`Client-Ref`).
    pub id: String,
    /// `WorldVersion.name` (the `version` cookie, `Client-Version`).
    pub name: String,
    /// `WorldVersion.protocolVersion` (`X-NetworkProtocolVersion`).
    pub protocol_version: i32,
    /// `RealmsMainScreen.isSnapshot()` (`Is-Prerelease`; lists snapshot Realms).
    pub snapshot: bool,
}

impl Default for ClientVersion {
    /// 26.4.1: [`melon_base::home::VERSION`], protocol 779, a release.
    fn default() -> Self {
        Self {
            id: melon_base::home::VERSION.to_owned(),
            name: melon_base::home::VERSION.to_owned(),
            protocol_version: NETWORK_PROTOCOL_VERSION,
            snapshot: false,
        }
    }
}

/// Turns a [`RealmsMessage`] into text, as `I18n.get` does for slot names sent to the service.
pub type Translator = Arc<dyn Fn(&RealmsMessage) -> String + Send + Sync>;
/// Whether a profile is blocked (`PlayerSocialManager.isBlocked`).
pub type BlockList = Arc<dyn Fn(Uuid) -> bool + Send + Sync>;

/// English for the slot names (`mco.configure.world.slot(.empty)`), when the GUI gives none.
fn english(message: &RealmsMessage) -> String {
    match message.resolve(&|_| false) {
        RealmsMessage::Literal(text) => text.clone(),
        RealmsMessage::Translatable { key, args } => match (key.as_str(), args.first()) {
            ("mco.configure.world.slot.empty", _) => "Empty".to_owned(),
            ("mco.configure.world.slot", Some(slot)) => format!("World {slot}"),
            _ => key.clone(),
        },
        RealmsMessage::FirstAvailable(_) => String::new(),
    }
}

/// A `Request` before `execute` adds the session: method, URL, body, timeouts, headers.
struct Call {
    method: HttpMethod,
    url: String,
    body: Option<String>,
    connect_timeout: Duration,
    read_timeout: Duration,
    headers: Vec<(&'static str, String)>,
    follow_redirects: bool,
}

impl Call {
    fn new(method: HttpMethod, url: String, body: Option<String>) -> Self {
        Self {
            method,
            url,
            body,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            read_timeout: DEFAULT_READ_TIMEOUT,
            headers: Vec::new(),
            follow_redirects: true,
        }
    }

    /// `Request.get(url)`.
    fn get(url: String) -> Self {
        Self::new(HttpMethod::Get, url, None)
    }

    /// `Request.delete(url)`.
    fn delete(url: String) -> Self {
        Self::new(HttpMethod::Delete, url, None)
    }

    /// `Request.post(url, content)`.
    fn post(url: String, content: impl Into<String>) -> Self {
        Self::new(HttpMethod::Post, url, Some(content.into()))
    }

    /// `Request.put(url, content)`.
    fn put(url: String, content: impl Into<String>) -> Self {
        Self::new(HttpMethod::Put, url, Some(content.into()))
    }

    /// `Request.get/post/put(…, connectTimeoutMillis, readTimeoutMillis)`.
    fn timeouts(mut self, connect_millis: u64, read_millis: u64) -> Self {
        self.connect_timeout = Duration::from_millis(connect_millis);
        self.read_timeout = Duration::from_millis(read_millis);
        self
    }

    fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers
            .retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
        self.headers.push((name, value.into()));
        self
    }
}

/// `RealmsClient`: the signed-in player's Realms API. Every call blocks; run them off the
/// render thread. Share it in an `Arc` (vanilla keeps one per session, `getOrCreate`).
///
/// The feature flags are fetched once, on the first call that needs them (every legacy URL
/// does: `realms_in_aks` picks the host); [`Self::with_feature_flags`] presets them.
pub struct RealmsClient {
    transport: Arc<dyn HttpTransport>,
    session: RealmsSession,
    version: ClientVersion,
    environment: Environment,
    feature_flags: OnceLock<Arc<HashSet<String>>>,
    blocked: Option<BlockList>,
    translator: Translator,
}

impl fmt::Debug for RealmsClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealmsClient")
            .field("session", &self.session)
            .field("version", &self.version)
            .field("environment", &self.environment)
            .field("feature_flags", &self.feature_flags.get())
            .finish_non_exhaustive()
    }
}

/// `UndashedUuid.toString`.
fn undashed(id: Uuid) -> String {
    id.simple().to_string()
}

fn to_json<T: Serialize>(value: &T) -> Result<String, RealmsServiceError> {
    serde_json::to_string(value).map_err(|e| RealmsServiceError::connectivity(&e.to_string()))
}

/// `Boolean.valueOf(text)` / `Boolean.parseBoolean(text)`.
fn parse_boolean(text: &str) -> bool {
    text.eq_ignore_ascii_case("true")
}

impl RealmsClient {
    /// A client over ureq in [`Environment::current`], for 26.4.
    #[must_use]
    pub fn new(session: RealmsSession) -> Self {
        Self::with_transport(session, UreqTransport::shared(), Environment::current())
    }

    /// A client over `transport` in `environment`.
    #[must_use]
    pub fn with_transport(
        session: RealmsSession,
        transport: Arc<dyn HttpTransport>,
        environment: Environment,
    ) -> Self {
        Self {
            transport,
            session,
            version: ClientVersion::default(),
            environment,
            feature_flags: OnceLock::new(),
            blocked: None,
            translator: Arc::new(english),
        }
    }

    /// With another client version.
    #[must_use]
    pub fn with_version(mut self, version: ClientVersion) -> Self {
        self.version = version;
        self
    }

    /// With these feature flags instead of fetching them.
    #[must_use]
    pub fn with_feature_flags(self, flags: impl IntoIterator<Item = String>) -> Self {
        let _ = self
            .feature_flags
            .set(Arc::new(flags.into_iter().collect()));
        self
    }

    /// With the social manager's block list: `pendingInvites` drops blocked owners' invites.
    #[must_use]
    pub fn with_block_list(mut self, blocked: BlockList) -> Self {
        self.blocked = Some(blocked);
        self
    }

    /// With the GUI's language for the slot names sent to the service (English otherwise).
    #[must_use]
    pub fn with_translator(mut self, translator: Translator) -> Self {
        self.translator = translator;
        self
    }

    /// The session.
    #[must_use]
    pub fn session(&self) -> &RealmsSession {
        &self.session
    }

    /// The version the requests carry.
    #[must_use]
    pub fn version(&self) -> &ClientVersion {
        &self.version
    }

    /// The environment.
    #[must_use]
    pub fn environment(&self) -> Environment {
        self.environment
    }

    /// The transport, for the uploads and downloads.
    #[must_use]
    pub fn transport(&self) -> Arc<dyn HttpTransport> {
        Arc::clone(&self.transport)
    }

    /// The slot-name translator.
    #[must_use]
    pub fn translator(&self) -> &Translator {
        &self.translator
    }

    /// `getFeatureFlags`: fetched on first use (blocking), empty when that failed.
    #[must_use]
    pub fn feature_flags(&self) -> Arc<HashSet<String>> {
        Arc::clone(
            self.feature_flags
                .get_or_init(|| Arc::new(self.fetch_feature_flags())),
        )
    }

    /// `isContentV2UploadEnabled`.
    #[must_use]
    pub fn is_content_v2_upload_enabled(&self) -> bool {
        self.feature_flags().contains(CONTENT_V2_UPLOAD_FLAG)
    }

    /// `isContentV2DownloadEnabled`.
    #[must_use]
    pub fn is_content_v2_download_enabled(&self) -> bool {
        self.feature_flags().contains(CONTENT_V2_DOWNLOAD_FLAG)
    }

    /// `fetchFeatureFlags`: `GET feature/v1` on the base host, a JSON array of names.
    fn fetch_feature_flags(&self) -> HashSet<String> {
        let url = self.environment.url("feature/v1", None, false);
        match self.execute(Call::get(url).timeouts(5000, 10_000), false) {
            Ok(json) => match serde_json::from_str::<Vec<serde_json::Value>>(&json)
                .map_err(|e| e.to_string())
                .and_then(|items| {
                    items
                        .iter()
                        .map(|item| super::json::as_string(item).map_err(|e| e.0))
                        .collect::<Result<HashSet<_>, _>>()
                }) {
                Ok(flags) => flags,
                Err(error) => {
                    melon_base::warn!("Could not parse Realms feature flags: {error}");
                    HashSet::new()
                }
            },
            Err(error) => {
                melon_base::warn!("Failed to fetch Realms feature flags: {error}");
                HashSet::new()
            }
        }
    }

    /// `url(path, query)`: the legacy host, or its alternative under `realms_in_aks`.
    fn url(&self, path: &str, query: Option<&str>) -> String {
        let alternative = self.feature_flags().contains(ALTERNATIVE_URL_FLAG);
        self.environment.url(path, query, alternative)
    }

    /// `frontendV2Request`: `x-mojangauth`, and `X-Realms-Platform: Java` locally.
    fn frontend_v2(&self, call: Call) -> Call {
        let call = call.header("x-mojangauth", self.session.access_token.clone());
        if self.environment == Environment::Local {
            call.header("X-Realms-Platform", "Java")
        } else {
            call
        }
    }

    /// `contentV2Request`: a frontend-v2 POST with `Client-Version` and
    /// `X-Realms-Platform: Java` that doesn't follow redirects.
    fn content_v2(&self, resource: &str, query: Option<&str>, body: String) -> Call {
        let mut call = self
            .frontend_v2(Call::post(
                self.environment.frontend_v2(resource, query),
                body,
            ))
            .header("Client-Version", self.version.name.clone())
            .header("X-Realms-Platform", "Java");
        call.follow_redirects = false;
        call
    }

    /// `execute(request, requireOkResponse)`: the session cookies and version headers, then
    /// [`map_response`].
    fn execute(&self, call: Call, require_ok: bool) -> Result<String, RealmsServiceError> {
        let mut request = HttpRequest::new(call.method, call.url);
        request.connect_timeout = Some(call.connect_timeout);
        request.read_timeout = Some(call.read_timeout);
        request.follow_redirects = call.follow_redirects;
        if call.body.is_some() {
            request.set_header("Content-Type", "application/json; charset=utf-8");
        }
        for (name, value) in call.headers {
            request.set_header(name, value);
        }
        request.set_header(
            "Cookie",
            format!(
                "sid={};user={};version={}",
                self.session.session_id(),
                self.session.name,
                self.version.name
            ),
        );
        request.set_header("Client-Ref", self.version.id.clone());
        request.set_header(
            "X-NetworkProtocolVersion",
            self.version.protocol_version.to_string(),
        );
        request.set_header("Is-Prerelease", self.version.snapshot.to_string());
        if let Some(body) = call.body {
            request.body = RequestBody::Bytes(body.into_bytes());
        }
        let response = self
            .transport
            .send(request)
            .map_err(|error| RealmsServiceError::connectivity(error.message()))?;
        map_response(&response, require_ok)
    }

    fn worlds(&self, path: &str) -> String {
        self.url(&format!("worlds{path}"), None)
    }

    /// `listRealms`: every Realm the player owns or was invited to.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn list_realms(&self) -> Result<RealmsServerList, RealmsServiceError> {
        let mut url = self.url("worlds", None);
        if self.version.snapshot {
            url.push_str("/listUserWorldsOfType/any");
        }
        let json = self.execute(Call::get(url), false)?;
        Ok(RealmsServerList::parse(&json))
    }

    /// `listSnapshotEligibleRealms`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn list_snapshot_eligible_realms(&self) -> Result<Vec<RealmsServer>, RealmsServiceError> {
        let url = self.url("worlds/listPrereleaseEligibleWorlds", None);
        let json = self.execute(Call::get(url), false)?;
        Ok(RealmsServerList::parse(&json).servers)
    }

    /// `createSnapshotRealm`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn create_snapshot_realm(
        &self,
        parent_id: i64,
    ) -> Result<RealmsServer, RealmsServiceError> {
        let parent = parent_id.to_string();
        let url = self.worlds(&format!("/{parent}/createPrereleaseRealm"));
        Ok(RealmsServer::parse(
            &self.execute(Call::post(url, parent), false)?,
        ))
    }

    /// `getNotifications`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn get_notifications(&self) -> Result<Vec<RealmsNotification>, RealmsServiceError> {
        let json = self.execute(Call::get(self.url("notifications", None)), false)?;
        Ok(RealmsNotification::parse_list(&json))
    }

    /// `uuidListToJsonArray`: dashed UUIDs.
    fn uuid_array(ids: &[Uuid]) -> String {
        serde_json::Value::Array(
            ids.iter()
                .map(|id| serde_json::Value::String(id.to_string()))
                .collect(),
        )
        .to_string()
    }

    /// `notificationsSeen`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn notifications_seen(&self, ids: &[Uuid]) -> Result<(), RealmsServiceError> {
        let url = self.url("notifications/seen", None);
        self.execute(Call::post(url, Self::uuid_array(ids)), false)
            .map(drop)
    }

    /// `notificationsDismiss`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn notifications_dismiss(&self, ids: &[Uuid]) -> Result<(), RealmsServiceError> {
        let url = self.url("notifications/dismiss", None);
        self.execute(Call::post(url, Self::uuid_array(ids)), false)
            .map(drop)
    }

    /// `getOwnRealm`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn get_own_realm(&self, realm_id: i64) -> Result<RealmsServer, RealmsServiceError> {
        let json = self.execute(Call::get(self.worlds(&format!("/{realm_id}"))), false)?;
        Ok(RealmsServer::parse(&json))
    }

    /// `getRealmTierConfiguration`: both ranges, else a configuration error.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn get_realm_tier_configuration(
        &self,
        realm_id: i64,
    ) -> Result<RealmTierConfigurationDto, RealmsServiceError> {
        let url = self.worlds(&format!("/{realm_id}/configuration/tier"));
        let json = self.execute(Call::get(url), false)?;
        match crate::realms::json::gson_from_str::<RealmTierConfigurationDto>(&json) {
            Ok(Some(tier)) => Ok(tier),
            Ok(None) => {
                melon_base::warn!("Could not parse Realm tier configuration: {json}");
                Err(RealmsError::configuration_error().into())
            }
            Err(error) => {
                melon_base::warn!("Could not parse Realm tier configuration: {error}");
                Err(RealmsError::configuration_error().into())
            }
        }
    }

    /// `updateRenderDistance`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn update_render_distance(
        &self,
        realm_id: i64,
        render_distance: i32,
    ) -> Result<(), RealmsServiceError> {
        let url = self.worlds(&format!(
            "/{realm_id}/configuration/renderDistance/{render_distance}"
        ));
        self.execute(Call::put(url, ""), false).map(drop)
    }

    /// `updateSimulationDistance`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn update_simulation_distance(
        &self,
        realm_id: i64,
        simulation_distance: i32,
    ) -> Result<(), RealmsServiceError> {
        let url = self.worlds(&format!(
            "/{realm_id}/configuration/simDistance/{simulation_distance}"
        ));
        self.execute(Call::put(url, ""), false).map(drop)
    }

    /// `getPreferredRegionSelections`: empty when the answer can't be read.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn get_preferred_region_selections(
        &self,
    ) -> Result<PreferredRegionsDto, RealmsServiceError> {
        let json = self.execute(Call::get(self.url("regions/preferredRegions", None)), false)?;
        Ok(
            match crate::realms::json::gson_from_str::<PreferredRegionsDto>(&json) {
                Ok(Some(regions)) => regions,
                Ok(None) => PreferredRegionsDto::empty(),
                Err(error) => {
                    melon_base::warn!("Could not parse PreferredRegionSelections: {error}");
                    PreferredRegionsDto::empty()
                }
            },
        )
    }

    /// `getLiveStats`: who's online, the local player left out.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn get_live_stats(&self) -> Result<RealmsServerPlayerLists, RealmsServiceError> {
        let json = self.execute(
            Call::get(self.url("activities/liveplayerlist", None)),
            false,
        )?;
        Ok(RealmsServerPlayerLists::parse(
            &json,
            Some(self.session.uuid),
        ))
    }

    /// `join`: the address to connect to (5 s connect, 30 s read). A
    /// [`RealmsServiceError::is_retry_call`] means "ask again": see
    /// [`super::task::join_with_retries`].
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn join(&self, realm_id: i64) -> Result<RealmsJoinInformation, RealmsServiceError> {
        let url = self.worlds(&format!("/v1/{realm_id}/join/pc"));
        let json = self.execute(Call::get(url).timeouts(5000, 30_000), false)?;
        Ok(RealmsJoinInformation::parse(&json))
    }

    /// `initializeRealm`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn initialize_realm(
        &self,
        realm_id: i64,
        name: &str,
        motd: &str,
    ) -> Result<(), RealmsServiceError> {
        let body = to_json(&RealmsDescriptionDto {
            name: Some(name.to_owned()),
            description: motd.to_owned(),
        })?;
        let url = self.worlds(&format!("/{realm_id}/initialize"));
        self.execute(Call::post(url, body).timeouts(5000, 10_000), false)
            .map(drop)
    }

    /// `hasParentalConsent`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn has_parental_consent(&self) -> Result<bool, RealmsServiceError> {
        let json = self.execute(Call::get(self.url("mco/available", None)), false)?;
        Ok(parse_boolean(&json))
    }

    /// `clientCompatible`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`]; an unknown answer is
    /// [`RealmsError::unknown_compatibility_response`].
    pub fn client_compatible(&self) -> Result<CompatibleVersionResponse, RealmsServiceError> {
        let response = self.execute(Call::get(self.url("mco/client/compatible", None)), false)?;
        match response.as_str() {
            "COMPATIBLE" => Ok(CompatibleVersionResponse::Compatible),
            "OUTDATED" => Ok(CompatibleVersionResponse::Outdated),
            "OTHER" => Ok(CompatibleVersionResponse::Other),
            _ => Err(RealmsError::unknown_compatibility_response(&response).into()),
        }
    }

    /// `uninvite`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn uninvite(&self, realm_id: i64, profile_id: Uuid) -> Result<(), RealmsServiceError> {
        let url = self.url(
            &format!("invites/{realm_id}/invite/{}", undashed(profile_id)),
            None,
        );
        self.execute(Call::delete(url), false).map(drop)
    }

    /// `uninviteMyselfFrom`: leave someone else's Realm.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn uninvite_myself_from(&self, realm_id: i64) -> Result<(), RealmsServiceError> {
        let url = self.url(&format!("invites/{realm_id}"), None);
        self.execute(Call::delete(url), false).map(drop)
    }

    /// `invite`: the Realm's players after inviting `profile_name`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn invite(
        &self,
        realm_id: i64,
        profile_name: &str,
    ) -> Result<Vec<PlayerInfo>, RealmsServiceError> {
        let body = to_json(&OutboundPlayer {
            name: Some(profile_name.to_owned()),
            uuid: None,
        })?;
        let url = self.url(&format!("invites/{realm_id}"), None);
        let json = self.execute(Call::post(url, body), false)?;
        Ok(RealmsServer::parse(&json).players)
    }

    /// `inviteCodes`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn invite_codes(&self, realm_id: i64) -> Result<InviteCodeList, RealmsServiceError> {
        let url = self.environment.frontend_v2(
            "api/v1.0/invite/codes",
            Some(&format!("realmId={realm_id}")),
        );
        let json = self.execute(self.frontend_v2(Call::get(url)), false)?;
        Ok(InviteCodeList::parse(&json))
    }

    fn invite_code_body(
        code: Option<&str>,
        realm_id: i64,
        enabled: bool,
        expiration: Option<SystemTime>,
    ) -> Result<String, RealmsServiceError> {
        to_json(&InviteCodeRequestDto {
            code: code.map(ToOwned::to_owned),
            realm_id,
            enabled,
            expiration_date: expiration.map(super::json::to_epoch_millis),
        })
    }

    /// `createInviteCode`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn create_invite_code(
        &self,
        realm_id: i64,
        enabled: bool,
        expiration: Option<SystemTime>,
    ) -> Result<(), RealmsServiceError> {
        let body = Self::invite_code_body(None, realm_id, enabled, expiration)?;
        let url = self.environment.frontend_v2("api/v1.0/invite/codes", None);
        self.execute(self.frontend_v2(Call::post(url, body)), false)
            .map(drop)
    }

    /// `updateInviteCode`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn update_invite_code(
        &self,
        realm_id: i64,
        code: &str,
        enabled: bool,
        expiration: Option<SystemTime>,
    ) -> Result<(), RealmsServiceError> {
        let body = Self::invite_code_body(Some(code), realm_id, enabled, expiration)?;
        let url = self
            .environment
            .frontend_v2("api/v1.0/invite/codes/update", None);
        self.execute(self.frontend_v2(Call::post(url, body)), false)
            .map(drop)
    }

    /// `deleteInviteCode`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn delete_invite_code(&self, code: &str) -> Result<(), RealmsServiceError> {
        let url = self
            .environment
            .frontend_v2(&format!("api/v1.0/invite/codes/delete/{code}"), None);
        self.execute(self.frontend_v2(Call::delete(url)), false)
            .map(drop)
    }

    /// `redeemInviteCode`: join a Realm with a code. The trimmed code is appended to the URL
    /// quoted as a path segment (vanilla appends it raw).
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn redeem_invite_code(&self, code: &str) -> Result<(), RealmsServiceError> {
        let url = format!(
            "{}/{}",
            self.environment
                .frontend_v2("api/v1.0/invite/codes/use", None),
            url::quote_path(code.trim()).replace('/', "%2F")
        );
        let call = self
            .frontend_v2(Call::post(url, ""))
            .header("Accept", "application/json");
        self.execute(call, false).map(drop)
    }

    /// `backupsFor`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn backups_for(&self, realm_id: i64) -> Result<BackupList, RealmsServiceError> {
        let json = self.execute(
            Call::get(self.worlds(&format!("/{realm_id}/backups"))),
            false,
        )?;
        Ok(BackupList::parse(&json))
    }

    fn slot_update(
        &self,
        slot_id: i32,
        options: &RealmsWorldOptions,
        settings: &[RealmsSetting],
    ) -> RealmsSlotUpdateDto {
        RealmsSlotUpdateDto::new(
            slot_id,
            options,
            RealmsSetting::is_hardcore(settings),
            &*self.translator,
        )
    }

    /// `updateConfiguration`: name, description, region and one slot at once. No region
    /// preference sends automatic-for-the-player.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    #[allow(clippy::too_many_arguments)]
    pub fn update_configuration(
        &self,
        realm_id: i64,
        name: &str,
        description: &str,
        region_selection_preference: Option<RegionSelectionPreferenceDto>,
        slot_id: i32,
        options: &RealmsWorldOptions,
        settings: &[RealmsSetting],
    ) -> Result<(), RealmsServiceError> {
        let preference = region_selection_preference.unwrap_or(RegionSelectionPreferenceDto::new(
            RegionSelectionPreference::DEFAULT_SELECTION,
            None,
        ));
        let body = to_json(&RealmsConfigurationDto {
            options: self.slot_update(slot_id, options, settings),
            settings: settings.to_vec(),
            region_selection_preference: Some(preference),
            description: Some(RealmsDescriptionDto {
                name: Some(name.to_owned()),
                description: description.to_owned(),
            }),
        })?;
        let url = self.worlds(&format!("/{realm_id}/configuration"));
        self.execute(Call::post(url, body), false).map(drop)
    }

    /// `updateSlot`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn update_slot(
        &self,
        realm_id: i64,
        slot_id: i32,
        options: &RealmsWorldOptions,
        settings: &[RealmsSetting],
    ) -> Result<(), RealmsServiceError> {
        let body = to_json(&self.slot_update(slot_id, options, settings))?;
        let url = self.worlds(&format!("/{realm_id}/slot/{slot_id}"));
        self.execute(Call::post(url, body), false).map(drop)
    }

    /// `switchSlot`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn switch_slot(&self, realm_id: i64, slot: i32) -> Result<bool, RealmsServiceError> {
        let url = self.worlds(&format!("/{realm_id}/slot/{slot}"));
        Ok(parse_boolean(&self.execute(Call::put(url, ""), false)?))
    }

    /// `restoreWorld` (40 s connect, 10 min read).
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn restore_world(&self, realm_id: i64, backup_id: &str) -> Result<(), RealmsServiceError> {
        let url = self.url(
            &format!("worlds/{realm_id}/backups"),
            Some(&format!("backupId={backup_id}")),
        );
        self.execute(Call::put(url, "").timeouts(40_000, 600_000), false)
            .map(drop)
    }

    /// `fetchWorldTemplates`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn fetch_world_templates(
        &self,
        page: i32,
        page_size: i32,
        kind: WorldType,
    ) -> Result<WorldTemplatePaginatedList, RealmsServiceError> {
        let url = self.url(
            &format!("worlds/templates/{}", kind.name()),
            Some(&format!("page={page}&pageSize={page_size}")),
        );
        let json = self.execute(Call::get(url), false)?;
        Ok(WorldTemplatePaginatedList::parse(&json))
    }

    /// `putIntoMinigameMode`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn put_into_minigame_mode(
        &self,
        realm_id: i64,
        minigame_id: &str,
    ) -> Result<bool, RealmsServiceError> {
        let url = self.worlds(&format!("/minigames/{minigame_id}/{realm_id}"));
        Ok(parse_boolean(&self.execute(Call::put(url, ""), false)?))
    }

    /// `op`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn op(&self, realm_id: i64, profile_id: Uuid) -> Result<Ops, RealmsServiceError> {
        let url = self.url(&format!("ops/{realm_id}/{}", undashed(profile_id)), None);
        Ok(Ops::parse(&self.execute(Call::post(url, ""), false)?))
    }

    /// `deop`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn deop(&self, realm_id: i64, profile_id: Uuid) -> Result<Ops, RealmsServiceError> {
        let url = self.url(&format!("ops/{realm_id}/{}", undashed(profile_id)), None);
        Ok(Ops::parse(&self.execute(Call::delete(url), false)?))
    }

    /// `open`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn open(&self, realm_id: i64) -> Result<bool, RealmsServiceError> {
        let url = self.worlds(&format!("/{realm_id}/open"));
        Ok(parse_boolean(&self.execute(Call::put(url, ""), false)?))
    }

    /// `close`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn close(&self, realm_id: i64) -> Result<bool, RealmsServiceError> {
        let url = self.worlds(&format!("/{realm_id}/close"));
        Ok(parse_boolean(&self.execute(Call::put(url, ""), false)?))
    }

    /// `resetWorldWithTemplate` (30 s connect, 80 s read).
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`]; a template id that isn't a number fails before any request
    /// (vanilla's `Long.valueOf` throws).
    pub fn reset_world_with_template(
        &self,
        realm_id: i64,
        world_template_id: &str,
    ) -> Result<bool, RealmsServiceError> {
        let template_id = world_template_id.parse::<i64>().map_err(|_| {
            RealmsServiceError::connectivity(&format!("For input string: \"{world_template_id}\""))
        })?;
        let body = to_json(&RealmsWorldResetDto {
            seed: None,
            world_template_id: template_id,
            level_type: -1,
            generate_structures: false,
            experiments: Vec::new(),
        })?;
        let url = self.worlds(&format!("/{realm_id}/reset"));
        let json = self.execute(Call::post(url, body).timeouts(30_000, 80_000), false)?;
        Ok(parse_boolean(&json))
    }

    /// `subscriptionFor`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn subscription_for(&self, realm_id: i64) -> Result<Subscription, RealmsServiceError> {
        let url = self.url(&format!("subscriptions/{realm_id}"), None);
        Ok(Subscription::parse(&self.execute(Call::get(url), false)?))
    }

    /// `pendingInvitesCount`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn pending_invites_count(&self) -> Result<usize, RealmsServiceError> {
        Ok(self.pending_invites()?.pending_invites.len())
    }

    /// `pendingInvites`: without those from blocked owners ([`Self::with_block_list`]).
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn pending_invites(&self) -> Result<PendingInvitesList, RealmsServiceError> {
        let json = self.execute(Call::get(self.url("invites/pending", None)), false)?;
        let mut list = PendingInvitesList::parse(&json);
        if let Some(blocked) = &self.blocked {
            list.pending_invites
                .retain(|invite| !blocked(invite.realm_owner_uuid));
        }
        Ok(list)
    }

    /// `acceptInvitation`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn accept_invitation(&self, invitation_id: &str) -> Result<(), RealmsServiceError> {
        let url = self.url(&format!("invites/accept/{invitation_id}"), None);
        self.execute(Call::put(url, ""), false).map(drop)
    }

    /// `rejectInvitation`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn reject_invitation(&self, invitation_id: &str) -> Result<(), RealmsServiceError> {
        let url = self.url(&format!("invites/reject/{invitation_id}"), None);
        self.execute(Call::put(url, ""), false).map(drop)
    }

    /// `requestDownloadInfo`: the slot's world download. Under `download_v2` a `ContentV2`
    /// download session, which must be `Ready`. See
    /// [`super::task::download_info_with_retries`] for the retrying loop.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn request_download_info(
        &self,
        realm_id: i64,
        slot_id: i32,
    ) -> Result<WorldDownload, RealmsServiceError> {
        if self.is_content_v2_download_enabled() {
            return self.request_content_v2_download_info(realm_id, slot_id);
        }
        let url = self.worlds(&format!("/{realm_id}/slot/{slot_id}/download"));
        let json = self.execute(Call::get(url), false)?;
        WorldDownload::parse(&json).map_err(|error| {
            melon_base::warn!("Could not parse WorldDownload: {error}");
            RealmsError::download_failed().into()
        })
    }

    /// `requestContentV2DownloadInfo`.
    fn request_content_v2_download_info(
        &self,
        realm_id: i64,
        slot_id: i32,
    ) -> Result<WorldDownload, RealmsServiceError> {
        let resource = format!("api/v1.0/realms/{realm_id}/slots/{slot_id}/download/latest");
        let call = self.content_v2(&resource, Some("type=Vanilla"), String::new());
        let json = self.execute(call, true)?;
        match crate::realms::json::gson_from_str::<DownloadSessionResponseDto>(&json) {
            Ok(dto) => {
                let result = dto.and_then(|dto| dto.result);
                if let Some(result) = &result
                    && result.status.as_deref() == Some("Ready")
                    && let Some(download_url) = &result.download_url
                {
                    return Ok(WorldDownload {
                        download_link: download_url.clone(),
                        resource_pack_url: result.resource_pack_url.clone().unwrap_or_default(),
                        resource_pack_hash: result.resource_pack_hash.clone().unwrap_or_default(),
                    });
                }
                melon_base::warn!(
                    "Realms download session was not ready: {:?}",
                    result.and_then(|result| result.status)
                );
            }
            Err(error) => melon_base::warn!("Could not parse Realms download session: {error}"),
        }
        Err(RealmsError::download_failed().into())
    }

    /// `requestUploadInfo`: the legacy upload's endpoint and token, reusing and caching the
    /// Realm's token (`UploadTokenCache`).
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn request_upload_info(
        &self,
        realm_id: i64,
    ) -> Result<Option<UploadInfo>, RealmsServiceError> {
        let url = self.worlds(&format!("/{realm_id}/backups/upload"));
        let token = token_cache::get(realm_id);
        let body = UploadInfo::create_request(token.as_deref());
        let info = UploadInfo::parse(&self.execute(Call::put(url, body), false)?);
        if let Some(info) = &info {
            token_cache::put(realm_id, info.token.clone());
        }
        Ok(info)
    }

    /// `createContentV2UploadSession`: the raw session answer (2xx required).
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`]; its `retry_after_header` carries the answer's
    /// `Retry-After`.
    pub fn create_content_v2_upload_session(
        &self,
        realm_id: i64,
        slot_id: i32,
        archive_format: &str,
    ) -> Result<String, RealmsServiceError> {
        let resource = format!("api/v1.0/realms/{realm_id}/slots/{slot_id}/upload");
        let body = serde_json::json!({ "archiveFormat": archive_format }).to_string();
        self.execute(self.content_v2(&resource, None, body), true)
    }

    /// `agreeToTos`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn agree_to_tos(&self) -> Result<(), RealmsServiceError> {
        self.execute(Call::post(self.url("mco/tos/agreed", None), ""), false)
            .map(drop)
    }

    /// `getNews` (5 s connect, 10 s read).
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn get_news(&self) -> Result<RealmsNews, RealmsServiceError> {
        let call = Call::get(self.url("mco/v1/news", None)).timeouts(5000, 10_000);
        Ok(RealmsNews::parse(&self.execute(call, false)?))
    }

    /// `sendPingResults`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn send_ping_results(&self, ping_result: &PingResult) -> Result<(), RealmsServiceError> {
        let body = to_json(ping_result)?;
        self.execute(Call::post(self.url("regions/ping/stat", None), body), false)
            .map(drop)
    }

    /// `trialAvailable`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn trial_available(&self) -> Result<bool, RealmsServiceError> {
        Ok(parse_boolean(
            &self.execute(Call::get(self.url("trial", None)), false)?,
        ))
    }

    /// `deleteRealm`.
    ///
    /// # Errors
    ///
    /// See [`RealmsServiceError`].
    pub fn delete_realm(&self, realm_id: i64) -> Result<(), RealmsServiceError> {
        self.execute(Call::delete(self.worlds(&format!("/{realm_id}"))), false)
            .map(drop)
    }
}

/// `Request.getRetryAfterHeader`: `Integer.valueOf` of the header, else 5.
fn retry_after_seconds(header: Option<&str>) -> i64 {
    header
        .and_then(|value| value.parse::<i32>().ok())
        .map_or(5, i64::from)
}

/// `RealmsClient.execute`'s handling of an answer: 503 and 277 ask for a retry
/// (`RetryCallException`); with `require_ok` anything else not 2xx is a bare error carrying
/// `Retry-After`; otherwise 2xx is the text, 401 an authentication error (`WWW-Authenticate`),
/// an HTML body its `<body>`, else [`RealmsError::parse`].
///
/// # Errors
///
/// As described.
pub fn map_response(
    response: &HttpResponse,
    require_ok: bool,
) -> Result<String, RealmsServiceError> {
    let status = i32::from(response.status);
    let retry_after_header = if require_ok {
        response.header("Retry-After").map(ToOwned::to_owned)
    } else {
        None
    };
    if status == 503 || status == 277 {
        let pause = retry_after_seconds(response.header("Retry-After"));
        return Err(RealmsServiceError::retry_call(
            pause,
            status,
            retry_after_header,
        ));
    }
    let ok = (200..300).contains(&status);
    if require_ok && !ok {
        return Err(RealmsServiceError::with_retry_after(
            RealmsError::no_payload(status),
            retry_after_header,
        ));
    }
    if ok {
        return Ok(response.body.clone());
    }
    if status == 401 {
        let header = response.header("WWW-Authenticate").map(ToOwned::to_owned);
        melon_base::info!(
            "Could not authorize you against Realms server: {}",
            header.as_deref().unwrap_or("null")
        );
        return Err(RealmsError::Authentication { message: header }.into());
    }
    if response
        .header("Content-Type")
        .is_some_and(|content_type| content_type.starts_with("text/html"))
    {
        return Err(RealmsError::html_payload(status, &response.body).into());
    }
    Err(RealmsError::parse(status, &response.body).into())
}

#[cfg(test)]
mod tests;

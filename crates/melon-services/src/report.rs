//! Abuse reports: authlib's `AbuseReportRequest` / `minecraft.report` shapes and vanilla's `AbuseReportSender`.

use crate::error::ClientError;
use serde::Serialize;
use std::fmt;
use std::time::SystemTime;
use uuid::Uuid;

/// `AbuseReportLimits`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AbuseReportLimits {
    /// `maxOpinionCommentsLength` (UTF-16 units, as Java's `String.length`).
    pub max_opinion_comments_length: usize,
    /// `maxReportedMessageCount`.
    pub max_reported_message_count: usize,
    /// `maxEvidenceMessageCount`.
    pub max_evidence_message_count: usize,
    /// `leadingContextMessageCount`.
    pub leading_context_message_count: usize,
    /// `trailingContextMessageCount`.
    pub trailing_context_message_count: usize,
}

impl AbuseReportLimits {
    /// `AbuseReportLimits.DEFAULTS` (what `getAbuseReportLimits` returns).
    pub const DEFAULTS: Self = Self {
        max_opinion_comments_length: 1000,
        max_reported_message_count: 4,
        max_evidence_message_count: 40,
        leading_context_message_count: 9,
        trailing_context_message_count: 0,
    };
}

/// Vanilla's `ReportType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReportType {
    /// `CHAT`.
    Chat,
    /// `SKIN`.
    Skin,
    /// `USERNAME`.
    Username,
}

impl ReportType {
    /// `backendName`: the request's `reportType`.
    #[must_use]
    pub fn backend_name(self) -> &'static str {
        match self {
            Self::Chat => "CHAT",
            Self::Skin => "SKIN",
            Self::Username => "USERNAME",
        }
    }
}

/// `ReportedEntity`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportedEntity {
    /// `profileId`.
    #[serde(serialize_with = "crate::json::uuid_undashed::serialize")]
    pub profile_id: Uuid,
}

/// `ReportChatMessage`: one message of a chat report's evidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportChatMessage {
    /// `index`: the sender's `SignedMessageLink.index`.
    pub index: i32,
    /// `profileId`: the sender.
    #[serde(serialize_with = "crate::json::uuid_undashed::serialize")]
    pub profile_id: Uuid,
    /// `sessionId`: the sender's chat session.
    #[serde(serialize_with = "crate::json::uuid_undashed::serialize")]
    pub session_id: Uuid,
    /// `timestamp`.
    #[serde(serialize_with = "crate::json::instant::serialize")]
    pub timestamp: SystemTime,
    /// `salt`.
    pub salt: i64,
    /// `lastSeen`: the last-seen messages' signatures.
    #[serde(serialize_with = "crate::json::bytes::serialize")]
    pub last_seen: Vec<Vec<u8>>,
    /// `message`: the signed content.
    pub message: String,
    /// `signature`; left out for an unsigned message.
    #[serde(
        serialize_with = "crate::json::bytes::serialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub signature: Option<Vec<u8>>,
    /// `messageReported`: picked by the player rather than context.
    pub message_reported: bool,
}

/// `ReportEvidence`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ReportEvidence {
    /// `messages`, oldest first.
    pub messages: Vec<ReportChatMessage>,
}

/// `AbuseReport`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AbuseReport {
    /// `opinionComments`.
    pub opinion_comments: String,
    /// `reason`: a `ReportReason` backend name; none for a name report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// `evidence`: only chat reports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<ReportEvidence>,
    /// `skinUrl`: only skin reports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skin_url: Option<String>,
    /// `reportedEntity`.
    pub reported_entity: ReportedEntity,
    /// `createdTime`.
    #[serde(serialize_with = "crate::json::instant::serialize")]
    pub created_time: SystemTime,
}

impl AbuseReport {
    /// `AbuseReport.name`.
    #[must_use]
    pub fn name(opinion_comments: String, reported: Uuid, created_time: SystemTime) -> Self {
        Self {
            opinion_comments,
            reason: None,
            evidence: None,
            skin_url: None,
            reported_entity: ReportedEntity {
                profile_id: reported,
            },
            created_time,
        }
    }

    /// `AbuseReport.skin`.
    #[must_use]
    pub fn skin(
        opinion_comments: String,
        reason: String,
        skin_url: Option<String>,
        reported: Uuid,
        created_time: SystemTime,
    ) -> Self {
        Self {
            reason: Some(reason),
            skin_url,
            ..Self::name(opinion_comments, reported, created_time)
        }
    }

    /// `AbuseReport.chat`.
    #[must_use]
    pub fn chat(
        opinion_comments: String,
        reason: String,
        evidence: ReportEvidence,
        reported: Uuid,
        created_time: SystemTime,
    ) -> Self {
        Self {
            reason: Some(reason),
            evidence: Some(evidence),
            ..Self::name(opinion_comments, reported, created_time)
        }
    }
}

/// `AbuseReportRequest.ClientInfo`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    /// `clientVersion`.
    pub client_version: String,
    /// `locale`: a BCP 47 language tag.
    pub locale: String,
}

/// `AbuseReportRequest.ThirdPartyServerInfo`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ThirdPartyServerInfo {
    /// `address`: the server address as typed.
    pub address: String,
}

/// `AbuseReportRequest.RealmInfo`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RealmInfo {
    /// `realmId` (the realm's numeric id as text).
    pub realm_id: String,
    /// `slotId`.
    pub slot_id: i32,
}

/// `AbuseReportRequest`: the `sendReport` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AbuseReportRequest {
    /// `version`.
    pub version: i32,
    /// `id`: the report's id.
    #[serde(serialize_with = "crate::json::uuid_undashed::serialize")]
    pub id: Uuid,
    /// `report`.
    pub report: AbuseReport,
    /// `clientInfo`.
    pub client_info: ClientInfo,
    /// `thirdPartyServerInfo`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub third_party_server_info: Option<ThirdPartyServerInfo>,
    /// `realmInfo`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub realm_info: Option<RealmInfo>,
    /// `reportType`: [`ReportType::backend_name`].
    pub report_type: String,
}

impl AbuseReportRequest {
    /// The `version` `AbuseReportSender.Services.send` sends.
    pub const VERSION: i32 = 1;

    /// `AbuseReportSender.Services.send`'s request.
    #[must_use]
    pub fn new(
        id: Uuid,
        report_type: ReportType,
        report: AbuseReport,
        environment: &ReportEnvironment,
    ) -> Self {
        Self {
            version: Self::VERSION,
            id,
            report,
            client_info: environment.client_info(),
            third_party_server_info: environment.third_party_server_info(),
            realm_info: environment.realm_info(),
            report_type: report_type.backend_name().to_owned(),
        }
    }
}

/// Vanilla's `ReportEnvironment.Server`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportServer {
    /// `ThirdParty`: a server by address.
    ThirdParty {
        /// The address as typed.
        ip: String,
    },
    /// `Realm`.
    Realm {
        /// `RealmsServer.id`.
        realm_id: i64,
        /// `RealmsServer.activeSlot`.
        slot_id: i32,
    },
}

/// Vanilla's `ReportEnvironment`.
///
/// Vanilla reads the locale from the JVM (`Locale.getDefault().toLanguageTag()`, the
/// system's, not the game language); here the caller passes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportEnvironment {
    /// The game version id, with ` (modded)` appended for a modified client (`getClientVersion`).
    pub client_version: String,
    /// The system locale as a BCP 47 tag, such as `en-US`.
    pub locale: String,
    /// Where the reported player was; `None` in singleplayer.
    pub server: Option<ReportServer>,
}

impl ReportEnvironment {
    /// `clientInfo`.
    #[must_use]
    pub fn client_info(&self) -> ClientInfo {
        ClientInfo {
            client_version: self.client_version.clone(),
            locale: self.locale.clone(),
        }
    }

    /// `thirdPartyServerInfo`.
    #[must_use]
    pub fn third_party_server_info(&self) -> Option<ThirdPartyServerInfo> {
        match &self.server {
            Some(ReportServer::ThirdParty { ip }) => Some(ThirdPartyServerInfo {
                address: ip.clone(),
            }),
            _ => None,
        }
    }

    /// `realmInfo`.
    #[must_use]
    pub fn realm_info(&self) -> Option<RealmInfo> {
        match self.server {
            Some(ReportServer::Realm { realm_id, slot_id }) => Some(RealmInfo {
                realm_id: realm_id.to_string(),
                slot_id,
            }),
            _ => None,
        }
    }
}

/// Why a report wasn't sent, as `AbuseReportSender` / `AbstractReportScreen` word it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportSendError {
    /// `gui.abuseReport.send.service_unavailable`.
    ServiceUnavailable,
    /// `gui.abuseReport.send.http_error`.
    HttpError,
    /// `gui.abuseReport.send.json_error`.
    JsonError,
    /// `gui.abuseReport.send.error_message` with the service's message.
    ErrorMessage(String),
    /// `gui.abuseReport.send.generic_error`: anything else.
    Generic,
}

impl ReportSendError {
    /// `getHttpErrorDescription` / `getErrorDescription`.
    #[must_use]
    pub fn from_client_error(error: &ClientError) -> Self {
        match error {
            ClientError::Http(http) => Self::ErrorMessage(http.message()),
            ClientError::ServiceUnavailable(_) => Self::ServiceUnavailable,
            ClientError::Json(_) => Self::JsonError,
        }
    }

    /// The translation key.
    #[must_use]
    pub fn translation_key(&self) -> &'static str {
        match self {
            Self::ServiceUnavailable => "gui.abuseReport.send.service_unavailable",
            Self::HttpError => "gui.abuseReport.send.http_error",
            Self::JsonError => "gui.abuseReport.send.json_error",
            Self::ErrorMessage(_) => "gui.abuseReport.send.error_message",
            Self::Generic => "gui.abuseReport.send.generic_error",
        }
    }

    /// The translation's `%s` argument, if it has one.
    #[must_use]
    pub fn argument(&self) -> Option<&str> {
        match self {
            Self::ErrorMessage(message) => Some(message),
            _ => None,
        }
    }
}

impl From<&ClientError> for ReportSendError {
    fn from(error: &ClientError) -> Self {
        Self::from_client_error(error)
    }
}

impl fmt::Display for ReportSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.argument() {
            Some(argument) => write!(f, "{} ({argument})", self.translation_key()),
            None => f.write_str(self.translation_key()),
        }
    }
}

impl std::error::Error for ReportSendError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{ErrorResponse, HttpError};
    use serde_json::json;
    use std::time::{Duration, UNIX_EPOCH};

    const REPORTED: Uuid = Uuid::from_u128(0x069a_79f4_44e9_4726_a5be_fca9_0e38_aaf5);
    const SESSION: Uuid = Uuid::from_u128(0x1111_2222_3333_4444_5555_6666_7777_8888);
    const REPORT_ID: Uuid = Uuid::from_u128(0xaaaa_bbbb_cccc_dddd_eeee_ffff_0000_1111);

    fn environment(server: Option<ReportServer>) -> ReportEnvironment {
        ReportEnvironment {
            client_version: "26.3".to_owned(),
            locale: "en-US".to_owned(),
            server,
        }
    }

    fn created() -> SystemTime {
        UNIX_EPOCH + Duration::new(1_796_637_600, 123_456_000)
    }

    #[test]
    fn chat_report_shape() {
        let evidence = ReportEvidence {
            messages: vec![
                ReportChatMessage {
                    index: 3,
                    profile_id: REPORTED,
                    session_id: SESSION,
                    timestamp: UNIX_EPOCH + Duration::from_millis(1_796_637_590_250),
                    salt: -42,
                    last_seen: vec![vec![1, 2, 3], vec![4]],
                    message: "hi".to_owned(),
                    signature: Some(vec![9, 9]),
                    message_reported: true,
                },
                ReportChatMessage {
                    index: 4,
                    profile_id: REPORTED,
                    session_id: SESSION,
                    timestamp: UNIX_EPOCH + Duration::from_secs(1_796_637_591),
                    salt: 0,
                    last_seen: Vec::new(),
                    message: "context".to_owned(),
                    signature: None,
                    message_reported: false,
                },
            ],
        };
        let report = AbuseReport::chat(
            "rude".to_owned(),
            "HATE_SPEECH".to_owned(),
            evidence,
            REPORTED,
            created(),
        );
        let request = AbuseReportRequest::new(
            REPORT_ID,
            ReportType::Chat,
            report,
            &environment(Some(ReportServer::ThirdParty {
                ip: "play.example.net".to_owned(),
            })),
        );
        // Gson writes declared field order and leaves nulls out.
        assert_eq!(
            serde_json::to_string(&request).unwrap(),
            concat!(
                r#"{"version":1,"id":"aaaabbbbccccddddeeeeffff00001111","#,
                r#""report":{"opinionComments":"rude","reason":"HATE_SPEECH","evidence":{"messages":["#,
                r#"{"index":3,"profileId":"069a79f444e94726a5befca90e38aaf5","sessionId":"11112222333344445555666677778888","#,
                r#""timestamp":"2026-12-07T09:59:50.250Z","salt":-42,"lastSeen":["AQID","BA=="],"message":"hi","signature":"CQk=","messageReported":true},"#,
                r#"{"index":4,"profileId":"069a79f444e94726a5befca90e38aaf5","sessionId":"11112222333344445555666677778888","#,
                r#""timestamp":"2026-12-07T09:59:51Z","salt":0,"lastSeen":[],"message":"context","messageReported":false}]},"#,
                r#""reportedEntity":{"profileId":"069a79f444e94726a5befca90e38aaf5"},"createdTime":"2026-12-07T10:00:00.123456Z"},"#,
                r#""clientInfo":{"clientVersion":"26.3","locale":"en-US"},"#,
                r#""thirdPartyServerInfo":{"address":"play.example.net"},"reportType":"CHAT"}"#
            )
        );
    }

    #[test]
    fn name_and_skin_report_shapes() {
        let name = AbuseReportRequest::new(
            REPORT_ID,
            ReportType::Username,
            AbuseReport::name(String::new(), REPORTED, created()),
            &environment(None),
        );
        assert_eq!(
            serde_json::to_value(&name).unwrap(),
            json!({
                "version": 1,
                "id": "aaaabbbbccccddddeeeeffff00001111",
                "report": {
                    "opinionComments": "",
                    "reportedEntity": {"profileId": "069a79f444e94726a5befca90e38aaf5"},
                    "createdTime": "2026-12-07T10:00:00.123456Z"
                },
                "clientInfo": {"clientVersion": "26.3", "locale": "en-US"},
                "reportType": "USERNAME"
            })
        );
        let skin = AbuseReportRequest::new(
            REPORT_ID,
            ReportType::Skin,
            AbuseReport::skin(
                "bad skin".to_owned(),
                "IMAGERY".to_owned(),
                Some("http://textures.minecraft.net/texture/abc".to_owned()),
                REPORTED,
                created(),
            ),
            &environment(Some(ReportServer::Realm {
                realm_id: 1_234_567,
                slot_id: 2,
            })),
        );
        assert_eq!(
            serde_json::to_value(&skin).unwrap(),
            json!({
                "version": 1,
                "id": "aaaabbbbccccddddeeeeffff00001111",
                "report": {
                    "opinionComments": "bad skin",
                    "reason": "IMAGERY",
                    "skinUrl": "http://textures.minecraft.net/texture/abc",
                    "reportedEntity": {"profileId": "069a79f444e94726a5befca90e38aaf5"},
                    "createdTime": "2026-12-07T10:00:00.123456Z"
                },
                "clientInfo": {"clientVersion": "26.3", "locale": "en-US"},
                "realmInfo": {"realmId": "1234567", "slotId": 2},
                "reportType": "SKIN"
            })
        );
    }

    #[test]
    fn send_errors_like_abuse_report_sender() {
        let http = |response: Option<ErrorResponse>| {
            ReportSendError::from(&ClientError::Http(Box::new(HttpError {
                status: 400,
                response,
                retry_after: None,
            })))
        };
        let with_message = http(Some(ErrorResponse {
            error_message: Some("Report rejected".to_owned()),
            ..ErrorResponse::default()
        }));
        assert_eq!(
            with_message.translation_key(),
            "gui.abuseReport.send.error_message"
        );
        assert_eq!(with_message.argument(), Some("Report rejected"));
        assert_eq!(http(None).argument(), Some("Status: 400"));
        assert_eq!(
            ReportSendError::from(&ClientError::ServiceUnavailable(String::new())),
            ReportSendError::ServiceUnavailable
        );
        assert_eq!(
            ReportSendError::from(&ClientError::Json(String::new())).translation_key(),
            "gui.abuseReport.send.json_error"
        );
        assert_eq!(
            ReportSendError::Generic.translation_key(),
            "gui.abuseReport.send.generic_error"
        );
    }

    #[test]
    fn default_limits() {
        assert_eq!(
            AbuseReportLimits::DEFAULTS,
            AbuseReportLimits {
                max_opinion_comments_length: 1000,
                max_reported_message_count: 4,
                max_evidence_message_count: 40,
                leading_context_message_count: 9,
                trailing_context_message_count: 0,
            }
        );
    }
}

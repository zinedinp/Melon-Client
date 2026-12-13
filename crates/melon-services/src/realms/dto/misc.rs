//! The smaller answers: `Ops`, `Subscription`, `RealmsNews`, `RealmsJoinInformation`,
//! `WorldDownload`, `UploadInfo`, `RealmsServerPlayerLists`, `RealmTierConfigurationDto`.

use super::region::{RealmsRegion, ServiceQuality};
use crate::realms::json::{self, JsonError, JsonResult};
use crate::realms::url::ParsedUrl;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// `Ops`: the operators' names after an `op` or `deop`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ops {
    /// `ops`.
    pub ops: BTreeSet<String>,
}

impl Ops {
    /// `Ops.parse`.
    #[must_use]
    pub fn parse(json: &str) -> Self {
        let mut ops = BTreeSet::new();
        let result = (|| -> JsonResult<()> {
            let object = json::parse_object(json)?;
            match object.get("ops") {
                Some(Value::Array(items)) => {
                    for item in items {
                        ops.insert(json::as_string(item)?);
                    }
                }
                Some(_) => {}
                None => return Err(JsonError("Missing ops".into())),
            }
            Ok(())
        })();
        if let Err(error) = result {
            melon_base::warn!("Could not parse Ops: {error}");
        }
        Self { ops }
    }
}

/// `Subscription.SubscriptionType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SubscriptionType {
    /// `NORMAL`.
    #[default]
    Normal,
    /// `RECURRING`.
    Recurring,
}

/// `Subscription`: a Realm's subscription.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subscription {
    /// `startDate`.
    pub start_date: SystemTime,
    /// `daysLeft`.
    pub days_left: i32,
    /// `type` (`subscriptionType`); unknown is normal.
    pub kind: SubscriptionType,
}

impl Subscription {
    /// `Subscription.parse`: the epoch, 0 days, normal when malformed (logged).
    #[must_use]
    pub fn parse(json: &str) -> Self {
        let read = || -> JsonResult<Self> {
            let object = json::parse_object(json)?;
            Ok(Self {
                start_date: json::date_or_epoch(&object, "startDate")?,
                days_left: json::int_or(&object, "daysLeft", 0)?,
                kind: match json::string_or_none(&object, "subscriptionType")?.as_deref() {
                    Some("RECURRING") => SubscriptionType::Recurring,
                    _ => SubscriptionType::Normal,
                },
            })
        };
        read().unwrap_or_else(|error| {
            melon_base::warn!("Could not parse Subscription: {error}");
            Self {
                start_date: UNIX_EPOCH,
                days_left: 0,
                kind: SubscriptionType::Normal,
            }
        })
    }
}

/// `RealmsNews`: the news page, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RealmsNews {
    /// `newsLink`.
    pub news_link: Option<String>,
}

impl RealmsNews {
    /// `RealmsNews.parse`.
    #[must_use]
    pub fn parse(json: &str) -> Self {
        let read = || -> JsonResult<Option<String>> {
            json::uri_or_none(&json::parse_object(json)?, "newsLink")
        };
        Self {
            news_link: read().unwrap_or_else(|error| {
                melon_base::warn!("Could not parse RealmsNews: {error}");
                None
            }),
        }
    }
}

/// `RealmsJoinInformation.RegionData`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinRegionData {
    /// `regionName`.
    #[serde(
        rename = "regionName",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub region: Option<RealmsRegion>,
    /// `serviceQuality`.
    #[serde(
        rename = "serviceQuality",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub service_quality: Option<ServiceQuality>,
}

/// `RealmsJoinInformation`: where to connect, and the Realm's resource pack.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealmsJoinInformation {
    /// `address`: `host:port`; `None` means the connection failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// `resourcePackUrl`.
    #[serde(
        rename = "resourcePackUrl",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub resource_pack_url: Option<String>,
    /// `resourcePackHash`.
    #[serde(
        rename = "resourcePackHash",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub resource_pack_hash: Option<String>,
    /// `regionData` (`sessionRegionData`).
    #[serde(
        rename = "sessionRegionData",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub region_data: Option<JoinRegionData>,
}

impl RealmsJoinInformation {
    /// `RealmsJoinInformation.parse`: `EMPTY` (logged) when malformed.
    #[must_use]
    pub fn parse(json: &str) -> Self {
        match crate::realms::json::gson_from_str::<Self>(json) {
            Ok(Some(information)) => information,
            Ok(None) => {
                melon_base::warn!("Could not parse RealmsServerAddress: {json}");
                Self::default()
            }
            Err(error) => {
                melon_base::warn!("Could not parse RealmsServerAddress: {error}");
                Self::default()
            }
        }
    }

    /// `GetServerDetailsTask`'s check: both a pack URL and its hash.
    #[must_use]
    pub fn requires_resource_pack(&self) -> bool {
        self.resource_pack_url.is_some() && self.resource_pack_hash.is_some()
    }
}

/// `WorldDownload`: where a slot's world (and resource pack) can be downloaded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorldDownload {
    /// `downloadLink`.
    pub download_link: String,
    /// `resourcePackUrl`; empty when none.
    pub resource_pack_url: String,
    /// `resourcePackHash`; empty when none.
    pub resource_pack_hash: String,
}

impl WorldDownload {
    /// `WorldDownload.parse`: text that isn't a JSON object fails (vanilla throws); malformed
    /// fields give empty links (logged).
    ///
    /// # Errors
    ///
    /// When the text isn't a JSON object.
    pub fn parse(json: &str) -> Result<Self, String> {
        let object = json::parse_object(json).map_err(|e| e.0)?;
        let read = || -> JsonResult<Self> {
            Ok(Self {
                download_link: json::string_or(&object, "downloadLink", "")?,
                resource_pack_url: json::string_or(&object, "resourcePackUrl", "")?,
                resource_pack_hash: json::string_or(&object, "resourcePackHash", "")?,
            })
        };
        Ok(read().unwrap_or_else(|error| {
            melon_base::warn!("Could not parse WorldDownload: {error}");
            Self::default()
        }))
    }
}

/// `UploadInfo`: where and with which token the legacy upload goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadInfo {
    /// `worldClosed`: the Realm must be closed for an upload.
    pub world_closed: bool,
    /// `token`.
    pub token: Option<String>,
    /// `uploadEndpoint`, with its scheme and port filled in.
    pub upload_endpoint: String,
}

/// `UploadInfo.DEFAULT_PORT`.
const DEFAULT_UPLOAD_PORT: u16 = 8080;

impl UploadInfo {
    /// `UploadInfo.parse`: `None` (logged) without a usable endpoint.
    #[must_use]
    pub fn parse(json: &str) -> Option<Self> {
        let read = || -> JsonResult<Option<Self>> {
            let object = json::parse_object(json)?;
            let Some(endpoint) = json::string_or_none(&object, "uploadEndpoint")? else {
                return Ok(None);
            };
            let port = json::int_or(&object, "port", -1)?;
            let Some(upload_endpoint) = Self::assemble_uri(&endpoint, port) else {
                return Ok(None);
            };
            Ok(Some(Self {
                world_closed: json::bool_or(&object, "worldClosed", false)?,
                token: json::string_or_none(&object, "token")?,
                upload_endpoint,
            }))
        };
        read()
            .inspect_err(|error| melon_base::warn!("Could not parse UploadInfo: {error}"))
            .ok()
            .flatten()
    }

    /// `assembleUri`: `http://` when the endpoint has no scheme; the port override, else the
    /// endpoint's, else 8080.
    #[must_use]
    pub fn assemble_uri(endpoint: &str, port_override: i32) -> Option<String> {
        let has_scheme = {
            let bytes = endpoint.as_bytes();
            bytes.first().is_some_and(u8::is_ascii_alphabetic)
                && endpoint.find(':').is_some_and(|colon| {
                    colon >= 2
                        && endpoint[1..colon]
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-+.".contains(&b))
                })
        };
        let with_scheme = if has_scheme {
            endpoint.to_owned()
        } else {
            format!("http://{endpoint}")
        };
        let Some(mut url) = ParsedUrl::parse(&with_scheme) else {
            melon_base::warn!("Failed to parse URI {with_scheme}");
            return None;
        };
        let port = match u16::try_from(port_override) {
            Ok(port) => Some(port),
            Err(_) if port_override == -1 => Some(url.port.unwrap_or(DEFAULT_UPLOAD_PORT)),
            Err(_) => {
                melon_base::warn!("Failed to parse URI {with_scheme}: port {port_override}");
                return None;
            }
        };
        url.port = port;
        Some(url.to_string())
    }

    /// `createRequest(token)`: `{"token": …}`, or `{}`.
    #[must_use]
    pub fn create_request(upload_token: Option<&str>) -> String {
        match upload_token {
            Some(token) => serde_json::json!({ "token": token }).to_string(),
            None => "{}".to_owned(),
        }
    }

    /// `uploadEndpoint.resolve("/upload/<realm>/<slot>")` (`FileUpload.requestUpload`).
    #[must_use]
    pub fn upload_url(&self, realm_id: i64, slot_id: i32) -> String {
        match ParsedUrl::parse(&self.upload_endpoint) {
            Some(url) => format!(
                "{}://{}/upload/{realm_id}/{slot_id}",
                url.scheme,
                url.authority()
            ),
            None => format!("{}/upload/{realm_id}/{slot_id}", self.upload_endpoint),
        }
    }
}

/// `RealmsServerPlayerLists`: who is online on each Realm.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RealmsServerPlayerLists {
    /// `servers`: Realm id to player UUIDs, the local player left out.
    pub servers: HashMap<i64, Vec<Uuid>>,
}

impl RealmsServerPlayerLists {
    /// `RealmsServerPlayerLists.parse`: `local_player` is left out of every list
    /// (`isLocalPlayer`).
    #[must_use]
    pub fn parse(json: &str, local_player: Option<Uuid>) -> Self {
        let mut servers = HashMap::new();
        let result = (|| -> JsonResult<()> {
            let object = json::parse_object(json)?;
            let Some(Value::Array(lists)) = object.get("lists") else {
                return Ok(());
            };
            for node in lists {
                let node = json::as_object(node)?;
                let players = match json::string_or_none(node, "playerList")? {
                    Some(text) => match json::parse(&text)? {
                        Value::Array(entries) => entries
                            .iter()
                            .filter_map(Value::as_object)
                            .map(|entry| json::uuid_or_none(entry, "playerId"))
                            .filter_map(Result::transpose)
                            .filter(|id| id.as_ref().map_or(true, |id| Some(*id) != local_player))
                            .collect::<JsonResult<Vec<_>>>()?,
                        _ => Vec::new(),
                    },
                    None => Vec::new(),
                };
                servers.insert(json::long_or(node, "serverId", -1)?, players);
            }
            Ok(())
        })();
        if let Err(error) = result {
            melon_base::warn!("Could not parse RealmsServerPlayerLists: {error}");
        }
        Self { servers }
    }

    /// `getProfileResultsFor`.
    #[must_use]
    pub fn players_for(&self, server_id: i64) -> &[Uuid] {
        self.servers.get(&server_id).map_or(&[], Vec::as_slice)
    }
}

/// `RealmTierConfigurationDto.RealmTierRangeDto`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealmTierRangeDto {
    /// `min`.
    #[serde(default)]
    pub min: i32,
    /// `max`.
    #[serde(default)]
    pub max: i32,
    /// `defaultValue`.
    #[serde(rename = "defaultValue", default)]
    pub default_value: i32,
    /// `current`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<i32>,
}

/// `RealmTierConfigurationDto`: the render and simulation distances the Realm's tier allows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealmTierConfigurationDto {
    /// `renderDistance`.
    #[serde(rename = "renderDistance")]
    pub render_distance: RealmTierRangeDto,
    /// `simDistance`.
    #[serde(rename = "simDistance")]
    pub sim_distance: RealmTierRangeDto,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn ops_subscription_news() {
        let ops = Ops::parse(r#"{"ops":["Alice","Bob","Alice"]}"#);
        assert_eq!(ops.ops.len(), 2);
        assert_eq!(Ops::parse(r#"{"ops":null}"#).ops.len(), 0);
        let subscription = Subscription::parse(
            r#"{"startDate":86400000,"daysLeft":30,"subscriptionType":"RECURRING"}"#,
        );
        assert_eq!(
            subscription.start_date,
            UNIX_EPOCH + Duration::from_hours(24)
        );
        assert_eq!(subscription.days_left, 30);
        assert_eq!(subscription.kind, SubscriptionType::Recurring);
        assert_eq!(
            Subscription::parse(r#"{"subscriptionType":"WEIRD"}"#).kind,
            SubscriptionType::Normal
        );
        assert_eq!(Subscription::parse("[]").days_left, 0);
        assert_eq!(
            RealmsNews::parse(r#"{"newsLink":"https://minecraft.net/news"}"#)
                .news_link
                .as_deref(),
            Some("https://minecraft.net/news")
        );
        assert_eq!(RealmsNews::parse(r#"{"newsLink":""}"#).news_link, None);
        assert_eq!(RealmsNews::parse("oops").news_link, None);
    }

    #[test]
    fn join_information() {
        let join = RealmsJoinInformation::parse(
            r#"{"address":"1.2.3.4:25565","resourcePackUrl":"https://pack","resourcePackHash":"abc",
                "sessionRegionData":{"regionName":"EastUs","serviceQuality":2}}"#,
        );
        assert_eq!(join.address.as_deref(), Some("1.2.3.4:25565"));
        assert!(join.requires_resource_pack());
        assert_eq!(
            join.region_data,
            Some(JoinRegionData {
                region: Some(RealmsRegion::EastUs),
                service_quality: Some(ServiceQuality::Good)
            })
        );
        assert_eq!(
            RealmsJoinInformation::parse("null"),
            RealmsJoinInformation::default()
        );
        assert_eq!(
            RealmsJoinInformation::parse("{"),
            RealmsJoinInformation::default()
        );
    }

    #[test]
    fn world_download_and_upload_info() {
        let download = WorldDownload::parse(
            r#"{"downloadLink":"https://dl/world.tar.gz","resourcePackUrl":null}"#,
        )
        .unwrap();
        assert_eq!(download.download_link, "https://dl/world.tar.gz");
        assert_eq!(download.resource_pack_url, "");
        assert!(WorldDownload::parse("[1]").is_err());

        let info = UploadInfo::parse(
            r#"{"worldClosed":true,"token":"tok","uploadEndpoint":"upload.realms.net","port":443}"#,
        )
        .unwrap();
        assert!(info.world_closed);
        assert_eq!(info.token.as_deref(), Some("tok"));
        assert_eq!(info.upload_endpoint, "http://upload.realms.net:443");
        assert_eq!(
            info.upload_url(5, 2),
            "http://upload.realms.net:443/upload/5/2"
        );
        assert_eq!(
            UploadInfo::assemble_uri("https://up.net/base", -1).as_deref(),
            Some("https://up.net:8080/base")
        );
        assert_eq!(
            UploadInfo::assemble_uri("https://up.net:9000", -1).as_deref(),
            Some("https://up.net:9000")
        );
        assert_eq!(UploadInfo::parse(r#"{"worldClosed":true}"#), None);
        assert_eq!(UploadInfo::create_request(None), "{}");
        assert_eq!(UploadInfo::create_request(Some("t")), r#"{"token":"t"}"#);
    }

    #[test]
    fn player_lists_skip_the_local_player() {
        let me = Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
        let json = r#"{"lists":[
            {"serverId":1,"playerList":"[{\"playerId\":\"11111111222233334444555555555555\"},{\"playerId\":\"11111111222233334444666666666666\"},5]"},
            {"serverId":2,"playerList":null},
            {"serverId":3,"playerList":"{}"}
        ]}"#;
        let lists = RealmsServerPlayerLists::parse(json, Some(me));
        assert_eq!(lists.players_for(1).len(), 1);
        assert_eq!(lists.players_for(2).len(), 0);
        assert_eq!(lists.players_for(3).len(), 0);
        assert_eq!(lists.players_for(99).len(), 0);
        assert_eq!(
            RealmsServerPlayerLists::parse(json, None)
                .players_for(1)
                .len(),
            2
        );
    }

    #[test]
    fn tier_configuration() {
        let tier: RealmTierConfigurationDto = serde_json::from_str(
            r#"{"renderDistance":{"min":2,"max":12,"defaultValue":10,"current":8},
                "simDistance":{"min":2,"max":10,"defaultValue":8,"current":null}}"#,
        )
        .unwrap();
        assert_eq!(tier.render_distance.current, Some(8));
        assert_eq!(tier.sim_distance.default_value, 8);
        assert_eq!(tier.sim_distance.current, None);
    }
}

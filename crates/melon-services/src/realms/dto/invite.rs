//! Invites: `PendingInvite(sList)`, `InviteCode(List)`, `InviteCodeRequestDto`.

use crate::realms::json::{self, JsonResult};
use serde::Serialize;
use serde_json::{Map, Value};
use std::time::SystemTime;
use uuid::Uuid;

/// `PendingInvite`: an invitation to someone else's Realm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingInvite {
    /// `invitationId`.
    pub invitation_id: String,
    /// `realmName` (`worldName`).
    pub realm_name: String,
    /// `realmOwnerName` (`worldOwnerName`).
    pub realm_owner_name: String,
    /// `realmOwnerUuid` (`worldOwnerUuid`); nil when missing.
    pub realm_owner_uuid: Uuid,
    /// `date`.
    pub date: SystemTime,
}

impl PendingInvite {
    /// `PendingInvite.parse`: `None` (logged) when malformed.
    #[must_use]
    pub fn parse(object: &Map<String, Value>) -> Option<Self> {
        let read = || -> JsonResult<Self> {
            Ok(Self {
                invitation_id: json::string_or(object, "invitationId", "")?,
                realm_name: json::string_or(object, "worldName", "")?,
                realm_owner_name: json::string_or(object, "worldOwnerName", "")?,
                realm_owner_uuid: json::uuid_or_none(object, "worldOwnerUuid")?
                    .unwrap_or_else(Uuid::nil),
                date: json::date_or_epoch(object, "date")?,
            })
        };
        read()
            .inspect_err(|error| melon_base::warn!("Could not parse PendingInvite: {error}"))
            .ok()
    }
}

/// `PendingInvitesList`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingInvitesList {
    /// `pendingInvites`.
    pub pending_invites: Vec<PendingInvite>,
}

impl PendingInvitesList {
    /// `PendingInvitesList.parse`.
    #[must_use]
    pub fn parse(json: &str) -> Self {
        let mut pending_invites = Vec::new();
        let result = (|| -> JsonResult<()> {
            let object = json::parse_object(json)?;
            let node = object
                .get("invites")
                .ok_or_else(|| json::JsonError("Missing invites".into()))?;
            if let Value::Array(items) = node {
                for item in items {
                    if let Some(invite) = PendingInvite::parse(json::as_object(item)?) {
                        pending_invites.push(invite);
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            melon_base::warn!("Could not parse PendingInvitesList: {error}");
        }
        Self { pending_invites }
    }
}

/// `InviteCode`: a link players can join a Realm with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteCode {
    /// `code`.
    pub code: String,
    /// `expirationDate`; `None` never expires.
    pub expiration_date: Option<SystemTime>,
    /// `enabled`.
    pub enabled: bool,
}

impl InviteCode {
    /// `InviteCode.parse(String)`: the object, or its `result` object.
    #[must_use]
    pub fn parse(json: &str) -> Option<Self> {
        match json::parse_object(json) {
            Ok(object) => match object.get("result") {
                Some(Value::Object(result)) => Self::parse_object(result),
                _ => Self::parse_object(&object),
            },
            Err(error) => {
                melon_base::warn!("Could not parse InviteCode: {error}");
                None
            }
        }
    }

    /// `InviteCode.parse(JsonObject)`: `None` (logged) without a code or when malformed.
    #[must_use]
    pub fn parse_object(object: &Map<String, Value>) -> Option<Self> {
        let read = || -> JsonResult<Option<Self>> {
            let code = json::string_or(object, "code", "")?;
            if code.is_empty() {
                melon_base::warn!("Invite code response was missing a code");
                return Ok(None);
            }
            Ok(Some(Self {
                code,
                expiration_date: json::epoch_millis_or_none(object, "expirationDate")?,
                enabled: json::bool_or(object, "enabled", false)?,
            }))
        };
        read()
            .inspect_err(|error| melon_base::warn!("Could not parse InviteCode: {error}"))
            .ok()
            .flatten()
    }
}

/// `InviteCodeList`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InviteCodeList {
    /// `inviteCodes`.
    pub invite_codes: Vec<InviteCode>,
}

impl InviteCodeList {
    /// `InviteCodeList.parse`: a bare array or an object's `result` array; non-objects and
    /// malformed codes are skipped.
    #[must_use]
    pub fn parse(json: &str) -> Self {
        let mut invite_codes = Vec::new();
        let result = (|| -> JsonResult<()> {
            let root = json::parse(json)?;
            let empty = Vec::new();
            let items = match &root {
                Value::Array(items) => items,
                other => match json::as_object(other)?.get("result") {
                    Some(Value::Array(items)) => items,
                    _ => &empty,
                },
            };
            for item in items {
                match item {
                    Value::Object(object) => {
                        if let Some(code) = InviteCode::parse_object(object) {
                            invite_codes.push(code);
                        }
                    }
                    other => {
                        melon_base::warn!("Invite code list contained a non-object entry: {other}");
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            melon_base::warn!("Could not parse InviteCodeList: {error}");
        }
        Self { invite_codes }
    }
}

/// `InviteCodeRequestDto`: what creating or updating an invite code posts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InviteCodeRequestDto {
    /// `code` (`linkId`); `None` creates one.
    #[serde(rename = "linkId", skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// `realmId`.
    #[serde(rename = "realmId")]
    pub realm_id: i64,
    /// `enabled`.
    pub enabled: bool,
    /// `expirationDate` in epoch milliseconds.
    #[serde(rename = "expirationDate", skip_serializing_if = "Option::is_none")]
    pub expiration_date: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn pending_invites() {
        let list = PendingInvitesList::parse(
            r#"{"invites":[
                {"invitationId":"i1","worldName":"Realm","worldOwnerName":"Owner",
                 "worldOwnerUuid":"0123456789abcdef0123456789abcdef","date":1000},
                {"invitationId":"i2","worldOwnerUuid":"not-a-uuid"},
                {"invitationId":"i3"}
            ]}"#,
        );
        assert_eq!(list.pending_invites.len(), 2);
        let first = &list.pending_invites[0];
        assert_eq!(first.realm_name, "Realm");
        assert_eq!(first.date, UNIX_EPOCH + Duration::from_secs(1));
        assert_eq!(
            first.realm_owner_uuid,
            Uuid::parse_str("01234567-89ab-cdef-0123-456789abcdef").unwrap()
        );
        assert_eq!(list.pending_invites[1].realm_owner_uuid, Uuid::nil());
        assert_eq!(
            PendingInvitesList::parse(r#"{"invites":null}"#)
                .pending_invites
                .len(),
            0
        );
    }

    #[test]
    fn invite_codes() {
        let list = InviteCodeList::parse(
            r#"{"result":[
                {"code":"ABC","expirationDate":2000,"enabled":true},
                {"code":"","enabled":true},
                "junk",
                {"code":"DEF","expirationDate":null}
            ]}"#,
        );
        assert_eq!(
            list.invite_codes,
            [
                InviteCode {
                    code: "ABC".into(),
                    expiration_date: Some(UNIX_EPOCH + Duration::from_secs(2)),
                    enabled: true
                },
                InviteCode {
                    code: "DEF".into(),
                    expiration_date: None,
                    enabled: false
                },
            ]
        );
        assert_eq!(
            InviteCodeList::parse(r#"[{"code":"X"}]"#)
                .invite_codes
                .len(),
            1
        );
        assert_eq!(
            InviteCodeList::parse(r#"{"result":{}}"#).invite_codes.len(),
            0
        );
        assert_eq!(
            InviteCode::parse(r#"{"result":{"code":"R","enabled":true}}"#).map(|c| c.code),
            Some("R".into())
        );
        assert_eq!(
            InviteCode::parse(r#"{"code":"Q"}"#).map(|c| c.code),
            Some("Q".into())
        );
        assert_eq!(InviteCode::parse("{}"), None);
        let request = InviteCodeRequestDto {
            code: None,
            realm_id: 9,
            enabled: true,
            expiration_date: Some(5),
        };
        assert_eq!(
            serde_json::to_string(&request).unwrap(),
            r#"{"realmId":9,"enabled":true,"expirationDate":5}"#
        );
    }
}

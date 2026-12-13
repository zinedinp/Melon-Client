//! `Backup` and `BackupList`.

use crate::realms::json::{self, JsonResult};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::time::SystemTime;

/// `Backup`: one restorable backup of a Realm's active world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
    /// `backupId`.
    pub backup_id: String,
    /// `lastModified` (`lastModifiedDate`, epoch milliseconds).
    pub last_modified: SystemTime,
    /// `size` in bytes.
    pub size: i64,
    /// `uploadedVersion`: set by the backup screen for the newest backup.
    pub uploaded_version: bool,
    /// `metadata`: `game_mode`, `game_difficulty`, `name`, `description`, `world_type`,
    /// `enabled_packs`, `template_id`, ….
    pub metadata: BTreeMap<String, String>,
    /// `changeList`: what differs from the next older backup; the backup screen fills it.
    pub change_list: BTreeMap<String, String>,
}

impl Backup {
    /// `Backup.parse`: `None` (logged) when the entry is malformed.
    #[must_use]
    pub fn parse(object: &Map<String, Value>) -> Option<Self> {
        match Self::read(object) {
            Ok(backup) => Some(backup),
            Err(error) => {
                melon_base::warn!("Could not parse Backup: {error}");
                None
            }
        }
    }

    fn read(object: &Map<String, Value>) -> JsonResult<Self> {
        let mut metadata = BTreeMap::new();
        if let Some(value) = object.get("metadata") {
            for (key, entry) in json::as_object(value)? {
                if !entry.is_null() {
                    metadata.insert(key.clone(), json::as_string(entry)?);
                }
            }
        }
        Ok(Self {
            backup_id: json::string_or(object, "backupId", "")?,
            last_modified: json::date_or_epoch(object, "lastModifiedDate")?,
            size: json::long_or(object, "size", 0)?,
            uploaded_version: false,
            metadata,
            change_list: BTreeMap::new(),
        })
    }
}

/// `BackupList`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackupList {
    /// `backups`, newest first as listed.
    pub backups: Vec<Backup>,
}

impl BackupList {
    /// `BackupList.parse`: malformed entries are skipped; a malformed list keeps what came
    /// before the failure (logged).
    #[must_use]
    pub fn parse(json: &str) -> Self {
        let mut backups = Vec::new();
        let result = (|| -> JsonResult<()> {
            let object = json::parse_object(json)?;
            let node = object
                .get("backups")
                .ok_or_else(|| json::JsonError("Missing backups".into()))?;
            if let Value::Array(items) = node {
                for item in items {
                    if let Some(backup) = Backup::parse(json::as_object(item)?) {
                        backups.push(backup);
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            melon_base::warn!("Could not parse BackupList: {error}");
        }
        Self { backups }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn parses_backups() {
        let list = BackupList::parse(
            r#"{"backups":[
                {"backupId":"b1","lastModifiedDate":1700000000000,"size":1234,
                 "metadata":{"game_mode":"0","name":"World","description":null,"enabled_packs":"vanilla"}},
                {"backupId":"bad","metadata":"nope"},
                {"backupId":"b2"}
            ]}"#,
        );
        assert_eq!(list.backups.len(), 2);
        let first = &list.backups[0];
        assert_eq!(first.backup_id, "b1");
        assert_eq!(first.size, 1234);
        assert_eq!(
            first.last_modified,
            UNIX_EPOCH + Duration::from_secs(1_700_000_000)
        );
        assert_eq!(first.metadata.len(), 3);
        assert_eq!(first.metadata["name"], "World");
        assert_eq!(list.backups[1].last_modified, UNIX_EPOCH);
        assert_eq!(BackupList::parse("{}").backups.len(), 0);
        assert_eq!(BackupList::parse("not json").backups.len(), 0);
        // A non-object entry stops the list where it is.
        assert_eq!(
            BackupList::parse(r#"{"backups":[{"backupId":"a"},5,{"backupId":"b"}]}"#)
                .backups
                .len(),
            1
        );
    }
}

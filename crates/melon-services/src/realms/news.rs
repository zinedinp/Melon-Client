//! `RealmsPersistence` and `RealmsNewsManager`: whether the Realms news link is unread,
//! kept in `realms_persistence.json` in the game directory.

use super::dto::RealmsNews;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// `RealmsPersistence.FILE_NAME`.
pub const FILE_NAME: &str = "realms_persistence.json";

/// `RealmsPersistence.RealmsPersistenceData`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealmsPersistenceData {
    /// `newsLink`.
    #[serde(rename = "newsLink", default, skip_serializing_if = "Option::is_none")]
    pub news_link: Option<String>,
    /// `hasUnreadNews`.
    #[serde(rename = "hasUnreadNews", default)]
    pub has_unread_news: bool,
}

/// `RealmsPersistence`: the file in a game directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealmsPersistence {
    path: PathBuf,
}

impl RealmsPersistence {
    /// `getPathToData` under `game_dir`.
    #[must_use]
    pub fn new(game_dir: &Path) -> Self {
        Self {
            path: game_dir.join(FILE_NAME),
        }
    }

    /// The file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `readFile`: the defaults when missing or unreadable (logged unless missing).
    #[must_use]
    pub fn read(&self) -> RealmsPersistenceData {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => match crate::realms::json::gson_from_str::<RealmsPersistenceData>(&text) {
                Ok(data) => data.unwrap_or_default(),
                Err(error) => {
                    melon_base::warn!(
                        "Failed to read Realms storage {}: {error}",
                        self.path.display()
                    );
                    RealmsPersistenceData::default()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                RealmsPersistenceData::default()
            }
            Err(error) => {
                melon_base::warn!(
                    "Failed to read Realms storage {}: {error}",
                    self.path.display()
                );
                RealmsPersistenceData::default()
            }
        }
    }

    /// `writeFile`: failures are ignored, as vanilla's are.
    pub fn save(&self, data: &RealmsPersistenceData) {
        if let Ok(text) = serde_json::to_string(data) {
            let _ = std::fs::write(&self.path, text);
        }
    }
}

/// `RealmsNewsManager`.
#[derive(Clone, Debug)]
pub struct RealmsNewsManager {
    storage: RealmsPersistence,
    has_unread_news: bool,
    news_link: Option<String>,
}

impl RealmsNewsManager {
    /// `new RealmsNewsManager(storage)`: the stored state.
    #[must_use]
    pub fn new(storage: RealmsPersistence) -> Self {
        let news = storage.read();
        Self {
            storage,
            has_unread_news: news.has_unread_news,
            news_link: news.news_link,
        }
    }

    /// `hasUnreadNews`.
    #[must_use]
    pub fn has_unread_news(&self) -> bool {
        self.has_unread_news
    }

    /// `newsLink`.
    #[must_use]
    pub fn news_link(&self) -> Option<&str> {
        self.news_link.as_deref()
    }

    /// `updateUnreadNews`: a new link marks the news unread and is stored.
    pub fn update_unread_news(&mut self, response: &RealmsNews) {
        let previous = self.storage.read();
        let news = match &response.news_link {
            Some(link) if previous.news_link.as_ref() != Some(link) => {
                let news = RealmsPersistenceData {
                    news_link: Some(link.clone()),
                    has_unread_news: true,
                };
                self.storage.save(&news);
                news
            }
            _ => previous,
        };
        self.has_unread_news = news.has_unread_news;
        self.news_link = news.news_link;
    }

    /// `RealmsHeader`'s news button: marks the news read in the file and here.
    pub fn mark_read(&mut self) {
        let mut data = self.storage.read();
        data.has_unread_news = false;
        self.storage.save(&data);
        self.has_unread_news = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::realms::testing::TempDir;

    #[test]
    fn unread_news_round_trip() {
        let dir = TempDir::new("news");
        let storage = RealmsPersistence::new(&dir.0);
        let mut manager = RealmsNewsManager::new(storage.clone());
        assert!(!manager.has_unread_news());
        manager.update_unread_news(&RealmsNews {
            news_link: Some("https://n/1".into()),
        });
        assert!(manager.has_unread_news());
        assert_eq!(manager.news_link(), Some("https://n/1"));
        assert_eq!(
            std::fs::read_to_string(storage.path()).unwrap(),
            r#"{"newsLink":"https://n/1","hasUnreadNews":true}"#
        );
        manager.mark_read();
        manager.update_unread_news(&RealmsNews {
            news_link: Some("https://n/1".into()),
        });
        assert!(!manager.has_unread_news());
        manager.update_unread_news(&RealmsNews { news_link: None });
        assert_eq!(manager.news_link(), Some("https://n/1"));
        let reloaded = RealmsNewsManager::new(storage);
        assert!(!reloaded.has_unread_news());
    }
}

//! `WorldTemplate` and `WorldTemplatePaginatedList`.

use crate::realms::json::{self, JsonError, JsonResult};
use serde_json::{Map, Value};

/// `WorldTemplate.WorldTemplateType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WorldTemplateType {
    /// `WORLD_TEMPLATE`.
    #[default]
    WorldTemplate,
    /// `MINIGAME`.
    Minigame,
    /// `ADVENTUREMAP`.
    Adventuremap,
    /// `EXPERIENCE`.
    Experience,
    /// `INSPIRATION`.
    Inspiration,
}

impl WorldTemplateType {
    /// `valueOf`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "WORLD_TEMPLATE" => Some(Self::WorldTemplate),
            "MINIGAME" => Some(Self::Minigame),
            "ADVENTUREMAP" => Some(Self::Adventuremap),
            "EXPERIENCE" => Some(Self::Experience),
            "INSPIRATION" => Some(Self::Inspiration),
            _ => None,
        }
    }
}

/// `WorldTemplate`: a world or minigame a Realm slot can be reset to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorldTemplate {
    /// `id`.
    pub id: String,
    /// `name`.
    pub name: String,
    /// `version`.
    pub version: String,
    /// `author`.
    pub author: String,
    /// `link`.
    pub link: Option<String>,
    /// `image`: base64 PNG.
    pub image: Option<String>,
    /// `trailer`.
    pub trailer: Option<String>,
    /// `recommendedPlayers`.
    pub recommended_players: String,
    /// `type`.
    pub kind: WorldTemplateType,
}

impl WorldTemplate {
    /// `WorldTemplate.parse`: `None` (logged) when malformed or of an unknown type.
    #[must_use]
    pub fn parse(object: &Map<String, Value>) -> Option<Self> {
        let read = || -> JsonResult<Self> {
            let kind = match json::string_or_none(object, "type")? {
                None => WorldTemplateType::WorldTemplate,
                Some(name) => WorldTemplateType::from_name(&name).ok_or_else(|| {
                    JsonError(format!("No enum constant WorldTemplateType.{name}"))
                })?,
            };
            Ok(Self {
                id: json::string_or(object, "id", "")?,
                name: json::string_or(object, "name", "")?,
                version: json::string_or(object, "version", "")?,
                author: json::string_or(object, "author", "")?,
                link: json::uri_or_none(object, "link")?,
                image: json::string_or_none(object, "image")?,
                trailer: json::uri_or_none(object, "trailer")?,
                recommended_players: json::string_or(object, "recommendedPlayers", "")?,
                kind,
            })
        };
        read()
            .inspect_err(|error| melon_base::warn!("Could not parse WorldTemplate: {error}"))
            .ok()
    }
}

/// `WorldTemplatePaginatedList`: one page of templates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldTemplatePaginatedList {
    /// `templates`.
    pub templates: Vec<WorldTemplate>,
    /// `page`, from 1.
    pub page: i32,
    /// `size`: the page size.
    pub size: i32,
    /// `total`; -1 before the first fetch.
    pub total: i32,
}

impl WorldTemplatePaginatedList {
    /// `new WorldTemplatePaginatedList(size)`: nothing fetched yet.
    #[must_use]
    pub fn empty(size: i32) -> Self {
        Self {
            templates: Vec::new(),
            page: 0,
            size,
            total: -1,
        }
    }

    /// `isLastPage`.
    #[must_use]
    pub fn is_last_page(&self) -> bool {
        i64::from(self.page) * i64::from(self.size) >= i64::from(self.total)
            && self.page > 0
            && self.total > 0
            && self.size > 0
    }

    /// `WorldTemplatePaginatedList.parse`.
    #[must_use]
    pub fn parse(json: &str) -> Self {
        let mut list = Self {
            templates: Vec::new(),
            page: 0,
            size: 0,
            total: 0,
        };
        let result = (|| -> JsonResult<()> {
            let object = json::parse_object(json)?;
            match object.get("templates") {
                Some(Value::Array(items)) => {
                    for item in items {
                        if let Some(template) = WorldTemplate::parse(json::as_object(item)?) {
                            list.templates.push(template);
                        }
                    }
                }
                Some(_) => {}
                None => return Err(JsonError("Missing templates".into())),
            }
            list.page = json::int_or(&object, "page", 0)?;
            list.size = json::int_or(&object, "size", 0)?;
            list.total = json::int_or(&object, "total", 0)?;
            Ok(())
        })();
        if let Err(error) = result {
            melon_base::warn!("Could not parse WorldTemplatePaginatedList: {error}");
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_templates() {
        let list = WorldTemplatePaginatedList::parse(
            r#"{"templates":[
                {"id":"1","name":"Sky","version":"1.0","author":"A","link":"https://x.net","image":"iVBOR",
                 "trailer":"","recommendedPlayers":"1-4","type":"MINIGAME"},
                {"id":"2","type":"SPACESHIP"},
                {"id":"3"}
            ],"page":2,"size":10,"total":20}"#,
        );
        assert_eq!(list.templates.len(), 2);
        assert_eq!(list.templates[0].kind, WorldTemplateType::Minigame);
        assert_eq!(list.templates[0].link.as_deref(), Some("https://x.net"));
        assert_eq!(list.templates[0].trailer, None);
        assert_eq!(list.templates[1].kind, WorldTemplateType::WorldTemplate);
        assert_eq!((list.page, list.size, list.total), (2, 10, 20));
        assert!(list.is_last_page());
        assert!(!WorldTemplatePaginatedList::empty(10).is_last_page());
        let broken = WorldTemplatePaginatedList::parse("{}");
        assert_eq!((broken.page, broken.total), (0, 0));
    }
}

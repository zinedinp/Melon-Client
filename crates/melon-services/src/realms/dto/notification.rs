//! `RealmsNotification` (plain, `VisitUrl`, `InfoPopup`) and `RealmsText`.

use crate::realms::json::{self, JsonError, JsonResult};
use crate::realms::message::RealmsMessage;
use serde_json::{Map, Value};
use uuid::Uuid;

/// `RealmsNotification.BUTTON_TEXT_FALLBACK`'s key.
pub const BUTTON_TEXT_FALLBACK_KEY: &str = "mco.notification.visitUrl.buttonText.default";
/// `VisitUrl.getMessage`'s fallback key.
pub const VISIT_URL_MESSAGE_FALLBACK_KEY: &str = "mco.notification.visitUrl.message.default";

/// `RealmsText`: a translation key the service sends, with optional string arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealmsText {
    /// `translationKey`.
    pub translation_key: String,
    /// `args`.
    pub args: Option<Vec<String>>,
}

impl RealmsText {
    /// `RealmsText.parse`.
    fn parse(object: &Map<String, Value>) -> JsonResult<Self> {
        let translation_key = json::required_string(object, "translationKey")?;
        let args = match object.get("args") {
            None | Some(Value::Null) => None,
            Some(Value::Array(items)) => Some(
                items
                    .iter()
                    .map(json::as_string)
                    .collect::<JsonResult<Vec<_>>>()?,
            ),
            Some(other) => return Err(JsonError(format!("Not a JSON Array: {other}"))),
        };
        Ok(Self {
            translation_key,
            args,
        })
    }

    /// `createComponent()`: the translatable message; vanilla returns `null` when the language
    /// lacks the key, so check [`Self::translation_key`] before showing it.
    #[must_use]
    pub fn component(&self) -> RealmsMessage {
        RealmsMessage::translatable_with(
            self.translation_key.clone(),
            self.args
                .iter()
                .flatten()
                .map(|arg| RealmsMessage::literal(arg.clone()))
                .collect(),
        )
    }

    /// `createComponent(fallback)`.
    #[must_use]
    pub fn component_or(&self, fallback: RealmsMessage) -> RealmsMessage {
        RealmsMessage::FirstAvailable(vec![self.component(), fallback])
    }
}

/// `RealmsNotification.UrlButton`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlButton {
    /// `url`.
    pub url: String,
    /// `urlText`.
    pub url_text: RealmsText,
}

/// `RealmsNotification.VisitUrl`: a message with a link button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisitUrl {
    /// `url`.
    pub url: String,
    /// `buttonText`.
    pub button_text: RealmsText,
    /// `message`.
    pub message: RealmsText,
}

impl VisitUrl {
    /// `getMessage`.
    #[must_use]
    pub fn message(&self) -> RealmsMessage {
        self.message
            .component_or(RealmsMessage::translatable(VISIT_URL_MESSAGE_FALLBACK_KEY))
    }

    /// `buildOpenLinkButton`'s label.
    #[must_use]
    pub fn button_label(&self) -> RealmsMessage {
        self.button_text
            .component_or(RealmsMessage::translatable(BUTTON_TEXT_FALLBACK_KEY))
    }
}

/// `RealmsNotification.InfoPopup`: a popup with a title, an image and an optional link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfoPopup {
    /// `title`: vanilla shows no popup when the language lacks its key.
    pub title: RealmsText,
    /// `message`.
    pub message: RealmsText,
    /// `image`: an identifier, `namespace:path`.
    pub image: String,
    /// `urlButton`.
    pub url_button: Option<UrlButton>,
}

impl InfoPopup {
    /// `buildScreen`'s message: the text, else empty.
    #[must_use]
    pub fn message(&self) -> RealmsMessage {
        self.message.component_or(RealmsMessage::literal(""))
    }

    /// `buildScreen`'s link button label.
    #[must_use]
    pub fn url_button_label(&self) -> Option<RealmsMessage> {
        self.url_button.as_ref().map(|button| {
            button
                .url_text
                .component_or(RealmsMessage::translatable(BUTTON_TEXT_FALLBACK_KEY))
        })
    }
}

/// What kind of notification it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationKind {
    /// `visitUrl`.
    VisitUrl(VisitUrl),
    /// `infoPopup`.
    InfoPopup(InfoPopup),
    /// Any other type: a plain `RealmsNotification`.
    Other,
}

/// `RealmsNotification`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealmsNotification {
    /// `uuid` (`notificationUuid`).
    pub uuid: Uuid,
    /// `dismissable`; true when missing.
    pub dismissable: bool,
    /// `seen`.
    pub seen: bool,
    /// `type`.
    pub type_name: String,
    /// The type's own fields.
    pub kind: NotificationKind,
}

impl RealmsNotification {
    /// `RealmsNotification.parseList`: a malformed notification ends the list there (logged).
    #[must_use]
    pub fn parse_list(json: &str) -> Vec<Self> {
        let mut result = Vec::new();
        let read = (|| -> JsonResult<()> {
            let object = json::parse_object(json)?;
            let Some(Value::Array(items)) = object.get("notifications") else {
                return Err(JsonError("Missing notifications array".into()));
            };
            for item in items {
                result.push(Self::parse(json::as_object(item)?)?);
            }
            Ok(())
        })();
        if let Err(error) = read {
            melon_base::warn!("Could not parse list of RealmsNotifications: {error}");
        }
        result
    }

    /// `RealmsNotification.parse`.
    fn parse(object: &Map<String, Value>) -> JsonResult<Self> {
        let uuid = json::uuid_or_none(object, "notificationUuid")?
            .ok_or_else(|| JsonError("Missing required property notificationUuid".into()))?;
        let dismissable = json::bool_or(object, "dismissable", true)?;
        let seen = json::bool_or(object, "seen", false)?;
        let type_name = json::required_string(object, "type")?;
        let kind = match type_name.as_str() {
            "visitUrl" => NotificationKind::VisitUrl(VisitUrl {
                url: json::required_uri(object, "url")?,
                button_text: RealmsText::parse(json::required_object(object, "buttonText")?)?,
                message: RealmsText::parse(json::required_object(object, "message")?)?,
            }),
            "infoPopup" => NotificationKind::InfoPopup(InfoPopup {
                title: RealmsText::parse(json::required_object(object, "title")?)?,
                message: RealmsText::parse(json::required_object(object, "message")?)?,
                image: parse_identifier(&json::required_string(object, "image")?)?,
                url_button: json::object_or_none(object, "urlButton")?
                    .map(|button| {
                        let url = json::required_string(button, "url")?;
                        if !crate::realms::url::is_valid_uri(&url) {
                            return Err(JsonError(format!("Illegal URI {url}")));
                        }
                        Ok(UrlButton {
                            url,
                            url_text: RealmsText::parse(json::required_object(button, "urlText")?)?,
                        })
                    })
                    .transpose()?,
            }),
            _ => NotificationKind::Other,
        };
        Ok(Self {
            uuid,
            dismissable,
            seen,
            type_name,
            kind,
        })
    }
}

/// `Identifier.parse`: `[namespace:]path`, `minecraft` by default; lowercase letters, digits
/// and `_-.` (and `/` in the path).
fn parse_identifier(text: &str) -> JsonResult<String> {
    let (namespace, path) = text.split_once(':').unwrap_or(("minecraft", text));
    let namespace = if namespace.is_empty() {
        "minecraft"
    } else {
        namespace
    };
    let valid = |s: &str, slash: bool| {
        s.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || b"_-.".contains(&b)
                || (slash && b == b'/')
        })
    };
    if valid(namespace, false) && valid(path, true) {
        Ok(format!("{namespace}:{path}"))
    } else {
        Err(JsonError(format!(
            "Non [a-z0-9_.-] character in identifier: {text}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"{"notifications":[
        {"notificationUuid":"11111111-2222-3333-4444-555555555555","dismissable":false,"seen":true,"type":"plain"},
        {"notificationUuid":"11111111222233334444666666666666","type":"visitUrl",
         "url":"https://minecraft.net/realms","buttonText":{"translationKey":"mco.notification.button"},
         "message":{"translationKey":"mco.notification.msg","args":["a",1]}},
        {"notificationUuid":"11111111-2222-3333-4444-777777777777","type":"infoPopup",
         "title":{"translationKey":"mco.popup.title"},"message":{"translationKey":"mco.popup.msg","args":null},
         "image":"realms:popup/news","urlButton":{"url":"https://x.net","urlText":{"translationKey":"mco.popup.link"}}},
        {"notificationUuid":"11111111-2222-3333-4444-888888888888","type":"infoPopup",
         "title":{"translationKey":"t"},"message":{"translationKey":"m"},"image":"news"},
        {"type":"visitUrl"},
        {"notificationUuid":"11111111-2222-3333-4444-999999999999","type":"plain"}
    ]}"#;

    #[test]
    fn parses_every_notification_type() {
        let list = RealmsNotification::parse_list(LIST);
        // The fifth lacks its uuid: the list ends there, as vanilla's loop does.
        assert_eq!(list.len(), 4);
        assert!(!list[0].dismissable);
        assert!(list[0].seen);
        assert_eq!(list[0].kind, NotificationKind::Other);
        let NotificationKind::VisitUrl(visit) = &list[1].kind else {
            panic!("{:?}", list[1].kind);
        };
        assert!(list[1].dismissable);
        assert_eq!(visit.url, "https://minecraft.net/realms");
        assert_eq!(
            visit.message(),
            RealmsMessage::FirstAvailable(vec![
                RealmsMessage::translatable_with(
                    "mco.notification.msg",
                    vec![RealmsMessage::literal("a"), RealmsMessage::literal("1")]
                ),
                RealmsMessage::translatable(VISIT_URL_MESSAGE_FALLBACK_KEY),
            ])
        );
        let NotificationKind::InfoPopup(popup) = &list[2].kind else {
            panic!("{:?}", list[2].kind);
        };
        assert_eq!(popup.image, "realms:popup/news");
        assert_eq!(popup.message.args, None);
        assert_eq!(
            popup.url_button.as_ref().map(|b| b.url.as_str()),
            Some("https://x.net")
        );
        assert!(popup.url_button_label().is_some());
        let NotificationKind::InfoPopup(plain_popup) = &list[3].kind else {
            panic!("{:?}", list[3].kind);
        };
        assert_eq!(plain_popup.image, "minecraft:news");
        assert_eq!(plain_popup.url_button, None);
        assert_eq!(RealmsNotification::parse_list("{}").len(), 0);
        assert_eq!(
            RealmsNotification::parse_list(r#"{"notifications":[]}"#).len(),
            0
        );
    }

    #[test]
    fn rejects_bad_identifiers_and_urls() {
        assert!(parse_identifier("Bad:Thing").is_err());
        let bad_url = r#"{"notifications":[{"notificationUuid":"11111111-2222-3333-4444-555555555555",
            "type":"visitUrl","url":"https://a b","buttonText":{"translationKey":"x"},"message":{"translationKey":"y"}}]}"#;
        assert_eq!(RealmsNotification::parse_list(bad_url).len(), 0);
    }
}

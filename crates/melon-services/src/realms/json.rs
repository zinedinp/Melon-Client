//! `JsonUtils` and Gson's `JsonElement.getAs*` over `serde_json` values, for the DTOs vanilla
//! parses by hand; and the serde helpers for the ones Gson reads by reflection.

use serde::Deserializer;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// `Gson.fromJson(json, T.class)` for a reflectively read DTO: empty or `null` is `None`, and
/// only an object is read (serde alone would also take an array as the fields in order).
///
/// # Errors
/// Malformed JSON, a top-level value that isn't an object, or a field of the wrong type.
pub(crate) fn gson_from_str<T: DeserializeOwned>(json: &str) -> serde_json::Result<Option<T>> {
    if json.trim().is_empty() {
        return Ok(None);
    }
    match serde_json::from_str::<Value>(json)? {
        Value::Null => Ok(None),
        object @ Value::Object(_) => serde_json::from_value(object).map(Some),
        other => Err(<serde_json::Error as serde::de::Error>::custom(format!(
            "Expected BEGIN_OBJECT but was {other}"
        ))),
    }
}

/// A value that isn't what Gson's `getAs*` accepts: what vanilla's parsers catch and log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JsonError(pub(crate) String);

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub(crate) type JsonResult<T> = Result<T, JsonError>;

fn error(message: impl Into<String>) -> JsonError {
    JsonError(message.into())
}

/// `LenientJsonParser.parse(json)`.
pub(crate) fn parse(json: &str) -> JsonResult<Value> {
    serde_json::from_str(json).map_err(|e| error(e.to_string()))
}

/// `getAsJsonObject`.
pub(crate) fn as_object(value: &Value) -> JsonResult<&Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| error(format!("Not a JSON Object: {value}")))
}

/// `parse(json).getAsJsonObject()`.
pub(crate) fn parse_object(json: &str) -> JsonResult<Map<String, Value>> {
    match parse(json)? {
        Value::Object(object) => Ok(object),
        other => Err(error(format!("Not a JSON Object: {other}"))),
    }
}

/// `JsonPrimitive.getAsString`: strings, numbers and booleans as text.
pub(crate) fn as_string(value: &Value) -> JsonResult<String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(number) => Ok(number.to_string()),
        Value::Bool(b) => Ok(b.to_string()),
        Value::Array(items) if items.len() == 1 => as_string(&items[0]),
        other => Err(error(format!("Not a string: {other}"))),
    }
}

/// `getAsLong`: a whole number or a numeric string.
pub(crate) fn as_i64(value: &Value) -> JsonResult<i64> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .ok_or_else(|| error(format!("Not a long: {number}"))),
        Value::String(text) => text
            .trim()
            .parse()
            .map_err(|_| error(format!("Not a long: {text}"))),
        Value::Array(items) if items.len() == 1 => as_i64(&items[0]),
        other => Err(error(format!("Not a long: {other}"))),
    }
}

/// `getAsInt`.
pub(crate) fn as_i32(value: &Value) -> JsonResult<i32> {
    let long = as_i64(value)?;
    i32::try_from(long).map_err(|_| error(format!("Not an int: {long}")))
}

/// `getAsBoolean`: a boolean, else `Boolean.parseBoolean` of the text.
pub(crate) fn as_bool(value: &Value) -> JsonResult<bool> {
    match value {
        Value::Bool(b) => Ok(*b),
        other => Ok(as_string(other)?.eq_ignore_ascii_case("true")),
    }
}

/// `UndashedUuid.fromStringLenient`: dashed or undashed.
pub(crate) fn parse_uuid(text: &str) -> JsonResult<Uuid> {
    Uuid::parse_str(text).map_err(|e| error(format!("Invalid UUID {text}: {e}")))
}

/// The field, `None` when missing or `null` (`element == null || element.isJsonNull()`).
fn field<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    object.get(key).filter(|value| !value.is_null())
}

/// `JsonUtils.getStringOr(key, node, null)`.
pub(crate) fn string_or_none(object: &Map<String, Value>, key: &str) -> JsonResult<Option<String>> {
    field(object, key).map(as_string).transpose()
}

/// `JsonUtils.getStringOr(key, node, default)`.
pub(crate) fn string_or(
    object: &Map<String, Value>,
    key: &str,
    default: &str,
) -> JsonResult<String> {
    Ok(string_or_none(object, key)?.unwrap_or_else(|| default.to_owned()))
}

/// `JsonUtils.getRequiredString`.
pub(crate) fn required_string(object: &Map<String, Value>, key: &str) -> JsonResult<String> {
    string_or_none(object, key)?.ok_or_else(|| error(format!("Missing required property: {key}")))
}

/// `JsonUtils.getIntOr`.
pub(crate) fn int_or(object: &Map<String, Value>, key: &str, default: i32) -> JsonResult<i32> {
    field(object, key).map_or(Ok(default), as_i32)
}

/// `JsonUtils.getLongOr`.
pub(crate) fn long_or(object: &Map<String, Value>, key: &str, default: i64) -> JsonResult<i64> {
    field(object, key).map_or(Ok(default), as_i64)
}

/// `JsonUtils.getBooleanOr`.
pub(crate) fn bool_or(object: &Map<String, Value>, key: &str, default: bool) -> JsonResult<bool> {
    field(object, key).map_or(Ok(default), as_bool)
}

/// `JsonUtils.getUuidOr(key, node, null)`.
pub(crate) fn uuid_or_none(object: &Map<String, Value>, key: &str) -> JsonResult<Option<Uuid>> {
    string_or_none(object, key)?
        .map(|text| parse_uuid(&text))
        .transpose()
}

/// `JsonUtils.getUriNullable`: a non-empty string (vanilla's `URI.create` checks its syntax;
/// [`super::url::is_valid_uri`] does that here).
pub(crate) fn uri_or_none(object: &Map<String, Value>, key: &str) -> JsonResult<Option<String>> {
    match string_or_none(object, key)? {
        Some(text) if !text.is_empty() => {
            if super::url::is_valid_uri(&text) {
                Ok(Some(text))
            } else {
                Err(error(format!("Illegal URI {text}")))
            }
        }
        _ => Ok(None),
    }
}

/// `JsonUtils.getRequiredUri`.
pub(crate) fn required_uri(object: &Map<String, Value>, key: &str) -> JsonResult<String> {
    uri_or_none(object, key)?.ok_or_else(|| error(format!("Missing required URI property: {key}")))
}

/// `Instant.ofEpochMilli`.
pub(crate) fn from_epoch_millis(millis: i64) -> SystemTime {
    let magnitude = Duration::from_millis(millis.unsigned_abs());
    if millis >= 0 {
        UNIX_EPOCH + magnitude
    } else {
        UNIX_EPOCH - magnitude
    }
}

/// `Instant.toEpochMilli`.
pub(crate) fn to_epoch_millis(time: SystemTime) -> i64 {
    use miraculix::cast::Cast;
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis().saturating_as::<i64>(),
        Err(before) => -before.duration().as_millis().saturating_as::<i64>(),
    }
}

/// `JsonUtils.getDateOr`: epoch milliseconds (a number or numeric text), else the epoch when
/// missing. A `null` fails, as `JsonNull.getAsString` does.
pub(crate) fn date_or_epoch(object: &Map<String, Value>, key: &str) -> JsonResult<SystemTime> {
    match object.get(key) {
        None => Ok(UNIX_EPOCH),
        Some(Value::Null) => Err(error(format!("Null date: {key}"))),
        Some(value) => parse_millis(value),
    }
}

/// `JsonUtils.getEpochMillisOr(key, node, null)`.
pub(crate) fn epoch_millis_or_none(
    object: &Map<String, Value>,
    key: &str,
) -> JsonResult<Option<SystemTime>> {
    field(object, key).map(parse_millis).transpose()
}

/// `Long.parseLong(element.getAsString())`.
fn parse_millis(value: &Value) -> JsonResult<SystemTime> {
    let text = as_string(value)?;
    text.parse::<i64>()
        .map(from_epoch_millis)
        .map_err(|_| error(format!("Not epoch millis: {text}")))
}

/// `JsonUtils.getRequired(key, node, parser)` / `getOptional`: a JSON object or nothing.
pub(crate) fn object_or_none<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> JsonResult<Option<&'a Map<String, Value>>> {
    match field(object, key) {
        None => Ok(None),
        Some(Value::Object(inner)) => Ok(Some(inner)),
        Some(_) => Err(error(format!(
            "Required property {key} was not a JsonObject as espected"
        ))),
    }
}

/// [`object_or_none`], missing failing.
pub(crate) fn required_object<'a>(
    object: &'a Map<String, Value>,
    key: &str,
) -> JsonResult<&'a Map<String, Value>> {
    object_or_none(object, key)?.ok_or_else(|| error(format!("Missing required property: {key}")))
}

/// An enum Gson doesn't know (or `null`) as `None` (crate-wide [`crate::json::lenient`]).
pub(crate) fn lenient_enum<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    crate::json::lenient(deserializer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn object(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(object) => object,
            other => panic!("not an object: {other}"),
        }
    }

    #[test]
    fn gson_reads_only_objects() {
        #[derive(serde::Deserialize, Debug, PartialEq)]
        struct Pair {
            a: i32,
            #[serde(default)]
            b: i32,
        }
        assert_eq!(gson_from_str::<Pair>("").unwrap(), None);
        assert_eq!(gson_from_str::<Pair>(" null ").unwrap(), None);
        assert_eq!(
            gson_from_str::<Pair>(r#"{"a":1}"#).unwrap(),
            Some(Pair { a: 1, b: 0 })
        );
        assert!(gson_from_str::<Pair>("[1, 2]").is_err());
        assert!(gson_from_str::<Pair>("{").is_err());
    }

    #[test]
    fn getters_like_json_utils() {
        let o = object(json!({
            "s": "text", "n": 12, "ns": "34", "b": "TRUE", "null": null,
            "date": 1_700_000_000_000_i64, "sdate": "1000", "arr": [1, 2]
        }));
        assert_eq!(string_or(&o, "s", "x").unwrap(), "text");
        assert_eq!(string_or(&o, "n", "x").unwrap(), "12");
        assert_eq!(string_or(&o, "null", "x").unwrap(), "x");
        assert_eq!(string_or(&o, "missing", "x").unwrap(), "x");
        assert!(string_or(&o, "arr", "x").is_err());
        assert_eq!(int_or(&o, "ns", 0).unwrap(), 34);
        assert_eq!(int_or(&o, "null", 7).unwrap(), 7);
        assert!(bool_or(&o, "b", false).unwrap());
        assert!(!bool_or(&o, "s", true).unwrap());
        assert_eq!(
            date_or_epoch(&o, "date").unwrap(),
            UNIX_EPOCH + Duration::from_secs(1_700_000_000)
        );
        assert_eq!(
            date_or_epoch(&o, "sdate").unwrap(),
            UNIX_EPOCH + Duration::from_secs(1)
        );
        assert_eq!(date_or_epoch(&o, "missing").unwrap(), UNIX_EPOCH);
        assert!(date_or_epoch(&o, "null").is_err());
        assert_eq!(epoch_millis_or_none(&o, "null").unwrap(), None);
        assert_eq!(to_epoch_millis(from_epoch_millis(-5)), -5);
        assert!(required_string(&o, "missing").is_err());
    }
}

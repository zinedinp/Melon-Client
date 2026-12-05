//! authlib's `ObjectMapper` JSON forms: undashed UUIDs, ISO instants, base64 byte buffers, Gson's null leniency.

use melon_base::util::base64;
use serde::de::{DeserializeOwned, Error};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serializer};
use std::borrow::Borrow;
use std::time::SystemTime;
use uuid::Uuid;

/// A missing or `null` field as its default, as Gson leaves an unset field.
pub(crate) fn nullable<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// An enum Gson doesn't know (or `null`) as `None`, as Gson's enum adapter reads it.
pub(crate) fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(T::deserialize(value).ok())
}

/// [`lenient`], `None` as the default.
pub(crate) fn lenient_or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    Ok(lenient(deserializer)?.unwrap_or_default())
}

/// A field `UUIDTypeAdapter` writes: a UUID, or an optional one (`None` left out by the caller).
pub(crate) trait UndashedField {
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error>;
}

impl UndashedField for Uuid {
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.simple())
    }
}

impl UndashedField for Option<Uuid> {
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Some(id) => id.write(serializer),
            None => serializer.serialize_none(),
        }
    }
}

/// `UUIDTypeAdapter`: written undashed, read dashed or undashed (`UndashedUuid.fromStringLenient`).
pub(crate) mod uuid_undashed {
    use super::{Deserialize, Deserializer, Error, Serializer, UndashedField, Uuid};

    pub(crate) fn serialize<S: Serializer, T: UndashedField>(
        id: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        id.write(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Uuid, D::Error> {
        let text = String::deserialize(deserializer)?;
        Uuid::parse_str(&text).map_err(D::Error::custom)
    }

    /// An optional UUID; `null` or missing is `None`.
    pub(crate) fn deserialize_option<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Uuid>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|text| Uuid::parse_str(&text).map_err(D::Error::custom))
            .transpose()
    }

    /// A `Set<UUID>`; `null` or missing is empty.
    pub(crate) fn deserialize_set<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<std::collections::HashSet<Uuid>, D::Error> {
        Option::<Vec<String>>::deserialize(deserializer)?
            .unwrap_or_default()
            .iter()
            .map(|text| Uuid::parse_str(text).map_err(D::Error::custom))
            .collect()
    }
}

/// `InstantTypeAdapter`: `ISO_INSTANT` text.
pub(crate) mod instant {
    use super::{Borrow, Deserialize, Deserializer, Error, Serializer, SystemTime};
    use crate::time::{format_instant, parse_instant};

    pub(crate) fn serialize<S: Serializer, T: Borrow<SystemTime>>(
        time: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format_instant(*time.borrow()))
    }

    /// An optional instant; `null` or missing is `None`.
    pub(crate) fn deserialize_option<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<SystemTime>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|text| {
                parse_instant(&text).ok_or_else(|| D::Error::custom("Malformed ISO instant format"))
            })
            .transpose()
    }
}

/// A field `ByteBufferTypeAdapter` writes: one buffer, an optional one, or a list.
pub(crate) trait Base64Field {
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error>;
}

impl Base64Field for Vec<u8> {
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::encode(self))
    }
}

impl Base64Field for Option<Vec<u8>> {
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Some(bytes) => bytes.write(serializer),
            None => serializer.serialize_none(),
        }
    }
}

impl Base64Field for Vec<Vec<u8>> {
    fn write<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.len()))?;
        for bytes in self {
            seq.serialize_element(&base64::encode(bytes))?;
        }
        seq.end()
    }
}

/// `ByteBufferTypeAdapter`: standard base64.
pub(crate) mod bytes {
    use super::{Base64Field, Deserialize, Deserializer, Error, Serializer, base64};

    pub(crate) fn serialize<S: Serializer, T: Base64Field>(
        bytes: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        bytes.write(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        base64::decode(&text).ok_or_else(|| D::Error::custom("Malformed base64 string"))
    }

    /// An optional buffer; `null` or missing is `None`.
    pub(crate) fn deserialize_option<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|text| {
                base64::decode(&text).ok_or_else(|| D::Error::custom("Malformed base64 string"))
            })
            .transpose()
    }
}

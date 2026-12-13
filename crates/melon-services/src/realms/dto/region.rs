//! Realms regions: `RealmsRegion`, `ServiceQuality`, `RegionSelectionPreference(Dto)`,
//! `RegionDataDto`, `PreferredRegionsDto`, `RegionPingResult`, `PingResult`.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// `RealmsRegion`: where a Realm can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[allow(missing_docs)]
pub enum RealmsRegion {
    AustraliaEast,
    AustraliaSoutheast,
    BrazilSouth,
    CanadaCentral,
    CentralIndia,
    CentralUs,
    EastAsia,
    EastUs,
    EastUs2,
    FranceCentral,
    JapanEast,
    JapanWest,
    KoreaCentral,
    MexicoCentral,
    NorthCentralUs,
    NorthEurope,
    SouthCentralUs,
    SoutheastAsia,
    SouthAfricaNorth,
    SwedenCentral,
    UaeNorth,
    UkSouth,
    WestCentralUs,
    WestEurope,
    WestUs,
    WestUs2,
    WestUs3,
    /// `INVALID_REGION`: what an unknown name reads as.
    InvalidRegion,
}

impl RealmsRegion {
    /// `values()`, in vanilla's order.
    pub const ALL: [Self; 28] = [
        Self::AustraliaEast,
        Self::AustraliaSoutheast,
        Self::BrazilSouth,
        Self::CanadaCentral,
        Self::CentralIndia,
        Self::CentralUs,
        Self::EastAsia,
        Self::EastUs,
        Self::EastUs2,
        Self::FranceCentral,
        Self::JapanEast,
        Self::JapanWest,
        Self::KoreaCentral,
        Self::MexicoCentral,
        Self::NorthCentralUs,
        Self::NorthEurope,
        Self::SouthCentralUs,
        Self::SoutheastAsia,
        Self::SouthAfricaNorth,
        Self::SwedenCentral,
        Self::UaeNorth,
        Self::UkSouth,
        Self::WestCentralUs,
        Self::WestEurope,
        Self::WestUs,
        Self::WestUs2,
        Self::WestUs3,
        Self::InvalidRegion,
    ];

    /// `(nameId, translationKey, enum constant name)`.
    #[allow(clippy::too_many_lines)] // One arm per region.
    fn names(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::AustraliaEast => (
                "AustraliaEast",
                "realms.configuration.region.australia_east",
                "AUSTRALIA_EAST",
            ),
            Self::AustraliaSoutheast => (
                "AustraliaSoutheast",
                "realms.configuration.region.australia_southeast",
                "AUSTRALIA_SOUTHEAST",
            ),
            Self::BrazilSouth => (
                "BrazilSouth",
                "realms.configuration.region.brazil_south",
                "BRAZIL_SOUTH",
            ),
            Self::CanadaCentral => (
                "CanadaCentral",
                "realms.configuration.region.canada_central",
                "CANADA_CENTRAL",
            ),
            Self::CentralIndia => (
                "CentralIndia",
                "realms.configuration.region.central_india",
                "CENTRAL_INDIA",
            ),
            Self::CentralUs => (
                "CentralUs",
                "realms.configuration.region.central_us",
                "CENTRAL_US",
            ),
            Self::EastAsia => (
                "EastAsia",
                "realms.configuration.region.east_asia",
                "EAST_ASIA",
            ),
            Self::EastUs => ("EastUs", "realms.configuration.region.east_us", "EAST_US"),
            Self::EastUs2 => (
                "EastUs2",
                "realms.configuration.region.east_us_2",
                "EAST_US_2",
            ),
            Self::FranceCentral => (
                "FranceCentral",
                "realms.configuration.region.france_central",
                "FRANCE_CENTRAL",
            ),
            Self::JapanEast => (
                "JapanEast",
                "realms.configuration.region.japan_east",
                "JAPAN_EAST",
            ),
            Self::JapanWest => (
                "JapanWest",
                "realms.configuration.region.japan_west",
                "JAPAN_WEST",
            ),
            Self::KoreaCentral => (
                "KoreaCentral",
                "realms.configuration.region.korea_central",
                "KOREA_CENTRAL",
            ),
            Self::MexicoCentral => (
                "MexicoCentral",
                "realms.configuration.region.mexico_central",
                "MEXICO_CENTRAL",
            ),
            Self::NorthCentralUs => (
                "NorthCentralUs",
                "realms.configuration.region.north_central_us",
                "NORTH_CENTRAL_US",
            ),
            Self::NorthEurope => (
                "NorthEurope",
                "realms.configuration.region.north_europe",
                "NORTH_EUROPE",
            ),
            Self::SouthCentralUs => (
                "SouthCentralUs",
                "realms.configuration.region.south_central_us",
                "SOUTH_CENTRAL_US",
            ),
            Self::SoutheastAsia => (
                "SoutheastAsia",
                "realms.configuration.region.southeast_asia",
                "SOUTHEAST_ASIA",
            ),
            Self::SouthAfricaNorth => (
                "SouthAfricaNorth",
                "realms.configuration.region.south_africa_north",
                "SOUTH_AFRICA_NORTH",
            ),
            Self::SwedenCentral => (
                "SwedenCentral",
                "realms.configuration.region.sweden_central",
                "SWEDEN_CENTRAL",
            ),
            Self::UaeNorth => (
                "UAENorth",
                "realms.configuration.region.uae_north",
                "UAE_NORTH",
            ),
            Self::UkSouth => (
                "UKSouth",
                "realms.configuration.region.uk_south",
                "UK_SOUTH",
            ),
            Self::WestCentralUs => (
                "WestCentralUs",
                "realms.configuration.region.west_central_us",
                "WEST_CENTRAL_US",
            ),
            Self::WestEurope => (
                "WestEurope",
                "realms.configuration.region.west_europe",
                "WEST_EUROPE",
            ),
            Self::WestUs => ("WestUs", "realms.configuration.region.west_us", "WEST_US"),
            Self::WestUs2 => (
                "WestUs2",
                "realms.configuration.region.west_us_2",
                "WEST_US_2",
            ),
            Self::WestUs3 => (
                "WestUs3",
                "realms.configuration.region.west_us_3",
                "WEST_US_3",
            ),
            Self::InvalidRegion => ("invalid", "", "INVALID_REGION"),
        }
    }

    /// `nameId`: the service's name for it.
    #[must_use]
    pub fn name_id(self) -> &'static str {
        self.names().0
    }

    /// `translationKey`; empty for [`Self::InvalidRegion`].
    #[must_use]
    pub fn translation_key(self) -> &'static str {
        self.names().1
    }

    /// `findByNameId`.
    #[must_use]
    pub fn find_by_name_id(name_id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|region| region.name_id() == name_id)
    }

    /// `RealmsRegionJsonAdapter.read`: an unknown name is [`Self::InvalidRegion`]. Gson's
    /// enum names (`EAST_US`) are read too.
    #[must_use]
    pub fn from_json_name(name: &str) -> Self {
        Self::find_by_name_id(name)
            .or_else(|| {
                Self::ALL
                    .into_iter()
                    .find(|region| region.names().2 == name)
            })
            .unwrap_or_else(|| {
                melon_base::warn!("Unsupported RealmsRegion {name}");
                Self::InvalidRegion
            })
    }
}

impl Serialize for RealmsRegion {
    /// `RealmsRegionJsonAdapter.write`: the `nameId`.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name_id())
    }
}

impl<'de> Deserialize<'de> for RealmsRegion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Ok(Self::from_json_name(&name))
    }
}

/// `ServiceQuality`: how well a region would serve the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ServiceQuality {
    /// `GREAT` (1).
    Great,
    /// `GOOD` (2).
    Good,
    /// `OKAY` (3).
    Okay,
    /// `POOR` (4).
    Poor,
    /// `UNKNOWN` (5): also what an unknown value reads as.
    Unknown,
}

impl ServiceQuality {
    /// `values()`.
    pub const ALL: [Self; 5] = [
        Self::Great,
        Self::Good,
        Self::Okay,
        Self::Poor,
        Self::Unknown,
    ];

    /// `getValue`.
    #[must_use]
    pub fn value(self) -> i32 {
        match self {
            Self::Great => 1,
            Self::Good => 2,
            Self::Okay => 3,
            Self::Poor => 4,
            Self::Unknown => 5,
        }
    }

    /// `getIcon`: the GUI sprite (`minecraft:` namespace).
    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            Self::Great => "icon/ping_5",
            Self::Good => "icon/ping_4",
            Self::Okay => "icon/ping_3",
            Self::Poor => "icon/ping_2",
            Self::Unknown => "icon/ping_unknown",
        }
    }

    /// `byValue`.
    #[must_use]
    pub fn by_value(value: i32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|quality| quality.value() == value)
    }
}

impl Serialize for ServiceQuality {
    /// `RealmsServiceQualityJsonAdapter.write`: the value.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(self.value())
    }
}

impl<'de> Deserialize<'de> for ServiceQuality {
    /// `RealmsServiceQualityJsonAdapter.read`: an unknown value is [`Self::Unknown`]; Gson's
    /// enum names (`GREAT`) are read too.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        let quality = match &value {
            serde_json::Value::String(name) => match name.as_str() {
                "GREAT" => Some(Self::Great),
                "GOOD" => Some(Self::Good),
                "OKAY" => Some(Self::Okay),
                "POOR" => Some(Self::Poor),
                "UNKNOWN" => Some(Self::Unknown),
                other => other.parse().ok().and_then(Self::by_value),
            },
            other => Some(
                super::super::json::as_i32(other)
                    .map(Self::by_value)
                    .map_err(|e| D::Error::custom(e.0))?
                    .unwrap_or(Self::Unknown),
            ),
        };
        Ok(quality.unwrap_or_else(|| {
            melon_base::warn!("Unsupported ServiceQuality {value}");
            Self::Unknown
        }))
    }
}

/// `RegionSelectionPreference`: who picks the region.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RegionSelectionPreference {
    /// `AUTOMATIC_PLAYER` (0): the best for the players.
    AutomaticPlayer,
    /// `AUTOMATIC_OWNER` (1): the best for the owner.
    AutomaticOwner,
    /// `MANUAL` (2): the preferred region.
    Manual,
}

impl RegionSelectionPreference {
    /// `DEFAULT_SELECTION`.
    pub const DEFAULT_SELECTION: Self = Self::AutomaticPlayer;
    /// `values()`.
    pub const ALL: [Self; 3] = [Self::AutomaticPlayer, Self::AutomaticOwner, Self::Manual];

    /// `id`.
    #[must_use]
    pub fn id(self) -> i32 {
        match self {
            Self::AutomaticPlayer => 0,
            Self::AutomaticOwner => 1,
            Self::Manual => 2,
        }
    }

    /// `translationKey`; empty for [`Self::Manual`].
    #[must_use]
    pub fn translation_key(self) -> &'static str {
        match self {
            Self::AutomaticPlayer => "realms.configuration.region_preference.automatic_player",
            Self::AutomaticOwner => "realms.configuration.region_preference.automatic_owner",
            Self::Manual => "",
        }
    }

    /// `RegionSelectionPreferenceJsonAdapter.read`: an unknown id is [`Self::DEFAULT_SELECTION`].
    #[must_use]
    pub fn from_id(id: i32) -> Self {
        Self::ALL
            .into_iter()
            .find(|preference| preference.id() == id)
            .unwrap_or_else(|| {
                melon_base::warn!("Unsupported RegionSelectionPreference {id}");
                Self::DEFAULT_SELECTION
            })
    }
}

impl Serialize for RegionSelectionPreference {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(self.id())
    }
}

impl<'de> Deserialize<'de> for RegionSelectionPreference {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        if value.is_null() {
            return Ok(Self::DEFAULT_SELECTION);
        }
        super::super::json::as_i32(&value)
            .map(Self::from_id)
            .map_err(|e| D::Error::custom(e.0))
    }
}

/// `RegionSelectionPreferenceDto`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RegionSelectionPreferenceDto {
    /// `regionSelectionPreference`.
    #[serde(rename = "regionSelectionPreference", default = "default_selection")]
    pub region_selection_preference: RegionSelectionPreference,
    /// `preferredRegion`.
    #[serde(
        rename = "preferredRegion",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub preferred_region: Option<RealmsRegion>,
}

fn default_selection() -> RegionSelectionPreference {
    RegionSelectionPreference::DEFAULT_SELECTION
}

impl RegionSelectionPreferenceDto {
    /// `DEFAULT`: automatic for the owner, no region.
    pub const DEFAULT: Self = Self {
        region_selection_preference: RegionSelectionPreference::AutomaticOwner,
        preferred_region: None,
    };

    /// `new RegionSelectionPreferenceDto(preference, region)`.
    #[must_use]
    pub fn new(preference: RegionSelectionPreference, region: Option<RealmsRegion>) -> Self {
        Self {
            region_selection_preference: preference,
            preferred_region: region,
        }
    }
}

impl Default for RegionSelectionPreferenceDto {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// `RegionDataDto`: one region and how well it would serve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RegionDataDto {
    /// `regionName`.
    #[serde(
        rename = "regionName",
        default = "invalid_region",
        deserialize_with = "region_or_invalid"
    )]
    pub region: RealmsRegion,
    /// `serviceQuality`.
    #[serde(
        rename = "serviceQuality",
        default = "unknown_quality",
        deserialize_with = "quality_or_unknown"
    )]
    pub service_quality: ServiceQuality,
}

fn invalid_region() -> RealmsRegion {
    RealmsRegion::InvalidRegion
}

fn unknown_quality() -> ServiceQuality {
    ServiceQuality::Unknown
}

fn region_or_invalid<'de, D: Deserializer<'de>>(deserializer: D) -> Result<RealmsRegion, D::Error> {
    Ok(Option::<RealmsRegion>::deserialize(deserializer)?.unwrap_or(RealmsRegion::InvalidRegion))
}

fn quality_or_unknown<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<ServiceQuality, D::Error> {
    Ok(Option::<ServiceQuality>::deserialize(deserializer)?.unwrap_or(ServiceQuality::Unknown))
}

/// `PreferredRegionsDto`: the regions the owner may pick from, best first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreferredRegionsDto {
    /// `regionDataList`.
    #[serde(
        rename = "regionDataList",
        default,
        deserialize_with = "crate::json::nullable"
    )]
    pub region_data: Vec<RegionDataDto>,
}

impl PreferredRegionsDto {
    /// `empty`.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }
}

/// `RegionPingResult`: a region's average connect time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionPingResult {
    /// `regionName`.
    #[serde(rename = "regionName")]
    pub region_name: String,
    /// `ping` in milliseconds.
    pub ping: i32,
}

impl fmt::Display for RegionPingResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} --> {:.2} ms", self.region_name, f64::from(self.ping))
    }
}

/// `PingResult`: what `sendPingResults` posts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingResult {
    /// `pingResults`.
    #[serde(rename = "pingResults")]
    pub ping_results: Vec<RegionPingResult>,
    /// `worldIds`.
    #[serde(rename = "worldIds")]
    pub realm_ids: Vec<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_data_reads_names_and_values() {
        let dto: PreferredRegionsDto = serde_json::from_str(
            r#"{"regionDataList":[
                {"regionName":"EastUs","serviceQuality":1},
                {"regionName":"UAENorth","serviceQuality":4},
                {"regionName":"MoonBase","serviceQuality":9},
                {"regionName":"WEST_EUROPE","serviceQuality":"GOOD"},
                {"regionName":null,"serviceQuality":null}
            ]}"#,
        )
        .unwrap();
        let pairs: Vec<_> = dto
            .region_data
            .iter()
            .map(|d| (d.region, d.service_quality))
            .collect();
        assert_eq!(
            pairs,
            [
                (RealmsRegion::EastUs, ServiceQuality::Great),
                (RealmsRegion::UaeNorth, ServiceQuality::Poor),
                (RealmsRegion::InvalidRegion, ServiceQuality::Unknown),
                (RealmsRegion::WestEurope, ServiceQuality::Good),
                (RealmsRegion::InvalidRegion, ServiceQuality::Unknown),
            ]
        );
        assert_eq!(
            serde_json::to_string(&dto.region_data[0]).unwrap(),
            r#"{"regionName":"EastUs","serviceQuality":1}"#
        );
        let empty: PreferredRegionsDto =
            serde_json::from_str(r#"{"regionDataList":null}"#).unwrap();
        assert_eq!(empty.region_data.len(), 0);
    }

    #[test]
    fn preferences() {
        let dto: RegionSelectionPreferenceDto = serde_json::from_str(
            r#"{"regionSelectionPreference":2,"preferredRegion":"JapanEast"}"#,
        )
        .unwrap();
        assert_eq!(
            dto,
            RegionSelectionPreferenceDto::new(
                RegionSelectionPreference::Manual,
                Some(RealmsRegion::JapanEast)
            )
        );
        let unknown: RegionSelectionPreferenceDto =
            serde_json::from_str(r#"{"regionSelectionPreference":7}"#).unwrap();
        assert_eq!(
            unknown.region_selection_preference,
            RegionSelectionPreference::AutomaticPlayer
        );
        assert_eq!(unknown.preferred_region, None);
        assert_eq!(
            serde_json::to_string(&RegionSelectionPreferenceDto::DEFAULT).unwrap(),
            r#"{"regionSelectionPreference":1}"#
        );
        assert_eq!(
            RegionPingResult {
                region_name: "eu-west-1".into(),
                ping: 42
            }
            .to_string(),
            "eu-west-1 --> 42.00 ms"
        );
        assert_eq!(
            serde_json::to_string(&PingResult {
                ping_results: vec![RegionPingResult {
                    region_name: "a".into(),
                    ping: 1
                }],
                realm_ids: vec![5],
            })
            .unwrap(),
            r#"{"pingResults":[{"regionName":"a","ping":1}],"worldIds":[5]}"#
        );
    }
}

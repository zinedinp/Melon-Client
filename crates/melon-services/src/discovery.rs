//! `MinecraftServicesDiscoveryService`: where each services endpoint lives.

use crate::client::{MinecraftClient, read_json};
use crate::error::ClientError;
use crate::json::nullable;
use serde::Deserialize;
use std::collections::HashMap;

/// `MinecraftServicesEnvironment.PROD`'s discovery URL.
pub const PROD_DISCOVERY_URL: &str = "https://discovery.minecraftservices.com/minecraft/client";
/// `MinecraftServicesEnvironment.STAGING`'s discovery URL.
pub const STAGING_DISCOVERY_URL: &str =
    "https://discovery-staging.minecraftservices.com/minecraft/client";

/// `discovery.Service`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    /// `AUTHENTICATION`.
    Authentication,
    /// `SESSION`.
    Session,
    /// `PLAYER`.
    Player,
    /// `PROFILES`.
    Profiles,
    /// `TELEMETRY`.
    Telemetry,
    /// `SIGNALING`: the push channel's configuration and WebSocket.
    Signaling,
}

/// `discovery.Endpoint`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    /// `uri`; some endpoints (`profiles/getTexture`) have only `validUris`.
    #[serde(default)]
    pub uri: Option<String>,
    /// `validUris`.
    #[serde(default, deserialize_with = "nullable")]
    pub valid_uris: Vec<String>,
}

/// `discovery.Endpoints`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Endpoints {
    /// `endpoints` by key.
    #[serde(default, deserialize_with = "nullable")]
    pub endpoints: HashMap<String, Endpoint>,
}

/// `discovery.Discovery`: each service's endpoints.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Services {
    /// `product`.
    #[serde(default)]
    pub product: Option<String>,
    /// `authentication`.
    #[serde(default)]
    pub authentication: Option<Endpoints>,
    /// `session`.
    #[serde(default)]
    pub session: Option<Endpoints>,
    /// `player`.
    #[serde(default)]
    pub player: Option<Endpoints>,
    /// `profiles`.
    #[serde(default)]
    pub profiles: Option<Endpoints>,
    /// `telemetry`.
    #[serde(default)]
    pub telemetry: Option<Endpoints>,
    /// `signaling`.
    #[serde(default)]
    pub signaling: Option<Endpoints>,
}

impl Services {
    /// `Discovery.mapEndpoints`.
    #[must_use]
    pub fn endpoints(&self, service: Service) -> Option<&Endpoints> {
        match service {
            Service::Authentication => self.authentication.as_ref(),
            Service::Session => self.session.as_ref(),
            Service::Player => self.player.as_ref(),
            Service::Profiles => self.profiles.as_ref(),
            Service::Telemetry => self.telemetry.as_ref(),
            Service::Signaling => self.signaling.as_ref(),
        }
    }
}

/// `DiscoveryResponse`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct DiscoveryResponse {
    /// `environment`: `prod`, `staging`, or `offline` for the fallback.
    #[serde(default)]
    pub environment: Option<String>,
    /// `product`.
    #[serde(default)]
    pub product: Option<String>,
    /// `discovery`.
    #[serde(default, deserialize_with = "nullable")]
    pub discovery: Services,
}

/// The fetched discovery document; offline (every lookup fails) when it couldn't be fetched.
///
/// Vanilla fetches it on a background executor and refetches daily (every few minutes
/// while offline, `RetryableFetch`); here [`Discovery::fetch`] is one blocking fetch and
/// the caller decides when to fetch again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discovery {
    response: Option<DiscoveryResponse>,
}

impl Discovery {
    /// `DiscoveryResponse.offline`: services unavailable.
    #[must_use]
    pub fn offline() -> Self {
        Self { response: None }
    }

    /// Fetches the production document, unauthenticated.
    ///
    /// # Errors
    ///
    /// When it can't be fetched or read; vanilla then stays [`Discovery::offline`].
    pub fn fetch() -> Result<Self, ClientError> {
        Self::fetch_from(PROD_DISCOVERY_URL)
    }

    /// Fetches the document at `url`, unauthenticated (`createDiscoverySupplier`).
    ///
    /// # Errors
    ///
    /// When it can't be fetched or read; vanilla then stays [`Discovery::offline`].
    pub fn fetch_from(url: &str) -> Result<Self, ClientError> {
        match MinecraftClient::unauthenticated().get::<DiscoveryResponse>(url)? {
            Some(response) => Ok(Self::from_response(response)),
            None => Err(ClientError::ServiceUnavailable(format!(
                "Empty discovery document from {url}"
            ))),
        }
    }

    /// A document already read.
    ///
    /// # Errors
    ///
    /// When `text` isn't a discovery document.
    pub fn from_json(text: &str) -> Result<Self, ClientError> {
        Ok(read_json::<DiscoveryResponse>(text)?.map_or_else(Self::offline, Self::from_response))
    }

    /// A parsed document; `environment: offline` stays offline.
    #[must_use]
    pub fn from_response(response: DiscoveryResponse) -> Self {
        Self {
            response: Some(response),
        }
    }

    /// `DiscoveryResponse.isOffline`.
    #[must_use]
    pub fn is_offline(&self) -> bool {
        self.response
            .as_ref()
            .is_none_or(|response| response.environment.as_deref() == Some("offline"))
    }

    /// The document, unless offline.
    #[must_use]
    pub fn response(&self) -> Option<&DiscoveryResponse> {
        self.response.as_ref().filter(|_| !self.is_offline())
    }

    /// `getEndpoint`.
    ///
    /// # Errors
    ///
    /// [`ClientError::ServiceUnavailable`] when offline or the endpoint isn't listed.
    pub fn endpoint(&self, service: Service, key: &str) -> Result<&Endpoint, ClientError> {
        let unavailable = || ClientError::ServiceUnavailable("Services are unavailable".to_owned());
        self.response()
            .ok_or_else(unavailable)?
            .discovery
            .endpoints(service)
            .and_then(|endpoints| endpoints.endpoints.get(key))
            .ok_or_else(unavailable)
    }

    /// `getUrl`.
    ///
    /// # Errors
    ///
    /// [`ClientError::ServiceUnavailable`] when offline or the endpoint (or its `uri`) isn't listed.
    pub fn url(&self, service: Service, key: &str) -> Result<&str, ClientError> {
        self.endpoint(service, key)?
            .uri
            .as_deref()
            .ok_or_else(|| ClientError::ServiceUnavailable("Services are unavailable".to_owned()))
    }

    /// `getValidUris`.
    ///
    /// # Errors
    ///
    /// [`ClientError::ServiceUnavailable`] when offline or the endpoint isn't listed.
    pub fn valid_uris(&self, service: Service, key: &str) -> Result<&[String], ClientError> {
        Ok(&self.endpoint(service, key)?.valid_uris)
    }

    /// `isAllowedTextureDomain`; vanilla lets the offline error escape, here offline allows nothing.
    #[must_use]
    pub fn is_allowed_texture_domain(&self, url: &str) -> bool {
        self.valid_uris(Service::Profiles, "getTexture")
            .unwrap_or_default()
            .iter()
            .any(|valid| url.starts_with(&valid.replace("{textureId}", "")))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::error::ErrorType;

    /// The production document as fetched (2026-12).
    pub(crate) const SAMPLE: &str = r#"{
      "environment" : "prod",
      "product" : "minecraft",
      "discovery" : {
        "authentication" : { "endpoints" : {
          "getPublicKeys" : { "uri" : "https://api.minecraftservices.com/publickeys" }
        } },
        "player" : { "endpoints" : {
          "updatePresence" : { "uri" : "https://api.minecraftservices.com/presence" },
          "sendReport" : { "uri" : "https://api.minecraftservices.com/player/report" },
          "getAttributes" : { "uri" : "https://api.minecraftservices.com/player/attributes" },
          "getFriends" : { "uri" : "https://api.minecraftservices.com/friends" },
          "getCertificates" : { "uri" : "https://api.minecraftservices.com/player/certificates" },
          "updateAttributes" : { "uri" : "https://api.minecraftservices.com/player/attributes" },
          "updateFriends" : { "uri" : "https://api.minecraftservices.com/friends" },
          "getBlocklist" : { "uri" : "https://api.minecraftservices.com/privacy/blocklist" }
        } },
        "profiles" : { "endpoints" : {
          "getTexture" : { "validUris" : [ "https://textures.minecraft.net/texture/{textureId}", "http://textures.minecraft.net/texture/{textureId}" ] }
        } },
        "signaling" : { "endpoints" : {
          "connect" : { "uri" : "{signalingUri}/ws/v1.0/messaging/connect/java" }
        } }
      }
    }"#;

    #[test]
    fn looks_up_urls() {
        let discovery = Discovery::from_json(SAMPLE).unwrap();
        assert!(!discovery.is_offline());
        assert_eq!(
            discovery.url(Service::Player, "getCertificates").unwrap(),
            "https://api.minecraftservices.com/player/certificates"
        );
        assert_eq!(
            discovery
                .url(Service::Authentication, "getPublicKeys")
                .unwrap(),
            "https://api.minecraftservices.com/publickeys"
        );
        assert_eq!(
            discovery
                .url(Service::Player, "nope")
                .map_err(|error| error.kind()),
            Err(ErrorType::ServiceUnavailable)
        );
        assert_eq!(
            discovery
                .url(Service::Session, "join")
                .map_err(|error| error.kind()),
            Err(ErrorType::ServiceUnavailable)
        );
        assert_eq!(
            discovery
                .url(Service::Profiles, "getTexture")
                .map_err(|error| error.kind()),
            Err(ErrorType::ServiceUnavailable)
        );
        assert_eq!(
            discovery.url(Service::Signaling, "connect").unwrap(),
            "{signalingUri}/ws/v1.0/messaging/connect/java"
        );
        assert_eq!(
            discovery
                .url(Service::Signaling, "getConfiguration")
                .map_err(|error| error.kind()),
            Err(ErrorType::ServiceUnavailable)
        );
        assert!(discovery.is_allowed_texture_domain("https://textures.minecraft.net/texture/abc"));
        assert!(!discovery.is_allowed_texture_domain("https://evil.example/texture/abc"));
    }

    #[test]
    fn offline_is_unavailable() {
        for discovery in [
            Discovery::offline(),
            Discovery::from_json(
                r#"{"environment":"offline","product":"minecraft","discovery":{}}"#,
            )
            .unwrap(),
        ] {
            assert!(discovery.is_offline());
            assert_eq!(
                discovery
                    .url(Service::Player, "getAttributes")
                    .map_err(|error| error.kind()),
                Err(ErrorType::ServiceUnavailable)
            );
        }
    }
}

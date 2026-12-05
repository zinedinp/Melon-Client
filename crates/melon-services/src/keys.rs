//! The profile key pair (`player/getCertificates`) and the services' public keys (`getPublicKeys`).

use crate::client::MinecraftClient;
use crate::discovery::{Discovery, Service};
use crate::error::ClientError;
use crate::json::nullable;
use crate::time::parse_instant;
use serde::Deserialize;
use std::fmt;
use std::time::SystemTime;

/// `Crypt.PEM_RSA_PRIVATE_KEY_HEADER`.
pub const PEM_RSA_PRIVATE_KEY_HEADER: &str = "-----BEGIN RSA PRIVATE KEY-----";
/// `Crypt.PEM_RSA_PRIVATE_KEY_FOOTER`.
pub const PEM_RSA_PRIVATE_KEY_FOOTER: &str = "-----END RSA PRIVATE KEY-----";
/// `Crypt.RSA_PUBLIC_KEY_HEADER`.
pub const RSA_PUBLIC_KEY_HEADER: &str = "-----BEGIN RSA PUBLIC KEY-----";
/// `Crypt.RSA_PUBLIC_KEY_FOOTER`.
pub const RSA_PUBLIC_KEY_FOOTER: &str = "-----END RSA PUBLIC KEY-----";

/// A PEM body that isn't MIME base64 (`CryptException`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PemError(String);

impl fmt::Display for PemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PemError {}

/// `Crypt.rsaStringToKey` up to the key bytes: the text between header and footer, MIME base64-decoded.
///
/// # Errors
///
/// When the footer is missing after a header, or the body isn't base64.
pub fn pem_to_der(input: &str, header: &str, footer: &str) -> Result<Vec<u8>, PemError> {
    let body = match input.find(header) {
        Some(begin) => {
            let begin = begin + header.len();
            let end = input[begin..]
                .find(footer)
                .ok_or_else(|| PemError(format!("Missing {footer}")))?;
            &input[begin..begin + end]
        }
        None => input,
    };
    mime_decode(body)
}

/// `Crypt.stringToPemRsaPrivateKey` up to the PKCS#8 DER bytes.
///
/// # Errors
///
/// See [`pem_to_der`].
pub fn private_key_der(pem: &str) -> Result<Vec<u8>, PemError> {
    pem_to_der(pem, PEM_RSA_PRIVATE_KEY_HEADER, PEM_RSA_PRIVATE_KEY_FOOTER)
}

/// `Crypt.stringToRsaPublicKey` up to the X.509 `SubjectPublicKeyInfo` DER bytes.
///
/// # Errors
///
/// See [`pem_to_der`].
pub fn public_key_der(pem: &str) -> Result<Vec<u8>, PemError> {
    pem_to_der(pem, RSA_PUBLIC_KEY_HEADER, RSA_PUBLIC_KEY_FOOTER)
}

/// `Base64.getMimeDecoder().decode`: characters outside the alphabet are skipped.
fn mime_decode(text: &str) -> Result<Vec<u8>, PemError> {
    let mut clean: String = text
        .chars()
        .filter(|&c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
        .collect();
    // The MIME decoder stops at the first padding character.
    if let Some(pad) = clean.find('=') {
        let end = clean[pad..]
            .find(|c| c != '=')
            .map_or(clean.len(), |len| pad + len);
        clean.truncate(end);
    }
    melon_base::util::base64::decode(&clean).ok_or_else(|| PemError("Invalid base64".to_owned()))
}

/// `KeyPairResponse.KeyPair`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyPairBody {
    /// `privateKey` (PEM).
    #[serde(default, deserialize_with = "nullable")]
    pub private_key: String,
    /// `publicKey` (PEM).
    #[serde(default, deserialize_with = "nullable")]
    pub public_key: String,
}

/// `KeyPairResponse`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyPairResponse {
    /// `keyPair`.
    #[serde(default)]
    pub key_pair: Option<KeyPairBody>,
    /// `publicKeySignatureV2` (base64).
    #[serde(
        default,
        rename = "publicKeySignatureV2",
        deserialize_with = "crate::json::bytes::deserialize_option"
    )]
    pub public_key_signature: Option<Vec<u8>>,
    /// `expiresAt` (ISO instant text).
    #[serde(default)]
    pub expires_at: Option<String>,
    /// `refreshedAfter` (ISO instant text).
    #[serde(default)]
    pub refreshed_after: Option<String>,
}

/// The checked key pair: `AccountProfileKeyPairManager.fetchProfileKeyPair`'s `ProfileKeyPair`.
#[derive(Clone, PartialEq, Eq)]
pub struct ProfileKeyPair {
    /// The private key as sent (PEM).
    pub private_key_pem: String,
    /// The public key as sent (PEM).
    pub public_key_pem: String,
    /// The private key's PKCS#8 DER bytes.
    pub private_key_der: Vec<u8>,
    /// The public key's X.509 `SubjectPublicKeyInfo` DER bytes.
    pub public_key_der: Vec<u8>,
    /// `publicKeySignatureV2`: the services' signature over the public key.
    pub public_key_signature: Vec<u8>,
    /// `expiresAt`.
    pub expires_at: SystemTime,
    /// `refreshedAfter`.
    pub refreshed_after: SystemTime,
}

impl fmt::Debug for ProfileKeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfileKeyPair")
            .field("public_key_pem", &self.public_key_pem)
            .field("expires_at", &self.expires_at)
            .field("refreshed_after", &self.refreshed_after)
            .finish_non_exhaustive()
    }
}

impl ProfileKeyPair {
    /// `ProfileKeyPair.dueRefresh`: `refreshedAfter` has passed.
    #[must_use]
    pub fn due_refresh(&self) -> bool {
        self.refreshed_after < SystemTime::now()
    }

    /// `ProfilePublicKey.Data.hasExpired`: `expiresAt` has passed.
    #[must_use]
    pub fn has_expired(&self) -> bool {
        self.expires_at < SystemTime::now()
    }

    /// `fetchProfileKeyPair` / `parsePublicKey` over a response.
    ///
    /// # Errors
    ///
    /// [`KeyPairError::Malformed`] where vanilla throws a `CryptException`.
    pub fn from_response(response: KeyPairResponse) -> Result<Self, KeyPairError> {
        let missing = || KeyPairError::Malformed("Missing public key".to_owned());
        let key_pair = response.key_pair.ok_or_else(missing)?;
        let signature = response
            .public_key_signature
            .filter(|signature| !signature.is_empty())
            .ok_or_else(missing)?;
        if key_pair.public_key.is_empty() {
            return Err(missing());
        }
        let instant = |text: Option<&str>, what: &str| {
            text.and_then(parse_instant)
                .ok_or_else(|| KeyPairError::Malformed(format!("Malformed {what}")))
        };
        let expires_at = instant(response.expires_at.as_deref(), "expiresAt")?;
        let public_key_der = public_key_der(&key_pair.public_key)
            .map_err(|error| KeyPairError::Malformed(error.to_string()))?;
        let private_key_der = private_key_der(&key_pair.private_key)
            .map_err(|error| KeyPairError::Malformed(error.to_string()))?;
        let refreshed_after = instant(response.refreshed_after.as_deref(), "refreshedAfter")?;
        Ok(Self {
            private_key_pem: key_pair.private_key,
            public_key_pem: key_pair.public_key,
            private_key_der,
            public_key_der,
            public_key_signature: signature,
            expires_at,
            refreshed_after,
        })
    }
}

/// Why no key pair came back.
#[derive(Clone, Debug, PartialEq)]
pub enum KeyPairError {
    /// `getKeyPair` returned null (failed request, or no body); vanilla is then left without a key pair.
    Unavailable(Option<ClientError>),
    /// `CryptException`: a malformed answer; vanilla then keeps the cached key pair.
    Malformed(String),
}

impl fmt::Display for KeyPairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(Some(error)) => write!(f, "No profile key pair: {error}"),
            Self::Unavailable(None) => f.write_str("No profile key pair: empty answer"),
            Self::Malformed(message) => write!(f, "Malformed profile key pair: {message}"),
        }
    }
}

impl std::error::Error for KeyPairError {}

/// `MinecraftServicesUserApiService.getKeyPair` + `AccountProfileKeyPairManager.fetchProfileKeyPair`.
///
/// # Errors
///
/// See [`KeyPairError`].
pub fn fetch_key_pair(
    client: &MinecraftClient,
    discovery: &Discovery,
) -> Result<ProfileKeyPair, KeyPairError> {
    let response = discovery
        .url(Service::Player, "getCertificates")
        .and_then(|url| client.post_empty::<KeyPairResponse>(url))
        .map_err(|error| KeyPairError::Unavailable(Some(error)))?
        .ok_or(KeyPairError::Unavailable(None))?;
    ProfileKeyPair::from_response(response)
}

/// `MinecraftServicesKeyInfo.KeyData`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyData {
    #[serde(deserialize_with = "crate::json::bytes::deserialize")]
    public_key: Vec<u8>,
}

/// `MinecraftServicesKeyInfo.KeySetResponse`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeySetResponse {
    #[serde(default, deserialize_with = "nullable")]
    profile_property_keys: Vec<KeyData>,
    #[serde(default, deserialize_with = "nullable")]
    player_certificate_keys: Vec<KeyData>,
}

/// `ServicesKeySet`: the services' RSA public keys as X.509 `SubjectPublicKeyInfo` DER.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServicesKeySet {
    /// `ServicesKeyType.PROFILE_PROPERTY`: verify signed profile properties (textures).
    pub profile_property_keys: Vec<Vec<u8>>,
    /// `ServicesKeyType.PROFILE_KEY`: verify players' profile public keys.
    pub player_certificate_keys: Vec<Vec<u8>>,
}

impl ServicesKeySet {
    /// The `getPublicKeys` answer.
    ///
    /// # Errors
    ///
    /// When `text` isn't a key set; an empty text is an empty set.
    pub fn from_json(text: &str) -> Result<Self, ClientError> {
        Ok(crate::client::read_json::<KeySetResponse>(text)?.map_or_default(Self::from_response))
    }

    fn from_response(response: KeySetResponse) -> Self {
        let der = |keys: Vec<KeyData>| keys.into_iter().map(|key| key.public_key).collect();
        Self {
            profile_property_keys: der(response.profile_property_keys),
            player_certificate_keys: der(response.player_certificate_keys),
        }
    }
}

/// `MinecraftServicesKeyInfo.fetch`, unauthenticated. `None`: no body (vanilla retries later).
///
/// Vanilla parses each key as an RSA `X509EncodedKeySpec` and refetches daily
/// (`RetryableFetch`); here the DER bytes go to the caller, who does both.
///
/// # Errors
///
/// See [`ClientError`].
pub fn fetch_services_key_set(
    discovery: &Discovery,
) -> Result<Option<ServicesKeySet>, ClientError> {
    let url = discovery.url(Service::Authentication, "getPublicKeys")?;
    Ok(MinecraftClient::unauthenticated()
        .get::<KeySetResponse>(url)?
        .map(ServicesKeySet::from_response))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn pem_strips_header_and_footer() {
        let pem = "-----BEGIN RSA PUBLIC KEY-----\nAAEC\nAwQ=\n-----END RSA PUBLIC KEY-----\n";
        assert_eq!(public_key_der(pem).unwrap(), vec![0, 1, 2, 3, 4]);
        let private =
            "-----BEGIN RSA PRIVATE KEY-----\r\nAAECAwQF\r\n-----END RSA PRIVATE KEY-----";
        assert_eq!(private_key_der(private).unwrap(), vec![0, 1, 2, 3, 4, 5]);
        // Without a header the whole text is the body, as in `rsaStringToKey`.
        assert_eq!(public_key_der("AAEC").unwrap(), vec![0, 1, 2]);
        assert!(public_key_der("-----BEGIN RSA PUBLIC KEY-----\nAAEC").is_err());
        assert!(
            private_key_der("-----BEGIN RSA PRIVATE KEY-----\nA\n-----END RSA PRIVATE KEY-----")
                .is_err()
        );
    }

    #[test]
    fn key_pair_response() {
        let json = r#"{
            "keyPair": {
                "privateKey": "-----BEGIN RSA PRIVATE KEY-----\nAAEC\n-----END RSA PRIVATE KEY-----\n",
                "publicKey": "-----BEGIN RSA PUBLIC KEY-----\nAwQF\n-----END RSA PUBLIC KEY-----\n"
            },
            "publicKeySignature": "AAAA",
            "publicKeySignatureV2": "BgcI",
            "expiresAt": "2026-12-07T10:00:00.123456Z",
            "refreshedAfter": "2026-12-06T22:00:00.123456Z"
        }"#;
        let response: KeyPairResponse = serde_json::from_str(json).unwrap();
        let pair = ProfileKeyPair::from_response(response).unwrap();
        assert_eq!(pair.private_key_der, vec![0, 1, 2]);
        assert_eq!(pair.public_key_der, vec![3, 4, 5]);
        assert_eq!(pair.public_key_signature, vec![6, 7, 8]);
        assert_eq!(
            pair.expires_at,
            UNIX_EPOCH + Duration::new(1_796_637_600, 123_456_000)
        );
        assert_eq!(
            pair.refreshed_after,
            UNIX_EPOCH + Duration::new(1_796_594_400, 123_456_000)
        );
        assert!(!format!("{pair:?}").contains("PRIVATE"));
    }

    #[test]
    fn key_pair_missing_parts() {
        let malformed = |json: &str| {
            matches!(
                ProfileKeyPair::from_response(serde_json::from_str(json).unwrap()),
                Err(KeyPairError::Malformed(_))
            )
        };
        assert!(malformed("{}"));
        assert!(malformed(
            r#"{"keyPair":{"privateKey":"AAEC","publicKey":"AAEC"},"publicKeySignatureV2":"","expiresAt":"2026-12-07T10:00:00Z","refreshedAfter":"2026-12-07T10:00:00Z"}"#
        ));
        assert!(malformed(
            r#"{"keyPair":{"privateKey":"AAEC","publicKey":""},"publicKeySignatureV2":"AAEC","expiresAt":"2026-12-07T10:00:00Z","refreshedAfter":"2026-12-07T10:00:00Z"}"#
        ));
        assert!(malformed(
            r#"{"keyPair":{"privateKey":"AAEC","publicKey":"AAEC"},"publicKeySignatureV2":"AAEC","expiresAt":"tomorrow","refreshedAfter":"2026-12-07T10:00:00Z"}"#
        ));
        assert!(!malformed(
            r#"{"keyPair":{"privateKey":"AAEC","publicKey":"AAEC"},"publicKeySignatureV2":"AAEC","expiresAt":"2026-12-07T10:00:00Z","refreshedAfter":"2026-12-07T10:00:00Z"}"#
        ));
    }

    #[test]
    fn services_key_set() {
        let set = ServicesKeySet::from_json(
            r#"{"profilePropertyKeys":[{"publicKey":"AAEC"},{"publicKey":"AwQ="}],"playerCertificateKeys":[{"publicKey":"BQ"}]}"#,
        )
        .unwrap();
        assert_eq!(set.profile_property_keys, vec![vec![0, 1, 2], vec![3, 4]]);
        assert_eq!(set.player_certificate_keys, vec![vec![5]]);
        assert_eq!(
            ServicesKeySet::from_json(r#"{"profilePropertyKeys":null}"#).unwrap(),
            ServicesKeySet::default()
        );
        assert!(
            ServicesKeySet::from_json(r#"{"playerCertificateKeys":[{"publicKey":"!!"}]}"#).is_err()
        );
    }
}

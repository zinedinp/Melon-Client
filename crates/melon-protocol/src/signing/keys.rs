//! Profile keys and the services keys that vouch for them (`ProfilePublicKey`, `ProfileKeyPair`).

use anyhow::Result;
use rsa::pkcs1v15::{Signature, SigningKey, VerifyingKey};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::sha2::Sha256;
use rsa::signature::{SignatureEncoding, Signer, Verifier as _};
use rsa::{PrivateKey, PublicKey};

use crate::reader::Reader;

/// `ProfilePublicKey.EXPIRY_GRACE_PERIOD`: eight hours, in milliseconds.
pub const EXPIRY_GRACE_MILLIS: i64 = 8 * 60 * 60 * 1000;

/// Why a key could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// The DER bytes are not an RSA key.
    Malformed,
    /// `multiplayer.disconnect.invalid_public_key_signature`.
    InvalidSignature,
}

impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Malformed => "malformed RSA key",
            Self::InvalidSignature => "invalid profile public key signature",
        })
    }
}

impl std::error::Error for KeyError {}

/// `ProfilePublicKey.Data`: a player's chat key as Mojang signed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKeyData {
    pub expires_at_millis: i64,
    /// X.509 `SubjectPublicKeyInfo` DER.
    pub key_der: Vec<u8>,
    /// Mojang's signature over the profile id, the expiry and the key.
    pub key_signature: Vec<u8>,
}

impl PublicKeyData {
    /// `ProfilePublicKey.Data.STREAM_CODEC`.
    ///
    /// # Errors
    ///
    /// When the body is malformed.
    pub fn read(r: &mut Reader<'_>) -> Result<Self> {
        let expires_at_millis = r.i64_be()?;
        let key_len = r.count(512)?;
        let key_der = r.bytes(key_len)?;
        let signature_len = r.count(4096)?;
        let key_signature = r.bytes(signature_len)?;
        Ok(Self {
            expires_at_millis,
            key_der,
            key_signature,
        })
    }

    /// `ProfilePublicKey.Data.STREAM_CODEC`.
    ///
    /// # Errors
    ///
    /// When writing fails.
    pub fn write(&self, buf: &mut Vec<u8>) -> Result<()> {
        use miraculix::cast::Cast;
        buf.extend_from_slice(&self.expires_at_millis.to_be_bytes());
        crate::varint::write_var_int(buf, self.key_der.len().saturating_as::<i32>())?;
        buf.extend_from_slice(&self.key_der);
        crate::varint::write_var_int(buf, self.key_signature.len().saturating_as::<i32>())?;
        buf.extend_from_slice(&self.key_signature);
        Ok(())
    }

    /// `hasExpired(gracePeriod)` at `now_millis`.
    #[must_use]
    pub fn has_expired(&self, now_millis: i64, grace_millis: i64) -> bool {
        self.expires_at_millis.saturating_add(grace_millis) < now_millis
    }

    /// `signedPayload`: what Mojang's services key signed.
    fn signed_payload(&self, profile: uuid::Uuid) -> Vec<u8> {
        let mut payload = Vec::with_capacity(24 + self.key_der.len());
        payload.extend_from_slice(profile.as_bytes());
        payload.extend_from_slice(&self.expires_at_millis.to_be_bytes());
        payload.extend_from_slice(&self.key_der);
        payload
    }

    /// `ProfilePublicKey.createValidated`: the key, if the services vouch for it.
    ///
    /// # Errors
    ///
    /// When the signature does not hold or the key is malformed.
    pub fn validate(
        &self,
        services: &ServicesKeys,
        profile: uuid::Uuid,
    ) -> Result<Verifier, KeyError> {
        if !services.verify(&self.signed_payload(profile), &self.key_signature) {
            return Err(KeyError::InvalidSignature);
        }
        Verifier::from_der(&self.key_der)
    }
}

/// `SignatureValidator.from(key, "SHA256withRSA")`.
#[derive(Clone, Debug)]
pub struct Verifier(VerifyingKey<Sha256>);

impl Verifier {
    /// A key from X.509 DER.
    ///
    /// # Errors
    ///
    /// When the DER is not an RSA public key.
    pub fn from_der(der: &[u8]) -> Result<Self, KeyError> {
        PublicKey::from_public_key_der(der)
            .map(|key| Self(VerifyingKey::new(key)))
            .map_err(|_| KeyError::Malformed)
    }

    /// Whether `signature` signs `payload`.
    #[must_use]
    pub fn verify(&self, payload: &[u8], signature: &[u8]) -> bool {
        Signature::try_from(signature)
            .is_ok_and(|signature| self.0.verify(payload, &signature).is_ok())
    }
}

/// `ServicesKeySet` for `PROFILE_KEY`: Mojang's keys for player certificates.
#[derive(Clone, Debug, Default)]
pub struct ServicesKeys(Vec<VerifyingKey<sha1::Sha1>>);

impl ServicesKeys {
    /// The `playerCertificateKeys` of `/publickeys`, as X.509 DER; malformed ones are skipped.
    #[must_use]
    pub fn from_der<'a>(keys: impl IntoIterator<Item = &'a [u8]>) -> Self {
        Self(
            keys.into_iter()
                .filter_map(|der| PublicKey::from_public_key_der(der).ok())
                .map(VerifyingKey::new)
                .collect(),
        )
    }

    /// `ServicesKeySet.keys(PROFILE_KEY)` is empty: keys can't be checked
    /// (`canValidateProfileKeys` is false).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `SignatureValidator.from(keySet, type)`: any key's `SHA1withRSA` holds.
    #[must_use]
    pub fn verify(&self, payload: &[u8], signature: &[u8]) -> bool {
        let Ok(signature) = Signature::try_from(signature) else {
            return false;
        };
        self.0
            .iter()
            .any(|key| key.verify(payload, &signature).is_ok())
    }
}

/// `ProfileKeyPair`: this account's chat key from `player/certificates`.
#[derive(Clone, Debug)]
pub struct ProfileKeyPair {
    signer: SigningKey<Sha256>,
    pub public: PublicKeyData,
    /// `refreshedAfter`: fetch a new pair after this.
    pub refreshed_after_millis: i64,
}

impl ProfileKeyPair {
    /// A pair from PKCS#8 private DER and its signed public half.
    ///
    /// # Errors
    ///
    /// When the private DER is not an RSA key.
    pub fn new(
        private_der: &[u8],
        public: PublicKeyData,
        refreshed_after_millis: i64,
    ) -> Result<Self, KeyError> {
        let key = PrivateKey::from_pkcs8_der(private_der).map_err(|_| KeyError::Malformed)?;
        Ok(Self {
            signer: SigningKey::new(key),
            public,
            refreshed_after_millis,
        })
    }

    /// `dueRefresh`.
    #[must_use]
    pub fn due_refresh(&self, now_millis: i64) -> bool {
        self.refreshed_after_millis < now_millis
    }

    /// `Signer.from(privateKey, "SHA256withRSA").sign`.
    #[must_use]
    pub fn sign(&self, payload: &[u8]) -> Vec<u8> {
        self.signer.sign(payload).to_vec()
    }
}

//! Profile keys and the services keys that vouch for them (`ProfilePublicKey`, `ProfileKeyPair`).
//! The RSA itself is `melon_base::util::crypto::rsa`'s.

use anyhow::Result;
use melon_base::util::crypto::rsa::Signer;
pub use melon_base::util::crypto::rsa::{KeyError, ServicesKeys, Verifier};

use crate::reader::Reader;

/// `ProfilePublicKey.EXPIRY_GRACE_PERIOD`: eight hours, in milliseconds.
pub const EXPIRY_GRACE_MILLIS: i64 = 8 * 60 * 60 * 1000;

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

/// `ProfileKeyPair`: this account's chat key from `player/certificates`.
#[derive(Clone, Debug)]
pub struct ProfileKeyPair {
    signer: Signer,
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
        Ok(Self {
            signer: Signer::from_pkcs8_der(private_der)?,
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
        self.signer.sign(payload)
    }
}

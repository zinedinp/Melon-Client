//! RSA signatures with PKCS#1 v1.5 padding: secure chat's `SHA256withRSA` (vanilla's
//! `Signer` and `SignatureValidator`) and the services' `SHA1withRSA` over profile keys
//! (`ServicesKeySet`). The keys come as DER: X.509 `SubjectPublicKeyInfo` for public keys,
//! PKCS#8 for private ones (see [`pem`](super::pem)).

use ::rsa::pkcs1v15::{Signature, SigningKey, VerifyingKey};
use ::rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use ::rsa::sha2::Sha256;
use ::rsa::signature::{SignatureEncoding, Signer as _, Verifier as _};
use ::rsa::{PrivateKey, PublicKey};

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

/// `Signer.from(privateKey, "SHA256withRSA")`.
#[derive(Clone, Debug)]
pub struct Signer(SigningKey<Sha256>);

impl Signer {
    /// A key from PKCS#8 DER.
    ///
    /// # Errors
    ///
    /// When the DER is not an RSA private key.
    pub fn from_pkcs8_der(der: &[u8]) -> Result<Self, KeyError> {
        PrivateKey::from_pkcs8_der(der)
            .map(|key| Self(SigningKey::new(key)))
            .map_err(|_| KeyError::Malformed)
    }

    /// `Signer.sign`: the signature over `payload`.
    #[must_use]
    pub fn sign(&self, payload: &[u8]) -> Vec<u8> {
        self.0.sign(payload).to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};

    fn key() -> PrivateKey {
        PrivateKey::new(&mut rand::rng(), 2048).unwrap()
    }

    fn public_der(key: &PrivateKey) -> Vec<u8> {
        key.to_public_key().to_public_key_der().unwrap().into_vec()
    }

    #[test]
    fn a_signature_verifies_for_its_payload_only() {
        let key = key();
        let signer = Signer::from_pkcs8_der(key.to_pkcs8_der().unwrap().as_bytes()).unwrap();
        let verifier = Verifier::from_der(&public_der(&key)).unwrap();
        let signature = signer.sign(b"hello");
        assert_eq!(signature.len(), 256);
        assert!(verifier.verify(b"hello", &signature));
        assert!(!verifier.verify(b"hullo", &signature));
        assert!(!verifier.verify(b"hello", &signature[1..]));
        let other = Verifier::from_der(&public_der(&self::key())).unwrap();
        assert!(!other.verify(b"hello", &signature));
    }

    #[test]
    fn malformed_keys_are_refused() {
        assert_eq!(
            Verifier::from_der(&[1, 2, 3]).err(),
            Some(KeyError::Malformed)
        );
        assert_eq!(
            Signer::from_pkcs8_der(&[1, 2, 3]).err(),
            Some(KeyError::Malformed)
        );
    }

    /// Any one services key vouches; malformed ones are left out.
    #[test]
    fn services_keys_take_any_keys_sha1_signature() {
        let (first, second) = (key(), key());
        let (first_der, second_der) = (public_der(&first), public_der(&second));
        let services = ServicesKeys::from_der([&[1, 2, 3][..], &first_der, &second_der]);
        assert!(!services.is_empty());
        let signature = SigningKey::<sha1::Sha1>::new(second)
            .sign(b"payload")
            .to_vec();
        assert!(services.verify(b"payload", &signature));
        assert!(!services.verify(b"other", &signature));
        assert!(!ServicesKeys::from_der([first_der.as_slice()]).verify(b"payload", &signature));
        assert!(ServicesKeys::default().is_empty());
        assert!(!ServicesKeys::default().verify(b"payload", &signature));
    }
}

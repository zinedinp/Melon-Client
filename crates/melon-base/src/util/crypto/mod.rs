//! Melon's cryptography and integrity checks, all in one place. The protocol, login and
//! services code calls these; what a packet carries or when the login switches a cipher on
//! stays with that code.
//!
//! Always there:
//! - [`hash`]: the SHA-1 every download, asset object and server resource pack is checked
//!   against, lowercase hex, and Java's `Arrays.hashCode` over bytes.
//! - [`pem`]: `Crypt`'s PEM reading, up to the DER bytes of the services' RSA keys.
//! - [`tls`]: the one TLS setup (aws-lc-rs, the webpki roots), for rustls and for ureq agents.
//!
//! With the `crypto` feature (the crates that speak the protocol):
//! - [`cipher`]: the connection's AES-128-CFB8 (`CipherEncoder`, `CipherDecoder`).
//! - [`key_exchange`]: the login's `SessionKeyExchange` (X25519, HKDF and HMAC over SHA-256).
//! - [`rsa`]: secure chat's `SHA256withRSA` and the services' `SHA1withRSA` signatures.

#[cfg(feature = "crypto")]
pub mod cipher;
pub mod hash;
#[cfg(feature = "crypto")]
pub mod key_exchange;
pub mod pem;
#[cfg(feature = "crypto")]
pub mod rsa;
pub mod tls;

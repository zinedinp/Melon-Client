//! Secure chat: profile keys, signed message chains, last-seen messages and the
//! signature cache (vanilla `net.minecraft.network.chat`'s signing types).

mod cache;
mod chain;
mod keys;
mod last_seen;

pub use cache::{PackedSignature, SignatureCache};
pub use chain::{Accepted, Body, Link, LocalSession, RemoteSession, Validator, signed_payload};
pub use keys::{
    EXPIRY_GRACE_MILLIS, KeyError, ProfileKeyPair, PublicKeyData, ServicesKeys, Verifier,
};
pub use last_seen::{LastSeenTracker, LastSeenUpdate, last_seen_checksum};

/// `MessageSignature`: always 256 bytes, a 2048-bit RSA signature.
pub type MessageSignature = Box<[u8; 256]>;

/// `MessageSignature.checksum`: Java's `Arrays.hashCode` of the bytes.
#[must_use]
pub fn signature_checksum(signature: &[u8; 256]) -> i32 {
    signature.iter().fold(1i32, |hash, &byte| {
        hash.wrapping_mul(31)
            .wrapping_add(i32::from(byte.cast_signed()))
    })
}

/// Milliseconds since the Unix epoch, as `Instant.toEpochMilli`.
#[must_use]
pub fn now_millis() -> i64 {
    use miraculix::cast::Cast;
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .saturating_as::<i64>()
}

#[cfg(test)]
mod tests;

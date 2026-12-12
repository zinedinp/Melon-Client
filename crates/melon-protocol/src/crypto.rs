//! Login-phase encryption: vanilla's `SessionKeyExchange` (X25519, HKDF-SHA256) from the
//! client's side. The client is side B, the server side A.

use anyhow::{Context, Result, bail};
use data_encoding::BASE32HEX_NOPAD;
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use pumpkin_util::random::RandomImpl;
use pumpkin_util::random::legacy_rand::LegacyRand;
use sha2::Sha256;
use x25519_dalek::{X25519_BASEPOINT_BYTES, x25519};

type HmacSha256 = Hmac<Sha256>;

/// `SessionKeyExchange.SALT`, after the connection's own salt.
const SALT: [i64; 3] = [
    3_195_254_534_265_565_831,
    8_302_438_179_253_405_948,
    6_794_457_759_077_931_664,
];

/// `SessionKeys.DIGEST_SEPARATOR`.
const SEPARATOR: u8 = b'+';

/// How much of the authentication HMAC goes to the session server.
const AUTH_DIGEST_LENGTH: usize = 25;

/// Java's `getEncoded()` of an X25519 key: an X.509 `SubjectPublicKeyInfo`, this prefix and the
/// 32 key bytes.
const X509_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x6e, 0x03, 0x21, 0x00,
];
const X509_LENGTH: usize = X509_PREFIX.len() + 32;

fn encode_x509(key: &[u8; 32]) -> [u8; X509_LENGTH] {
    let mut encoded = [0; X509_LENGTH];
    encoded[..X509_PREFIX.len()].copy_from_slice(&X509_PREFIX);
    encoded[X509_PREFIX.len()..].copy_from_slice(key);
    encoded
}

fn decode_x509(encoded: &[u8]) -> Option<[u8; 32]> {
    encoded
        .strip_prefix(X509_PREFIX.as_slice())?
        .try_into()
        .ok()
}

/// `SessionCommonInfo`: what the server's `key` packet fixes for both sides.
#[derive(Clone, Copy, Debug)]
pub struct SessionCommonInfo {
    pub protocol_version: i32,
    pub salt: i64,
    pub authentication_requested: bool,
}

/// The client's key pair for one login (`SessionKeyExchange.createClientSide`).
pub struct ClientKeyExchange {
    private_key: [u8; 32],
    public_key: [u8; X509_LENGTH],
}

impl ClientKeyExchange {
    /// A fresh key pair from the thread's CSPRNG.
    #[must_use]
    pub fn new() -> Self {
        use rand::Rng;
        let mut private_key = [0; 32];
        rand::rng().fill_bytes(&mut private_key);
        Self::from_private_key(private_key)
    }

    fn from_private_key(private_key: [u8; 32]) -> Self {
        Self {
            private_key,
            public_key: encode_x509(&x25519(private_key, X25519_BASEPOINT_BYTES)),
        }
    }

    /// X.509-encoded, as the serverbound `key` packet carries it.
    #[must_use]
    pub const fn public_key(&self) -> &[u8] {
        &self.public_key
    }

    /// `SessionKeyExchange.createSessionKeys` with the server, named `server_name`, as peer A.
    ///
    /// # Errors
    ///
    /// When the server's key isn't an X.509 X25519 key, or is of small order.
    pub fn session_keys(
        &self,
        info: SessionCommonInfo,
        server_name: &str,
        server_key: &[u8],
        client_name: &str,
    ) -> Result<SessionKeys> {
        let server_point = decode_x509(server_key).context("the server's key isn't X25519")?;
        let shared_secret = x25519(self.private_key, server_point);
        // Java's XDH agreement refuses it ("Point has small order").
        if shared_secret == [0; 32] {
            bail!("the server's key has small order");
        }

        let mut salt = Vec::with_capacity(8 * (1 + SALT.len()));
        salt.extend_from_slice(&info.salt.to_be_bytes());
        for part in SALT {
            salt.extend_from_slice(&part.to_be_bytes());
        }
        let hkdf = Hkdf::<Sha256>::new(Some(&salt), &shared_secret);
        let auth_params = format!("a={server_name};b={client_name}");
        let connection_params = format!("{auth_params};protocol={}", info.protocol_version);
        let expand = |label: &str, params: &str, out: &mut [u8]| {
            hkdf.expand(format!("{label};{params}").as_bytes(), out)
                .map_err(|_| anyhow::anyhow!("HKDF output too long"))
        };

        let mut keys = SessionKeys {
            info,
            server_name: server_name.to_owned(),
            server_key: encode_x509(&server_point),
            client_name: client_name.to_owned(),
            client_key: self.public_key,
            a_to_b: [0; 16],
            b_to_a: [0; 16],
            auth_key: [0; 32],
            integrity_key: [0; 32],
        };
        expand("a_to_b", &connection_params, &mut keys.a_to_b)?;
        expand("b_to_a", &connection_params, &mut keys.b_to_a)?;
        expand("authenticate", &auth_params, &mut keys.auth_key)?;
        expand("verify", &auth_params, &mut keys.integrity_key)?;
        Ok(keys)
    }
}

impl Default for ClientKeyExchange {
    fn default() -> Self {
        Self::new()
    }
}

/// `SessionKeys`: what both sides derive from the exchange.
pub struct SessionKeys {
    info: SessionCommonInfo,
    server_name: String,
    server_key: [u8; X509_LENGTH],
    client_name: String,
    client_key: [u8; X509_LENGTH],
    a_to_b: [u8; 16],
    b_to_a: [u8; 16],
    auth_key: [u8; 32],
    integrity_key: [u8; 32],
}

impl SessionKeys {
    fn mac(key: &[u8; 32]) -> HmacSha256 {
        <HmacSha256 as KeyInit>::new_from_slice(key).expect("HMAC takes keys of any length")
    }

    /// `computeIntegrityDigest`: the signature the serverbound `key` packet carries.
    #[must_use]
    pub fn integrity_digest(&self) -> [u8; 32] {
        let info = &self.info;
        let mut mac = Self::mac(&self.integrity_key);
        for part in [
            &info.protocol_version.to_be_bytes()[..],
            &info.salt.to_be_bytes(),
            &[if info.authentication_requested { 1 } else { 2 }],
            self.server_name.as_bytes(),
            &self.server_key,
            self.client_name.as_bytes(),
        ] {
            mac.update(part);
            mac.update(&[SEPARATOR]);
        }
        mac.update(&self.client_key);
        mac.finalize().into_bytes().into()
    }

    /// `computeKeysAuthenticationDigest`: the `serverId` for the session server's `join`.
    #[must_use]
    pub fn authentication_digest(&self) -> String {
        let mut mac = Self::mac(&self.auth_key);
        mac.update(&self.server_key);
        mac.update(&[SEPARATOR]);
        mac.update(&self.client_key);
        BASE32HEX_NOPAD.encode(&mac.finalize().into_bytes()[..AUTH_DIGEST_LENGTH])
    }

    /// The client's ciphers, their IVs drawn from the integrity `signature`
    /// (`StreamCryptoUtils.IVGenerator`).
    #[must_use]
    pub fn stream_keys(&self, signature: &[u8]) -> StreamKeys {
        let mut ivs = LegacyRand::from_seed(i64::from(java_array_hash(signature)).cast_unsigned());
        let server_to_client = java_next_bytes(&mut ivs);
        let client_to_server = java_next_bytes(&mut ivs);
        StreamKeys {
            inbound: StreamKey {
                key: self.a_to_b,
                iv: server_to_client,
            },
            outbound: StreamKey {
                key: self.b_to_a,
                iv: client_to_server,
            },
        }
    }
}

/// One direction's AES-128-CFB8 key and IV.
#[derive(Clone, Copy)]
pub struct StreamKey {
    pub key: [u8; 16],
    pub iv: [u8; 16],
}

/// The client's two directions.
#[derive(Clone, Copy)]
pub struct StreamKeys {
    /// Server to client.
    pub inbound: StreamKey,
    /// Client to server.
    pub outbound: StreamKey,
}

/// `Arrays.hashCode(byte[])`.
fn java_array_hash(bytes: &[u8]) -> i32 {
    bytes.iter().fold(1i32, |hash, &byte| {
        hash.wrapping_mul(31)
            .wrapping_add(i32::from(byte.cast_signed()))
    })
}

/// `Random.nextBytes` into 16 bytes: each `nextInt`, low byte first.
fn java_next_bytes(random: &mut LegacyRand) -> [u8; 16] {
    let mut bytes = [0; 16];
    for chunk in bytes.as_chunks_mut::<4>().0 {
        *chunk = random.next_i32().to_le_bytes();
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        use std::fmt::Write as _;
        bytes.iter().fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
    }

    /// Scalar bytes `start + 7 * i`.
    fn scalar(start: u8) -> [u8; 32] {
        std::array::from_fn(|i| start.wrapping_add(7 * u8::try_from(i).unwrap()))
    }

    /// The vectors of Pumpkin's `session_key_exchange` test, taken from vanilla's
    /// `SessionKeyExchange` with the server key from `scalar(1)`, the client key from
    /// `scalar(100)` and the client named "Notch"; here from the other side.
    #[test]
    fn matches_vanilla_key_exchange_as_the_client() {
        let server_key = "302a300506032b656e032100c8feca81be196cdf2cadeabf13c4903d7632dce4955aa68b6e5d9adef54e2616";
        let server_key: Vec<u8> = (0..server_key.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&server_key[i..i + 2], 16).unwrap())
            .collect();
        let client = ClientKeyExchange::from_private_key(scalar(100));
        assert_eq!(
            hex(client.public_key()),
            "302a300506032b656e032100a2ce93c64b85e78a62d23d888e41770269b04dc5565edd1db54030ae3781ef6e"
        );
        let info = SessionCommonInfo {
            protocol_version: 1_073_742_172,
            salt: -1_234_567_890_123_456_789,
            authentication_requested: true,
        };
        let keys = client
            .session_keys(info, "server", &server_key, "Notch")
            .unwrap();

        let signature = keys.integrity_digest();
        assert_eq!(
            hex(&signature),
            "82ea16ffafb1811ca20f4b538fb4ed09e5ecd670eaccbf41f3b7eb474e229804"
        );
        assert_eq!(
            keys.authentication_digest(),
            "TF46N7AVRJ5PNOUJONAKO5PN3BP7JGB3UTQMBK7S"
        );
        let stream = keys.stream_keys(&signature);
        assert_eq!(hex(&stream.inbound.key), "2d1ba8e8b5360180709f60ba95ccf2ef");
        assert_eq!(hex(&stream.inbound.iv), "fdd517036241fcab3999c85e81ece9ab");
        assert_eq!(
            hex(&stream.outbound.key),
            "6287334e78899d73f835d1c415e7d96d"
        );
        assert_eq!(hex(&stream.outbound.iv), "5f804ddd27d3711f2c67bae3439469e8");
    }

    #[test]
    fn rejects_malformed_and_small_order_server_keys() {
        let info = SessionCommonInfo {
            protocol_version: 778,
            salt: 0,
            authentication_requested: false,
        };
        let client = ClientKeyExchange::new();
        assert!(client.session_keys(info, "server", &[0; 44], "a").is_err());
        assert!(
            client
                .session_keys(info, "server", &encode_x509(&[0; 32]), "a")
                .is_err()
        );
    }

    /// `Arrays.hashCode` is `31 * h + b` over the signed bytes, from 1:
    /// `{1, 2, 3}` is `((31 + 1) * 31 + 2) * 31 + 3`, `{-1}` is `31 - 1`.
    #[test]
    fn array_hash_is_javas() {
        assert_eq!(java_array_hash(&[]), 1);
        assert_eq!(java_array_hash(&[1, 2, 3]), 30_817);
        assert_eq!(java_array_hash(&[0xFF]), 30);
        assert_eq!(java_array_hash(&[0x80; 8]), {
            let mut h = 1i32;
            for _ in 0..8 {
                h = h.wrapping_mul(31).wrapping_add(-128);
            }
            h
        });
    }

    /// `new Random(42).nextInt()` is -1170105035 and `new Random(0).nextInt()` -1155484576
    /// (the JDK's documented LCG); `nextBytes` lays each int out low byte first.
    #[test]
    fn ivs_are_javas_next_bytes() {
        let mut random = LegacyRand::from_seed(42);
        let bytes = java_next_bytes(&mut random);
        assert_eq!(bytes[..4], (-1_170_105_035i32).to_le_bytes());
        let mut random = LegacyRand::from_seed(0);
        assert_eq!(
            java_next_bytes(&mut random)[..4],
            (-1_155_484_576i32).to_le_bytes()
        );
    }

    /// RFC 4648's "extended hex" alphabet without padding, as Apache Commons'
    /// `Base32.builder().setHexEncodeTable(true)` writes it for 25 bytes (no padding needed).
    #[test]
    fn digest_alphabet_is_base32_hex() {
        assert_eq!(BASE32HEX_NOPAD.encode(b"foobar"), "CPNMUOJ1E8");
        assert_eq!(BASE32HEX_NOPAD.encode(&[0xFF; 25]).len(), 40);
        assert_eq!(BASE32HEX_NOPAD.encode(&[0xFF; 25]), "V".repeat(40));
    }
}

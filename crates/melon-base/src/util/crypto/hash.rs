//! SHA-1 as Mojang names and checks files with it: the client jar, the asset objects, the
//! server resource packs (`HttpUtil.downloadFile` with Guava's `Hashing.sha1()`) and the skin
//! textures; lowercase hex; and Java's `Arrays.hashCode` over bytes.

use std::fs;
use std::io::Read;
use std::path::Path;

pub use sha1::{Digest, Sha1};

/// `bytes` as lowercase hex, as Guava's `HashCode.toString`.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0xf) as usize] as char);
    }
    out
}

/// The SHA-1 of `bytes`, in lowercase hex.
#[must_use]
pub fn sha1_hex(bytes: &[u8]) -> String {
    hex(Sha1::digest(bytes).as_ref())
}

/// The SHA-1 of the file at `path`, in lowercase hex, read 64 KiB at a time; `None` when it
/// can't be read.
#[must_use]
pub fn sha1_file(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hex(hasher.finalize().as_ref()))
}

/// Whether `text` is a SHA-1 in hex: 40 hex digits, of either case. Only such a hash may name
/// a file.
#[must_use]
pub fn is_sha1_hex(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `Arrays.hashCode(byte[])`: `31 * h + b` over the signed bytes, from 1. What
/// `MessageSignature.checksum` is and what `StreamCryptoUtils.IVGenerator` seeds from.
#[must_use]
pub fn java_array_hash(bytes: &[u8]) -> i32 {
    bytes.iter().fold(1i32, |hash, &byte| {
        hash.wrapping_mul(31)
            .wrapping_add(i32::from(byte.cast_signed()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FIPS 180's "abc" and the empty message.
    #[test]
    fn sha1_matches_the_standard_vectors() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        let mut hasher = Sha1::new();
        hasher.update(b"a");
        hasher.update(b"bc");
        assert_eq!(hex(&hasher.finalize()), sha1_hex(b"abc"));
    }

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(hex(&[]), "");
        assert_eq!(hex(&[0x00, 0x0f, 0xa0, 0xff]), "000fa0ff");
    }

    #[test]
    fn a_file_hashes_as_its_bytes() {
        let dir = std::env::temp_dir().join(format!("melon-sha1-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("file");
        // More than one 64 KiB read.
        let bytes: Vec<u8> = (0..200_000u32).map(|i| i.to_le_bytes()[0]).collect();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(sha1_file(&path), Some(sha1_hex(&bytes)));
        assert_eq!(sha1_file(&dir.join("missing")), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn only_forty_hex_digits_are_a_sha1() {
        assert!(is_sha1_hex("ABCDEF0123456789abcdef0123456789abcdef01"));
        assert!(!is_sha1_hex(""));
        assert!(!is_sha1_hex("xyz"));
        assert!(!is_sha1_hex(&"a".repeat(39)));
        assert!(!is_sha1_hex(&"a".repeat(41)));
        assert!(!is_sha1_hex(&format!("{}g", "a".repeat(39))));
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
}

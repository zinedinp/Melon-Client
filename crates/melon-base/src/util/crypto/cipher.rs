//! The connection's encryption: AES-128 in CFB8 mode, a key and IV of its own for each
//! direction (vanilla's `CipherEncoder` and `CipherDecoder` over `AES/CFB8/NoPadding`). CFB8
//! works byte by byte, so a direction is one stream however its bytes are cut.

use aes::Aes128;
use aes::cipher::KeyIvInit;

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

/// One direction's encryption (`CipherEncoder`).
pub struct Encryptor(cfb8::Encryptor<Aes128>);

impl Encryptor {
    /// At the start of the stream `key` describes.
    #[must_use]
    pub fn new(key: &StreamKey) -> Self {
        Self(cfb8::Encryptor::new(&key.key.into(), &key.iv.into()))
    }

    /// Encrypts `buf` in place, continuing the stream.
    pub fn encrypt(&mut self, buf: &mut [u8]) {
        self.0.encrypt(buf);
    }
}

/// One direction's decryption (`CipherDecoder`).
pub struct Decryptor(cfb8::Decryptor<Aes128>);

impl Decryptor {
    /// At the start of the stream `key` describes.
    #[must_use]
    pub fn new(key: &StreamKey) -> Self {
        Self(cfb8::Decryptor::new(&key.key.into(), &key.iv.into()))
    }

    /// Decrypts `buf` in place, continuing the stream.
    pub fn decrypt(&mut self, buf: &mut [u8]) {
        self.0.decrypt(buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    /// NIST SP 800-38A, F.3.7 (CFB8-AES128.Encrypt).
    #[test]
    fn matches_the_nist_vector() {
        let key = StreamKey {
            key: unhex("2b7e151628aed2a6abf7158809cf4f3c")
                .try_into()
                .unwrap(),
            iv: unhex("000102030405060708090a0b0c0d0e0f")
                .try_into()
                .unwrap(),
        };
        let plain = unhex("6bc1bee22e409f96e93d7e117393172aae2d");
        let mut data = plain.clone();
        Encryptor::new(&key).encrypt(&mut data);
        assert_eq!(data, unhex("3b79424c9c0dd436bace9e0ed4586a4f32b9"));
        Decryptor::new(&key).decrypt(&mut data);
        assert_eq!(data, plain);
    }

    /// Bytes cut into pieces encrypt as they do whole: the stream goes on across calls.
    #[test]
    fn the_stream_continues_across_calls() {
        let key = StreamKey {
            key: [7; 16],
            iv: [8; 16],
        };
        let plain: Vec<u8> = (0..=255).collect();
        let mut whole = plain.clone();
        Encryptor::new(&key).encrypt(&mut whole);
        let mut pieces = plain.clone();
        let mut encryptor = Encryptor::new(&key);
        for piece in pieces.chunks_mut(7) {
            encryptor.encrypt(piece);
        }
        assert_eq!(pieces, whole);
        let mut decryptor = Decryptor::new(&key);
        for piece in pieces.chunks_mut(13) {
            decryptor.decrypt(piece);
        }
        assert_eq!(pieces, plain);
    }
}

//! Moving on to another server: the cookies servers keep with the client, and
//! `ClientboundTransferPacket`, which carries them along (vanilla `TransferState`).

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use melon_protocol::packet::{self, Reader};
use melon_protocol::varint;
use miraculix::cast::Cast;

/// `ClientboundStoreCookiePacket.MAX_PAYLOAD_SIZE`.
const MAX_COOKIE_SIZE: usize = 5120;
/// How many cookies are kept. Melon only: vanilla has no limit, so a server could fill the
/// memory with them.
const MAX_COOKIES: usize = 1024;

/// `ClientCommonPacketListenerImpl.serverCookies`: what servers stored with the client, by
/// identifier. They last as long as the connection, and over transfers.
#[derive(Default)]
pub struct Cookies(HashMap<String, Vec<u8>>);

impl std::fmt::Debug for Cookies {
    /// Only their number: a cookie may hold a secret of the server's.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} cookies", self.0.len())
    }
}

impl Cookies {
    /// `ClientboundStoreCookiePacket`: keeps the cookie, in place of one of the same name.
    ///
    /// # Errors
    ///
    /// When the body is malformed or the cookie is larger than vanilla allows.
    pub(crate) fn store(&mut self, body: &[u8]) -> Result<()> {
        let mut r = Reader::new(body);
        let key = r.identifier()?;
        let size = r.count(MAX_COOKIE_SIZE)?;
        let payload = r.bytes(size)?;
        if self.0.len() >= MAX_COOKIES && !self.0.contains_key(&key) {
            melon_base::warn!("Cookie {key} dropped: the server stored {MAX_COOKIES} already");
            return Ok(());
        }
        self.0.insert(key, payload);
        Ok(())
    }

    /// The body of the `ServerboundCookieResponsePacket` for the `ClientboundCookieRequestPacket`
    /// in `body`: the cookie asked for, or none.
    ///
    /// # Errors
    ///
    /// When the body is malformed.
    pub(crate) fn response(&self, body: &[u8]) -> Result<Vec<u8>> {
        let key = Reader::new(body).identifier()?;
        let payload = self.0.get(&key);
        let mut out = Vec::with_capacity(key.len() + payload.map_or(0, Vec::len) + 8);
        packet::write_string(&mut out, &key)?;
        packet::write_bool(&mut out, payload.is_some())?;
        if let Some(payload) = payload {
            varint::write_var_int(&mut out, payload.len().saturating_as::<i32>())?;
            out.extend_from_slice(payload);
        }
        Ok(out)
    }
}

/// `ClientboundTransferPacket`: the server to go to, and the cookies to bring.
#[derive(Debug)]
pub struct TransferRequest {
    pub host: String,
    pub port: i32,
    /// `properties`: what the new server reads behind its host name in the handshake.
    pub properties: BTreeMap<String, String>,
    pub cookies: Cookies,
}

impl TransferRequest {
    /// Reads the packet; `cookies` are those of the connection it came over.
    ///
    /// # Errors
    ///
    /// When the body is malformed.
    pub(crate) fn read(body: &[u8], cookies: Cookies) -> Result<Self> {
        let mut r = Reader::new(body);
        let host = r.string()?;
        let port = r.var_int()?;
        let mut properties = BTreeMap::new();
        for _ in 0..r.list_count()? {
            properties.insert(r.string()?, r.string()?);
        }
        Ok(Self {
            host,
            port,
            properties,
            cookies,
        })
    }
}

/// The server sent the player on: how a connection or a login ends then, as an error.
#[derive(Debug)]
pub struct Transferred(pub Box<TransferRequest>);

impl std::fmt::Display for Transferred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "transferred to {}:{}", self.0.host, self.0.port)
    }
}

impl std::error::Error for Transferred {}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The body of a `ClientboundStoreCookiePacket`.
    pub(crate) fn store_body(key: &str, payload: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        packet::write_string(&mut body, key).unwrap();
        varint::write_var_int(&mut body, payload.len().saturating_as::<i32>()).unwrap();
        body.extend_from_slice(payload);
        body
    }

    /// The body of a `ClientboundCookieRequestPacket`.
    pub(crate) fn request_body(key: &str) -> Vec<u8> {
        let mut body = Vec::new();
        packet::write_string(&mut body, key).unwrap();
        body
    }

    /// The body of a `ClientboundTransferPacket`.
    pub(crate) fn transfer_body(host: &str, port: i32, properties: &[(&str, &str)]) -> Vec<u8> {
        let mut body = Vec::new();
        packet::write_string(&mut body, host).unwrap();
        varint::write_var_int(&mut body, port).unwrap();
        varint::write_var_int(&mut body, properties.len().saturating_as::<i32>()).unwrap();
        for (key, value) in properties {
            packet::write_string(&mut body, key).unwrap();
            packet::write_string(&mut body, value).unwrap();
        }
        body
    }

    #[test]
    fn a_stored_cookie_comes_back_and_a_missing_one_is_named_missing() {
        let mut cookies = Cookies::default();
        cookies.store(&store_body("lobby:token", b"old")).unwrap();
        cookies.store(&store_body("lobby:token", b"new")).unwrap();
        let mut expected = store_body("lobby:token", b"new");
        // `writeNullable`: a flag between the key and the payload.
        expected.insert(1 + "lobby:token".len(), 1);
        assert_eq!(
            cookies.response(&request_body("lobby:token")).unwrap(),
            expected
        );

        let mut missing = request_body("minecraft:token");
        missing.push(0);
        // Without a namespace it is `minecraft`'s, and answered so.
        assert_eq!(cookies.response(&request_body("token")).unwrap(), missing);
    }

    #[test]
    fn a_cookie_may_be_empty_but_not_past_five_kibibytes() {
        let mut cookies = Cookies::default();
        cookies.store(&store_body("a:empty", b"")).unwrap();
        let mut empty = request_body("a:empty");
        empty.extend([1, 0]);
        assert_eq!(cookies.response(&request_body("a:empty")).unwrap(), empty);
        cookies.store(&store_body("a:full", &[7; 5120])).unwrap();
        assert!(cookies.store(&store_body("a:over", &[7; 5121])).is_err());
        assert!(cookies.store(&store_body("A:upper", b"")).is_err());
    }

    #[test]
    fn a_server_cannot_store_cookies_without_end() {
        let mut cookies = Cookies::default();
        for i in 0..MAX_COOKIES + 5 {
            cookies
                .store(&store_body(&format!("a:{i}"), b"x"))
                .expect("not an error");
        }
        assert_eq!(cookies.0.len(), MAX_COOKIES);
        // One already there can still change.
        cookies.store(&store_body("a:0", b"y")).unwrap();
        assert_eq!(cookies.0["a:0"], b"y");
    }

    #[test]
    fn a_transfer_names_the_server_and_its_properties() {
        let body = transfer_body("play.example.org", 25570, &[("from", "lobby"), ("vip", "")]);
        let request = TransferRequest::read(&body, Cookies::default()).unwrap();
        assert_eq!(request.host, "play.example.org");
        assert_eq!(request.port, 25570);
        let properties: Vec<_> = request.properties.into_iter().collect();
        assert_eq!(
            properties,
            [
                ("from".to_owned(), "lobby".to_owned()),
                ("vip".to_owned(), String::new())
            ]
        );
        assert!(TransferRequest::read(&body[..body.len() - 1], Cookies::default()).is_err());
    }
}

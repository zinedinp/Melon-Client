//! The handshake's opening packet: why the client connects, and the host name
//! it names (vanilla `ClientIntentionPacket`, `ServerConnectionDetails`).

use std::collections::BTreeMap;

use anyhow::Result;
use melon_protocol::packet;
use melon_protocol::varint;
use std::io::Write as _;

/// `ClientIntentionPacket.MAX_HOST_LENGTH`.
const MAX_HOST_LENGTH: usize = 1024;
/// `ServerConnectionDetails.KEY_ORIGIN_ADDRESS`.
const ORIGIN_ADDRESS: &str = "_o";

/// `ClientIntent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Intent {
    /// The server list's query.
    Status,
    Login,
    /// A login another server sent the player to: a server may refuse those.
    Transfer,
}

impl Intent {
    /// `ClientIntent.id`.
    const fn id(self) -> i32 {
        match self {
            Self::Status => 1,
            Self::Login => 2,
            Self::Transfer => 3,
        }
    }
}

/// The body of `ClientIntentionPacket`.
///
/// # Errors
///
/// When `host` is longer than a server reads.
pub(crate) fn write(buf: &mut Vec<u8>, host: &str, port: u16, intent: Intent) -> Result<()> {
    let length = host.encode_utf16().count();
    anyhow::ensure!(
        length <= MAX_HOST_LENGTH,
        "the host name with its properties is {length} characters long, over {MAX_HOST_LENGTH}"
    );
    varint::write_var_int(buf, crate::PROTOCOL_VERSION)?;
    packet::write_string(buf, host)?;
    buf.write_all(&port.to_be_bytes())?;
    Ok(varint::write_var_int(buf, intent.id())?)
}

/// `ServerConnectionDetails.remoteConnection` and `hostForIntentPacket`: the `resolved` host
/// and, behind a `?`, the `properties` for the server. When an SRV record led elsewhere than
/// the `original` address, that address goes along as `_o`; one a server put there is dropped.
pub(super) fn host_with_properties(
    original: (&str, u16),
    resolved: (&str, u16),
    mut properties: BTreeMap<String, String>,
) -> String {
    properties.remove(ORIGIN_ADDRESS);
    if original != resolved {
        properties.insert(
            ORIGIN_ADDRESS.to_owned(),
            format!("{}:{}", original.0, original.1),
        );
    }
    let mut host = resolved.0.to_owned();
    for (i, (key, value)) in properties.iter().enumerate() {
        host.push(if i == 0 { '?' } else { '&' });
        push_encoded(&mut host, key);
        if !value.is_empty() {
            host.push('=');
            push_encoded(&mut host, value);
        }
    }
    host
}

/// Appends `text` in the form encoding of `java.net.URLEncoder`.
fn push_encoded(out: &mut String, text: &str) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'*' | b'_' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 0xF)]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn properties(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_plain_address_is_named_as_it_is() {
        let address = ("play.example.org", 25565);
        assert_eq!(
            host_with_properties(address, address, BTreeMap::new()),
            "play.example.org"
        );
    }

    #[test]
    fn properties_follow_the_host_encoded() {
        let address = ("localhost", 25570);
        let sent = properties(&[("a b", "1&2=3"), ("flag", ""), ("name", "\u{fc}~*")]);
        assert_eq!(
            host_with_properties(address, address, sent),
            "localhost?a+b=1%262%3D3&flag&name=%C3%BC%7E*"
        );
    }

    #[test]
    fn an_srv_redirect_names_the_address_it_came_from() {
        let typed = ("example.org", 25565);
        let target = ("mc.example.org", 25570);
        assert_eq!(
            host_with_properties(typed, target, properties(&[("id", "7")])),
            "mc.example.org?_o=example.org%3A25565&id=7"
        );
        // A server cannot claim another origin, with a redirect or without one.
        let claimed = || properties(&[("_o", "elsewhere:1")]);
        assert_eq!(
            host_with_properties(typed, target, claimed()),
            "mc.example.org?_o=example.org%3A25565"
        );
        assert_eq!(host_with_properties(typed, typed, claimed()), "example.org");
    }

    #[test]
    fn a_host_no_server_would_read_is_an_error() {
        let fits = "h".repeat(MAX_HOST_LENGTH);
        assert!(write(&mut Vec::new(), &fits, 1, Intent::Transfer).is_ok());
        let over = "h".repeat(MAX_HOST_LENGTH + 1);
        assert!(write(&mut Vec::new(), &over, 1, Intent::Transfer).is_err());
    }
}

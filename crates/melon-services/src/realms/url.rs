//! The bits of `java.net.URI` the Realms code leans on: the multi-argument constructor's
//! quoting, `URI.create`'s syntax check, a hierarchical URI's parts, and Guava's form escaper.

use std::fmt::Write as _;

/// `unreserved`: alphanumerics and `-_.!~*'()`.
fn is_unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b)
}

/// `URI`'s `L_PATH`: `pchar` (`unreserved`, `:@&=+$,`) plus `;` and `/`.
fn is_path_char(b: u8) -> bool {
    is_unreserved(b) || b":@&=+$,;/".contains(&b)
}

/// `URI`'s `L_URIC` for a query: `reserved` (`;/?:@&=+$,[]`) and `unreserved`.
fn is_query_char(b: u8) -> bool {
    is_unreserved(b) || b";/?:@&=+$,[]".contains(&b)
}

fn quote(text: &str, allowed: fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii() && allowed(b) {
            out.push(char::from(b));
        } else {
            // `quote` escapes `%` and illegal ASCII; `toASCIIString` the rest as UTF-8.
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `new URI(scheme, authority, path, query, null).toASCIIString()`.
#[must_use]
pub(crate) fn build(scheme: &str, authority: &str, path: &str, query: Option<&str>) -> String {
    let mut url = format!("{scheme}://{authority}{}", quote(path, is_path_char));
    if let Some(query) = query {
        url.push('?');
        url.push_str(&quote(query, is_query_char));
    }
    url
}

/// A path segment the way the multi-argument `URI` constructor would quote it.
#[must_use]
pub(crate) fn quote_path(text: &str) -> String {
    quote(text, is_path_char)
}

/// Guava's `UrlEscapers.urlFormParameterEscaper`: alphanumerics and `-_.*` stay, a space is
/// `+`, everything else `%XX` of its UTF-8.
#[must_use]
pub(crate) fn form_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.*".contains(&b) {
            out.push(char::from(b));
        } else if b == b' ' {
            out.push('+');
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `URI.create(text)` succeeding: no whitespace, controls or characters a URI may not hold
/// raw, and well-formed `%XX` escapes.
#[must_use]
pub(crate) fn is_valid_uri(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return true;
    }
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%' {
            let hex = |j: usize| bytes.get(j).is_some_and(u8::is_ascii_hexdigit);
            if !(hex(i + 1) && hex(i + 2)) {
                return false;
            }
            i += 3;
            continue;
        }
        if b.is_ascii_control() || b" \"<>\\^`{|}".contains(&b) {
            return false;
        }
        i += 1;
    }
    // A scheme, when there is one, is a letter then letters, digits, `+-.`.
    if let Some(colon) = text.find(':') {
        let scheme = &text[..colon];
        let before_path = !scheme.contains(['/', '?', '#']);
        if before_path
            && !(scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)))
        {
            return false;
        }
    }
    true
}

/// A hierarchical URI's parts: `scheme://[userinfo@]host[:port][path][?query][#fragment]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedUrl {
    pub(crate) scheme: String,
    pub(crate) user_info: Option<String>,
    pub(crate) host: String,
    pub(crate) port: Option<u16>,
    pub(crate) path: String,
    pub(crate) query: Option<String>,
    pub(crate) fragment: Option<String>,
}

impl ParsedUrl {
    /// `URI.create(text)` for a URI with an authority; `None` when it isn't one, or has no host.
    #[must_use]
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if !is_valid_uri(text) {
            return None;
        }
        let (scheme, rest) = text.split_once("://")?;
        if scheme.is_empty() || scheme.contains(['/', '?', '#']) {
            return None;
        }
        let (rest, fragment) = match rest.split_once('#') {
            Some((rest, fragment)) => (rest, Some(fragment.to_owned())),
            None => (rest, None),
        };
        let (rest, query) = match rest.split_once('?') {
            Some((rest, query)) => (rest, Some(query.to_owned())),
            None => (rest, None),
        };
        let (authority, path) = match rest.find('/') {
            Some(slash) => rest.split_at(slash),
            None => (rest, ""),
        };
        let (user_info, host_port) = match authority.rsplit_once('@') {
            Some((user_info, host_port)) => (Some(user_info.to_owned()), host_port),
            None => (None, authority),
        };
        let (host, port) = if host_port.starts_with('[') {
            let end = host_port.find(']')?;
            let (host, after) = host_port.split_at(end + 1);
            match after.strip_prefix(':') {
                Some(port) if !port.is_empty() => (host, Some(port.parse().ok()?)),
                Some(_) | None if after.is_empty() || after == ":" => (host, None),
                _ => return None,
            }
        } else {
            match host_port.rsplit_once(':') {
                Some((host, "")) => (host, None),
                Some((host, port)) => (host, Some(port.parse().ok()?)),
                None => (host_port, None),
            }
        };
        if host.is_empty() {
            return None;
        }
        Some(Self {
            scheme: scheme.to_owned(),
            user_info,
            host: host.to_owned(),
            port,
            path: path.to_owned(),
            query,
            fragment,
        })
    }

    /// `getRawAuthority`.
    #[must_use]
    pub(crate) fn authority(&self) -> String {
        let mut out = String::new();
        if let Some(user_info) = &self.user_info {
            out.push_str(user_info);
            out.push('@');
        }
        out.push_str(&self.host);
        if let Some(port) = self.port {
            let _ = write!(out, ":{port}");
        }
        out
    }
}

impl std::fmt::Display for ParsedUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}://{}{}", self.scheme, self.authority(), self.path)?;
        if let Some(query) = &self.query {
            write!(f, "?{query}")?;
        }
        if let Some(fragment) = &self.fragment {
            write!(f, "#{fragment}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_like_the_uri_constructor() {
        assert_eq!(
            build("https", "pc.realms.minecraft.net", "/worlds/5", None),
            "https://pc.realms.minecraft.net/worlds/5"
        );
        assert_eq!(
            build("https", "h", "/worlds/a b/ü", Some("backupId=x y&z=1")),
            "https://h/worlds/a%20b/%C3%BC?backupId=x%20y&z=1"
        );
        assert_eq!(quote_path("100%"), "100%25");
        assert_eq!(form_escape("a b+c/=Y"), "a+b%2Bc%2F%3DY");
    }

    #[test]
    fn parses_hierarchical_uris() {
        let url = ParsedUrl::parse("https://user@host.net:8443/a/b?x=1#f").unwrap();
        assert_eq!(url.scheme, "https");
        assert_eq!(url.user_info.as_deref(), Some("user"));
        assert_eq!(url.host, "host.net");
        assert_eq!(url.port, Some(8443));
        assert_eq!(url.path, "/a/b");
        assert_eq!(url.query.as_deref(), Some("x=1"));
        assert_eq!(url.fragment.as_deref(), Some("f"));
        assert_eq!(url.to_string(), "https://user@host.net:8443/a/b?x=1#f");
        assert!(ParsedUrl::parse("https:///nohost").is_none());
        assert!(ParsedUrl::parse("https://a b/").is_none());
        assert!(ParsedUrl::parse("mailto:x@y").is_none());
        assert_eq!(ParsedUrl::parse("http://[::1]:80/").unwrap().host, "[::1]");
        assert!(is_valid_uri("https://minecraft.net/realms"));
        assert!(!is_valid_uri("https://x/%zz"));
        assert!(!is_valid_uri("1http://x"));
    }
}

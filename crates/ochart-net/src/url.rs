//! URL parsing for the HTTP and WebSocket clients.
//!
//! Only `http`, `https`, `ws` and `wss` are supported. Fragments are dropped
//! because they are never sent on the wire, and userinfo (`user@host`) is
//! rejected so credentials cannot leak into URLs or logs.

use std::fmt;

use crate::error::{NetError, NetErrorKind};

/// Supported URL schemes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UrlScheme {
    /// Plain HTTP (`http`).
    Http,
    /// HTTP over TLS (`https`).
    Https,
    /// Plain WebSocket (`ws`).
    Ws,
    /// WebSocket over TLS (`wss`).
    Wss,
}

impl UrlScheme {
    /// Parses a scheme name case-insensitively.
    pub fn parse(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("http") {
            Some(Self::Http)
        } else if name.eq_ignore_ascii_case("https") {
            Some(Self::Https)
        } else if name.eq_ignore_ascii_case("ws") {
            Some(Self::Ws)
        } else if name.eq_ignore_ascii_case("wss") {
            Some(Self::Wss)
        } else {
            None
        }
    }

    /// Returns the lower-case scheme name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Ws => "ws",
            Self::Wss => "wss",
        }
    }

    /// Returns the default port for this scheme (80 or 443).
    pub const fn default_port(self) -> u16 {
        match self {
            Self::Http | Self::Ws => 80,
            Self::Https | Self::Wss => 443,
        }
    }

    /// Returns `true` for `https` and `wss`, which use TLS.
    pub const fn is_tls(self) -> bool {
        matches!(self, Self::Https | Self::Wss)
    }

    /// Returns `true` for `ws` and `wss`.
    pub const fn is_websocket(self) -> bool {
        matches!(self, Self::Ws | Self::Wss)
    }
}

/// A parsed absolute URL.
///
/// `host` is lower-case and never includes brackets for IPv6 literals; `path`
/// always starts with `/` and may contain a query string. Prefer
/// [`Url::parse`] over struct literals so validation always runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Url {
    /// Scheme component.
    pub scheme: UrlScheme,
    /// Lower-case host name or IP literal (IPv6 literals without brackets).
    pub host: String,
    /// Effective port, with the scheme default filled in when omitted.
    pub port: u16,
    /// Origin-form request target: path plus optional `?query`.
    pub path: String,
}

impl Url {
    /// Parses an absolute URL.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::InvalidUrl`] for malformed input or schemes other
    /// than `http`, `https`, `ws` and `wss`.
    pub fn parse(input: &str) -> Result<Self, NetError> {
        if input.is_empty() {
            return Err(invalid("URL is empty"));
        }
        if input
            .bytes()
            .any(|byte| byte <= 0x20 || byte == 0x7F || byte == b'\\')
        {
            return Err(invalid(
                "URL contains whitespace, control characters or backslashes",
            ));
        }
        let Some(scheme_end) = input.find("://") else {
            return Err(invalid(
                "URL is missing a scheme (expected http://, https://, ws:// or wss://)",
            ));
        };
        let scheme_text = &input[..scheme_end];
        let Some(scheme) = UrlScheme::parse(scheme_text) else {
            return Err(invalid(format!(
                "unsupported URL scheme '{scheme_text}' (only http, https, ws and wss are supported)"
            )));
        };
        let rest = &input[scheme_end + 3..];
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        let tail = strip_fragment(&rest[authority_end..]);
        if authority.is_empty() {
            return Err(invalid("URL has an empty host"));
        }
        if authority.contains('@') {
            return Err(invalid("URLs with userinfo are not supported"));
        }
        let (host, port) = parse_authority(authority, scheme.default_port())?;
        let path = build_path(tail)?;
        Ok(Self {
            scheme,
            host,
            port,
            path,
        })
    }

    /// Returns `true` when this URL uses TLS.
    pub fn is_tls(&self) -> bool {
        self.scheme.is_tls()
    }

    /// Returns `true` when this URL uses the WebSocket scheme.
    pub fn is_websocket(&self) -> bool {
        self.scheme.is_websocket()
    }

    /// Returns the value for the HTTP `Host` header: host plus a non-default port.
    pub fn authority(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == self.scheme.default_port() {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }

    /// Returns the origin-form request target (`path` with optional query).
    pub fn request_target(&self) -> &str {
        &self.path
    }

    /// Resolves a `Location` header or relative reference against this URL.
    ///
    /// Supports absolute URLs, scheme-relative references (`//host/path`),
    /// root-relative paths, query-only references and dot-segment removal.
    /// The returned URL may use any supported scheme; HTTP callers reject
    /// non-HTTP results.
    pub fn join(&self, location: &str) -> Result<Self, NetError> {
        let location = location.trim_matches([' ', '\t']);
        if location
            .bytes()
            .any(|byte| byte <= 0x20 || byte == 0x7F || byte == b'\\')
        {
            return Err(invalid(
                "URL reference contains whitespace, control characters or backslashes",
            ));
        }
        if location.is_empty() || location.starts_with('#') {
            return Ok(self.clone());
        }
        if location.contains("://") {
            return Self::parse(location);
        }
        if let Some(rest) = location.strip_prefix("//") {
            return Self::parse(&format!("{}://{rest}", self.scheme.as_str()));
        }

        let (path_part, query_part) = match location.find('?') {
            Some(index) => location.split_at(index),
            None => (location, ""),
        };
        let current_path = self.path.split('?').next().unwrap_or("/");
        let new_path = if let Some(absolute) = path_part.strip_prefix('/') {
            format!("/{absolute}")
        } else if path_part.is_empty() {
            current_path.to_owned()
        } else {
            let base_dir = match current_path.rfind('/') {
                Some(index) => &current_path[..=index],
                None => "/",
            };
            format!("{base_dir}{path_part}")
        };
        let normalized = remove_dot_segments(&new_path);
        let path = build_path(&format!("{normalized}{query_part}"))?;
        Ok(Self {
            scheme: self.scheme,
            host: self.host.clone(),
            port: self.port,
            path,
        })
    }
}

impl fmt::Display for Url {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}://{}", self.scheme.as_str(), self.authority())?;
        formatter.write_str(&self.path)
    }
}

fn invalid(message: impl Into<String>) -> NetError {
    NetError::new(NetErrorKind::InvalidUrl, message)
}

fn strip_fragment(text: &str) -> &str {
    match text.find('#') {
        Some(index) => &text[..index],
        None => text,
    }
}

fn parse_authority(authority: &str, default_port: u16) -> Result<(String, u16), NetError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let Some(close) = rest.find(']') else {
            return Err(invalid("IPv6 address is missing a closing ']'"));
        };
        let host = &rest[..close];
        if host.is_empty() {
            return Err(invalid("URL has an empty host"));
        }
        if !host
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.')
        {
            return Err(invalid("invalid characters in IPv6 host"));
        }
        let after = strip_fragment(&rest[close + 1..]);
        let port = if after.is_empty() {
            default_port
        } else {
            let Some(port_text) = after.strip_prefix(':') else {
                return Err(invalid("unexpected characters after IPv6 host"));
            };
            parse_port(port_text)?
        };
        return Ok((host.to_ascii_lowercase(), port));
    }

    let (host, port_text) = match authority.find(':') {
        Some(index) => {
            let (host, port) = authority.split_at(index);
            (host, Some(&port[1..]))
        }
        None => (authority, None),
    };
    if host.is_empty() {
        return Err(invalid("URL has an empty host"));
    }
    if host.len() > 253 {
        return Err(invalid("host name is longer than 253 characters"));
    }
    if !host
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.' || byte == b'_')
    {
        return Err(invalid("host contains invalid characters"));
    }
    let port = match port_text {
        Some(text) => parse_port(text)?,
        None => default_port,
    };
    Ok((host.to_ascii_lowercase(), port))
}

fn parse_port(text: &str) -> Result<u16, NetError> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid("port must be a decimal number"));
    }
    let port: u32 = text
        .parse()
        .map_err(|_| invalid("port number is out of range"))?;
    if port == 0 || port > 65_535 {
        return Err(invalid("port must be between 1 and 65535"));
    }
    Ok(port as u16)
}

fn build_path(tail: &str) -> Result<String, NetError> {
    let path = if tail.is_empty() {
        "/".to_owned()
    } else if tail.starts_with('/') {
        tail.to_owned()
    } else if tail.starts_with('?') {
        format!("/{tail}")
    } else {
        return Err(invalid("URL path is malformed"));
    };
    if path
        .bytes()
        .any(|byte| byte <= 0x20 || byte == 0x7F || byte == b'#')
    {
        return Err(invalid(
            "URL path contains whitespace or control characters",
        ));
    }
    Ok(path)
}

fn remove_dot_segments(path: &str) -> String {
    let trailing_slash = path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..");
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    let mut result = String::from("/");
    result.push_str(&segments.join("/"));
    if trailing_slash && !result.ends_with('/') {
        result.push('/');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{Url, UrlScheme};

    #[test]
    fn parses_schemes_default_ports_and_paths() {
        let http = Url::parse("HTTP://Example.COM").expect("valid");
        assert_eq!(http.scheme, UrlScheme::Http);
        assert_eq!(http.host, "example.com");
        assert_eq!(http.port, 80);
        assert_eq!(http.path, "/");
        assert_eq!(http.to_string(), "http://example.com/");

        let https = Url::parse("https://example.com/a/b?x=1#frag").expect("valid");
        assert_eq!(https.port, 443);
        assert_eq!(https.path, "/a/b?x=1");
        assert!(https.is_tls());
        assert_eq!(https.authority(), "example.com");

        let ws = Url::parse("ws://localhost:8080/socket").expect("valid");
        assert!(ws.is_websocket());
        assert_eq!(ws.port, 8080);
        assert_eq!(ws.authority(), "localhost:8080");
        assert_eq!(ws.to_string(), "ws://localhost:8080/socket");

        let wss =
            Url::parse("wss://data-stream.binance.vision/ws/btcusdt@kline_1m").expect("valid");
        assert_eq!(wss.port, 443);
        assert_eq!(wss.path, "/ws/btcusdt@kline_1m");
        assert!(wss.is_tls() && wss.is_websocket());
    }

    #[test]
    fn handles_query_without_path_and_ipv6() {
        let url = Url::parse("http://example.com?x=1").expect("valid");
        assert_eq!(url.path, "/?x=1");
        let ipv6 = Url::parse("http://[::1]:9000/x").expect("valid");
        assert_eq!(ipv6.host, "::1");
        assert_eq!(ipv6.port, 9000);
        assert_eq!(ipv6.authority(), "[::1]:9000");
        assert_eq!(ipv6.to_string(), "http://[::1]:9000/x");
        assert!(Url::parse("http://[::1").is_err());
    }

    #[test]
    fn rejects_malformed_urls() {
        for bad in [
            "",
            "example.com",
            "ftp://example.com/",
            "http://",
            "http:///path",
            "http://user:pass@example.com/",
            "http://example.com:0/",
            "http://example.com:65536/",
            "http://example.com:abc/",
            "http://exa mple.com/",
            "http://example.com/a b",
            "http://example.com\\path",
            "http://exa$mple.com/",
            "http://::1/",
        ] {
            let error = Url::parse(bad).expect_err(bad);
            assert_eq!(error.kind(), crate::NetErrorKind::InvalidUrl, "{bad}");
        }
    }

    #[test]
    fn joins_relative_references() {
        let base = Url::parse("https://example.com/a/b/c?y=2").expect("valid");
        assert_eq!(
            base.join("d").expect("join").to_string(),
            "https://example.com/a/b/d"
        );
        assert_eq!(
            base.join("/root").expect("join").to_string(),
            "https://example.com/root"
        );
        assert_eq!(
            base.join("../x?z=1").expect("join").to_string(),
            "https://example.com/a/x?z=1"
        );
        assert_eq!(
            base.join("?q=1").expect("join").to_string(),
            "https://example.com/a/b/c?q=1"
        );
        assert_eq!(
            base.join("//other.example/p").expect("join").to_string(),
            "https://other.example/p"
        );
        assert_eq!(
            base.join("http://plain.example:81/x")
                .expect("join")
                .to_string(),
            "http://plain.example:81/x"
        );
        assert_eq!(
            base.join("  ./same  ").expect("join").to_string(),
            "https://example.com/a/b/same"
        );
        assert_eq!(base.join("").expect("join"), base);
        assert_eq!(
            base.join("../../..").expect("join").to_string(),
            "https://example.com/"
        );
        assert_eq!(
            base.join("sub/").expect("join").to_string(),
            "https://example.com/a/b/sub/"
        );
        assert!(base.join("ftp://example.com/x").is_err());
        assert!(base.join("a b").is_err());
    }
}

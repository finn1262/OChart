//! Webhook URL validation against server-side request forgery (SSRF).
//!
//! Validation runs before every webhook attempt and never trusts the URL stored on a rule:
//!
//! 1. Only `http` and `https` schemes are accepted (case-insensitive).
//! 2. URLs containing userinfo (`user@host`) are rejected so credentials can never leak.
//! 3. The URL is parsed with `ochart_net::Url`, which rejects malformed authorities, control
//!    characters and unsupported syntax.
//! 4. Unless `allow_local` is `true`, the host is checked immediately before sending: an IP
//!    literal is classified directly; a host name is resolved with the system resolver
//!    (`std::net::ToSocketAddrs`) and **every** returned address must be public unicast. Loopback,
//!    private, shared, link-local, documentation, unique-local, multicast, unspecified, broadcast
//!    and reserved ranges are rejected.
//!
//! With `allow_local = true` (the user's explicit "allow local webhook endpoints" setting) the
//! address-range check and DNS resolution are skipped; scheme, userinfo and syntax checks still
//! apply.
//!
//! ## Residual risk: DNS rebinding
//!
//! `ochart-net` re-resolves the host name when it opens the TCP connection, so a malicious
//! resolver could return a public address during validation and a private one moments later
//! (TOCTOU). Validation runs immediately before each attempt, redirects are refused, and TLS
//! certificate validation binds the connection to the host name; the remaining rebinding window
//! is documented in `docs/alerts.md`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

use ochart_net::{Url, UrlScheme};

use crate::error::{BlockedRange, WebhookUrlError};
use crate::redact::preview;

/// Maximum accepted byte length of a webhook URL.
pub const MAX_WEBHOOK_URL_LEN: usize = 2048;

/// Validates a webhook URL for safe delivery.
///
/// Returns the parsed [`Url`] ready for `ochart_net::HttpRequest::post`.
///
/// # Errors
///
/// Returns [`WebhookUrlError`] when the URL is empty or too long, uses a scheme other than
/// `http`/`https`, contains userinfo, is syntactically invalid, cannot be resolved, or (when
/// `allow_local` is `false`) resolves to any address in a blocked non-public range.
pub fn validate_webhook_url(url: &str, allow_local: bool) -> Result<Url, WebhookUrlError> {
    if url.is_empty() {
        return Err(WebhookUrlError::Empty);
    }
    if url.len() > MAX_WEBHOOK_URL_LEN {
        return Err(WebhookUrlError::TooLong {
            len: url.len(),
            limit: MAX_WEBHOOK_URL_LEN,
        });
    }
    let Some(separator) = url.find("://") else {
        return Err(WebhookUrlError::InvalidUrl(
            "missing scheme (expected http:// or https://)".to_owned(),
        ));
    };
    let scheme = &url[..separator];
    let lower_scheme = scheme.to_ascii_lowercase();
    if lower_scheme != "http" && lower_scheme != "https" {
        return Err(WebhookUrlError::UnsupportedScheme(preview(scheme, 16)));
    }
    let rest = &url[separator + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if rest[..authority_end].contains('@') {
        return Err(WebhookUrlError::UserInfo);
    }
    let parsed = Url::parse(url)
        .map_err(|error| WebhookUrlError::InvalidUrl(preview(error.message(), 120)))?;
    match parsed.scheme {
        UrlScheme::Http | UrlScheme::Https => {}
        other => {
            return Err(WebhookUrlError::UnsupportedScheme(
                other.as_str().to_owned(),
            ));
        }
    }
    if parsed.host.is_empty() {
        return Err(WebhookUrlError::InvalidUrl(
            "URL has an empty host".to_owned(),
        ));
    }
    if allow_local {
        return Ok(parsed);
    }

    let addresses = if let Ok(address) = parsed.host.parse::<IpAddr>() {
        vec![address]
    } else {
        let resolved = (parsed.host.as_str(), parsed.port)
            .to_socket_addrs()
            .map_err(|_| WebhookUrlError::ResolutionFailed {
                host: parsed.host.clone(),
            })?;
        let mut unique: Vec<IpAddr> = Vec::new();
        for address in resolved {
            let ip = address.ip();
            if !unique.contains(&ip) {
                unique.push(ip);
            }
        }
        if unique.is_empty() {
            return Err(WebhookUrlError::NoAddresses {
                host: parsed.host.clone(),
            });
        }
        unique
    };

    for address in addresses {
        if let Some(range) = blocked_ip_range(address) {
            return Err(WebhookUrlError::BlockedAddress {
                host: parsed.host.clone(),
                address,
                range,
            });
        }
    }
    Ok(parsed)
}

/// Classifies an IP address into a blocked non-public range, or `None` when it is public unicast.
///
/// IPv4-mapped and deprecated IPv4-compatible IPv6 addresses are classified by their embedded
/// IPv4 address. NAT64 (`64:ff9b::/96`) addresses with a blocked embedded IPv4 address are also
/// rejected; public embedded addresses are allowed.
#[must_use]
pub fn blocked_ip_range(address: IpAddr) -> Option<BlockedRange> {
    match address {
        IpAddr::V4(ipv4) => blocked_ipv4_range(ipv4),
        IpAddr::V6(ipv6) => blocked_ipv6_range(ipv6),
    }
}

fn blocked_ipv4_range(ip: Ipv4Addr) -> Option<BlockedRange> {
    let [a, b, c, _d] = ip.octets();
    if a == 0 {
        return Some(BlockedRange::Unspecified);
    }
    if a == 127 {
        return Some(BlockedRange::Loopback);
    }
    if a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) {
        return Some(BlockedRange::Private);
    }
    if a == 100 && (64..=127).contains(&b) {
        return Some(BlockedRange::Shared);
    }
    if a == 169 && b == 254 {
        return Some(BlockedRange::LinkLocal);
    }
    if (a == 192 && b == 0 && c == 2)
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
    {
        return Some(BlockedRange::Documentation);
    }
    if a == 192 && b == 0 && c == 0 {
        return Some(BlockedRange::Reserved);
    }
    if (a == 192 && b == 88 && c == 99) || (a == 198 && (b == 18 || b == 19)) {
        return Some(BlockedRange::Reserved);
    }
    if (224..=239).contains(&a) {
        return Some(BlockedRange::Multicast);
    }
    if ip == Ipv4Addr::BROADCAST {
        return Some(BlockedRange::Broadcast);
    }
    if a >= 240 {
        return Some(BlockedRange::Reserved);
    }
    None
}

fn blocked_ipv6_range(ip: Ipv6Addr) -> Option<BlockedRange> {
    if ip.is_unspecified() {
        return Some(BlockedRange::Unspecified);
    }
    if ip.is_loopback() {
        return Some(BlockedRange::Loopback);
    }
    if let Some(embedded) = ip.to_ipv4_mapped() {
        return blocked_ipv4_range(embedded);
    }
    let segments = ip.segments();
    // Deprecated IPv4-compatible ::a.b.c.d (:: and ::1 handled above).
    if segments[..6].iter().all(|segment| *segment == 0) {
        let embedded = Ipv4Addr::new(
            (segments[6] >> 8) as u8,
            (segments[6] & 0x00ff) as u8,
            (segments[7] >> 8) as u8,
            (segments[7] & 0x00ff) as u8,
        );
        return blocked_ipv4_range(embedded).or(Some(BlockedRange::Reserved));
    }
    // NAT64 well-known prefix 64:ff9b::/96 embeds an IPv4 address.
    if segments[0] == 0x0064
        && segments[1] == 0xff9b
        && segments[2..6].iter().all(|segment| *segment == 0)
    {
        let embedded = Ipv4Addr::new(
            (segments[6] >> 8) as u8,
            (segments[6] & 0x00ff) as u8,
            (segments[7] >> 8) as u8,
            (segments[7] & 0x00ff) as u8,
        );
        return blocked_ipv4_range(embedded);
    }
    let first = segments[0];
    if (first & 0xfe00) == 0xfc00 {
        return Some(BlockedRange::UniqueLocal);
    }
    if (first & 0xffc0) == 0xfe80 {
        return Some(BlockedRange::LinkLocal);
    }
    if (first & 0xff00) == 0xff00 {
        return Some(BlockedRange::Multicast);
    }
    if first == 0x2001 && segments[1] == 0x0db8 {
        return Some(BlockedRange::Documentation);
    }
    // 100::/64 discard-only prefix, 2001:2::/48 benchmarking, 2001:10::/28 ORCHID, 2001:20::/28
    // ORCHIDv2 and 5f00::/16 segment-routing are not public unicast destinations.
    if (segments[0] == 0x0100 && segments[1..4].iter().all(|segment| *segment == 0))
        || (first == 0x2001 && segments[1] == 0x0002 && segments[2] == 0)
        || (first == 0x2001 && (segments[1] & 0xfff0) == 0x0010)
        || (first == 0x2001 && (segments[1] & 0xfff0) == 0x0020)
        || first == 0x5f00
    {
        return Some(BlockedRange::Reserved);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_ipv4_special_ranges() {
        let cases: &[(&str, Option<BlockedRange>)] = &[
            ("0.0.0.0", Some(BlockedRange::Unspecified)),
            ("0.1.2.3", Some(BlockedRange::Unspecified)),
            ("127.0.0.1", Some(BlockedRange::Loopback)),
            ("127.255.255.254", Some(BlockedRange::Loopback)),
            ("10.0.0.1", Some(BlockedRange::Private)),
            ("172.16.0.1", Some(BlockedRange::Private)),
            ("172.31.255.255", Some(BlockedRange::Private)),
            ("172.32.0.1", None),
            ("192.168.0.1", Some(BlockedRange::Private)),
            ("100.64.0.1", Some(BlockedRange::Shared)),
            ("100.127.255.254", Some(BlockedRange::Shared)),
            ("100.128.0.1", None),
            ("169.254.169.254", Some(BlockedRange::LinkLocal)),
            ("192.0.2.10", Some(BlockedRange::Documentation)),
            ("198.51.100.7", Some(BlockedRange::Documentation)),
            ("203.0.113.9", Some(BlockedRange::Documentation)),
            ("192.0.0.1", Some(BlockedRange::Reserved)),
            ("198.18.0.1", Some(BlockedRange::Reserved)),
            ("198.19.255.254", Some(BlockedRange::Reserved)),
            ("224.0.0.1", Some(BlockedRange::Multicast)),
            ("239.255.255.255", Some(BlockedRange::Multicast)),
            ("240.0.0.1", Some(BlockedRange::Reserved)),
            ("255.255.255.255", Some(BlockedRange::Broadcast)),
            ("93.184.216.34", None),
            ("8.8.8.8", None),
            ("1.1.1.1", None),
        ];
        for (input, expected) in cases {
            let ip: IpAddr = input.parse().expect("valid IP literal");
            assert_eq!(blocked_ip_range(ip), *expected, "{input}");
        }
    }

    #[test]
    fn classifies_ipv6_special_ranges() {
        let cases: &[(&str, Option<BlockedRange>)] = &[
            ("::", Some(BlockedRange::Unspecified)),
            ("::1", Some(BlockedRange::Loopback)),
            ("::ffff:127.0.0.1", Some(BlockedRange::Loopback)),
            ("::ffff:10.0.0.5", Some(BlockedRange::Private)),
            ("::ffff:93.184.216.34", None),
            ("::127.0.0.1", Some(BlockedRange::Loopback)),
            ("64:ff9b::7f00:1", Some(BlockedRange::Loopback)),
            ("64:ff9b::5db8:d822", None),
            ("fc00::1", Some(BlockedRange::UniqueLocal)),
            ("fd12:3456::1", Some(BlockedRange::UniqueLocal)),
            ("fe80::1", Some(BlockedRange::LinkLocal)),
            ("febf::1", Some(BlockedRange::LinkLocal)),
            ("ff02::1", Some(BlockedRange::Multicast)),
            ("2001:db8::1", Some(BlockedRange::Documentation)),
            ("2001:2::1", Some(BlockedRange::Reserved)),
            ("100::1", Some(BlockedRange::Reserved)),
            ("2606:4700:4700::1111", None),
            ("2001:4860:4860::8888", None),
        ];
        for (input, expected) in cases {
            let ip: IpAddr = input.parse().expect("valid IP literal");
            assert_eq!(blocked_ip_range(ip), *expected, "{input}");
        }
    }
}

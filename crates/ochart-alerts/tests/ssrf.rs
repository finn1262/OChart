//! Webhook URL SSRF validation tests (issue #24).

use std::net::IpAddr;

use ochart_alerts::{BlockedRange, MAX_WEBHOOK_URL_LEN, WebhookUrlError, validate_webhook_url};
use ochart_net::UrlScheme;

#[test]
fn accepts_public_http_and_https_targets() {
    let parsed = validate_webhook_url("https://93.184.216.34/hook?x=1", false).expect("allowed");
    assert_eq!(parsed.scheme, UrlScheme::Https);
    assert_eq!(parsed.host, "93.184.216.34");
    assert_eq!(parsed.port, 443);
    assert_eq!(parsed.path, "/hook?x=1");

    let parsed =
        validate_webhook_url("HTTP://93.184.216.34:8080/hook", false).expect("allowed http");
    assert_eq!(parsed.scheme, UrlScheme::Http);
    assert_eq!(parsed.port, 8080);

    let parsed = validate_webhook_url("https://[2606:4700:4700::1111]/hook", false)
        .expect("public IPv6 allowed");
    assert_eq!(parsed.host, "2606:4700:4700::1111");

    // IPv4-mapped public address and NAT64 of a public address stay allowed.
    assert!(validate_webhook_url("https://[::ffff:93.184.216.34]/h", false).is_ok());
    assert!(validate_webhook_url("https://[64:ff9b::5db8:d822]/h", false).is_ok());
}

#[test]
fn rejects_other_schemes_and_malformed_urls() {
    assert_eq!(validate_webhook_url("", false), Err(WebhookUrlError::Empty));
    for scheme in ["ftp", "file", "ws", "wss", "gopher", "data"] {
        let url = format!("{scheme}://93.184.216.34/x");
        let error = validate_webhook_url(&url, false).expect_err("scheme rejected");
        assert_eq!(error, WebhookUrlError::UnsupportedScheme(scheme.to_owned()));
        assert!(error.to_string().contains(scheme));
    }
    for bad in [
        "93.184.216.34/hook",
        "https:///path",
        "https://93.184.216.34/a b",
        "https://93.184.216.34/a\n",
        "https://93.184.216.34:0/x",
        "https://93.184.216.34:99999/x",
        "https://93.184.216.34:abc/x",
        "https://exa$mple.com/x",
        "https://[::1/x",
        "https://93.184.216.34\\x",
    ] {
        let error = validate_webhook_url(bad, false).expect_err("malformed URL rejected");
        assert!(
            matches!(error, WebhookUrlError::InvalidUrl(_)),
            "{bad}: {error:?}"
        );
    }
    let long = format!("https://93.184.216.34/{}", "a".repeat(MAX_WEBHOOK_URL_LEN));
    assert_eq!(
        validate_webhook_url(&long, false),
        Err(WebhookUrlError::TooLong {
            len: long.len(),
            limit: MAX_WEBHOOK_URL_LEN
        })
    );
}

#[test]
fn rejects_userinfo_even_when_local_endpoints_are_allowed() {
    for (url, allow_local) in [
        ("https://user:pass@93.184.216.34/hook", false),
        ("https://user@93.184.216.34/hook", true),
        ("https://93.184.216.34@127.0.0.1/hook", false),
        ("https://93.184.216.34@127.0.0.1/hook", true),
        ("http://user:secret@localhost:8080/hook", true),
    ] {
        assert_eq!(
            validate_webhook_url(url, allow_local),
            Err(WebhookUrlError::UserInfo),
            "{url}"
        );
    }
}

#[test]
fn blocks_non_public_ip_literals_unless_local_is_allowed() {
    let cases: &[(&str, &str, &str, BlockedRange)] = &[
        (
            "http://127.0.0.1:8080/hook",
            "127.0.0.1",
            "127.0.0.1",
            BlockedRange::Loopback,
        ),
        (
            "http://10.0.0.5/hook",
            "10.0.0.5",
            "10.0.0.5",
            BlockedRange::Private,
        ),
        (
            "http://172.16.5.4/hook",
            "172.16.5.4",
            "172.16.5.4",
            BlockedRange::Private,
        ),
        (
            "http://192.168.1.1/hook",
            "192.168.1.1",
            "192.168.1.1",
            BlockedRange::Private,
        ),
        (
            "http://169.254.169.254/latest",
            "169.254.169.254",
            "169.254.169.254",
            BlockedRange::LinkLocal,
        ),
        (
            "http://100.64.0.1/hook",
            "100.64.0.1",
            "100.64.0.1",
            BlockedRange::Shared,
        ),
        (
            "http://224.0.0.1/hook",
            "224.0.0.1",
            "224.0.0.1",
            BlockedRange::Multicast,
        ),
        (
            "http://0.0.0.0/hook",
            "0.0.0.0",
            "0.0.0.0",
            BlockedRange::Unspecified,
        ),
        (
            "http://192.0.2.1/hook",
            "192.0.2.1",
            "192.0.2.1",
            BlockedRange::Documentation,
        ),
        (
            "http://198.51.100.1/hook",
            "198.51.100.1",
            "198.51.100.1",
            BlockedRange::Documentation,
        ),
        (
            "http://203.0.113.1/hook",
            "203.0.113.1",
            "203.0.113.1",
            BlockedRange::Documentation,
        ),
        (
            "http://198.18.0.1/hook",
            "198.18.0.1",
            "198.18.0.1",
            BlockedRange::Reserved,
        ),
        (
            "http://255.255.255.255/hook",
            "255.255.255.255",
            "255.255.255.255",
            BlockedRange::Broadcast,
        ),
        (
            "http://240.0.0.1/hook",
            "240.0.0.1",
            "240.0.0.1",
            BlockedRange::Reserved,
        ),
        (
            "http://[::1]:8080/hook",
            "::1",
            "::1",
            BlockedRange::Loopback,
        ),
        ("http://[::]/hook", "::", "::", BlockedRange::Unspecified),
        (
            "http://[fc00::1]/hook",
            "fc00::1",
            "fc00::1",
            BlockedRange::UniqueLocal,
        ),
        (
            "http://[fd12:3456::1]/hook",
            "fd12:3456::1",
            "fd12:3456::1",
            BlockedRange::UniqueLocal,
        ),
        (
            "http://[fe80::1]/hook",
            "fe80::1",
            "fe80::1",
            BlockedRange::LinkLocal,
        ),
        (
            "http://[ff02::1]/hook",
            "ff02::1",
            "ff02::1",
            BlockedRange::Multicast,
        ),
        (
            "http://[2001:db8::1]/hook",
            "2001:db8::1",
            "2001:db8::1",
            BlockedRange::Documentation,
        ),
        (
            "http://[::ffff:127.0.0.1]/hook",
            "::ffff:127.0.0.1",
            "::ffff:127.0.0.1",
            BlockedRange::Loopback,
        ),
        (
            "http://[::ffff:10.1.2.3]/hook",
            "::ffff:10.1.2.3",
            "::ffff:10.1.2.3",
            BlockedRange::Private,
        ),
        (
            "http://[::127.0.0.1]/hook",
            "::127.0.0.1",
            "::127.0.0.1",
            BlockedRange::Loopback,
        ),
    ];
    for (url, host, address, range) in cases {
        let expected = WebhookUrlError::BlockedAddress {
            host: (*host).to_owned(),
            address: address.parse::<IpAddr>().expect("valid IP"),
            range: *range,
        };
        assert_eq!(
            validate_webhook_url(url, false),
            Err(expected.clone()),
            "{url}"
        );
        // With explicit local-endpoint permission the range check is skipped.
        assert!(validate_webhook_url(url, true).is_ok(), "{url} allow_local");
    }
}

#[test]
fn localhost_is_resolved_then_blocked_unless_local_is_allowed() {
    let error = validate_webhook_url("http://localhost:8080/hook", false)
        .expect_err("localhost resolves to loopback");
    match error {
        WebhookUrlError::BlockedAddress { host, range, .. } => {
            assert_eq!(host, "localhost");
            assert_eq!(range, BlockedRange::Loopback);
        }
        other => panic!("unexpected error: {other:?}"),
    }
    let parsed = validate_webhook_url("http://localhost:8080/hook", true).expect("local allowed");
    assert_eq!(parsed.host, "localhost");
    assert_eq!(parsed.port, 8080);
    // Scheme and userinfo checks still apply when local endpoints are allowed.
    assert_eq!(
        validate_webhook_url("ftp://localhost:8080/hook", true),
        Err(WebhookUrlError::UnsupportedScheme("ftp".to_owned()))
    );
    assert_eq!(
        validate_webhook_url("http://user@localhost:8080/hook", true),
        Err(WebhookUrlError::UserInfo)
    );
}

#[test]
fn errors_never_echo_the_query_or_path() {
    let url = "http://127.0.0.1/private/hook?token=top-secret-token";
    let error = validate_webhook_url(url, false).expect_err("blocked");
    let text = error.to_string();
    assert!(!text.contains("top-secret-token"), "{text}");
    assert!(!text.contains("private/hook"), "{text}");
    assert!(text.contains("127.0.0.1"));
    assert!(text.contains("loopback"));

    let unresolvable = validate_webhook_url(
        "http://alerts-does-not-exist.invalid/secret-path?token=another-secret",
        false,
    )
    .expect_err("invalid TLD does not resolve");
    match &unresolvable {
        WebhookUrlError::ResolutionFailed { host } => {
            assert_eq!(host, "alerts-does-not-exist.invalid");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    let text = unresolvable.to_string();
    assert!(!text.contains("another-secret"));
    assert!(!text.contains("secret-path"));
}

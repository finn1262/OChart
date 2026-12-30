//! Shared helpers for venue instrument-list discovery and server-clock queries.
//!
//! Instrument lists are untrusted external payloads: every request carries an explicit
//! timeout, redirect limit and response-size cap, every body is parsed with an explicit size
//! bound, and every returned [CanonicalSymbol] is filtered through the adapter's own
//! `canonical_instrument` mapping so the discovery contract (round-trip, validate_series,
//! history_request and live_subscription) always holds for listed symbols.

use ochart_net::{CancelToken, HttpClient, HttpRequest, HttpResponse, Url};
use ochart_sdk::AdapterError;

use crate::adapter::VenueAdapter;
use crate::parse::{adapter_error, days_from_civil};
use ochart_core::MarketType;

use crate::symbol::CanonicalSymbol;

/// Maximum accepted instrument-list response body in bytes (24 MiB).
///
/// Binance exchangeInfo is about 18.3 MB live, above the ochart-net default of 16 MiB and the
/// 4 MiB history cap, so symbol discovery sets this explicit per-request response cap.
pub const MAX_SYMBOLS_BODY_BYTES: usize = 24 * 1024 * 1024;

/// Maximum accepted body per instrument-list page (24 MiB).
///
/// Deribit's complete unexpired instrument list (futures and options) is nearly 4 MiB, and
/// paginated venues can return large pages, so page and single-shot bodies share the same
/// explicit 24 MiB bound rather than silently truncating a complete tradable list.
pub const MAX_SYMBOLS_PAGE_BYTES: usize = MAX_SYMBOLS_BODY_BYTES;

/// Timeout for one instrument-list HTTP request, in milliseconds.
pub const SYMBOLS_TIMEOUT_MS: u64 = 30_000;

/// Maximum accepted server-clock response body in bytes (64 KiB).
pub const MAX_SERVER_TIME_BODY_BYTES: usize = 64 * 1024;

/// Timeout for one server-clock HTTP request, in milliseconds.
pub const SERVER_TIME_TIMEOUT_MS: u64 = 10_000;

/// Maximum redirects followed by a symbol-discovery or server-clock request.
pub const DISCOVERY_MAX_REDIRECTS: u8 = 2;

/// Maximum paginated instrument-list requests per `fetch_symbols` call.
///
/// 128 pages at 250 products per page (Coinbase) covers 32,000 instruments without
/// truncating a complete catalog; cursor repetition and the symbol bound still guard loops.
pub const MAX_SYMBOL_PAGES: usize = 128;

/// Maximum symbols accepted from one venue (defensive bound against hostile payloads).
///
/// 100,000 is well above every wave-1 venue's full tradable list (largest is Deribit at
/// roughly 4,500 futures and options) while bounding memory for a hostile payload.
pub const MAX_SYMBOLS: usize = 100_000;

/// Builds a bounded GET request for instrument-list discovery.
pub(crate) fn symbols_get(url: Url, max_bytes: usize) -> HttpRequest {
    HttpRequest::get(url)
        .with_timeout_ms(SYMBOLS_TIMEOUT_MS)
        .with_max_redirects(DISCOVERY_MAX_REDIRECTS)
        .with_max_response_bytes(max_bytes)
}

/// Builds a bounded JSON POST request for instrument-list discovery.
pub(crate) fn symbols_post(url: Url, body: Vec<u8>, max_bytes: usize) -> HttpRequest {
    HttpRequest::post(url, body)
        .with_header("Content-Type", "application/json")
        .with_timeout_ms(SYMBOLS_TIMEOUT_MS)
        .with_max_redirects(DISCOVERY_MAX_REDIRECTS)
        .with_max_response_bytes(max_bytes)
}

/// Builds a bounded GET request for a venue server-clock endpoint.
pub(crate) fn server_time_get(url: Url) -> HttpRequest {
    HttpRequest::get(url)
        .with_timeout_ms(SERVER_TIME_TIMEOUT_MS)
        .with_max_redirects(DISCOVERY_MAX_REDIRECTS)
        .with_max_response_bytes(MAX_SERVER_TIME_BODY_BYTES)
}

/// Builds a bounded JSON POST request for a venue server-clock endpoint.
pub(crate) fn server_time_post(url: Url, body: Vec<u8>) -> HttpRequest {
    HttpRequest::post(url, body)
        .with_header("Content-Type", "application/json")
        .with_timeout_ms(SERVER_TIME_TIMEOUT_MS)
        .with_max_redirects(DISCOVERY_MAX_REDIRECTS)
        .with_max_response_bytes(MAX_SERVER_TIME_BODY_BYTES)
}

/// Percent-encodes one query-string value (RFC 3986 unreserved characters are kept).
pub(crate) fn encode_query_value(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(byte));
            }
            other => {
                encoded.push('%');
                encoded.push_str(&format!("{other:02X}"));
            }
        }
    }
    encoded
}

/// Filters candidates through the adapter's own canonical mapping, drops duplicates and sorts.
///
/// This is the single guard behind the discovery contract: a symbol that does not round-trip
/// through [VenueAdapter::canonical_symbol] (case, separators, unsupported quote suffix or
/// non-ASCII identifier) is not listed. Sorting by canonical symbol and de-duplicating makes
/// discovery output deterministic regardless of payload order or page boundaries.
pub(crate) fn finalize_symbols<A: VenueAdapter + ?Sized>(
    adapter: &A,
    candidates: Vec<CanonicalSymbol>,
) -> Vec<CanonicalSymbol> {
    let venue = adapter.descriptor().venue_code();
    let mut accepted: Vec<CanonicalSymbol> = candidates
        .into_iter()
        .filter(|symbol| {
            symbol.venue() == venue
                && adapter
                    .canonical_instrument(symbol.symbol(), symbol.market_type(), symbol.expiry())
                    .is_some_and(|mapped| {
                        symbol.symbol() == mapped.symbol()
                            && symbol.market_type() == mapped.market_type()
                            && symbol.expiry() == mapped.expiry()
                            && (mapped.base().is_empty() || symbol.base() == mapped.base())
                            && (mapped.quote().is_empty() || symbol.quote() == mapped.quote())
                            && (symbol.market_type() != MarketType::Spot
                                || symbol.display_name() == mapped.display_name())
                    })
        })
        .collect();
    accepted.sort_by(|left, right| {
        (left.symbol(), left.market_type(), left.expiry()).cmp(&(
            right.symbol(),
            right.market_type(),
            right.expiry(),
        ))
    });
    accepted.dedup_by(|left, right| {
        left.symbol() == right.symbol()
            && left.market_type() == right.market_type()
            && left.expiry() == right.expiry()
    });
    accepted.truncate(MAX_SYMBOLS);
    accepted
}

/// Throttles, sends and validates one instrument-list HTTP request.
pub(crate) fn send_symbols_request<A: VenueAdapter + ?Sized>(
    adapter: &A,
    client: &HttpClient,
    request: &HttpRequest,
    cancel: &CancelToken,
    context: &str,
) -> Result<HttpResponse, AdapterError> {
    let id = adapter.descriptor().id();
    adapter.throttle_history_request(cancel)?;
    if cancel.is_cancelled() {
        return Err(adapter_error(id, format!("{context} was cancelled")));
    }
    let response = client
        .send(request, cancel)
        .map_err(|error| adapter_error(id, format!("{context} request failed: {error}")))?;
    if !(200..=299).contains(&response.status) {
        return Err(adapter_error(
            id,
            format!("{context} returned HTTP status {}", response.status),
        ));
    }
    Ok(response)
}

/// Rejects non-2xx HTTP responses for server-clock endpoints.
pub(crate) fn require_success(
    adapter: &str,
    response: &HttpResponse,
    context: &str,
) -> Result<(), AdapterError> {
    if (200..=299).contains(&response.status) {
        Ok(())
    } else {
        Err(adapter_error(
            adapter,
            format!("{context} returned HTTP status {}", response.status),
        ))
    }
}

/// Rejects non-positive server-clock timestamps.
pub(crate) fn require_positive(
    adapter: &str,
    value: i64,
    context: &str,
) -> Result<i64, AdapterError> {
    if value > 0 {
        Ok(value)
    } else {
        Err(adapter_error(
            adapter,
            format!("{context}: timestamp must be positive, got {value}"),
        ))
    }
}

/// Parses an HTTP-date header value (IMF-fixdate, e.g. `Sat, 26 Dec 2026 08:06:55 GMT`)
/// into UTC epoch milliseconds (whole-second resolution).
pub(crate) fn parse_http_date_ms(text: &str) -> Option<i64> {
    let mut parts = text.split_whitespace();
    let weekday = parts.next()?;
    if !weekday.ends_with(',') || weekday.len() < 4 {
        return None;
    }
    let day_text = parts.next()?;
    let month_text = parts.next()?;
    let year_text = parts.next()?;
    let time_text = parts.next()?;
    let zone = parts.next()?;
    if parts.next().is_some() || !zone.eq_ignore_ascii_case("GMT") {
        return None;
    }
    let day = parse_fixed_digits(day_text, 1, 2)?;
    let year = parse_fixed_digits(year_text, 4, 4)?;
    let month = match month_text.to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    if !(1..=31).contains(&day) || !(1970..=9999).contains(&year) {
        return None;
    }
    let mut clock = time_text.split(':');
    let hour = parse_fixed_digits(clock.next()?, 2, 2)?;
    let minute = parse_fixed_digits(clock.next()?, 2, 2)?;
    let second = parse_fixed_digits(clock.next()?, 2, 2)?;
    if clock.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days
        .checked_mul(86_400)?
        .checked_add(hour * 3_600 + minute * 60 + second)?;
    seconds.checked_mul(1_000)
}

fn parse_fixed_digits(text: &str, min_len: usize, max_len: usize) -> Option<i64> {
    if text.len() < min_len
        || text.len() > max_len
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let mut value: i64 = 0;
    for byte in text.bytes() {
        value = value.checked_mul(10)?.checked_add(i64::from(byte - b'0'))?;
    }
    Some(value)
}

/// Parses an optional integer field that may be a JSON number or decimal string.
pub(crate) fn optional_i64(
    object: &serde_json::Map<String, serde_json::Value>,
    name: &str,
    adapter: &str,
    context: &str,
) -> Result<Option<i64>, AdapterError> {
    match object.get(name) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => crate::parse::value_i64(value, adapter, context).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(encode_query_value("abcXYZ019-._~"), "abcXYZ019-._~");
        assert_eq!(encode_query_value("a+b/c=d&e"), "a%2Bb%2Fc%3Dd%26e");
        assert_eq!(
            encode_query_value("cHJvZHVjdHNfY3Vyc29yOlhQTC1VU0Q="),
            "cHJvZHVjdHNfY3Vyc29yOlhQTC1VU0Q%3D"
        );
    }

    #[test]
    fn http_date_parses_imf_fixdate() {
        assert_eq!(parse_http_date_ms("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(
            parse_http_date_ms("Sat, 26 Dec 2026 08:06:55 GMT"),
            Some(1_798_272_415_000)
        );
        assert_eq!(
            parse_http_date_ms("Wed, 31 Dec 2025 23:59:59 GMT"),
            Some(1_767_225_599_000)
        );
        for bad in [
            "",
            "Sat, 26 Dec 2026 08:06:55 UTC",
            "Sat, 26 Dec 2026 08:06:55",
            "Sat, 26 Foo 2026 08:06:55 GMT",
            "Sat, 32 Dec 2026 08:06:55 GMT",
            "Sat, 26 Dec 2026 24:06:55 GMT",
            "Sat 26 Dec 2026 08:06:55 GMT",
            "Sat, 26 Dec 2026 08:06:55 GMT extra",
        ] {
            assert!(parse_http_date_ms(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn optional_i64_reads_numbers_strings_and_nulls() {
        let value = serde_json::json!({"a": 12, "b": "34", "c": null, "d": 1.5});
        let object = value.as_object().expect("object");
        assert_eq!(
            optional_i64(object, "a", "test", "ctx").expect("a"),
            Some(12)
        );
        assert_eq!(
            optional_i64(object, "b", "test", "ctx").expect("b"),
            Some(34)
        );
        assert_eq!(optional_i64(object, "c", "test", "ctx").expect("c"), None);
        assert_eq!(
            optional_i64(object, "missing", "test", "ctx").expect("missing"),
            None
        );
        assert!(optional_i64(object, "d", "test", "ctx").is_err());
    }
}

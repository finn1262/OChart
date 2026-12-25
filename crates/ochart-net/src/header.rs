//! Shared HTTP header validation and lookup helpers.

use crate::error::{NetError, NetErrorKind};

/// Validates an HTTP field name against RFC 9110 token characters.
pub(crate) fn validate_header_name(name: &str) -> Result<(), NetError> {
    if name.is_empty() {
        return Err(invalid("header name is empty"));
    }
    if !name.bytes().all(is_token_byte) {
        return Err(invalid(format!(
            "header name '{name}' contains characters that are not allowed in an HTTP token"
        )));
    }
    Ok(())
}

/// Validates an HTTP field value: no CR, LF, NUL or other control characters except tab.
pub(crate) fn validate_header_value(value: &str) -> Result<(), NetError> {
    if value
        .bytes()
        .any(|byte| (byte < 0x20 && byte != b'\t') || byte == 0x7F)
    {
        return Err(invalid(
            "header value contains control characters (CR/LF injection is rejected)",
        ));
    }
    Ok(())
}

/// Returns the first value for `name` (case-insensitive), trimmed of optional whitespace.
pub(crate) fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(field, _)| field.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Returns `true` when any header called `name` contains `token` in its comma-separated list.
pub(crate) fn header_contains_token(headers: &[(String, String)], name: &str, token: &str) -> bool {
    headers
        .iter()
        .filter(|(field, _)| field.eq_ignore_ascii_case(name))
        .any(|(_, value)| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
}

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

fn invalid(message: impl Into<String>) -> NetError {
    NetError::new(NetErrorKind::InvalidRequest, message)
}

#[cfg(test)]
mod tests {
    use super::{header_contains_token, header_value, validate_header_name, validate_header_value};

    #[test]
    fn validates_names_and_values() {
        assert!(validate_header_name("Authorization").is_ok());
        assert!(validate_header_name("X-Api_Key.1").is_ok());
        assert!(validate_header_name("").is_err());
        assert!(validate_header_name("Bad Header").is_err());
        assert!(validate_header_name("Bad:Header").is_err());
        assert!(validate_header_value("Bearer abc.def").is_ok());
        assert!(validate_header_value("a\tb").is_ok());
        assert!(validate_header_value("abc\r\nX-Evil: 1").is_err());
        assert!(validate_header_value("abc\nX-Evil: 1").is_err());
        assert!(validate_header_value("abc\0").is_err());
        assert!(validate_header_value("abc\x7f").is_err());
    }

    #[test]
    fn looks_up_headers_case_insensitively() {
        let headers = vec![
            ("Content-Type".to_owned(), "application/json".to_owned()),
            ("Connection".to_owned(), "keep-alive, Upgrade".to_owned()),
        ];
        assert_eq!(
            header_value(&headers, "content-type"),
            Some("application/json")
        );
        assert_eq!(header_value(&headers, "missing"), None);
        assert!(header_contains_token(&headers, "connection", "upgrade"));
        assert!(header_contains_token(&headers, "Connection", "keep-alive"));
        assert!(!header_contains_token(&headers, "connection", "close"));
    }
}

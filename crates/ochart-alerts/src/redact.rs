//! Secret-aware text sanitizing for delivery details and error previews.

/// Maximum byte length of a recorded delivery detail or block reason.
pub(crate) const MAX_DETAIL_BYTES: usize = 240;

/// Replaces any occurrence of `secret`, strips control characters and truncates to
/// [`MAX_DETAIL_BYTES`] bytes on a UTF-8 character boundary.
pub(crate) fn sanitize_detail(text: &str, secret: Option<&str>) -> String {
    let replaced = match secret {
        Some(secret) if !secret.is_empty() => text.replace(secret, "[redacted]"),
        _ => text.to_owned(),
    };
    let mut cleaned = String::with_capacity(replaced.len().min(MAX_DETAIL_BYTES));
    for character in replaced.chars() {
        if !character.is_control() {
            cleaned.push(character);
        }
    }
    truncate_utf8(&mut cleaned, MAX_DETAIL_BYTES);
    cleaned
}

/// Truncates `text` in place to at most `max_bytes` bytes without splitting a character.
pub(crate) fn truncate_utf8(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut boundary = max_bytes;
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text.truncate(boundary);
}

/// Returns a bounded, control-character-free preview of untrusted text for error messages.
pub(crate) fn preview(text: &str, max_chars: usize) -> String {
    let mut preview: String = text
        .chars()
        .filter(|character| !character.is_control())
        .take(max_chars)
        .collect();
    let total = text
        .chars()
        .filter(|character| !character.is_control())
        .count();
    if total > max_chars {
        preview.push_str("...");
    }
    preview
}

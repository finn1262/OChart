//! Chart watermark configuration and text sanitization.

use ochart_render::Color;

/// Maximum number of Unicode scalar values kept in a sanitized watermark.
pub const WATERMARK_MAX_CHARS: usize = 40;

/// Watermark drawn centered in the primary pane's plot behind the grid and series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watermark {
    /// Requested text; sanitized every time it is rendered.
    pub text: String,
    /// Fill color (translucent colors are typical).
    pub color: Color,
}

impl Watermark {
    /// Creates a watermark from `text` (sanitized when rendered) and a fill color.
    pub fn new(text: impl Into<String>, color: Color) -> Self {
        Self {
            text: text.into(),
            color,
        }
    }

    /// Sanitized single-line text (see [`sanitize_watermark_text`]).
    pub fn sanitized_text(&self) -> String {
        sanitize_watermark_text(&self.text)
    }
}

/// Normalizes watermark text: control characters and line breaks become spaces, runs of
/// whitespace collapse to one space, surrounding whitespace is trimmed and the result is capped
/// at [`WATERMARK_MAX_CHARS`] Unicode scalar values.
///
/// ```
/// use ochart_engine::sanitize_watermark_text;
/// assert_eq!(sanitize_watermark_text("  OChart\n  Pro\tChart "), "OChart Pro Chart");
/// assert_eq!(sanitize_watermark_text("\u{0007}"), "");
/// ```
pub fn sanitize_watermark_text(text: &str) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_control() || ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        let needed = usize::from(pending_space) + 1;
        if count + needed > WATERMARK_MAX_CHARS {
            break;
        }
        if pending_space {
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        out.push(ch);
        count += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_control_characters_whitespace_and_length() {
        assert_eq!(sanitize_watermark_text(""), "");
        assert_eq!(sanitize_watermark_text("   \n\t "), "");
        assert_eq!(
            sanitize_watermark_text("  OChart\r\n  Pro\tChart "),
            "OChart Pro Chart"
        );
        assert_eq!(sanitize_watermark_text("\u{0007}DEMO\u{0000}"), "DEMO");
        let long = "A".repeat(100);
        assert_eq!(
            sanitize_watermark_text(&long).chars().count(),
            WATERMARK_MAX_CHARS
        );
        let words = "word ".repeat(20);
        let sanitized = sanitize_watermark_text(&words);
        assert!(sanitized.chars().count() <= WATERMARK_MAX_CHARS);
        assert!(!sanitized.ends_with(' '));
        assert!(!sanitized.contains("  "));
        // Multi-byte characters are counted by scalar value, never split mid-character.
        let wide = "水".repeat(60);
        assert_eq!(
            sanitize_watermark_text(&wide).chars().count(),
            WATERMARK_MAX_CHARS
        );
        let needs_space_at_limit = format!("{} {}", "A".repeat(40), "B");
        assert_eq!(
            sanitize_watermark_text(&needs_space_at_limit),
            "A".repeat(40)
        );
        let space_cannot_dangle = format!("{} B", "A".repeat(39));
        let sanitized = sanitize_watermark_text(&space_cannot_dangle);
        assert_eq!(sanitized, "A".repeat(39));
        assert!(!sanitized.ends_with(' '));
    }

    #[test]
    fn watermark_exposes_sanitized_text() {
        let mark = Watermark::new("  My\nMark ", Color::WHITE);
        assert_eq!(mark.sanitized_text(), "My Mark");
        assert_eq!(mark.text, "  My\nMark ");
    }
}

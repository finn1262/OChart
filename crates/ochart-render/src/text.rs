//! Text vocabulary, rasterizer contract and line layout used by the display-list interpreter.
//!
//! `ochart-text` is developed in parallel; to keep `ochart-render` independent this module owns
//! the small vocabulary the renderer needs ([`TextStyle`], [`TextRasterizer`],
//! [`RasterizedText`]) plus a renderer-side layout pass. The UI/app layer adapts
//! `ochart-text` rasterizers to [`TextRasterizer`] (see `docs/renderer.md`).

use std::fmt;
use std::hash::{Hash, Hasher};

/// Horizontal alignment of lines inside a text layout box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextAlign {
    /// Lines start at the left edge of the box.
    #[default]
    Left,
    /// Lines are centered inside the box.
    Center,
    /// Lines end at the right edge of the box.
    Right,
}

/// Font selection for one text item, measured in physical pixels.
///
/// Equality and hashing use the IEEE-754 bit pattern of `size_px` so the type can key caches.
#[derive(Debug, Clone)]
pub struct TextStyle {
    /// Font family name (for example `"Segoe UI"`).
    pub family: String,
    /// Font size in physical pixels (`size_px == DIP size * dpi scale`).
    pub size_px: f32,
    /// Numeric font weight (`400` regular, `600` semibold, `700` bold).
    pub weight: u16,
    /// Whether the face is italic.
    pub italic: bool,
}

impl TextStyle {
    /// Creates a text style from its fields.
    pub fn new(family: impl Into<String>, size_px: f32, weight: u16, italic: bool) -> Self {
        Self {
            family: family.into(),
            size_px,
            weight,
            italic,
        }
    }
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: String::from("Segoe UI"),
            size_px: 13.0,
            weight: 400,
            italic: false,
        }
    }
}

impl PartialEq for TextStyle {
    fn eq(&self, other: &Self) -> bool {
        self.family == other.family
            && self.size_px.to_bits() == other.size_px.to_bits()
            && self.weight == other.weight
            && self.italic == other.italic
    }
}

impl Eq for TextStyle {}

impl Hash for TextStyle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.family.hash(state);
        self.size_px.to_bits().hash(state);
        self.weight.hash(state);
        self.italic.hash(state);
    }
}

/// Measurements of a single line of text in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextMetrics {
    /// Advance width of the line.
    pub width: f32,
    /// Glyph box height (ascent plus descent).
    pub height: f32,
    /// Distance from the baseline to the top of the line box.
    pub ascent: f32,
    /// Distance from the baseline to the bottom of the line box.
    pub descent: f32,
    /// Recommended baseline-to-baseline distance.
    pub line_height: f32,
}

/// Rasterized coverage bitmap for one line of text.
///
/// `alpha` holds `width * height` row-major coverage bytes (`0` transparent, `255` opaque).
/// The bitmap's top-left corner is placed at the line anchor plus `(offset_x, offset_y)`;
/// `baseline_y` is measured downward from the bitmap's top edge.
#[derive(Debug, Clone, PartialEq)]
pub struct RasterizedText {
    /// Bitmap width in pixels.
    pub width: u32,
    /// Bitmap height in pixels.
    pub height: u32,
    /// Horizontal offset of the bitmap top-left from the line anchor.
    pub offset_x: i32,
    /// Vertical offset of the bitmap top-left from the line anchor.
    pub offset_y: i32,
    /// Baseline position measured from the bitmap top edge.
    pub baseline_y: f32,
    /// Row-major coverage bytes, `width * height` long.
    pub alpha: Vec<u8>,
}

impl RasterizedText {
    /// True when the bitmap has non-zero dimensions and `alpha` matches `width * height`.
    pub fn is_valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && (self.width as usize)
                .checked_mul(self.height as usize)
                .is_some_and(|expected| expected == self.alpha.len())
    }
}

/// Error returned by a [`TextRasterizer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextError {
    message: String,
}

impl TextError {
    /// Creates a text error with a human-readable message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Human-readable description of the failure.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for TextError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for TextError {}

impl From<String> for TextError {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<&str> for TextError {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}

/// Produces text measurements and coverage bitmaps for the renderer.
///
/// The renderer calls [`TextRasterizer::measure_line`] while laying out text and
/// [`TextRasterizer::rasterize_line`] once per unique cached line. Implementations must be
/// deterministic for a fixed style and must not panic on arbitrary UTF-8 input.
pub trait TextRasterizer {
    /// Measures one line of text (no newline handling) in physical pixels.
    fn measure_line(&mut self, text: &str, style: &TextStyle) -> TextMetrics;

    /// Rasterizes one line of text into an alpha coverage bitmap.
    fn rasterize_line(
        &mut self,
        text: &str,
        style: &TextStyle,
    ) -> Result<RasterizedText, TextError>;
}

/// One positioned line produced by [`layout_text`].
///
/// `x` and `y` are relative to the top-left anchor of the text block; `height` equals the
/// layout's `line_height`.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutLine {
    /// Text content of the line (wrap-boundary whitespace removed, ellipsis appended if trimmed).
    pub text: String,
    /// Left edge of the line relative to the block anchor.
    pub x: f32,
    /// Top edge of the line relative to the block anchor.
    pub y: f32,
    /// Measured advance width of `text`.
    pub width: f32,
    /// Line box height (equal to `TextLayout::line_height`).
    pub height: f32,
}

/// Result of laying out a text block.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    /// Positioned lines in visual order.
    pub lines: Vec<LayoutLine>,
    /// Width of the layout box (the constrained width when `max_width` is finite).
    pub width: f32,
    /// Total block height (`lines.len() * line_height`).
    pub height: f32,
    /// Baseline-to-baseline distance in physical pixels.
    pub line_height: f32,
    /// Reference line metrics reported by the rasterizer for an empty line.
    pub metrics: TextMetrics,
}

const ELLIPSIS: &str = "\u{2026}";

/// Lays out `text` into positioned lines.
///
/// Explicit `\n` characters (with an optional preceding `\r`) start new lines. When `wrap` is
/// true and `max_width` is a finite positive width, paragraphs wrap at whitespace boundaries and
/// long words break at character boundaries; the whitespace run at a wrap point is dropped and
/// trailing whitespace on a line is trimmed. When `max_width` is finite it defines the layout
/// box width used for alignment; lines wider than the box align to the left edge instead of
/// overflowing to the left. Line height falls back to the glyph height and then to
/// `1.2 * style.size_px` when the rasterizer reports non-positive metrics.
pub fn layout_text(
    rasterizer: &mut dyn TextRasterizer,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
    wrap: bool,
    align: TextAlign,
) -> TextLayout {
    layout_impl(rasterizer, text, style, max_width, wrap, align, false)
}

/// Lays out `text` like [`layout_text`] and truncates lines wider than `max_width` with the
/// ellipsis glyph U+2026 HORIZONTAL ELLIPSIS (`"…"`, also written `"\u{2026}"`).
///
/// A line that does not fit keeps the longest character prefix for which
/// `prefix + "\u{2026}"` fits in `max_width`. When even the ellipsis glyph does not fit, the
/// line becomes empty.
///
/// A finite non-positive `max_width` yields empty lines for non-empty content and a layout box
/// width of zero. A non-finite `max_width` disables the width constraint and ellipsis, so the
/// result matches [`layout_text`] with `max_width: None` (consistent with the interpreter, which
/// treats non-finite widths as unconstrained).
pub fn layout_text_ellipsized(
    rasterizer: &mut dyn TextRasterizer,
    text: &str,
    style: &TextStyle,
    max_width: f32,
    wrap: bool,
    align: TextAlign,
) -> TextLayout {
    layout_impl(rasterizer, text, style, Some(max_width), wrap, align, true)
}

/// Renderer-internal entry point that applies ellipsis only when a finite width bound exists.
pub(crate) fn layout_text_with_options(
    rasterizer: &mut dyn TextRasterizer,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
    wrap: bool,
    align: TextAlign,
    ellipsis: bool,
) -> TextLayout {
    layout_impl(rasterizer, text, style, max_width, wrap, align, ellipsis)
}

fn layout_impl(
    rasterizer: &mut dyn TextRasterizer,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
    wrap: bool,
    align: TextAlign,
    ellipsis: bool,
) -> TextLayout {
    let (metrics, line_height) = reference_metrics(rasterizer, style);
    let wrap_limit = max_width.filter(|width| width.is_finite() && *width > 0.0);
    let ellipsis_budget = if ellipsis {
        max_width
            .filter(|width| width.is_finite())
            .map(|width| width.max(0.0))
    } else {
        None
    };

    let mut line_texts: Vec<String> = Vec::new();
    for raw_paragraph in text.split('\n') {
        let paragraph = raw_paragraph.strip_suffix('\r').unwrap_or(raw_paragraph);
        let mut paragraph_lines = match (wrap, wrap_limit) {
            (true, Some(limit)) => wrap_paragraph(rasterizer, paragraph, style, limit),
            _ => vec![paragraph.to_owned()],
        };
        if let Some(budget) = ellipsis_budget {
            for line in &mut paragraph_lines {
                if measure_width(rasterizer, line, style) > budget {
                    *line = ellipsize_line(rasterizer, line, style, budget);
                }
            }
        }
        line_texts.extend(paragraph_lines);
    }
    if line_texts.is_empty() {
        line_texts.push(String::new());
    }

    let widths: Vec<f32> = line_texts
        .iter()
        .map(|line| measure_width(rasterizer, line, style))
        .collect();
    let widest = widths.iter().copied().fold(0.0_f32, f32::max);
    let box_width = match max_width {
        Some(width) if width.is_finite() => width.max(0.0),
        _ => widest,
    };
    let lines = line_texts
        .iter()
        .zip(widths.iter().copied())
        .enumerate()
        .map(|(index, (line, width))| {
            let x = match align {
                TextAlign::Left => 0.0,
                TextAlign::Center => ((box_width - width) * 0.5).max(0.0),
                TextAlign::Right => (box_width - width).max(0.0),
            };
            LayoutLine {
                text: line.clone(),
                x,
                y: index as f32 * line_height,
                width,
                height: line_height,
            }
        })
        .collect();
    TextLayout {
        lines,
        width: box_width,
        height: line_texts.len() as f32 * line_height,
        line_height,
        metrics,
    }
}

fn reference_metrics(rasterizer: &mut dyn TextRasterizer, style: &TextStyle) -> (TextMetrics, f32) {
    let metrics = rasterizer.measure_line("", style);
    let line_height = if metrics.line_height.is_finite() && metrics.line_height > 0.0 {
        metrics.line_height
    } else if metrics.height.is_finite() && metrics.height > 0.0 {
        metrics.height
    } else if style.size_px.is_finite() && style.size_px > 0.0 {
        let scaled = style.size_px * 1.2;
        if scaled > 0.0 { scaled } else { 1.0 }
    } else {
        1.0
    };
    (metrics, line_height)
}

fn measure_width(rasterizer: &mut dyn TextRasterizer, text: &str, style: &TextStyle) -> f32 {
    let width = rasterizer.measure_line(text, style).width;
    if width.is_finite() && width > 0.0 {
        width
    } else {
        0.0
    }
}

enum Token<'a> {
    Whitespace(&'a str),
    Word(&'a str),
}

fn tokenize(paragraph: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut start = 0usize;
    let mut current: Option<bool> = None;
    for (index, character) in paragraph.char_indices() {
        let is_whitespace = character.is_whitespace();
        match current {
            None => {
                start = index;
                current = Some(is_whitespace);
            }
            Some(previous) if previous != is_whitespace => {
                let slice = &paragraph[start..index];
                tokens.push(if previous {
                    Token::Whitespace(slice)
                } else {
                    Token::Word(slice)
                });
                start = index;
                current = Some(is_whitespace);
            }
            _ => {}
        }
    }
    if let Some(previous) = current {
        let slice = &paragraph[start..];
        tokens.push(if previous {
            Token::Whitespace(slice)
        } else {
            Token::Word(slice)
        });
    }
    tokens
}

fn wrap_paragraph(
    rasterizer: &mut dyn TextRasterizer,
    paragraph: &str,
    style: &TextStyle,
    max_width: f32,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for token in tokenize(paragraph) {
        match token {
            Token::Whitespace(spaces) => {
                if current.is_empty() {
                    if lines.is_empty() {
                        current.push_str(spaces);
                    }
                    continue;
                }
                let mut candidate = current.clone();
                candidate.push_str(spaces);
                if measure_width(rasterizer, &candidate, style) <= max_width {
                    current = candidate;
                } else {
                    lines.push(current.trim_end().to_owned());
                    current.clear();
                }
            }
            Token::Word(word) => {
                let mut candidate = String::with_capacity(current.len() + word.len());
                candidate.push_str(&current);
                candidate.push_str(word);
                if measure_width(rasterizer, &candidate, style) <= max_width {
                    current = candidate;
                    continue;
                }
                if !current.trim_end().is_empty() {
                    lines.push(current.trim_end().to_owned());
                }
                current.clear();
                if measure_width(rasterizer, word, style) <= max_width {
                    current.push_str(word);
                } else {
                    let mut piece = String::new();
                    for character in word.chars() {
                        let mut trial = String::with_capacity(piece.len() + character.len_utf8());
                        trial.push_str(&piece);
                        trial.push(character);
                        if !piece.is_empty() && measure_width(rasterizer, &trial, style) > max_width
                        {
                            lines.push(std::mem::take(&mut piece));
                        }
                        piece.push(character);
                    }
                    current = piece;
                }
            }
        }
    }
    if !current.is_empty() {
        lines.push(current.trim_end().to_owned());
    } else if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn ellipsize_line(
    rasterizer: &mut dyn TextRasterizer,
    text: &str,
    style: &TextStyle,
    budget: f32,
) -> String {
    if measure_width(rasterizer, ELLIPSIS, style) > budget {
        return String::new();
    }
    let mut prefix = String::new();
    for character in text.chars() {
        let mut trial = String::with_capacity(prefix.len() + character.len_utf8() + 3);
        trial.push_str(&prefix);
        trial.push(character);
        trial.push_str(ELLIPSIS);
        if measure_width(rasterizer, &trial, style) <= budget {
            prefix.push(character);
        } else {
            break;
        }
    }
    format!("{}{ELLIPSIS}", prefix.trim_end())
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// Deterministic monospace rasterizer for layout and interpreter unit tests.
    pub(crate) struct FixedRasterizer {
        pub char_width: f32,
        pub line_height: f32,
        pub measure_calls: usize,
        pub rasterize_calls: usize,
        pub fail_rasterize: bool,
        pub corrupt_alpha: bool,
    }

    impl FixedRasterizer {
        pub(crate) fn new() -> Self {
            Self {
                char_width: 6.0,
                line_height: 12.0,
                measure_calls: 0,
                rasterize_calls: 0,
                fail_rasterize: false,
                corrupt_alpha: false,
            }
        }
    }

    impl TextRasterizer for FixedRasterizer {
        fn measure_line(&mut self, text: &str, _style: &TextStyle) -> TextMetrics {
            self.measure_calls += 1;
            let width = text.chars().count() as f32 * self.char_width;
            TextMetrics {
                width,
                height: 10.0,
                ascent: 8.0,
                descent: 2.0,
                line_height: self.line_height,
            }
        }

        fn rasterize_line(
            &mut self,
            text: &str,
            _style: &TextStyle,
        ) -> Result<RasterizedText, TextError> {
            self.rasterize_calls += 1;
            if self.fail_rasterize {
                return Err(TextError::new("synthetic rasterize failure"));
            }
            let width = text.chars().count() as u32 * self.char_width as u32;
            let height = 10u32;
            let mut alpha = vec![200u8; (width * height) as usize];
            if self.corrupt_alpha && !alpha.is_empty() {
                alpha.pop();
            }
            Ok(RasterizedText {
                width,
                height,
                offset_x: 0,
                offset_y: -1,
                baseline_y: 8.0,
                alpha,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::FixedRasterizer;
    use super::*;
    use std::collections::hash_map::DefaultHasher;

    fn hash_of(style: &TextStyle) -> u64 {
        let mut hasher = DefaultHasher::new();
        style.hash(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn style_equality_and_hash_follow_bit_patterns() {
        let base = TextStyle::new("Segoe UI", 13.0, 400, false);
        let same = TextStyle::new("Segoe UI", 13.0, 400, false);
        assert_eq!(base, same);
        assert_eq!(hash_of(&base), hash_of(&same));
        assert_ne!(base, TextStyle::new("Segoe UI", 13.5, 400, false));
        assert_ne!(base, TextStyle::new("Consolas", 13.0, 400, false));
        assert_ne!(base, TextStyle::new("Segoe UI", 13.0, 700, false));
        assert_ne!(base, TextStyle::new("Segoe UI", 13.0, 400, true));
        assert_ne!(
            TextStyle::new("A", -0.0, 400, false),
            TextStyle::new("A", 0.0, 400, false)
        );
        assert_eq!(
            TextStyle::default(),
            TextStyle::new("Segoe UI", 13.0, 400, false)
        );
    }

    #[test]
    fn rasterized_text_validity_checks_dimensions_and_length() {
        let valid = RasterizedText {
            width: 2,
            height: 2,
            offset_x: -1,
            offset_y: -2,
            baseline_y: 5.0,
            alpha: vec![0, 1, 2, 3],
        };
        assert!(valid.is_valid());
        let short = RasterizedText {
            alpha: vec![0, 1, 2],
            ..valid.clone()
        };
        assert!(!short.is_valid());
        let empty = RasterizedText {
            width: 0,
            height: 0,
            alpha: Vec::new(),
            ..valid
        };
        assert!(!empty.is_valid());
        assert_eq!(TextError::new("boom").to_string(), "boom");
        assert_eq!(TextError::from("bad"), TextError::new("bad"));
    }

    #[test]
    fn single_line_layout_and_alignment() {
        let style = TextStyle::default();
        let mut rasterizer = FixedRasterizer::new();
        let left = layout_text(
            &mut rasterizer,
            "AB",
            &style,
            Some(120.0),
            false,
            TextAlign::Left,
        );
        assert_eq!(left.lines.len(), 1);
        assert_eq!(left.width, 120.0);
        assert_eq!(left.height, 12.0);
        assert_eq!(left.line_height, 12.0);
        assert_eq!(left.metrics.width, 0.0);
        assert_eq!(left.metrics.line_height, 12.0);
        assert_eq!(left.lines[0].text, "AB");
        assert_eq!(left.lines[0].x, 0.0);
        assert_eq!(left.lines[0].y, 0.0);
        assert_eq!(left.lines[0].width, 12.0);
        assert_eq!(left.lines[0].height, 12.0);

        let center = layout_text(
            &mut rasterizer,
            "AB",
            &style,
            Some(120.0),
            false,
            TextAlign::Center,
        );
        assert_eq!(center.lines[0].x, 54.0);
        let right = layout_text(
            &mut rasterizer,
            "AB",
            &style,
            Some(120.0),
            false,
            TextAlign::Right,
        );
        assert_eq!(right.lines[0].x, 108.0);

        let unconstrained = layout_text(
            &mut rasterizer,
            "ABCD",
            &style,
            None,
            false,
            TextAlign::Right,
        );
        assert_eq!(unconstrained.width, 24.0);
        assert_eq!(unconstrained.lines[0].x, 0.0);
    }

    #[test]
    fn overflowing_lines_align_to_left_edge() {
        let style = TextStyle::default();
        let mut rasterizer = FixedRasterizer::new();
        let center = layout_text(
            &mut rasterizer,
            "ABCDEFGHIJ",
            &style,
            Some(20.0),
            false,
            TextAlign::Center,
        );
        assert_eq!(center.lines[0].x, 0.0);
        assert_eq!(center.lines[0].width, 60.0);
        let right = layout_text(
            &mut rasterizer,
            "ABCDEFGHIJ",
            &style,
            Some(20.0),
            false,
            TextAlign::Right,
        );
        assert_eq!(right.lines[0].x, 0.0);
    }

    #[test]
    fn explicit_newlines_and_empty_text() {
        let style = TextStyle::default();
        let mut rasterizer = FixedRasterizer::new();
        let layout = layout_text(
            &mut rasterizer,
            "AB\nC",
            &style,
            None,
            false,
            TextAlign::Left,
        );
        assert_eq!(layout.lines.len(), 2);
        assert_eq!(layout.lines[0].text, "AB");
        assert_eq!(layout.lines[1].text, "C");
        assert_eq!(layout.lines[1].y, 12.0);
        assert_eq!(layout.width, 12.0);
        assert_eq!(layout.height, 24.0);

        let crlf = layout_text(
            &mut rasterizer,
            "AB\r\nCD",
            &style,
            None,
            false,
            TextAlign::Left,
        );
        assert_eq!(crlf.lines.len(), 2);
        assert_eq!(crlf.lines[1].text, "CD");

        let blank = layout_text(
            &mut rasterizer,
            "A\n\nB",
            &style,
            None,
            false,
            TextAlign::Left,
        );
        assert_eq!(blank.lines.len(), 3);
        assert_eq!(blank.lines[1].text, "");

        let empty = layout_text(&mut rasterizer, "", &style, None, false, TextAlign::Left);
        assert_eq!(empty.lines.len(), 1);
        assert_eq!(empty.lines[0].text, "");
        assert_eq!(empty.width, 0.0);
        assert_eq!(empty.height, 12.0);
    }

    #[test]
    fn wraps_at_word_boundaries() {
        let style = TextStyle::default();
        let mut rasterizer = FixedRasterizer::new();
        // "hello world" is 11 chars = 66 px; max width 66 fits it exactly.
        let layout = layout_text(
            &mut rasterizer,
            "hello world foo",
            &style,
            Some(66.0),
            true,
            TextAlign::Left,
        );
        let texts: Vec<&str> = layout.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, vec!["hello world", "foo"]);
        assert_eq!(layout.lines[1].y, 12.0);
        assert_eq!(layout.width, 66.0);
        assert_eq!(layout.height, 24.0);

        let dropped = layout_text(
            &mut rasterizer,
            "aaa bbb",
            &style,
            Some(30.0),
            true,
            TextAlign::Left,
        );
        let texts: Vec<&str> = dropped
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(texts, vec!["aaa", "bbb"]);
    }

    #[test]
    fn wraps_long_words_at_character_boundaries() {
        let style = TextStyle::default();
        let mut rasterizer = FixedRasterizer::new();
        // Width 24 fits 4 characters per line.
        let layout = layout_text(
            &mut rasterizer,
            "abcdefgh",
            &style,
            Some(24.0),
            true,
            TextAlign::Left,
        );
        let texts: Vec<&str> = layout.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, vec!["abcd", "efgh"]);
        assert!(layout.lines.iter().all(|line| line.width <= 24.0));

        let mixed = layout_text(
            &mut rasterizer,
            "hi abcdefgh",
            &style,
            Some(24.0),
            true,
            TextAlign::Left,
        );
        let texts: Vec<&str> = mixed.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, vec!["hi", "abcd", "efgh"]);
    }

    #[test]
    fn wrap_preserves_leading_spaces_and_trims_trailing_spaces() {
        let style = TextStyle::default();
        let mut rasterizer = FixedRasterizer::new();
        let leading = layout_text(
            &mut rasterizer,
            "  ab",
            &style,
            Some(60.0),
            true,
            TextAlign::Left,
        );
        assert_eq!(leading.lines.len(), 1);
        assert_eq!(leading.lines[0].text, "  ab");

        let trailing = layout_text(
            &mut rasterizer,
            "ab   ",
            &style,
            Some(60.0),
            true,
            TextAlign::Left,
        );
        assert_eq!(trailing.lines.len(), 1);
        assert_eq!(trailing.lines[0].text, "ab");

        let spaces_only = layout_text(
            &mut rasterizer,
            "   ",
            &style,
            Some(60.0),
            true,
            TextAlign::Left,
        );
        assert_eq!(spaces_only.lines.len(), 1);
        assert_eq!(spaces_only.lines[0].text, "");

        let empty = layout_text(
            &mut rasterizer,
            "",
            &style,
            Some(60.0),
            true,
            TextAlign::Left,
        );
        assert_eq!(empty.lines.len(), 1);
        assert_eq!(empty.lines[0].text, "");
        assert_eq!(empty.width, 60.0);
    }

    #[test]
    fn ellipsis_truncates_to_the_fitting_prefix() {
        let style = TextStyle::default();
        let mut rasterizer = FixedRasterizer::new();
        // "hello world" is 66 px; budget 48 fits 8 monospace glyphs at 6 px each.
        let layout = layout_text_ellipsized(
            &mut rasterizer,
            "hello world",
            &style,
            48.0,
            false,
            TextAlign::Left,
        );
        assert_eq!(layout.lines.len(), 1);
        assert_eq!(layout.lines[0].text, "hello w\u{2026}");
        assert!(layout.lines[0].width <= 48.0);
        assert_eq!(layout.width, 48.0);

        // Short text is untouched.
        let short =
            layout_text_ellipsized(&mut rasterizer, "ok", &style, 48.0, false, TextAlign::Left);
        assert_eq!(short.lines[0].text, "ok");

        // Budget exactly fits the ellipsis glyph.
        let only = layout_text_ellipsized(
            &mut rasterizer,
            "hello",
            &style,
            6.0,
            false,
            TextAlign::Left,
        );
        assert_eq!(only.lines[0].text, "\u{2026}");
        assert_eq!(only.lines[0].width, 6.0);

        // Budget smaller than the ellipsis glyph yields an empty line.
        let none = layout_text_ellipsized(
            &mut rasterizer,
            "hello",
            &style,
            5.0,
            false,
            TextAlign::Left,
        );
        assert_eq!(none.lines[0].text, "");
        assert_eq!(none.lines[0].width, 0.0);
    }

    #[test]
    fn ellipsized_layout_handles_non_finite_and_non_positive_widths() {
        let style = TextStyle::default();
        let mut rasterizer = FixedRasterizer::new();
        // Non-finite widths are unconstrained: text is returned intact with no ellipsis.
        for max_width in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let layout = layout_text_ellipsized(
                &mut rasterizer,
                "hello",
                &style,
                max_width,
                false,
                TextAlign::Left,
            );
            assert_eq!(layout.lines.len(), 1);
            assert_eq!(layout.lines[0].text, "hello");
            assert_eq!(layout.lines[0].width, 30.0);
            assert_eq!(layout.width, 30.0);
        }
        // Finite non-positive widths leave no room for any glyph, including the ellipsis.
        for max_width in [0.0, -10.0] {
            let layout = layout_text_ellipsized(
                &mut rasterizer,
                "hello",
                &style,
                max_width,
                false,
                TextAlign::Left,
            );
            assert_eq!(layout.lines.len(), 1);
            assert_eq!(layout.lines[0].text, "");
            assert_eq!(layout.lines[0].width, 0.0);
            assert_eq!(layout.width, 0.0);
        }
    }

    #[test]
    fn ellipsis_applies_per_explicit_line_and_handles_narrow_wrap() {
        let style = TextStyle::default();
        let mut rasterizer = FixedRasterizer::new();
        let multi = layout_text_ellipsized(
            &mut rasterizer,
            "abcdefgh\nok\n123456789",
            &style,
            24.0,
            false,
            TextAlign::Left,
        );
        let texts: Vec<&str> = multi.lines.iter().map(|line| line.text.as_str()).collect();
        // 24 px fits 4 glyphs: 3 characters + ellipsis.
        assert_eq!(texts, vec!["abc\u{2026}", "ok", "123\u{2026}"]);
        assert_eq!(multi.lines.len(), 3);

        // A single glyph (6 px) is wider than the 3 px budget: ellipsis cannot fit either.
        let narrow = layout_text_ellipsized(
            &mut rasterizer,
            "abcdef",
            &style,
            3.0,
            true,
            TextAlign::Left,
        );
        assert!(narrow.lines.iter().all(|line| line.text.is_empty()));
        assert_eq!(narrow.lines.len(), 6);
    }

    #[test]
    fn non_finite_widths_and_zero_metrics_fall_back_safely() {
        struct ZeroRasterizer;
        impl TextRasterizer for ZeroRasterizer {
            fn measure_line(&mut self, _text: &str, _style: &TextStyle) -> TextMetrics {
                TextMetrics::default()
            }
            fn rasterize_line(
                &mut self,
                _text: &str,
                _style: &TextStyle,
            ) -> Result<RasterizedText, TextError> {
                Err(TextError::new("unused"))
            }
        }
        let style = TextStyle::new("A", 10.0, 400, false);
        let mut zero = ZeroRasterizer;
        let layout = layout_text(
            &mut zero,
            "abc",
            &style,
            Some(f32::NAN),
            false,
            TextAlign::Center,
        );
        assert_eq!(layout.lines.len(), 1);
        assert_eq!(layout.line_height, 12.0);
        assert_eq!(layout.width, 0.0);
        assert_eq!(layout.lines[0].x, 0.0);

        let tiny = layout_text(
            &mut zero,
            "abc",
            &TextStyle::new("A", f32::NAN, 400, false),
            None,
            false,
            TextAlign::Left,
        );
        assert_eq!(tiny.line_height, 1.0);
        assert_eq!(tiny.height, 1.0);

        let mut rasterizer = FixedRasterizer::new();
        let negative = layout_text(
            &mut rasterizer,
            "abc",
            &style,
            Some(-10.0),
            true,
            TextAlign::Right,
        );
        assert_eq!(negative.width, 0.0);
        assert_eq!(negative.lines[0].x, 0.0);
    }
}

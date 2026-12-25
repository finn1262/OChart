//! Pure text layout: multiline splitting, greedy word wrap, ellipsis, alignment and
//! caret/selection geometry.
//!
//! Every byte index in this module (caret, hit-test and selection ranges) is a UTF-8 byte offset
//! into the original `text` passed to [`layout_text`] or [`layout_text_ellipsized`]. Indices that
//! fall inside a multi-byte character or past the end of the text are clamped to the nearest
//! preceding character boundary.

use crate::{TextAlign, TextMetrics, TextRasterizer, TextStyle};

/// Ellipsis appended to truncated lines.
pub const ELLIPSIS: &str = "\u{2026}";

/// One visual line produced by [`layout_text`] or [`layout_text_ellipsized`].
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutLine {
    /// Line text without the trailing newline. Ends with `…` when the line was ellipsized.
    pub text: String,
    /// Left edge of the line relative to the layout origin, after alignment.
    pub x: f32,
    /// Top edge of the line relative to the layout origin.
    pub y: f32,
    /// Advance width of `text` in physical pixels.
    pub width: f32,
    /// Line box height in physical pixels (equal to the layout line height).
    pub height: f32,
}

/// Source mapping for one visual line.
#[derive(Debug, Clone, PartialEq)]
struct LineSource {
    /// Byte offset in the original text where the line starts.
    source_start: usize,
    /// Byte offset just past the last original byte represented by this line (newline excluded).
    source_end: usize,
    /// Byte offset just past the last original byte visible on the line. Smaller than
    /// `source_end` only when the line was ellipsized.
    visible_end: usize,
}

/// Result of laying out text: positioned lines, overall size and caret/selection geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    /// Visual lines in top-to-bottom order. Always contains at least one line.
    pub lines: Vec<LayoutLine>,
    /// Tight content width: the maximum of `line.x + line.width` over all lines.
    pub width: f32,
    /// Total height: `lines.len() * line_height`.
    pub height: f32,
    /// Vertical distance between consecutive line tops in physical pixels.
    pub line_height: f32,
    /// Aggregate metrics: `width`/`height` match the layout bounds and `ascent`, `descent`,
    /// `line_height` come from single-line style metrics.
    pub metrics: TextMetrics,
    /// Length of the original text in bytes.
    text_len: usize,
    /// Parallel source mapping for `lines`.
    sources: Vec<LineSource>,
    /// Parallel caret x offsets (relative to the line left edge) for each character boundary of
    /// the visible line prefix. Always has at least one entry.
    carets: Vec<Vec<f32>>,
}

impl TextLayout {
    /// Returns the x coordinate (relative to the layout origin) of the caret placed at the given
    /// byte offset in the original text.
    ///
    /// An offset at a soft line break belongs to the start of the following line; an offset at a
    /// hard newline or at the end of the text belongs to the end of the preceding line.
    pub fn caret_x(&self, byte_index: usize) -> f32 {
        let (line_index, _) = self.locate_caret(byte_index);
        self.lines[line_index].x
            + self.carets[line_index][self.boundary_index(line_index, byte_index)]
    }

    /// Returns `(x, y)` of the caret at the given byte offset, where `x` is the caret x and `y`
    /// is the top edge of the caret's line.
    pub fn caret_position(&self, byte_index: usize) -> (f32, f32) {
        let (line_index, _) = self.locate_caret(byte_index);
        (
            self.lines[line_index].x
                + self.carets[line_index][self.boundary_index(line_index, byte_index)],
            self.lines[line_index].y,
        )
    }

    /// Returns the original-text byte offset of the caret boundary nearest to the point
    /// `(x, y)` in layout coordinates.
    ///
    /// Points above or below the layout clamp to the first or last line; points left or right of
    /// a line clamp to its first or last boundary. When two boundaries are equally near, the
    /// earlier one wins.
    pub fn hit_test(&self, x: f32, y: f32) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let last_line = self.lines.len() - 1;
        let line_index = if y.is_finite() && self.line_height > 0.0 {
            let raw = (y / self.line_height).floor();
            if raw <= 0.0 {
                0
            } else if raw >= last_line as f32 {
                last_line
            } else {
                raw as usize
            }
        } else {
            0
        };
        let line = &self.lines[line_index];
        let source = &self.sources[line_index];
        let carets = &self.carets[line_index];
        let target = if x.is_finite() { x - line.x } else { 0.0 };
        let mut best_boundary = 0usize;
        let mut best_distance = f32::INFINITY;
        for (boundary, caret) in carets.iter().enumerate() {
            let distance = (caret - target).abs();
            if distance < best_distance {
                best_distance = distance;
                best_boundary = boundary;
            }
        }
        let relative_byte = match line.text.char_indices().nth(best_boundary) {
            Some((offset, _)) => offset,
            None => visible_prefix_len(line, source),
        };
        source.source_start + relative_byte
    }

    /// Returns selection highlight rectangles `(x, y, width, height)` in layout coordinates for
    /// the byte range `start..end` of the original text.
    ///
    /// The range is normalised when `start > end`; zero-width and out-of-bounds ranges are
    /// clamped. One rectangle is produced per line that the selection covers with a positive
    /// width; newline characters do not produce a rectangle of their own.
    pub fn selection_rects(&self, start: usize, end: usize) -> Vec<(f32, f32, f32, f32)> {
        let (low, high) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let low = self.clamp_source_byte(low);
        let high = self.clamp_source_byte(high);
        if low >= high {
            return Vec::new();
        }
        let mut rects = Vec::new();
        for (line_index, line) in self.lines.iter().enumerate() {
            let source = &self.sources[line_index];
            let selection_start = low.max(source.source_start).min(source.visible_end);
            let selection_end = high
                .min(source.source_end)
                .min(source.visible_end)
                .max(source.source_start);
            if selection_end <= selection_start {
                continue;
            }
            let x1 = self.caret_in_line(line_index, selection_start);
            let x2 = self.caret_in_line(line_index, selection_end);
            if x2 > x1 {
                rects.push((line.x + x1, line.y, x2 - x1, line.height));
            }
        }
        rects
    }

    /// Returns the index of the line that owns a caret at `byte_index`.
    fn locate_caret(&self, byte_index: usize) -> (usize, usize) {
        let byte = byte_index.min(self.text_len);
        let mut line_index = 0usize;
        for (index, source) in self.sources.iter().enumerate() {
            if source.source_start <= byte {
                line_index = index;
            } else {
                break;
            }
        }
        (line_index, byte)
    }

    /// Caret boundary index (character boundary within the visible line prefix) for a byte offset
    /// in the original text that belongs to `line_index`.
    fn boundary_index(&self, line_index: usize, byte_index: usize) -> usize {
        let line = &self.lines[line_index];
        let source = &self.sources[line_index];
        let rel = clamp_to_visible_rel(line, source, byte_index);
        let boundary = line.text[..rel].chars().count();
        boundary.min(self.carets[line_index].len() - 1)
    }

    /// Caret x offset relative to the left edge of `line_index` for a byte offset in the original
    /// text that belongs to that line.
    fn caret_in_line(&self, line_index: usize, source_byte: usize) -> f32 {
        self.carets[line_index][self.boundary_index(line_index, source_byte)]
    }

    /// Clamps an original-text byte offset to a character boundary visible in the layout.
    fn clamp_source_byte(&self, byte_index: usize) -> usize {
        let byte = byte_index.min(self.text_len);
        let mut line_index = 0usize;
        for (index, source) in self.sources.iter().enumerate() {
            if source.source_start <= byte {
                line_index = index;
            } else {
                break;
            }
        }
        let source = &self.sources[line_index];
        let rel = clamp_to_visible_rel(&self.lines[line_index], source, byte);
        source.source_start + rel
    }
}

/// Byte length of the visible prefix of a line (excludes the synthesized ellipsis).
fn visible_prefix_len(line: &LayoutLine, source: &LineSource) -> usize {
    line.text
        .len()
        .min(source.visible_end - source.source_start)
}

/// Clamps `byte_index` into the line's visible prefix and snaps it down to a character boundary
/// of the displayed line text. Returns a byte offset relative to the line's `source_start`.
fn clamp_to_visible_rel(line: &LayoutLine, source: &LineSource, byte_index: usize) -> usize {
    let rel = byte_index
        .saturating_sub(source.source_start)
        .min(source.visible_end.saturating_sub(source.source_start))
        .min(line.text.len());
    floor_char_boundary(&line.text, rel)
}

/// Largest character boundary of `text` that is less than or equal to `index`.
fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Sanitises a backend width so layout math never propagates NaN or negative widths.
fn safe_width(width: f32) -> f32 {
    if width.is_finite() && width > 0.0 {
        width
    } else {
        0.0
    }
}

/// Lays out text with the given alignment, optional word wrap and optional ellipsis.
///
/// * `\n` always starts a new line; `\r` is treated as an ordinary character.
/// * When `wrap` is true and `max_width` is a finite positive width, paragraphs are wrapped
///   greedily at spaces (spaces stay at the end of the line they belong to); words wider than
///   `max_width` are hard-broken at character boundaries, and every line holds at least one
///   character.
/// * `max_width` is the alignment extent when provided: left, center and right alignment place
///   lines inside `0..max_width`. Without it, lines align inside the widest line.
/// * `ellipsis` truncates lines that are wider than `max_width`, appending `…`. With `wrap`
///   enabled this only affects lines that cannot fit even one character; without `wrap` it
///   trims overflowing single lines. Caret hit-testing clamps positions past the visible prefix
///   to the prefix end.
///
/// See [`layout_text`] and [`layout_text_ellipsized`] for the public entry points.
fn build_layout(
    rasterizer: &mut dyn TextRasterizer,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
    wrap: bool,
    align: TextAlign,
    ellipsis: bool,
) -> TextLayout {
    let constraint = max_width.filter(|width| width.is_finite() && *width > 0.0);
    let base = rasterizer.measure_line("", style);
    let line_height = if base.line_height.is_finite() && base.line_height > 0.0 {
        base.line_height
    } else if base.height.is_finite() && base.height > 0.0 {
        base.height
    } else {
        1.0
    };

    let mut context = LayoutContext {
        rasterizer,
        style,
        text,
        ellipsis,
    };
    let mut raw_lines: Vec<RawLine> = Vec::new();
    let mut paragraph_start = 0usize;
    loop {
        let paragraph_end = match text[paragraph_start..].find('\n') {
            Some(offset) => paragraph_start + offset,
            None => text.len(),
        };
        if paragraph_start == paragraph_end {
            raw_lines.push(context.build_raw_line(paragraph_start, paragraph_end, constraint));
        } else if wrap && let Some(wrap_width) = constraint {
            context.wrap_paragraph(paragraph_start, paragraph_end, wrap_width, &mut raw_lines);
        } else {
            raw_lines.push(context.build_raw_line(paragraph_start, paragraph_end, constraint));
        }
        if paragraph_end >= text.len() {
            break;
        }
        paragraph_start = paragraph_end + 1;
    }
    if raw_lines.is_empty() {
        raw_lines.push(context.build_raw_line(0, 0, constraint));
    }

    let widest = raw_lines
        .iter()
        .map(|line| line.width)
        .fold(0.0f32, f32::max);
    let extent = constraint.unwrap_or(widest);
    let factor = align.factor();

    let count = raw_lines.len();
    let mut lines = Vec::with_capacity(count);
    let mut sources = Vec::with_capacity(count);
    let mut carets = Vec::with_capacity(count);
    let mut content_width = 0.0f32;
    for (index, raw) in raw_lines.into_iter().enumerate() {
        let offset = ((extent - raw.width) * factor).max(0.0);
        let y = (index as f32) * line_height;
        content_width = content_width.max(offset + raw.width);
        lines.push(LayoutLine {
            text: raw.text,
            x: offset,
            y,
            width: raw.width,
            height: line_height,
        });
        sources.push(LineSource {
            source_start: raw.source_start,
            source_end: raw.source_end,
            visible_end: raw.visible_end,
        });
        carets.push(raw.carets);
    }
    let height = (count as f32) * line_height;
    let finite_or_zero = |value: f32| if value.is_finite() { value } else { 0.0 };
    let metrics = TextMetrics {
        width: content_width,
        height,
        ascent: finite_or_zero(base.ascent),
        descent: finite_or_zero(base.descent),
        line_height,
    };
    TextLayout {
        lines,
        width: content_width,
        height,
        line_height,
        metrics,
        text_len: text.len(),
        sources,
        carets,
    }
}

/// Lays out text with newlines, optional greedy word wrap and horizontal alignment, without
/// ellipsis.
///
/// `max_width` bounds wrapping when `wrap` is true and acts as the alignment extent otherwise.
/// Non-finite or non-positive widths are ignored. The returned layout always has at least one
/// line; an empty string yields one empty line whose height is the style's line height.
pub fn layout_text(
    rasterizer: &mut dyn TextRasterizer,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
    wrap: bool,
    align: TextAlign,
) -> TextLayout {
    build_layout(rasterizer, text, style, max_width, wrap, align, false)
}

/// Lays out text like [`layout_text`] and optionally truncates overflowing lines with an ellipsis.
///
/// When `ellipsis` is true, every visual line wider than `max_width` is trimmed to the longest
/// character prefix such that `prefix + "…"` fits `max_width` (or just `…` when even that does not
/// fit). Without a finite positive `max_width` the flag has no effect.
pub fn layout_text_ellipsized(
    rasterizer: &mut dyn TextRasterizer,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
    wrap: bool,
    align: TextAlign,
    ellipsis: bool,
) -> TextLayout {
    build_layout(rasterizer, text, style, max_width, wrap, align, ellipsis)
}

/// One visual line before alignment and vertical placement.
struct RawLine {
    text: String,
    width: f32,
    source_start: usize,
    source_end: usize,
    visible_end: usize,
    carets: Vec<f32>,
}

/// Shared state for building raw lines: rasterizer, style, source text and ellipsis flag.
struct LayoutContext<'a> {
    rasterizer: &'a mut dyn TextRasterizer,
    style: &'a TextStyle,
    text: &'a str,
    ellipsis: bool,
}

impl LayoutContext<'_> {
    /// Measures the caret x offsets for each character boundary of `visible` and returns them
    /// along with the advance width of the whole string.
    fn prefix_carets(&mut self, visible: &str) -> (Vec<f32>, f32) {
        let style = self.style;
        let mut carets = Vec::with_capacity(visible.chars().count() + 1);
        carets.push(0.0f32);
        let mut width = 0.0f32;
        for (offset, character) in visible.char_indices() {
            let boundary = offset + character.len_utf8();
            width = safe_width(
                self.rasterizer
                    .measure_line(&visible[..boundary], style)
                    .width,
            );
            carets.push(width);
        }
        (carets, width)
    }

    /// Builds one raw line from the source range `source_start..source_end`, applying ellipsis
    /// truncation when requested and the line does not fit `constraint`.
    fn build_raw_line(
        &mut self,
        source_start: usize,
        source_end: usize,
        constraint: Option<f32>,
    ) -> RawLine {
        let text = self.text;
        let slice = &text[source_start..source_end];
        if self.ellipsis
            && let Some(max_width) = constraint
        {
            let total = safe_width(self.rasterizer.measure_line(slice, self.style).width);
            if total > max_width {
                let (keep_bytes, display) = self.ellipsize(slice, max_width);
                let visible_end = source_start + keep_bytes;
                let (carets, _) = self.prefix_carets(&slice[..keep_bytes]);
                let width = safe_width(self.rasterizer.measure_line(&display, self.style).width);
                return RawLine {
                    text: display,
                    width,
                    source_start,
                    source_end,
                    visible_end,
                    carets,
                };
            }
        }
        let (carets, width) = self.prefix_carets(slice);
        RawLine {
            text: slice.to_owned(),
            width,
            source_start,
            source_end,
            visible_end: source_end,
            carets,
        }
    }

    /// Returns the byte length of the longest prefix of `slice` that fits `max_width` when
    /// followed by an ellipsis, plus the display string `prefix + "…"`.
    fn ellipsize(&mut self, slice: &str, max_width: f32) -> (usize, String) {
        let style = self.style;
        let boundaries: Vec<usize> = slice
            .char_indices()
            .map(|(offset, _)| offset)
            .chain(std::iter::once(slice.len()))
            .collect();
        let last_char_count = boundaries.len() - 1;
        let mut candidate = String::with_capacity(slice.len() + ELLIPSIS.len());
        let mut fits = |rasterizer: &mut dyn TextRasterizer, kept_chars: usize| -> bool {
            candidate.clear();
            candidate.push_str(&slice[..boundaries[kept_chars]]);
            candidate.push_str(ELLIPSIS);
            safe_width(rasterizer.measure_line(&candidate, style).width) <= max_width
        };
        let mut best = 0usize;
        let mut low = 0usize;
        let mut high = last_char_count;
        while low <= high {
            let middle = low + (high - low) / 2;
            if fits(&mut *self.rasterizer, middle) {
                best = middle;
                low = middle + 1;
            } else if middle == 0 {
                break;
            } else {
                high = middle - 1;
            }
        }
        let keep_bytes = boundaries[best];
        let mut display = String::with_capacity(keep_bytes + ELLIPSIS.len());
        display.push_str(&slice[..keep_bytes]);
        display.push_str(ELLIPSIS);
        (keep_bytes, display)
    }

    /// Greedily wraps one paragraph (`text[paragraph_start..paragraph_end]`) into raw lines.
    fn wrap_paragraph(
        &mut self,
        paragraph_start: usize,
        paragraph_end: usize,
        max_width: f32,
        out: &mut Vec<RawLine>,
    ) {
        let style = self.style;
        let text = self.text;
        let slice = &text[paragraph_start..paragraph_end];
        let len = slice.len();
        let mut cursor = 0usize;
        while cursor < len {
            let mut last_space_break: Option<usize> = None;
            let mut furthest_fit_end = cursor;
            let mut overflow: Option<usize> = None;
            for (rel, character) in slice[cursor..].char_indices() {
                let absolute_rel = cursor + rel;
                let end_rel = absolute_rel + character.len_utf8();
                let width = safe_width(
                    self.rasterizer
                        .measure_line(&slice[cursor..end_rel], style)
                        .width,
                );
                if width > max_width {
                    overflow = Some(absolute_rel);
                    break;
                }
                furthest_fit_end = end_rel;
                if character == ' ' {
                    last_space_break = Some(end_rel);
                }
            }
            let line_end = match overflow {
                None => len,
                Some(overflow_at) => {
                    if let Some(break_at) = last_space_break {
                        break_at
                    } else if furthest_fit_end > cursor {
                        furthest_fit_end
                    } else {
                        // A single character wider than max_width still gets its own line.
                        let char_len = slice[overflow_at..]
                            .chars()
                            .next()
                            .map_or(len - overflow_at, char::len_utf8);
                        overflow_at + char_len
                    }
                }
            };
            out.push(self.build_raw_line(
                paragraph_start + cursor,
                paragraph_start + line_end,
                Some(max_width),
            ));
            cursor = line_end;
        }
    }
}

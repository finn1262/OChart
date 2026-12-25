//! Shared text measurement and layout helpers used by the builder, router and painter.
//!
//! All helpers take logical font tokens and the current DPI / text scale, build the physical
//! [`ochart_text::TextStyle`], run [`ochart_text::layout_text`] (own layout with wrapping,
//! ellipsis and caret geometry) and convert results back to logical pixels.

use ochart_text::{TextAlign, TextLayout, TextRasterizer, TextStyle, layout_text_ellipsized};

use crate::theme::{Theme, TypeToken};

/// Physical text style for `token`.
pub(crate) fn style_for(theme: &Theme, token: TypeToken, dpi: f32, text_scale: f32) -> TextStyle {
    theme.text_style(token, safe_scale(dpi), safe_scale(text_scale))
}

/// Logical `(width, line_height)` of a single line.
pub(crate) fn measure_line(
    theme: &Theme,
    token: TypeToken,
    dpi: f32,
    text_scale: f32,
    text: &str,
    rasterizer: &mut dyn TextRasterizer,
) -> (f32, f32) {
    let dpi = safe_scale(dpi);
    let style = style_for(theme, token, dpi, text_scale);
    let metrics = rasterizer.measure_line(text, &style);
    (
        (metrics.width / dpi).max(0.0),
        (metrics.line_height.max(metrics.height).max(1.0)) / dpi,
    )
}

/// Lays out a text block at `width` logical pixels; the returned layout is in physical pixels
/// (divide by `dpi` for logical coordinates).
pub(crate) fn layout_block(
    theme: &Theme,
    token: TypeToken,
    dpi: f32,
    text_scale: f32,
    text: &str,
    width: f32,
    wrap: bool,
    ellipsis: bool,
    align: TextAlign,
    rasterizer: &mut dyn TextRasterizer,
) -> TextLayout {
    let dpi = safe_scale(dpi);
    let style = style_for(theme, token, dpi, text_scale);
    let max_width = Some((width.max(0.0)) * dpi);
    layout_text_ellipsized(rasterizer, text, &style, max_width, wrap, align, ellipsis)
}

/// Logical block height for wrapped/ellipsized text at `width`.
pub(crate) fn block_height(
    theme: &Theme,
    token: TypeToken,
    dpi: f32,
    text_scale: f32,
    text: &str,
    width: f32,
    wrap: bool,
    ellipsis: bool,
    rasterizer: &mut dyn TextRasterizer,
) -> f32 {
    let dpi = safe_scale(dpi);
    let layout = layout_block(
        theme,
        token,
        dpi,
        text_scale,
        text,
        width,
        wrap,
        ellipsis,
        TextAlign::Left,
        rasterizer,
    );
    let height = layout.height / dpi;
    if height > 0.0 {
        height
    } else {
        theme.line_height(token, safe_scale(text_scale))
    }
}

/// Single-line layout of `text` (no wrapping, unconstrained) used for caret and hit-test
/// geometry of text inputs.
pub(crate) fn layout_single_line(
    theme: &Theme,
    token: TypeToken,
    dpi: f32,
    text_scale: f32,
    text: &str,
    rasterizer: &mut dyn TextRasterizer,
) -> TextLayout {
    let style = style_for(theme, token, dpi, text_scale);
    crate::text_util::layout_unbounded(rasterizer, text, &style)
}

fn layout_unbounded(
    rasterizer: &mut dyn TextRasterizer,
    text: &str,
    style: &TextStyle,
) -> TextLayout {
    // `layout_text_ellipsized` with no width bound behaves like `layout_text(..., None, false)`.
    layout_text_ellipsized(rasterizer, text, style, None, false, TextAlign::Left, false)
}

/// Caret x in logical pixels relative to the text origin for a single-line buffer.
pub(crate) fn caret_x_logical(
    theme: &Theme,
    token: TypeToken,
    dpi: f32,
    text_scale: f32,
    text: &str,
    byte_index: usize,
    rasterizer: &mut dyn TextRasterizer,
) -> f32 {
    let dpi = safe_scale(dpi);
    let layout = layout_single_line(theme, token, dpi, text_scale, text, rasterizer);
    layout.caret_x(byte_index) / dpi
}

/// Byte index nearest to a logical x offset (relative to the text origin).
pub(crate) fn hit_index_logical(
    theme: &Theme,
    token: TypeToken,
    dpi: f32,
    text_scale: f32,
    text: &str,
    x: f32,
    rasterizer: &mut dyn TextRasterizer,
) -> usize {
    let dpi = safe_scale(dpi);
    let layout = layout_single_line(theme, token, dpi, text_scale, text, rasterizer);
    layout.hit_test(x * dpi, 0.0)
}

fn safe_scale(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

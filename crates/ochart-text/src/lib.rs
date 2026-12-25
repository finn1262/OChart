//! OChart text contracts, own text layout and the deterministic bitmap rasterizer.
//!
//! This crate is pure: it performs no OS, GPU or UI calls. Backends implement
//! [`TextRasterizer`]; [`layout_text`] and [`layout_text_ellipsized`] build on that contract for
//! newlines, greedy word wrap, ellipsis, alignment and caret/selection geometry. The bundled
//! [`BitmapTextRasterizer`] renders a readable 5x7 pixel font scaled by `size_px` and is used by
//! CPU tests and headless rendering; the DirectWrite backend lives in `ochart-text-directwrite`.

#![forbid(unsafe_code)]

mod bitmap;
mod layout;
mod types;

pub use bitmap::BitmapTextRasterizer;
pub use layout::{ELLIPSIS, LayoutLine, TextLayout, layout_text, layout_text_ellipsized};
pub use types::{
    MONO_FONT_FAMILY, RasterizedText, TextAlign, TextError, TextMetrics, TextRasterizer, TextStyle,
    UI_FONT_FAMILY, WEIGHT_REGULAR,
};

#[cfg(test)]
mod tests;

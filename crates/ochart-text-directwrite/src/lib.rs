//! OChart DirectWrite text backend.
//!
//! [`DirectWriteRasterizer`] implements the `ochart-text` [`TextRasterizer`] contract with
//! DirectWrite font faces at physical pixel sizes and returns grayscale coverage bitmaps for the
//! renderer's glyph atlas. [`LabelRenderer`], [`TextCanvas`] and [`TextLabel`] keep the M0 spike A
//! BGRA label-strip API compiling. All DirectWrite calls stay inside this backend crate.

mod engine;
mod labels;
mod rasterizer;

#[cfg(test)]
mod tests;

pub use labels::{LabelRenderer, TextCanvas, TextLabel};
pub use ochart_text::{
    RasterizedText, TextAlign, TextError, TextMetrics, TextRasterizer, TextStyle,
};
pub use rasterizer::DirectWriteRasterizer;

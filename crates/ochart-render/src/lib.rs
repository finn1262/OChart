//! OChart display-list vocabulary, tessellating interpreter, CPU reference rasterizer and PNG
//! encoder.
//!
//! The pipeline has four stages:
//!
//! 1. The chart engine, UI toolkit or app fills a [`DisplayList`] with backend-independent
//!    [`DisplayItem`]s in physical pixel coordinates.
//! 2. [`Renderer::build_frame`] tessellates shapes, lays out and rasterizes text through a
//!    [`TextRasterizer`] (caching glyph bitmaps as alpha-mask textures), applies the clip stack
//!    as per-batch scissor rectangles and returns an [`ochart_gfx::DrawFrame`].
//! 3. A GPU backend ([`ochart_gfx_d3d11`]) or the CPU reference [`rasterize`] consumes the
//!    frame. Both share straight-alpha blending, alpha-mask texture tinting and pixel-space
//!    geometry.
//! 4. [`RgbaImage`] wraps CPU output and encodes it with the std-only [`encode_png`] encoder
//!    for goldens and snapshots.
//!
//! Text vocabulary lives in [`text`] so this crate stays independent of `ochart-text` while the
//! two crates are built in parallel; `docs/renderer.md` describes how to bridge them.

#![forbid(unsafe_code)]

pub mod color;
pub mod display_list;
pub mod geometry;
mod interpreter;
mod png;
mod raster;
mod tessellate;
pub mod text;

pub use color::Color;
pub use display_list::{Border, DisplayItem, DisplayList, Stroke};
pub use geometry::{Point, Rect};
pub use interpreter::{DEFAULT_TEXT_CACHE_CAPACITY, Renderer};
pub use png::encode_png;
pub use raster::{RgbaImage, rasterize};
pub use text::{
    LayoutLine, RasterizedText, TextAlign, TextError, TextLayout, TextMetrics, TextRasterizer,
    TextStyle, layout_text, layout_text_ellipsized,
};

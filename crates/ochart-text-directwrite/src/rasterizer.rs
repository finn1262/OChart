//! DirectWrite implementation of the `ochart-text` rasterizer contract.
//!
//! `DirectWriteRasterizer` lays out nothing itself: it measures and rasterizes single lines with
//! DirectWrite font faces at physical pixel sizes (`pixels_per_dip = 1.0`), returning grayscale
//! coverage bitmaps. Text is drawn white on black with grayscale antialiasing into a reusable
//! GDI bitmap render target owned by DirectWrite; the red/green/blue channels then equal the
//! glyph coverage. Font faces and per-character glyph metrics are cached across calls.

use std::collections::HashMap;
use std::sync::Arc;

use ochart_text::{RasterizedText, TextError, TextMetrics, TextRasterizer, TextStyle};

use crate::engine::{DWriteEngine, FaceInfo, FontKey, invalid_argument};

/// Default weight used when rasterizing styles.
const MAX_RASTER_CHARS: usize = 200_000;
/// Largest bitmap side accepted for one rasterized line.
const MAX_RASTER_DIMENSION: u64 = 16_384;
/// Largest number of pixels accepted for one rasterized line bitmap.
const MAX_RASTER_PIXELS: u64 = 32_000_000;
/// Maximum padding added around a line for italics, overhang and antialiasing fringes.
const MAX_PADDING: u32 = 512;

/// Resolved font face, glyph indices and design-unit advance widths for one line.
type PreparedRun = (Arc<FaceInfo>, Vec<u16>, Vec<u32>);

/// Cached glyph index and advance width for one character in one face.
#[derive(Debug, Clone, Copy)]
struct CachedGlyph {
    index: u16,
    advance_design: u32,
}

/// DirectWrite-backed rasterizer implementing [`TextRasterizer`] in physical pixels.
///
/// Sizes in [`TextStyle::size_px`] are physical pixels because the render target density is
/// fixed at 1.0 pixel per DIP. Callers scale logical sizes by the monitor DPI before styling
/// text, which keeps glyphs crisp at 100%, 125%, 150% and 200% scaling.
pub struct DirectWriteRasterizer {
    engine: DWriteEngine,
    glyph_cache: HashMap<(FontKey, char), CachedGlyph>,
}

impl DirectWriteRasterizer {
    /// Creates a DirectWrite rasterizer at 1.0 pixel per DIP.
    ///
    /// # Errors
    ///
    /// Returns [`TextError::Backend`] if DirectWrite cannot be initialised.
    pub fn new() -> Result<Self, TextError> {
        Ok(Self {
            engine: DWriteEngine::new(1.0)?,
            glyph_cache: HashMap::new(),
        })
    }

    /// Pixel density of the rasterizer (always 1.0: style sizes are physical pixels).
    pub fn pixels_per_dip(&self) -> f32 {
        self.engine.pixels_per_dip()
    }

    /// Resolves the font for `style` and returns its glyph indices and design-unit advances.
    ///
    /// Glyph lookups are cached per `(family, weight, italic, character)` so repeated labels
    /// only pay for advance scaling.
    fn prepare(&mut self, text: &str, style: &TextStyle) -> Result<PreparedRun, TextError> {
        if !style.size_px.is_finite() || style.size_px <= 0.0 {
            return Err(invalid_argument("font size must be finite and positive"));
        }
        let char_count = text.chars().count();
        if char_count > MAX_RASTER_CHARS {
            return Err(invalid_argument("text is too long to rasterize"));
        }
        let key = FontKey {
            family: style.family.clone(),
            weight: style.weight,
            italic: style.italic,
        };
        let face = self.engine.font(&key)?;
        let mut glyphs = Vec::with_capacity(char_count);
        let mut design_advances = Vec::with_capacity(char_count);
        for character in text.chars() {
            let cache_key = (key.clone(), character);
            let cached = match self.glyph_cache.get(&cache_key) {
                Some(cached) => *cached,
                None => {
                    let mut buffer = [0u8; 4];
                    let single = character.encode_utf8(&mut buffer);
                    let data = self.engine.glyph_data(&face, single)?;
                    let glyph = CachedGlyph {
                        index: data.glyphs.first().copied().unwrap_or(0),
                        advance_design: data.design_advances.first().copied().unwrap_or(0),
                    };
                    self.glyph_cache.insert(cache_key, glyph);
                    glyph
                }
            };
            glyphs.push(cached.index);
            design_advances.push(cached.advance_design);
        }
        Ok((face, glyphs, design_advances))
    }

    /// Computes line metrics for a prepared run.
    fn line_metrics(face: &FaceInfo, width: f32, em_size: f32) -> TextMetrics {
        let (ascent, descent, line_height) = face.vertical_metrics(em_size);
        TextMetrics {
            width,
            height: line_height,
            ascent,
            descent,
            line_height,
        }
    }
}

impl TextRasterizer for DirectWriteRasterizer {
    /// Measures a single line. Invalid styles and unknown families measure as zero.
    fn measure_line(&mut self, text: &str, style: &TextStyle) -> TextMetrics {
        let Ok((face, _glyphs, design_advances)) = self.prepare(text, style) else {
            return TextMetrics::default();
        };
        let (_advances, width) = face.scale_advances(&design_advances, style.size_px);
        Self::line_metrics(&face, width, style.size_px)
    }

    /// Rasterizes a single line into grayscale coverage with padding for glyph overhang.
    fn rasterize_line(
        &mut self,
        text: &str,
        style: &TextStyle,
    ) -> Result<RasterizedText, TextError> {
        let (face, glyphs, design_advances) = self.prepare(text, style)?;
        let (advances, width) = face.scale_advances(&design_advances, style.size_px);
        let (ascent, _descent, line_height) = face.vertical_metrics(style.size_px);
        if glyphs.is_empty() {
            return Ok(RasterizedText {
                baseline_y: ascent,
                ..RasterizedText::default()
            });
        }
        // NaN or non-positive metrics are backend faults; infinite widths/heights can only come
        // from an oversized finite style size overflowing float math and are reported as oversized
        // below.
        if width.is_nan() || width < 0.0 || line_height.is_nan() || line_height <= 0.0 {
            return Err(TextError::Backend(
                "font produced invalid metrics".to_owned(),
            ));
        }
        let padding = ((style.size_px * 0.5).ceil() as u32).clamp(2, MAX_PADDING);
        // Reject oversized lines in floating point *before* casting to integers: `ceil() as u64`
        // saturates at `u64::MAX` for finite sizes above ~1.8e19, and adding the padding would
        // then overflow in debug or wrap around in release. `style.size_px` may be any finite
        // positive value, so the limit has to be enforced here.
        let max_content = (MAX_RASTER_DIMENSION - 2 * u64::from(padding)) as f32;
        let content_width_f = width.ceil();
        let content_height_f = line_height.ceil();
        if !content_width_f.is_finite()
            || !content_height_f.is_finite()
            || content_width_f > max_content
            || content_height_f > max_content
        {
            return Err(invalid_argument(
                "rasterized line would exceed the bitmap size limit",
            ));
        }
        let content_width = content_width_f as u64;
        let content_height = content_height_f as u64;
        let bitmap_width = content_width.saturating_add(2 * u64::from(padding));
        let bitmap_height = content_height.saturating_add(2 * u64::from(padding));
        if bitmap_width > MAX_RASTER_DIMENSION
            || bitmap_height > MAX_RASTER_DIMENSION
            || bitmap_width.saturating_mul(bitmap_height) > MAX_RASTER_PIXELS
        {
            return Err(invalid_argument(
                "rasterized line would exceed the bitmap size limit",
            ));
        }
        let bitmap_width = bitmap_width as u32;
        let bitmap_height = bitmap_height as u32;
        self.engine.ensure_target(bitmap_width, bitmap_height)?;
        self.engine.fill_background(0x0000_0000)?;
        let pad = padding as f32;
        self.engine.draw_glyph_run(
            &face.face,
            style.size_px,
            pad,
            pad + ascent,
            &glyphs,
            &advances,
            0x00FF_FFFF,
        )?;
        let mut alpha = vec![0u8; (bitmap_width as usize) * (bitmap_height as usize)];
        self.engine
            .read_coverage(bitmap_width, bitmap_height, &mut alpha)?;
        Ok(RasterizedText {
            width: bitmap_width,
            height: bitmap_height,
            offset_x: -(padding as i32),
            offset_y: -(padding as i32),
            baseline_y: pad + ascent,
            alpha,
        })
    }
}

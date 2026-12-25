//! Deterministic built-in bitmap rasterizer for CPU tests, headless rendering and bootstrapping.
//!
//! The font is a classic 5x7 pixel font stored as five column bytes per printable ASCII
//! character (bit 0 is the top row). Glyphs are scaled by an integer factor derived from the
//! requested pixel size, so every pixel of the bitmap is crisp and reproducible on every machine.

use crate::{RasterizedText, TextError, TextMetrics, TextRasterizer, TextStyle};

/// Glyph width in font pixels.
const GLYPH_WIDTH: u32 = 5;
/// Glyph height in font pixels.
const GLYPH_HEIGHT: u32 = 7;
/// Advance width in font pixels (glyph plus one column of spacing).
const ADVANCE_WIDTH: u32 = 6;
/// Line box height in font pixels (glyph rows plus one row of leading below the baseline).
const CELL_HEIGHT: u32 = 8;
/// Pixel size that maps to scale 1.
const BASE_SIZE_PX: f32 = 8.0;
/// Largest supported integer scale factor.
const MAX_SCALE: u32 = 64;
/// Largest bitmap (in pixels) the rasterizer will allocate for a single line.
const MAX_BITMAP_PIXELS: u64 = 64_000_000;
/// Largest number of characters accepted for a single rasterized line.
const MAX_RASTER_CHARS: usize = 1_000_000;

const FALLBACK_GLYPH: [u8; 5] = [0x7F, 0x41, 0x41, 0x41, 0x7F];
const ELLIPSIS_GLYPH: [u8; 5] = [0x40, 0x00, 0x40, 0x00, 0x40];

/// 5x7 glyphs for ASCII 0x20..=0x7E. Each entry holds five column bytes, bit 0 = top row.
const FONT_5X7: [[u8; 5]; 95] = [
    [0x00, 0x00, 0x00, 0x00, 0x00], // ' '
    [0x00, 0x00, 0x5F, 0x00, 0x00], // '!'
    [0x00, 0x07, 0x00, 0x07, 0x00], // '"'
    [0x14, 0x7F, 0x14, 0x7F, 0x14], // '#'
    [0x24, 0x2A, 0x7F, 0x2A, 0x12], // '$'
    [0x23, 0x13, 0x08, 0x64, 0x62], // '%'
    [0x36, 0x49, 0x55, 0x22, 0x50], // '&'
    [0x00, 0x05, 0x03, 0x00, 0x00], // '\''
    [0x00, 0x1C, 0x22, 0x41, 0x00], // '('
    [0x00, 0x41, 0x22, 0x1C, 0x00], // ')'
    [0x14, 0x08, 0x3E, 0x08, 0x14], // '*'
    [0x08, 0x08, 0x3E, 0x08, 0x08], // '+'
    [0x00, 0x50, 0x30, 0x00, 0x00], // ','
    [0x08, 0x08, 0x08, 0x08, 0x08], // '-'
    [0x00, 0x60, 0x60, 0x00, 0x00], // '.'
    [0x20, 0x10, 0x08, 0x04, 0x02], // '/'
    [0x3E, 0x51, 0x49, 0x45, 0x3E], // '0'
    [0x00, 0x42, 0x7F, 0x40, 0x00], // '1'
    [0x42, 0x61, 0x51, 0x49, 0x46], // '2'
    [0x21, 0x41, 0x45, 0x4B, 0x31], // '3'
    [0x18, 0x14, 0x12, 0x7F, 0x10], // '4'
    [0x27, 0x45, 0x45, 0x45, 0x39], // '5'
    [0x3C, 0x4A, 0x49, 0x49, 0x30], // '6'
    [0x01, 0x71, 0x09, 0x05, 0x03], // '7'
    [0x36, 0x49, 0x49, 0x49, 0x36], // '8'
    [0x06, 0x49, 0x49, 0x29, 0x1E], // '9'
    [0x00, 0x36, 0x36, 0x00, 0x00], // ':'
    [0x00, 0x56, 0x36, 0x00, 0x00], // ';'
    [0x08, 0x14, 0x22, 0x41, 0x00], // '<'
    [0x14, 0x14, 0x14, 0x14, 0x14], // '='
    [0x00, 0x41, 0x22, 0x14, 0x08], // '>'
    [0x02, 0x01, 0x51, 0x09, 0x06], // '?'
    [0x32, 0x49, 0x79, 0x41, 0x3E], // '@'
    [0x7E, 0x11, 0x11, 0x11, 0x7E], // 'A'
    [0x7F, 0x49, 0x49, 0x49, 0x36], // 'B'
    [0x3E, 0x41, 0x41, 0x41, 0x22], // 'C'
    [0x7F, 0x41, 0x41, 0x22, 0x1C], // 'D'
    [0x7F, 0x49, 0x49, 0x49, 0x41], // 'E'
    [0x7F, 0x09, 0x09, 0x09, 0x01], // 'F'
    [0x3E, 0x41, 0x49, 0x49, 0x7A], // 'G'
    [0x7F, 0x08, 0x08, 0x08, 0x7F], // 'H'
    [0x00, 0x41, 0x7F, 0x41, 0x00], // 'I'
    [0x20, 0x40, 0x41, 0x3F, 0x01], // 'J'
    [0x7F, 0x08, 0x14, 0x22, 0x41], // 'K'
    [0x7F, 0x40, 0x40, 0x40, 0x40], // 'L'
    [0x7F, 0x02, 0x0C, 0x02, 0x7F], // 'M'
    [0x7F, 0x04, 0x08, 0x10, 0x7F], // 'N'
    [0x3E, 0x41, 0x41, 0x41, 0x3E], // 'O'
    [0x7F, 0x09, 0x09, 0x09, 0x06], // 'P'
    [0x3E, 0x41, 0x51, 0x21, 0x5E], // 'Q'
    [0x7F, 0x09, 0x19, 0x29, 0x46], // 'R'
    [0x46, 0x49, 0x49, 0x49, 0x31], // 'S'
    [0x01, 0x01, 0x7F, 0x01, 0x01], // 'T'
    [0x3F, 0x40, 0x40, 0x40, 0x3F], // 'U'
    [0x1F, 0x20, 0x40, 0x20, 0x1F], // 'V'
    [0x3F, 0x40, 0x38, 0x40, 0x3F], // 'W'
    [0x63, 0x14, 0x08, 0x14, 0x63], // 'X'
    [0x07, 0x08, 0x70, 0x08, 0x07], // 'Y'
    [0x61, 0x51, 0x49, 0x45, 0x43], // 'Z'
    [0x00, 0x7F, 0x41, 0x41, 0x00], // '['
    [0x02, 0x04, 0x08, 0x10, 0x20], // '\\'
    [0x00, 0x41, 0x41, 0x7F, 0x00], // ']'
    [0x04, 0x02, 0x01, 0x02, 0x04], // '^'
    [0x40, 0x40, 0x40, 0x40, 0x40], // '_'
    [0x00, 0x01, 0x02, 0x04, 0x00], // '`'
    [0x20, 0x54, 0x54, 0x54, 0x78], // 'a'
    [0x7F, 0x48, 0x44, 0x44, 0x38], // 'b'
    [0x38, 0x44, 0x44, 0x44, 0x20], // 'c'
    [0x38, 0x44, 0x44, 0x48, 0x7F], // 'd'
    [0x38, 0x54, 0x54, 0x54, 0x18], // 'e'
    [0x08, 0x7E, 0x09, 0x01, 0x02], // 'f'
    [0x0C, 0x52, 0x52, 0x52, 0x3E], // 'g'
    [0x7F, 0x08, 0x04, 0x04, 0x78], // 'h'
    [0x00, 0x44, 0x7D, 0x40, 0x00], // 'i'
    [0x20, 0x40, 0x44, 0x3D, 0x00], // 'j'
    [0x7F, 0x10, 0x28, 0x44, 0x00], // 'k'
    [0x00, 0x41, 0x7F, 0x40, 0x00], // 'l'
    [0x7C, 0x04, 0x18, 0x04, 0x78], // 'm'
    [0x7C, 0x08, 0x04, 0x04, 0x78], // 'n'
    [0x38, 0x44, 0x44, 0x44, 0x38], // 'o'
    [0x7C, 0x14, 0x14, 0x14, 0x08], // 'p'
    [0x08, 0x14, 0x14, 0x18, 0x7C], // 'q'
    [0x7C, 0x08, 0x04, 0x04, 0x08], // 'r'
    [0x48, 0x54, 0x54, 0x54, 0x20], // 's'
    [0x04, 0x3F, 0x44, 0x40, 0x20], // 't'
    [0x3C, 0x40, 0x40, 0x20, 0x7C], // 'u'
    [0x1C, 0x20, 0x40, 0x20, 0x1C], // 'v'
    [0x3C, 0x40, 0x30, 0x40, 0x3C], // 'w'
    [0x44, 0x28, 0x10, 0x28, 0x44], // 'x'
    [0x0C, 0x50, 0x50, 0x50, 0x3C], // 'y'
    [0x44, 0x64, 0x54, 0x4C, 0x44], // 'z'
    [0x00, 0x08, 0x36, 0x41, 0x00], // '{'
    [0x00, 0x00, 0x7F, 0x00, 0x00], // '|'
    [0x00, 0x41, 0x36, 0x08, 0x00], // '}'
    [0x08, 0x04, 0x08, 0x10, 0x08], // '~'
];

/// Deterministic built-in text rasterizer used by CPU tests, headless rendering and fallbacks.
///
/// Sizes map to an integer scale factor: `scale = max(1, round(size_px / 8))`, clamped to 64.
/// Every glyph cell is `6 * scale` wide and `8 * scale` tall, with the 5x7 glyph drawn in the
/// top-left `5 * scale` by `7 * scale` area, the baseline at `7 * scale` and one row of
/// leading below it. Unknown characters and control characters render as a hollow fallback box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BitmapTextRasterizer {
    _private: (),
}

impl BitmapTextRasterizer {
    /// Creates a stateless bitmap rasterizer.
    pub const fn new() -> Self {
        Self { _private: () }
    }

    /// Integer pixel scale used for a font size in physical pixels.
    pub fn scale_for_size(size_px: f32) -> u32 {
        if !size_px.is_finite() || size_px <= 0.0 {
            return 1;
        }
        let scale = (size_px / BASE_SIZE_PX).round();
        if scale < 1.0 {
            1
        } else if scale > MAX_SCALE as f32 {
            MAX_SCALE
        } else {
            scale as u32
        }
    }

    /// Returns the five column bytes for a character, falling back to a hollow box.
    fn glyph_columns(character: char) -> [u8; 5] {
        match character {
            ' '..='~' => FONT_5X7[(character as usize) - 0x20],
            '\u{2026}' => ELLIPSIS_GLYPH,
            _ => FALLBACK_GLYPH,
        }
    }
}

impl TextRasterizer for BitmapTextRasterizer {
    fn measure_line(&mut self, text: &str, style: &TextStyle) -> TextMetrics {
        let scale = Self::scale_for_size(style.size_px);
        let chars = text.chars().count();
        let cell_width = ADVANCE_WIDTH * scale;
        let cell_height = CELL_HEIGHT * scale;
        let ascent = GLYPH_HEIGHT * scale;
        let width = (chars as f32) * (cell_width as f32);
        TextMetrics {
            width,
            height: cell_height as f32,
            ascent: ascent as f32,
            descent: (cell_height - ascent) as f32,
            line_height: cell_height as f32,
        }
    }

    fn rasterize_line(
        &mut self,
        text: &str,
        style: &TextStyle,
    ) -> Result<RasterizedText, TextError> {
        let scale = Self::scale_for_size(style.size_px);
        let glyphs: Vec<char> = text.chars().collect();
        let ascent = (GLYPH_HEIGHT * scale) as f32;
        if glyphs.is_empty() {
            return Ok(RasterizedText {
                baseline_y: ascent,
                ..RasterizedText::default()
            });
        }
        if glyphs.len() > MAX_RASTER_CHARS {
            return Err(TextError::InvalidArgument(format!(
                "line of {} characters exceeds the rasterizer limit",
                glyphs.len()
            )));
        }
        let width_u64 = (glyphs.len() as u64) * u64::from(ADVANCE_WIDTH) * u64::from(scale);
        let height_u64 = u64::from(CELL_HEIGHT) * u64::from(scale);
        if width_u64 * height_u64 > MAX_BITMAP_PIXELS {
            return Err(TextError::InvalidArgument(format!(
                "rasterized line would need {width_u64}x{height_u64} pixels"
            )));
        }
        let width = width_u64 as usize;
        let height = height_u64 as usize;
        let scale_usize = scale as usize;
        let mut alpha = vec![0u8; width * height];
        for (glyph_index, character) in glyphs.iter().enumerate() {
            let columns = Self::glyph_columns(*character);
            let origin_x = glyph_index * (ADVANCE_WIDTH as usize) * scale_usize;
            for (column, bits) in columns.iter().enumerate().take(GLYPH_WIDTH as usize) {
                for row in 0..GLYPH_HEIGHT as usize {
                    if (bits >> row) & 1 == 0 {
                        continue;
                    }
                    let cell_x = origin_x + column * scale_usize;
                    let cell_y = row * scale_usize;
                    for dy in 0..scale_usize {
                        let row_start = (cell_y + dy) * width;
                        for dx in 0..scale_usize {
                            alpha[row_start + cell_x + dx] = 255;
                        }
                    }
                }
            }
        }
        Ok(RasterizedText {
            width: width as u32,
            height: height as u32,
            offset_x: 0,
            offset_y: 0,
            baseline_y: ascent,
            alpha,
        })
    }
}

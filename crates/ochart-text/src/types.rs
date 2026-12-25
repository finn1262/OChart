//! Text style, metrics, rasterization and error contracts shared by all text backends.
//!
//! These types are pure data: no backend, OS or UI code lives here.

use std::fmt;
use std::hash::{Hash, Hasher};

/// Font family used by [`TextStyle::ui`] and [`TextStyle::default`].
pub const UI_FONT_FAMILY: &str = "Segoe UI";
/// Font family used by [`TextStyle::mono`].
pub const MONO_FONT_FAMILY: &str = "Consolas";
/// Regular (400) font weight.
pub const WEIGHT_REGULAR: u16 = 400;

/// Describes a single text style. Sizes are physical pixels, so callers multiply logical sizes
/// by the window DPI scale before rasterizing to keep glyphs crisp at every display scale.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    /// Font family name, for example `Segoe UI`.
    pub family: String,
    /// Font size in physical pixels (em size).
    pub size_px: f32,
    /// Font weight in the DirectWrite/OpenType range (400 is regular, 600 semibold, 700 bold).
    pub weight: u16,
    /// Whether the face is italic or oblique.
    pub italic: bool,
}

impl TextStyle {
    /// Creates a UI style using the [`UI_FONT_FAMILY`] regular face at `size_px` physical pixels.
    pub fn ui(size_px: f32) -> Self {
        Self {
            family: UI_FONT_FAMILY.to_owned(),
            size_px,
            weight: WEIGHT_REGULAR,
            italic: false,
        }
    }

    /// Creates a monospace style using the [`MONO_FONT_FAMILY`] regular face at `size_px`
    /// physical pixels.
    pub fn mono(size_px: f32) -> Self {
        Self {
            family: MONO_FONT_FAMILY.to_owned(),
            size_px,
            weight: WEIGHT_REGULAR,
            italic: false,
        }
    }

    /// Returns a copy of this style with the given weight.
    pub fn with_weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    /// Returns a copy of this style with italic enabled or disabled.
    pub fn with_italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }
}

impl Default for TextStyle {
    /// Default UI style: [`TextStyle::ui`] at 13 physical pixels.
    fn default() -> Self {
        Self::ui(13.0)
    }
}

impl Hash for TextStyle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.family.hash(state);
        // Normalise -0.0 so equal styles always hash equally.
        let size_bits = if self.size_px == 0.0 {
            0.0f32.to_bits()
        } else {
            self.size_px.to_bits()
        };
        size_bits.hash(state);
        self.weight.hash(state);
        self.italic.hash(state);
    }
}

/// Horizontal alignment of text within its available width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextAlign {
    /// Text starts at the left edge.
    #[default]
    Left,
    /// Text is centered horizontally.
    Center,
    /// Text ends at the right edge.
    Right,
}

impl TextAlign {
    /// Alignment factor in the range 0.0 (left) to 1.0 (right).
    pub const fn factor(self) -> f32 {
        match self {
            Self::Left => 0.0,
            Self::Center => 0.5,
            Self::Right => 1.0,
        }
    }
}

/// Single-line measurements returned by [`TextRasterizer::measure_line`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextMetrics {
    /// Advance width of the line in physical pixels.
    pub width: f32,
    /// Total line box height in physical pixels.
    pub height: f32,
    /// Distance from the top of the line box to the baseline in physical pixels.
    pub ascent: f32,
    /// Distance from the baseline to the bottom of the line box in physical pixels.
    pub descent: f32,
    /// Recommended distance between consecutive baselines in physical pixels.
    pub line_height: f32,
}

/// Grayscale coverage bitmap for one rasterized line.
///
/// `alpha` is row-major with `width * height` entries in `0..=255`; 0 is fully transparent and
/// 255 fully covered. The bitmap's top-left corner is placed at `anchor + (offset_x, offset_y)`
/// where the anchor is the top-left of the text line box. `baseline_y` is measured from the top
/// of the bitmap to the baseline.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RasterizedText {
    /// Bitmap width in pixels.
    pub width: u32,
    /// Bitmap height in pixels.
    pub height: u32,
    /// Horizontal offset of the bitmap from the line-box anchor (usually zero or negative).
    pub offset_x: i32,
    /// Vertical offset of the bitmap from the line-box anchor (usually zero or negative).
    pub offset_y: i32,
    /// Baseline position measured from the top of the bitmap in physical pixels.
    pub baseline_y: f32,
    /// Grayscale coverage values, row-major, `width * height` bytes.
    pub alpha: Vec<u8>,
}

impl RasterizedText {
    /// Returns `true` when the bitmap has no pixels.
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.alpha.is_empty()
    }
}

/// Errors reported by text backends and rasterizers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextError {
    /// The requested font family is not installed or unavailable.
    FontNotFound(String),
    /// An argument (empty family, non-positive size, oversized text, ...) is invalid.
    InvalidArgument(String),
    /// The platform text backend failed.
    Backend(String),
    /// A raster target did not expose readable pixel data.
    BitmapDataUnavailable,
}

impl fmt::Display for TextError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FontNotFound(family) => write!(formatter, "font family '{family}' was not found"),
            Self::InvalidArgument(message) => write!(formatter, "invalid text argument: {message}"),
            Self::Backend(message) => write!(formatter, "text backend error: {message}"),
            Self::BitmapDataUnavailable => {
                formatter.write_str("bitmap render target does not expose readable pixels")
            }
        }
    }
}

impl std::error::Error for TextError {}

/// Backend contract for measuring and rasterizing single lines of text.
///
/// Multi-line layout, wrapping, ellipsis and alignment are implemented in this crate on top of
/// this trait so every backend shares identical layout semantics.
///
/// Advances must be additive: the width of a concatenation equals the sum of the widths of its
/// characters. Layout measures each character once and derives substring widths, wrap decisions,
/// ellipsis prefixes and caret x offsets from prefix sums, so backends must not introduce
/// context-dependent kerning in `measure_line`.
pub trait TextRasterizer {
    /// Measures a single line of text (without newlines) in physical pixels.
    fn measure_line(&mut self, text: &str, style: &TextStyle) -> TextMetrics;

    /// Rasterizes a single line of text (without newlines) into a grayscale coverage bitmap.
    ///
    /// # Errors
    ///
    /// Returns [`TextError`] when the style is invalid, the family is unavailable, the line is
    /// too large to rasterize or the backend fails.
    fn rasterize_line(
        &mut self,
        text: &str,
        style: &TextStyle,
    ) -> Result<RasterizedText, TextError>;
}

//! DirectWrite glyph-run label rendering into a BGRA canvas (Spike A API).
//!
//! This module keeps the `LabelRenderer` / `TextCanvas` / `TextLabel` API used by
//! `apps/ochart/src/spike_a.rs` compiling on top of the shared DirectWrite engine. It renders opaque
//! BGRA strips for the Direct3D 11 spike; new code should use [`crate::DirectWriteRasterizer`]
//! together with `ochart-text` layout instead.

use ochart_text::{TextAlign, TextError};

use crate::engine::{DWriteEngine, FontKey, invalid_argument};

/// One label to draw into a text canvas.
#[derive(Debug, Clone, Copy)]
pub struct TextLabel<'a> {
    /// Label text.
    pub text: &'a str,
    /// Anchor x coordinate in canvas pixels.
    pub anchor_x: f32,
    /// Anchor y coordinate in canvas pixels (vertical center of the glyph line box).
    pub anchor_y: f32,
    /// Text color as 0x00RRGGBB.
    pub color: u32,
    /// Horizontal alignment relative to anchor_x.
    pub align: TextAlign,
}

/// Reusable opaque BGRA pixel buffer for rendered labels.
#[derive(Debug, Clone)]
pub struct TextCanvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl TextCanvas {
    /// Creates an empty (zeroed) BGRA canvas.
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        Self {
            width,
            height,
            pixels: vec![0; len],
        }
    }

    /// Canvas width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Canvas height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// BGRA pixel data, row-major, four bytes per pixel (alpha is not significant; the
    /// Direct3D text pass treats the strip as opaque).
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

/// Rasterizes short labels through DirectWrite glyph runs at a given pixel density.
pub struct LabelRenderer {
    engine: DWriteEngine,
    font_family: String,
}

impl LabelRenderer {
    /// Creates a label renderer for a font family at the given pixel density (1.0 = 96 DPI).
    ///
    /// # Errors
    ///
    /// Returns [`TextError::InvalidArgument`] for an empty family or invalid density and
    /// [`TextError::FontNotFound`] when the family is not installed.
    pub fn new(font_family: &str, pixels_per_dip: f32) -> Result<Self, TextError> {
        if font_family.trim().is_empty() {
            return Err(invalid_argument("font family must not be empty"));
        }
        let mut engine = DWriteEngine::new(pixels_per_dip)?;
        engine.font(&FontKey {
            family: font_family.to_owned(),
            weight: 400,
            italic: false,
        })?;
        Ok(Self {
            engine,
            font_family: font_family.to_owned(),
        })
    }

    /// Pixel density used for layout and rasterization.
    pub fn pixels_per_dip(&self) -> f32 {
        self.engine.pixels_per_dip()
    }

    /// Renders labels into the canvas, filling the background with `background` (0x00RRGGBB).
    ///
    /// Coordinates and font sizes are interpreted at the renderer's pixel density so text stays
    /// crisp at 100%, 150% and other Windows display scales.
    ///
    /// # Errors
    ///
    /// Returns [`TextError`] for invalid arguments, unknown families or bitmap read failures.
    pub fn render_labels(
        &mut self,
        canvas: &mut TextCanvas,
        background: u32,
        font_size: f32,
        labels: &[TextLabel<'_>],
    ) -> Result<(), TextError> {
        if canvas.width == 0 || canvas.height == 0 {
            return Err(invalid_argument("text canvas dimensions must be non-zero"));
        }
        if !font_size.is_finite() || font_size <= 0.0 {
            return Err(invalid_argument("font size must be finite and positive"));
        }
        let pixels_per_dip = self.engine.pixels_per_dip();
        self.engine.ensure_target(canvas.width, canvas.height)?;
        self.engine.fill_background(background)?;
        let key = FontKey {
            family: self.font_family.clone(),
            weight: 400,
            italic: false,
        };
        let face = self.engine.font(&key)?;
        for label in labels {
            if !label.anchor_x.is_finite() || !label.anchor_y.is_finite() {
                return Err(invalid_argument("label anchor must be finite"));
            }
            if label.text.is_empty() {
                continue;
            }
            let glyph_data = self.engine.glyph_data(&face, label.text)?;
            let (advances, total_width) =
                face.scale_advances(&glyph_data.design_advances, font_size);
            let (ascent, descent, _line_height) = face.vertical_metrics(font_size);
            let start_x_dip = label.anchor_x / pixels_per_dip - total_width * label.align.factor();
            let baseline_dip = label.anchor_y / pixels_per_dip + (ascent - descent) * 0.5;
            self.engine.draw_glyph_run(
                &face.face,
                font_size,
                start_x_dip,
                baseline_dip,
                &glyph_data.glyphs,
                &advances,
                label.color & 0x00FF_FFFF,
            )?;
        }
        self.engine
            .read_bgra(canvas.width, canvas.height, &mut canvas.pixels)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_glyphs_over_background_colors() {
        let mut renderer = LabelRenderer::new("Segoe UI", 1.0).expect("Segoe UI is installed");
        let mut canvas = TextCanvas::new(120, 28);
        let labels = [TextLabel {
            text: "12345.67",
            anchor_x: 118.0,
            anchor_y: 14.0,
            color: 0x00dcd4d1,
            align: TextAlign::Right,
        }];
        renderer
            .render_labels(&mut canvas, 0x00201812, 13.0, &labels)
            .expect("labels render");

        let pixels = canvas.pixels();
        assert_eq!(pixels.len(), 120 * 28 * 4);
        // Top-left pixel stays at the BGRA background (B=0x12, G=0x18, R=0x20); GDI DIB alpha is 0
        // and the renderer treats the strip as opaque.
        assert_eq!(&pixels[0..3], &[0x12, 0x18, 0x20]);
        let changed = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0..3] != [0x12, 0x18, 0x20])
            .count();
        assert!(changed > 30, "expected visible glyph pixels, got {changed}");
    }

    #[test]
    fn renders_at_non_unit_density() {
        let mut renderer = LabelRenderer::new("Segoe UI", 1.5).expect("Segoe UI is installed");
        assert_eq!(renderer.pixels_per_dip(), 1.5);
        let mut canvas = TextCanvas::new(160, 40);
        let labels = [TextLabel {
            text: "125% DPI",
            anchor_x: 80.0,
            anchor_y: 20.0,
            color: 0x00ff_ffff,
            align: TextAlign::Center,
        }];
        renderer
            .render_labels(&mut canvas, 0x0000_0000, 13.0, &labels)
            .expect("labels render");
        let lit = canvas
            .pixels()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|pixel| pixel[0] > 0)
            .count();
        assert!(lit > 60, "expected visible glyph pixels, got {lit}");
    }

    #[test]
    fn rejects_invalid_arguments() {
        assert!(matches!(
            LabelRenderer::new("", 1.0),
            Err(TextError::InvalidArgument(_))
        ));
        assert!(matches!(
            LabelRenderer::new("Segoe UI", 0.0),
            Err(TextError::InvalidArgument(_))
        ));
        let mut renderer = LabelRenderer::new("Segoe UI", 1.0).expect("font available");
        let mut canvas = TextCanvas::new(0, 10);
        assert!(matches!(
            renderer.render_labels(&mut canvas, 0, 13.0, &[]),
            Err(TextError::InvalidArgument(_))
        ));
        assert!(matches!(
            LabelRenderer::new("Definitely Missing Font Family 999", 1.0),
            Err(TextError::FontNotFound(_))
        ));
        let mut canvas = TextCanvas::new(20, 20);
        let bad_anchor = [TextLabel {
            text: "x",
            anchor_x: f32::NAN,
            anchor_y: 0.0,
            color: 0,
            align: TextAlign::Left,
        }];
        assert!(matches!(
            renderer.render_labels(&mut canvas, 0, 13.0, &bad_anchor),
            Err(TextError::InvalidArgument(_))
        ));
    }
}

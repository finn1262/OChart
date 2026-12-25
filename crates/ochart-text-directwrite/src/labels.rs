//! DirectWrite glyph-run label rendering into a CPU bitmap.

use std::fmt;
use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_GLYPH_METRICS, DWRITE_GLYPH_RUN,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE, DWriteCreateFactory,
    IDWriteBitmapRenderTarget, IDWriteBitmapRenderTarget1, IDWriteFactory, IDWriteFontFace,
    IDWriteRenderingParams,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateSolidBrush, DIB_RGB_COLORS, DeleteObject, FillRect,
    GetCurrentObject, GetDIBits, HBITMAP, HGDIOBJ, OBJ_BITMAP, RGBQUAD,
};
use windows::core::{BOOL, Interface, PCWSTR};

/// Errors produced while preparing or rasterizing text.
#[derive(Debug)]
pub enum TextError {
    /// A DirectWrite or GDI call failed.
    Windows(windows::core::Error),
    /// The requested font family is not installed.
    FontNotFound(String),
    /// An argument or canvas size was invalid.
    InvalidArgument(&'static str),
    /// The bitmap render target does not expose raw BGRA pixels on this system.
    BitmapDataUnavailable,
}

impl fmt::Display for TextError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Windows(error) => write!(formatter, "DirectWrite/GDI error: {error}"),
            Self::FontNotFound(family) => write!(formatter, "font family '{family}' was not found"),
            Self::InvalidArgument(message) => formatter.write_str(message),
            Self::BitmapDataUnavailable => {
                formatter.write_str("bitmap render target does not expose BGRA pixels")
            }
        }
    }
}

impl std::error::Error for TextError {}

impl From<windows::core::Error> for TextError {
    fn from(error: windows::core::Error) -> Self {
        Self::Windows(error)
    }
}

fn colorref_from_rgb(rgb: u32) -> COLORREF {
    let red = (rgb >> 16) & 0xff;
    let green = rgb & 0xff00;
    let blue = (rgb & 0xff) << 16;
    COLORREF(red | green | blue)
}

/// Horizontal alignment of a label relative to its anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    /// Anchor is the left edge of the text.
    Left,
    /// Anchor is the horizontal center of the text.
    Center,
    /// Anchor is the right edge of the text.
    Right,
}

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

struct TargetCache {
    base: IDWriteBitmapRenderTarget,
    width: u32,
    height: u32,
}

/// Rasterizes short labels through DirectWrite glyph runs.
pub struct LabelRenderer {
    font_face: IDWriteFontFace,
    rendering_params: IDWriteRenderingParams,
    metrics: DWRITE_FONT_METRICS,
    pixels_per_dip: f32,
    target: Option<TargetCache>,
}

impl LabelRenderer {
    /// Creates a label renderer for a font family at the given pixel density (1.0 = 96 DPI).
    pub fn new(font_family: &str, pixels_per_dip: f32) -> Result<Self, TextError> {
        if font_family.trim().is_empty() {
            return Err(TextError::InvalidArgument("font family must not be empty"));
        }
        if !pixels_per_dip.is_finite() || pixels_per_dip <= 0.0 {
            return Err(TextError::InvalidArgument(
                "pixels_per_dip must be finite and positive",
            ));
        }

        // SAFETY: DWriteCreateFactory validates the IID through the requested interface type.
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }?;

        let mut collection = None;
        // SAFETY: collection is a valid out pointer; checkforupdates=false avoids network work.
        unsafe { factory.GetSystemFontCollection(&mut collection, false) }?;
        let collection = collection.ok_or(TextError::InvalidArgument(
            "system font collection unavailable",
        ))?;

        let family_wide: Vec<u16> = font_family
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut family_index = 0u32;
        let mut exists = BOOL::default();
        // SAFETY: family_wide is null-terminated; both out pointers are valid.
        unsafe {
            collection.FindFamilyName(PCWSTR(family_wide.as_ptr()), &mut family_index, &mut exists)
        }?;
        if !exists.as_bool() {
            return Err(TextError::FontNotFound(font_family.to_owned()));
        }

        // SAFETY: family_index was produced by FindFamilyName for this collection.
        let family = unsafe { collection.GetFontFamily(family_index) }?;
        // SAFETY: normal/normal/normal selects the regular face of the family.
        let font = unsafe {
            family.GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )
        }?;
        // SAFETY: font is a valid DirectWrite font object.
        let font_face = unsafe { font.CreateFontFace() }?;
        let mut metrics = DWRITE_FONT_METRICS::default();
        // SAFETY: metrics is a valid out pointer; GetMetrics fills it synchronously.
        unsafe { font_face.GetMetrics(&mut metrics) };
        if metrics.designUnitsPerEm == 0 {
            return Err(TextError::InvalidArgument(
                "font reported zero design units per em",
            ));
        }
        // SAFETY: creates default rendering parameters owned by the caller.
        let rendering_params = unsafe { factory.CreateRenderingParams() }?;

        Ok(Self {
            font_face,
            rendering_params,
            metrics,
            pixels_per_dip,
            target: None,
        })
    }

    /// Pixel density used for layout and rasterization.
    pub fn pixels_per_dip(&self) -> f32 {
        self.pixels_per_dip
    }

    /// Renders labels into the canvas, filling the background with background (0x00RRGGBB).
    ///
    /// Coordinates and font sizes are interpreted at the renderer's pixel density so text stays
    /// crisp at 100%, 150% and other Windows display scales.
    pub fn render_labels(
        &mut self,
        canvas: &mut TextCanvas,
        background: u32,
        font_size: f32,
        labels: &[TextLabel<'_>],
    ) -> Result<(), TextError> {
        if canvas.width == 0 || canvas.height == 0 {
            return Err(TextError::InvalidArgument(
                "text canvas dimensions must be non-zero",
            ));
        }
        if !font_size.is_finite() || font_size <= 0.0 {
            return Err(TextError::InvalidArgument(
                "font size must be finite and positive",
            ));
        }

        self.ensure_target(canvas.width, canvas.height)?;
        let Some(target) = self.target.as_ref() else {
            return Err(TextError::InvalidArgument("render target unavailable"));
        };

        // SAFETY: target owns a valid GDI memory DC; FillRect draws into the target bitmap.
        unsafe {
            let dc = target.base.GetMemoryDC();
            let brush = CreateSolidBrush(colorref_from_rgb(background));
            if brush.0.is_null() {
                return Err(TextError::InvalidArgument(
                    "failed to create background brush",
                ));
            }
            let rect = RECT {
                left: 0,
                top: 0,
                right: canvas.width as i32,
                bottom: canvas.height as i32,
            };
            let _ = FillRect(dc, &rect, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }

        for label in labels {
            if label.text.is_empty() {
                continue;
            }
            self.draw_label(&target.base, *label, font_size)?;
        }

        let byte_len = (canvas.width as usize) * (canvas.height as usize) * 4;
        if canvas.pixels.len() != byte_len {
            return Err(TextError::InvalidArgument(
                "text canvas buffer size mismatch",
            ));
        }

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>())
                    .map_err(|_| TextError::InvalidArgument("BITMAPINFOHEADER too large"))?,
                biWidth: canvas.width as i32,
                // Negative height requests a top-down DIB so rows match the texture upload order.
                biHeight: -(canvas.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD::default()],
        };
        // SAFETY: GetMemoryDC returns the target's valid memory DC; GetCurrentObject returns its
        // selected bitmap, and GetDIBits copies width*height 32-bit pixels into the canvas buffer.
        let lines = unsafe {
            let dc = target.base.GetMemoryDC();
            let object = GetCurrentObject(dc, OBJ_BITMAP);
            let bitmap = HBITMAP(object.0);
            GetDIBits(
                dc,
                bitmap,
                0,
                canvas.height,
                Some(canvas.pixels.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        if lines != canvas.height as i32 {
            return Err(TextError::BitmapDataUnavailable);
        }
        Ok(())
    }

    fn ensure_target(&mut self, width: u32, height: u32) -> Result<(), TextError> {
        if let Some(target) = self.target.as_mut() {
            if target.width == width && target.height == height {
                return Ok(());
            }
            // SAFETY: target.base is a valid bitmap render target; Resize reallocates its bitmap.
            unsafe { target.base.Resize(width, height) }?;
            target.width = width;
            target.height = height;
            return Ok(());
        }

        // SAFETY: DWriteCreateFactory validates the IID through the requested interface type.
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }?;
        // SAFETY: factory is a valid DirectWrite factory.
        let interop = unsafe { factory.GetGdiInterop() }?;
        // SAFETY: A null HDC lets DirectWrite create its own memory DC of the requested size.
        let base = unsafe { interop.CreateBitmapRenderTarget(None, width, height) }?;
        // SAFETY: target base is a valid COM object; setting PixelsPerDip only stores a float.
        unsafe { base.SetPixelsPerDip(self.pixels_per_dip) }?;
        // Grayscale antialiasing avoids colored fringes when sampled as an axis-strip texture.
        if let Ok(target1) = base.cast::<IDWriteBitmapRenderTarget1>() {
            // SAFETY: target1 is the same live COM object as base.
            let _ = unsafe { target1.SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE) };
        }
        self.target = Some(TargetCache {
            base,
            width,
            height,
        });
        Ok(())
    }

    fn draw_label(
        &self,
        target: &IDWriteBitmapRenderTarget,
        label: TextLabel<'_>,
        font_size: f32,
    ) -> Result<(), TextError> {
        if !label.anchor_x.is_finite() || !label.anchor_y.is_finite() {
            return Err(TextError::InvalidArgument("label anchor must be finite"));
        }
        let codepoints: Vec<u32> = label.text.chars().map(u32::from).collect();
        if codepoints.is_empty() {
            return Ok(());
        }
        let count = u32::try_from(codepoints.len())
            .map_err(|_| TextError::InvalidArgument("label is too long"))?;
        let mut glyphs = vec![0u16; codepoints.len()];
        // SAFETY: codepoints has count elements and glyphs has matching writable storage.
        unsafe {
            self.font_face
                .GetGlyphIndices(codepoints.as_ptr(), count, glyphs.as_mut_ptr())
        }?;
        let mut glyph_metrics = vec![DWRITE_GLYPH_METRICS::default(); codepoints.len()];
        // SAFETY: glyphs has count elements and glyph_metrics has matching storage.
        unsafe {
            self.font_face.GetDesignGlyphMetrics(
                glyphs.as_ptr(),
                count,
                glyph_metrics.as_mut_ptr(),
                false,
            )
        }?;

        let design_to_em = font_size / f32::from(self.metrics.designUnitsPerEm);
        let mut advances = Vec::with_capacity(glyph_metrics.len());
        let mut total_width = 0.0f32;
        for metric in &glyph_metrics {
            let advance = metric.advanceWidth as f32 * design_to_em;
            advances.push(advance);
            total_width += advance;
        }

        let align_factor = match label.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.0,
        };
        let start_x_dip = label.anchor_x / self.pixels_per_dip - total_width * align_factor;
        let baseline_dip = label.anchor_y / self.pixels_per_dip
            + (f32::from(self.metrics.ascent) - f32::from(self.metrics.descent))
                * design_to_em
                * 0.5;

        let mut run = DWRITE_GLYPH_RUN {
            fontFace: ManuallyDrop::new(Some(self.font_face.clone())),
            fontEmSize: font_size,
            glyphCount: count,
            glyphIndices: glyphs.as_ptr(),
            glyphAdvances: advances.as_ptr(),
            glyphOffsets: std::ptr::null(),
            isSideways: BOOL::default(),
            bidiLevel: 0,
        };
        // SAFETY: run borrows glyphs/advances for the duration of this call; target is a valid
        // bitmap render target and rendering_params is alive for the call.
        let result = unsafe {
            target.DrawGlyphRun(
                start_x_dip,
                baseline_dip,
                DWRITE_MEASURING_MODE_NATURAL,
                &run,
                &self.rendering_params,
                colorref_from_rgb(label.color),
                None,
            )
        };
        // SAFETY: fontFace was created by ManuallyDrop::new(Some(self.font_face.clone())) above
        // and has not been dropped; dropping it here releases the AddRef taken by Clone.
        unsafe {
            ManuallyDrop::drop(&mut run.fontFace);
        }
        result?;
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
    fn rejects_invalid_arguments() {
        assert!(LabelRenderer::new("", 1.0).is_err());
        assert!(LabelRenderer::new("Segoe UI", 0.0).is_err());
        let mut renderer = LabelRenderer::new("Segoe UI", 1.0).expect("font available");
        let mut canvas = TextCanvas::new(0, 10);
        assert!(renderer.render_labels(&mut canvas, 0, 13.0, &[]).is_err());
        assert!(LabelRenderer::new("Definitely Missing Font Family 999", 1.0).is_err());
    }
}

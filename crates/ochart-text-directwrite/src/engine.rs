//! Shared DirectWrite bitmap-rendering engine.
//!
//! Both [`crate::DirectWriteRasterizer`] (the M1 rasterizer) and [`crate::LabelRenderer`] (the
//! M0 spike A label API) render through this engine. It owns one `IDWriteFactory`, a cached
//! system font collection, cached font faces per family/weight/italic, cached rendering params
//! and a single resizable GDI bitmap render target that is reused for every rasterization.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::sync::Arc;

use ochart_text::TextError;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE,
    DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_GLYPH_METRICS,
    DWRITE_GLYPH_RUN, DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    DWriteCreateFactory, IDWriteBitmapRenderTarget, IDWriteBitmapRenderTarget1, IDWriteFactory,
    IDWriteFontCollection, IDWriteFontFace, IDWriteRenderingParams,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateSolidBrush, DIB_RGB_COLORS, DeleteObject, FillRect,
    GetCurrentObject, GetDIBits, HBITMAP, HGDIOBJ, OBJ_BITMAP, RGBQUAD,
};
use windows::core::{BOOL, Interface, PCWSTR};

/// Converts a DirectWrite/COM failure into a text backend error.
pub(crate) fn windows_error(error: windows::core::Error) -> TextError {
    TextError::Backend(error.to_string())
}

/// Builds an invalid-argument error.
pub(crate) fn invalid_argument(message: &str) -> TextError {
    TextError::InvalidArgument(message.to_owned())
}

/// Converts a `0x00RRGGBB` color into a Win32 `COLORREF` (`0x00BBGGRR`).
pub(crate) fn colorref_from_rgb(rgb: u32) -> COLORREF {
    let red = (rgb >> 16) & 0xff;
    let green = rgb & 0xff00;
    let blue = (rgb & 0xff) << 16;
    COLORREF(red | green | blue)
}

/// Cache key for a font face.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FontKey {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
}

/// A cached DirectWrite font face with its design metrics.
pub(crate) struct FaceInfo {
    pub face: IDWriteFontFace,
    pub metrics: DWRITE_FONT_METRICS,
}

impl FaceInfo {
    /// Scales `em_size` (DIPs or pixels, depending on the engine density) to design units.
    pub fn design_to_em(&self, em_size: f32) -> f32 {
        em_size / f32::from(self.metrics.designUnitsPerEm)
    }

    /// Returns `(ascent, descent, line_height)` in the engine's em units.
    pub fn vertical_metrics(&self, em_size: f32) -> (f32, f32, f32) {
        let scale = self.design_to_em(em_size);
        let ascent = f32::from(self.metrics.ascent) * scale;
        let descent = f32::from(self.metrics.descent) * scale;
        let line_gap = f32::from(self.metrics.lineGap) * scale;
        let height = ascent + descent + line_gap;
        let line_height = if height > 0.0 {
            height
        } else {
            ascent + descent
        };
        (ascent, descent, line_height)
    }

    /// Converts per-glyph advance widths in design units to em units and returns them along with
    /// their sum.
    pub fn scale_advances(&self, design_advances: &[u32], em_size: f32) -> (Vec<f32>, f32) {
        let scale = self.design_to_em(em_size);
        let mut total = 0.0f32;
        let mut advances = Vec::with_capacity(design_advances.len());
        for design in design_advances {
            let advance = (*design as f32) * scale;
            total += advance;
            advances.push(advance);
        }
        (advances, total)
    }
}

/// Raw glyph indices and design-unit advances for a string.
pub(crate) struct GlyphData {
    pub glyphs: Vec<u16>,
    pub design_advances: Vec<u32>,
}

struct TargetCache {
    base: IDWriteBitmapRenderTarget,
    width: u32,
    height: u32,
}

/// Owns the DirectWrite objects shared by every rasterization on one thread.
pub(crate) struct DWriteEngine {
    factory: IDWriteFactory,
    collection: IDWriteFontCollection,
    rendering_params: IDWriteRenderingParams,
    pixels_per_dip: f32,
    target: Option<TargetCache>,
    fonts: HashMap<FontKey, Arc<FaceInfo>>,
}

impl DWriteEngine {
    /// Creates an engine whose render target uses `pixels_per_dip` (1.0 = physical pixels).
    pub fn new(pixels_per_dip: f32) -> Result<Self, TextError> {
        if !pixels_per_dip.is_finite() || pixels_per_dip <= 0.0 {
            return Err(invalid_argument(
                "pixels_per_dip must be finite and positive",
            ));
        }
        // SAFETY: DWriteCreateFactory checks the IID selected by the return type.
        let factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.map_err(windows_error)?;
        let mut collection = None;
        // SAFETY: collection is a valid out pointer; checkforupdates=false avoids network work.
        unsafe { factory.GetSystemFontCollection(&mut collection, false) }
            .map_err(windows_error)?;
        let collection = collection.ok_or_else(|| {
            TextError::Backend("DirectWrite system font collection unavailable".to_owned())
        })?;
        // SAFETY: creates default rendering parameters owned by the caller.
        let rendering_params = unsafe { factory.CreateRenderingParams() }.map_err(windows_error)?;
        Ok(Self {
            factory,
            collection,
            rendering_params,
            pixels_per_dip,
            target: None,
            fonts: HashMap::new(),
        })
    }

    /// Pixel density used for GDI bitmap targets.
    pub fn pixels_per_dip(&self) -> f32 {
        self.pixels_per_dip
    }

    /// Resolves and caches a font face for `key`, validating that the family exists.
    pub fn font(&mut self, key: &FontKey) -> Result<Arc<FaceInfo>, TextError> {
        if let Some(info) = self.fonts.get(key) {
            return Ok(Arc::clone(info));
        }
        if key.family.trim().is_empty() {
            return Err(invalid_argument("font family must not be empty"));
        }
        let family_wide: Vec<u16> = key
            .family
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut family_index = 0u32;
        let mut exists = BOOL::default();
        // SAFETY: family_wide is null-terminated and both out pointers are valid.
        unsafe {
            self.collection.FindFamilyName(
                PCWSTR(family_wide.as_ptr()),
                &mut family_index,
                &mut exists,
            )
        }
        .map_err(windows_error)?;
        if !exists.as_bool() {
            return Err(TextError::FontNotFound(key.family.clone()));
        }
        // SAFETY: family_index was produced by FindFamilyName for this collection.
        let family =
            unsafe { self.collection.GetFontFamily(family_index) }.map_err(windows_error)?;
        let weight = DWRITE_FONT_WEIGHT(i32::from(key.weight.clamp(1, 1000)));
        let style: DWRITE_FONT_STYLE = if key.italic {
            DWRITE_FONT_STYLE_ITALIC
        } else {
            DWRITE_FONT_STYLE_NORMAL
        };
        // SAFETY: normal stretch plus the requested weight/style picks the closest installed face.
        let font =
            unsafe { family.GetFirstMatchingFont(weight, DWRITE_FONT_STRETCH_NORMAL, style) }
                .map_err(windows_error)?;
        // SAFETY: font is a live DirectWrite font object.
        let face = unsafe { font.CreateFontFace() }.map_err(windows_error)?;
        let mut metrics = DWRITE_FONT_METRICS::default();
        // SAFETY: metrics is a valid out pointer filled synchronously.
        unsafe { face.GetMetrics(&mut metrics) };
        if metrics.designUnitsPerEm == 0 {
            return Err(TextError::Backend(
                "font reported zero design units per em".to_owned(),
            ));
        }
        let info = Arc::new(FaceInfo { face, metrics });
        self.fonts.insert(key.clone(), Arc::clone(&info));
        Ok(info)
    }

    /// Maps every character of `text` to a glyph index and its design-unit advance width.
    pub fn glyph_data(&self, face: &FaceInfo, text: &str) -> Result<GlyphData, TextError> {
        let codepoints: Vec<u32> = text.chars().map(u32::from).collect();
        if codepoints.is_empty() {
            return Ok(GlyphData {
                glyphs: Vec::new(),
                design_advances: Vec::new(),
            });
        }
        let count =
            u32::try_from(codepoints.len()).map_err(|_| invalid_argument("text is too long"))?;
        let mut glyphs = vec![0u16; codepoints.len()];
        // SAFETY: codepoints holds `count` entries and glyphs has matching writable storage.
        unsafe {
            face.face
                .GetGlyphIndices(codepoints.as_ptr(), count, glyphs.as_mut_ptr())
        }
        .map_err(windows_error)?;
        let mut glyph_metrics = vec![DWRITE_GLYPH_METRICS::default(); codepoints.len()];
        // SAFETY: glyphs holds `count` entries and glyph_metrics has matching storage.
        unsafe {
            face.face.GetDesignGlyphMetrics(
                glyphs.as_ptr(),
                count,
                glyph_metrics.as_mut_ptr(),
                false,
            )
        }
        .map_err(windows_error)?;
        let design_advances = glyph_metrics
            .iter()
            .map(|metric| metric.advanceWidth)
            .collect();
        Ok(GlyphData {
            glyphs,
            design_advances,
        })
    }

    /// Makes sure the reusable GDI bitmap render target has at least `width` x `height` pixels.
    pub fn ensure_target(&mut self, width: u32, height: u32) -> Result<(), TextError> {
        if width == 0 || height == 0 {
            return Err(invalid_argument("bitmap dimensions must be non-zero"));
        }
        if let Some(target) = self.target.as_mut() {
            if target.width == width && target.height == height {
                return Ok(());
            }
            // SAFETY: target.base is a live bitmap render target; Resize reallocates its bitmap.
            unsafe { target.base.Resize(width, height) }.map_err(windows_error)?;
            target.width = width;
            target.height = height;
            return Ok(());
        }
        // SAFETY: factory is a live DirectWrite factory.
        let interop = unsafe { self.factory.GetGdiInterop() }.map_err(windows_error)?;
        // SAFETY: a null HDC lets DirectWrite create its own memory DC of the requested size.
        let base = unsafe { interop.CreateBitmapRenderTarget(None, width, height) }
            .map_err(windows_error)?;
        // SAFETY: base is a live COM object; SetPixelsPerDip only stores a float.
        unsafe { base.SetPixelsPerDip(self.pixels_per_dip) }.map_err(windows_error)?;
        // Grayscale antialiasing avoids coloured fringes when coverage is sampled as alpha.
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

    /// Fills the whole target bitmap with `background_rgb` (`0x00RRGGBB`).
    pub fn fill_background(&self, background_rgb: u32) -> Result<(), TextError> {
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| TextError::Backend("render target was not created".to_owned()))?;
        // SAFETY: target owns a live GDI memory DC and a live brush is created and deleted here.
        unsafe {
            let dc = target.base.GetMemoryDC();
            let brush = CreateSolidBrush(colorref_from_rgb(background_rgb));
            if brush.0.is_null() {
                return Err(TextError::Backend(
                    "failed to create background brush".to_owned(),
                ));
            }
            let rect = RECT {
                left: 0,
                top: 0,
                right: target.width as i32,
                bottom: target.height as i32,
            };
            let _ = FillRect(dc, &rect, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
        Ok(())
    }

    /// Draws one glyph run with glyph advances and no shaping offsets.
    ///
    /// `start_x` and `baseline_y` are in the render target's DIPs; `em_size` is in DIPs as well.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_glyph_run(
        &self,
        face: &IDWriteFontFace,
        em_size: f32,
        start_x: f32,
        baseline_y: f32,
        glyphs: &[u16],
        advances: &[f32],
        color_rgb: u32,
    ) -> Result<(), TextError> {
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| TextError::Backend("render target was not created".to_owned()))?;
        let glyph_count = match (u32::try_from(glyphs.len()), glyphs.len() == advances.len()) {
            (Ok(count), true) => count,
            _ => return Err(invalid_argument("glyph run arrays are inconsistent")),
        };
        if glyph_count == 0 {
            return Ok(());
        }
        let mut run = DWRITE_GLYPH_RUN {
            fontFace: ManuallyDrop::new(Some(face.clone())),
            fontEmSize: em_size,
            glyphCount: glyph_count,
            glyphIndices: glyphs.as_ptr(),
            glyphAdvances: advances.as_ptr(),
            glyphOffsets: std::ptr::null(),
            isSideways: BOOL::default(),
            bidiLevel: 0,
        };
        // SAFETY: glyphs and advances stay alive for the call, target and rendering_params are
        // live engine objects, and run's fontFace reference is released right below.
        let result = unsafe {
            target.base.DrawGlyphRun(
                start_x,
                baseline_y,
                DWRITE_MEASURING_MODE_NATURAL,
                &run,
                &self.rendering_params,
                colorref_from_rgb(color_rgb),
                None,
            )
        };
        // SAFETY: run.fontFace was initialised with ManuallyDrop::new(Some(face.clone())); taking
        // it moves the single AddRef back into normal ownership so it is always released once.
        let owned_face = unsafe { ManuallyDrop::take(&mut run.fontFace) };
        drop(owned_face);
        result.map_err(windows_error)
    }

    /// Copies the target bitmap into `pixels` as top-down BGRA bytes.
    pub fn read_bgra(&self, width: u32, height: u32, pixels: &mut [u8]) -> Result<(), TextError> {
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| TextError::Backend("render target was not created".to_owned()))?;
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|count| count.checked_mul(4))
            .ok_or_else(|| invalid_argument("bitmap dimensions overflow"))?;
        if pixels.len() != expected {
            return Err(invalid_argument("pixel buffer size mismatch"));
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>())
                    .map_err(|_| invalid_argument("BITMAPINFOHEADER too large"))?,
                biWidth: i32::try_from(width)
                    .map_err(|_| invalid_argument("bitmap width out of range"))?,
                // Negative height requests a top-down DIB so rows match texture upload order.
                biHeight: -i32::try_from(height)
                    .map_err(|_| invalid_argument("bitmap height out of range"))?,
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
        // SAFETY: target owns a live memory DC with its bitmap selected; GetDIBits writes exactly
        // width*height 32-bit pixels into the validated buffer.
        let lines = unsafe {
            let dc = target.base.GetMemoryDC();
            let object = GetCurrentObject(dc, OBJ_BITMAP);
            let bitmap = HBITMAP(object.0);
            GetDIBits(
                dc,
                bitmap,
                0,
                height,
                Some(pixels.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        if lines != height as i32 {
            return Err(TextError::BitmapDataUnavailable);
        }
        Ok(())
    }

    /// Reads the target bitmap as single-channel grayscale coverage (`max(B, G, R)`).
    ///
    /// Text is drawn white on a black background with grayscale antialiasing, so this is the
    /// glyph coverage in `0..=255`.
    pub fn read_coverage(
        &self,
        width: u32,
        height: u32,
        alpha: &mut [u8],
    ) -> Result<(), TextError> {
        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| invalid_argument("bitmap dimensions overflow"))?;
        if alpha.len() != pixel_count {
            return Err(invalid_argument("coverage buffer size mismatch"));
        }
        let mut bgra = vec![0u8; pixel_count * 4];
        self.read_bgra(width, height, &mut bgra)?;
        for (coverage, pixel) in alpha.iter_mut().zip(bgra.as_chunks::<4>().0.iter()) {
            *coverage = pixel[0].max(pixel[1]).max(pixel[2]);
        }
        Ok(())
    }
}

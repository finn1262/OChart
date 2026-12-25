//! Bridge between [`ochart_text`] and [`ochart_render`] text contracts.
//!
//! `ochart-render` and `ochart-text` were developed with separate, field-for-field compatible
//! text vocabularies. [`RenderTextBridge`] adapts any [`ochart_text::TextRasterizer`] (for
//! example `BitmapTextRasterizer` or `DirectWriteRasterizer`) to the
//! [`ochart_render::TextRasterizer`] trait expected by [`ochart_render::Renderer::build_frame`].

use ochart_render::{
    RasterizedText as RenderRasterizedText, TextError as RenderTextError,
    TextMetrics as RenderTextMetrics, TextRasterizer as RenderTextRasterizer,
    TextStyle as RenderTextStyle,
};
use ochart_text::{
    RasterizedText, TextError, TextMetrics, TextRasterizer, TextStyle as OchartTextStyle,
};

/// Converts an `ochart-text` style into the render crate's equivalent style.
pub fn to_render_style(style: &OchartTextStyle) -> RenderTextStyle {
    RenderTextStyle::new(
        style.family.clone(),
        style.size_px,
        style.weight,
        style.italic,
    )
}

/// Converts a render-crate style into an `ochart-text` style.
pub fn to_text_style(style: &RenderTextStyle) -> OchartTextStyle {
    OchartTextStyle {
        family: style.family.clone(),
        size_px: style.size_px,
        weight: style.weight,
        italic: style.italic,
    }
}

/// Converts `ochart-text` metrics into render metrics.
pub fn to_render_metrics(metrics: TextMetrics) -> RenderTextMetrics {
    RenderTextMetrics {
        width: metrics.width,
        height: metrics.height,
        ascent: metrics.ascent,
        descent: metrics.descent,
        line_height: metrics.line_height,
    }
}

/// Converts `ochart-text` rasterized coverage into the render representation.
pub fn to_render_rasterized(text: RasterizedText) -> RenderRasterizedText {
    RenderRasterizedText {
        width: text.width,
        height: text.height,
        offset_x: text.offset_x,
        offset_y: text.offset_y,
        baseline_y: text.baseline_y,
        alpha: text.alpha,
    }
}

/// Adapts any [`ochart_text::TextRasterizer`] to [`ochart_render::TextRasterizer`].
///
/// The bridge owns the wrapped rasterizer. To keep using a rasterizer stored elsewhere, wrap
/// a mutable borrow with [`BorrowedTextRasterizer`]:
///
/// ```
/// use ochart_render::{DisplayList, Renderer};
/// use ochart_text::BitmapTextRasterizer;
/// use ochart_ui::text_bridge::{BorrowedTextRasterizer, RenderTextBridge};
///
/// let mut rasterizer = BitmapTextRasterizer::new();
/// let mut renderer = Renderer::new();
/// let mut list = DisplayList::new();
/// list.fill_rect(ochart_render::Rect::new(0.0, 0.0, 40.0, 20.0), ochart_render::Color::WHITE);
/// let frame = renderer.build_frame(
///     &list,
///     64,
///     32,
///     ochart_render::Color::BLACK,
///     &mut RenderTextBridge::new(BorrowedTextRasterizer::new(&mut rasterizer)),
/// );
/// # let _ = frame;
/// ```
#[derive(Clone, Debug)]
pub struct RenderTextBridge<R> {
    inner: R,
}

impl<R> RenderTextBridge<R> {
    /// Wraps `inner`.
    pub fn new(inner: R) -> Self {
        Self { inner }
    }

    /// Borrows the wrapped rasterizer.
    pub fn inner(&self) -> &R {
        &self.inner
    }

    /// Mutably borrows the wrapped rasterizer.
    pub fn inner_mut(&mut self) -> &mut R {
        &mut self.inner
    }

    /// Returns the wrapped rasterizer.
    pub fn into_inner(self) -> R {
        self.inner
    }
}

impl<R: TextRasterizer> RenderTextRasterizer for RenderTextBridge<R> {
    fn measure_line(&mut self, text: &str, style: &RenderTextStyle) -> RenderTextMetrics {
        to_render_metrics(self.inner.measure_line(text, &to_text_style(style)))
    }

    fn rasterize_line(
        &mut self,
        text: &str,
        style: &RenderTextStyle,
    ) -> Result<RenderRasterizedText, RenderTextError> {
        self.inner
            .rasterize_line(text, &to_text_style(style))
            .map(to_render_rasterized)
            .map_err(|error: TextError| RenderTextError::new(error.to_string()))
    }
}

/// Adapter that lets [`RenderTextBridge`] wrap a mutable borrow of a text rasterizer.
pub struct BorrowedTextRasterizer<'a> {
    inner: &'a mut dyn TextRasterizer,
}

impl<'a> BorrowedTextRasterizer<'a> {
    /// Borrows `inner` for the lifetime of this adapter.
    pub fn new(inner: &'a mut dyn TextRasterizer) -> Self {
        Self { inner }
    }
}

impl TextRasterizer for BorrowedTextRasterizer<'_> {
    fn measure_line(&mut self, text: &str, style: &OchartTextStyle) -> TextMetrics {
        self.inner.measure_line(text, style)
    }

    fn rasterize_line(
        &mut self,
        text: &str,
        style: &OchartTextStyle,
    ) -> Result<RasterizedText, TextError> {
        self.inner.rasterize_line(text, style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_render::{Color, DisplayList, Rect, Renderer, rasterize};
    use ochart_text::BitmapTextRasterizer;

    #[test]
    fn bridge_rasterizes_text_through_renderer() {
        let mut rasterizer = BitmapTextRasterizer::new();
        let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut rasterizer));
        let style = OchartTextStyle {
            family: String::from("Segoe UI"),
            size_px: 16.0,
            weight: 600,
            italic: false,
        };
        let render_style = to_render_style(&style);
        assert_eq!(render_style.size_px, 16.0);
        assert_eq!(render_style.weight, 600);
        assert_eq!(to_text_style(&render_style), style);
        let metrics = RenderTextRasterizer::measure_line(&mut bridge, "AB", &render_style);
        assert!(metrics.width > 0.0 && metrics.line_height > 0.0);
        let rasterized = RenderTextRasterizer::rasterize_line(&mut bridge, "AB", &render_style)
            .expect("rasterize");
        assert!(rasterized.is_valid());

        let mut list = DisplayList::new();
        list.fill_rect(Rect::new(0.0, 0.0, 64.0, 32.0), Color::BLACK);
        list.text(4.0, 4.0, "AB", render_style, Color::WHITE);
        let mut renderer = Renderer::new();
        let frame = renderer.build_frame(&list, 64, 32, Color::BLACK, &mut bridge);
        frame.validate().expect("valid frame");
        let image = rasterize(&frame, 64, 32);
        assert!(
            image
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[0] > 100)
        );
        let _ = bridge.inner();
        let _ = bridge.inner_mut();
        let owned = RenderTextBridge::new(BitmapTextRasterizer::new());
        let _ = owned.into_inner();
    }

    #[test]
    fn bridge_maps_errors() {
        struct Failing;
        impl TextRasterizer for Failing {
            fn measure_line(&mut self, _text: &str, _style: &OchartTextStyle) -> TextMetrics {
                TextMetrics::default()
            }
            fn rasterize_line(
                &mut self,
                _text: &str,
                _style: &OchartTextStyle,
            ) -> Result<RasterizedText, TextError> {
                Err(TextError::Backend(String::from("boom")))
            }
        }
        let mut bridge = RenderTextBridge::new(Failing);
        let style = RenderTextStyle::default();
        let error =
            RenderTextRasterizer::rasterize_line(&mut bridge, "x", &style).expect_err("must fail");
        assert!(error.message().contains("boom"));
        let _ = to_render_metrics(TextMetrics::default());
    }
}

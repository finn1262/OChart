//! Headless helpers shared by tests and documentation examples: CPU rendering of a
//! [`UiOutput`] with the deterministic bitmap text rasterizer.

use ochart_render::{Renderer, RgbaImage};
use ochart_text::BitmapTextRasterizer;
use ochart_ui::UiOutput;
use ochart_ui::text_bridge::{BorrowedTextRasterizer, RenderTextBridge};

/// Builds a [`DrawFrame`](ochart_gfx::DrawFrame) and rasterizes it on the CPU with
/// [`BitmapTextRasterizer`]; used by goldens and headless tests.
pub fn render_output_cpu(output: &UiOutput) -> RgbaImage {
    let mut renderer = Renderer::new();
    let mut text = BitmapTextRasterizer::new();
    let frame = {
        let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut text));
        renderer.build_frame(
            &output.display_list,
            output.size.0,
            output.size.1,
            output.clear,
            &mut bridge,
        )
    };
    ochart_render::rasterize(&frame, output.size.0, output.size.1)
}

/// Renders a plain display list at `width` x `height` with a clear color.
pub fn render_list_cpu(
    list: &ochart_render::DisplayList,
    width: u32,
    height: u32,
    clear: ochart_render::Color,
) -> RgbaImage {
    let mut renderer = Renderer::new();
    let mut text = BitmapTextRasterizer::new();
    let frame = {
        let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut text));
        renderer.build_frame(list, width, height, clear, &mut bridge)
    };
    ochart_render::rasterize(&frame, width, height)
}

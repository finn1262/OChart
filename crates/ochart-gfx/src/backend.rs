//! Backend contract implemented by GPU backends.

use crate::error::GfxError;
use crate::frame::DrawFrame;

/// A GPU backend that renders [`DrawFrame`]s into a window-sized surface.
///
/// The caller owns frame pacing: [`GfxBackend::render`] records and submits one frame,
/// [`GfxBackend::present`] flips the swap chain. A [`GfxError::is_device_lost`] failure from any
/// method means the backend must be dropped and rebuilt before drawing again. Implementations
/// never panic on malformed frames; they validate and return [`GfxError`].
pub trait GfxBackend {
    /// Resizes the output surface to `width` x `height` physical pixels.
    ///
    /// A zero width or height is a no-op (minimized window).
    fn resize(&mut self, width: u32, height: u32) -> Result<(), GfxError>;

    /// Validates `frame`, uploads its textures and records its batches into the current surface.
    fn render(&mut self, frame: &DrawFrame) -> Result<(), GfxError>;

    /// Presents the rendered frame to the window.
    fn present(&mut self) -> Result<(), GfxError>;
}

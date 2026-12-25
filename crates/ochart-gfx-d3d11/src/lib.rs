//! OChart Direct3D 11 + DXGI GPU backend.
//!
//! Two renderers share this backend crate:
//!
//! - [`D3d11Backend`]: the generic 2D renderer that implements [`ochart_gfx::GfxBackend`] and
//!   consumes [`ochart_gfx::DrawFrame`]s from `ochart-render` (pixel-space triangles, solid or
//!   `R8_UNORM` alpha-mask textured batches, scissor rectangles, resize, present, device-lost
//!   recovery).
//! - [`Renderer`]: the M0 spike A instanced 100,000-candle renderer kept intact for the
//!   `ochart spike-a` benchmark command.
//!
//! HLSL for both pipelines is embedded and compiled at runtime through `d3dcompiler_47.dll`
//! with strictness enabled, optimization level 3 and warnings treated as errors.
//!
//! # Duplicate type names
//!
//! The crate root keeps re-exporting the M0 spike API: [`GfxError`], [`TextureUpload`],
//! [`AxisTextures`], [`FrameRequest`], [`CandleInstance`], [`PixelRect`] and [`Renderer`] are
//! the spike renderer's own types. [`D3d11Backend`] instead implements the generic
//! [`ochart_gfx::GfxBackend`] contract and uses [`ochart_gfx::GfxError`],
//! [`ochart_gfx::TextureUpload`] and [`ochart_gfx::DrawFrame`]. Both error types expose
//! `is_device_lost()` and implement `std::error::Error`. [`BackendInfo`] is shared by both
//! renderers. Import the `ochart_gfx` types when driving [`D3d11Backend`] directly; the two
//! spike names are kept only so `apps/ochart`'s `spike-a` command continues to compile.

mod backend;
mod device;
mod renderer;
mod shader;

pub use backend::D3d11Backend;
pub use renderer::{
    AxisTextures, BackendInfo, CandleInstance, FrameRequest, GfxError, PixelRect, Renderer,
    TextureUpload,
};

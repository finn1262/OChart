//! OChart Direct3D 11 + DXGI GPU backend.
//!
//! M0 spike scope (issue #3): Win32 swap-chain presentation, an own HLSL pipeline that draws
//! 100,000 instanced candlesticks with a grid, textured DirectWrite axis strips, resize and
//! device-lost rebuild. The production GPU HAL contracts and renderer architecture arrive in M1.

mod renderer;
mod shader;

pub use renderer::{
    AxisTextures, BackendInfo, CandleInstance, FrameRequest, GfxError, PixelRect, Renderer,
    TextureUpload,
};

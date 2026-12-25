//! OChart GPU hardware-abstraction contracts.
//!
//! This crate is pure data and traits: it has no backend implementation, no OS calls and no
//! dependencies. The Direct3D 11 backend in `ochart-gfx-d3d11` consumes a [`DrawFrame`] emitted
//! by the `ochart-render` display-list interpreter, and the CPU reference rasterizer in
//! `ochart-render` consumes the same frame so goldens stay deterministic on any runner.
//!
//! Coordinates are in physical pixels with the origin at the top-left corner and `y` growing
//! downward. Colors are straight-alpha RGBA in `0.0..=1.0`. Alpha-mask textures store one
//! coverage byte per pixel; the final texel alpha is `vertex.color.a * coverage`.

#![forbid(unsafe_code)]

mod backend;
mod error;
mod frame;

pub use backend::GfxBackend;
pub use error::{GfxError, GfxErrorKind};
pub use frame::{Batch, DrawFrame, Scissor, TextureId, TextureUpload, Vertex};

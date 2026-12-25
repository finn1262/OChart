//! OChart DirectWrite text backend.
//!
//! M0 spike scope: rasterize crisp labels through DirectWrite glyph runs onto an opaque BGRA
//! bitmap that the Direct3D 11 spike uploads as an axis-strip texture. Production shaping, the
//! text-layout contract and the runtime glyph atlas arrive with M1.

mod labels;

pub use labels::{LabelRenderer, TextAlign, TextCanvas, TextError, TextLabel};

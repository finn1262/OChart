//! Frame data submitted to a [`crate::GfxBackend`]: vertices, batches, scissor rects and
//! single-channel alpha-mask textures.

use std::collections::HashSet;

use crate::error::{GfxError, GfxErrorKind};

/// Identifier of an alpha-mask texture inside one [`DrawFrame`].
///
/// A texture id must be unique within a frame and its content must stay stable for as long as a
/// backend may cache it by id. The renderer never reuses a retired id.
pub type TextureId = u32;

/// One triangle-list vertex in physical pixel coordinates.
///
/// `x`/`y` are pixel positions (top-left origin, y down), `u`/`v` are normalized texture
/// coordinates and `color` is straight-alpha RGBA in `0.0..=1.0`. For untextured batches only
/// `color` contributes; for textured batches the sampled alpha coverage multiplies
/// `color[3]` and the RGB channels tint the coverage.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vertex {
    /// Horizontal pixel coordinate.
    pub x: f32,
    /// Vertical pixel coordinate.
    pub y: f32,
    /// Horizontal texture coordinate (`0.0` at the left edge, `1.0` at the right edge).
    pub u: f32,
    /// Vertical texture coordinate (`0.0` at the top edge, `1.0` at the bottom edge).
    pub v: f32,
    /// Straight-alpha RGBA vertex color, each channel in `0.0..=1.0`.
    pub color: [f32; 4],
}

/// Integer pixel scissor rectangle applied to a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Scissor {
    /// Left edge in pixels.
    pub x: i32,
    /// Top edge in pixels.
    pub y: i32,
    /// Width in pixels; non-positive values clip everything.
    pub width: i32,
    /// Height in pixels; non-positive values clip everything.
    pub height: i32,
}

impl Scissor {
    /// Creates a scissor rectangle from its top-left corner and size.
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// True when the rectangle cannot contain any pixel.
    pub const fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    /// Right edge, saturating at `i32::MAX`.
    pub const fn right(&self) -> i32 {
        self.x.saturating_add(self.width)
    }

    /// Bottom edge, saturating at `i32::MAX`.
    pub const fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height)
    }
}

/// A contiguous run of triangles sharing one texture and one scissor state.
///
/// `vertices` is a triangle list, so its length must be a multiple of three. `texture: None`
/// draws solid vertex colors; `scissor: None` draws unclipped.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    /// Alpha-mask texture sampled by this batch, or `None` for solid color triangles.
    pub texture: Option<TextureId>,
    /// Scissor rectangle in pixels, or `None` for the full viewport.
    pub scissor: Option<Scissor>,
    /// Triangle-list vertices.
    pub vertices: Vec<Vertex>,
}

/// Single-channel alpha-mask texture uploaded with a frame.
///
/// `alpha` holds `width * height` row-major coverage bytes (`0` transparent, `255` opaque).
/// Backends sample it as an `R8_UNORM` texture and tint the coverage with the vertex color.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureUpload {
    /// Texture identifier referenced by [`Batch::texture`].
    pub id: TextureId,
    /// Width in pixels; must be non-zero.
    pub width: u32,
    /// Height in pixels; must be non-zero.
    pub height: u32,
    /// Row-major coverage bytes, `width * height` long.
    pub alpha: Vec<u8>,
}

impl TextureUpload {
    /// Checks that dimensions are non-zero and `alpha.len() == width * height`.
    pub fn validate(&self) -> Result<(), GfxError> {
        if self.width == 0 || self.height == 0 {
            return Err(GfxError::new(
                GfxErrorKind::Other,
                format!("texture {} has a zero dimension", self.id),
            ));
        }
        let expected = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or_else(|| {
                GfxError::new(
                    GfxErrorKind::Other,
                    format!("texture {} dimensions overflow", self.id),
                )
            })?;
        if self.alpha.len() != expected {
            return Err(GfxError::new(
                GfxErrorKind::Other,
                format!(
                    "texture {} has {} coverage bytes, expected {expected}",
                    self.id,
                    self.alpha.len()
                ),
            ));
        }
        Ok(())
    }
}

/// Complete description of one frame: viewport, clear color, texture uploads and batches.
///
/// Batches are drawn in order and must reference textures present in [`DrawFrame::textures`].
#[derive(Debug, Clone, PartialEq)]
pub struct DrawFrame {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA clear color in `0.0..=1.0`.
    pub clear: [f32; 4],
    /// Alpha-mask textures referenced by this frame's batches.
    pub textures: Vec<TextureUpload>,
    /// Batches in painter's order.
    pub batches: Vec<Batch>,
}

impl DrawFrame {
    /// Validates dimensions, colors, texture uploads, triangle counts and texture references.
    pub fn validate(&self) -> Result<(), GfxError> {
        if self.width == 0 || self.height == 0 {
            return Err(GfxError::new(
                GfxErrorKind::Other,
                "frame dimensions must be non-zero",
            ));
        }
        if self.clear.iter().any(|channel| !channel.is_finite()) {
            return Err(GfxError::new(
                GfxErrorKind::Other,
                "frame clear color must be finite",
            ));
        }

        let mut texture_ids = HashSet::with_capacity(self.textures.len());
        for texture in &self.textures {
            texture.validate()?;
            if !texture_ids.insert(texture.id) {
                return Err(GfxError::new(
                    GfxErrorKind::Other,
                    format!("duplicate texture id {}", texture.id),
                ));
            }
        }

        for (index, batch) in self.batches.iter().enumerate() {
            if batch.vertices.len() % 3 != 0 {
                return Err(GfxError::new(
                    GfxErrorKind::Other,
                    format!(
                        "batch {index} has {} vertices, not a multiple of three",
                        batch.vertices.len()
                    ),
                ));
            }
            if let Some(texture) = batch.texture
                && !texture_ids.contains(&texture)
            {
                return Err(GfxError::new(
                    GfxErrorKind::Other,
                    format!("batch {index} references missing texture {texture}"),
                ));
            }
            for vertex in &batch.vertices {
                let finite = vertex.x.is_finite()
                    && vertex.y.is_finite()
                    && vertex.u.is_finite()
                    && vertex.v.is_finite()
                    && vertex.color.iter().all(|channel| channel.is_finite());
                if !finite {
                    return Err(GfxError::new(
                        GfxErrorKind::Other,
                        format!("batch {index} contains a non-finite vertex"),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Looks up an uploaded texture by id.
    pub fn texture(&self, id: TextureId) -> Option<&TextureUpload> {
        self.textures.iter().find(|texture| texture.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertex(x: f32) -> Vertex {
        Vertex {
            x,
            y: 1.0,
            u: 0.0,
            v: 0.0,
            color: [1.0, 0.5, 0.25, 1.0],
        }
    }

    fn valid_frame() -> DrawFrame {
        DrawFrame {
            width: 16,
            height: 8,
            clear: [0.1, 0.2, 0.3, 1.0],
            textures: vec![TextureUpload {
                id: 7,
                width: 2,
                height: 2,
                alpha: vec![0, 64, 128, 255],
            }],
            batches: vec![
                Batch {
                    texture: None,
                    scissor: Some(Scissor::new(1, 2, 3, 4)),
                    vertices: vec![vertex(0.0), vertex(4.0), vertex(0.0)],
                },
                Batch {
                    texture: Some(7),
                    scissor: None,
                    vertices: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn vertex_layout_is_packed_for_gpu_upload() {
        assert_eq!(std::mem::size_of::<Vertex>(), 32);
        assert_eq!(std::mem::offset_of!(Vertex, color), 16);
    }

    #[test]
    fn scissor_edges_saturate() {
        let scissor = Scissor::new(10, 20, 30, 40);
        assert_eq!(scissor.right(), 40);
        assert_eq!(scissor.bottom(), 60);
        assert!(!scissor.is_empty());
        assert!(Scissor::new(0, 0, 0, 10).is_empty());
        assert!(Scissor::new(0, 0, 10, -1).is_empty());
        let extreme = Scissor::new(i32::MAX - 1, i32::MAX - 1, 10, 10);
        assert_eq!(extreme.right(), i32::MAX);
        assert_eq!(extreme.bottom(), i32::MAX);
    }

    #[test]
    fn valid_frame_passes_and_looks_up_textures() {
        let frame = valid_frame();
        frame.validate().expect("frame is valid");
        let texture = frame.texture(7).expect("texture exists");
        assert_eq!(texture.alpha, vec![0, 64, 128, 255]);
        assert!(frame.texture(8).is_none());
    }

    #[test]
    fn rejects_zero_dimensions_and_non_finite_clear() {
        let mut frame = valid_frame();
        frame.width = 0;
        assert!(frame.validate().is_err());

        let mut frame = valid_frame();
        frame.height = 0;
        assert!(frame.validate().is_err());

        let mut frame = valid_frame();
        frame.clear[2] = f32::NAN;
        let error = frame.validate().expect_err("NaN clear color rejected");
        assert_eq!(error.kind(), GfxErrorKind::Other);
    }

    #[test]
    fn rejects_invalid_textures_and_duplicate_ids() {
        let mut frame = valid_frame();
        frame.textures[0].width = 0;
        assert!(frame.validate().is_err());

        let mut frame = valid_frame();
        frame.textures[0].alpha.pop();
        assert!(frame.validate().is_err());

        let mut frame = valid_frame();
        let duplicate = frame.textures[0].clone();
        frame.textures.push(duplicate);
        let error = frame.validate().expect_err("duplicate texture id rejected");
        assert!(error.message().contains("duplicate texture id 7"));
    }

    #[test]
    fn rejects_malformed_batches() {
        let mut frame = valid_frame();
        frame.batches[0].vertices.pop();
        assert!(frame.validate().is_err());

        let mut frame = valid_frame();
        frame.batches[0].texture = Some(99);
        assert!(frame.validate().is_err());

        let mut frame = valid_frame();
        frame.batches[0].vertices[1] = vertex(f32::INFINITY);
        assert!(frame.validate().is_err());

        let mut frame = valid_frame();
        frame.batches[0].vertices[1] = Vertex {
            color: [0.0, f32::NAN, 0.0, 1.0],
            ..vertex(0.0)
        };
        assert!(frame.validate().is_err());
    }

    #[test]
    fn texture_upload_overflow_is_reported() {
        let texture = TextureUpload {
            id: 1,
            width: u32::MAX,
            height: u32::MAX,
            alpha: Vec::new(),
        };
        assert!(texture.validate().is_err());
    }
}

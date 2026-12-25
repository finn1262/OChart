//! CPU reference rasterizer: interprets a [`DrawFrame`] into an [`RgbaImage`].
//!
//! The rasterizer mirrors the Direct3D 11 2D backend: pixel-space vertices, triangle lists,
//! straight-alpha blending, per-batch scissor rectangles, bilinear sampling of single-channel
//! alpha-mask textures (missing textures behave as opaque white) and a top-left fill rule so
//! shared triangle edges are blended exactly once. It is deterministic and used for visual
//! goldens on any machine without a GPU.

use std::collections::HashMap;
use std::path::Path;

use ochart_gfx::{DrawFrame, Scissor, TextureId, TextureUpload, Vertex};

use crate::png::encode_png;

/// Straight-alpha RGBA image with a top-left origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Row-major RGBA bytes (`width * height * 4`).
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    /// Returns the RGBA value at `(x, y)`, or `None` when out of bounds.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let width = usize::try_from(self.width).ok()?;
        let height = usize::try_from(self.height).ok()?;
        let expected = width.checked_mul(height)?.checked_mul(4)?;
        if self.pixels.len() != expected {
            return None;
        }
        let index = (usize::try_from(y)
            .ok()?
            .checked_mul(width)?
            .checked_add(usize::try_from(x).ok()?))?
        .checked_mul(4)?;
        let slice = self.pixels.get(index..index.checked_add(4)?)?;
        Some([slice[0], slice[1], slice[2], slice[3]])
    }

    /// Encodes this image as PNG with the crate's stored-deflate encoder.
    pub fn encode_png(&self) -> Vec<u8> {
        encode_png(self.width, self.height, &self.pixels)
    }

    /// Writes this image to `path` as a PNG file.
    pub fn save_png(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        std::fs::write(path, self.encode_png())
    }
}

/// Rasterizes `frame` into a `width` x `height` straight-alpha RGBA image.
///
/// The output size normally equals `frame.width` x `frame.height`; if they differ, pixel
/// coordinates stay in frame space and everything outside the output size is clipped. The image
/// starts filled with `frame.clear`. Malformed textures fall back to opaque coverage, malformed
/// vertices and trailing non-triangle vertices are skipped, duplicate texture ids use the last
/// upload, and oversized dimensions yield an empty image instead of panicking.
pub fn rasterize(frame: &DrawFrame, width: u32, height: u32) -> RgbaImage {
    let Some(pixel_count) = usize::try_from(width).ok().and_then(|width| {
        usize::try_from(height)
            .ok()
            .and_then(|height| width.checked_mul(height))
    }) else {
        return RgbaImage {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
    };
    let Some(byte_len) = pixel_count.checked_mul(4) else {
        return RgbaImage {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
    };
    let mut pixels = Vec::new();
    if pixels.try_reserve_exact(byte_len).is_err() {
        return RgbaImage {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
    }
    pixels.resize(byte_len, 0);
    let clear = [
        to_u8(frame.clear[0]),
        to_u8(frame.clear[1]),
        to_u8(frame.clear[2]),
        to_u8(frame.clear[3]),
    ];
    for pixel in pixels.as_chunks_mut::<4>().0 {
        *pixel = clear;
    }

    if width == 0 || height == 0 {
        return RgbaImage {
            width,
            height,
            pixels,
        };
    }

    let mut textures: HashMap<TextureId, &TextureUpload> =
        HashMap::with_capacity(frame.textures.len());
    for texture in &frame.textures {
        textures.insert(texture.id, texture);
    }
    let target_width = width as usize;

    for batch in &frame.batches {
        let Some(clip) = ClipRect::for_scissor(batch.scissor, width, height) else {
            continue;
        };
        let texture = batch.texture.and_then(|id| textures.get(&id).copied());
        for triangle in batch.vertices.as_chunks::<3>().0 {
            if !triangle.iter().all(vertex_is_finite) {
                continue;
            }
            rasterize_triangle(&mut pixels, target_width, clip, triangle, texture);
        }
    }

    RgbaImage {
        width,
        height,
        pixels,
    }
}

#[derive(Clone, Copy)]
struct ClipRect {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl ClipRect {
    fn for_scissor(scissor: Option<Scissor>, width: u32, height: u32) -> Option<Self> {
        let mut left = 0i64;
        let mut top = 0i64;
        let mut right = i64::from(width);
        let mut bottom = i64::from(height);
        if let Some(scissor) = scissor {
            if scissor.width <= 0 || scissor.height <= 0 {
                return None;
            }
            let scissor_left = i64::from(scissor.x);
            let scissor_top = i64::from(scissor.y);
            let scissor_right = scissor_left + i64::from(scissor.width);
            let scissor_bottom = scissor_top + i64::from(scissor.height);
            left = left.max(scissor_left);
            top = top.max(scissor_top);
            right = right.min(scissor_right);
            bottom = bottom.min(scissor_bottom);
        }
        if right <= left || bottom <= top {
            return None;
        }
        Some(Self {
            left: left as u32,
            top: top as u32,
            right: right as u32,
            bottom: bottom as u32,
        })
    }
}

fn vertex_is_finite(vertex: &Vertex) -> bool {
    vertex.x.is_finite()
        && vertex.y.is_finite()
        && vertex.u.is_finite()
        && vertex.v.is_finite()
        && vertex.color.iter().all(|channel| channel.is_finite())
}

fn to_u8(value: f32) -> u8 {
    if value.is_finite() {
        (value.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        0
    }
}

fn is_top_left(ax: f32, ay: f32, bx: f32, by: f32) -> bool {
    let dx = f64::from(bx) - f64::from(ax);
    let dy = f64::from(by) - f64::from(ay);
    (dy == 0.0 && dx > 0.0) || dy < 0.0
}

fn edge_covers(edge_value: f64, top_left: bool) -> bool {
    edge_value > 0.0 || (edge_value == 0.0 && top_left)
}

fn interpolate(a: f32, b: f32, c: f32, weights: [f64; 3]) -> f32 {
    (weights[0] * f64::from(a) + weights[1] * f64::from(b) + weights[2] * f64::from(c)) as f32
}

fn rasterize_triangle(
    pixels: &mut [u8],
    target_width: usize,
    clip: ClipRect,
    vertices: &[Vertex; 3],
    texture: Option<&TextureUpload>,
) {
    let a = vertices[0];
    let mut b = vertices[1];
    let mut c = vertices[2];
    let (ax, ay) = (f64::from(a.x), f64::from(a.y));
    let (mut bx, mut by) = (f64::from(b.x), f64::from(b.y));
    let (mut cx, mut cy) = (f64::from(c.x), f64::from(c.y));
    let mut area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
    if !area.is_finite() || area == 0.0 {
        return;
    }
    if area < 0.0 {
        std::mem::swap(&mut b, &mut c);
        std::mem::swap(&mut bx, &mut cx);
        std::mem::swap(&mut by, &mut cy);
        area = -area;
    }

    let min_x = ax.min(bx).min(cx);
    let max_x = ax.max(bx).max(cx);
    let min_y = ay.min(by).min(cy);
    let max_y = ay.max(by).max(cy);
    let left = (min_x.floor() as i64).max(i64::from(clip.left));
    let top = (min_y.floor() as i64).max(i64::from(clip.top));
    let right = (max_x.ceil() as i64).min(i64::from(clip.right));
    let bottom = (max_y.ceil() as i64).min(i64::from(clip.bottom));
    if left >= right || top >= bottom {
        return;
    }

    let top_left_ab = is_top_left(a.x, a.y, b.x, b.y);
    let top_left_bc = is_top_left(b.x, b.y, c.x, c.y);
    let top_left_ca = is_top_left(c.x, c.y, a.x, a.y);
    let ab_dx = bx - ax;
    let ab_dy = by - ay;
    let bc_dx = cx - bx;
    let bc_dy = cy - by;
    let ca_dx = ax - cx;
    let ca_dy = ay - cy;

    for py in top..bottom {
        let sample_y = py as f64 + 0.5;
        for px in left..right {
            let sample_x = px as f64 + 0.5;
            let e_ab = ab_dx * (sample_y - ay) - ab_dy * (sample_x - ax);
            if !edge_covers(e_ab, top_left_ab) {
                continue;
            }
            let e_bc = bc_dx * (sample_y - by) - bc_dy * (sample_x - bx);
            if !edge_covers(e_bc, top_left_bc) {
                continue;
            }
            let e_ca = ca_dx * (sample_y - cy) - ca_dy * (sample_x - cx);
            if !edge_covers(e_ca, top_left_ca) {
                continue;
            }
            let weights = [e_bc / area, e_ca / area, e_ab / area];
            let coverage = match texture {
                Some(texture) => {
                    let u = interpolate(a.u, b.u, c.u, weights);
                    let v = interpolate(a.v, b.v, c.v, weights);
                    sample_alpha(texture, u, v)
                }
                None => 1.0,
            };
            let src_alpha = interpolate(a.color[3], b.color[3], c.color[3], weights) * coverage;
            let index = (py as usize * target_width + px as usize) * 4;
            let Some(pixel) = pixels.get_mut(index..index + 4) else {
                continue;
            };
            blend_pixel(
                pixel,
                [
                    interpolate(a.color[0], b.color[0], c.color[0], weights),
                    interpolate(a.color[1], b.color[1], c.color[1], weights),
                    interpolate(a.color[2], b.color[2], c.color[2], weights),
                ],
                src_alpha,
            );
        }
    }
}

/// Bilinear sample of a single-channel texture with clamp-to-edge addressing.
///
/// Returns `1.0` when the texture upload is malformed or empty so it behaves like the solid
/// white texture bound by the GPU backend for untextured batches.
fn sample_alpha(texture: &TextureUpload, u: f32, v: f32) -> f32 {
    if !u.is_finite() || !v.is_finite() {
        return 0.0;
    }
    if texture.width == 0 || texture.height == 0 {
        return 1.0;
    }
    let (width, height) = (texture.width as usize, texture.height as usize);
    let Some(expected) = width.checked_mul(height) else {
        return 1.0;
    };
    if texture.alpha.len() != expected {
        return 1.0;
    }
    let fx = f64::from(u) * texture.width as f64 - 0.5;
    let fy = f64::from(v) * texture.height as f64 - 0.5;
    let x0 = fx.floor();
    let y0 = fy.floor();
    let tx = (fx - x0) as f32;
    let ty = (fy - y0) as f32;
    let (x0, y0) = (x0 as i64, y0 as i64);
    let fetch = |x: i64, y: i64| -> f32 {
        let cx = x.clamp(0, texture.width as i64 - 1) as usize;
        let cy = y.clamp(0, texture.height as i64 - 1) as usize;
        let index = cy * width + cx;
        f32::from(texture.alpha.get(index).copied().unwrap_or(255)) / 255.0
    };
    let top = fetch(x0, y0) + (fetch(x0 + 1, y0) - fetch(x0, y0)) * tx;
    let bottom = fetch(x0, y0 + 1) + (fetch(x0 + 1, y0 + 1) - fetch(x0, y0 + 1)) * tx;
    (top + (bottom - top) * ty).clamp(0.0, 1.0)
}

/// Blends straight-alpha source color into one destination pixel (straight-alpha storage).
fn blend_pixel(pixel: &mut [u8], source_rgb: [f32; 3], source_alpha: f32) {
    let source_alpha = if source_alpha.is_finite() {
        source_alpha.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if source_alpha <= 0.0 {
        return;
    }
    let inverse = 1.0 - source_alpha;
    let destination_alpha = f32::from(pixel[3]) / 255.0;
    let output_alpha = source_alpha + destination_alpha * inverse;
    if output_alpha <= 0.0 {
        pixel.fill(0);
        return;
    }
    for channel in 0..3 {
        let source = if source_rgb[channel].is_finite() {
            source_rgb[channel].clamp(0.0, 1.0)
        } else {
            0.0
        };
        let destination = f32::from(pixel[channel]) / 255.0;
        let output =
            (source * source_alpha + destination * destination_alpha * inverse) / output_alpha;
        pixel[channel] = to_u8(output);
    }
    pixel[3] = to_u8(output_alpha);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use ochart_gfx::Batch;

    fn vertex(x: f32, y: f32, color: [f32; 4]) -> Vertex {
        Vertex {
            x,
            y,
            u: 0.0,
            v: 0.0,
            color,
        }
    }

    fn quad(left: f32, top: f32, right: f32, bottom: f32, color: [f32; 4]) -> Vec<Vertex> {
        vec![
            vertex(left, top, color),
            vertex(right, top, color),
            vertex(right, bottom, color),
            vertex(left, top, color),
            vertex(right, bottom, color),
            vertex(left, bottom, color),
        ]
    }

    fn frame(width: u32, height: u32, clear: [f32; 4], batches: Vec<Batch>) -> DrawFrame {
        DrawFrame {
            width,
            height,
            clear,
            textures: Vec::new(),
            batches,
        }
    }

    fn solid_batch(scissor: Option<Scissor>, vertices: Vec<Vertex>) -> Batch {
        Batch {
            texture: None,
            scissor,
            vertices,
        }
    }

    const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

    #[test]
    fn clear_color_fills_the_image() {
        let f = frame(3, 2, [1.0, 0.5, 0.0, 1.0], Vec::new());
        let image = rasterize(&f, 3, 2);
        assert_eq!((image.width, image.height), (3, 2));
        assert_eq!(image.pixels.len(), 3 * 2 * 4);
        for y in 0..2 {
            for x in 0..3 {
                assert_eq!(image.pixel(x, y), Some([255, 128, 0, 255]));
            }
        }
        assert_eq!(image.pixel(3, 0), None);
        assert_eq!(image.pixel(0, 2), None);
    }

    #[test]
    fn opaque_quad_covers_exact_pixel_centers() {
        let batch = solid_batch(None, quad(2.0, 2.0, 4.0, 4.0, WHITE));
        let f = frame(6, 6, BLACK, vec![batch]);
        let image = rasterize(&f, 6, 6);
        for y in 0..6 {
            for x in 0..6 {
                let expected = if (2..4).contains(&x) && (2..4).contains(&y) {
                    [255, 255, 255, 255]
                } else {
                    [0, 0, 0, 255]
                };
                assert_eq!(image.pixel(x, y), Some(expected), "pixel ({x}, {y})");
            }
        }
    }

    #[test]
    fn fractional_edges_round_to_pixel_centers_without_aa() {
        // Covers pixel centers at x = 1.5 and 2.5, not 0.5 or 3.5.
        let batch = solid_batch(None, quad(1.25, 1.25, 3.25, 2.75, WHITE));
        let f = frame(5, 4, BLACK, vec![batch]);
        let image = rasterize(&f, 5, 4);
        assert_eq!(image.pixel(0, 1), Some([0, 0, 0, 255]));
        assert_eq!(image.pixel(1, 1), Some([255, 255, 255, 255]));
        assert_eq!(image.pixel(2, 1), Some([255, 255, 255, 255]));
        assert_eq!(image.pixel(3, 1), Some([0, 0, 0, 255]));
        assert_eq!(image.pixel(1, 2), Some([255, 255, 255, 255]));
        assert_eq!(image.pixel(1, 3), Some([0, 0, 0, 255]));
    }

    #[test]
    fn scissor_clips_batches_and_handles_edges() {
        let batch = solid_batch(
            Some(Scissor::new(3, 3, 10, 10)),
            quad(0.0, 0.0, 6.0, 6.0, WHITE),
        );
        let f = frame(6, 6, BLACK, vec![batch]);
        let image = rasterize(&f, 6, 6);
        for y in 0..6 {
            for x in 0..6 {
                let expected = if x >= 3 && y >= 3 {
                    [255, 255, 255, 255]
                } else {
                    [0, 0, 0, 255]
                };
                assert_eq!(image.pixel(x, y), Some(expected), "pixel ({x}, {y})");
            }
        }

        let empty_scissors = [
            Some(Scissor::new(0, 0, 0, 5)),
            Some(Scissor::new(0, 0, 5, -1)),
            Some(Scissor::new(-10, -10, 5, 5)),
            Some(Scissor::new(10, 10, 5, 5)),
        ];
        for scissor in empty_scissors {
            let f = frame(
                6,
                6,
                BLACK,
                vec![solid_batch(scissor, quad(0.0, 0.0, 6.0, 6.0, WHITE))],
            );
            let image = rasterize(&f, 6, 6);
            assert!(
                image
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| *pixel == [0, 0, 0, 255])
            );
        }

        // A negative origin clips to the portion intersecting the target.
        let f = frame(
            6,
            6,
            BLACK,
            vec![solid_batch(
                Some(Scissor::new(-2, -2, 3, 4)),
                quad(0.0, 0.0, 6.0, 6.0, WHITE),
            )],
        );
        let image = rasterize(&f, 6, 6);
        assert_eq!(image.pixel(0, 0), Some([255, 255, 255, 255]));
        assert_eq!(image.pixel(0, 1), Some([255, 255, 255, 255]));
        assert_eq!(image.pixel(1, 1), Some([0, 0, 0, 255]));
        assert_eq!(image.pixel(0, 2), Some([0, 0, 0, 255]));

        // Extreme scissor values saturate or clip away without overflow or panics.
        let extreme_scissors = [
            Scissor::new(i32::MIN, i32::MIN, 3, 4),
            Scissor::new(i32::MAX - 1, i32::MAX - 1, 100, 100),
            Scissor::new(i32::MAX, 0, i32::MAX, 6),
        ];
        for scissor in extreme_scissors {
            let f = frame(
                6,
                6,
                BLACK,
                vec![solid_batch(Some(scissor), quad(0.0, 0.0, 6.0, 6.0, WHITE))],
            );
            let image = rasterize(&f, 6, 6);
            assert!(
                image
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| *pixel == [0, 0, 0, 255])
            );
        }
    }

    #[test]
    fn top_left_rule_blends_shared_edges_exactly_once() {
        // Two triangles forming a quad with straight alpha 0.5 over a transparent black clear.
        // Any pixel covered by both triangles would be blended twice and differ.
        let color = [1.0, 0.5, 0.25, 0.5];
        let batch = solid_batch(None, quad(1.0, 1.0, 5.0, 5.0, color));
        let clear = [0.0, 0.0, 0.0, 0.0];
        let f = frame(6, 6, clear, vec![batch]);
        let image = rasterize(&f, 6, 6);
        // Straight-alpha result over transparent: RGB stays the source color, alpha is 0.5.
        let center = image.pixel(3, 3).expect("center pixel");
        assert_eq!(center[3], 128);
        assert_eq!(&center[..3], &[255, 128, 64]);
        for y in 1..5 {
            for x in 1..5 {
                assert_eq!(image.pixel(x, y), Some(center), "pixel ({x}, {y})");
            }
        }
        // Outside the quad nothing was blended.
        assert_eq!(image.pixel(0, 0), Some([0, 0, 0, 0]));
        assert_eq!(image.pixel(5, 5), Some([0, 0, 0, 0]));
    }

    #[test]
    fn opaque_red_plus_half_blue_blends_to_purple() {
        let red = solid_batch(None, quad(0.0, 0.0, 2.0, 2.0, [1.0, 0.0, 0.0, 1.0]));
        let blue = solid_batch(None, quad(0.0, 0.0, 2.0, 2.0, [0.0, 0.0, 1.0, 0.5]));
        let f = frame(2, 2, [0.0, 0.0, 0.0, 0.0], vec![red, blue]);
        let image = rasterize(&f, 2, 2);
        // out_a = 1; out_r = 0.5; out_g = 0; out_b = 0.5.
        assert_eq!(image.pixel(0, 0), Some([128, 0, 128, 255]));
        assert_eq!(image.pixel(1, 1), Some([128, 0, 128, 255]));
    }

    #[test]
    fn painter_order_is_preserved_across_batches() {
        let first = solid_batch(None, quad(0.0, 0.0, 2.0, 2.0, [1.0, 0.0, 0.0, 1.0]));
        let second = solid_batch(None, quad(0.0, 0.0, 2.0, 2.0, [0.0, 1.0, 0.0, 1.0]));
        let f = frame(2, 2, BLACK, vec![first, second]);
        let image = rasterize(&f, 2, 2);
        assert_eq!(image.pixel(0, 0), Some([0, 255, 0, 255]));
    }

    fn textured_batch(texture: TextureId, vertices: Vec<Vertex>) -> Batch {
        Batch {
            texture: Some(texture),
            scissor: None,
            vertices,
        }
    }

    fn textured_quad(left: f32, top: f32, right: f32, bottom: f32, color: [f32; 4]) -> Vec<Vertex> {
        vec![
            Vertex {
                x: left,
                y: top,
                u: 0.0,
                v: 0.0,
                color,
            },
            Vertex {
                x: right,
                y: top,
                u: 1.0,
                v: 0.0,
                color,
            },
            Vertex {
                x: left,
                y: bottom,
                u: 0.0,
                v: 1.0,
                color,
            },
            Vertex {
                x: right,
                y: top,
                u: 1.0,
                v: 0.0,
                color,
            },
            Vertex {
                x: right,
                y: bottom,
                u: 1.0,
                v: 1.0,
                color,
            },
            Vertex {
                x: left,
                y: bottom,
                u: 0.0,
                v: 1.0,
                color,
            },
        ]
    }

    #[test]
    fn texture_coverage_tints_by_vertex_color() {
        let texture = TextureUpload {
            id: 1,
            width: 2,
            height: 1,
            alpha: vec![0, 255],
        };
        let mut f = frame(
            2,
            1,
            BLACK,
            vec![textured_batch(
                1,
                textured_quad(0.0, 0.0, 2.0, 1.0, [1.0, 0.5, 0.25, 1.0]),
            )],
        );
        f.textures.push(texture);
        let image = rasterize(&f, 2, 1);
        // Pixel 0 samples texel 0 (alpha 0) -> stays black; pixel 1 samples texel 1 (opaque).
        assert_eq!(image.pixel(0, 0), Some([0, 0, 0, 255]));
        assert_eq!(image.pixel(1, 0), Some([255, 128, 64, 255]));
    }

    #[test]
    fn bilinear_sampling_interpolates_between_texels() {
        let texture = TextureUpload {
            id: 2,
            width: 2,
            height: 1,
            alpha: vec![0, 255],
        };
        // At u = 0.5 the sample lands exactly between the two texels.
        assert!((sample_alpha(&texture, 0.5, 0.0) - 0.5).abs() < 1e-6);
        // Clamp-to-edge: u < 0 and u > 1 return the border texel values.
        assert_eq!(sample_alpha(&texture, -1.0, 0.0), 0.0);
        assert_eq!(sample_alpha(&texture, 2.0, 0.0), 1.0);
        assert_eq!(sample_alpha(&texture, f32::NAN, 0.0), 0.0);

        // A 2x2 half-covered texture sampled at the center blends all four texels to 50%.
        let center = TextureUpload {
            id: 3,
            width: 2,
            height: 2,
            alpha: vec![0, 255, 255, 0],
        };
        assert!((sample_alpha(&center, 0.5, 0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn missing_or_malformed_textures_fall_back_to_opaque_white() {
        // Missing texture id.
        let f = frame(
            2,
            2,
            BLACK,
            vec![textured_batch(9, textured_quad(0.0, 0.0, 2.0, 2.0, WHITE))],
        );
        let image = rasterize(&f, 2, 2);
        assert_eq!(image.pixel(0, 0), Some([255, 255, 255, 255]));

        // Texture upload with mismatched alpha length.
        let mut f = frame(
            2,
            2,
            BLACK,
            vec![textured_batch(4, textured_quad(0.0, 0.0, 2.0, 2.0, WHITE))],
        );
        f.textures.push(TextureUpload {
            id: 4,
            width: 2,
            height: 2,
            alpha: vec![0, 0, 0],
        });
        let image = rasterize(&f, 2, 2);
        assert_eq!(image.pixel(0, 0), Some([255, 255, 255, 255]));
    }

    #[test]
    fn duplicate_texture_ids_use_the_last_upload() {
        let mut f = frame(
            1,
            1,
            BLACK,
            vec![textured_batch(1, textured_quad(0.0, 0.0, 1.0, 1.0, WHITE))],
        );
        f.textures.push(TextureUpload {
            id: 1,
            width: 1,
            height: 1,
            alpha: vec![0],
        });
        f.textures.push(TextureUpload {
            id: 1,
            width: 1,
            height: 1,
            alpha: vec![255],
        });
        let image = rasterize(&f, 1, 1);
        assert_eq!(image.pixel(0, 0), Some([255, 255, 255, 255]));
    }

    #[test]
    fn malformed_vertices_and_trailing_vertices_are_skipped() {
        let nan_triangle = vec![
            vertex(f32::NAN, 0.0, WHITE),
            vertex(2.0, 0.0, WHITE),
            vertex(0.0, 2.0, WHITE),
        ];
        // First triangle (2,2)-(4,2)-(4,4) is complete; the two trailing vertices that would
        // start a second triangle toward (0,0)-(0,5) must be ignored.
        let partial = vec![
            vertex(2.0, 2.0, WHITE),
            vertex(4.0, 2.0, WHITE),
            vertex(4.0, 4.0, WHITE),
            vertex(0.0, 0.0, WHITE),
            vertex(0.0, 5.0, WHITE),
        ];
        let f = frame(
            5,
            5,
            BLACK,
            vec![
                solid_batch(None, nan_triangle),
                solid_batch(None, partial),
                solid_batch(None, vec![vertex(0.0, 0.0, WHITE), vertex(4.0, 0.0, WHITE)]),
            ],
        );
        let image = rasterize(&f, 5, 5);
        assert_eq!(image.pixel(3, 2), Some([255, 255, 255, 255]));
        assert_eq!(image.pixel(1, 1), Some([0, 0, 0, 255]));
        assert_eq!(image.pixel(2, 3), Some([0, 0, 0, 255]));
    }

    #[test]
    fn output_size_can_differ_from_frame_size_and_clips() {
        let batch = solid_batch(None, quad(0.0, 0.0, 10.0, 10.0, WHITE));
        let f = frame(10, 10, BLACK, vec![batch]);
        let image = rasterize(&f, 4, 3);
        assert_eq!((image.width, image.height), (4, 3));
        assert_eq!(image.pixel(3, 2), Some([255, 255, 255, 255]));
        assert_eq!(image.pixel(4, 2), None);
    }

    #[test]
    fn oversized_or_zero_dimensions_are_safe() {
        let f = frame(
            4,
            4,
            BLACK,
            vec![solid_batch(None, quad(0.0, 0.0, 4.0, 4.0, WHITE))],
        );
        let zero = rasterize(&f, 0, 0);
        assert_eq!((zero.width, zero.height), (0, 0));
        assert!(zero.pixels.is_empty());

        let zero_width = rasterize(&f, 0, 4);
        assert_eq!((zero_width.width, zero_width.height), (0, 4));
        assert!(zero_width.pixels.is_empty());

        let overflow = rasterize(&f, u32::MAX, u32::MAX);
        assert_eq!((overflow.width, overflow.height), (0, 0));
        assert!(overflow.pixels.is_empty());
    }

    #[test]
    fn image_helpers_and_png_saving() {
        let f = frame(1, 1, Color::rgb(12, 34, 56).to_f32(), Vec::new());
        let image = rasterize(&f, 1, 1);
        assert_eq!(image.pixel(0, 0), Some([12, 34, 56, 255]));
        let png = image.encode_png();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");

        let path =
            std::env::temp_dir().join(format!("ochart-render-test-{}.png", std::process::id()));
        image.save_png(&path).expect("save PNG");
        let written = std::fs::read(&path).expect("read saved PNG");
        assert_eq!(written, png);
        let _ = std::fs::remove_file(&path);

        let broken = RgbaImage {
            width: 2,
            height: 2,
            pixels: vec![0, 0, 0],
        };
        assert_eq!(broken.pixel(0, 0), None);
    }
}

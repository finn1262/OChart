//! Display-list interpreter: converts a [`DisplayList`] into a backend-independent
//! [`DrawFrame`] with tessellated triangles, per-batch scissor rectangles and cached text
//! textures.

use std::collections::{HashMap, HashSet, VecDeque};

use ochart_gfx::{Batch, DrawFrame, Scissor, TextureId, TextureUpload, Vertex};

use crate::color::Color;
use crate::display_list::{DisplayItem, DisplayList};
use crate::geometry::Rect;
use crate::tessellate;
use crate::text::{self, RasterizedText, TextAlign, TextRasterizer, TextStyle};

/// Default number of cached text blocks kept by [`Renderer`].
pub const DEFAULT_TEXT_CACHE_CAPACITY: usize = 2048;
/// First texture id handed out for text atlases/bitmaps (never zero).
const FIRST_TEXTURE_ID: TextureId = 1;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TextCacheKey {
    text: String,
    style: TextStyle,
    max_width: Option<u32>,
    align: TextAlign,
    wrap: bool,
    ellipsis: bool,
}

struct DrawnLine {
    x: f32,
    y: f32,
    texture_id: TextureId,
    bitmap: RasterizedText,
}

struct CachedBlock {
    lines: Vec<DrawnLine>,
}

struct BuiltBlock {
    block: CachedBlock,
    complete: bool,
}

struct OpenBatch {
    texture: Option<TextureId>,
    scissor: Option<Scissor>,
    vertices: Vec<Vertex>,
}

struct FrameBuilder {
    batches: Vec<Batch>,
    open: Option<OpenBatch>,
    textures: Vec<TextureUpload>,
    uploaded_ids: HashSet<TextureId>,
}

impl FrameBuilder {
    fn new() -> Self {
        Self {
            batches: Vec::new(),
            open: None,
            textures: Vec::new(),
            uploaded_ids: HashSet::new(),
        }
    }

    fn push_vertices(
        &mut self,
        texture: Option<TextureId>,
        scissor: Option<Scissor>,
        vertices: &[Vertex],
    ) {
        if vertices.is_empty() {
            return;
        }
        let same_state = self
            .open
            .as_ref()
            .is_some_and(|open| open.texture == texture && open.scissor == scissor);
        if !same_state {
            self.flush();
            self.open = Some(OpenBatch {
                texture,
                scissor,
                vertices: Vec::with_capacity(vertices.len()),
            });
        }
        if let Some(open) = self.open.as_mut() {
            open.vertices.extend_from_slice(vertices);
        }
    }

    fn push_upload(&mut self, upload: TextureUpload) {
        if self.uploaded_ids.insert(upload.id) {
            self.textures.push(upload);
        }
    }

    fn flush(&mut self) {
        if let Some(open) = self.open.take()
            && !open.vertices.is_empty()
        {
            self.batches.push(Batch {
                texture: open.texture,
                scissor: open.scissor,
                vertices: open.vertices,
            });
        }
    }

    fn finish(mut self, width: u32, height: u32, clear: [f32; 4]) -> DrawFrame {
        self.flush();
        DrawFrame {
            width,
            height,
            clear,
            textures: self.textures,
            batches: self.batches,
        }
    }
}

#[derive(Clone, Copy)]
enum ClipState {
    Unclipped,
    Scissor(Scissor),
    Empty,
}

/// Interpreter that turns display lists into [`DrawFrame`]s.
///
/// The renderer owns a FIFO cache of rasterized text blocks keyed by
/// `(text, style, max_width, align, wrap, ellipsis)`. A cache hit reuses the same texture ids and
/// never calls [`TextRasterizer::rasterize_line`] again, while layout measurements are skipped
/// too. Texture ids are never reused within a renderer (except after `2^32 - 1` allocations,
/// when the cache is retired). Call [`Renderer::clear_text_cache`] when the rasterizer's font
/// configuration changes; already issued ids stay retired.
///
/// The renderer assumes one [`TextRasterizer`] implementation shapes and rasterizes a given
/// `(text, style)` identically for the lifetime of the cache. Blocks whose rasterizer call
/// fails or returns an invalid bitmap are not cached and emit no geometry for that block.
pub struct Renderer {
    blocks: HashMap<TextCacheKey, CachedBlock>,
    order: VecDeque<TextCacheKey>,
    capacity: usize,
    next_texture_id: TextureId,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    /// Creates a renderer with [`DEFAULT_TEXT_CACHE_CAPACITY`] cached text blocks.
    pub fn new() -> Self {
        Self::with_text_cache_capacity(DEFAULT_TEXT_CACHE_CAPACITY)
    }

    /// Creates a renderer whose text block cache keeps at most `capacity` entries.
    ///
    /// Capacities below one are clamped to one.
    pub fn with_text_cache_capacity(capacity: usize) -> Self {
        Self {
            blocks: HashMap::new(),
            order: VecDeque::new(),
            capacity: capacity.max(1),
            next_texture_id: FIRST_TEXTURE_ID,
        }
    }

    /// Clears every cached text block so the next frame re-rasterizes all text.
    ///
    /// Texture ids already issued stay retired, so a backend texture cache keyed by id cannot
    /// confuse old content with new content.
    pub fn clear_text_cache(&mut self) {
        self.blocks.clear();
        self.order.clear();
    }

    /// Number of text blocks currently held in the cache.
    pub fn cached_text_blocks(&self) -> usize {
        self.blocks.len()
    }

    /// Converts `list` into a [`DrawFrame`] of `width` x `height` pixels with `clear` color.
    ///
    /// Clips intersect with the active clip and the viewport and become the batch scissor;
    /// geometry clipped away completely emits nothing. Textures referenced by batches are
    /// listed in [`DrawFrame::textures`] once per frame, even when cached, so a backend that
    /// lost its cache (device recovery) can rebuild them. A zero-sized frame yields an empty
    /// frame with no batches or textures.
    pub fn build_frame(
        &mut self,
        list: &DisplayList,
        width: u32,
        height: u32,
        clear: Color,
        text: &mut dyn TextRasterizer,
    ) -> DrawFrame {
        if width == 0 || height == 0 {
            return DrawFrame {
                width,
                height,
                clear: clear.to_f32(),
                textures: Vec::new(),
                batches: Vec::new(),
            };
        }

        let viewport = Rect::new(0.0, 0.0, width as f32, height as f32);
        let mut clips: Vec<Option<Rect>> = Vec::new();
        let mut builder = FrameBuilder::new();
        let mut scratch: Vec<Vertex> = Vec::new();

        for item in &list.items {
            match item {
                DisplayItem::PushClip { rect } => {
                    let base = if clips.is_empty() {
                        Some(viewport)
                    } else {
                        clips.last().copied().flatten()
                    };
                    let clipped = base.and_then(|base| base.intersect(rect));
                    clips.push(clipped);
                    continue;
                }
                DisplayItem::PopClip => {
                    clips.pop();
                    continue;
                }
                _ => {}
            }

            let clip_state = match clips.last().copied() {
                None => ClipState::Unclipped,
                Some(None) => ClipState::Empty,
                Some(Some(rect)) => match scissor_for(&rect, width, height) {
                    Some(scissor) => ClipState::Scissor(scissor),
                    None => ClipState::Empty,
                },
            };
            let scissor = match clip_state {
                ClipState::Unclipped => None,
                ClipState::Scissor(scissor) => Some(scissor),
                ClipState::Empty => continue,
            };

            match item {
                DisplayItem::Rect {
                    rect,
                    radius,
                    fill,
                    border,
                } => {
                    scratch.clear();
                    tessellate::push_rect_item(&mut scratch, rect, *radius, *fill, *border);
                    builder.push_vertices(None, scissor, &scratch);
                }
                DisplayItem::Line {
                    from,
                    to,
                    color,
                    width,
                } => {
                    scratch.clear();
                    tessellate::push_line(&mut scratch, *from, *to, *color, *width);
                    builder.push_vertices(None, scissor, &scratch);
                }
                DisplayItem::Polyline {
                    points,
                    color,
                    width,
                    closed,
                } => {
                    scratch.clear();
                    tessellate::push_polyline(&mut scratch, points, *color, *width, *closed);
                    builder.push_vertices(None, scissor, &scratch);
                }
                DisplayItem::Polygon {
                    points,
                    fill,
                    stroke,
                } => {
                    scratch.clear();
                    tessellate::push_polygon_item(&mut scratch, points, *fill, *stroke);
                    builder.push_vertices(None, scissor, &scratch);
                }
                DisplayItem::Text {
                    x,
                    y,
                    max_width,
                    text: content,
                    style,
                    color,
                    align,
                    wrap,
                    ellipsis,
                } => {
                    self.emit_text(
                        &mut builder,
                        &mut scratch,
                        TextRequest {
                            x: *x,
                            y: *y,
                            max_width: *max_width,
                            text: content,
                            style,
                            color: *color,
                            align: *align,
                            wrap: *wrap,
                            ellipsis: *ellipsis,
                        },
                        scissor,
                        text,
                    );
                }
                DisplayItem::PushClip { .. } | DisplayItem::PopClip => {}
            }
        }

        builder.finish(width, height, clear.to_f32())
    }

    fn emit_text(
        &mut self,
        builder: &mut FrameBuilder,
        scratch: &mut Vec<Vertex>,
        request: TextRequest<'_>,
        scissor: Option<Scissor>,
        rasterizer: &mut dyn TextRasterizer,
    ) {
        if !request.x.is_finite() || !request.y.is_finite() {
            return;
        }
        let max_width = request.max_width.filter(|width| width.is_finite());
        let key = TextCacheKey {
            text: request.text.to_owned(),
            style: request.style.clone(),
            max_width: max_width.map(|width| if width == 0.0 { 0 } else { width.to_bits() }),
            align: request.align,
            wrap: request.wrap,
            ellipsis: request.ellipsis,
        };
        self.ensure_block(&key, rasterizer);
        let Some(block) = self.blocks.get(&key) else {
            return;
        };
        let color = request.color.to_f32();
        for line in &block.lines {
            let bitmap = &line.bitmap;
            let x0 = request.x + line.x + bitmap.offset_x as f32;
            let y0 = request.y + line.y + bitmap.offset_y as f32;
            let x1 = x0 + bitmap.width as f32;
            let y1 = y0 + bitmap.height as f32;
            if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
                continue;
            }
            scratch.clear();
            scratch.push(Vertex {
                x: x0,
                y: y0,
                u: 0.0,
                v: 0.0,
                color,
            });
            scratch.push(Vertex {
                x: x1,
                y: y0,
                u: 1.0,
                v: 0.0,
                color,
            });
            scratch.push(Vertex {
                x: x0,
                y: y1,
                u: 0.0,
                v: 1.0,
                color,
            });
            scratch.push(Vertex {
                x: x1,
                y: y0,
                u: 1.0,
                v: 0.0,
                color,
            });
            scratch.push(Vertex {
                x: x1,
                y: y1,
                u: 1.0,
                v: 1.0,
                color,
            });
            scratch.push(Vertex {
                x: x0,
                y: y1,
                u: 0.0,
                v: 1.0,
                color,
            });
            builder.push_vertices(Some(line.texture_id), scissor, scratch);
            builder.push_upload(TextureUpload {
                id: line.texture_id,
                width: bitmap.width,
                height: bitmap.height,
                alpha: bitmap.alpha.clone(),
            });
        }
    }

    fn ensure_block(&mut self, key: &TextCacheKey, rasterizer: &mut dyn TextRasterizer) {
        if self.blocks.contains_key(key) {
            return;
        }
        let built = self.build_block(key, rasterizer);
        if !built.complete {
            return;
        }
        while self.order.len() >= self.capacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.blocks.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.blocks.insert(key.clone(), built.block);
    }

    fn build_block(
        &mut self,
        key: &TextCacheKey,
        rasterizer: &mut dyn TextRasterizer,
    ) -> BuiltBlock {
        let max_width = key.max_width.map(f32::from_bits);
        let layout = text::layout_text_with_options(
            rasterizer,
            &key.text,
            &key.style,
            max_width,
            key.wrap,
            key.align,
            key.ellipsis,
        );
        let mut lines = Vec::with_capacity(layout.lines.len());
        let mut complete = true;
        for layout_line in layout.lines {
            if layout_line.text.is_empty() {
                continue;
            }
            match rasterizer.rasterize_line(&layout_line.text, &key.style) {
                Ok(bitmap) if bitmap.is_valid() => {
                    let texture_id = self.allocate_texture_id();
                    lines.push(DrawnLine {
                        x: layout_line.x,
                        y: layout_line.y,
                        texture_id,
                        bitmap,
                    });
                }
                Ok(_) | Err(_) => complete = false,
            }
        }
        BuiltBlock {
            block: CachedBlock { lines },
            complete,
        }
    }

    fn allocate_texture_id(&mut self) -> TextureId {
        let id = self.next_texture_id;
        let next = id.wrapping_add(1);
        if next == 0 {
            // Retire every live id before wrapping back to the first texture id.
            self.blocks.clear();
            self.order.clear();
            self.next_texture_id = FIRST_TEXTURE_ID;
        } else {
            self.next_texture_id = next;
        }
        id
    }
}

struct TextRequest<'a> {
    x: f32,
    y: f32,
    max_width: Option<f32>,
    text: &'a str,
    style: &'a TextStyle,
    color: Color,
    align: TextAlign,
    wrap: bool,
    ellipsis: bool,
}

/// Converts a finite clip rectangle to an integer scissor clamped to the viewport.
fn scissor_for(rect: &Rect, width: u32, height: u32) -> Option<Scissor> {
    if !rect.is_finite_non_empty() {
        return None;
    }
    let max_x = width as f32;
    let max_y = height as f32;
    let left = rect.x.max(0.0).min(max_x).floor();
    let top = rect.y.max(0.0).min(max_y).floor();
    let right = rect.right().max(0.0).min(max_x).ceil();
    let bottom = rect.bottom().max(0.0).min(max_y).ceil();
    let scissor_width = right - left;
    let scissor_height = bottom - top;
    if scissor_width > 0.0 && scissor_height > 0.0 {
        Some(Scissor::new(
            left as i32,
            top as i32,
            scissor_width as i32,
            scissor_height as i32,
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display_list::{Border, Stroke};
    use crate::geometry::Point;
    use crate::text::TextStyle;
    use crate::text::test_support::FixedRasterizer;

    const VIEW_WIDTH: u32 = 100;
    const VIEW_HEIGHT: u32 = 80;
    const CLEAR: Color = Color::rgba(10, 20, 30, 255);

    fn render(list: &DisplayList, rasterizer: &mut FixedRasterizer) -> DrawFrame {
        let mut renderer = Renderer::new();
        renderer.build_frame(list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, rasterizer)
    }

    fn text_item(text: &str) -> DisplayItem {
        DisplayItem::Text {
            x: 10.0,
            y: 20.0,
            max_width: None,
            text: text.to_owned(),
            style: TextStyle::default(),
            color: Color::WHITE,
            align: TextAlign::Left,
            wrap: false,
            ellipsis: false,
        }
    }

    #[test]
    fn solid_rects_merge_into_one_batch() {
        let mut list = DisplayList::new();
        list.fill_rect(Rect::new(1.0, 2.0, 10.0, 20.0), Color::rgb(255, 0, 0));
        list.line(
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Color::rgb(0, 255, 0),
            2.0,
        );
        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        assert_eq!(frame.width, VIEW_WIDTH);
        assert_eq!(frame.height, VIEW_HEIGHT);
        assert_eq!(frame.clear, CLEAR.to_f32());
        assert!(frame.textures.is_empty());
        assert_eq!(frame.batches.len(), 1);
        let batch = &frame.batches[0];
        assert_eq!(batch.texture, None);
        assert_eq!(batch.scissor, None);
        assert_eq!(batch.vertices.len(), 12);
        assert_eq!(batch.vertices[0].color, Color::rgb(255, 0, 0).to_f32());
        assert_eq!(batch.vertices[6].color, Color::rgb(0, 255, 0).to_f32());
        frame.validate().expect("interpreter emits valid frames");
        assert_eq!(rasterizer.rasterize_calls, 0);
    }

    #[test]
    fn clip_stack_sets_scissors_and_suppresses_empty_clips() {
        let mut list = DisplayList::new();
        let ink = Color::WHITE;
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), ink);
        list.push_clip(Rect::new(10.0, 10.0, 50.0, 50.0));
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), ink);
        list.push_clip(Rect::new(30.0, 30.0, 100.0, 100.0));
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), ink);
        list.push_clip(Rect::new(1000.0, 1000.0, 5.0, 5.0));
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), ink);
        list.pop_clip();
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), ink);
        list.pop_clip();
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), ink);
        list.pop_clip();
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), ink);

        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        let states: Vec<(Option<Scissor>, usize)> = frame
            .batches
            .iter()
            .map(|batch| (batch.scissor, batch.vertices.len()))
            .collect();
        assert_eq!(
            states,
            vec![
                (None, 6),
                (Some(Scissor::new(10, 10, 50, 50)), 6),
                (Some(Scissor::new(30, 30, 30, 30)), 12),
                (Some(Scissor::new(10, 10, 50, 50)), 6),
                (None, 6),
            ]
        );
        frame.validate().expect("scissor frame is valid");
    }

    #[test]
    fn fractional_and_negative_clips_use_rounded_clamped_scissors() {
        let mut list = DisplayList::new();
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), Color::WHITE);
        list.push_clip(Rect::new(10.2, 10.8, 20.1, 10.1));
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), Color::WHITE);
        list.pop_clip();
        list.push_clip(Rect::new(-5.0, -5.0, 20.0, 20.0));
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), Color::WHITE);
        list.pop_clip();
        list.push_clip(Rect::new(90.45, 70.5, 50.0, 50.0));
        list.fill_rect(Rect::new(0.0, 0.0, 5.0, 5.0), Color::WHITE);
        list.pop_clip();

        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        let scissors: Vec<Option<Scissor>> =
            frame.batches.iter().map(|batch| batch.scissor).collect();
        // 10.2..30.3 x 10.8..20.9 -> floor left/top, ceil right/bottom.
        assert_eq!(
            scissors,
            vec![
                None,
                Some(Scissor::new(10, 10, 21, 11)),
                Some(Scissor::new(0, 0, 15, 15)),
                Some(Scissor::new(90, 70, 10, 10)),
            ]
        );
    }

    #[test]
    fn unmatched_clip_operations_are_ignored() {
        let mut list = DisplayList::new();
        list.pop_clip();
        list.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::WHITE);
        list.push_clip(Rect::new(0.0, 0.0, 20.0, 20.0));
        list.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::WHITE);
        list.push_clip(Rect::new(f32::NAN, 0.0, 10.0, 10.0));
        list.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::WHITE);
        list.pop_clip();
        list.pop_clip();
        list.pop_clip();
        list.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::WHITE);

        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        assert_eq!(frame.batches.len(), 3);
        assert_eq!(frame.batches[0].scissor, None);
        assert_eq!(frame.batches[1].scissor, Some(Scissor::new(0, 0, 20, 20)));
        assert_eq!(frame.batches[2].scissor, None);
    }

    #[test]
    fn rounded_rect_and_border_emit_expected_geometry() {
        let mut list = DisplayList::new();
        list.rounded_rect(
            Rect::new(5.0, 5.0, 40.0, 30.0),
            8.0,
            Some(Color::rgb(40, 80, 120)),
            Some(Border::new(2.0, Color::WHITE)),
        );
        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        assert_eq!(frame.batches.len(), 1);
        let count = frame.batches[0].vertices.len();
        assert!(
            count > 12 && count.is_multiple_of(6),
            "rounded rect vertex count {count}"
        );
        frame.validate().expect("rounded frame is valid");

        let mut list = DisplayList::new();
        list.rect(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            None,
            Some(Border::new(1.0, Color::WHITE)),
        );
        let frame = render(&list, &mut rasterizer);
        assert_eq!(frame.batches[0].vertices.len(), 24);
    }

    #[test]
    fn polygons_produce_triangles_and_strokes() {
        let mut list = DisplayList::new();
        list.polygon(
            vec![
                Point::new(10.0, 10.0),
                Point::new(60.0, 10.0),
                Point::new(60.0, 50.0),
                Point::new(35.0, 25.0),
                Point::new(10.0, 50.0),
            ],
            Some(Color::rgb(20, 120, 90)),
            Some(Stroke::new(2.0, Color::WHITE)),
        );
        list.polyline(
            vec![
                Point::new(0.0, 70.0),
                Point::new(30.0, 60.0),
                Point::new(60.0, 70.0),
            ],
            Color::WHITE,
            1.0,
            true,
        );
        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        assert_eq!(frame.batches.len(), 1);
        // 5-gon fills with 3 triangles (9 verts) + 5 stroke segments (30 verts) + 3 polyline
        // segments (18 verts) = 57 vertices.
        assert_eq!(frame.batches[0].vertices.len(), 57);
        frame.validate().expect("polygon frame is valid");
    }

    #[test]
    fn text_rasterizes_into_textured_batch_and_caches_across_frames() {
        let mut list = DisplayList::new();
        list.push(text_item("AB"));
        let mut rasterizer = FixedRasterizer::new();
        let mut renderer = Renderer::new();
        let frame = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(frame.batches.len(), 1);
        let batch = &frame.batches[0];
        assert_eq!(batch.texture, Some(1));
        assert_eq!(batch.scissor, None);
        assert_eq!(batch.vertices.len(), 6);
        // FixedRasterizer: 6 px per glyph, 10 px tall, offset_y -1, anchor (10, 20).
        assert_eq!(batch.vertices[0].x, 10.0);
        assert_eq!(batch.vertices[0].y, 19.0);
        assert_eq!(batch.vertices[0].u, 0.0);
        assert_eq!(batch.vertices[0].v, 0.0);
        assert_eq!(batch.vertices[4].x, 22.0);
        assert_eq!(batch.vertices[4].y, 29.0);
        assert_eq!(batch.vertices[4].u, 1.0);
        assert_eq!(batch.vertices[4].v, 1.0);
        assert_eq!(batch.vertices[2].color, Color::WHITE.to_f32());
        assert_eq!(frame.textures.len(), 1);
        assert_eq!(frame.textures[0].id, 1);
        assert_eq!(frame.textures[0].width, 12);
        assert_eq!(frame.textures[0].height, 10);
        assert_eq!(frame.textures[0].alpha.len(), 120);
        assert_eq!(rasterizer.rasterize_calls, 1);
        assert_eq!(renderer.cached_text_blocks(), 1);
        frame.validate().expect("text frame is valid");

        let second = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(
            rasterizer.rasterize_calls, 1,
            "cache hit must not rasterize again"
        );
        assert_eq!(second.batches.len(), 1);
        assert_eq!(second.batches[0].texture, Some(1));
        assert_eq!(second.textures.len(), 1);
        assert_eq!(
            second.textures[0], frame.textures[0],
            "cached uploads repeat each frame"
        );
        assert_eq!(second, frame);
    }

    #[test]
    fn identical_text_blocks_share_one_texture_and_batch() {
        let mut list = DisplayList::new();
        list.push(text_item("SAME"));
        list.push(text_item("SAME"));
        list.push(text_item("OTHER"));
        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        assert_eq!(frame.batches.len(), 2);
        assert_eq!(frame.batches[0].texture, Some(1));
        assert_eq!(frame.batches[0].vertices.len(), 12);
        assert_eq!(frame.batches[1].texture, Some(2));
        assert_eq!(frame.textures.len(), 2);
        assert_eq!(rasterizer.rasterize_calls, 2);
        frame.validate().expect("frame is valid");
    }

    #[test]
    fn multiline_text_creates_one_texture_per_non_empty_line() {
        let mut list = DisplayList::new();
        list.push(text_item("A\n\nBC"));
        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        assert_eq!(frame.textures.len(), 2);
        assert_eq!(frame.batches.len(), 2);
        assert_eq!(frame.batches[0].texture, Some(1));
        assert_eq!(frame.batches[0].vertices.len(), 6);
        // Second line sits one line height (12 px) below the first: y = 20 + 24 - 1 = 43.
        assert_eq!(frame.batches[1].vertices[0].y, 43.0);
        assert_eq!(frame.batches[1].texture, Some(2));
        frame.validate().expect("multiline frame is valid");
    }

    #[test]
    fn text_cache_key_includes_layout_options() {
        let mut list = DisplayList::new();
        let base = TextStyle::default();
        let variants = [
            (Some(60.0), TextAlign::Left, false, false),
            (Some(60.0), TextAlign::Left, true, false),
            (Some(60.0), TextAlign::Left, false, true),
            (Some(60.0), TextAlign::Center, false, false),
            (Some(80.0), TextAlign::Left, false, false),
            (None, TextAlign::Left, false, false),
        ];
        for (max_width, align, wrap, ellipsis) in variants {
            list.push(DisplayItem::Text {
                x: 0.0,
                y: 0.0,
                max_width,
                text: String::from("alpha beta gamma delta"),
                style: base.clone(),
                color: Color::WHITE,
                align,
                wrap,
                ellipsis,
            });
        }
        let mut rasterizer = FixedRasterizer::new();
        let mut renderer = Renderer::new();
        let frame = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(renderer.cached_text_blocks(), variants.len());
        frame.validate().expect("frame is valid");
        // All texture ids referenced by batches are uploaded and unique per block line.
        let upload_ids: HashSet<TextureId> =
            frame.textures.iter().map(|texture| texture.id).collect();
        assert_eq!(upload_ids.len(), frame.textures.len());
        for batch in &frame.batches {
            if let Some(id) = batch.texture {
                assert!(upload_ids.contains(&id));
            }
        }
    }

    #[test]
    fn text_cache_is_fifo_bounded() {
        let mut list = DisplayList::new();
        list.push(text_item("A"));
        let mut rasterizer = FixedRasterizer::new();
        let mut renderer = Renderer::with_text_cache_capacity(2);
        let first = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(first.batches[0].texture, Some(1));
        list.clear();
        list.push(text_item("B"));
        let second = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(second.batches[0].texture, Some(2));
        list.clear();
        list.push(text_item("C"));
        let third = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(third.batches[0].texture, Some(3));
        assert_eq!(renderer.cached_text_blocks(), 2);

        // "A" was evicted first, so it must be rasterized again with a fresh texture id.
        list.clear();
        list.push(text_item("A"));
        let again = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(again.batches[0].texture, Some(4));
        assert_eq!(rasterizer.rasterize_calls, 4);
        assert_eq!(renderer.cached_text_blocks(), 2);

        // Capacity zero clamps to one entry.
        let mut tiny = Renderer::with_text_cache_capacity(0);
        list.clear();
        list.push(text_item("X"));
        tiny.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        list.clear();
        list.push(text_item("Y"));
        tiny.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(tiny.cached_text_blocks(), 1);
    }

    #[test]
    fn clear_text_cache_keeps_texture_ids_retired() {
        let mut list = DisplayList::new();
        list.push(text_item("A"));
        let mut rasterizer = FixedRasterizer::new();
        let mut renderer = Renderer::new();
        let first = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(first.batches[0].texture, Some(1));
        renderer.clear_text_cache();
        assert_eq!(renderer.cached_text_blocks(), 0);
        let second = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(second.batches[0].texture, Some(2));
        assert_eq!(rasterizer.rasterize_calls, 2);
    }

    #[test]
    fn failing_or_invalid_rasterization_is_not_cached_and_retries() {
        let mut list = DisplayList::new();
        list.push(text_item("A"));
        let mut rasterizer = FixedRasterizer::new();
        let mut renderer = Renderer::new();

        rasterizer.fail_rasterize = true;
        let failed = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert!(failed.batches.is_empty());
        assert!(failed.textures.is_empty());
        assert_eq!(renderer.cached_text_blocks(), 0);
        failed.validate().expect("empty frame is valid");
        assert_eq!(rasterizer.rasterize_calls, 1);

        rasterizer.fail_rasterize = false;
        rasterizer.corrupt_alpha = true;
        let corrupt = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert!(corrupt.batches.is_empty());
        assert_eq!(renderer.cached_text_blocks(), 0);
        assert_eq!(rasterizer.rasterize_calls, 2);

        rasterizer.corrupt_alpha = false;
        let ok = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert_eq!(ok.batches.len(), 1);
        assert_eq!(
            ok.batches[0].texture,
            Some(1),
            "failed attempts must not consume texture ids"
        );
        assert_eq!(renderer.cached_text_blocks(), 1);
        assert_eq!(rasterizer.rasterize_calls, 3);
    }

    #[test]
    fn partial_rasterization_failure_drops_the_whole_block_atomically() {
        struct FailSecondLine {
            seen: usize,
        }
        impl TextRasterizer for FailSecondLine {
            fn measure_line(&mut self, text: &str, _style: &TextStyle) -> crate::text::TextMetrics {
                crate::text::TextMetrics {
                    width: text.chars().count() as f32 * 5.0,
                    height: 8.0,
                    ascent: 6.0,
                    descent: 2.0,
                    line_height: 10.0,
                }
            }
            fn rasterize_line(
                &mut self,
                _text: &str,
                _style: &TextStyle,
            ) -> Result<RasterizedText, crate::text::TextError> {
                self.seen += 1;
                if self.seen == 2 {
                    return Err(crate::text::TextError::new("second line failed"));
                }
                Ok(RasterizedText {
                    width: 5,
                    height: 8,
                    offset_x: 0,
                    offset_y: 0,
                    baseline_y: 6.0,
                    alpha: vec![255; 40],
                })
            }
        }
        let mut list = DisplayList::new();
        list.push(text_item("A\nB"));
        let mut rasterizer = FailSecondLine { seen: 0 };
        let mut renderer = Renderer::new();
        let frame = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert!(frame.batches.is_empty());
        assert!(frame.textures.is_empty());
        assert_eq!(renderer.cached_text_blocks(), 0);
    }

    #[test]
    fn empty_text_produces_no_geometry_but_is_cached() {
        let mut list = DisplayList::new();
        list.push(text_item(""));
        let mut rasterizer = FixedRasterizer::new();
        let mut renderer = Renderer::new();
        let frame = renderer.build_frame(&list, VIEW_WIDTH, VIEW_HEIGHT, CLEAR, &mut rasterizer);
        assert!(frame.batches.is_empty());
        assert!(frame.textures.is_empty());
        assert_eq!(renderer.cached_text_blocks(), 1);
        assert_eq!(rasterizer.rasterize_calls, 0);
        frame.validate().expect("empty frame is valid");
    }

    #[test]
    fn text_is_clipped_like_geometry() {
        let mut list = DisplayList::new();
        list.push_clip(Rect::new(0.0, 0.0, 50.0, 40.0));
        list.push(text_item("CLIPPED"));
        list.pop_clip();
        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        assert_eq!(frame.batches.len(), 1);
        assert_eq!(frame.batches[0].scissor, Some(Scissor::new(0, 0, 50, 40)));
        assert_eq!(frame.batches[0].texture, Some(1));
        frame.validate().expect("clipped text frame is valid");
    }

    #[test]
    fn text_outside_an_empty_clip_is_not_rasterized_or_uploaded() {
        let mut list = DisplayList::new();
        list.push_clip(Rect::new(0.0, 0.0, 0.0, 0.0));
        list.push(text_item("HIDDEN"));
        list.pop_clip();
        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        assert!(frame.batches.is_empty());
        assert!(frame.textures.is_empty());
        assert_eq!(rasterizer.rasterize_calls, 0);
    }

    #[test]
    fn invalid_items_and_anchors_are_skipped() {
        let mut list = DisplayList::new();
        list.fill_rect(Rect::new(f32::NAN, 0.0, 10.0, 10.0), Color::WHITE);
        list.line(
            Point::new(f32::INFINITY, 0.0),
            Point::new(5.0, 5.0),
            Color::WHITE,
            1.0,
        );
        list.polygon(
            vec![
                Point::new(0.0, f32::NAN),
                Point::new(1.0, 0.0),
                Point::new(0.0, 1.0),
            ],
            Some(Color::WHITE),
            None,
        );
        list.push(DisplayItem::Text {
            x: f32::NAN,
            y: 0.0,
            max_width: None,
            text: String::from("bad"),
            style: TextStyle::default(),
            color: Color::WHITE,
            align: TextAlign::Left,
            wrap: false,
            ellipsis: false,
        });
        // Non-finite width is sanitized to "unconstrained" and still renders.
        list.push(DisplayItem::Text {
            x: 0.0,
            y: 0.0,
            max_width: Some(f32::INFINITY),
            text: String::from("ok"),
            style: TextStyle::default(),
            color: Color::WHITE,
            align: TextAlign::Left,
            wrap: true,
            ellipsis: true,
        });
        let mut rasterizer = FixedRasterizer::new();
        let frame = render(&list, &mut rasterizer);
        assert_eq!(frame.batches.len(), 1);
        assert_eq!(frame.batches[0].texture, Some(1));
        frame.validate().expect("sanitized frame is valid");
    }

    #[test]
    fn zero_sized_frames_are_empty_and_valid() {
        let mut list = DisplayList::new();
        list.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::WHITE);
        list.push(text_item("TEXT"));
        let mut renderer = Renderer::new();
        let mut rasterizer = FixedRasterizer::new();
        let frame = renderer.build_frame(&list, 0, 72, CLEAR, &mut rasterizer);
        assert_eq!(frame.width, 0);
        assert_eq!(frame.height, 72);
        assert!(frame.batches.is_empty());
        assert!(frame.textures.is_empty());
        assert!(
            frame.validate().is_err(),
            "zero-sized frames fail backend validation"
        );
        assert_eq!(renderer.cached_text_blocks(), 0);
        assert_eq!(rasterizer.rasterize_calls, 0);
    }
}

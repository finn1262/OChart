//! Display-list vocabulary: backend-independent drawing commands consumed by the interpreter.
//!
//! Coordinates are physical pixels with the top-left origin and `y` growing downward. Items are
//! painted in list order; clip items delimit scissor regions that apply to every item emitted
//! while they are active.

use crate::color::Color;
use crate::geometry::{Point, Rect};
use crate::text::{TextAlign, TextStyle};

/// Inset border drawn inside a rectangle's bounds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Border {
    /// Border thickness in pixels; values `<= 0` draw nothing.
    pub width: f32,
    /// Border color.
    pub color: Color,
}

impl Border {
    /// Creates a border from its thickness and color.
    pub const fn new(width: f32, color: Color) -> Self {
        Self { width, color }
    }
}

/// Outline drawn around a polygon.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stroke {
    /// Stroke thickness in pixels; values `<= 0` draw nothing.
    pub width: f32,
    /// Stroke color.
    pub color: Color,
}

impl Stroke {
    /// Creates a stroke from its thickness and color.
    pub const fn new(width: f32, color: Color) -> Self {
        Self { width, color }
    }
}

/// One drawing command in a [`DisplayList`].
///
/// Degenerate input (non-finite coordinates, non-positive sizes or widths, too few polygon
/// points) is ignored by the interpreter instead of causing a panic.
#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    /// Axis-aligned rectangle with optional corner radius, fill and inset border.
    ///
    /// `radius` is clamped to half the smaller side; values `<= 0` produce sharp corners.
    /// `border`, when present, is drawn over the fill inside the rectangle bounds.
    Rect {
        /// Rectangle bounds in pixels.
        rect: Rect,
        /// Corner radius in pixels.
        radius: f32,
        /// Fill color, or `None` for an outline-only rectangle.
        fill: Option<Color>,
        /// Inset border, or `None` for a fill-only rectangle.
        border: Option<Border>,
    },
    /// Straight line segment with butt caps.
    Line {
        /// Start point in pixels.
        from: Point,
        /// End point in pixels.
        to: Point,
        /// Line color.
        color: Color,
        /// Line width in pixels.
        width: f32,
    },
    /// Connected sequence of line segments with butt joints.
    Polyline {
        /// Vertices in pixels.
        points: Vec<Point>,
        /// Segment color.
        color: Color,
        /// Segment width in pixels.
        width: f32,
        /// When true, an extra segment connects the last point back to the first.
        closed: bool,
    },
    /// Filled and/or stroked polygon.
    ///
    /// Fill uses ear-clipping triangulation for simple polygons (with a deterministic fan
    /// fallback for self-intersecting or stalled input); `stroke` is drawn as a closed
    /// polyline over the fill.
    Polygon {
        /// Polygon vertices in pixels.
        points: Vec<Point>,
        /// Fill color, or `None` for an outline-only polygon.
        fill: Option<Color>,
        /// Outline stroke, or `None` for a fill-only polygon.
        stroke: Option<Stroke>,
    },
    /// Single- or multi-line text laid out and rasterized by the interpreter.
    ///
    /// `(x, y)` is the top-left anchor of the text block. `max_width` bounds wrapping when
    /// `wrap` is true, defines the alignment box and bounds ellipsis truncation when
    /// `ellipsis` is true. Each line is rasterized through the [`crate::text::TextRasterizer`]
    /// and tinted with `color`.
    Text {
        /// Anchor x in pixels (left edge of the text block).
        x: f32,
        /// Anchor y in pixels (top edge of the first line box).
        y: f32,
        /// Optional maximum line width in pixels.
        max_width: Option<f32>,
        /// Text content; `\n` starts a new line.
        text: String,
        /// Font selection.
        style: TextStyle,
        /// Text color (alpha scales glyph coverage).
        color: Color,
        /// Horizontal alignment inside the layout box.
        align: TextAlign,
        /// Whether paragraphs wrap at `max_width`.
        wrap: bool,
        /// Whether lines wider than `max_width` are truncated with an ellipsis.
        ellipsis: bool,
    },
    /// Pushes a clip rectangle intersected with the active clip and the viewport.
    PushClip {
        /// Clip rectangle in pixels.
        rect: Rect,
    },
    /// Pops the most recent [`DisplayItem::PushClip`]; unmatched pops are ignored.
    PopClip,
}

/// Ordered list of [`DisplayItem`]s built by the engine, UI toolkit or app each frame.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DisplayList {
    /// Items in paint order.
    pub items: Vec<DisplayItem>,
}

impl DisplayList {
    /// Creates an empty display list.
    pub fn new() -> Self {
        Self::default()
    }

    /// Removes every item.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Number of items currently in the list.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// True when the list contains no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Appends an arbitrary item.
    pub fn push(&mut self, item: DisplayItem) {
        self.items.push(item);
    }

    /// Appends a sharp-cornered rectangle with optional fill and border.
    pub fn rect(&mut self, rect: Rect, fill: Option<Color>, border: Option<Border>) {
        self.push(DisplayItem::Rect {
            rect,
            radius: 0.0,
            fill,
            border,
        });
    }

    /// Appends a filled rectangle without a border.
    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        self.rect(rect, Some(color), None);
    }

    /// Appends a rounded rectangle with optional fill and border.
    pub fn rounded_rect(
        &mut self,
        rect: Rect,
        radius: f32,
        fill: Option<Color>,
        border: Option<Border>,
    ) {
        self.push(DisplayItem::Rect {
            rect,
            radius,
            fill,
            border,
        });
    }

    /// Appends a straight line segment.
    pub fn line(&mut self, from: Point, to: Point, color: Color, width: f32) {
        self.push(DisplayItem::Line {
            from,
            to,
            color,
            width,
        });
    }

    /// Appends a polyline; `closed` connects the last point back to the first.
    pub fn polyline(&mut self, points: Vec<Point>, color: Color, width: f32, closed: bool) {
        self.push(DisplayItem::Polyline {
            points,
            color,
            width,
            closed,
        });
    }

    /// Appends a polygon with optional fill and stroke.
    pub fn polygon(&mut self, points: Vec<Point>, fill: Option<Color>, stroke: Option<Stroke>) {
        self.push(DisplayItem::Polygon {
            points,
            fill,
            stroke,
        });
    }

    /// Appends a single-line, left-aligned, unwrapped text run.
    pub fn text(
        &mut self,
        x: f32,
        y: f32,
        text: impl Into<String>,
        style: TextStyle,
        color: Color,
    ) {
        self.text_with(
            x,
            y,
            None,
            text,
            style,
            color,
            TextAlign::Left,
            false,
            false,
        );
    }

    /// Appends a text run with explicit layout options.
    #[allow(clippy::too_many_arguments)]
    pub fn text_with(
        &mut self,
        x: f32,
        y: f32,
        max_width: Option<f32>,
        text: impl Into<String>,
        style: TextStyle,
        color: Color,
        align: TextAlign,
        wrap: bool,
        ellipsis: bool,
    ) {
        self.push(DisplayItem::Text {
            x,
            y,
            max_width,
            text: text.into(),
            style,
            color,
            align,
            wrap,
            ellipsis,
        });
    }

    /// Pushes a clip rectangle.
    pub fn push_clip(&mut self, rect: Rect) {
        self.push(DisplayItem::PushClip { rect });
    }

    /// Pops the most recent clip rectangle.
    pub fn pop_clip(&mut self) {
        self.push(DisplayItem::PopClip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_build_expected_items_in_order() {
        let mut list = DisplayList::new();
        assert!(list.is_empty());
        let rect = Rect::new(1.0, 2.0, 30.0, 40.0);
        let ink = Color::rgb(10, 20, 30);
        let style = TextStyle::default();

        list.fill_rect(rect, ink);
        list.rect(rect, None, Some(Border::new(2.0, Color::WHITE)));
        list.rounded_rect(rect, 6.0, Some(ink), Some(Border::new(1.0, Color::BLACK)));
        list.line(Point::new(0.0, 0.0), Point::new(10.0, 10.0), ink, 1.5);
        list.polyline(
            vec![Point::new(0.0, 0.0), Point::new(5.0, 5.0)],
            ink,
            2.0,
            true,
        );
        list.polygon(
            vec![
                Point::new(0.0, 0.0),
                Point::new(4.0, 0.0),
                Point::new(0.0, 4.0),
            ],
            Some(ink),
            Some(Stroke::new(1.0, Color::WHITE)),
        );
        list.text(4.0, 5.0, "hi", style.clone(), ink);
        list.text_with(
            4.0,
            5.0,
            Some(80.0),
            "wrapped",
            style.clone(),
            ink,
            TextAlign::Center,
            true,
            true,
        );
        list.push_clip(rect);
        list.pop_clip();

        assert_eq!(list.len(), 10);
        assert_eq!(
            list.items[0],
            DisplayItem::Rect {
                rect,
                radius: 0.0,
                fill: Some(ink),
                border: None
            }
        );
        assert!(matches!(
            &list.items[2],
            DisplayItem::Rect { radius, fill: Some(_), border: Some(_), .. } if *radius == 6.0
        ));
        assert_eq!(
            list.items[6],
            DisplayItem::Text {
                x: 4.0,
                y: 5.0,
                max_width: None,
                text: String::from("hi"),
                style: style.clone(),
                color: ink,
                align: TextAlign::Left,
                wrap: false,
                ellipsis: false,
            }
        );
        assert!(matches!(
            &list.items[7],
            DisplayItem::Text { max_width: Some(width), align: TextAlign::Center, wrap: true, ellipsis: true, .. } if *width == 80.0
        ));
        assert_eq!(list.items[8], DisplayItem::PushClip { rect });
        assert_eq!(list.items[9], DisplayItem::PopClip);
        list.pop_clip();
        assert_eq!(list.items.last(), Some(&DisplayItem::PopClip));

        list.clear();
        assert!(list.is_empty());
        assert_eq!(list.len(), 0);
        assert_eq!(list, DisplayList::default());
    }
}

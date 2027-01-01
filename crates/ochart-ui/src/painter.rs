//! Logical-coordinate painter for custom widget content (icons, sparklines, glyphs).
//!
//! [`Painter`] is handed to the closure of [`UiFrame::custom`](crate::UiFrame::custom). Coordinates
//! are logical pixels relative to the top-left corner of the custom widget area; the painter
//! converts every call to physical pixels and appends [`ochart_render::DisplayItem`]s to the
//! frame's display list. The toolkit also uses this painter for its built-in vector icon set
//! ([`BuiltinIcon`]).

use ochart_render::{Border, Color, DisplayItem, Point, Rect, Stroke, TextAlign, TextStyle};

use crate::theme::{Fonts, Theme, TypeScale, TypeToken};

/// Built-in vector icons drawn on a 16-unit grid (scaled to the requested size).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltinIcon {
    /// Check mark.
    Check,
    /// Close / X cross.
    Close,
    /// Plus sign.
    Plus,
    /// Minus sign.
    Minus,
    /// Magnifying glass.
    Search,
    /// Downward chevron.
    ChevronDown,
    /// Upward chevron.
    ChevronUp,
    /// Left chevron.
    ChevronLeft,
    /// Right chevron.
    ChevronRight,
    /// Horizontal ellipsis (overflow menu).
    Dots,
    /// Warning triangle.
    Warning,
    /// Information circle.
    Info,
    /// Error circle.
    Error,
    /// Success circle.
    Success,
    /// Gear / settings.
    Gear,
    /// Play triangle.
    Play,
    /// Pause bars.
    Pause,
    /// Eye (visible).
    Eye,
    /// Lock.
    Lock,
    /// Bell / alert.
    Bell,
    /// Refresh arrows.
    Refresh,
    /// Ascending sort arrow.
    SortAsc,
    /// Descending sort arrow.
    SortDesc,
    /// Trash can.
    Trash,
    /// Pencil / edit.
    Edit,
    /// Star (favourite interval or drawing tool).
    Star,
    /// Folder.
    Folder,
    /// Generic list / watchlist glyph.
    List,
    /// Chart / candles glyph.
    Chart,
    /// Circle / ellipse outline.
    Circle,
    /// Multi-point polyline path.
    Path,
    /// Freehand brush squiggle.
    Brush,
    /// Long position (upward arrow over a baseline).
    LongPosition,
    /// Short position (downward arrow under a top line).
    ShortPosition,
    /// Right-pointing chevron (`>` flyout arrow).
    ArrowRight,
    /// Magnet horseshoe (OHLC snapping).
    Magnet,
    /// Keep-drawing repeat loop.
    Keep,
    /// Crossed-out eye (hidden objects).
    EyeOff,
    /// Open padlock (unlocked objects).
    Unlock,
    /// Measuring ruler.
    Ruler,
    /// Eraser block.
    Eraser,
    /// Text / note glyph (outlined "T").
    TextGlyph,
    /// Crosshair target.
    Crosshair,
    /// Group of drawings (overlapping squares).
    Group,
    /// Magnifier with plus (rectangular zoom-in).
    ZoomIn,
    /// Parallel channel glyph.
    Channel,
    /// Fibonacci level glyph.
    Levels,
    /// Gann square with diagonal.
    Gann,
    /// Geometric shapes glyph (triangle and circle).
    Shapes,
    /// Diagonal arrow glyph.
    Arrow,
}

/// Painter that converts logical widget-local drawing commands into physical display items.
///
/// All coordinates and sizes are logical DIPs relative to the top-left corner of the custom
/// widget. Text uses the theme's typography tokens at physical pixel size
/// (`size * dpi_scale * text_scale`).
pub struct Painter<'a> {
    items: &'a mut Vec<DisplayItem>,
    origin_x: f32,
    origin_y: f32,
    dpi: f32,
    text_scale: f32,
    width: f32,
    height: f32,
    fonts: Fonts,
    type_scale: TypeScale,
    clip_depth: usize,
}

impl<'a> Painter<'a> {
    /// Creates a painter for a custom widget of `size` logical pixels at `(origin_x, origin_y)`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        items: &'a mut Vec<DisplayItem>,
        origin_x: f32,
        origin_y: f32,
        width: f32,
        height: f32,
        dpi: f32,
        text_scale: f32,
        theme: &Theme,
    ) -> Self {
        Self {
            items,
            origin_x,
            origin_y,
            dpi,
            text_scale,
            width,
            height,
            fonts: theme.fonts,
            type_scale: theme.type_scale,
            clip_depth: 0,
        }
    }

    /// Size of the custom widget area in logical pixels.
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    /// Pops leftover clips when the paint closure returns (keeps the clip stack balanced).
    pub(crate) fn finish(mut self) {
        while self.clip_depth > 0 {
            self.items.push(DisplayItem::PopClip);
            self.clip_depth -= 1;
        }
    }

    fn px(&self, x: f32, y: f32) -> (f32, f32) {
        (
            (self.origin_x + x) * self.dpi,
            (self.origin_y + y) * self.dpi,
        )
    }

    fn phys(&self, value: f32) -> f32 {
        value * self.dpi
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let (px, py) = self.px(x, y);
        Rect::new(px, py, self.phys(w.max(0.0)), self.phys(h.max(0.0)))
    }

    fn logic_style(&self, token: TypeToken) -> TextStyle {
        let spec = match token {
            TypeToken::Caption => self.type_scale.caption,
            TypeToken::Small => self.type_scale.small,
            TypeToken::SmallStrong => self.type_scale.small_strong,
            TypeToken::Body => self.type_scale.body,
            TypeToken::BodyStrong => self.type_scale.body_strong,
            TypeToken::TitleSm => self.type_scale.title_sm,
            TypeToken::Title => self.type_scale.title,
            TypeToken::Heading => self.type_scale.heading,
            TypeToken::Mono => self.type_scale.mono,
        };
        let family = match token {
            TypeToken::Mono => self.fonts.mono,
            _ => self.fonts.ui,
        };
        TextStyle::new(
            family,
            spec.size * self.dpi * self.text_scale,
            spec.weight,
            false,
        )
    }

    /// Fills an axis-aligned rectangle.
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        self.items.push(DisplayItem::Rect {
            rect: self.rect(x, y, w, h),
            radius: 0.0,
            fill: Some(color),
            border: None,
        });
    }

    /// Draws a rectangle with optional rounded corners, fill and inset border.
    pub fn rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Option<Color>,
        border: Option<(f32, Color)>,
    ) {
        self.items.push(DisplayItem::Rect {
            rect: self.rect(x, y, w, h),
            radius: self.phys(radius.max(0.0)),
            fill,
            border: border.map(|(width, color)| Border::new(self.phys(width.max(0.0)), color)),
        });
    }

    /// Draws a straight line segment with butt caps.
    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, color: Color, width: f32) {
        let (ax, ay) = self.px(x1, y1);
        let (bx, by) = self.px(x2, y2);
        self.items.push(DisplayItem::Line {
            from: Point::new(ax, ay),
            to: Point::new(bx, by),
            color,
            width: self.phys(width.max(0.0)),
        });
    }

    /// Draws a connected sequence of line segments.
    pub fn polyline(&mut self, points: &[(f32, f32)], color: Color, width: f32, closed: bool) {
        let points: Vec<Point> = points
            .iter()
            .map(|&(x, y)| {
                let (px, py) = self.px(x, y);
                Point::new(px, py)
            })
            .collect();
        self.items.push(DisplayItem::Polyline {
            points,
            color,
            width: self.phys(width.max(0.0)),
            closed,
        });
    }

    /// Draws a filled and/or stroked polygon.
    pub fn polygon(
        &mut self,
        points: &[(f32, f32)],
        fill: Option<Color>,
        stroke: Option<(f32, Color)>,
    ) {
        let points: Vec<Point> = points
            .iter()
            .map(|&(x, y)| {
                let (px, py) = self.px(x, y);
                Point::new(px, py)
            })
            .collect();
        self.items.push(DisplayItem::Polygon {
            points,
            fill,
            stroke: stroke.map(|(width, color)| Stroke::new(self.phys(width.max(0.0)), color)),
        });
    }

    /// Draws a circle (24-sided polygon approximation) with optional fill and stroke.
    pub fn circle(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        fill: Option<Color>,
        stroke: Option<(f32, Color)>,
    ) {
        let radius = radius.max(0.0);
        let points: Vec<(f32, f32)> = (0..24)
            .map(|index| {
                let angle = std::f32::consts::TAU * (index as f32) / 24.0;
                (cx + radius * angle.cos(), cy + radius * angle.sin())
            })
            .collect();
        self.polygon(&points, fill, stroke);
    }

    /// Draws a single line of text with default left alignment and no width constraint.
    pub fn text(&mut self, x: f32, y: f32, text: &str, token: TypeToken, color: Color) {
        self.text_with(
            x,
            y,
            None,
            text,
            token,
            color,
            TextAlign::Left,
            false,
            false,
        );
    }

    /// Draws text with explicit layout options.
    #[allow(clippy::too_many_arguments)]
    pub fn text_with(
        &mut self,
        x: f32,
        y: f32,
        max_width: Option<f32>,
        text: &str,
        token: TypeToken,
        color: Color,
        align: TextAlign,
        wrap: bool,
        ellipsis: bool,
    ) {
        let (px, py) = self.px(x, y);
        self.items.push(DisplayItem::Text {
            x: px,
            y: py,
            max_width: max_width.map(|width| self.phys(width.max(0.0))),
            text: text.to_owned(),
            style: self.logic_style(token),
            color,
            align,
            wrap,
            ellipsis,
        });
    }

    /// Pushes a clip rectangle (logical, widget-local).
    pub fn push_clip(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.items.push(DisplayItem::PushClip {
            rect: self.rect(x, y, w, h),
        });
        self.clip_depth += 1;
    }

    /// Pops the most recent clip rectangle.
    pub fn pop_clip(&mut self) {
        if self.clip_depth > 0 {
            self.items.push(DisplayItem::PopClip);
            self.clip_depth -= 1;
        }
    }
}

/// Draws one of the toolkit's built-in vector icons into `(x, y, size, size)` logical pixels.
pub fn paint_icon(
    painter: &mut Painter<'_>,
    icon: BuiltinIcon,
    x: f32,
    y: f32,
    size: f32,
    color: Color,
) {
    let s = size / 16.0;
    let pt = |gx: f32, gy: f32| (x + gx * s, y + gy * s);
    let line = |painter: &mut Painter<'_>, a: (f32, f32), b: (f32, f32)| {
        let (ax, ay) = pt(a.0, a.1);
        let (bx, by) = pt(b.0, b.1);
        painter.line(ax, ay, bx, by, color, 1.5 * s);
    };
    let poly = |painter: &mut Painter<'_>, points: &[(f32, f32)], closed: bool| {
        let pts: Vec<(f32, f32)> = points.iter().map(|&(gx, gy)| pt(gx, gy)).collect();
        painter.polyline(&pts, color, 1.5 * s, closed);
    };
    let polygon = |painter: &mut Painter<'_>, points: &[(f32, f32)], fill: Option<Color>| {
        let pts: Vec<(f32, f32)> = points.iter().map(|&(gx, gy)| pt(gx, gy)).collect();
        painter.polygon(&pts, fill, None);
    };
    let circle = |painter: &mut Painter<'_>,
                  (gx, gy): (f32, f32),
                  gr: f32,
                  fill: Option<Color>,
                  stroke: Option<Color>| {
        let (cx, cy) = pt(gx, gy);
        painter.circle(cx, cy, gr * s, fill, stroke.map(|c| (1.5 * s, c)));
    };
    match icon {
        BuiltinIcon::Check => poly(painter, &[(3.0, 8.5), (6.5, 12.0), (13.0, 4.5)], false),
        BuiltinIcon::Close => {
            line(painter, (4.0, 4.0), (12.0, 12.0));
            line(painter, (12.0, 4.0), (4.0, 12.0));
        }
        BuiltinIcon::Plus => {
            line(painter, (8.0, 3.0), (8.0, 13.0));
            line(painter, (3.0, 8.0), (13.0, 8.0));
        }
        BuiltinIcon::Minus => line(painter, (3.0, 8.0), (13.0, 8.0)),
        BuiltinIcon::Search => {
            circle(painter, (7.0, 7.0), 4.0, None, Some(color));
            line(painter, (10.0, 10.0), (13.5, 13.5));
        }
        BuiltinIcon::ChevronDown => poly(painter, &[(4.0, 6.0), (8.0, 10.0), (12.0, 6.0)], false),
        BuiltinIcon::ChevronUp => poly(painter, &[(4.0, 10.0), (8.0, 6.0), (12.0, 10.0)], false),
        BuiltinIcon::ChevronLeft => poly(painter, &[(10.0, 4.0), (6.0, 8.0), (10.0, 12.0)], false),
        BuiltinIcon::ChevronRight => poly(painter, &[(6.0, 4.0), (10.0, 8.0), (6.0, 12.0)], false),
        BuiltinIcon::Dots => {
            circle(painter, (4.0, 8.0), 1.2, Some(color), None);
            circle(painter, (8.0, 8.0), 1.2, Some(color), None);
            circle(painter, (12.0, 8.0), 1.2, Some(color), None);
        }
        BuiltinIcon::Warning => {
            poly(painter, &[(8.0, 2.5), (14.5, 13.5), (1.5, 13.5)], true);
            line(painter, (8.0, 6.3), (8.0, 10.0));
            circle(painter, (8.0, 11.7), 0.8, Some(color), None);
        }
        BuiltinIcon::Info => {
            circle(painter, (8.0, 8.0), 6.0, None, Some(color));
            line(painter, (8.0, 7.2), (8.0, 11.4));
            circle(painter, (8.0, 4.9), 0.85, Some(color), None);
        }
        BuiltinIcon::Error => {
            circle(painter, (8.0, 8.0), 6.0, None, Some(color));
            line(painter, (5.6, 5.6), (10.4, 10.4));
            line(painter, (10.4, 5.6), (5.6, 10.4));
        }
        BuiltinIcon::Success => {
            circle(painter, (8.0, 8.0), 6.0, None, Some(color));
            poly(painter, &[(5.0, 8.2), (7.2, 10.4), (11.2, 5.8)], false);
        }
        BuiltinIcon::Gear => {
            circle(painter, (8.0, 8.0), 2.6, None, Some(color));
            for index in 0..8 {
                let angle = std::f32::consts::TAU * (index as f32) / 8.0;
                let (sin, cos) = angle.sin_cos();
                line(
                    painter,
                    (8.0 + 4.4 * cos, 8.0 + 4.4 * sin),
                    (8.0 + 6.6 * cos, 8.0 + 6.6 * sin),
                );
            }
        }
        BuiltinIcon::Play => polygon(
            painter,
            &[(5.0, 3.5), (12.5, 8.0), (5.0, 12.5)],
            Some(color),
        ),
        BuiltinIcon::Pause => {
            let (x1, y1) = pt(4.5, 4.0);
            painter.fill_rect(x1, y1, 2.5 * s, 8.0 * s, color);
            let (x2, y2) = pt(9.0, 4.0);
            painter.fill_rect(x2, y2, 2.5 * s, 8.0 * s, color);
        }
        BuiltinIcon::Eye => {
            poly(
                painter,
                &[
                    (1.5, 8.0),
                    (4.5, 4.8),
                    (8.0, 3.8),
                    (11.5, 4.8),
                    (14.5, 8.0),
                    (11.5, 11.2),
                    (8.0, 12.2),
                    (4.5, 11.2),
                ],
                true,
            );
            circle(painter, (8.0, 8.0), 2.0, None, Some(color));
        }
        BuiltinIcon::Lock => {
            let (bx, by) = pt(4.0, 7.5);
            painter.rounded_rect(
                bx,
                by,
                8.0 * s,
                6.0 * s,
                1.0 * s,
                None,
                Some((1.5 * s, color)),
            );
            poly(
                painter,
                &[(5.5, 7.5), (5.5, 5.3), (8.0, 3.8), (10.5, 5.3), (10.5, 7.5)],
                false,
            );
        }
        BuiltinIcon::Bell => {
            poly(
                painter,
                &[
                    (3.5, 11.5),
                    (4.8, 9.8),
                    (4.8, 6.8),
                    (6.2, 4.4),
                    (8.0, 3.6),
                    (9.8, 4.4),
                    (11.2, 6.8),
                    (11.2, 9.8),
                    (12.5, 11.5),
                ],
                true,
            );
            line(painter, (3.5, 11.5), (12.5, 11.5));
            poly(painter, &[(6.8, 13.0), (8.0, 13.8), (9.2, 13.0)], false);
        }
        BuiltinIcon::Refresh => {
            let (cx, cy) = pt(8.0, 8.0);
            let mut points = Vec::new();
            for index in 0..=12 {
                let angle = -std::f32::consts::FRAC_PI_2
                    + std::f32::consts::TAU * 0.8 * (index as f32) / 12.0;
                points.push((cx + 5.2 * s * angle.cos(), cy + 5.2 * s * angle.sin()));
            }
            painter.polyline(&points, color, 1.5 * s, false);
            poly(painter, &[(10.2, 2.5), (12.6, 4.2), (10.4, 6.2)], false);
        }
        BuiltinIcon::SortAsc => {
            line(painter, (8.0, 13.0), (8.0, 3.5));
            poly(painter, &[(4.8, 6.5), (8.0, 3.2), (11.2, 6.5)], false);
        }
        BuiltinIcon::SortDesc => {
            line(painter, (8.0, 3.0), (8.0, 12.5));
            poly(painter, &[(4.8, 9.5), (8.0, 12.8), (11.2, 9.5)], false);
        }
        BuiltinIcon::Trash => {
            line(painter, (3.0, 4.5), (13.0, 4.5));
            poly(
                painter,
                &[(6.0, 4.5), (6.5, 2.8), (9.5, 2.8), (10.0, 4.5)],
                false,
            );
            poly(
                painter,
                &[(4.5, 4.5), (5.3, 13.2), (10.7, 13.2), (11.5, 4.5)],
                false,
            );
            line(painter, (6.8, 6.8), (7.1, 11.0));
            line(painter, (9.2, 6.8), (8.9, 11.0));
        }
        BuiltinIcon::Edit => {
            poly(
                painter,
                &[
                    (3.0, 13.0),
                    (4.0, 9.6),
                    (10.6, 3.0),
                    (13.0, 5.4),
                    (6.4, 12.0),
                ],
                true,
            );
            line(painter, (9.4, 4.2), (11.8, 6.6));
        }
        BuiltinIcon::Star => {
            poly(
                painter,
                &[
                    (8.0, 2.2),
                    (9.9, 6.2),
                    (14.2, 6.8),
                    (11.0, 9.8),
                    (11.8, 14.0),
                    (8.0, 11.8),
                    (4.2, 14.0),
                    (5.0, 9.8),
                    (1.8, 6.8),
                    (6.1, 6.2),
                ],
                true,
            );
        }
        BuiltinIcon::Folder => {
            poly(
                painter,
                &[
                    (2.0, 4.0),
                    (6.4, 4.0),
                    (7.8, 5.6),
                    (14.0, 5.6),
                    (14.0, 12.6),
                    (2.0, 12.6),
                ],
                true,
            );
        }
        BuiltinIcon::List => {
            for row in 0..3 {
                let gy = 4.0 + 3.6 * row as f32;
                line(painter, (2.5, gy), (3.8, gy));
                line(painter, (6.0, gy), (13.5, gy));
            }
        }
        BuiltinIcon::Chart => {
            line(painter, (3.0, 13.0), (3.0, 3.0));
            line(painter, (3.0, 13.0), (13.5, 13.0));
            poly(
                painter,
                &[(5.0, 10.5), (7.6, 7.4), (9.8, 9.0), (12.6, 4.8)],
                false,
            );
        }
        BuiltinIcon::Circle => circle(painter, (8.0, 8.0), 5.0, None, Some(color)),
        BuiltinIcon::Path => poly(
            painter,
            &[(2.5, 12.0), (5.0, 5.0), (8.5, 9.8), (13.2, 3.6)],
            false,
        ),
        BuiltinIcon::Brush => {
            let curve = [
                (2.4, 12.0),
                (3.8, 7.2),
                (5.8, 9.6),
                (8.2, 4.6),
                (10.6, 8.8),
                (13.4, 5.0),
            ];
            poly(painter, &curve, false);
            circle(painter, (13.4, 5.0), 1.1, Some(color), None);
        }
        BuiltinIcon::LongPosition => {
            poly(painter, &[(3.0, 9.2), (8.0, 4.0), (13.0, 9.2)], false);
            line(painter, (8.0, 4.0), (8.0, 12.5));
            line(painter, (5.0, 12.5), (11.0, 12.5));
        }
        BuiltinIcon::ArrowRight => poly(painter, &[(5.0, 3.0), (11.0, 8.0), (5.0, 13.0)], false),
        BuiltinIcon::Magnet => {
            poly(
                painter,
                &[
                    (4.0, 12.0),
                    (4.0, 7.0),
                    (5.0, 4.5),
                    (8.0, 3.5),
                    (11.0, 4.5),
                    (12.0, 7.0),
                    (12.0, 12.0),
                ],
                false,
            );
            line(painter, (4.0, 12.0), (6.5, 12.0));
            line(painter, (9.5, 12.0), (12.0, 12.0));
            line(painter, (4.0, 7.0), (6.0, 7.0));
            line(painter, (10.0, 7.0), (12.0, 7.0));
        }
        BuiltinIcon::Keep => {
            poly(
                painter,
                &[(3.0, 6.0), (3.0, 4.0), (13.0, 4.0), (11.0, 2.0)],
                false,
            );
            poly(
                painter,
                &[(13.0, 10.0), (13.0, 12.0), (3.0, 12.0), (5.0, 14.0)],
                false,
            );
        }
        BuiltinIcon::EyeOff => {
            poly(
                painter,
                &[
                    (2.0, 8.0),
                    (5.0, 5.0),
                    (8.0, 4.0),
                    (11.0, 5.0),
                    (14.0, 8.0),
                    (11.0, 11.0),
                    (8.0, 12.0),
                    (5.0, 11.0),
                ],
                true,
            );
            circle(painter, (8.0, 8.0), 2.0, None, None);
            line(painter, (3.0, 13.0), (13.0, 3.0));
        }
        BuiltinIcon::Unlock => {
            poly(
                painter,
                &[(5.0, 8.0), (5.0, 5.5), (7.0, 3.5), (10.0, 3.5), (12.0, 5.5)],
                false,
            );
            poly(
                painter,
                &[(3.5, 8.0), (12.5, 8.0), (12.5, 13.0), (3.5, 13.0)],
                true,
            );
        }
        BuiltinIcon::Ruler => {
            poly(
                painter,
                &[(2.0, 10.0), (10.0, 2.0), (14.0, 6.0), (6.0, 14.0)],
                true,
            );
            line(painter, (5.0, 7.0), (7.0, 9.0));
            line(painter, (8.0, 4.0), (10.0, 6.0));
        }
        BuiltinIcon::Eraser => {
            poly(
                painter,
                &[
                    (3.0, 10.0),
                    (9.0, 4.0),
                    (13.5, 8.5),
                    (7.5, 14.0),
                    (3.0, 14.0),
                ],
                true,
            );
            line(painter, (6.0, 7.0), (11.0, 12.0));
        }
        BuiltinIcon::TextGlyph => {
            line(painter, (3.0, 4.0), (13.0, 4.0));
            line(painter, (8.0, 4.0), (8.0, 13.0));
            line(painter, (6.0, 13.0), (10.0, 13.0));
        }
        BuiltinIcon::Crosshair => {
            circle(painter, (8.0, 8.0), 4.0, None, None);
            line(painter, (8.0, 1.0), (8.0, 4.0));
            line(painter, (8.0, 12.0), (8.0, 15.0));
            line(painter, (1.0, 8.0), (4.0, 8.0));
            line(painter, (12.0, 8.0), (15.0, 8.0));
        }
        BuiltinIcon::Group => {
            poly(
                painter,
                &[(2.0, 2.0), (9.0, 2.0), (9.0, 9.0), (2.0, 9.0)],
                true,
            );
            poly(
                painter,
                &[(7.0, 7.0), (14.0, 7.0), (14.0, 14.0), (7.0, 14.0)],
                true,
            );
        }
        BuiltinIcon::ZoomIn => {
            circle(painter, (7.0, 7.0), 4.5, None, None);
            line(painter, (10.5, 10.5), (14.0, 14.0));
            line(painter, (7.0, 5.0), (7.0, 9.0));
            line(painter, (5.0, 7.0), (9.0, 7.0));
        }
        BuiltinIcon::Channel => {
            line(painter, (2.0, 11.0), (13.0, 4.0));
            line(painter, (3.0, 14.0), (14.0, 7.0));
            line(painter, (5.0, 10.0), (6.0, 13.0));
        }
        BuiltinIcon::Levels => {
            line(painter, (3.0, 13.0), (13.0, 3.0));
            line(painter, (3.0, 11.0), (11.0, 3.0));
            line(painter, (3.0, 7.0), (7.0, 3.0));
            line(painter, (3.0, 3.0), (13.0, 13.0));
        }
        BuiltinIcon::Gann => {
            poly(
                painter,
                &[(3.0, 3.0), (13.0, 3.0), (13.0, 13.0), (3.0, 13.0)],
                true,
            );
            line(painter, (3.0, 3.0), (13.0, 13.0));
            line(painter, (3.0, 13.0), (13.0, 3.0));
        }
        BuiltinIcon::Shapes => {
            poly(painter, &[(3.0, 13.0), (7.0, 4.0), (11.0, 13.0)], true);
            circle(painter, (12.0, 5.0), 2.5, None, None);
        }
        BuiltinIcon::Arrow => {
            line(painter, (3.0, 13.0), (12.0, 4.0));
            poly(painter, &[(8.0, 4.0), (12.0, 4.0), (12.0, 8.0)], false);
        }
        BuiltinIcon::ShortPosition => {
            poly(painter, &[(3.0, 6.8), (8.0, 12.0), (13.0, 6.8)], false);
            line(painter, (8.0, 3.5), (8.0, 12.0));
            line(painter, (5.0, 3.5), (11.0, 3.5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    #[test]
    fn painter_emits_physical_items_relative_to_origin() {
        let theme = Theme::dark();
        let mut items = Vec::new();
        {
            let mut painter = Painter::new(&mut items, 100.0, 50.0, 40.0, 20.0, 2.0, 1.0, &theme);
            assert_eq!(painter.size(), (40.0, 20.0));
            painter.fill_rect(1.0, 2.0, 3.0, 4.0, Color::WHITE);
            painter.rounded_rect(
                0.0,
                0.0,
                10.0,
                10.0,
                2.0,
                Some(Color::BLACK),
                Some((1.0, Color::WHITE)),
            );
            painter.line(0.0, 0.0, 5.0, 5.0, Color::WHITE, 1.0);
            painter.polyline(
                &[(0.0, 0.0), (2.0, 2.0), (4.0, 0.0)],
                Color::WHITE,
                1.0,
                false,
            );
            painter.polygon(
                &[(0.0, 0.0), (3.0, 0.0), (0.0, 3.0)],
                Some(Color::WHITE),
                None,
            );
            painter.circle(10.0, 10.0, 5.0, Some(Color::WHITE), None);
            painter.text(2.0, 3.0, "hi", TypeToken::Body, Color::WHITE);
            painter.text_with(
                0.0,
                0.0,
                Some(30.0),
                "wrap",
                TypeToken::Mono,
                Color::WHITE,
                TextAlign::Center,
                true,
                true,
            );
            painter.push_clip(0.0, 0.0, 5.0, 5.0);
            painter.pop_clip();
            painter.pop_clip();
            painter.push_clip(0.0, 0.0, 2.0, 2.0);
            painter.finish();
        }
        assert!(items.len() >= 10);
        match &items[0] {
            DisplayItem::Rect { rect, .. } => {
                assert_eq!((rect.x, rect.y, rect.w, rect.h), (202.0, 104.0, 6.0, 8.0));
            }
            other => panic!("unexpected {other:?}"),
        }
        match &items[1] {
            DisplayItem::Rect { radius, border, .. } => {
                assert_eq!(*radius, 4.0);
                assert_eq!(border.map(|b| b.width), Some(2.0));
            }
            other => panic!("unexpected {other:?}"),
        }
        let text_item = items
            .iter()
            .find(|item| matches!(item, DisplayItem::Text { text, .. } if text == "hi"))
            .expect("text");
        match text_item {
            DisplayItem::Text { x, y, style, .. } => {
                assert_eq!((*x, *y), (204.0, 106.0));
                assert_eq!(style.size_px, 26.0);
            }
            _ => unreachable!(),
        }
        let pushes = items
            .iter()
            .filter(|i| matches!(i, DisplayItem::PushClip { .. }))
            .count();
        let pops = items
            .iter()
            .filter(|i| matches!(i, DisplayItem::PopClip))
            .count();
        assert_eq!(pushes, 2);
        assert_eq!(pops, 2);
    }

    #[test]
    fn all_icons_paint_without_panicking() {
        let theme = Theme::dark();
        let icons = [
            BuiltinIcon::Check,
            BuiltinIcon::Close,
            BuiltinIcon::Plus,
            BuiltinIcon::Minus,
            BuiltinIcon::Search,
            BuiltinIcon::ChevronDown,
            BuiltinIcon::ChevronUp,
            BuiltinIcon::ChevronLeft,
            BuiltinIcon::ChevronRight,
            BuiltinIcon::Dots,
            BuiltinIcon::Warning,
            BuiltinIcon::Info,
            BuiltinIcon::Error,
            BuiltinIcon::Success,
            BuiltinIcon::Gear,
            BuiltinIcon::Play,
            BuiltinIcon::Pause,
            BuiltinIcon::Eye,
            BuiltinIcon::Lock,
            BuiltinIcon::Bell,
            BuiltinIcon::Refresh,
            BuiltinIcon::SortAsc,
            BuiltinIcon::SortDesc,
            BuiltinIcon::Trash,
            BuiltinIcon::Edit,
            BuiltinIcon::Star,
            BuiltinIcon::Folder,
            BuiltinIcon::List,
            BuiltinIcon::Chart,
            BuiltinIcon::Circle,
            BuiltinIcon::Path,
            BuiltinIcon::Brush,
            BuiltinIcon::LongPosition,
            BuiltinIcon::ShortPosition,
            BuiltinIcon::ArrowRight,
            BuiltinIcon::Magnet,
            BuiltinIcon::Keep,
            BuiltinIcon::EyeOff,
            BuiltinIcon::Unlock,
            BuiltinIcon::Ruler,
            BuiltinIcon::Eraser,
            BuiltinIcon::TextGlyph,
            BuiltinIcon::Crosshair,
            BuiltinIcon::Group,
            BuiltinIcon::ZoomIn,
            BuiltinIcon::Channel,
            BuiltinIcon::Levels,
            BuiltinIcon::Gann,
            BuiltinIcon::Shapes,
            BuiltinIcon::Arrow,
        ];
        for icon in icons {
            let mut items = Vec::new();
            let mut painter = Painter::new(&mut items, 0.0, 0.0, 16.0, 16.0, 1.0, 1.0, &theme);
            paint_icon(&mut painter, icon, 0.0, 0.0, 16.0, Color::WHITE);
            painter.finish();
            assert!(!items.is_empty(), "icon {icon:?} drew nothing");
        }
    }
}

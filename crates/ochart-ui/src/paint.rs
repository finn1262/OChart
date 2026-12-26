//! Painting pass: emits the physical-pixel display list and the accessibility semantics tree.
//!
//! Painting walks the laid-out frame tree in paint order (base tree, popups, tooltip, modal
//! scrim + dialogs, command palette, toasts), converts logical coordinates to physical pixels
//! (`logical * dpi_scale`) and builds one [`ochart_render::DisplayItem`] per visual element.
//! Text is emitted with physical [`ochart_text::TextStyle`] sizes measured by the same
//! rasterizer used for layout; the application renders the list with
//! [`ochart_render::Renderer::build_frame`] and a [`crate::text_bridge::RenderTextBridge`].

use ochart_render::TextStyle;
use ochart_render::{Border, Color, DisplayItem, DisplayList, Point, Rect, Stroke, TextAlign};
use ochart_text::TextRasterizer;

use crate::builder::{format_compact, format_number};
use crate::command::CommandRegistry;
use crate::geom::LRect;
use crate::id::Id;
use crate::painter::{BuiltinIcon, Painter, paint_icon};
use crate::routing::scrollbar_geometry;
use crate::semantics::{Role, SemanticsAction, SemanticsNode, StateFlags};
use crate::state::{Capture, PopupKind, TextBuffer, UiState};
use crate::text_util;
use crate::theme::{StatusKind, Theme, TypeToken};
use crate::tree::{
    ButtonVariant, FrameData, NodeKind, Orientation, PaletteLayout, palette_layout,
    toast_action_rect,
};

fn phys(dpi: f32, rect: LRect) -> Rect {
    Rect::new(rect.x * dpi, rect.y * dpi, rect.w * dpi, rect.h * dpi)
}

fn safe_scale(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

/// Drawing surface that converts logical coordinates to physical display items.
struct Canvas<'a, 't> {
    list: DisplayList,
    theme: &'a Theme,
    dpi: f32,
    text_scale: f32,
    text: &'t mut dyn TextRasterizer,
}

impl Canvas<'_, '_> {
    fn fill(&mut self, rect: LRect, color: Color) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        self.list.fill_rect(phys(self.dpi, rect), color);
    }

    fn rounded(
        &mut self,
        rect: LRect,
        radius: f32,
        fill: Option<Color>,
        border: Option<(f32, Color)>,
    ) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        self.list.rounded_rect(
            phys(self.dpi, rect),
            (radius.max(0.0)) * self.dpi,
            fill,
            border.map(|(width, color)| Border::new(width * self.dpi, color)),
        );
    }

    fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, color: Color, width: f32) {
        let dpi = self.dpi;
        self.list.line(
            Point::new(x1 * dpi, y1 * dpi),
            Point::new(x2 * dpi, y2 * dpi),
            color,
            width * dpi,
        );
    }

    fn circle(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        fill: Option<Color>,
        stroke: Option<(f32, Color)>,
    ) {
        let dpi = self.dpi;
        let points: Vec<Point> = (0..16)
            .map(|index| {
                let angle = std::f32::consts::TAU * (index as f32) / 16.0;
                Point::new(
                    (cx + radius * angle.cos()) * dpi,
                    (cy + radius * angle.sin()) * dpi,
                )
            })
            .collect();
        self.list.polygon(
            points,
            fill,
            stroke.map(|(width, color)| Stroke::new(width * dpi, color)),
        );
    }

    fn push_clip(&mut self, rect: LRect) {
        self.list.push_clip(phys(self.dpi, rect));
    }

    fn pop_clip(&mut self) {
        self.list.pop_clip();
    }

    fn focus_ring(&mut self, rect: LRect, radius: f32) {
        let outer = rect.expand(4.0);
        let inner = rect.expand(2.0);
        self.rounded(
            outer,
            radius + 4.0,
            None,
            Some((2.0, self.theme.focus.ring)),
        );
        self.rounded(
            inner,
            radius + 2.0,
            None,
            Some((2.0, self.theme.focus.inner)),
        );
    }

    fn style(&self, token: TypeToken) -> TextStyle {
        crate::text_bridge::to_render_style(&text_util::style_for(
            self.theme,
            token,
            self.dpi,
            self.text_scale,
        ))
    }

    /// Emits a text block whose top-left anchor is `rect`'s top-left, constrained to `rect.w`.
    #[allow(clippy::too_many_arguments)]
    fn text_in(
        &mut self,
        rect: LRect,
        text: &str,
        token: TypeToken,
        color: Color,
        align: TextAlign,
        wrap: bool,
        ellipsis: bool,
    ) {
        let dpi = self.dpi;
        self.list.text_with(
            rect.x * dpi,
            rect.y * dpi,
            Some(rect.w * dpi),
            text,
            self.style(token),
            color,
            align,
            wrap,
            ellipsis,
        );
    }

    /// Emits a single vertically centered line inside `area`.
    #[allow(clippy::too_many_arguments)]
    fn text_v(
        &mut self,
        area: LRect,
        text: &str,
        token: TypeToken,
        color: Color,
        align: TextAlign,
        ellipsis: bool,
    ) {
        let (_, line_h) =
            text_util::measure_line(self.theme, token, self.dpi, self.text_scale, "", self.text);
        let y = area.y + ((area.h - line_h) * 0.5).max(0.0);
        self.text_in(
            LRect::new(area.x, y, area.w, line_h),
            text,
            token,
            color,
            align,
            false,
            ellipsis,
        );
    }

    /// Draws a built-in vector icon centered in `area` at `size` logical pixels.
    fn icon(&mut self, icon: BuiltinIcon, area: LRect, size: f32, color: Color) {
        let size = size.min(area.w).min(area.h).max(0.0);
        if size <= 0.0 {
            return;
        }
        let x = area.x + (area.w - size) * 0.5;
        let y = area.y + (area.h - size) * 0.5;
        let mut painter = Painter::new(
            &mut self.list.items,
            x,
            y,
            size,
            size,
            self.dpi,
            self.text_scale,
            self.theme,
        );
        paint_icon(&mut painter, icon, 0.0, 0.0, size, color);
        painter.finish();
    }

    /// Extends the display list with widget-local custom items, offset by the node's final
    /// laid-out top-left corner (converted to physical pixels). Custom art therefore follows
    /// row flex distribution, scrolling, splitter resizes and modal centering/scroll.
    fn custom_items(&mut self, items: &[DisplayItem], origin_x: f32, origin_y: f32) {
        let dx = origin_x * self.dpi;
        let dy = origin_y * self.dpi;
        for item in items {
            let shifted = match item {
                DisplayItem::Rect {
                    rect,
                    radius,
                    fill,
                    border,
                } => DisplayItem::Rect {
                    rect: Rect::new(rect.x + dx, rect.y + dy, rect.w, rect.h),
                    radius: *radius,
                    fill: *fill,
                    border: *border,
                },
                DisplayItem::Line {
                    from,
                    to,
                    color,
                    width,
                } => DisplayItem::Line {
                    from: Point::new(from.x + dx, from.y + dy),
                    to: Point::new(to.x + dx, to.y + dy),
                    color: *color,
                    width: *width,
                },
                DisplayItem::Polyline {
                    points,
                    color,
                    width,
                    closed,
                } => DisplayItem::Polyline {
                    points: points
                        .iter()
                        .map(|point| Point::new(point.x + dx, point.y + dy))
                        .collect(),
                    color: *color,
                    width: *width,
                    closed: *closed,
                },
                DisplayItem::Polygon {
                    points,
                    fill,
                    stroke,
                } => DisplayItem::Polygon {
                    points: points
                        .iter()
                        .map(|point| Point::new(point.x + dx, point.y + dy))
                        .collect(),
                    fill: *fill,
                    stroke: *stroke,
                },
                DisplayItem::Text {
                    x,
                    y,
                    max_width,
                    text,
                    style,
                    color,
                    align,
                    wrap,
                    ellipsis,
                } => DisplayItem::Text {
                    x: x + dx,
                    y: y + dy,
                    max_width: *max_width,
                    text: text.clone(),
                    style: style.clone(),
                    color: *color,
                    align: *align,
                    wrap: *wrap,
                    ellipsis: *ellipsis,
                },
                DisplayItem::PushClip { rect } => DisplayItem::PushClip {
                    rect: Rect::new(rect.x + dx, rect.y + dy, rect.w, rect.h),
                },
                DisplayItem::PopClip => DisplayItem::PopClip,
            };
            self.list.items.push(shifted);
        }
    }
}
struct PaintCtx<'a, 't> {
    frame: &'a FrameData,
    state: &'a mut UiState,
    commands: &'a CommandRegistry,
    canvas: Canvas<'a, 't>,
    now_ms: i64,
    reduced_motion: bool,
}

/// Result of the paint pass.
pub(crate) struct PaintOutput {
    pub display_list: DisplayList,
    pub clear: Color,
    pub semantics: Vec<SemanticsNode>,
}

/// Paints the frame and builds the semantics tree.
pub(crate) fn paint(
    frame: &FrameData,
    state: &mut UiState,
    theme: &Theme,
    commands: &CommandRegistry,
    text: &mut dyn TextRasterizer,
    reduced_motion: bool,
) -> PaintOutput {
    let dpi = safe_scale(frame.dpi);
    let text_scale = safe_scale(frame.text_scale);
    let mut ctx = PaintCtx {
        frame,
        state,
        commands,
        canvas: Canvas {
            list: DisplayList::new(),
            theme,
            dpi,
            text_scale,
            text,
        },
        now_ms: frame.now_ms,
        reduced_motion,
    };
    ctx.paint_all();
    let semantics_root = build_semantics_root(
        ctx.frame,
        ctx.state,
        theme,
        commands,
        ctx.canvas.text,
        dpi,
        text_scale,
        ctx.now_ms,
    );
    PaintOutput {
        display_list: ctx.canvas.list,
        clear: theme.surfaces.canvas,
        semantics: vec![semantics_root],
    }
}

impl<'a, 't> PaintCtx<'a, 't> {
    fn paint_all(&mut self) {
        let root_children = self.frame.nodes[self.frame.root].children.clone();
        for child in root_children {
            self.paint_node(child);
        }
        self.paint_tooltip();
        self.paint_modals();
        // Popups paint above modals so dropdowns and menus opened from dialog controls sit on
        // top of the dialog (base-layer popups are only open when no modal is active).
        self.paint_popup();
        self.paint_palette();
        self.paint_toasts();
    }

    fn scrollbar_visible(&self, idx: usize) -> bool {
        let node = &self.frame.nodes[idx];
        let id = node.id;
        if node.hovered {
            return true;
        }
        if matches!(self.state.capture, Some(Capture::ScrollThumb { owner, .. }) if owner == id) {
            return true;
        }
        if crate::tree::focused_in_subtree(self.frame, self.state.focus, idx) {
            return true;
        }
        if let Some(last) = self.state.node_ref(id).and_then(|s| s.scroll_last_ms) {
            if self.now_ms - last < 1200 {
                return true;
            }
        }
        false
    }

    fn paint_scrollbar(&mut self, idx: usize, rect: LRect, content_h: f32, viewport_h: f32) {
        if !self.scrollbar_visible(idx) {
            return;
        }
        let id = self.frame.nodes[idx].id;
        let offset = self.state.node_ref(id).map_or(0.0, |s| s.scroll);
        let theme = self.canvas.theme;
        if let Some((thumb, _)) = scrollbar_geometry(rect, content_h, viewport_h, offset, theme) {
            let dragging = matches!(self.state.capture, Some(Capture::ScrollThumb { owner, .. }) if owner == id);
            let color = if dragging {
                theme.accent.default
            } else {
                theme.borders.strong
            };
            self.canvas
                .rounded(thumb, theme.radii.xs + 1.0, Some(color), None);
        }
    }

    fn paint_node(&mut self, idx: usize) {
        let theme = self.canvas.theme;
        let id = self.frame.nodes[idx].id;
        let rect = self.frame.nodes[idx].rect;
        let hovered = self.frame.nodes[idx].hovered;
        let pressed = self.state.pressed == Some(id);
        let focused = self.frame.nodes[idx].focus_visible && self.frame.nodes[idx].focused;
        let disabled = self.frame.nodes[idx].disabled;

        match &self.frame.nodes[idx].kind {
            NodeKind::Root
            | NodeKind::Column
            | NodeKind::Row
            | NodeKind::Grid
            | NodeKind::Stack
            | NodeKind::Spacer { .. }
            | NodeKind::Tooltip { .. } => {
                let children = self.frame.nodes[idx].children.clone();
                for child in children {
                    self.paint_node(child);
                }
            }
            NodeKind::Frame { style } => {
                let style = *style;
                self.canvas
                    .rounded(rect, style.radius, style.fill, style.border);
                let children = self.frame.nodes[idx].children.clone();
                for child in children {
                    self.paint_node(child);
                }
            }
            NodeKind::Toolbar { surface } => {
                if *surface {
                    self.canvas.fill(rect, theme.surfaces.panel);
                    self.canvas.line(
                        rect.x,
                        rect.bottom() - 0.5,
                        rect.right(),
                        rect.bottom() - 0.5,
                        theme.borders.default,
                        1.0,
                    );
                }
                let children = self.frame.nodes[idx].children.clone();
                for child in children {
                    self.paint_node(child);
                }
            }
            NodeKind::StatusBar { surface } => {
                if *surface {
                    self.canvas.fill(rect, theme.surfaces.panel);
                    self.canvas.line(
                        rect.x,
                        rect.y + 0.5,
                        rect.right(),
                        rect.y + 0.5,
                        theme.borders.default,
                        1.0,
                    );
                }
                let children = self.frame.nodes[idx].children.clone();
                for child in children {
                    self.paint_node(child);
                }
            }
            NodeKind::Split(data) => {
                let data = data.clone();
                let active = hovered || pressed || focused;
                let line_color = if active {
                    theme.accent.default
                } else {
                    theme.borders.default
                };
                match data.orientation {
                    Orientation::Horizontal => {
                        let cx = data.handle_rect.x + data.handle_rect.w * 0.5;
                        self.canvas.line(
                            cx,
                            data.handle_rect.y,
                            cx,
                            data.handle_rect.bottom(),
                            theme.borders.default,
                            1.0,
                        );
                        let grip_h = 24.0_f32.min(data.handle_rect.h - 8.0).max(4.0);
                        let grip = LRect::new(
                            cx - 2.0,
                            data.handle_rect.y + (data.handle_rect.h - grip_h) * 0.5,
                            4.0,
                            grip_h,
                        );
                        self.canvas.rounded(
                            grip,
                            theme.radii.xs,
                            Some(if active {
                                line_color
                            } else {
                                theme.borders.strong
                            }),
                            None,
                        );
                    }
                    Orientation::Vertical => {
                        let cy = data.handle_rect.y + data.handle_rect.h * 0.5;
                        self.canvas.line(
                            data.handle_rect.x,
                            cy,
                            data.handle_rect.right(),
                            cy,
                            theme.borders.default,
                            1.0,
                        );
                        let grip_w = 24.0_f32.min(data.handle_rect.w - 8.0).max(4.0);
                        let grip = LRect::new(
                            data.handle_rect.x + (data.handle_rect.w - grip_w) * 0.5,
                            cy - 2.0,
                            grip_w,
                            4.0,
                        );
                        self.canvas.rounded(
                            grip,
                            theme.radii.xs,
                            Some(if active {
                                line_color
                            } else {
                                theme.borders.strong
                            }),
                            None,
                        );
                    }
                }
                let children = self.frame.nodes[idx].children.clone();
                for child in children {
                    self.paint_node(child);
                }
                if focused {
                    self.canvas.focus_ring(data.handle_rect, 2.0);
                }
            }
            NodeKind::ScrollArea(data) => {
                let content_h = data.content_h;
                let viewport_h = data.viewport_h;
                self.canvas.push_clip(rect);
                let children = self.frame.nodes[idx].children.clone();
                for child in children {
                    self.paint_node(child);
                }
                self.canvas.pop_clip();
                self.paint_scrollbar(idx, rect, content_h, viewport_h);
                if focused {
                    self.canvas.focus_ring(rect, theme.radii.sm);
                }
            }
            NodeKind::VirtualList(data) => {
                let data = data.clone();
                let selected = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.list.as_ref())
                    .and_then(|list| list.selected);
                self.canvas.push_clip(rect);
                for entry in &data.rows {
                    let (rrect, rhovered) = {
                        let row_node = &self.frame.nodes[entry.node];
                        (row_node.rect, row_node.hovered)
                    };
                    if selected == Some(entry.index) {
                        self.canvas.fill(rrect, theme.surfaces.selected);
                        self.canvas.fill(
                            LRect::new(rrect.x, rrect.y, 2.0, rrect.h),
                            theme.accent.default,
                        );
                    } else if rhovered {
                        self.canvas.fill(rrect, theme.surfaces.hover);
                    }
                    let children = self.frame.nodes[entry.node].children.clone();
                    for child in children {
                        self.paint_node(child);
                    }
                }
                self.canvas.pop_clip();
                self.paint_scrollbar(idx, rect, data.content_h, data.viewport_h);
                if focused {
                    self.canvas.focus_ring(rect, theme.radii.sm);
                }
            }
            NodeKind::Label {
                text,
                token,
                color,
                wrap,
                center,
            } => {
                let token = *token;
                let color = if disabled {
                    theme.text.disabled
                } else {
                    *color
                };
                let align = if *center {
                    TextAlign::Center
                } else {
                    TextAlign::Left
                };
                self.canvas
                    .text_in(rect, text, token, color, align, *wrap, !*wrap);
            }
            NodeKind::Badge {
                label,
                fg,
                bg,
                border,
            } => {
                self.canvas.rounded(
                    rect,
                    theme.radii.sm,
                    Some(if disabled { theme.surfaces.input } else { *bg }),
                    Some((
                        1.0,
                        if disabled {
                            theme.borders.subtle
                        } else {
                            *border
                        },
                    )),
                );
                self.canvas.text_v(
                    rect,
                    label,
                    TypeToken::Caption,
                    if disabled { theme.text.disabled } else { *fg },
                    TextAlign::Center,
                    true,
                );
            }
            NodeKind::Button {
                label,
                variant,
                icon,
            } => {
                let variant = *variant;
                let icon = *icon;
                if variant == ButtonVariant::Ghost {
                    let fg = if disabled {
                        theme.text.disabled
                    } else {
                        theme.text.primary
                    };
                    if !disabled && (hovered || pressed) {
                        let fill = if pressed {
                            theme.surfaces.active
                        } else {
                            theme.surfaces.hover
                        };
                        self.canvas.rounded(rect, theme.radii.sm, Some(fill), None);
                    }
                    // Same text layout call as a semibold label so a link button is visually
                    // identical to plain text at rest.
                    self.canvas.text_in(
                        rect,
                        label,
                        TypeToken::BodyStrong,
                        fg,
                        TextAlign::Left,
                        true,
                        false,
                    );
                    if focused {
                        self.canvas.focus_ring(rect, theme.radii.sm);
                    }
                } else {
                    let (bg, border_color, fg) = match (variant, disabled) {
                        (_, true) => (
                            theme.surfaces.input,
                            theme.borders.subtle,
                            theme.text.disabled,
                        ),
                        (ButtonVariant::Primary, false) => {
                            let fill = theme.accent_fill(hovered, pressed);
                            (fill, fill, theme.text.on_accent)
                        }
                        (ButtonVariant::Danger, false) => {
                            let base = theme.status.danger;
                            let fill = if pressed {
                                base.lerp(Color::BLACK, 0.12)
                            } else if hovered {
                                base.lerp(Color::WHITE, 0.12)
                            } else {
                                base
                            };
                            (fill, fill, theme.text_on_status(StatusKind::Error))
                        }
                        (ButtonVariant::Default, false) | (ButtonVariant::Ghost, false) => {
                            let fill = if pressed {
                                theme.surfaces.active
                            } else if hovered {
                                theme.surfaces.hover
                            } else {
                                theme.surfaces.input
                            };
                            (fill, theme.borders.strong, theme.text.primary)
                        }
                    };
                    self.canvas
                        .rounded(rect, theme.radii.sm, Some(bg), Some((1.0, border_color)));
                    let pad_x = theme.spacing.md;
                    if let Some(icon) = icon {
                        let icon_rect = LRect::new(rect.x + pad_x, rect.y, 16.0, rect.h);
                        self.canvas.icon(icon, icon_rect, 16.0, fg);
                        let label_rect = LRect::new(
                            rect.x + pad_x + 16.0 + 6.0,
                            rect.y,
                            (rect.w - 2.0 * pad_x - 16.0 - 6.0).max(4.0),
                            rect.h,
                        );
                        self.canvas.text_v(
                            label_rect,
                            label,
                            TypeToken::BodyStrong,
                            fg,
                            TextAlign::Left,
                            true,
                        );
                    } else {
                        let label_rect = LRect::new(
                            rect.x + theme.spacing.sm,
                            rect.y,
                            (rect.w - 2.0 * theme.spacing.sm).max(4.0),
                            rect.h,
                        );
                        self.canvas.text_v(
                            label_rect,
                            label,
                            TypeToken::BodyStrong,
                            fg,
                            TextAlign::Center,
                            true,
                        );
                    }
                    if focused {
                        self.canvas.focus_ring(rect, theme.radii.sm);
                    }
                }
            }
            NodeKind::IconButton { icon, active, .. } => {
                let icon = *icon;
                let active = *active;
                if active {
                    self.canvas
                        .rounded(rect, theme.radii.sm, Some(theme.accent.subtle), None);
                }
                if hovered || pressed {
                    let fill = if pressed {
                        theme.surfaces.active
                    } else {
                        theme.surfaces.hover
                    };
                    self.canvas.rounded(rect, theme.radii.sm, Some(fill), None);
                }
                let color = if disabled {
                    theme.text.disabled
                } else if hovered || pressed {
                    theme.text.primary
                } else if active {
                    theme.accent.text
                } else {
                    theme.text.secondary
                };
                self.canvas.icon(icon, rect, 16.0, color);
                if focused {
                    self.canvas.focus_ring(rect, theme.radii.sm);
                }
            }
            NodeKind::Checkbox { label, checked } => {
                let checked = *checked;
                let box_size = theme.sizes.checkbox;
                let box_rect = LRect::new(
                    rect.x,
                    rect.y + (rect.h - box_size) * 0.5,
                    box_size,
                    box_size,
                );
                let (fill, border_color) = if disabled {
                    (theme.surfaces.input, theme.borders.subtle)
                } else if checked {
                    (theme.accent.default, theme.accent.default)
                } else {
                    (theme.surfaces.input, theme.borders.strong)
                };
                self.canvas.rounded(
                    box_rect,
                    theme.radii.xs,
                    Some(fill),
                    Some((1.0, border_color)),
                );
                if checked {
                    let glyph = if disabled {
                        theme.text.disabled
                    } else {
                        theme.text.on_accent
                    };
                    self.canvas.icon(BuiltinIcon::Check, box_rect, 12.0, glyph);
                }
                let label_rect = LRect::new(
                    box_rect.right() + theme.spacing.sm,
                    rect.y,
                    (rect.right() - box_rect.right() - theme.spacing.sm).max(4.0),
                    rect.h,
                );
                self.canvas.text_v(
                    label_rect,
                    label,
                    TypeToken::Body,
                    if disabled {
                        theme.text.disabled
                    } else {
                        theme.text.primary
                    },
                    TextAlign::Left,
                    true,
                );
                if focused {
                    self.canvas.focus_ring(box_rect, theme.radii.xs);
                }
            }
            NodeKind::Toggle { label, on } => {
                let on = *on;
                let track = LRect::new(
                    rect.x,
                    rect.y + (rect.h - theme.sizes.toggle_h) * 0.5,
                    theme.sizes.toggle_w,
                    theme.sizes.toggle_h,
                );
                let fill = if disabled {
                    theme.surfaces.active
                } else if on {
                    theme.accent.default
                } else {
                    theme.surfaces.active
                };
                let border = if on {
                    None
                } else if disabled {
                    Some((1.0, theme.borders.subtle))
                } else {
                    Some((1.0, theme.borders.strong))
                };
                self.canvas
                    .rounded(track, theme.radii.pill, Some(fill), border);
                let knob_radius = theme.sizes.toggle_knob * 0.5;
                let margin = (theme.sizes.toggle_h - theme.sizes.toggle_knob) * 0.5;
                let knob_cx = if on {
                    track.right() - margin - knob_radius
                } else {
                    track.x + margin + knob_radius
                };
                let knob_color = if disabled {
                    theme.text.disabled
                } else if on {
                    theme.text.on_accent
                } else {
                    theme.text.secondary
                };
                self.canvas.circle(
                    knob_cx,
                    track.y + theme.sizes.toggle_h * 0.5,
                    knob_radius,
                    Some(knob_color),
                    None,
                );
                let label_rect = LRect::new(
                    track.right() + theme.spacing.sm,
                    rect.y,
                    (rect.right() - track.right() - theme.spacing.sm).max(4.0),
                    rect.h,
                );
                self.canvas.text_v(
                    label_rect,
                    label,
                    TypeToken::Body,
                    if disabled {
                        theme.text.disabled
                    } else {
                        theme.text.primary
                    },
                    TextAlign::Left,
                    true,
                );
                if focused {
                    self.canvas
                        .focus_ring(track, theme.radii.pill.min(track.h * 0.5));
                }
            }
            NodeKind::RadioGroup { options, selected } => {
                let options = options.clone();
                let selected = (*selected).min(options.len().saturating_sub(1));
                let row_h = theme.sizes.row_tree;
                let glyph = theme.sizes.checkbox;
                for (index, option) in options.iter().enumerate() {
                    let row_y = rect.y + (index as f32) * row_h;
                    let cy = row_y + row_h * 0.5;
                    let cx = rect.x + glyph * 0.5;
                    let ring_color = if disabled {
                        theme.borders.subtle
                    } else {
                        theme.borders.strong
                    };
                    self.canvas.circle(
                        cx,
                        cy,
                        glyph * 0.5 - 0.75,
                        Some(theme.surfaces.input),
                        Some((1.5, ring_color)),
                    );
                    if index == selected {
                        let dot = if disabled {
                            theme.text.disabled
                        } else {
                            theme.accent.default
                        };
                        self.canvas.circle(cx, cy, 4.0, Some(dot), None);
                    }
                    let label_rect = LRect::new(
                        rect.x + glyph + theme.spacing.sm,
                        row_y,
                        (rect.w - glyph - theme.spacing.sm).max(4.0),
                        row_h,
                    );
                    let color = if disabled {
                        theme.text.disabled
                    } else if index == selected {
                        theme.text.primary
                    } else {
                        theme.text.secondary
                    };
                    self.canvas.text_v(
                        label_rect,
                        option,
                        TypeToken::Body,
                        color,
                        TextAlign::Left,
                        true,
                    );
                }
                if focused {
                    let ring_rect = LRect::new(
                        rect.x,
                        rect.y + (selected as f32) * row_h + (row_h - glyph) * 0.5,
                        glyph,
                        glyph,
                    );
                    self.canvas.focus_ring(ring_rect, glyph * 0.5);
                }
            }
            NodeKind::Tabs {
                tabs,
                selected,
                vertical,
            } => {
                let tabs = tabs.clone();
                let selected = (*selected).min(tabs.len().saturating_sub(1));
                let vertical = *vertical;
                let mut widths = Vec::with_capacity(tabs.len());
                for tab in &tabs {
                    let (w, _) = text_util::measure_line(
                        theme,
                        TypeToken::BodyStrong,
                        self.canvas.dpi,
                        self.canvas.text_scale,
                        tab,
                        self.canvas.text,
                    );
                    widths.push((w + 2.0 * theme.spacing.md).max(theme.sizes.tab_min_width));
                }
                // Tabs wider than the strip are clipped to the strip bounds.
                self.canvas.push_clip(rect);
                if vertical {
                    self.canvas.line(
                        rect.right() - 0.5,
                        rect.y,
                        rect.right() - 0.5,
                        rect.bottom(),
                        theme.borders.default,
                        1.0,
                    );
                } else {
                    self.canvas.line(
                        rect.x,
                        rect.bottom() - 0.5,
                        rect.right(),
                        rect.bottom() - 0.5,
                        theme.borders.default,
                        1.0,
                    );
                }
                let row_h = theme.sizes.tab_height;
                let mut cursor = rect.x;
                let mut cursor_y = rect.y;
                for (index, tab) in tabs.iter().enumerate() {
                    let w = widths[index];
                    let tab_rect = if vertical {
                        LRect::new(rect.x, cursor_y, rect.w, row_h)
                    } else {
                        LRect::new(cursor, rect.y, w, rect.h)
                    };
                    if index == selected {
                        self.canvas.fill(tab_rect, theme.surfaces.selected);
                        if vertical {
                            self.canvas.fill(
                                LRect::new(tab_rect.x, tab_rect.y, 2.0, tab_rect.h),
                                theme.accent.default,
                            );
                        } else {
                            self.canvas.fill(
                                LRect::new(cursor, rect.bottom() - 2.0, w, 2.0),
                                theme.accent.default,
                            );
                        }
                        let inset = if vertical { 12.0 } else { 8.0 };
                        let text_rect = tab_rect.shrink(crate::geom::Insets::symmetric(inset, 0.0));
                        self.canvas.text_v(
                            text_rect,
                            tab,
                            TypeToken::BodyStrong,
                            if disabled {
                                theme.text.disabled
                            } else {
                                theme.text.primary
                            },
                            if vertical {
                                TextAlign::Left
                            } else {
                                TextAlign::Center
                            },
                            true,
                        );
                    } else {
                        let inset = if vertical { 12.0 } else { 8.0 };
                        let text_rect = tab_rect.shrink(crate::geom::Insets::symmetric(inset, 0.0));
                        self.canvas.text_v(
                            text_rect,
                            tab,
                            TypeToken::Body,
                            if disabled {
                                theme.text.disabled
                            } else {
                                theme.text.secondary
                            },
                            if vertical {
                                TextAlign::Left
                            } else {
                                TextAlign::Center
                            },
                            true,
                        );
                    }
                    if vertical {
                        cursor_y += row_h;
                    } else {
                        cursor += w;
                    }
                }
                self.canvas.pop_clip();
                if focused {
                    self.canvas.focus_ring(rect, theme.radii.sm);
                }
            }
            NodeKind::Swatch {
                color, selected, ..
            } => {
                let color = *color;
                let selected = *selected;
                let border_w = if selected { 2.0 } else { 1.0 };
                let border_color = if selected {
                    theme.accent.default
                } else if hovered || pressed {
                    theme.borders.strong
                } else {
                    theme.borders.default
                };
                self.canvas.rounded(
                    rect,
                    theme.radii.sm,
                    Some(if pressed {
                        theme.surfaces.active
                    } else if hovered {
                        theme.surfaces.hover
                    } else {
                        theme.surfaces.input
                    }),
                    Some((border_w, border_color)),
                );
                let inner = rect.shrink(crate::geom::Insets::all(4.0));
                self.canvas
                    .rounded(inner, 2.0, Some(color), Some((1.0, theme.borders.subtle)));
                if focused {
                    self.canvas.focus_ring(rect, theme.radii.sm);
                }
            }
            NodeKind::TextInput { placeholder, .. } => {
                let placeholder = placeholder.clone();
                let has_focus = self.state.focus == Some(id);
                let border_color = if disabled {
                    theme.borders.subtle
                } else if has_focus {
                    theme.accent.default
                } else {
                    theme.borders.strong
                };
                self.canvas.rounded(
                    rect,
                    theme.radii.sm,
                    Some(theme.surfaces.input),
                    Some((1.0, border_color)),
                );
                let area = LRect::new(
                    rect.x + 8.0,
                    rect.y + 2.0,
                    (rect.w - 16.0).max(4.0),
                    (rect.h - 4.0).max(4.0),
                );
                let clip = LRect::new(
                    rect.x + 4.0,
                    rect.y + 2.0,
                    (rect.w - 8.0).max(4.0),
                    (rect.h - 4.0).max(4.0),
                );
                let mut buffer = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.text.clone())
                    .unwrap_or_default();
                paint_editor(
                    &mut self.canvas,
                    theme,
                    self.now_ms,
                    area,
                    clip,
                    &mut buffer,
                    has_focus,
                    disabled,
                    &placeholder,
                );
                self.state.nodes.entry(id).or_default().text = Some(buffer);
                if focused {
                    self.canvas.focus_ring(rect, theme.radii.sm);
                }
            }
            NodeKind::NumericInput {
                min,
                max,
                step,
                decimals,
                value,
                ..
            } => {
                let (min, max, step, decimals, value) = (*min, *max, *step, *decimals, *value);
                let has_focus = self.state.focus == Some(id);
                let border_color = if disabled {
                    theme.borders.subtle
                } else if has_focus {
                    theme.accent.default
                } else {
                    theme.borders.strong
                };
                self.canvas.rounded(
                    rect,
                    theme.radii.sm,
                    Some(theme.surfaces.input),
                    Some((1.0, border_color)),
                );
                let editing = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.numeric.as_ref())
                    .is_some_and(|numeric| numeric.editing);
                let numeric_state = self.state.node_ref(id).and_then(|s| s.numeric.clone());
                let _ = (min, max, step);
                let effective = numeric_state.as_ref().map_or(value, |n| n.value);
                let area = LRect::new(
                    rect.x + 8.0,
                    rect.y + 2.0,
                    (rect.w - 48.0 - 14.0).max(8.0),
                    (rect.h - 4.0).max(4.0),
                );
                let clip = LRect::new(
                    rect.x + 4.0,
                    rect.y + 2.0,
                    (rect.w - 48.0 - 6.0).max(4.0),
                    (rect.h - 4.0).max(4.0),
                );
                if has_focus && editing {
                    let mut buffer = self
                        .state
                        .node_ref(id)
                        .and_then(|state| state.text.clone())
                        .unwrap_or_default();
                    paint_editor(
                        &mut self.canvas,
                        theme,
                        self.now_ms,
                        area,
                        clip,
                        &mut buffer,
                        true,
                        disabled,
                        "",
                    );
                    self.state.nodes.entry(id).or_default().text = Some(buffer);
                } else {
                    let mut buffer = TextBuffer::with_text(&format_number(effective, decimals));
                    buffer.caret = 0;
                    buffer.anchor = 0;
                    paint_editor(
                        &mut self.canvas,
                        theme,
                        self.now_ms,
                        area,
                        clip,
                        &mut buffer,
                        false,
                        disabled,
                        "",
                    );
                }
                // - / + step buttons.
                let minus_rect = LRect::new(rect.right() - 48.0, rect.y + 1.0, 24.0, rect.h - 2.0);
                let plus_rect = LRect::new(rect.right() - 24.0, rect.y + 1.0, 24.0, rect.h - 2.0);
                self.canvas.line(
                    minus_rect.x + 0.5,
                    rect.y + 3.0,
                    minus_rect.x + 0.5,
                    rect.bottom() - 3.0,
                    theme.borders.subtle,
                    1.0,
                );
                self.canvas.line(
                    plus_rect.x + 0.5,
                    rect.y + 3.0,
                    plus_rect.x + 0.5,
                    rect.bottom() - 3.0,
                    theme.borders.subtle,
                    1.0,
                );
                let glyph_color = if disabled {
                    theme.text.disabled
                } else {
                    theme.text.secondary
                };
                self.canvas
                    .icon(BuiltinIcon::Minus, minus_rect, 12.0, glyph_color);
                self.canvas
                    .icon(BuiltinIcon::Plus, plus_rect, 12.0, glyph_color);
                if focused {
                    self.canvas.focus_ring(rect, theme.radii.sm);
                }
            }
            NodeKind::Dropdown {
                options, selected, ..
            } => {
                let selected = (*selected).min(options.len().saturating_sub(1));
                let label = options.get(selected).map(String::as_str).unwrap_or("");
                let open = self
                    .state
                    .popup
                    .as_ref()
                    .is_some_and(|popup| popup.owner == id);
                let (fill, border_color) = if disabled {
                    (theme.surfaces.input, theme.borders.subtle)
                } else if open {
                    (theme.surfaces.input, theme.accent.default)
                } else if hovered {
                    (theme.surfaces.hover, theme.borders.strong)
                } else {
                    (theme.surfaces.input, theme.borders.strong)
                };
                self.canvas
                    .rounded(rect, theme.radii.sm, Some(fill), Some((1.0, border_color)));
                let text_rect = LRect::new(
                    rect.x + theme.spacing.sm,
                    rect.y,
                    (rect.w - theme.spacing.sm - 24.0).max(4.0),
                    rect.h,
                );
                self.canvas.text_v(
                    text_rect,
                    label,
                    TypeToken::Body,
                    if disabled {
                        theme.text.disabled
                    } else {
                        theme.text.primary
                    },
                    TextAlign::Left,
                    true,
                );
                self.canvas.icon(
                    BuiltinIcon::ChevronDown,
                    LRect::new(rect.right() - 22.0, rect.y, 16.0, rect.h),
                    12.0,
                    if disabled {
                        theme.text.disabled
                    } else {
                        theme.text.secondary
                    },
                );
                if focused {
                    self.canvas.focus_ring(rect, theme.radii.sm);
                }
            }
            NodeKind::Slider {
                min,
                max,
                step,
                value,
                show_value,
                label,
                track,
            } => {
                let (min, max, step, track) = (*min, *max, *step, *track);
                let _ = step;
                let effective = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.slider.as_ref())
                    .map_or(*value, |slider| slider.value);
                let _ = value;
                if let Some(label) = label {
                    let label_rect = LRect::new(
                        rect.x,
                        rect.y,
                        (track.x - rect.x - theme.spacing.sm).max(0.0),
                        rect.h,
                    );
                    self.canvas.text_v(
                        label_rect,
                        label,
                        TypeToken::Body,
                        if disabled {
                            theme.text.disabled
                        } else {
                            theme.text.secondary
                        },
                        TextAlign::Left,
                        true,
                    );
                }
                let ratio = if max > min {
                    ((effective - min) / (max - min)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.canvas
                    .rounded(track, track.h * 0.5, Some(theme.surfaces.active), None);
                let fill_w = track.w * ratio;
                if fill_w > 0.0 {
                    self.canvas.rounded(
                        LRect::new(track.x, track.y, fill_w, track.h),
                        track.h * 0.5,
                        Some(if disabled {
                            theme.text.disabled
                        } else {
                            theme.accent.default
                        }),
                        None,
                    );
                }
                let knob_cx = track.x + track.w * ratio;
                let knob_cy = track.y + track.h * 0.5;
                self.canvas
                    .circle(knob_cx, knob_cy, 7.0, Some(theme.surfaces.panel), None);
                self.canvas.circle(
                    knob_cx,
                    knob_cy,
                    5.0,
                    Some(if disabled {
                        theme.text.disabled
                    } else {
                        theme.accent.default
                    }),
                    None,
                );
                if *show_value {
                    let value_rect = LRect::new(
                        (track.right() + theme.spacing.sm).min(rect.right()),
                        rect.y,
                        (rect.right() - track.right() - theme.spacing.sm).max(0.0),
                        rect.h,
                    );
                    self.canvas.text_v(
                        value_rect,
                        &format_compact(effective),
                        TypeToken::Small,
                        theme.text.muted,
                        TextAlign::Right,
                        true,
                    );
                }
                if focused {
                    let ring_rect = LRect::new(
                        track.x - 8.0,
                        rect.y + 2.0,
                        track.w + 16.0,
                        (rect.h - 4.0).max(4.0),
                    );
                    self.canvas.focus_ring(ring_rect, theme.radii.sm);
                }
            }
            NodeKind::Progress { fraction, label } => {
                let fraction = (*fraction).clamp(0.0, 1.0);
                let label_w = match label {
                    Some(text) => {
                        text_util::measure_line(
                            theme,
                            TypeToken::Small,
                            self.canvas.dpi,
                            self.canvas.text_scale,
                            text,
                            self.canvas.text,
                        )
                        .0
                    }
                    None => 0.0,
                };
                let gap = if label.is_some() {
                    theme.spacing.sm
                } else {
                    0.0
                };
                let bar = LRect::new(
                    rect.x,
                    rect.y + (rect.h - 6.0) * 0.5,
                    (rect.w - label_w - gap).max(0.0),
                    6.0,
                );
                self.canvas
                    .rounded(bar, 3.0, Some(theme.surfaces.active), None);
                let fill_w = bar.w * fraction;
                if fill_w > 0.0 {
                    self.canvas.rounded(
                        LRect::new(bar.x, bar.y, fill_w, bar.h),
                        3.0,
                        Some(theme.accent.default),
                        None,
                    );
                }
                if let Some(label) = label {
                    let label_rect = LRect::new(rect.right() - label_w, rect.y, label_w, rect.h);
                    self.canvas.text_v(
                        label_rect,
                        label,
                        TypeToken::Small,
                        theme.text.secondary,
                        TextAlign::Right,
                        true,
                    );
                }
            }
            NodeKind::Spinner { label } => {
                let size = 16.0_f32;
                let cx = rect.x + size * 0.5;
                let cy = rect.y + rect.h * 0.5;
                let base_angle = if self.reduced_motion {
                    0.0_f32
                } else {
                    (self.now_ms.rem_euclid(900) as f32 / 900.0) * std::f32::consts::TAU
                };
                for dot in 0..8u8 {
                    let angle = base_angle + (dot as f32) * std::f32::consts::TAU / 8.0;
                    let px = cx + 5.5 * angle.cos();
                    let py = cy + 5.5 * angle.sin();
                    let alpha = 70u8.saturating_add(dot * 24);
                    let color = if disabled {
                        theme.text.disabled
                    } else {
                        theme.accent.default.with_alpha(alpha)
                    };
                    self.canvas.circle(px, py, 1.5, Some(color), None);
                }
                if let Some(label) = label {
                    let label_rect = LRect::new(
                        rect.x + size + theme.spacing.sm,
                        rect.y,
                        (rect.w - size - theme.spacing.sm).max(4.0),
                        rect.h,
                    );
                    self.canvas.text_v(
                        label_rect,
                        label,
                        TypeToken::Body,
                        if disabled {
                            theme.text.disabled
                        } else {
                            theme.text.secondary
                        },
                        TextAlign::Left,
                        true,
                    );
                }
            }
            NodeKind::Custom { items } => {
                self.canvas.custom_items(items, rect.x, rect.y);
            }
            NodeKind::MenuButton { label } => {
                let open = self
                    .state
                    .popup
                    .as_ref()
                    .is_some_and(|popup| popup.owner == id);
                let (fill, border_color) = if disabled {
                    (theme.surfaces.input, theme.borders.subtle)
                } else if pressed || open {
                    (theme.surfaces.active, theme.borders.strong)
                } else if hovered {
                    (theme.surfaces.hover, theme.borders.strong)
                } else {
                    (theme.surfaces.input, theme.borders.strong)
                };
                self.canvas
                    .rounded(rect, theme.radii.sm, Some(fill), Some((1.0, border_color)));
                let text_rect = LRect::new(
                    rect.x + theme.spacing.md,
                    rect.y,
                    (rect.w - 2.0 * theme.spacing.md - 12.0).max(4.0),
                    rect.h,
                );
                self.canvas.text_v(
                    text_rect,
                    label,
                    TypeToken::Body,
                    if disabled {
                        theme.text.disabled
                    } else {
                        theme.text.primary
                    },
                    TextAlign::Left,
                    true,
                );
                self.canvas.icon(
                    BuiltinIcon::ChevronDown,
                    LRect::new(rect.right() - 22.0, rect.y, 16.0, rect.h),
                    12.0,
                    if disabled {
                        theme.text.disabled
                    } else {
                        theme.text.secondary
                    },
                );
                if focused {
                    self.canvas.focus_ring(rect, theme.radii.sm);
                }
            }
            NodeKind::Modal(_)
            | NodeKind::Toast { .. }
            | NodeKind::MenuItem { .. }
            | NodeKind::ContextMenu => {}
        }
    }
}
#[allow(clippy::too_many_arguments)]
fn paint_editor(
    canvas: &mut Canvas<'_, '_>,
    theme: &Theme,
    now_ms: i64,
    area: LRect,
    clip: LRect,
    buffer: &mut TextBuffer,
    focused: bool,
    disabled: bool,
    placeholder: &str,
) {
    let dpi = canvas.dpi;
    let text_scale = canvas.text_scale;
    let token = TypeToken::Body;
    let (_, line_h) = text_util::measure_line(theme, token, dpi, text_scale, "", canvas.text);
    let visible_w = area.w.max(1.0);
    let caret_x = text_util::caret_x_logical(
        theme,
        token,
        dpi,
        text_scale,
        &buffer.text,
        buffer.caret,
        canvas.text,
    );
    if focused {
        if caret_x - buffer.scroll_x > visible_w - 2.0 {
            buffer.scroll_x = caret_x - visible_w + 2.0;
        }
        if caret_x - buffer.scroll_x < 0.0 {
            buffer.scroll_x = caret_x;
        }
    } else {
        buffer.scroll_x = 0.0;
    }
    buffer.scroll_x = buffer.scroll_x.max(0.0);
    let text_y = area.y + ((area.h - line_h) * 0.5).max(0.0);
    canvas.push_clip(clip);
    if buffer.text.is_empty() {
        if !placeholder.is_empty() {
            let color = if disabled {
                theme.text.disabled
            } else {
                theme.text.muted
            };
            canvas.text_in(
                LRect::new(area.x, text_y, area.w, line_h),
                placeholder,
                token,
                color,
                TextAlign::Left,
                false,
                true,
            );
        }
    } else {
        if focused {
            if let Some((start, end)) = buffer.selection() {
                let layout = text_util::layout_single_line(
                    theme,
                    token,
                    dpi,
                    text_scale,
                    &buffer.text,
                    canvas.text,
                );
                for (rx, _ry, rw, _rh) in layout.selection_rects(start, end) {
                    let sel = LRect::new(
                        area.x + rx / dpi - buffer.scroll_x,
                        area.y + 1.0,
                        rw / dpi,
                        (area.h - 2.0).max(1.0),
                    );
                    canvas.fill(sel, theme.accent.default.with_alpha(110));
                }
            }
        }
        let text_rect = LRect::new(
            area.x - buffer.scroll_x,
            text_y,
            visible_w.max(2400.0),
            line_h,
        );
        canvas.text_in(
            text_rect,
            &buffer.text,
            token,
            if disabled {
                theme.text.disabled
            } else {
                theme.text.primary
            },
            TextAlign::Left,
            false,
            false,
        );
    }
    if focused && !disabled {
        let blink_on = now_ms - buffer.last_edit_ms < 500 || (now_ms / 530).rem_euclid(2) == 0;
        if blink_on {
            let cx = area.x + caret_x - buffer.scroll_x;
            canvas.fill(
                LRect::new(cx, area.y + 4.0, 1.5, (area.h - 8.0).max(2.0)),
                theme.text.primary,
            );
        }
    }
    canvas.pop_clip();
}

impl PaintCtx<'_, '_> {
    fn paint_popup(&mut self) {
        let Some(info) = self.frame.popup.clone() else {
            return;
        };
        let theme = self.canvas.theme;
        let hc = theme.is_high_contrast();
        self.canvas.rounded(
            info.rect,
            theme.radii.md,
            Some(theme.surfaces.raised),
            Some((
                if hc { 2.0 } else { 1.0 },
                if hc {
                    theme.borders.strong
                } else {
                    theme.borders.default
                },
            )),
        );
        let highlight = self.state.popup.as_ref().map(|popup| popup.highlight);
        match info.kind {
            PopupKind::Dropdown => {
                let (options, selected) = match &self.frame.nodes[info.owner].kind {
                    NodeKind::Dropdown {
                        options, selected, ..
                    } => (options.clone(), *selected),
                    _ => return,
                };
                for item in &info.items {
                    if highlight == Some(item.index) && item.enabled {
                        self.canvas.rounded(
                            item.rect,
                            theme.radii.sm,
                            Some(theme.surfaces.hover),
                            None,
                        );
                    }
                    let mut text_rect = LRect::new(
                        item.rect.x + 10.0,
                        item.rect.y,
                        (item.rect.w - 20.0).max(4.0),
                        item.rect.h,
                    );
                    if item.index == selected {
                        self.canvas.icon(
                            BuiltinIcon::Check,
                            LRect::new(item.rect.x + 6.0, item.rect.y, 16.0, item.rect.h),
                            12.0,
                            if item.enabled {
                                theme.accent.text
                            } else {
                                theme.text.disabled
                            },
                        );
                        text_rect.x += 16.0;
                        text_rect.w = (text_rect.w - 16.0).max(4.0);
                    }
                    let label = options.get(item.index).map(String::as_str).unwrap_or("");
                    self.canvas.text_v(
                        text_rect,
                        label,
                        TypeToken::Body,
                        if !item.enabled {
                            theme.text.disabled
                        } else if item.index == selected {
                            theme.text.primary
                        } else {
                            theme.text.secondary
                        },
                        TextAlign::Left,
                        true,
                    );
                }
            }
            PopupKind::Menu => {
                let item_nodes = self.frame.nodes[info.owner].menu_items.clone();
                for node_idx in item_nodes {
                    let Some(node) = self.frame.nodes.get(node_idx) else {
                        continue;
                    };
                    let r = node.rect;
                    let (label, shortcut, enabled, danger, checked) = match &node.kind {
                        NodeKind::MenuItem {
                            label,
                            shortcut,
                            enabled,
                            danger,
                            checked,
                            ..
                        } => (label.clone(), shortcut.clone(), *enabled, *danger, *checked),
                        _ => continue,
                    };
                    match label {
                        None => {
                            let y = r.y + r.h * 0.5;
                            self.canvas.line(
                                r.x + 4.0,
                                y,
                                r.right() - 4.0,
                                y,
                                theme.borders.subtle,
                                1.0,
                            );
                        }
                        Some(label) => {
                            let is_highlight = info.items.iter().any(|item| {
                                item.node == Some(node_idx) && highlight == Some(item.index)
                            });
                            if is_highlight {
                                self.canvas.rounded(
                                    r,
                                    theme.radii.sm,
                                    Some(theme.surfaces.hover),
                                    None,
                                );
                            }
                            let color = if !enabled {
                                theme.text.disabled
                            } else if danger {
                                theme.status.danger
                            } else {
                                theme.text.primary
                            };
                            if checked == Some(true) {
                                self.canvas.icon(
                                    BuiltinIcon::Check,
                                    LRect::new(r.x + 4.0, r.y, 18.0, r.h),
                                    12.0,
                                    if enabled {
                                        theme.accent.text
                                    } else {
                                        theme.text.disabled
                                    },
                                );
                            }
                            let hint_w = match &shortcut {
                                Some(text) => {
                                    text_util::measure_line(
                                        theme,
                                        TypeToken::Small,
                                        self.canvas.dpi,
                                        self.canvas.text_scale,
                                        text,
                                        self.canvas.text,
                                    )
                                    .0
                                }
                                None => 0.0,
                            };
                            let reserve = if shortcut.is_some() {
                                hint_w + 16.0
                            } else {
                                10.0
                            };
                            let text_rect =
                                LRect::new(r.x + 26.0, r.y, (r.w - 26.0 - reserve).max(10.0), r.h);
                            self.canvas.text_v(
                                text_rect,
                                &label,
                                TypeToken::Body,
                                color,
                                TextAlign::Left,
                                true,
                            );
                            if let Some(shortcut) = shortcut {
                                let hint = LRect::new(r.right() - 10.0 - hint_w, r.y, hint_w, r.h);
                                self.canvas.text_v(
                                    hint,
                                    &shortcut,
                                    TypeToken::Small,
                                    if enabled {
                                        theme.text.muted
                                    } else {
                                        theme.text.disabled
                                    },
                                    TextAlign::Right,
                                    false,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn active_tooltip(&mut self) -> Option<(usize, String, LRect)> {
        if self.state.palette_open || self.frame.popup.is_some() || self.state.tooltip_suppressed {
            return None;
        }
        let modal_active = self.frame.modals.iter().any(|&idx| {
            let id = self.frame.nodes[idx].id;
            self.state.dismissed_modal != Some((self.state.frame, id))
        });
        if modal_active {
            return None;
        }
        let theme = self.canvas.theme;
        let bounds = self.frame.bounds;
        let tooltips = self.frame.tooltips.clone();
        for idx in tooltips {
            let id = self.frame.nodes[idx].id;
            let Some(start) = self.state.node_ref(id).and_then(|s| s.hover_start_ms) else {
                continue;
            };
            if self.now_ms - start < theme.motion.tooltip_delay_ms {
                continue;
            }
            let text = match &self.frame.nodes[idx].kind {
                NodeKind::Tooltip { text } => text.clone(),
                _ => continue,
            };
            let anchor = self.frame.nodes[idx].rect;
            let max_w = theme.sizes.tooltip_max_width.min(bounds.w - 16.0).max(40.0);
            let pad_x = 8.0_f32;
            let pad_y = 6.0_f32;
            let (text_w, _) = text_util::measure_line(
                theme,
                TypeToken::Small,
                self.canvas.dpi,
                self.canvas.text_scale,
                &text,
                self.canvas.text,
            );
            let content_w = text_w.min(max_w - 2.0 * pad_x).max(10.0);
            let text_h = text_util::block_height(
                theme,
                TypeToken::Small,
                self.canvas.dpi,
                self.canvas.text_scale,
                &text,
                content_w,
                true,
                false,
                self.canvas.text,
            );
            let w = content_w + 2.0 * pad_x;
            let h = text_h + 2.0 * pad_y;
            let x = (anchor.x + (anchor.w - w) * 0.5).clamp(
                bounds.x + 8.0,
                (bounds.right() - w - 8.0).max(bounds.x + 8.0),
            );
            let mut y = anchor.bottom() + 6.0;
            if y + h > bounds.bottom() - 8.0 {
                y = (anchor.y - 6.0 - h).max(bounds.y + 8.0);
            }
            return Some((idx, text, LRect::new(x, y, w, h)));
        }
        None
    }

    fn paint_tooltip(&mut self) {
        let Some((_idx, text, popup)) = self.active_tooltip() else {
            return;
        };
        let theme = self.canvas.theme;
        let border_w = if theme.is_high_contrast() { 2.0 } else { 1.0 };
        self.canvas.rounded(
            popup,
            theme.radii.md,
            Some(theme.surfaces.raised),
            Some((border_w, theme.borders.strong)),
        );
        let inner = LRect::new(
            popup.x + 8.0,
            popup.y + 6.0,
            (popup.w - 16.0).max(4.0),
            (popup.h - 12.0).max(4.0),
        );
        self.canvas.text_in(
            inner,
            &text,
            TypeToken::Small,
            theme.text.primary,
            TextAlign::Left,
            true,
            false,
        );
    }

    fn paint_modals(&mut self) {
        let modals = self.frame.modals.clone();
        let pointer = if self.state.pointer_inside {
            self.state.pointer
        } else {
            None
        };
        let theme = self.canvas.theme;
        let hc = theme.is_high_contrast();
        for (pos, &modal_idx) in modals.iter().enumerate() {
            let id = self.frame.nodes[modal_idx].id;
            if self.state.dismissed_modal == Some((self.state.frame, id)) {
                continue;
            }
            let data = match &self.frame.nodes[modal_idx].kind {
                NodeKind::Modal(data) => data.clone(),
                _ => continue,
            };
            let rect = self.frame.nodes[modal_idx].rect;
            self.canvas.fill(self.frame.bounds, theme.surfaces.scrim);
            self.canvas.rounded(
                rect,
                theme.radii.lg,
                Some(theme.surfaces.panel),
                Some((
                    if hc { 2.0 } else { 1.0 },
                    if hc {
                        theme.borders.strong
                    } else {
                        theme.borders.default
                    },
                )),
            );
            let pad_x = theme.sizes.dialog_padding_x;
            let header_h = theme.sizes.dialog_header;
            let header = LRect::new(
                rect.x + pad_x,
                rect.y,
                (rect.w - 2.0 * pad_x - 36.0).max(10.0),
                header_h,
            );
            self.canvas.text_v(
                header,
                &data.title,
                TypeToken::Title,
                theme.text.primary,
                TextAlign::Left,
                true,
            );
            if data.dismissible {
                let close_hover = pos + 1 == modals.len()
                    && pointer.is_some_and(|(x, y)| data.close_rect.contains(x, y));
                if close_hover {
                    self.canvas.rounded(
                        data.close_rect,
                        theme.radii.sm,
                        Some(theme.surfaces.hover),
                        None,
                    );
                }
                self.canvas.icon(
                    BuiltinIcon::Close,
                    data.close_rect,
                    16.0,
                    if close_hover {
                        theme.text.primary
                    } else {
                        theme.text.secondary
                    },
                );
            }
            let divider_y = rect.y + header_h - 0.5;
            self.canvas.line(
                rect.x,
                divider_y,
                rect.right(),
                divider_y,
                theme.borders.subtle,
                1.0,
            );
            self.canvas.push_clip(data.body_clip);
            let children = self.frame.nodes[modal_idx].children.clone();
            for child in children {
                self.paint_node(child);
            }
            self.canvas.pop_clip();
            if data.max_scroll > 0.0 {
                let lane_rect = LRect::new(rect.x, data.body_clip.y, rect.w, data.body_clip.h);
                if let Some((thumb, _)) = scrollbar_geometry(
                    lane_rect,
                    data.content_h,
                    data.body_clip.h,
                    data.scroll,
                    theme,
                ) {
                    self.canvas.rounded(
                        thumb,
                        theme.radii.xs + 1.0,
                        Some(theme.borders.strong),
                        None,
                    );
                }
            }
        }
    }

    fn palette_results(&self) -> Vec<crate::command::CommandSpec> {
        self.commands
            .filter(&self.state.palette.text)
            .into_iter()
            .cloned()
            .collect()
    }

    fn paint_palette(&mut self) {
        if !self.state.palette_open {
            return;
        }
        let results = self.palette_results();
        let len = results.len();
        let selected = if len == 0 {
            0
        } else {
            self.state.palette_selected.min(len - 1)
        };
        let theme = self.canvas.theme;
        let layout: PaletteLayout = palette_layout(self.frame.bounds, theme, len, selected);
        let hc = theme.is_high_contrast();
        self.canvas.fill(self.frame.bounds, theme.surfaces.scrim);
        self.canvas.rounded(
            layout.panel,
            theme.radii.md,
            Some(theme.surfaces.raised),
            Some((
                if hc { 2.0 } else { 1.0 },
                if hc {
                    theme.borders.strong
                } else {
                    theme.borders.default
                },
            )),
        );
        let query = self.state.palette.text.clone();
        let input_area = LRect::new(
            layout.input.x + 14.0,
            layout.input.y,
            (layout.input.w - 28.0).max(10.0),
            layout.input.h,
        );
        if query.is_empty() {
            self.canvas.text_v(
                input_area,
                "Type a command...",
                TypeToken::Body,
                theme.text.muted,
                TextAlign::Left,
                true,
            );
        } else {
            self.canvas.text_v(
                input_area,
                &query,
                TypeToken::Body,
                theme.text.primary,
                TextAlign::Left,
                true,
            );
        }
        let (_, line_h) = text_util::measure_line(
            theme,
            TypeToken::Body,
            self.canvas.dpi,
            self.canvas.text_scale,
            "",
            self.canvas.text,
        );
        let caret_x = input_area.x
            + text_util::caret_x_logical(
                theme,
                TypeToken::Body,
                self.canvas.dpi,
                self.canvas.text_scale,
                &query,
                query.len(),
                self.canvas.text,
            );
        let blink_on = self.now_ms - self.state.palette.last_edit_ms < 500
            || (self.now_ms / 530).rem_euclid(2) == 0;
        if blink_on {
            self.canvas.fill(
                LRect::new(
                    caret_x,
                    layout.input.y + (layout.input.h - line_h) * 0.5,
                    1.5,
                    line_h,
                ),
                theme.text.primary,
            );
        }
        self.canvas.line(
            layout.input.x,
            layout.input.bottom() - 0.5,
            layout.input.right(),
            layout.input.bottom() - 0.5,
            theme.borders.subtle,
            1.0,
        );
        let section_area = LRect::new(
            layout.section.x + 14.0,
            layout.section.y,
            (layout.section.w - 28.0).max(10.0),
            layout.section.h,
        );
        self.canvas.text_v(
            section_area,
            "COMMANDS",
            TypeToken::Caption,
            theme.text.muted,
            TextAlign::Left,
            false,
        );
        if layout.empty {
            let r = layout.row_rect(0);
            let message = if query.is_empty() {
                String::from("No commands registered")
            } else {
                format!("No commands match \"{query}\"")
            };
            self.canvas.text_v(
                r,
                &message,
                TypeToken::Body,
                theme.text.muted,
                TextAlign::Center,
                true,
            );
        } else {
            for slot in 0..layout.visible_rows {
                let index = layout.window_start + slot;
                let Some(command) = results.get(index) else {
                    continue;
                };
                let r = layout.row_rect(slot);
                let is_selected = index == selected;
                if is_selected {
                    self.canvas.fill(r, theme.surfaces.selected);
                    self.canvas.fill(
                        LRect::new(r.x, r.y + 6.0, 2.0, r.h - 12.0),
                        theme.accent.default,
                    );
                }
                let shortcut = command.shortcut_hint();
                let hint_w = match &shortcut {
                    Some(text) => {
                        text_util::measure_line(
                            theme,
                            TypeToken::Small,
                            self.canvas.dpi,
                            self.canvas.text_scale,
                            text,
                            self.canvas.text,
                        )
                        .0 + 16.0
                    }
                    None => 0.0,
                };
                let label_area =
                    LRect::new(r.x + 16.0, r.y, (r.w - 16.0 - hint_w - 14.0).max(10.0), r.h);
                self.canvas.text_v(
                    label_area,
                    &command.label,
                    if is_selected {
                        TypeToken::BodyStrong
                    } else {
                        TypeToken::Body
                    },
                    theme.text.primary,
                    TextAlign::Left,
                    true,
                );
                if let Some(text) = shortcut {
                    let hint_area = LRect::new(r.right() - hint_w - 14.0, r.y, hint_w, r.h);
                    self.canvas.text_v(
                        hint_area,
                        &text,
                        TypeToken::Small,
                        theme.text.muted,
                        TextAlign::Right,
                        false,
                    );
                }
            }
        }
        let footer = layout.footer;
        self.canvas.line(
            footer.x,
            footer.y + 0.5,
            footer.right(),
            footer.y + 0.5,
            theme.borders.subtle,
            1.0,
        );
        let hints = "Up/Down Navigate   Enter Run   Esc Close";
        self.canvas.text_v(
            LRect::new(footer.x + 14.0, footer.y, footer.w * 0.7, footer.h),
            hints,
            TypeToken::Small,
            theme.text.muted,
            TextAlign::Left,
            true,
        );
        let count_text = match len {
            0 => String::from("No results"),
            1 => String::from("1 result"),
            n => format!("{n} results"),
        };
        self.canvas.text_v(
            LRect::new(
                footer.right() - footer.w * 0.28 - 14.0,
                footer.y,
                footer.w * 0.28,
                footer.h,
            ),
            &count_text,
            TypeToken::Small,
            theme.text.muted,
            TextAlign::Right,
            true,
        );
    }

    fn paint_toasts(&mut self) {
        let theme = self.canvas.theme;
        let toasts: Vec<usize> = self
            .frame
            .toasts
            .iter()
            .copied()
            .filter(|&idx| {
                let id = self.frame.nodes[idx].id;
                self.state
                    .node_ref(id)
                    .is_none_or(|state| !state.toast.dismissed)
            })
            .collect();
        let start = toasts.len().saturating_sub(3);
        let pointer = if self.state.pointer_inside {
            self.state.pointer
        } else {
            None
        };
        for &idx in &toasts[start..] {
            let (kind, title, message, action) = match &self.frame.nodes[idx].kind {
                NodeKind::Toast {
                    kind,
                    title,
                    message,
                    action,
                    ..
                } => (*kind, title.clone(), message.clone(), action.clone()),
                _ => continue,
            };
            let rect = self.frame.nodes[idx].rect;
            let hc = theme.is_high_contrast();
            let status_color = theme.status_color(kind);
            self.canvas.rounded(
                rect,
                theme.radii.md,
                Some(theme.surfaces.raised),
                Some((
                    if hc { 2.0 } else { 1.0 },
                    if hc {
                        theme.borders.strong
                    } else {
                        theme.borders.default
                    },
                )),
            );
            self.canvas.rounded(
                LRect::new(rect.x + 1.0, rect.y + 7.0, 3.0, (rect.h - 14.0).max(2.0)),
                1.5,
                Some(status_color),
                None,
            );
            let pad_x = theme.spacing.md;
            let pad_y = theme.spacing.sm + 2.0;
            let icon_rect = LRect::new(rect.x + 3.0 + pad_x, rect.y + pad_y, 16.0, 16.0);
            let icon = match kind {
                StatusKind::Info => BuiltinIcon::Info,
                StatusKind::Success => BuiltinIcon::Success,
                StatusKind::Warning => BuiltinIcon::Warning,
                StatusKind::Error => BuiltinIcon::Error,
            };
            self.canvas.icon(icon, icon_rect, 16.0, status_color);
            let action_w = match &action {
                Some((_, label)) => {
                    text_util::measure_line(
                        theme,
                        TypeToken::BodyStrong,
                        self.canvas.dpi,
                        self.canvas.text_scale,
                        label,
                        self.canvas.text,
                    )
                    .0 + 8.0
                }
                None => 0.0,
            };
            let text_x = rect.x + 3.0 + pad_x + 16.0 + theme.spacing.sm;
            let text_w = (rect.right() - pad_x - action_w - 8.0 - text_x).max(20.0);
            let (_, title_h) = text_util::measure_line(
                theme,
                TypeToken::SmallStrong,
                self.canvas.dpi,
                self.canvas.text_scale,
                "",
                self.canvas.text,
            );
            self.canvas.text_in(
                LRect::new(text_x, rect.y + pad_y, text_w, title_h),
                &title,
                TypeToken::SmallStrong,
                theme.text.primary,
                TextAlign::Left,
                false,
                true,
            );
            let msg_h = text_util::block_height(
                theme,
                TypeToken::Small,
                self.canvas.dpi,
                self.canvas.text_scale,
                &message,
                text_w,
                true,
                false,
                self.canvas.text,
            );
            self.canvas.text_in(
                LRect::new(text_x, rect.y + pad_y + title_h + 2.0, text_w, msg_h),
                &message,
                TypeToken::Small,
                theme.text.secondary,
                TextAlign::Left,
                true,
                false,
            );
            if let Some((_, label)) = &action {
                let label_w = text_util::measure_line(
                    theme,
                    TypeToken::BodyStrong,
                    self.canvas.dpi,
                    self.canvas.text_scale,
                    label,
                    self.canvas.text,
                )
                .0;
                let hit = toast_action_rect(rect, label_w);
                let hovered = pointer.is_some_and(|(x, y)| hit.contains(x, y));
                let color = if hovered {
                    theme.accent.hover
                } else {
                    theme.accent.text
                };
                self.canvas.text_v(
                    LRect::new(hit.x + 4.0, rect.y, label_w, rect.h),
                    label,
                    TypeToken::BodyStrong,
                    color,
                    TextAlign::Right,
                    true,
                );
            }
        }
    }
}
/// Id of the command palette input in the semantics tree.
pub(crate) const PALETTE_INPUT_ID: Id = Id::from_raw(0x7569_5f70_616c_6574);

fn compute_active_tooltip(
    frame: &FrameData,
    state: &UiState,
    theme: &Theme,
    dpi: f32,
    text_scale: f32,
    text: &mut dyn TextRasterizer,
    now_ms: i64,
) -> Option<(usize, String, LRect)> {
    if state.palette_open || frame.popup.is_some() || state.tooltip_suppressed {
        return None;
    }
    let modal_active = frame.modals.iter().any(|&idx| {
        let id = frame.nodes[idx].id;
        state.dismissed_modal != Some((state.frame, id))
    });
    if modal_active {
        return None;
    }
    let bounds = frame.bounds;
    for &idx in &frame.tooltips {
        let id = frame.nodes[idx].id;
        let Some(start) = state.node_ref(id).and_then(|s| s.hover_start_ms) else {
            continue;
        };
        if now_ms - start < theme.motion.tooltip_delay_ms {
            continue;
        }
        let text_content = match &frame.nodes[idx].kind {
            NodeKind::Tooltip { text } => text.clone(),
            _ => continue,
        };
        let anchor = frame.nodes[idx].rect;
        let max_w = theme.sizes.tooltip_max_width.min(bounds.w - 16.0).max(40.0);
        let pad_x = 8.0_f32;
        let pad_y = 6.0_f32;
        let (text_w, _) = text_util::measure_line(
            theme,
            TypeToken::Small,
            dpi,
            text_scale,
            &text_content,
            text,
        );
        let content_w = text_w.min(max_w - 2.0 * pad_x).max(10.0);
        let text_h = text_util::block_height(
            theme,
            TypeToken::Small,
            dpi,
            text_scale,
            &text_content,
            content_w,
            true,
            false,
            text,
        );
        let w = content_w + 2.0 * pad_x;
        let h = text_h + 2.0 * pad_y;
        let x = (anchor.x + (anchor.w - w) * 0.5).clamp(
            bounds.x + 8.0,
            (bounds.right() - w - 8.0).max(bounds.x + 8.0),
        );
        let mut y = anchor.bottom() + 6.0;
        if y + h > bounds.bottom() - 8.0 {
            y = (anchor.y - 6.0 - h).max(bounds.y + 8.0);
        }
        return Some((idx, text_content, LRect::new(x, y, w, h)));
    }
    None
}

fn visible_toasts(frame: &FrameData, state: &UiState) -> Vec<usize> {
    let visible: Vec<usize> = frame
        .toasts
        .iter()
        .copied()
        .filter(|&idx| {
            let id = frame.nodes[idx].id;
            state.node_ref(id).is_none_or(|node| !node.toast.dismissed)
        })
        .collect();
    let start = visible.len().saturating_sub(3);
    visible[start..].to_vec()
}

struct SemCtx<'a, 't> {
    frame: &'a FrameData,
    state: &'a UiState,
    theme: &'a Theme,
    commands: &'a CommandRegistry,
    text: &'t mut dyn TextRasterizer,
    dpi: f32,
    text_scale: f32,
    now_ms: i64,
}

impl SemCtx<'_, '_> {
    fn bounds(&self, idx: usize) -> Rect {
        match self.frame.nodes[idx].visible_rect() {
            Some(rect) => phys(self.dpi, rect),
            None => Rect::new(0.0, 0.0, 0.0, 0.0),
        }
    }

    fn base_state(&self, idx: usize) -> StateFlags {
        let node = &self.frame.nodes[idx];
        let mut state = StateFlags::default();
        if node.disabled {
            state.insert(StateFlags::DISABLED);
        } else if node.focusable {
            state.insert(StateFlags::FOCUSABLE);
            if self.state.focus == Some(node.id) {
                state.insert(StateFlags::FOCUSED);
            }
        }
        state
    }

    fn children(&mut self, idx: usize) -> Vec<SemanticsNode> {
        let children = self.frame.nodes[idx].children.clone();
        let mut out = Vec::new();
        for child in children {
            if let Some(node) = self.node_semantics(child) {
                out.push(node);
            }
        }
        out
    }

    fn group(&mut self, idx: usize, role: Role, name: &str) -> SemanticsNode {
        let id = self.frame.nodes[idx].id;
        let bounds = self.bounds(idx);
        let mut node = SemanticsNode::new(id, role, name, bounds).with_state(self.base_state(idx));
        node.children = self.children(idx);
        node
    }

    fn collect_text(&self, idx: usize, out: &mut Vec<String>) {
        match &self.frame.nodes[idx].kind {
            NodeKind::Label { text, .. } => out.push(text.clone()),
            NodeKind::Badge { label, .. } => out.push(label.clone()),
            _ => {}
        }
        for &child in &self.frame.nodes[idx].children {
            self.collect_text(child, out);
        }
    }

    fn node_semantics(&mut self, idx: usize) -> Option<SemanticsNode> {
        let id = self.frame.nodes[idx].id;
        let bounds = self.bounds(idx);
        let base = self.base_state(idx);
        let kind_tag: u8 = match &self.frame.nodes[idx].kind {
            NodeKind::Root => 0,
            NodeKind::Stack
            | NodeKind::Column
            | NodeKind::Row
            | NodeKind::Grid
            | NodeKind::Frame { .. }
            | NodeKind::Spacer { .. }
            | NodeKind::Tooltip { .. } => 1,
            NodeKind::Toolbar { .. } => 2,
            NodeKind::StatusBar { .. } => 3,
            NodeKind::Split(_) => 4,
            NodeKind::ScrollArea(_) => 5,
            NodeKind::Label { .. } => 6,
            NodeKind::Badge { .. } => 23,
            NodeKind::Button { .. } => 7,
            NodeKind::IconButton { .. } => 8,
            NodeKind::Checkbox { .. } => 9,
            NodeKind::Toggle { .. } => 10,
            NodeKind::RadioGroup { .. } => 11,
            NodeKind::Tabs { .. } => 12,
            NodeKind::Swatch { .. } => 22,
            NodeKind::TextInput { .. } => 13,
            NodeKind::NumericInput { .. } => 14,
            NodeKind::Dropdown { .. } => 15,
            NodeKind::Slider { .. } => 16,
            NodeKind::Progress { .. } => 17,
            NodeKind::Spinner { .. } => 18,
            NodeKind::Custom { .. } => 19,
            NodeKind::MenuButton { .. } => 20,
            NodeKind::VirtualList(_) => 21,
            _ => 255,
        };
        match kind_tag {
            0 | 1 => {
                if matches!(
                    self.frame.nodes[idx].kind,
                    NodeKind::Spacer { .. } | NodeKind::Custom { .. }
                ) {
                    return None;
                }
                Some(self.group(idx, Role::Group, ""))
            }
            2 => Some(self.group(idx, Role::ToolBar, "")),
            3 => Some(self.group(idx, Role::StatusBar, "")),
            4 => {
                let (orientation, size, min, max, handle_rect) = match &self.frame.nodes[idx].kind {
                    NodeKind::Split(data) => (
                        data.orientation,
                        data.size,
                        data.min,
                        data.max,
                        data.handle_rect,
                    ),
                    _ => return None,
                };
                let _ = orientation;
                let splitter =
                    SemanticsNode::new(id, Role::Splitter, "Splitter", phys(self.dpi, handle_rect))
                        .with_value(format!("{size:.0}"))
                        .with_description(format!(
                            "Drag or use arrow keys to resize ({min:.0} to {max:.0})"
                        ))
                        .with_state(base | StateFlags::FOCUSABLE)
                        .with_actions(&[
                            SemanticsAction::SetValue,
                            SemanticsAction::Increment,
                            SemanticsAction::Decrement,
                            SemanticsAction::Focus,
                        ]);
                let mut group = SemanticsNode::new(
                    id.child("group"),
                    Role::Group,
                    "Split view",
                    phys(self.dpi, self.frame.nodes[idx].rect),
                );
                group.children.push(splitter);
                group.children.extend(self.children(idx));
                Some(group)
            }
            5 => Some(self.group(idx, Role::Group, "")),
            6 => {
                let (text, token) = match &self.frame.nodes[idx].kind {
                    NodeKind::Label { text, token, .. } => (text.clone(), *token),
                    _ => return None,
                };
                let role = match token {
                    TypeToken::TitleSm | TypeToken::Title | TypeToken::Heading => Role::Heading,
                    _ => Role::Text,
                };
                Some(SemanticsNode::new(id, role, text, bounds).with_state(base))
            }
            7 => {
                let (label, variant) = match &self.frame.nodes[idx].kind {
                    NodeKind::Button { label, variant, .. } => (label.clone(), *variant),
                    _ => return None,
                };
                let _ = variant;
                let mut node = SemanticsNode::new(id, Role::Button, label, bounds)
                    .with_state(base)
                    .with_actions(&[SemanticsAction::Invoke, SemanticsAction::Focus]);
                if self.frame.nodes[idx].hovered {
                    // Hover is not a semantics state; intentionally nothing to add.
                }
                if self.state.pressed == Some(id) {
                    node.state.insert(StateFlags::PRESSED);
                }
                Some(node)
            }
            8 => {
                let name = match &self.frame.nodes[idx].kind {
                    NodeKind::IconButton { name, .. } => name.clone(),
                    _ => return None,
                };
                Some(
                    SemanticsNode::new(id, Role::Button, name, bounds)
                        .with_state(base)
                        .with_actions(&[SemanticsAction::Invoke, SemanticsAction::Focus]),
                )
            }
            9 => {
                let (label, checked) = match &self.frame.nodes[idx].kind {
                    NodeKind::Checkbox { label, checked } => (label.clone(), *checked),
                    _ => return None,
                };
                let mut state = base;
                if checked {
                    state.insert(StateFlags::CHECKED);
                }
                Some(
                    SemanticsNode::new(id, Role::CheckBox, label, bounds)
                        .with_state(state)
                        .with_actions(&[SemanticsAction::Toggle, SemanticsAction::Focus]),
                )
            }
            10 => {
                let (label, on) = match &self.frame.nodes[idx].kind {
                    NodeKind::Toggle { label, on } => (label.clone(), *on),
                    _ => return None,
                };
                let mut state = base;
                if on {
                    state.insert(StateFlags::CHECKED | StateFlags::PRESSED);
                }
                Some(
                    SemanticsNode::new(id, Role::CheckBox, label, bounds)
                        .with_state(state)
                        .with_actions(&[SemanticsAction::Toggle, SemanticsAction::Focus]),
                )
            }
            11 => {
                let (options, selected) = match &self.frame.nodes[idx].kind {
                    NodeKind::RadioGroup { options, selected } => (options.clone(), *selected),
                    _ => return None,
                };
                let rect = self.frame.nodes[idx].rect;
                let row_h = self.theme.sizes.row_tree;
                let mut group = SemanticsNode::new(id, Role::Group, "", bounds).with_state(base);
                for (index, option) in options.iter().enumerate() {
                    let row_rect =
                        LRect::new(rect.x, rect.y + (index as f32) * row_h, rect.w, row_h);
                    let mut state = StateFlags::FOCUSABLE;
                    if index == selected {
                        state.insert(StateFlags::SELECTED);
                    }
                    let child = SemanticsNode::new(
                        id.child(&format!("option#{index}")),
                        Role::RadioButton,
                        option.clone(),
                        phys(self.dpi, row_rect),
                    )
                    .with_state(state)
                    .with_actions(&[SemanticsAction::Select, SemanticsAction::Focus]);
                    group.children.push(child);
                }
                Some(group)
            }
            12 => {
                let (tabs, selected, vertical) = match &self.frame.nodes[idx].kind {
                    NodeKind::Tabs {
                        tabs,
                        selected,
                        vertical,
                    } => (tabs.clone(), *selected, *vertical),
                    _ => return None,
                };
                let rect = self.frame.nodes[idx].rect;
                let mut widths = Vec::with_capacity(tabs.len());
                for tab in &tabs {
                    let (w, _) = text_util::measure_line(
                        self.theme,
                        TypeToken::BodyStrong,
                        self.dpi,
                        self.text_scale,
                        tab,
                        self.text,
                    );
                    widths.push(
                        (w + 2.0 * self.theme.spacing.md).max(self.theme.sizes.tab_min_width),
                    );
                }
                let mut list = SemanticsNode::new(id, Role::TabList, "", bounds).with_state(base);
                let mut cursor = rect.x;
                let row_h = self.theme.sizes.tab_height;
                for (index, tab) in tabs.iter().enumerate() {
                    let w = widths[index];
                    let tab_rect = if vertical {
                        LRect::new(rect.x, rect.y + index as f32 * row_h, rect.w, row_h)
                    } else {
                        LRect::new(cursor, rect.y, w, rect.h)
                    };
                    let mut state = StateFlags::FOCUSABLE;
                    if index == selected {
                        state.insert(StateFlags::SELECTED);
                    }
                    let child = SemanticsNode::new(
                        id.child(&format!("tab#{index}")),
                        Role::Tab,
                        tab.clone(),
                        phys(self.dpi, tab_rect),
                    )
                    .with_state(state)
                    .with_actions(&[SemanticsAction::Select, SemanticsAction::Focus]);
                    list.children.push(child);
                    cursor += w;
                }
                Some(list)
            }
            22 => {
                let (name, selected) = match &self.frame.nodes[idx].kind {
                    NodeKind::Swatch { name, selected, .. } => (name.clone(), *selected),
                    _ => return None,
                };
                let mut state = base;
                if selected {
                    state.insert(StateFlags::SELECTED);
                }
                if self.state.pressed == Some(id) {
                    state.insert(StateFlags::PRESSED);
                }
                Some(
                    SemanticsNode::new(id, Role::Button, name, bounds)
                        .with_state(state)
                        .with_actions(&[SemanticsAction::Invoke, SemanticsAction::Focus]),
                )
            }
            13 => {
                let (placeholder, label) = match &self.frame.nodes[idx].kind {
                    NodeKind::TextInput { placeholder, label } => {
                        (placeholder.clone(), label.clone())
                    }
                    _ => return None,
                };
                let name = label.unwrap_or(placeholder);
                let value = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.text.as_ref())
                    .map(|buffer| buffer.text.clone())
                    .unwrap_or_default();
                Some(
                    SemanticsNode::new(id, Role::TextInput, name, bounds)
                        .with_value(value)
                        .with_state(base)
                        .with_actions(&[SemanticsAction::SetValue, SemanticsAction::Focus]),
                )
            }
            14 => {
                let (label, decimals, value) = match &self.frame.nodes[idx].kind {
                    NodeKind::NumericInput {
                        label,
                        decimals,
                        value,
                        ..
                    } => (label.clone(), *decimals, *value),
                    _ => return None,
                };
                let effective = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.numeric.as_ref())
                    .map_or(value, |numeric| numeric.value);
                Some(
                    SemanticsNode::new(id, Role::TextInput, label.unwrap_or_default(), bounds)
                        .with_value(format_number(effective, decimals))
                        .with_state(base)
                        .with_actions(&[
                            SemanticsAction::SetValue,
                            SemanticsAction::Increment,
                            SemanticsAction::Decrement,
                            SemanticsAction::Focus,
                        ]),
                )
            }
            15 => {
                let (options, selected, label) = match &self.frame.nodes[idx].kind {
                    NodeKind::Dropdown {
                        options,
                        selected,
                        label,
                        ..
                    } => (options.clone(), *selected, label.clone()),
                    _ => return None,
                };
                let expanded = self
                    .state
                    .popup
                    .as_ref()
                    .is_some_and(|popup| popup.owner == id);
                let mut state = base;
                if expanded {
                    state.insert(StateFlags::EXPANDED);
                }
                let value = options.get(selected).cloned().unwrap_or_default();
                Some(
                    SemanticsNode::new(id, Role::ComboBox, label.unwrap_or_default(), bounds)
                        .with_value(value)
                        .with_state(state)
                        .with_actions(&[
                            if expanded {
                                SemanticsAction::Collapse
                            } else {
                                SemanticsAction::Expand
                            },
                            SemanticsAction::Select,
                            SemanticsAction::Focus,
                        ]),
                )
            }
            16 => {
                let (label, value) = match &self.frame.nodes[idx].kind {
                    NodeKind::Slider { label, value, .. } => (label.clone(), *value),
                    _ => return None,
                };
                let effective = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.slider.as_ref())
                    .map_or(value, |slider| slider.value);
                Some(
                    SemanticsNode::new(id, Role::Slider, label.unwrap_or_default(), bounds)
                        .with_value(format_compact(effective))
                        .with_state(base)
                        .with_actions(&[
                            SemanticsAction::SetValue,
                            SemanticsAction::Increment,
                            SemanticsAction::Decrement,
                            SemanticsAction::Focus,
                        ]),
                )
            }
            17 => {
                let (fraction, label) = match &self.frame.nodes[idx].kind {
                    NodeKind::Progress { fraction, label } => (*fraction, label.clone()),
                    _ => return None,
                };
                Some(
                    SemanticsNode::new(id, Role::ProgressBar, label.unwrap_or_default(), bounds)
                        .with_value(format!("{:.0}%", fraction * 100.0))
                        .with_actions(&[]),
                )
            }
            18 => {
                let label = match &self.frame.nodes[idx].kind {
                    NodeKind::Spinner { label } => label.clone(),
                    _ => return None,
                };
                Some(
                    SemanticsNode::new(id, Role::ProgressBar, label.unwrap_or_default(), bounds)
                        .with_description("Busy")
                        .with_state(StateFlags::BUSY)
                        .with_actions(&[]),
                )
            }
            20 => {
                let label = match &self.frame.nodes[idx].kind {
                    NodeKind::MenuButton { label } => label.clone(),
                    _ => return None,
                };
                let expanded = self
                    .state
                    .popup
                    .as_ref()
                    .is_some_and(|popup| popup.owner == id);
                let mut state = base;
                if expanded {
                    state.insert(StateFlags::EXPANDED);
                }
                Some(
                    SemanticsNode::new(id, Role::Button, label, bounds)
                        .with_state(state)
                        .with_actions(&[
                            SemanticsAction::Invoke,
                            if expanded {
                                SemanticsAction::Collapse
                            } else {
                                SemanticsAction::Expand
                            },
                            SemanticsAction::Focus,
                        ]),
                )
            }
            21 => {
                let data = match &self.frame.nodes[idx].kind {
                    NodeKind::VirtualList(data) => data.clone(),
                    _ => return None,
                };
                let selected = self
                    .state
                    .node_ref(id)
                    .and_then(|state| state.list.as_ref())
                    .and_then(|list| list.selected);
                let mut list = SemanticsNode::new(id, Role::List, "", bounds)
                    .with_state(base)
                    .with_actions(&[SemanticsAction::Scroll, SemanticsAction::Focus]);
                for entry in &data.rows {
                    let row_idx = entry.node;
                    let mut parts = Vec::new();
                    self.collect_text(row_idx, &mut parts);
                    let name = parts.join(" ");
                    let mut state = StateFlags::default();
                    if selected == Some(entry.index) {
                        state.insert(StateFlags::SELECTED);
                    }
                    let row_bounds = self.bounds(row_idx);
                    // Overscan rows that are fully clipped are not published to assistive tech.
                    if row_bounds.w <= 0.0 || row_bounds.h <= 0.0 {
                        continue;
                    }
                    let item = SemanticsNode::new(
                        id.child(&format!("item#{}", entry.index)),
                        Role::ListItem,
                        name,
                        row_bounds,
                    )
                    .with_state(state)
                    .with_actions(&[
                        SemanticsAction::Select,
                        SemanticsAction::Invoke,
                        SemanticsAction::Realize,
                    ]);
                    list.children.push(item);
                }
                Some(list)
            }
            23 => {
                let label = match &self.frame.nodes[idx].kind {
                    NodeKind::Badge { label, .. } => label.clone(),
                    _ => return None,
                };
                Some(SemanticsNode::new(id, Role::Text, label, bounds).with_state(base))
            }
            19 => None,
            _ => None,
        }
    }

    fn popup_semantics(&mut self) -> Option<SemanticsNode> {
        let info = self.frame.popup.clone()?;
        let owner_id = info.owner_id;
        let bounds = phys(self.dpi, info.rect);
        match info.kind {
            PopupKind::Dropdown => {
                let (options, selected) = match &self.frame.nodes[info.owner].kind {
                    NodeKind::Dropdown {
                        options, selected, ..
                    } => (options.clone(), *selected),
                    _ => return None,
                };
                let mut list =
                    SemanticsNode::new(owner_id.child("popup"), Role::List, "Options", bounds);
                for item in &info.items {
                    let mut state = StateFlags::default();
                    if item.enabled {
                        state.insert(StateFlags::FOCUSABLE);
                    } else {
                        state.insert(StateFlags::DISABLED);
                    }
                    if item.index == selected {
                        state.insert(StateFlags::SELECTED);
                    }
                    let label = options.get(item.index).cloned().unwrap_or_default();
                    let mut child = SemanticsNode::new(
                        owner_id.child(&format!("option#{}", item.index)),
                        Role::ListItem,
                        label,
                        phys(self.dpi, item.rect),
                    )
                    .with_state(state);
                    if item.enabled {
                        child =
                            child.with_actions(&[SemanticsAction::Select, SemanticsAction::Invoke]);
                    }
                    list.children.push(child);
                }
                Some(list)
            }
            PopupKind::Menu => {
                let item_nodes = self.frame.nodes[info.owner].menu_items.clone();
                let mut menu = SemanticsNode::new(owner_id.child("popup"), Role::Menu, "", bounds);
                for node_idx in item_nodes {
                    let Some(node) = self.frame.nodes.get(node_idx) else {
                        continue;
                    };
                    let (label, shortcut, enabled, checked) = match &node.kind {
                        NodeKind::MenuItem {
                            label: Some(label),
                            shortcut,
                            enabled,
                            checked,
                            ..
                        } => (label.clone(), shortcut.clone(), *enabled, *checked),
                        _ => continue,
                    };
                    let mut state = StateFlags::default();
                    if !enabled {
                        state.insert(StateFlags::DISABLED);
                    }
                    if checked == Some(true) {
                        state.insert(StateFlags::CHECKED);
                    }
                    let mut item = SemanticsNode::new(
                        node.id,
                        Role::MenuItem,
                        label,
                        phys(self.dpi, node.rect),
                    )
                    .with_state(state);
                    if let Some(shortcut) = shortcut {
                        item = item.with_description(shortcut);
                    }
                    if enabled {
                        item = item.with_actions(&[SemanticsAction::Invoke]);
                    }
                    menu.children.push(item);
                }
                Some(menu)
            }
        }
    }

    fn tooltip_semantics(&mut self) -> Option<SemanticsNode> {
        let (idx, text, popup) = compute_active_tooltip(
            self.frame,
            self.state,
            self.theme,
            self.dpi,
            self.text_scale,
            self.text,
            self.now_ms,
        )?;
        let id = self.frame.nodes[idx].id.child("tip");
        Some(SemanticsNode::new(
            id,
            Role::ToolTip,
            text,
            phys(self.dpi, popup),
        ))
    }

    fn modal_semantics(&mut self, modal_idx: usize) -> Option<SemanticsNode> {
        let id = self.frame.nodes[modal_idx].id;
        if self.state.dismissed_modal == Some((self.state.frame, id)) {
            return None;
        }
        let data = match &self.frame.nodes[modal_idx].kind {
            NodeKind::Modal(data) => data.clone(),
            _ => return None,
        };
        let mut dialog = SemanticsNode::new(
            id,
            Role::Dialog,
            data.title.clone(),
            phys(self.dpi, self.frame.nodes[modal_idx].rect),
        )
        .with_state(StateFlags::MODAL);
        if data.dismissible {
            dialog.children.push(
                SemanticsNode::new(
                    id.child("close"),
                    Role::Button,
                    "Close",
                    phys(self.dpi, data.close_rect),
                )
                .with_actions(&[SemanticsAction::Invoke]),
            );
        }
        dialog.children.extend(self.children(modal_idx));
        Some(dialog)
    }

    fn palette_semantics(&mut self) -> SemanticsNode {
        let results: Vec<crate::command::CommandSpec> = self
            .commands
            .filter(&self.state.palette.text)
            .into_iter()
            .cloned()
            .collect();
        let len = results.len();
        let selected = if len == 0 {
            0
        } else {
            self.state.palette_selected.min(len - 1)
        };
        let layout = palette_layout(self.frame.bounds, self.theme, len, selected);
        let root_id = Id::new("ui.palette");
        let mut window = SemanticsNode::new(
            root_id,
            Role::Window,
            "Command palette",
            phys(self.dpi, layout.panel),
        )
        .with_state(StateFlags::MODAL);
        let input = SemanticsNode::new(
            PALETTE_INPUT_ID,
            Role::TextInput,
            "Search commands",
            phys(self.dpi, layout.input),
        )
        .with_value(self.state.palette.text.clone())
        .with_state(StateFlags::FOCUSABLE | StateFlags::FOCUSED)
        .with_actions(&[SemanticsAction::SetValue, SemanticsAction::Focus]);
        window.children.push(input);
        let mut list = SemanticsNode::new(
            root_id.child("results"),
            Role::List,
            "Commands",
            phys(self.dpi, layout.results),
        );
        if !layout.empty {
            for slot in 0..layout.visible_rows {
                let index = layout.window_start + slot;
                let Some(command) = results.get(index) else {
                    continue;
                };
                let mut state = StateFlags::FOCUSABLE;
                if index == selected {
                    state.insert(StateFlags::SELECTED);
                }
                let rect = if layout.empty {
                    layout.row_rect(0)
                } else {
                    layout.row_rect(slot)
                };
                let mut item = SemanticsNode::new(
                    root_id.child(&format!("result#{index}")),
                    Role::ListItem,
                    command.label.clone(),
                    phys(self.dpi, rect),
                )
                .with_state(state)
                .with_actions(&[SemanticsAction::Select, SemanticsAction::Invoke]);
                if let Some(shortcut) = command.shortcut_hint() {
                    item = item.with_description(shortcut);
                }
                list.children.push(item);
            }
        }
        window.children.push(list);
        let footer = SemanticsNode::new(
            root_id.child("footer"),
            Role::Text,
            format!("{len} results"),
            phys(self.dpi, layout.footer),
        )
        .with_state(StateFlags::LIVE_POLITE);
        window.children.push(footer);
        window
    }

    fn toast_semantics(&mut self, idx: usize) -> Option<SemanticsNode> {
        let (kind, title, message, action) = match &self.frame.nodes[idx].kind {
            NodeKind::Toast {
                kind,
                title,
                message,
                action,
                ..
            } => (*kind, title.clone(), message.clone(), action.clone()),
            _ => return None,
        };
        let id = self.frame.nodes[idx].id;
        let rect = self.frame.nodes[idx].rect;
        let mut group = SemanticsNode::new(id, Role::Group, title.clone(), phys(self.dpi, rect))
            .with_state(if kind.is_error() {
                StateFlags::LIVE_ASSERTIVE
            } else {
                StateFlags::LIVE_POLITE
            });
        let pad = 12.0_f32;
        group.children.push(SemanticsNode::new(
            id.child("title"),
            Role::Text,
            title,
            phys(
                self.dpi,
                LRect::new(rect.x + pad, rect.y + pad, rect.w - 2.0 * pad, 16.0),
            ),
        ));
        group.children.push(SemanticsNode::new(
            id.child("message"),
            Role::Text,
            message,
            phys(
                self.dpi,
                LRect::new(
                    rect.x + pad,
                    rect.y + pad + 18.0,
                    rect.w - 2.0 * pad,
                    rect.h - 2.0 * pad - 18.0,
                ),
            ),
        ));
        if let Some((action_id, label)) = action {
            let label_w = text_util::measure_line(
                self.theme,
                TypeToken::BodyStrong,
                self.dpi,
                self.text_scale,
                &label,
                self.text,
            )
            .0;
            let hit = toast_action_rect(rect, label_w);
            group.children.push(
                SemanticsNode::new(action_id, Role::Button, label, phys(self.dpi, hit))
                    .with_state(StateFlags::FOCUSABLE)
                    .with_actions(&[SemanticsAction::Invoke]),
            );
        }
        Some(group)
    }
}

#[allow(clippy::too_many_arguments)]
fn build_semantics_root(
    frame: &FrameData,
    state: &UiState,
    theme: &Theme,
    commands: &CommandRegistry,
    text: &mut dyn TextRasterizer,
    dpi: f32,
    text_scale: f32,
    now_ms: i64,
) -> SemanticsNode {
    let mut ctx = SemCtx {
        frame,
        state,
        theme,
        commands,
        text,
        dpi,
        text_scale,
        now_ms,
    };
    let mut root = SemanticsNode::new(
        crate::tree::ROOT_ID,
        Role::Window,
        "OChart",
        phys(dpi, frame.bounds),
    );
    // While a modal dialog or the command palette is open the base layer is inert: it receives
    // no input and is hidden from the semantics tree so assistive technology cannot reach
    // controls underneath the scrim.
    let overlay_blocks_base = state.palette_open
        || frame.modals.iter().any(|&idx| {
            let id = frame.nodes[idx].id;
            state.dismissed_modal != Some((state.frame, id))
        });
    if !overlay_blocks_base {
        let base_children = frame.nodes[frame.root].children.clone();
        for child in base_children {
            if let Some(node) = ctx.node_semantics(child) {
                root.children.push(node);
            }
        }
    }
    if let Some(tooltip) = ctx.tooltip_semantics() {
        root.children.push(tooltip);
    }
    // Only the topmost active modal is exposed; outer dialogs are covered by its scrim and are
    // inert while the inner dialog is open.
    let top_modal = frame.modals.iter().rev().copied().find(|&idx| {
        let id = frame.nodes[idx].id;
        state.dismissed_modal != Some((state.frame, id))
    });
    if let Some(modal) = top_modal {
        if let Some(node) = ctx.modal_semantics(modal) {
            root.children.push(node);
        }
    }
    if let Some(popup) = ctx.popup_semantics() {
        root.children.push(popup);
    }
    if state.palette_open {
        let palette = ctx.palette_semantics();
        root.children.push(palette);
    }
    for toast in visible_toasts(frame, state) {
        if let Some(node) = ctx.toast_semantics(toast) {
            root.children.push(node);
        }
    }
    root
}

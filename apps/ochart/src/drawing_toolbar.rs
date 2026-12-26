//! Geometry for the draggable floating favourites toolbar over the active chart pane.
//!
//! The toolbar is laid out in logical pixels from the active pane's physical chart rectangle
//! divided by the viewport DPI, so the UI builder, the chart input router and the drag handler
//! all agree on its bounds without depending on toolkit internals.

use crate::state::AppData;

/// Square button size in logical pixels (matches the toolkit's `control_md` icon buttons).
pub const TOOLBAR_BUTTON: f32 = 28.0;
/// Inner padding around the toolbar buttons in logical pixels.
pub const TOOLBAR_PADDING: f32 = 4.0;
/// Gap between toolbar buttons in logical pixels.
pub const TOOLBAR_GAP: f32 = 2.0;

/// Logical-pixel layout of the favourites toolbar and its hit rectangles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawingToolbarLayout {
    /// Toolbar frame x in window logical pixels.
    pub x: f32,
    /// Toolbar frame y in window logical pixels.
    pub y: f32,
    /// Toolbar frame width (handle + favourite buttons + gaps + padding).
    pub w: f32,
    /// Toolbar frame height.
    pub h: f32,
    /// Padding inside the toolbar frame.
    pub padding: f32,
    /// Square button size.
    pub button: f32,
    /// Gap between buttons.
    pub gap: f32,
    /// Active chart area x in logical pixels (clamp bounds for dragging).
    pub chart_x: f32,
    /// Active chart area y in logical pixels.
    pub chart_y: f32,
    /// Active chart area width in logical pixels.
    pub chart_w: f32,
    /// Active chart area height in logical pixels.
    pub chart_h: f32,
}

impl DrawingToolbarLayout {
    /// Hit rectangle of the drag handle button: `(x, y, w, h)` in logical pixels.
    pub fn handle_rect(&self) -> (f32, f32, f32, f32) {
        (
            self.x + self.padding,
            self.y + self.padding,
            self.button,
            self.button,
        )
    }

    /// Hit rectangle of favourite button `index` (0-based): `(x, y, w, h)`.
    pub fn tool_rect(&self, index: usize) -> (f32, f32, f32, f32) {
        let x = self.x + self.padding + (index as f32 + 1.0) * (self.button + self.gap);
        (x, self.y + self.padding, self.button, self.button)
    }

    /// True when `(x, y)` lies inside the toolbar frame.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }

    /// True when `(x, y)` lies inside the drag handle rectangle.
    pub fn handle_contains(&self, x: f32, y: f32) -> bool {
        let (hx, hy, hw, hh) = self.handle_rect();
        x >= hx && x <= hx + hw && y >= hy && y <= hy + hh
    }

    /// Index of the favourite button under `(x, y)`, if any.
    pub fn tool_at(&self, x: f32, y: f32, count: usize) -> Option<usize> {
        (0..count).find(|&index| {
            let (tx, ty, tw, th) = self.tool_rect(index);
            x >= tx && x <= tx + tw && y >= ty && y <= ty + th
        })
    }

    /// Clamps `(x, y)` (desired toolbar top-left in logical pixels) inside the active chart
    /// area so the whole toolbar stays visible.
    pub fn clamp_position(&self, x: f32, y: f32) -> (f32, f32) {
        let max_x = (self.chart_x + (self.chart_w - self.w).max(0.0)).max(self.chart_x);
        let max_y = (self.chart_y + (self.chart_h - self.h).max(0.0)).max(self.chart_y);
        (x.clamp(self.chart_x, max_x), y.clamp(self.chart_y, max_y))
    }
}

/// Computes the current favourites-toolbar layout for the active pane, or `None` before the
/// chart has been laid out (zero-sized chart rectangle).
pub(crate) fn toolbar_layout(data: &AppData) -> Option<DrawingToolbarLayout> {
    let index = data.active_index();
    let rect = data.panes.get(index)?.chart_rect;
    if rect.w <= 1.0 || rect.h <= 1.0 {
        return None;
    }
    let dpi = data.viewport.dpi_scale.max(0.5);
    let chart_x = rect.x / dpi;
    let chart_y = rect.y / dpi;
    let chart_w = rect.w / dpi;
    let chart_h = rect.h / dpi;
    let count = data.settings.drawing_favourites.len();
    let w = 2.0 * TOOLBAR_PADDING + TOOLBAR_BUTTON + count as f32 * (TOOLBAR_BUTTON + TOOLBAR_GAP);
    let h = 2.0 * TOOLBAR_PADDING + TOOLBAR_BUTTON;
    let mut layout = DrawingToolbarLayout {
        x: chart_x,
        y: chart_y,
        w,
        h,
        padding: TOOLBAR_PADDING,
        button: TOOLBAR_BUTTON,
        gap: TOOLBAR_GAP,
        chart_x,
        chart_y,
        chart_w,
        chart_h,
    };
    let (x, y) = layout.clamp_position(
        chart_x + data.settings.drawing_toolbar_offset.0,
        chart_y + data.settings.drawing_toolbar_offset.1,
    );
    layout.x = x;
    layout.y = y;
    Some(layout)
}

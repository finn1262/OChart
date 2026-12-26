//! Drawing command helpers and storage mapping for workspace persistence.
//!
//! Engine drawings (`ochart_engine::Drawing`) hold data-space anchors (UTC epoch milliseconds
//! plus price). This module maps them to and from the workspace storage DTOs
//! (`ochart_storage::Drawing`), sanitizes free text, and implements the multi-selection editing
//! operations (multi-drag translation, duplicate, copy/paste, z-order, lock/hide) on top of the
//! engine chart API.

use ochart_core::Timeframe;
use ochart_engine::{Chart, DataAnchor, Drawing, DrawingId, DrawingStyle, DrawingTool};
use ochart_render::Color;
use ochart_storage::{Drawing as StoredDrawing, DrawingAnchor, LineStyle};

use crate::state::{MAX_PANES, PaneRuntime};

/// Default RGBA color written for drawings that follow the theme (`ochart-storage` default).
pub const DEFAULT_DRAWING_COLOR: [u8; 4] = [59, 130, 246, 255];
/// Maximum free-text length in bytes accepted by the workspace schema.
pub const MAX_DRAWING_TEXT_BYTES: usize = 512;

/// Stable storage tool id of an engine drawing tool (`None` for Select).
pub const fn tool_storage_id(tool: DrawingTool) -> Option<&'static str> {
    match tool {
        DrawingTool::Select => None,
        DrawingTool::Trendline => Some("trend_line"),
        DrawingTool::Ray => Some("ray"),
        DrawingTool::HorizontalLine => Some("horizontal_line"),
        DrawingTool::VerticalLine => Some("vertical_line"),
        DrawingTool::Rectangle => Some("rectangle"),
        DrawingTool::Fibonacci => Some("fibonacci"),
        DrawingTool::Text => Some("text"),
        DrawingTool::Measure => Some("measure"),
    }
}

/// Parses a stored tool id back into an engine drawing tool.
pub fn tool_from_storage_id(id: &str) -> Option<DrawingTool> {
    match id.trim() {
        "trend_line" => Some(DrawingTool::Trendline),
        "ray" => Some(DrawingTool::Ray),
        "horizontal_line" => Some(DrawingTool::HorizontalLine),
        "vertical_line" => Some(DrawingTool::VerticalLine),
        "rectangle" => Some(DrawingTool::Rectangle),
        "fibonacci" => Some(DrawingTool::Fibonacci),
        "text" => Some(DrawingTool::Text),
        "measure" => Some(DrawingTool::Measure),
        _ => None,
    }
}

/// Strips control characters except tab/newline and truncates to [`MAX_DRAWING_TEXT_BYTES`] on
/// a char boundary.
pub fn sanitize_drawing_text(text: &str) -> String {
    let filtered: String = text
        .chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
        .collect();
    truncate_bytes(&filtered, MAX_DRAWING_TEXT_BYTES)
}

fn truncate_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Rounds a price to four decimals so stored JSON floats stay bit-stable across the
/// workspace store checksum round trip (serde_json's default float parser is not guaranteed
/// bit-exact for long decimal tails).
pub fn stable_price(price: f64) -> f64 {
    if !price.is_finite() {
        return 0.0;
    }
    let rounded = (price * 10_000.0).round() / 10_000.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// Converts an engine drawing to a workspace storage drawing bound to `pane_index`.
///
/// The stored id is `p{panel}-d{raw}` so ids stay unique across panes within the document.
pub fn drawing_to_storage(
    pane_index: usize,
    layout_id: &str,
    drawing: &Drawing,
) -> Option<StoredDrawing> {
    let tool = tool_storage_id(drawing.tool)?;
    let style = &drawing.style;
    let color = style
        .color
        .map(|color| [color.r, color.g, color.b, color.a])
        .unwrap_or(DEFAULT_DRAWING_COLOR);
    let anchors = drawing
        .anchors
        .iter()
        .map(|anchor| DrawingAnchor {
            time_ms: anchor.time,
            price: stable_price(anchor.price),
        })
        .collect();
    Some(StoredDrawing {
        id: format!("p{pane_index}-d{}", drawing.id.raw()),
        tool: tool.to_owned(),
        layout_id: Some(layout_id.to_owned()),
        pane_id: Some(format!("pane{pane_index}")),
        anchors,
        style: ochart_storage::DrawingStyle {
            color,
            fill: None,
            line_width: style.width.clamp(0.25, 32.0),
            line_style: LineStyle::Solid,
            show_labels: false,
        },
        text: drawing
            .text
            .as_deref()
            .map(sanitize_drawing_text)
            .filter(|text| !text.is_empty()),
        visible: drawing.visible,
        locked: drawing.locked,
        created_at_ms: 0,
    })
}

/// Validates and converts one stored drawing into an engine drawing (id placeholder 1).
///
/// Returns a plain-language reason when the record is invalid so the caller can skip it with a
/// visible warning instead of crashing.
pub fn storage_to_drawing(stored: &StoredDrawing) -> Result<Drawing, String> {
    if stored.id.len() > 64 || stored.id.is_empty() {
        return Err(String::from("invalid drawing id"));
    }
    let tool = tool_from_storage_id(&stored.tool)
        .ok_or_else(|| format!("unknown drawing tool '{}'", stored.tool))?;
    let needed = tool.anchor_count();
    if stored.anchors.len() != needed {
        return Err(format!(
            "tool '{}' needs {needed} anchor(s) but record has {}",
            stored.tool,
            stored.anchors.len()
        ));
    }
    let mut anchors = Vec::with_capacity(needed);
    for anchor in &stored.anchors {
        if !anchor.price.is_finite() {
            return Err(String::from("non-finite anchor price"));
        }
        anchors.push(DataAnchor::new(anchor.time_ms, anchor.price));
    }
    if !stored.style.line_width.is_finite() {
        return Err(String::from("non-finite line width"));
    }
    let [r, g, b, a] = stored.style.color;
    let style = DrawingStyle::new()
        .with_color(Color::rgba(r, g, b, a))
        .with_width(stored.style.line_width.clamp(0.5, 8.0));
    let mut drawing = Drawing::new(DrawingId::new(1), tool, anchors).with_style(style);
    if let Some(text) = &stored.text {
        drawing = drawing.with_text(sanitize_drawing_text(text));
    }
    drawing = drawing
        .with_locked(stored.locked)
        .with_visible(stored.visible);
    if !drawing.is_valid() {
        return Err(String::from("drawing geometry is invalid"));
    }
    Ok(drawing)
}

/// Pane index parsed from a stored `pane_id` such as `pane2`.
pub fn pane_index_from_id(pane_id: &str) -> Option<usize> {
    let digits = pane_id.strip_prefix("pane")?;
    let index: usize = digits.parse().ok()?;
    (index < MAX_PANES).then_some(index)
}

/// Restores stored drawings into per-pane engine drawing lists.
///
/// Drawings whose layout does not match `layout_id` are ignored (they belong to another layout
/// and are kept untouched in the base document). Invalid records are skipped and reported in
/// `warnings`; nothing panics.
pub fn restore_stored_drawings(
    stored: &[StoredDrawing],
    allowed_layouts: &[&str],
    warnings: &mut Vec<String>,
) -> [Vec<Drawing>; MAX_PANES] {
    let mut panes: [Vec<Drawing>; MAX_PANES] = std::array::from_fn(|_| Vec::new());
    for record in stored {
        if let Some(bound_layout) = record.layout_id.as_deref()
            && !allowed_layouts.contains(&bound_layout)
        {
            continue;
        }
        let Some(pane_id) = record.pane_id.as_deref() else {
            warnings.push(format!(
                "Skipped drawing '{}': it has no pane binding.",
                record.id
            ));
            continue;
        };
        let Some(pane_index) = pane_index_from_id(pane_id) else {
            warnings.push(format!(
                "Skipped drawing '{}': unknown pane '{}'.",
                record.id, pane_id
            ));
            continue;
        };
        match storage_to_drawing(record) {
            Ok(mut drawing) => {
                let raw = panes[pane_index].len() as u64 + 1;
                drawing.id = DrawingId::new(raw);
                panes[pane_index].push(drawing);
            }
            Err(reason) => warnings.push(format!("Skipped drawing '{}': {reason}.", record.id)),
        }
    }
    panes
}

/// Serializable snapshot of drawing clipboard entries (data-space anchors, style, text, flags).
pub type DrawingClipboard = Vec<Drawing>;

/// Copies the selected drawings (non-locked or locked alike) into clipboard data.
pub fn copy_drawings(chart: &Chart, selected: &[DrawingId]) -> DrawingClipboard {
    selected
        .iter()
        .filter_map(|id| chart.drawing(*id).cloned())
        .collect()
}

/// Applies the data-space displacement of the dragged drawing's anchors to the other selected
/// drawings (skipping locked ones), each computed from its press-time snapshot in `before`.
///
/// A zero displacement (the primary drawing returned to its press position, for example when
/// Ctrl is released at the same pixel or the drag returns to its start) resets the other
/// drawings to their snapshots too. Only drawings whose anchors actually differ are rewritten;
/// returns `true` when any other drawing changed.
pub fn apply_multi_drag(
    chart: &mut Chart,
    dragged: DrawingId,
    others: &[DrawingId],
    before: &[Drawing],
) -> bool {
    let Some(previous) = before.iter().find(|drawing| drawing.id == dragged) else {
        return false;
    };
    let Some(current) = chart.drawing(dragged).cloned() else {
        return false;
    };
    let count = previous.anchors.len().min(current.anchors.len());
    if count == 0 {
        return false;
    }
    // Per-anchor data-space displacement of the dragged drawing.
    let deltas: Vec<(i64, f64)> = previous
        .anchors
        .iter()
        .zip(current.anchors.iter())
        .map(|(old, new)| (new.time.saturating_sub(old.time), new.price - old.price))
        .collect();
    let mut updates: Vec<(DrawingId, Vec<DataAnchor>)> = Vec::new();
    for id in others {
        if *id == dragged {
            continue;
        }
        let Some(original) = before.iter().find(|drawing| drawing.id == *id) else {
            continue;
        };
        if original.locked {
            continue;
        }
        let mut anchors = original.anchors.clone();
        let mut moved = false;
        for (index, anchor) in anchors.iter_mut().enumerate() {
            let (time_delta, price_delta) = deltas[index.min(deltas.len() - 1)];
            let new_price = anchor.price + price_delta;
            if new_price.is_finite() {
                anchor.time = anchor.time.saturating_add(time_delta);
                anchor.price = new_price;
                moved = true;
            }
        }
        let already_current = chart
            .drawing(*id)
            .is_some_and(|drawing| drawing.anchors == anchors);
        if moved && !already_current {
            updates.push((*id, anchors));
        }
    }
    let mut changed = false;
    for (id, anchors) in updates {
        if chart.set_drawing_anchors(id, anchors) {
            changed = true;
        }
    }
    changed
}

/// Duplicates every selected drawing with a fresh id (shifted one bar, unlocked) and returns the
/// new ids. Only existing, valid drawings are duplicated.
pub fn duplicate_drawings(chart: &mut Chart, selected: &[DrawingId]) -> Vec<DrawingId> {
    let mut created = Vec::new();
    for id in selected {
        if let Some(new_id) = chart.duplicate_drawing(*id) {
            created.push(new_id);
        }
    }
    created
}

/// Pastes clipboard drawings into the chart shifted forward by `bar_step_ms`, unlocked, on top
/// and selected. Returns the new ids.
pub fn paste_drawings(
    chart: &mut Chart,
    clipboard: &[Drawing],
    bar_step_ms: i64,
) -> Vec<DrawingId> {
    let mut created = Vec::new();
    let step = bar_step_ms.max(1);
    for source in clipboard {
        let mut copy = source.clone();
        copy.locked = false;
        for anchor in &mut copy.anchors {
            anchor.time = anchor.time.saturating_add(step);
        }
        if let Some(id) = chart.add_drawing(copy) {
            created.push(id);
        }
    }
    created
}

/// Bar spacing in milliseconds for the pane (from loaded bars, or the timeframe step).
pub fn pane_bar_step_ms(pane: &PaneRuntime) -> i64 {
    if pane.bars.len() >= 2 {
        let last = pane.bars[pane.bars.len() - 1].time();
        let previous = pane.bars[pane.bars.len() - 2].time();
        let step = last.saturating_sub(previous);
        if step > 0 {
            return step;
        }
    }
    timeframe_ms(pane.config.timeframe)
}

/// Milliseconds per bar of a timeframe.
pub fn timeframe_ms(timeframe: Timeframe) -> i64 {
    match timeframe {
        Timeframe::M1 => 60_000,
        Timeframe::M5 => 5 * 60_000,
        Timeframe::M15 => 15 * 60_000,
        Timeframe::M30 => 30 * 60_000,
        Timeframe::H1 => 60 * 60_000,
        Timeframe::H4 => 4 * 60 * 60_000,
        Timeframe::D1 => 24 * 60 * 60_000,
        Timeframe::W1 => 7 * 24 * 60 * 60_000,
    }
}

/// True when a drawing id is present in a selection list.
pub fn selection_contains(selection: &[DrawingId], id: DrawingId) -> bool {
    selection.contains(&id)
}

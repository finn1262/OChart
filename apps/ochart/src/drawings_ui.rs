//! Drawing command helpers and storage mapping for workspace persistence.
//!
//! Engine drawings (`ochart_engine::Drawing`) hold data-space anchors (UTC epoch milliseconds
//! plus price). This module maps them to and from the workspace storage DTOs
//! (`ochart_storage::Drawing`), sanitizes free text, and implements the multi-selection editing
//! operations (multi-drag translation, duplicate, copy/paste, z-order, lock/hide) on top of the
//! engine chart API.

use ochart_core::{Expiry, MarketType, Timeframe};
use ochart_engine::{
    Chart, DataAnchor, Drawing, DrawingId, DrawingStyle, DrawingTool, LineStyle as EngineLineStyle,
};
use ochart_render::Color;
use ochart_storage::{
    Drawing as StoredDrawing, DrawingAnchor, DrawingStyle as StoredDrawingStyle,
    LineStyle as StoredLineStyle,
};

use crate::state::{AppData, DATASET_VENUE, MAX_PANES, PaneConfig, PaneRuntime};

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
        DrawingTool::Circle => Some("circle"),
        DrawingTool::Path => Some("path"),
        DrawingTool::Brush => Some("brush"),
        DrawingTool::LongPosition => Some("long_position"),
        DrawingTool::ShortPosition => Some("short_position"),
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
        "circle" => Some(DrawingTool::Circle),
        "path" => Some(DrawingTool::Path),
        "brush" => Some(DrawingTool::Brush),
        "long_position" => Some(DrawingTool::LongPosition),
        "short_position" => Some(DrawingTool::ShortPosition),
        _ => None,
    }
}

/// True for tools that draw a filled closed region and therefore also persist the fill alpha in
/// the storage `fill` colour slot.
pub const fn tool_uses_fill(tool: DrawingTool) -> bool {
    matches!(
        tool,
        DrawingTool::Rectangle
            | DrawingTool::Circle
            | DrawingTool::Fibonacci
            | DrawingTool::Measure
            | DrawingTool::LongPosition
            | DrawingTool::ShortPosition
    )
}

/// Maps an engine line style to the storage schema enum.
pub const fn line_style_to_storage(style: EngineLineStyle) -> StoredLineStyle {
    match style {
        EngineLineStyle::Solid => StoredLineStyle::Solid,
        EngineLineStyle::Dashed => StoredLineStyle::Dashed,
        EngineLineStyle::Dotted => StoredLineStyle::Dotted,
    }
}

/// Maps a storage line style to the engine enum.
pub const fn line_style_from_storage(style: StoredLineStyle) -> EngineLineStyle {
    match style {
        StoredLineStyle::Solid => EngineLineStyle::Solid,
        StoredLineStyle::Dashed => EngineLineStyle::Dashed,
        StoredLineStyle::Dotted => EngineLineStyle::Dotted,
    }
}

/// Full series binding of a pane for drawing persistence: venue, symbol, market type and
/// optional settlement expiry. Dataset panes bind to `("DATASET", dataset name, Spot, None)`;
/// timeframe changes keep the same binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesBinding {
    /// Venue or `DATASET`.
    pub venue: String,
    /// Instrument or dataset symbol.
    pub symbol: String,
    /// Market type of the instrument.
    pub market_type: MarketType,
    /// UTC settlement date of a dated futures contract.
    pub expiry: Option<Expiry>,
}

impl SeriesBinding {
    /// Legacy spot binding for `(venue, symbol)`.
    pub fn spot(venue: impl Into<String>, symbol: impl Into<String>) -> Self {
        Self {
            venue: venue.into(),
            symbol: symbol.into(),
            market_type: MarketType::Spot,
            expiry: None,
        }
    }

    /// Canonical full-identity binding of `config`.
    pub fn from_pane(config: &PaneConfig) -> Self {
        if let Some(dataset) = &config.dataset {
            Self::spot(DATASET_VENUE, dataset.clone())
        } else {
            Self {
                venue: config.venue.clone(),
                symbol: config.symbol.clone(),
                market_type: config.market_type,
                expiry: config.expiry,
            }
        }
    }

    /// FNV-1a 64-bit hash used to keep storage drawing ids unique across panes and series.
    /// Spot bindings keep the pre-multi-market hash; non-spot bindings also fold in market type
    /// and expiry so `BTCUSDT` spot and `BTCUSDT` perp never share a stored drawing id.
    fn hash(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut feed = |byte: u8| {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        };
        for byte in self
            .venue
            .bytes()
            .chain(std::iter::once(0))
            .chain(self.symbol.bytes())
        {
            feed(byte);
        }
        if self.market_type != MarketType::Spot || self.expiry.is_some() {
            for byte in self
                .market_type
                .id()
                .bytes()
                .chain(std::iter::once(0))
                .chain(
                    self.expiry
                        .map_or_else(String::new, |expiry| expiry.to_string())
                        .bytes(),
                )
            {
                feed(byte);
            }
        }
        hash
    }

    /// True when a stored drawing's optional series binding matches this full identity.
    /// Records with neither venue nor symbol are legacy unbound records and match any series.
    pub fn matches_record(&self, record: &StoredDrawing) -> bool {
        if record.venue.is_none() && record.symbol.is_none() {
            return true;
        }
        let venue_ok = record
            .venue
            .as_deref()
            .is_none_or(|bound| bound.eq_ignore_ascii_case(&self.venue));
        let symbol_ok = record
            .symbol
            .as_deref()
            .is_none_or(|bound| bound.eq_ignore_ascii_case(&self.symbol));
        venue_ok
            && symbol_ok
            && record.market_type == self.market_type
            && record.expiry == self.expiry
    }
}

/// Canonical full-identity binding of a pane's current series.
pub fn pane_series_binding(config: &PaneConfig) -> SeriesBinding {
    SeriesBinding::from_pane(config)
}

/// True when a stored drawing's optional series binding matches a spot `(venue, symbol)` series.
/// Prefer [`SeriesBinding::matches_record`] for full-identity checks.
pub fn drawing_matches_series(record: &StoredDrawing, venue: &str, symbol: &str) -> bool {
    SeriesBinding::spot(venue, symbol).matches_record(record)
}

/// Drawings targeted by the rail HIDE/LOCK toggles: the active pane's selected drawings when
/// anything is selected, otherwise every drawing in every pane.
pub(crate) fn rail_flag_targets(data: &AppData) -> Vec<(usize, DrawingId)> {
    let active = data.active_index();
    let mut ids: Vec<DrawingId> = data
        .selected_drawings
        .iter()
        .copied()
        .filter(|id| {
            data.panes
                .get(active)
                .is_some_and(|pane| pane.chart.drawing(*id).is_some())
        })
        .collect();
    if let Some(primary) = data.panes.get(active).and_then(|pane| pane.chart.selection)
        && data
            .panes
            .get(active)
            .is_some_and(|pane| pane.chart.drawing(primary).is_some())
        && !ids.contains(&primary)
    {
        ids.push(primary);
    }
    if !ids.is_empty() {
        return ids.into_iter().map(|id| (active, id)).collect();
    }
    let mut targets = Vec::new();
    for (index, pane) in data.panes.iter().enumerate().take(MAX_PANES) {
        for drawing in &pane.chart.drawings {
            targets.push((index, drawing.id));
        }
    }
    targets
}

/// True when the rail HIDE toggle should show as on: every targeted drawing is hidden (or the
/// legacy flag when there are no drawings).
pub(crate) fn rail_hide_active(data: &AppData) -> bool {
    let targets = rail_flag_targets(data);
    if targets.is_empty() {
        return data.hide_drawings;
    }
    targets.iter().all(|(pane, id)| {
        data.panes
            .get(*pane)
            .and_then(|pane| pane.chart.drawing(*id))
            .is_some_and(|drawing| !drawing.visible)
    })
}

/// True when the rail LOCK toggle should show as on: every targeted drawing is locked (or the
/// legacy flag when there are no drawings).
pub(crate) fn rail_lock_active(data: &AppData) -> bool {
    let targets = rail_flag_targets(data);
    if targets.is_empty() {
        return data.lock_drawings;
    }
    targets.iter().all(|(pane, id)| {
        data.panes
            .get(*pane)
            .and_then(|pane| pane.chart.drawing(*id))
            .is_some_and(|drawing| drawing.locked)
    })
}

/// Rebinds stored drawings that carry a layout id to `layout_id`, leaving legacy unbound
/// (`layout_id: None`) records untouched.
///
/// The workspace document only keeps the active layout, and per-symbol inactive drawings move
/// with the active layout, so every stored record with a layout binding must reference the
/// current layout id (on layout switches, pane-view undo/redo and after hydrating a multi-layout
/// document). Keeps saved documents valid without stranding stashed drawings under old ids.
pub(crate) fn rebind_stored_drawings_layout(records: &mut [StoredDrawing], layout_id: &str) {
    for record in records {
        if record.layout_id.is_some() {
            record.layout_id = Some(layout_id.to_owned());
        }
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

/// Converts an engine drawing to a workspace storage drawing bound to `pane_index`, the active
/// layout and the pane's full-identity [`SeriesBinding`].
///
/// The stored id is `p{pane}-s{series hash}-d{raw}` so ids stay unique across panes and series
/// within the document (and fit the 64-byte id limit).
pub fn drawing_to_storage_binding(
    pane_index: usize,
    layout_id: &str,
    binding: &SeriesBinding,
    drawing: &Drawing,
) -> Option<StoredDrawing> {
    let tool = tool_storage_id(drawing.tool)?;
    let style = &drawing.style;
    let color = style
        .color
        .map(|color| [color.r, color.g, color.b, color.a])
        .unwrap_or(DEFAULT_DRAWING_COLOR);
    // Closed shapes persist the fill alpha in the existing `fill` RGBA slot (using the stroke
    // RGB); every drawing also writes the additive `fill_alpha` field.
    let fill = if tool_uses_fill(drawing.tool) {
        Some([color[0], color[1], color[2], style.fill_alpha])
    } else {
        None
    };
    let anchors = drawing
        .anchors
        .iter()
        .map(|anchor| DrawingAnchor {
            time_ms: anchor.time,
            price: stable_price(anchor.price),
        })
        .collect();
    let hash = binding.hash();
    Some(StoredDrawing {
        id: format!("p{pane_index}-s{hash:016x}-d{}", drawing.id.raw()),
        tool: tool.to_owned(),
        layout_id: Some(layout_id.to_owned()),
        pane_id: Some(format!("pane{pane_index}")),
        venue: Some(binding.venue.clone()),
        symbol: Some(binding.symbol.clone()),
        market_type: binding.market_type,
        expiry: binding.expiry,
        anchors,
        style: StoredDrawingStyle {
            color,
            fill,
            line_width: style.width.clamp(0.25, 32.0),
            line_style: line_style_to_storage(style.line_style),
            show_labels: style.show_labels,
            stroke_alpha: style.stroke_alpha,
            fill_alpha: style.fill_alpha,
            font_size_px: style.text_size(),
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

/// Converts an engine drawing to a workspace storage drawing for a spot `(venue, symbol)` series.
/// Prefer [`drawing_to_storage_binding`] for full-identity panes.
pub fn drawing_to_storage(
    pane_index: usize,
    layout_id: &str,
    venue: &str,
    symbol: &str,
    drawing: &Drawing,
) -> Option<StoredDrawing> {
    drawing_to_storage_binding(
        pane_index,
        layout_id,
        &SeriesBinding::spot(venue, symbol),
        drawing,
    )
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
    if !tool.valid_anchor_count(stored.anchors.len()) {
        return Err(format!(
            "tool '{}' needs {} anchor(s) but record has {}",
            stored.tool,
            if tool.has_variable_anchors() {
                format!("{}..={}", tool.anchor_count(), tool.max_anchors())
            } else {
                tool.anchor_count().to_string()
            },
            stored.anchors.len()
        ));
    }
    let mut anchors = Vec::with_capacity(stored.anchors.len());
    for anchor in &stored.anchors {
        if !anchor.price.is_finite() {
            return Err(String::from("non-finite anchor price"));
        }
        anchors.push(DataAnchor::new(anchor.time_ms, anchor.price));
    }
    if !stored.style.line_width.is_finite() {
        return Err(String::from("non-finite line width"));
    }
    if !stored.style.font_size_px.is_finite() {
        return Err(String::from("non-finite font size"));
    }
    let [r, g, b, a] = stored.style.color;
    // Pre-#68 records have no venue/symbol binding and were written while the renderer ignored
    // the storage `show_labels` flag (always showing labels); keep that visual behaviour for
    // unbound legacy records. New records always carry a series binding and round-trip the flag.
    let legacy_unbound = stored.venue.is_none() && stored.symbol.is_none();
    // Older records stored the fill alpha only in `fill[3]`; newer records also carry the
    // additive `fill_alpha` field (identical when both are present).
    let fill_alpha = stored
        .style
        .fill
        .map(|fill| fill[3])
        .unwrap_or(stored.style.fill_alpha);
    let style = DrawingStyle::new()
        .with_color(Color::rgba(r, g, b, a))
        .with_width(stored.style.line_width.clamp(0.5, 8.0))
        .with_fill_alpha(fill_alpha)
        .with_font_size(stored.style.font_size_px.clamp(8.0, 48.0))
        .with_line_style(line_style_from_storage(stored.style.line_style))
        .with_stroke_alpha(stored.style.stroke_alpha)
        .with_show_labels(if legacy_unbound {
            true
        } else {
            stored.style.show_labels
        });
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

/// Splits stored drawings into the engine drawings restored into the active panes and the
/// records kept untouched for other layouts or series.
///
/// Records bound to an allowed layout and pane whose `(venue, symbol)` matches that pane's
/// current series (or legacy records with no series binding) are converted and assigned
/// sequential per-pane ids. Records for other layouts or series are returned as `inactive` so
/// they survive saving and can be restored when that series is shown again. Invalid records for
/// an active pane/series are skipped and reported in `warnings`; nothing panics.
pub fn partition_stored_drawings_bindings(
    stored: &[StoredDrawing],
    allowed_layouts: &[&str],
    pane_series: &[SeriesBinding],
    warnings: &mut Vec<String>,
) -> ([Vec<Drawing>; MAX_PANES], Vec<StoredDrawing>) {
    let mut panes: [Vec<Drawing>; MAX_PANES] = std::array::from_fn(|_| Vec::new());
    let mut inactive: Vec<StoredDrawing> = Vec::new();
    for record in stored {
        if let Some(bound_layout) = record.layout_id.as_deref()
            && !allowed_layouts.contains(&bound_layout)
        {
            inactive.push(record.clone());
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
        if let Some(binding) = pane_series.get(pane_index)
            && !binding.matches_record(record)
        {
            inactive.push(record.clone());
            continue;
        }
        match storage_to_drawing(record) {
            Ok(mut drawing) => {
                let raw = panes[pane_index].len() as u64 + 1;
                drawing.id = DrawingId::new(raw);
                panes[pane_index].push(drawing);
            }
            Err(reason) => warnings.push(format!("Skipped drawing '{}': {reason}.", record.id)),
        }
    }
    (panes, inactive)
}

/// Splits stored drawings into active engine drawings and inactive records for spot
/// `(venue, symbol)` pane bindings. Prefer [`partition_stored_drawings_bindings`] for
/// full-identity panes.
pub fn partition_stored_drawings(
    stored: &[StoredDrawing],
    allowed_layouts: &[&str],
    pane_series: &[(String, String)],
    warnings: &mut Vec<String>,
) -> ([Vec<Drawing>; MAX_PANES], Vec<StoredDrawing>) {
    let bindings: Vec<SeriesBinding> = pane_series
        .iter()
        .map(|(venue, symbol)| SeriesBinding::spot(venue.clone(), symbol.clone()))
        .collect();
    partition_stored_drawings_bindings(stored, allowed_layouts, &bindings, warnings)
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
        Timeframe::Ticks(_) => 0,
    }
}

/// True when a drawing id is present in a selection list.
pub fn selection_contains(selection: &[DrawingId], id: DrawingId) -> bool {
    selection.contains(&id)
}

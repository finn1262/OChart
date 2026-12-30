//! Top bar, layout menu, status strip, recovery notice, pane and toast ids.

use super::*;

/// Top bar single ticker button (shows current symbol and source, opens symbol search).
pub fn top_ticker() -> Id {
    ochart_ui::id("top.ticker")
}

/// Top bar widget ids.
pub fn top_search() -> Id {
    ochart_ui::id("top.search")
}

/// Top bar symbol dropdown.
pub fn top_symbol() -> Id {
    ochart_ui::id("top.symbol")
}

/// Top bar timeframe dropdown.
pub fn top_timeframe() -> Id {
    ochart_ui::id("top.timeframe")
}

/// Top bar indicator menu button.
pub fn top_indicator() -> Id {
    ochart_ui::id("top.indicator")
}

/// Top bar layout menu button.
pub fn top_layout() -> Id {
    ochart_ui::id("top.layout")
}

/// Top bar Replay button.
pub fn top_replay() -> Id {
    ochart_ui::id("top.replay")
}

/// Top bar Alerts button.
pub fn top_alerts() -> Id {
    ochart_ui::id("top.alerts")
}

/// Top bar Settings icon button.
pub fn top_settings() -> Id {
    ochart_ui::id("top.settings")
}

/// Top bar command palette icon button.
pub fn top_palette() -> Id {
    ochart_ui::id("top.palette")
}

/// Layout menu item for a single pane.
pub fn layout_single() -> Id {
    ochart_ui::id("top.layout.single")
}

/// Layout menu item for two vertical panes.
pub fn layout_vertical() -> Id {
    ochart_ui::id("top.layout.vertical")
}

/// Layout menu item for two horizontal panes.
pub fn layout_horizontal() -> Id {
    ochart_ui::id("top.layout.horizontal")
}

/// Layout menu item for the four-pane grid.
pub fn layout_grid() -> Id {
    ochart_ui::id("top.layout.grid")
}

/// Status strip container.
pub fn status_bar() -> Id {
    ochart_ui::id("status.bar")
}

/// Status strip timezone dropdown.
pub fn status_timezone() -> Id {
    ochart_ui::id("status.timezone")
}

/// Status strip recovery indicator.
pub fn status_recovered() -> Id {
    ochart_ui::id("status.recovered")
}

/// Recovery notice banner container.
pub fn notice_banner() -> Id {
    ochart_ui::id("notice.banner")
}

/// Recovery notice details button.
pub fn notice_details() -> Id {
    ochart_ui::id("notice.details")
}

/// Recovery notice dismiss button.
pub fn notice_dismiss() -> Id {
    ochart_ui::id("notice.dismiss")
}

/// Pane area id for slot `index`.
pub fn pane(index: usize) -> Id {
    ochart_ui::id(&format!("pane.{index}"))
}

/// Pane header id for slot `index`.
pub fn pane_header(index: usize) -> Id {
    pane(index).child("header")
}

/// Pane header symbol button id for slot `index`: clicking opens the symbol search popup.
pub fn pane_symbol(index: usize) -> Id {
    pane(index).child("symbol")
}

/// Pane body custom marker id for slot `index`.
pub fn pane_body(index: usize) -> Id {
    pane(index).child("body")
}

/// Pane retry button id for slot `index`.
pub fn pane_retry(index: usize) -> Id {
    pane(index).child("retry")
}

/// Toast action id for the Undo action.
pub fn toast_action_undo() -> Id {
    ochart_ui::id("toast.action.undo")
}

/// Returns the dismiss action id of a toast.
pub fn toast_dismiss(toast: Id) -> Id {
    toast.child("dismiss")
}

/// Toast id for a monotonic counter.
pub fn toast(counter: u64) -> Id {
    ochart_ui::id(&format!("toast.{counter}"))
}

/// Top bar Studies button.
pub fn top_studies() -> Id {
    ochart_ui::id("top.studies")
}

/// Top bar Export button.
pub fn top_export() -> Id {
    ochart_ui::id("top.export")
}

/// Top bar notification center button.
pub fn top_notifications() -> Id {
    ochart_ui::id("top.notifications")
}

/// Top bar venue picker dropdown.
pub fn top_venue() -> Id {
    ochart_ui::id("top.venue")
}

/// Toast action that opens the notification center.
pub fn toast_action_notifications() -> Id {
    ochart_ui::id("toast.action.notifications")
}

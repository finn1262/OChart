//! Centred multi-source symbol search popup ids.

use super::*;

/// Modal id of the centred symbol search popup.
pub fn symbol_search_modal() -> Id {
    ochart_ui::id("dlg.symbol_search")
}

/// Search query text input inside the popup.
pub fn symbol_search_input() -> Id {
    ochart_ui::id("symbol_search.input")
}

/// Source filter dropdown.
pub fn symbol_search_source() -> Id {
    ochart_ui::id("symbol_search.source")
}

/// Market-type filter dropdown.
pub fn symbol_search_market() -> Id {
    ochart_ui::id("symbol_search.market")
}

/// Virtualized results list.
pub fn symbol_search_list() -> Id {
    ochart_ui::id("symbol_search.list")
}

/// Empty-state panel shown when no row matches.
pub fn symbol_search_empty() -> Id {
    ochart_ui::id("symbol_search.empty")
}

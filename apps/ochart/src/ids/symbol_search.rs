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

/// Clears the query without closing the popup.
pub fn symbol_search_clear() -> Id {
    ochart_ui::id("symbol_search.clear")
}

/// Category chip button (selects the loaded asset class).
pub fn symbol_search_category() -> Id {
    ochart_ui::id("symbol_search.category")
}

/// Clears the active category filter.
pub fn symbol_search_category_clear() -> Id {
    ochart_ui::id("symbol_search.category_clear")
}

/// Source filter dropdown.
pub fn symbol_search_source() -> Id {
    ochart_ui::id("symbol_search.source")
}

/// Market/type filter dropdown.
pub fn symbol_search_market() -> Id {
    ochart_ui::id("symbol_search.market")
}

/// Exchange-type (CEX/DEX) filter dropdown.
pub fn symbol_search_exchange_type() -> Id {
    ochart_ui::id("symbol_search.exchange_type")
}

/// Short notice row for failed source refreshes.
pub fn symbol_search_notices() -> Id {
    ochart_ui::id("symbol_search.notices")
}

/// Virtualized results list.
pub fn symbol_search_list() -> Id {
    ochart_ui::id("symbol_search.list")
}

/// Empty-state panel shown when no row matches.
pub fn symbol_search_empty() -> Id {
    ochart_ui::id("symbol_search.empty")
}

/// Collapsed/expanded group '+N' or '-N' control for `ticker`.
pub fn symbol_search_group_toggle(ticker: &str) -> Id {
    ochart_ui::id(&format!("symbol_search.group_toggle#{ticker}"))
}

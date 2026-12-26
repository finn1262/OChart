//! Watchlist panel ids.

use super::*;

/// Watchlist panel ids.
pub fn wl_frame() -> Id {
    ochart_ui::id("wl.frame")
}

/// Watchlist add-candidate dropdown.
pub fn wl_candidate() -> Id {
    ochart_ui::id("wl.candidate")
}

/// Watchlist Add button.
pub fn wl_add() -> Id {
    ochart_ui::id("wl.add")
}

/// Watchlist Remove button.
pub fn wl_remove() -> Id {
    ochart_ui::id("wl.remove")
}

/// Watchlist virtual list.
pub fn wl_list() -> Id {
    ochart_ui::id("wl.list")
}

/// Watchlist empty-state container.
pub fn wl_empty() -> Id {
    ochart_ui::id("wl.empty")
}

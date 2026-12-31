//! Widget identifiers for the grouped timeframe dropdown and Edit list view.

use super::*;

/// Floating timeframe menu panel (positioned under the top-bar interval button).
pub fn tf_menu_panel() -> Id {
    ochart_ui::id("tf_menu.panel")
}

/// Search / custom interval textbox ("Search or add: 5m, 2h, 1D").
pub fn tf_search_input() -> Id {
    ochart_ui::id("tf_menu.search")
}

/// Inline custom-interval validation error line.
pub fn tf_search_error() -> Id {
    ochart_ui::id("tf_menu.search_error")
}

/// Toggle between the compact grouped dropdown and the Edit list view.
pub fn tf_edit_list_toggle() -> Id {
    ochart_ui::id("tf_menu.edit_list")
}

/// Row container for interval `index`.
pub fn tf_row_container(index: usize) -> Id {
    ochart_ui::id(&format!("tf_menu.row_container.{index}"))
}

/// Interval row activation button in the compact dropdown.
pub fn tf_row(index: usize) -> Id {
    ochart_ui::id(&format!("tf_menu.row.{index}"))
}

/// Checkbox controlling whether the interval is listed in the compact dropdown.
pub fn tf_row_check(index: usize) -> Id {
    ochart_ui::id(&format!("tf_menu.check.{index}"))
}

/// Star button toggling favourite membership for the interval at `index`.
pub fn tf_row_star(index: usize) -> Id {
    ochart_ui::id(&format!("tf_menu.star.{index}"))
}

/// Capability note caption for a disabled or trade-derived interval.
pub fn tf_row_note(index: usize) -> Id {
    ochart_ui::id(&format!("tf_menu.note.{index}"))
}

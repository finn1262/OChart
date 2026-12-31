//! Widget identifiers shared by the shell renderer, dialog renderer, event handling and tests.
//!
//! Split by UI area; every public helper is re-exported here so crate::ids::* paths are unchanged.

use ochart_ui::Id;

mod alerts;
mod chart;
mod dialogs;
mod drawings;
mod export;
mod misc;
mod replay;
mod shell;
mod studies;
mod symbol_search;
mod timeframe_menu;
mod watchlist;

pub use alerts::*;
pub use chart::*;
pub use dialogs::*;
pub use drawings::*;
pub use export::*;
pub use misc::*;
pub use replay::*;
pub use shell::*;
pub use studies::*;
pub use symbol_search::*;
pub use timeframe_menu::*;
pub use watchlist::*;

/// Returns the id with suffix name derived from base.
pub fn child(base: Id, name: &str) -> Id {
    base.child(name)
}

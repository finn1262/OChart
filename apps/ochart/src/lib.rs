//! OChart composition root: native app shell, command stack, background data worker, workspace
//! persistence and graphics loop.
//!
//! The crate is deliberately free of foundation dependencies: it links only the internal product
//! crates and forbids unsafe code. All OS, GPU, storage and text details stay behind those crates.

#![forbid(unsafe_code)]

pub mod alerts_ui;
pub mod app;
pub mod bench_app;
pub mod chart_settings;
pub mod cli;
pub mod commands;
pub mod crashlog;
mod dialogs;
pub mod drawing_toolbar;
pub mod drawings_ui;
pub mod export;
pub mod feed;
pub mod fetch;
pub mod gfx_loop;
pub mod history_cache;
pub mod ids;
pub mod live_feed;
pub mod persist;
pub mod prefs;
pub mod probe;
pub mod replay_ui;
pub mod source_clock;
pub mod spike_a;
pub mod state;
pub mod studies;
pub mod symbol_catalog;
pub mod symbol_search;
pub mod testkit;
#[cfg(test)]
mod tests_timeframes_ui;
pub mod timeframe_menu;
pub mod trade_bars;
mod ui_shell;
pub mod uia_app;

pub use app::{App, AppError};
pub use state::{AppOptions, AppThemeKind, Dialog, FeedState, LayoutMode};

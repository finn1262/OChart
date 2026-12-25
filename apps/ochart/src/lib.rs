//! OChart composition root: native app shell, command stack, background data worker, workspace
//! persistence and graphics loop.
//!
//! The crate is deliberately free of foundation dependencies: it links only the internal product
//! crates and forbids unsafe code. All OS, GPU, storage and text details stay behind those crates.

#![forbid(unsafe_code)]

pub mod app;
pub mod cli;
pub mod commands;
mod dialogs;
pub mod feed;
pub mod fetch;
pub mod gfx_loop;
pub mod ids;
pub mod prefs;
pub mod probe;
pub mod spike_a;
pub mod state;
pub mod testkit;
mod ui_shell;

pub use app::{App, AppError};
pub use state::{AppOptions, AppThemeKind, Dialog, FeedState, LayoutMode};

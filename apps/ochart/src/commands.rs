//! Undo/redo command stack, view snapshots and the command registry used by shortcuts and the
//! command palette.

use std::collections::VecDeque;

use ochart_core::Timeframe;
use ochart_ui::{CommandSpec, Shortcut};

use crate::state::{AppThemeKind, LayoutMode, MAX_PANES, PaneConfig};

/// Default undo capacity; at least 100 steps are guaranteed by the Phase A acceptance tests.
pub const DEFAULT_UNDO_CAPACITY: usize = 200;

/// Command id: open the command palette.
pub const CMD_PALETTE: &str = "app.palette";
/// Command id: open the Import dialog.
pub const CMD_IMPORT: &str = "app.import";
/// Command id: open the Settings dialog.
pub const CMD_SETTINGS: &str = "app.settings";
/// Command id: open the About dialog.
pub const CMD_ABOUT: &str = "app.about";
/// Command id: save a workspace snapshot now.
pub const CMD_SAVE_SNAPSHOT: &str = "app.save_snapshot";
/// Command id: undo the last view edit.
pub const CMD_UNDO: &str = "app.undo";
/// Command id: redo the last undone view edit.
pub const CMD_REDO: &str = "app.redo";
/// Command id: toggle between dark and light themes.
pub const CMD_TOGGLE_THEME: &str = "app.toggle_theme";
/// Command id: switch to the dark theme.
pub const CMD_THEME_DARK: &str = "app.theme_dark";
/// Command id: switch to the light theme.
pub const CMD_THEME_LIGHT: &str = "app.theme_light";
/// Command id: switch to the high-contrast theme.
pub const CMD_THEME_HIGH_CONTRAST: &str = "app.theme_high_contrast";
/// Command id: single-pane layout.
pub const CMD_LAYOUT_SINGLE: &str = "app.layout_single";
/// Command id: two panes stacked vertically.
pub const CMD_LAYOUT_VERTICAL: &str = "app.layout_vertical";
/// Command id: two panes side by side.
pub const CMD_LAYOUT_HORIZONTAL: &str = "app.layout_horizontal";
/// Command id: four-pane grid.
pub const CMD_LAYOUT_GRID: &str = "app.layout_grid";
/// Command id: show/hide the watchlist column.
pub const CMD_TOGGLE_WATCHLIST: &str = "app.toggle_watchlist";
/// Command id: zoom the active pane in.
pub const CMD_ZOOM_IN: &str = "app.zoom_in";
/// Command id: zoom the active pane out.
pub const CMD_ZOOM_OUT: &str = "app.zoom_out";
/// Command id: reset the active chart view.
pub const CMD_RESET_VIEW: &str = "app.reset_view";
/// Command id: open the Alerts placeholder dialog.
pub const CMD_ALERTS: &str = "app.alerts";
/// Command id: Replay placeholder.
pub const CMD_REPLAY: &str = "app.replay";

/// Snapshot of undoable view configuration (never holds loaded bars).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewSnapshot {
    /// Watchlist symbols in display order.
    pub watchlist: Vec<String>,
    /// Active layout mode.
    pub layout_mode: LayoutMode,
    /// Configuration of all four runtime pane slots.
    pub panes: Vec<PaneConfig>,
    /// Active pane index.
    pub active_pane: usize,
}

impl ViewSnapshot {
    /// Creates the default snapshot for the four runtime pane slots.
    pub fn default_view() -> Self {
        let symbols = ["BTCUSD", "ETHUSD", "SOLUSD", "XRPUSD"];
        let panes = symbols
            .iter()
            .map(|symbol| PaneConfig::demo(*symbol, Timeframe::M1))
            .collect();
        Self {
            watchlist: crate::state::DEFAULT_WATCHLIST
                .iter()
                .map(|symbol| (*symbol).to_owned())
                .collect(),
            layout_mode: LayoutMode::Single,
            panes,
            active_pane: 0,
        }
    }

    /// Normalises a snapshot to exactly [`MAX_PANES`] pane configs and a valid active index.
    pub fn sanitized(mut self) -> Self {
        while self.panes.len() > MAX_PANES {
            self.panes.pop();
        }
        while self.panes.len() < MAX_PANES {
            self.panes.push(PaneConfig::default());
        }
        let visible = self.layout_mode.pane_count().min(self.panes.len()).max(1);
        self.active_pane = self.active_pane.min(visible - 1);
        self
    }
}

#[derive(Clone, Debug)]
struct StackEntry<T> {
    label: String,
    state: T,
}

/// Bounded undo/redo stack storing the state `before` each recorded edit.
///
/// Entries beyond the capacity are evicted from the oldest end. Recording a new edit clears the
/// redo stack. The stack is generic over the state type so it can be unit-tested without an app.
#[derive(Clone, Debug)]
pub struct CommandStack<T> {
    capacity: usize,
    undo: VecDeque<StackEntry<T>>,
    redo: VecDeque<StackEntry<T>>,
}

impl<T: Clone> CommandStack<T> {
    /// Creates an empty stack retaining at most `capacity` (clamped to at least 1) steps.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            undo: VecDeque::new(),
            redo: VecDeque::new(),
        }
    }

    /// Creates an empty stack with [`DEFAULT_UNDO_CAPACITY`].
    pub fn with_default_capacity() -> Self {
        Self::new(DEFAULT_UNDO_CAPACITY)
    }

    /// Maximum retained undo steps.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Records an executed edit with the state before it; clears redo history.
    pub fn record(&mut self, label: impl Into<String>, before: T) {
        self.undo.push_back(StackEntry {
            label: label.into(),
            state: before,
        });
        while self.undo.len() > self.capacity {
            self.undo.pop_front();
        }
        self.redo.clear();
    }

    /// Pops the latest undo step, moving `current` onto the redo stack.
    pub fn undo(&mut self, current: &T) -> Option<(String, T)> {
        let entry = self.undo.pop_back()?;
        self.redo.push_back(StackEntry {
            label: entry.label.clone(),
            state: current.clone(),
        });
        while self.redo.len() > self.capacity {
            self.redo.pop_front();
        }
        Some((entry.label, entry.state))
    }

    /// Pops the latest redo step, moving `current` onto the undo stack.
    pub fn redo(&mut self, current: &T) -> Option<(String, T)> {
        let entry = self.redo.pop_back()?;
        self.undo.push_back(StackEntry {
            label: entry.label.clone(),
            state: current.clone(),
        });
        while self.undo.len() > self.capacity {
            self.undo.pop_front();
        }
        Some((entry.label, entry.state))
    }

    /// Drops all history.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// Number of available undo steps.
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// Number of available redo steps.
    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// Label of the next edit that [`Self::undo`] would revert.
    pub fn next_undo_label(&self) -> Option<&str> {
        self.undo.back().map(|entry| entry.label.as_str())
    }

    /// Label of the next edit that [`Self::redo`] would reapply.
    pub fn next_redo_label(&self) -> Option<&str> {
        self.redo.back().map(|entry| entry.label.as_str())
    }
}

fn spec(id: &str, label: &str, shortcut: Option<&str>) -> CommandSpec {
    let mut spec = CommandSpec::new(id, label);
    if let Some(text) = shortcut
        && let Ok(parsed) = Shortcut::parse(text)
    {
        spec = spec.with_shortcut(parsed);
    }
    spec
}

/// Returns every command registered in the toolkit command registry.
///
/// Shortcuts are documented in `docs/shortcuts.md`; the command palette lists these labels.
pub fn command_specs() -> Vec<CommandSpec> {
    vec![
        spec(CMD_PALETTE, "Command palette", None),
        spec(CMD_IMPORT, "Import data...", Some("Ctrl+O")),
        spec(CMD_SETTINGS, "Open Settings", Some("Ctrl+,")),
        spec(CMD_ABOUT, "About OChart", Some("F1")),
        spec(CMD_SAVE_SNAPSHOT, "Save workspace snapshot", Some("Ctrl+S")),
        spec(CMD_UNDO, "Undo", Some("Ctrl+Z")),
        spec(CMD_REDO, "Redo", Some("Ctrl+Y")),
        spec(
            CMD_TOGGLE_THEME,
            "Toggle dark / light theme",
            Some("Ctrl+Shift+T"),
        ),
        spec(CMD_THEME_DARK, "Theme: Dark", None),
        spec(CMD_THEME_LIGHT, "Theme: Light", None),
        spec(CMD_THEME_HIGH_CONTRAST, "Theme: High contrast", None),
        spec(
            CMD_LAYOUT_SINGLE,
            "Layout: Single pane",
            Some("Ctrl+Shift+1"),
        ),
        spec(
            CMD_LAYOUT_VERTICAL,
            "Layout: 2 panes vertical",
            Some("Ctrl+Shift+2"),
        ),
        spec(
            CMD_LAYOUT_HORIZONTAL,
            "Layout: 2 panes horizontal",
            Some("Ctrl+Shift+3"),
        ),
        spec(
            CMD_LAYOUT_GRID,
            "Layout: 4 panes grid",
            Some("Ctrl+Shift+4"),
        ),
        spec(CMD_TOGGLE_WATCHLIST, "Toggle watchlist", Some("Ctrl+B")),
        spec(CMD_ZOOM_IN, "Zoom in active pane", Some("Ctrl+=")),
        spec(CMD_ZOOM_OUT, "Zoom out active pane", Some("Ctrl+-")),
        spec(CMD_RESET_VIEW, "Reset active chart view", Some("Ctrl+0")),
        spec(CMD_ALERTS, "Alerts", None),
        spec(CMD_REPLAY, "Replay", None),
    ]
}

/// Maps a palette theme command to a theme kind, when applicable.
pub const THEME_COMMANDS: [(&str, AppThemeKind); 3] = [
    (CMD_THEME_DARK, AppThemeKind::Dark),
    (CMD_THEME_LIGHT, AppThemeKind::Light),
    (CMD_THEME_HIGH_CONTRAST, AppThemeKind::HighContrast),
];

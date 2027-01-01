//! Undo/redo command stack, edit snapshots and the command registry used by shortcuts and the
//! command palette.

use std::collections::VecDeque;

use ochart_core::Timeframe;
use ochart_engine::{Drawing, DrawingTool};
use ochart_ui::{CommandSpec, Shortcut};

use crate::state::{AppThemeKind, BUILTIN_STUDIES, LayoutMode, MAX_PANES, PaneConfig};
use crate::studies::StudySnapshot;

/// Default undo capacity; at least 100 steps are guaranteed by the acceptance tests.
pub const DEFAULT_UNDO_CAPACITY: usize = 200;

/// Command id: open the command palette.
pub const CMD_PALETTE: &str = "app.palette";
/// Command id: open the centred multi-source symbol search popup.
pub const CMD_SEARCH_SYMBOL: &str = "app.search_symbol";
/// Command id: open the Import dialog.
pub const CMD_IMPORT: &str = "app.import";
/// Command id: open the Settings dialog.
pub const CMD_SETTINGS: &str = "app.settings";
/// Command id: open the Chart settings dialog.
pub const CMD_CHART_SETTINGS: &str = "app.chart_settings";
/// Command id: open the About dialog.
pub const CMD_ABOUT: &str = "app.about";
/// Command id: save a workspace snapshot now.
pub const CMD_SAVE_SNAPSHOT: &str = "app.save_snapshot";
/// Command id: undo the last edit.
pub const CMD_UNDO: &str = "app.undo";
/// Command id: redo the last undone edit.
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
/// Command id: add the active pane's symbol to the local DEMO watchlist (`Alt+W`).
pub const CMD_WATCHLIST_ADD: &str = "app.watchlist_add";
/// Command id: zoom the active pane in.
pub const CMD_ZOOM_IN: &str = "app.zoom_in";
/// Command id: zoom the active pane out.
pub const CMD_ZOOM_OUT: &str = "app.zoom_out";
/// Command id: reset the active chart view.
pub const CMD_RESET_VIEW: &str = "app.reset_view";
/// Command id: open the Alerts dialog (rules tab).
pub const CMD_ALERTS: &str = "app.alerts";
/// Command id: open the notification center (Alerts dialog, notifications tab).
pub const CMD_NOTIFICATIONS: &str = "app.notifications";
/// Command id: start replay (opens the start dialog when inactive, toggles play/pause when active).
pub const CMD_REPLAY: &str = "app.replay";
/// Command id: exit replay mode and restore the live view.
pub const CMD_REPLAY_EXIT: &str = "replay.exit";
/// Command id: toggle replay play/pause.
pub const CMD_REPLAY_TOGGLE: &str = "replay.toggle";
/// Command id: reveal one more replay bar.
pub const CMD_REPLAY_STEP: &str = "replay.step";
/// Command id: create a new alert rule (opens the rule editor).
pub const CMD_ALERT_NEW: &str = "alert.new";
/// Command id: open the Studies panel for the active pane.
pub const CMD_STUDIES_PANEL: &str = "app.studies";
/// Command id: open the compute-swarm diagnostics dialog.
pub const CMD_DIAGNOSTICS: &str = "app.diagnostics";
/// Command id: open the Export and import dialog.
pub const CMD_EXPORT: &str = "app.export";
/// Command id: toggle compute-swarm execution for studies.
pub const CMD_STUDY_TOGGLE_SWARM: &str = "studies.toggle_swarm";
/// Command id: run the swarm vs single comparison on the active pane's studies.
pub const CMD_SWARM_COMPARE: &str = "studies.compare";
/// Command id: export a PNG of the active pane using the dialog options.
pub const CMD_EXPORT_PNG: &str = "export.png";
/// Command id: export CSV of the active pane's bars and study values.
pub const CMD_EXPORT_CSV: &str = "export.csv";
/// Command id: export the workspace JSON to the dialog path.
pub const CMD_EXPORT_WORKSPACE: &str = "export.workspace";
/// Command id: open the imported dataset shown in the import result in the active pane.
pub const CMD_IMPORT_OPEN: &str = "import.open_dataset";
/// Command id: copy the selected drawings.
pub const CMD_DRAW_COPY: &str = "drawing.copy";
/// Command id: cut the selected drawings.
pub const CMD_DRAW_CUT: &str = "drawing.cut";
/// Command id: paste copied drawings into the active pane.
pub const CMD_DRAW_PASTE: &str = "drawing.paste";
/// Command id: duplicate the selected drawings.
pub const CMD_DRAW_DUPLICATE: &str = "drawing.duplicate";
/// Command id: delete the selected drawings.
pub const CMD_DRAW_DELETE: &str = "drawing.delete";
/// Command id: remove every drawing on the active pane.
pub const CMD_DRAW_DELETE_ALL: &str = "drawing.delete_all";
/// Command id: edit the text of the selected text drawing.
pub const CMD_DRAW_EDIT_TEXT: &str = "drawing.edit_text";
/// Command id: open the Drawing properties dialog for the selected drawing.
pub const CMD_DRAW_PROPERTIES: &str = "drawing.properties";
/// Command id: toggle the active drawing tool in/out of the favourites toolbar.
pub const CMD_DRAW_FAVOURITE: &str = "drawing.toggle_favourite";
/// Command id: lock or unlock the selected drawings.
pub const CMD_DRAW_LOCK: &str = "drawing.lock";
/// Command id: unlock every drawing on the active pane.
pub const CMD_DRAW_UNLOCK_ALL: &str = "drawing.unlock_all";
/// Command id: hide the selected drawings.
pub const CMD_DRAW_HIDE: &str = "drawing.hide";
/// Command id: show every drawing on the active pane.
pub const CMD_DRAW_SHOW_ALL: &str = "drawing.show_all";
/// Command id: bring the selected drawings to the front.
pub const CMD_DRAW_FRONT: &str = "drawing.bring_front";
/// Command id: send the selected drawings to the back.
pub const CMD_DRAW_BACK: &str = "drawing.send_back";
/// Command id: raise the selected drawings one step.
pub const CMD_DRAW_RAISE: &str = "drawing.raise";
/// Command id: lower the selected drawings one step.
pub const CMD_DRAW_LOWER: &str = "drawing.lower";
/// Command id: activate the Select tool.
pub const CMD_TOOL_SELECT: &str = "tool.select";

/// Hide all drawings on the active pane (TradingView `Ctrl+Alt+H`).
pub const CMD_DRAW_HIDE_ALL: &str = "drawing.hide_all";
/// Toggle Keep drawing mode.
pub const CMD_DRAW_KEEP: &str = "drawing.keep";
/// Toggle the right-side Object tree / Data window panel.
pub const CMD_OBJECT_TREE: &str = "app.object_tree";
/// Open the Magnets flyout.
pub const CMD_MAGNETS: &str = "app.magnets";
/// Arm Zoom in (drag rectangle) utility.
pub const CMD_ZOOM_IN_RECT: &str = "app.zoom_in_rect";

/// Returns the palette command id that adds built-in study `key` to the active pane.
pub fn study_add_command(key: &str) -> String {
    format!("studies.add.{key}")
}

/// Returns the palette command id that selects drawing tool `tool`.
pub fn tool_command(tool: DrawingTool) -> String {
    format!("tool.{}", tool.storage_id())
}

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

/// Complete undoable edit state: view configuration, drawings of every pane (data-space
/// anchors, style, text, lock/visibility, z-order) and study configurations.
#[derive(Clone, Debug, PartialEq)]
pub struct EditSnapshot {
    /// Watchlist, layout, panes and active pane.
    pub view: ViewSnapshot,
    /// Drawings per pane slot in z-order (back to front).
    pub drawings: Vec<Vec<Drawing>>,
    /// Study configurations per pane slot (never computed values).
    pub studies: Vec<Vec<StudySnapshot>>,
}

impl EditSnapshot {
    /// Empty snapshot with default view configuration.
    pub fn default_edit() -> Self {
        Self {
            view: ViewSnapshot::default_view(),
            drawings: vec![Vec::new(); MAX_PANES],
            studies: vec![Vec::new(); MAX_PANES],
        }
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

/// Builds a command spec with a primary shortcut plus alternative shortcut strings.
fn spec_with_extras(id: &str, label: &str, shortcut: Option<&str>, extras: &[&str]) -> CommandSpec {
    let mut spec = spec(id, label, shortcut);
    for text in extras {
        if let Ok(parsed) = Shortcut::parse(text) {
            spec = spec.with_extra_shortcut(parsed);
        }
    }
    spec
}

/// Returns every command registered in the toolkit command registry.
///
/// Shortcuts are documented in `docs/shortcuts.md`; the command palette lists these labels.
pub fn command_specs() -> Vec<CommandSpec> {
    let mut specs = vec![
        spec(CMD_PALETTE, "Command palette", None),
        spec(CMD_SEARCH_SYMBOL, "Search symbol...", Some("Ctrl+Shift+S")),
        spec(CMD_IMPORT, "Import data...", Some("Ctrl+O")),
        spec(CMD_EXPORT, "Export and import...", Some("Ctrl+Shift+E")),
        spec(CMD_SETTINGS, "Open Settings", Some("Ctrl+,")),
        spec(CMD_CHART_SETTINGS, "Open chart settings", None),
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
        spec(
            CMD_WATCHLIST_ADD,
            "Add active symbol to watchlist",
            Some("Alt+W"),
        ),
        spec(CMD_ZOOM_IN, "Zoom in active pane", Some("Ctrl+=")),
        spec(CMD_ZOOM_OUT, "Zoom out active pane", Some("Ctrl+-")),
        spec(CMD_RESET_VIEW, "Reset active chart view", Some("Ctrl+0")),
        spec(CMD_ALERTS, "Alerts...", Some("Ctrl+Shift+A")),
        spec(CMD_NOTIFICATIONS, "Notification center", None),
        spec(CMD_REPLAY, "Replay: start or play/pause", None),
        spec(CMD_REPLAY_EXIT, "Replay: exit replay", None),
        spec(CMD_REPLAY_TOGGLE, "Replay: play/pause", None),
        spec(CMD_REPLAY_STEP, "Replay: step forward one bar", None),
        spec(CMD_ALERT_NEW, "Alerts: new rule...", None),
        spec(CMD_STUDIES_PANEL, "Studies panel (active pane)", None),
        spec(CMD_DIAGNOSTICS, "Compute diagnostics...", None),
        spec(
            CMD_STUDY_TOGGLE_SWARM,
            "Studies: toggle compute swarm",
            None,
        ),
        spec(CMD_SWARM_COMPARE, "Studies: compare swarm vs single", None),
        spec(CMD_EXPORT_PNG, "Export PNG (active pane)", None),
        spec(
            CMD_EXPORT_CSV,
            "Export CSV (active pane bars + studies)",
            None,
        ),
        spec(CMD_EXPORT_WORKSPACE, "Export workspace JSON", None),
        spec(
            CMD_IMPORT_OPEN,
            "Open imported dataset in active pane",
            None,
        ),
        spec(CMD_DRAW_COPY, "Drawing: copy", Some("Ctrl+C")),
        spec(CMD_DRAW_CUT, "Drawing: cut", Some("Ctrl+X")),
        spec(CMD_DRAW_PASTE, "Drawing: paste", Some("Ctrl+V")),
        spec(CMD_DRAW_DUPLICATE, "Drawing: duplicate", Some("Ctrl+D")),
        spec_with_extras(
            CMD_DRAW_DELETE,
            "Drawing: delete",
            Some("Delete"),
            &["Backspace"],
        ),
        spec(CMD_DRAW_DELETE_ALL, "Drawing: remove all on pane", None),
        spec(CMD_DRAW_EDIT_TEXT, "Drawing: edit text", Some("F2")),
        spec(CMD_DRAW_PROPERTIES, "Drawing: properties...", Some("F3")),
        spec(
            CMD_DRAW_FAVOURITE,
            "Drawing: toggle favourite tool",
            Some("F4"),
        ),
        spec(
            CMD_DRAW_LOCK,
            "Drawing: lock/unlock selection",
            Some("Ctrl+L"),
        ),
        spec(CMD_DRAW_UNLOCK_ALL, "Drawing: unlock all on pane", None),
        spec(CMD_DRAW_HIDE, "Drawing: hide selection", None),
        spec(CMD_DRAW_SHOW_ALL, "Drawing: show all on pane", None),
        spec(
            CMD_DRAW_FRONT,
            "Drawing: bring to front",
            Some("Ctrl+Shift+]"),
        ),
        spec(CMD_DRAW_BACK, "Drawing: send to back", Some("Ctrl+Shift+[")),
        spec(CMD_DRAW_RAISE, "Drawing: raise one step", None),
        spec(CMD_DRAW_LOWER, "Drawing: lower one step", None),
        spec(CMD_TOOL_SELECT, "Tool: Select", None),
        spec(CMD_DRAW_HIDE_ALL, "Drawing: hide all", Some("Ctrl+Alt+H")),
        spec(CMD_DRAW_KEEP, "Drawing: keep drawing", None),
        spec(CMD_OBJECT_TREE, "Object tree / Data window", Some("Alt+D")),
        spec(CMD_MAGNETS, "Magnets: Off / Weak / Strong", None),
        spec(CMD_ZOOM_IN_RECT, "Zoom in (drag rectangle)", None),
    ];
    for (key, label, _) in BUILTIN_STUDIES {
        specs.push(spec(
            &study_add_command(key),
            &format!("Add study: {label}"),
            None,
        ));
    }
    for tool in DrawingTool::ALL_TOOLS {
        if tool == DrawingTool::Select {
            continue;
        }
        specs.push(spec(
            &tool_command(tool),
            &format!("Tool: {}", tool.spec().name),
            tool.spec().shortcut,
        ));
    }
    specs
}

/// Maps a palette theme command to a theme kind, when applicable.
pub const THEME_COMMANDS: [(&str, AppThemeKind); 3] = [
    (CMD_THEME_DARK, AppThemeKind::Dark),
    (CMD_THEME_LIGHT, AppThemeKind::Light),
    (CMD_THEME_HIGH_CONTRAST, AppThemeKind::HighContrast),
];

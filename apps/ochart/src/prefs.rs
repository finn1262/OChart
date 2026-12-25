//! Small app-preferences sidecar stored next to the workspace.
//!
//! The workspace document carries the standard preferences (theme, timezone, magnet, watchlist,
//! layouts and pane series). Phase A also persists a handful of UI-only switches (reduced
//! motion, sound, local webhook opt-in, swarm placeholders and watchlist visibility) in a
//! `key=value` sidecar beside the workspace store so no storage schema change is required.

use std::fs;
use std::path::Path;

use crate::state::{AppSettings, AppThemeKind};

/// File name of the preferences sidecar inside the workspace directory.
pub const PREFS_FILE_NAME: &str = "app-prefs.conf";

/// UI-only preferences loaded from the sidecar.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredPrefs {
    /// Last selected theme (overrides the workspace preference when present).
    pub theme: Option<AppThemeKind>,
    /// Reduced motion switch.
    pub reduced_motion: bool,
    /// Alert sound switch.
    pub sound: bool,
    /// Local webhook opt-in.
    pub local_webhook: bool,
    /// Swarm worker placeholder.
    pub swarm_workers: u32,
    /// Swarm budget placeholder.
    pub swarm_budget: u64,
    /// Whether the watchlist column is shown.
    pub show_watchlist: bool,
}

impl Default for StoredPrefs {
    fn default() -> Self {
        let defaults = AppSettings::default();
        Self {
            theme: None,
            reduced_motion: defaults.reduced_motion,
            sound: defaults.sound,
            local_webhook: defaults.local_webhook_opt_in,
            swarm_workers: defaults.swarm_workers,
            swarm_budget: defaults.swarm_budget_units,
            show_watchlist: true,
        }
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value {
        "1" | "true" | "on" => Some(true),
        "0" | "false" | "off" => Some(false),
        _ => None,
    }
}

/// Loads the sidecar, returning defaults for missing or unreadable lines.
pub fn load_prefs(workspace_dir: &Path) -> StoredPrefs {
    let mut prefs = StoredPrefs::default();
    let Ok(text) = fs::read_to_string(workspace_dir.join(PREFS_FILE_NAME)) else {
        return prefs;
    };
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "theme" => {
                if let Some(theme) = AppThemeKind::from_id(value) {
                    prefs.theme = Some(theme);
                }
            }
            "reduced_motion" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.reduced_motion = flag;
                }
            }
            "sound" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.sound = flag;
                }
            }
            "local_webhook" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.local_webhook = flag;
                }
            }
            "swarm_workers" => {
                if let Ok(workers) = value.parse::<u32>() {
                    prefs.swarm_workers = workers.clamp(1, 16);
                }
            }
            "swarm_budget" => {
                if let Ok(budget) = value.parse::<u64>() {
                    prefs.swarm_budget = budget.clamp(100, 1_000_000);
                }
            }
            "show_watchlist" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.show_watchlist = flag;
                }
            }
            _ => {}
        }
    }
    prefs
}

/// Writes the sidecar next to the workspace, creating the directory when missing.
pub fn save_prefs(
    workspace_dir: &Path,
    settings: &AppSettings,
    show_watchlist: bool,
) -> std::io::Result<()> {
    fs::create_dir_all(workspace_dir)?;
    let text = format!(
        "# OChart app preferences (generated)\ntheme={}\nreduced_motion={}\nsound={}\nlocal_webhook={}\nswarm_workers={}\nswarm_budget={}\nshow_watchlist={}\n",
        settings.theme.id(),
        u8::from(settings.reduced_motion),
        u8::from(settings.sound),
        u8::from(settings.local_webhook_opt_in),
        settings.swarm_workers,
        settings.swarm_budget_units,
        u8::from(show_watchlist),
    );
    fs::write(workspace_dir.join(PREFS_FILE_NAME), text)
}

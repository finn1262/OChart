//! Small app-preferences sidecar stored next to the workspace.
//!
//! The workspace document carries the standard preferences (theme, timezone, magnet, watchlist,
//! layouts and pane series). The app also persists UI-only switches that have no slot in the
//! merged workspace schema (reduced motion, sound, local webhook opt-in, swarm execution
//! settings, export defaults and the chart appearance settings under `chart.*` keys) in a
//! `key=value` sidecar written atomically (temp file, `sync_all`, rename) beside the workspace
//! store. Writes run on the persistence worker thread.
//!
//! Theme mapping between the workspace document and the sidecar:
//!
//! - `Dark` -> `theme = dark` in the workspace and `theme=dark` in the sidecar;
//! - `Light` -> `theme = light` in the workspace and `theme=light` in the sidecar;
//! - `HighContrast` -> `theme = system` in the workspace (the only remaining variant; reserved
//!   for high contrast by OChart) and `theme=high_contrast` in the sidecar.
//!
//! Reading therefore stays lossless even when the sidecar is missing (the workspace `System`
//! value maps back to high contrast) and when the sidecar is present it disambiguates all three
//! palettes explicitly.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use crate::chart_settings::{
    BackgroundMode, ChartColorField, ChartSettings, clean_watermark_text, format_hex_color,
    parse_hex_color,
};
use crate::drawings_ui::{tool_from_storage_id, tool_storage_id};
use ochart_core::Timeframe;

use crate::state::{AppSettings, AppThemeKind, DEFAULT_FAVOURITE_TOOLS, DEFAULT_TOOLBAR_OFFSET};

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
    /// Swarm worker count.
    pub swarm_workers: u32,
    /// Swarm work budget in deterministic work units.
    pub swarm_budget: u64,
    /// Whether the watchlist column is shown.
    pub show_watchlist: bool,
    /// Whether studies run through the compute swarm by default.
    pub study_swarm: bool,
    /// PNG export defaults to 2x scale.
    pub export_scale_2x: bool,
    /// PNG exports include drawings.
    pub export_include_drawings: bool,
    /// Chart appearance settings when the sidecar contains at least one `chart.*` key; `None`
    /// keeps the workspace preferences (`show_grid`, `show_crosshair`) for old sidecars.
    pub chart: Option<ChartSettings>,
    /// Tools on the draggable floating favourites toolbar.
    pub drawing_favourites: Vec<ochart_engine::DrawingTool>,
    /// Starred interval favourites shown in the compact timeframe dropdown.
    pub timeframe_favourites: Vec<Timeframe>,
    /// Intervals checked for display in the compact timeframe dropdown.
    pub timeframe_menu_intervals: Vec<Timeframe>,
    /// Logical offset of the floating favourites toolbar inside the active chart area.
    pub drawing_toolbar_offset: (f32, f32),
    /// Magnet sensitivity (`off`, `weak`, `strong`).
    pub magnet_mode: ochart_engine::MagnetMode,
    /// Keep drawing after placement.
    pub keep_drawing: bool,
    /// Snap to indicators option shown in the Magnets flyout.
    pub snap_to_indicators: bool,
    /// "Always remove locked drawings" option in the Remove objects flyout.
    pub always_remove_locked: bool,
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
            study_swarm: defaults.study_swarm_enabled,
            export_scale_2x: defaults.export_scale_2x,
            export_include_drawings: defaults.export_include_drawings,
            chart: None,
            drawing_favourites: DEFAULT_FAVOURITE_TOOLS.to_vec(),
            timeframe_favourites: Timeframe::DEFAULT_FAVORITES.to_vec(),
            timeframe_menu_intervals: Timeframe::ALL_PRESETS.to_vec(),
            drawing_toolbar_offset: DEFAULT_TOOLBAR_OFFSET,
            magnet_mode: defaults.magnet_mode,
            keep_drawing: defaults.keep_drawing,
            snap_to_indicators: defaults.snap_to_indicators,
            always_remove_locked: defaults.always_remove_locked,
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
    let mut chart = ChartSettings::default();
    let mut saw_chart = false;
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
            "study_swarm" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.study_swarm = flag;
                }
            }
            "export_scale_2x" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.export_scale_2x = flag;
                }
            }
            "export_include_drawings" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.export_include_drawings = flag;
                }
            }
            "magnet_mode" => {
                prefs.magnet_mode = match value {
                    "weak" => ochart_engine::MagnetMode::Weak,
                    "strong" => ochart_engine::MagnetMode::Strong,
                    _ => ochart_engine::MagnetMode::Off,
                };
            }
            "keep_drawing" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.keep_drawing = flag;
                }
            }
            "snap_to_indicators" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.snap_to_indicators = flag;
                }
            }
            "always_remove_locked" => {
                if let Some(flag) = parse_bool(value) {
                    prefs.always_remove_locked = flag;
                }
            }
            "drawing_favourites" => {
                let mut tools = Vec::new();
                for token in value.split(',').map(str::trim).filter(|t| !t.is_empty()) {
                    if let Some(tool) = tool_from_storage_id(token)
                        && tool.is_drawing()
                        && !tools.contains(&tool)
                    {
                        tools.push(tool);
                    }
                }
                prefs.drawing_favourites = tools;
            }
            "timeframe_favourites" => {
                prefs.timeframe_favourites = crate::timeframe_menu::parse_favourites(value);
            }
            "timeframe_menu_intervals" => {
                prefs.timeframe_menu_intervals = crate::timeframe_menu::parse_favourites(value);
            }
            "drawing_toolbar_x" => {
                if let Ok(x) = value.parse::<f32>()
                    && x.is_finite()
                {
                    prefs.drawing_toolbar_offset.0 = x.clamp(-10_000.0, 10_000.0);
                }
            }
            "drawing_toolbar_y" => {
                if let Ok(y) = value.parse::<f32>()
                    && y.is_finite()
                {
                    prefs.drawing_toolbar_offset.1 = y.clamp(-10_000.0, 10_000.0);
                }
            }
            other if other.starts_with("chart.") => {
                // Unknown chart keys, invalid colours and malformed values are ignored so a
                // corrupt sidecar line never blocks the rest of the preferences.
                let key = &other["chart.".len()..];
                if key == "watermark_text" {
                    let cleaned = clean_watermark_text(value);
                    if !cleaned.is_empty() {
                        chart.watermark_text = cleaned;
                    }
                    saw_chart = true;
                } else if let Some(field) = ChartColorField::from_key(key) {
                    if value.is_empty() {
                        chart.set_color(field, None);
                        saw_chart = true;
                    } else if let Ok(color) = parse_hex_color(value) {
                        chart.set_color(field, Some(color));
                        saw_chart = true;
                    }
                } else if key == "background_mode" {
                    if let Some(mode) = BackgroundMode::from_id(value) {
                        chart.background_mode = mode;
                        saw_chart = true;
                    }
                } else if let Some(flag) = parse_bool(value) {
                    match key {
                        "show_body_up" => {
                            chart.show_body_up = flag;
                            saw_chart = true;
                        }
                        "show_body_down" => {
                            chart.show_body_down = flag;
                            saw_chart = true;
                        }
                        "show_border_up" => {
                            chart.show_border_up = flag;
                            saw_chart = true;
                        }
                        "show_border_down" => {
                            chart.show_border_down = flag;
                            saw_chart = true;
                        }
                        "show_wick_up" => {
                            chart.show_wick_up = flag;
                            saw_chart = true;
                        }
                        "show_wick_down" => {
                            chart.show_wick_down = flag;
                            saw_chart = true;
                        }
                        "show_grid" => {
                            chart.show_grid = flag;
                            saw_chart = true;
                        }
                        "show_crosshair" => {
                            chart.show_crosshair = flag;
                            saw_chart = true;
                        }
                        "show_price_scale" => {
                            chart.show_price_scale = flag;
                            saw_chart = true;
                        }
                        "show_time_scale" => {
                            chart.show_time_scale = flag;
                            saw_chart = true;
                        }
                        "show_price_line" => {
                            chart.show_price_line = flag;
                            saw_chart = true;
                        }
                        "show_countdown" => {
                            chart.show_countdown = flag;
                            saw_chart = true;
                        }
                        "show_status_ohlc" => {
                            chart.show_status_ohlc = flag;
                            saw_chart = true;
                        }
                        "show_watermark" => {
                            chart.show_watermark = flag;
                            saw_chart = true;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if saw_chart {
        prefs.chart = Some(chart);
    }
    prefs
}

/// Serializes the chart appearance settings as `chart.<key>=<value>` sidecar lines.
pub fn format_chart_settings(chart: &ChartSettings) -> String {
    let mut out = String::new();
    for field in ChartColorField::ALL {
        let value = chart.color(field).map(format_hex_color).unwrap_or_default();
        out.push_str(&format!(
            "chart.{}={}
",
            field.key(),
            value
        ));
    }
    out.push_str(&format!(
        "chart.background_mode={}
chart.show_body_up={}
chart.show_body_down={}
chart.show_border_up={}
chart.show_border_down={}
chart.show_wick_up={}
chart.show_wick_down={}
chart.show_grid={}
chart.show_crosshair={}
chart.show_price_scale={}
chart.show_time_scale={}
chart.show_price_line={}
chart.show_countdown={}
chart.show_status_ohlc={}
chart.show_watermark={}
chart.watermark_text={}
",
        chart.background_mode.id(),
        u8::from(chart.show_body_up),
        u8::from(chart.show_body_down),
        u8::from(chart.show_border_up),
        u8::from(chart.show_border_down),
        u8::from(chart.show_wick_up),
        u8::from(chart.show_wick_down),
        u8::from(chart.show_grid),
        u8::from(chart.show_crosshair),
        u8::from(chart.show_price_scale),
        u8::from(chart.show_time_scale),
        u8::from(chart.show_price_line),
        u8::from(chart.show_countdown),
        u8::from(chart.show_status_ohlc),
        u8::from(chart.show_watermark),
        clean_watermark_text(&chart.watermark_text),
    ));
    out
}

/// Serializes the preferences sidecar text.
pub fn format_prefs(settings: &AppSettings, show_watchlist: bool) -> String {
    let mut out = format!(
        "# OChart app preferences (generated)\ntheme={}\nreduced_motion={}\nsound={}\nlocal_webhook={}\nswarm_workers={}\nswarm_budget={}\nshow_watchlist={}\nstudy_swarm={}\nexport_scale_2x={}\nexport_include_drawings={}\n",
        settings.theme.id(),
        u8::from(settings.reduced_motion),
        u8::from(settings.sound),
        u8::from(settings.local_webhook_opt_in),
        settings.swarm_workers,
        settings.swarm_budget_units,
        u8::from(show_watchlist),
        u8::from(settings.study_swarm_enabled),
        u8::from(settings.export_scale_2x),
        u8::from(settings.export_include_drawings),
    );
    out.push_str(&format_chart_settings(&settings.chart));
    let favourites: Vec<&str> = settings
        .drawing_favourites
        .iter()
        .filter_map(|tool| tool_storage_id(*tool))
        .collect();
    out.push_str(&format!(
        "drawing_favourites={}\ntimeframe_favourites={}\ntimeframe_menu_intervals={}\ndrawing_toolbar_x={:.2}\ndrawing_toolbar_y={:.2}\nmagnet_mode={}\nkeep_drawing={}\nsnap_to_indicators={}\nalways_remove_locked={}\n",
        favourites.join(","),
        crate::timeframe_menu::format_favourites(&settings.timeframe_favourites),
        crate::timeframe_menu::format_favourites(&settings.timeframe_menu_intervals),
        settings.drawing_toolbar_offset.0,
        settings.drawing_toolbar_offset.1,
        match settings.magnet_mode {
            ochart_engine::MagnetMode::Off => "off",
            ochart_engine::MagnetMode::Weak => "weak",
            ochart_engine::MagnetMode::Strong => "strong",
        },
        u8::from(settings.keep_drawing),
        u8::from(settings.snap_to_indicators),
        u8::from(settings.always_remove_locked),
    ));
    out
}

/// Writes the sidecar atomically (temp file, `sync_all`, rename) next to the workspace,
/// creating the directory when missing.
pub fn save_prefs(
    workspace_dir: &Path,
    settings: &AppSettings,
    show_watchlist: bool,
) -> std::io::Result<()> {
    fs::create_dir_all(workspace_dir)?;
    let text = format_prefs(settings, show_watchlist);
    let target = workspace_dir.join(PREFS_FILE_NAME);
    let temp = workspace_dir.join(format!("{PREFS_FILE_NAME}.tmp"));
    let mut file = File::create(&temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, &target)
}

/// Removes the sidecar (used by tests of the lossless workspace mapping).
pub fn remove_prefs(workspace_dir: &Path) -> std::io::Result<()> {
    match fs::remove_file(workspace_dir.join(PREFS_FILE_NAME)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

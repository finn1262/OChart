//! Chart settings dialog, toolbar entry, toggles and colour field widget ids.

use super::*;

/// Top toolbar button that opens the Chart settings dialog.
pub fn top_chart_settings() -> Id {
    ochart_ui::id("top.chart_settings")
}

/// Chart settings modal id.
pub fn dlg_chart_settings() -> Id {
    ochart_ui::id("dlg.chart_settings")
}

/// Button inside the Settings dialog that opens Chart settings.
pub fn settings_chart_settings() -> Id {
    ochart_ui::id("settings.chart_settings")
}

/// Chart settings Done button.
pub fn chart_settings_done() -> Id {
    ochart_ui::id("chart_settings.done")
}

/// Chart settings Reset defaults button.
pub fn chart_settings_reset() -> Id {
    ochart_ui::id("chart_settings.reset")
}

/// Background mode dropdown (Solid / Gradient).
pub fn chart_settings_bg_mode() -> Id {
    ochart_ui::id("chart_settings.bg_mode")
}

/// Display timezone dropdown (synced with the Settings and status-strip pickers).
pub fn chart_settings_timezone() -> Id {
    ochart_ui::id("chart_settings.timezone")
}

/// Watermark text input.
pub fn chart_settings_watermark_text() -> Id {
    ochart_ui::id("chart_settings.watermark_text")
}

/// Grid visibility toggle.
pub fn chart_settings_grid() -> Id {
    ochart_ui::id("chart_settings.grid")
}

/// Crosshair visibility toggle.
pub fn chart_settings_crosshair() -> Id {
    ochart_ui::id("chart_settings.crosshair")
}

/// Price scale visibility toggle.
pub fn chart_settings_price_scale() -> Id {
    ochart_ui::id("chart_settings.price_scale")
}

/// Time scale visibility toggle.
pub fn chart_settings_time_scale() -> Id {
    ochart_ui::id("chart_settings.time_scale")
}

/// Price line (last-price line, tag and countdown) visibility toggle.
pub fn chart_settings_price_line() -> Id {
    ochart_ui::id("chart_settings.price_line")
}

/// Candle-close countdown toggle.
pub fn chart_settings_countdown() -> Id {
    ochart_ui::id("chart_settings.countdown")
}

/// Status line OHLC + change toggle.
pub fn chart_settings_status_ohlc() -> Id {
    ochart_ui::id("chart_settings.status_ohlc")
}

/// Watermark visibility toggle.
pub fn chart_settings_watermark_visible() -> Id {
    ochart_ui::id("chart_settings.watermark_visible")
}

/// Hex colour text input for a chart colour field key (for example `body_up`).
pub fn chart_color_input(key: &str) -> Id {
    ochart_ui::id(&format!("chart_settings.color.{key}"))
}

/// Colour swatch preview for a chart colour field key.
pub fn chart_color_swatch(key: &str) -> Id {
    ochart_ui::id(&format!("chart_settings.swatch.{key}"))
}

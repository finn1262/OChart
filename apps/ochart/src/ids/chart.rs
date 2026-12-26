//! Chart settings dialog, colour picker, toolbar entry, toggles and colour row widget ids.

use super::*;

/// Top toolbar button that opens the Chart settings dialog.
pub fn top_chart_settings() -> Id {
    ochart_ui::id("top.chart_settings")
}

/// Chart settings modal id.
pub fn dlg_chart_settings() -> Id {
    ochart_ui::id("dlg.chart_settings")
}

/// Colour picker modal id (shown above the Chart settings dialog).
pub fn dlg_chart_color_picker() -> Id {
    ochart_ui::id("dlg.chart_color_picker")
}

/// Button inside the Settings dialog that opens Chart settings.
pub fn settings_chart_settings() -> Id {
    ochart_ui::id("settings.chart_settings")
}

/// Left vertical tab list of the Chart settings dialog (Symbol, Status line, Scales and lines,
/// Canvas).
pub fn chart_settings_tabs() -> Id {
    ochart_ui::id("chart_settings.tabs")
}

/// Chart settings OK button (commits the preview and closes the dialog).
pub fn chart_settings_ok() -> Id {
    ochart_ui::id("chart_settings.ok")
}

/// Chart settings Cancel button (reverts to the snapshot taken on open and closes the dialog).
pub fn chart_settings_cancel() -> Id {
    ochart_ui::id("chart_settings.cancel")
}

/// Chart settings Reset defaults button (resets the live preview; Cancel still restores the
/// snapshot, OK commits the defaults).
pub fn chart_settings_reset() -> Id {
    ochart_ui::id("chart_settings.reset")
}

/// Background mode dropdown (Solid / Gradient) on the Canvas tab.
pub fn chart_settings_bg_mode() -> Id {
    ochart_ui::id("chart_settings.bg_mode")
}

/// Display timezone dropdown on the Status line tab (previewed live, committed by OK).
pub fn chart_settings_timezone() -> Id {
    ochart_ui::id("chart_settings.timezone")
}

/// Watermark text input on the Canvas tab.
pub fn chart_settings_watermark_text() -> Id {
    ochart_ui::id("chart_settings.watermark_text")
}

/// Grid visibility toggle on the Canvas tab.
pub fn chart_settings_grid() -> Id {
    ochart_ui::id("chart_settings.grid")
}

/// Crosshair visibility toggle on the Scales and lines tab.
pub fn chart_settings_crosshair() -> Id {
    ochart_ui::id("chart_settings.crosshair")
}

/// Price scale visibility toggle on the Scales and lines tab.
pub fn chart_settings_price_scale() -> Id {
    ochart_ui::id("chart_settings.price_scale")
}

/// Time scale visibility toggle on the Scales and lines tab.
pub fn chart_settings_time_scale() -> Id {
    ochart_ui::id("chart_settings.time_scale")
}

/// Price line (last-price line and tag) visibility toggle on the Scales and lines tab.
pub fn chart_settings_price_line() -> Id {
    ochart_ui::id("chart_settings.price_line")
}

/// Candle-close countdown toggle on the Scales and lines tab.
pub fn chart_settings_countdown() -> Id {
    ochart_ui::id("chart_settings.countdown")
}

/// Status line OHLC + change toggle on the Status line tab.
pub fn chart_settings_status_ohlc() -> Id {
    ochart_ui::id("chart_settings.status_ohlc")
}

/// Watermark visibility toggle on the Canvas tab.
pub fn chart_settings_watermark_visible() -> Id {
    ochart_ui::id("chart_settings.watermark_visible")
}

/// Bullish candle body visibility switch on the Symbol tab.
pub fn chart_settings_body_up() -> Id {
    ochart_ui::id("chart_settings.part.body_up")
}

/// Bearish candle body visibility switch on the Symbol tab.
pub fn chart_settings_body_down() -> Id {
    ochart_ui::id("chart_settings.part.body_down")
}

/// Bullish candle border visibility switch on the Symbol tab.
pub fn chart_settings_border_up() -> Id {
    ochart_ui::id("chart_settings.part.border_up")
}

/// Bearish candle border visibility switch on the Symbol tab.
pub fn chart_settings_border_down() -> Id {
    ochart_ui::id("chart_settings.part.border_down")
}

/// Bullish candle wick visibility switch on the Symbol tab.
pub fn chart_settings_wick_up() -> Id {
    ochart_ui::id("chart_settings.part.wick_up")
}

/// Bearish candle wick visibility switch on the Symbol tab.
pub fn chart_settings_wick_down() -> Id {
    ochart_ui::id("chart_settings.part.wick_down")
}

/// Clickable colour value button for a chart colour field key (for example `body_up`); opens
/// the colour picker for that field.
pub fn chart_color_button(key: &str) -> Id {
    ochart_ui::id(&format!("chart_settings.color.{key}"))
}

/// Colour swatch preview for a chart colour field key (painted beside the value button).
pub fn chart_color_swatch(key: &str) -> Id {
    ochart_ui::id(&format!("chart_settings.swatch.{key}"))
}

/// Row container id for a chart colour field key.
pub fn chart_color_row(key: &str) -> Id {
    ochart_ui::id(&format!("chart_settings.row.color.{key}"))
}

/// Preset colour swatch button `index` (0..24) inside the colour picker grid.
pub fn chart_picker_preset(index: usize) -> Id {
    ochart_ui::id(&format!("chart_picker.preset.{index}"))
}

/// Current colour preview swatch inside the colour picker.
pub fn chart_picker_preview() -> Id {
    ochart_ui::id("chart_picker.preview")
}

/// Hex colour text input inside the colour picker (`#RRGGBB` or `#RRGGBBAA`).
pub fn chart_picker_hex_input() -> Id {
    ochart_ui::id("chart_picker.hex")
}

/// Validation error label inside the colour picker (shown for invalid hex input).
pub fn chart_picker_error() -> Id {
    ochart_ui::id("chart_picker.error")
}

/// Opacity slider (0..100%) inside the colour picker.
pub fn chart_picker_opacity_slider() -> Id {
    ochart_ui::id("chart_picker.opacity")
}

/// Opacity numeric input (0..100%) inside the colour picker.
pub fn chart_picker_opacity_input() -> Id {
    ochart_ui::id("chart_picker.opacity_input")
}

/// "Use theme default" button inside the colour picker (clears the override).
pub fn chart_picker_default() -> Id {
    ochart_ui::id("chart_picker.default")
}

/// Colour picker Done button (closes the picker, returning to the Chart settings dialog).
pub fn chart_picker_done() -> Id {
    ochart_ui::id("chart_picker.done")
}

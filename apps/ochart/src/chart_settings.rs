//! Chart appearance settings and the Chart settings dialog model: tab pages, colour fields,
//! hex colour validation, preset palette, candle part visibility switches, theme resolution,
//! the live-preview dialog state with its revert snapshot, and the colour picker draft.
//!
//! Every colour override is optional: `None` means "use the active theme's default", so the
//! default `ChartSettings` reproduces the theme palette exactly. `apply_to_theme` layers all
//! overrides (including candle part visibility) onto a DPI-scaled [`ChartTheme`]; the app
//! re-resolves every pane's theme each frame from the effective settings (the open dialog's
//! live preview, otherwise the committed settings) so edits apply instantly without resetting
//! views, drawings or studies. Committed settings change only when the dialog is confirmed
//! with OK; Cancel/Esc and the dialog close button drop the preview and restore the snapshot.

use ochart_engine::{CandlePartVisibility, ChartTheme, sanitize_watermark_text};
use ochart_render::Color;

/// Default watermark text shown when the watermark is enabled without custom text.
pub const DEFAULT_WATERMARK_TEXT: &str = "OCHART";

/// Default watermark alpha applied to the theme's muted text colour when no colour is chosen.
pub const DEFAULT_WATERMARK_ALPHA: u8 = 0x59;

/// Preset colour swatches offered by the colour picker (6 x 4 grid).
///
/// The set includes the dark and light theme defaults for background, axis background, grid,
/// axis text, crosshair, neutral, bullish and bearish colours plus a few common accents; all
/// entries are distinct RGB values. Presets are applied opaque unless the picker's current
/// opacity is lower (presets keep the current opacity).
pub const PRESET_COLORS: [Color; 24] = [
    Color::rgb(0x0D, 0x11, 0x17),
    Color::rgb(0x13, 0x19, 0x20),
    Color::rgb(0x2C, 0x3B, 0x4C),
    Color::rgb(0x5F, 0x6F, 0x82),
    Color::rgb(0x8F, 0xA0, 0xB3),
    Color::rgb(0x95, 0xA4, 0xB6),
    Color::rgb(0xC6, 0xD0, 0xDB),
    Color::rgb(0xE8, 0xEE, 0xF5),
    Color::rgb(0xFF, 0xFF, 0xFF),
    Color::rgb(0x48, 0x58, 0x6B),
    Color::rgb(0x9A, 0xA7, 0xB8),
    Color::rgb(0x5A, 0x6A, 0x7E),
    Color::rgb(0x2F, 0xBF, 0x8F),
    Color::rgb(0x0B, 0x7C, 0x57),
    Color::rgb(0xF0, 0x61, 0x6D),
    Color::rgb(0xC4, 0x2B, 0x3A),
    Color::rgb(0x4E, 0xA8, 0xFF),
    Color::rgb(0x2B, 0xB3, 0xC7),
    Color::rgb(0x3F, 0xD0, 0xC9),
    Color::rgb(0xC7, 0x92, 0xEA),
    Color::rgb(0xF5, 0xA5, 0x24),
    Color::rgb(0xFF, 0xC8, 0x57),
    Color::rgb(0xFF, 0x7E, 0xB6),
    Color::rgb(0x00, 0x00, 0x00),
];

/// Plot background fill mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum BackgroundMode {
    /// One flat colour (`pane_background`).
    #[default]
    Solid,
    /// Top-to-bottom gradient painted as horizontal bands.
    Gradient,
}

impl BackgroundMode {
    /// All modes in dropdown order.
    pub const ALL: [Self; 2] = [Self::Solid, Self::Gradient];

    /// Human-readable label shown in the dialog dropdown.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Gradient => "Gradient",
        }
    }

    /// Stable identifier stored in the preferences sidecar.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Gradient => "gradient",
        }
    }

    /// Parses a stored identifier; unknown values return `None`.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.id() == id)
    }
}

/// Left tab pages of the Chart settings dialog, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ChartSettingsTab {
    /// Candle colours and candle part visibility switches.
    #[default]
    Symbol,
    /// Status-line OHLC toggle and display timezone.
    StatusLine,
    /// Scales, axis text, last-price line, countdown and crosshair.
    ScalesAndLines,
    /// Background, grid and watermark.
    Canvas,
}

impl ChartSettingsTab {
    /// All tabs in display order (top to bottom in the vertical tab list).
    pub const ALL: [Self; 4] = [
        Self::Symbol,
        Self::StatusLine,
        Self::ScalesAndLines,
        Self::Canvas,
    ];

    /// Human-readable tab label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Symbol => "Symbol",
            Self::StatusLine => "Status line",
            Self::ScalesAndLines => "Scales and lines",
            Self::Canvas => "Canvas",
        }
    }

    /// Position of this tab in [`ChartSettingsTab::ALL`].
    pub const fn index(self) -> usize {
        match self {
            Self::Symbol => 0,
            Self::StatusLine => 1,
            Self::ScalesAndLines => 2,
            Self::Canvas => 3,
        }
    }

    /// Tab for a zero-based index; out-of-range indices clamp to the last tab.
    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(Self::Canvas)
    }
}

/// Colour override fields edited through the colour picker of the Chart settings dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChartColorField {
    /// Bullish candle body fill.
    BodyUp,
    /// Bearish candle body fill.
    BodyDown,
    /// Bullish candle border.
    BorderUp,
    /// Bearish candle border.
    BorderDown,
    /// Bullish (upper) wick.
    WickUp,
    /// Bearish (lower) wick.
    WickDown,
    /// Solid plot background.
    Background,
    /// Gradient top colour.
    GradientTop,
    /// Gradient bottom colour.
    GradientBottom,
    /// Grid lines (horizontal and vertical).
    Grid,
    /// Crosshair lines.
    Crosshair,
    /// Price/time axis tick labels.
    AxisText,
    /// Last-price dashed line and tag fill.
    PriceLine,
    /// Watermark text.
    Watermark,
}

impl ChartColorField {
    /// All colour fields in canonical order.
    pub const ALL: [Self; 14] = [
        Self::BodyUp,
        Self::BodyDown,
        Self::BorderUp,
        Self::BorderDown,
        Self::WickUp,
        Self::WickDown,
        Self::Background,
        Self::GradientTop,
        Self::GradientBottom,
        Self::Grid,
        Self::Crosshair,
        Self::AxisText,
        Self::PriceLine,
        Self::Watermark,
    ];

    /// Stable field key used for widget ids and preference keys (`chart.<key>`).
    pub const fn key(self) -> &'static str {
        match self {
            Self::BodyUp => "body_up",
            Self::BodyDown => "body_down",
            Self::BorderUp => "border_up",
            Self::BorderDown => "border_down",
            Self::WickUp => "wick_up",
            Self::WickDown => "wick_down",
            Self::Background => "background",
            Self::GradientTop => "gradient_top",
            Self::GradientBottom => "gradient_bottom",
            Self::Grid => "grid",
            Self::Crosshair => "crosshair",
            Self::AxisText => "axis_text",
            Self::PriceLine => "price_line",
            Self::Watermark => "watermark",
        }
    }

    /// Human-readable label used for the dialog row and picker title.
    pub const fn label(self) -> &'static str {
        match self {
            Self::BodyUp => "Candle body up",
            Self::BodyDown => "Candle body down",
            Self::BorderUp => "Candle border up",
            Self::BorderDown => "Candle border down",
            Self::WickUp => "Candle wick up",
            Self::WickDown => "Candle wick down",
            Self::Background => "Background (solid)",
            Self::GradientTop => "Gradient top",
            Self::GradientBottom => "Gradient bottom",
            Self::Grid => "Grid colour",
            Self::Crosshair => "Crosshair colour",
            Self::AxisText => "Axis text colour",
            Self::PriceLine => "Price line colour",
            Self::Watermark => "Watermark colour",
        }
    }

    /// Position of this field in [`ChartColorField::ALL`].
    pub const fn index(self) -> usize {
        match self {
            Self::BodyUp => 0,
            Self::BodyDown => 1,
            Self::BorderUp => 2,
            Self::BorderDown => 3,
            Self::WickUp => 4,
            Self::WickDown => 5,
            Self::Background => 6,
            Self::GradientTop => 7,
            Self::GradientBottom => 8,
            Self::Grid => 9,
            Self::Crosshair => 10,
            Self::AxisText => 11,
            Self::PriceLine => 12,
            Self::Watermark => 13,
        }
    }

    /// Dialog tab that shows the row for this colour field.
    pub const fn tab(self) -> ChartSettingsTab {
        match self {
            Self::BodyUp
            | Self::BodyDown
            | Self::BorderUp
            | Self::BorderDown
            | Self::WickUp
            | Self::WickDown => ChartSettingsTab::Symbol,
            Self::Background
            | Self::GradientTop
            | Self::GradientBottom
            | Self::Grid
            | Self::Watermark => ChartSettingsTab::Canvas,
            Self::Crosshair | Self::AxisText | Self::PriceLine => ChartSettingsTab::ScalesAndLines,
        }
    }

    /// Looks up a field by its stable key.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.key() == key)
    }
}

/// Candle part visibility switches shown beside the candle colour rows on the Symbol tab.
///
/// Each switch corresponds to one of the six candle colour fields (up and down separately for
/// body, border and wick) and is stored as `chart.show_<key>` in the preferences sidecar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CandlePartToggle {
    /// Bullish body visibility.
    BodyUp,
    /// Bearish body visibility.
    BodyDown,
    /// Bullish border visibility.
    BorderUp,
    /// Bearish border visibility.
    BorderDown,
    /// Bullish wick visibility.
    WickUp,
    /// Bearish wick visibility.
    WickDown,
}

impl CandlePartToggle {
    /// All candle part switches in Symbol tab order.
    pub const ALL: [Self; 6] = [
        Self::BodyUp,
        Self::BodyDown,
        Self::BorderUp,
        Self::BorderDown,
        Self::WickUp,
        Self::WickDown,
    ];

    /// Stable key shared with the matching colour field (`body_up`, `wick_down`, ...).
    pub const fn key(self) -> &'static str {
        match self {
            Self::BodyUp => "body_up",
            Self::BodyDown => "body_down",
            Self::BorderUp => "border_up",
            Self::BorderDown => "border_down",
            Self::WickUp => "wick_up",
            Self::WickDown => "wick_down",
        }
    }

    /// Colour field rendered on the same row.
    pub const fn field(self) -> ChartColorField {
        match self {
            Self::BodyUp => ChartColorField::BodyUp,
            Self::BodyDown => ChartColorField::BodyDown,
            Self::BorderUp => ChartColorField::BorderUp,
            Self::BorderDown => ChartColorField::BorderDown,
            Self::WickUp => ChartColorField::WickUp,
            Self::WickDown => ChartColorField::WickDown,
        }
    }

    /// Human-readable label (same as the colour field label).
    pub const fn label(self) -> &'static str {
        self.field().label()
    }

    /// Current visibility in `settings`.
    pub fn get(self, settings: &ChartSettings) -> bool {
        match self {
            Self::BodyUp => settings.show_body_up,
            Self::BodyDown => settings.show_body_down,
            Self::BorderUp => settings.show_border_up,
            Self::BorderDown => settings.show_border_down,
            Self::WickUp => settings.show_wick_up,
            Self::WickDown => settings.show_wick_down,
        }
    }

    /// Sets the visibility in `settings`.
    pub fn set(self, settings: &mut ChartSettings, visible: bool) {
        match self {
            Self::BodyUp => settings.show_body_up = visible,
            Self::BodyDown => settings.show_body_down = visible,
            Self::BorderUp => settings.show_border_up = visible,
            Self::BorderDown => settings.show_border_down = visible,
            Self::WickUp => settings.show_wick_up = visible,
            Self::WickDown => settings.show_wick_down = visible,
        }
    }

    /// Looks up a switch by its stable key.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|toggle| toggle.key() == key)
    }
}

/// Parses a hex colour: `#RRGGBB` (opaque) or `#RRGGBBAA` (with alpha), case-insensitive and
/// surrounding whitespace ignored. Returns a user-facing message starting with
/// `Invalid colour` when the input is rejected; never panics on arbitrary text.
pub fn parse_hex_color(input: &str) -> Result<Color, String> {
    let trimmed = input.trim();
    let Some(hex) = trimmed.strip_prefix('#') else {
        return Err(String::from(
            "Invalid colour: start with '#' followed by 6 or 8 hex digits (for example #2FBF8F).",
        ));
    };
    if hex.len() != 6 && hex.len() != 8 {
        return Err(String::from(
            "Invalid colour: use #RRGGBB or #RRGGBBAA (6 or 8 hex digits).",
        ));
    }
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(String::from(
            "Invalid colour: only hex digits 0-9 and A-F are allowed.",
        ));
    }
    let channel =
        |start: usize| -> u8 { u8::from_str_radix(&hex[start..start + 2], 16).unwrap_or(0) };
    let alpha = if hex.len() == 8 { channel(6) } else { 0xFF };
    Ok(Color::rgba(channel(0), channel(2), channel(4), alpha))
}

/// Formats a colour as `#RRGGBB` (opaque) or `#RRGGBBAA` (when alpha is not opaque), uppercase.
pub fn format_hex_color(color: Color) -> String {
    if color.a == 0xFF {
        format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b)
    } else {
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            color.r, color.g, color.b, color.a
        )
    }
}

/// Converts an 8-bit alpha channel to a whole opacity percentage (0..=100).
pub fn opacity_percent(alpha: u8) -> f32 {
    ((f32::from(alpha) * 100.0) / 255.0)
        .round()
        .clamp(0.0, 100.0)
}

/// Converts an opacity percentage (clamped to 0..=100) to an 8-bit alpha channel; non-finite
/// input becomes opaque.
pub fn alpha_from_percent(percent: f32) -> u8 {
    if !percent.is_finite() {
        return 0xFF;
    }
    ((percent.clamp(0.0, 100.0) * 255.0) / 100.0).round() as u8
}

/// Truncates and sanitizes watermark text to at most [`WATERMARK_MAX_CHARS`] characters.
pub fn clean_watermark_text(text: &str) -> String {
    sanitize_watermark_text(text)
}

/// Chart appearance settings. Defaults keep the active theme look exactly (no colour overrides,
/// every candle part visible, solid background, grid and crosshair visible, countdown and
/// status OHLC on, watermark off) with only the intended layout and status-line additions.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartSettings {
    /// Bullish candle body fill (`None` = theme default, hollow for the dark/light themes).
    pub candle_body_up: Option<Color>,
    /// Bearish candle body fill.
    pub candle_body_down: Option<Color>,
    /// Bullish candle border colour.
    pub candle_border_up: Option<Color>,
    /// Bearish candle border colour.
    pub candle_border_down: Option<Color>,
    /// Bullish (upper) wick colour.
    pub wick_up: Option<Color>,
    /// Bearish (lower) wick colour.
    pub wick_down: Option<Color>,
    /// Whether bullish candle bodies (fill and outline) are drawn.
    pub show_body_up: bool,
    /// Whether bearish candle bodies (fill and outline) are drawn.
    pub show_body_down: bool,
    /// Whether bullish candle body outlines are drawn.
    pub show_border_up: bool,
    /// Whether bearish candle body outlines are drawn.
    pub show_border_down: bool,
    /// Whether bullish wicks are drawn.
    pub show_wick_up: bool,
    /// Whether bearish wicks are drawn.
    pub show_wick_down: bool,
    /// Solid or gradient plot background.
    pub background_mode: BackgroundMode,
    /// Solid background colour override.
    pub background: Option<Color>,
    /// Gradient top colour override.
    pub gradient_top: Option<Color>,
    /// Gradient bottom colour override.
    pub gradient_bottom: Option<Color>,
    /// Whether the price/time grid is drawn.
    pub show_grid: bool,
    /// Single grid colour override (horizontal and vertical lines).
    pub grid_color: Option<Color>,
    /// Whether the crosshair and its axis tags are drawn.
    pub show_crosshair: bool,
    /// Crosshair line colour override.
    pub crosshair_color: Option<Color>,
    /// Whether the right price axis column is shown.
    pub show_price_scale: bool,
    /// Whether the bottom time axis strip is shown.
    pub show_time_scale: bool,
    /// Axis tick label colour override.
    pub axis_text_color: Option<Color>,
    /// Whether the last-price line and tag are shown.
    pub show_price_line: bool,
    /// Last-price line and tag fill colour override.
    pub price_line_color: Option<Color>,
    /// Whether the candle-close countdown is shown beneath the last-price label.
    pub show_countdown: bool,
    /// Whether the bottom status line shows the active bar's OHLC and change.
    pub show_status_ohlc: bool,
    /// Whether the plot watermark is shown.
    pub show_watermark: bool,
    /// Watermark text (sanitized single line, at most [`WATERMARK_MAX_CHARS`] characters).
    pub watermark_text: String,
    /// Watermark colour override.
    pub watermark_color: Option<Color>,
}

impl Default for ChartSettings {
    fn default() -> Self {
        Self {
            candle_body_up: None,
            candle_body_down: None,
            candle_border_up: None,
            candle_border_down: None,
            wick_up: None,
            wick_down: None,
            show_body_up: true,
            show_body_down: true,
            show_border_up: true,
            show_border_down: true,
            show_wick_up: true,
            show_wick_down: true,
            background_mode: BackgroundMode::Solid,
            background: None,
            gradient_top: None,
            gradient_bottom: None,
            show_grid: true,
            grid_color: None,
            show_crosshair: true,
            crosshair_color: None,
            show_price_scale: true,
            show_time_scale: true,
            axis_text_color: None,
            show_price_line: true,
            price_line_color: None,
            show_countdown: true,
            show_status_ohlc: true,
            show_watermark: false,
            watermark_text: String::from(DEFAULT_WATERMARK_TEXT),
            watermark_color: None,
        }
    }
}

impl ChartSettings {
    /// Returns the override for `field` (`None` = theme default).
    pub fn color(&self, field: ChartColorField) -> Option<Color> {
        match field {
            ChartColorField::BodyUp => self.candle_body_up,
            ChartColorField::BodyDown => self.candle_body_down,
            ChartColorField::BorderUp => self.candle_border_up,
            ChartColorField::BorderDown => self.candle_border_down,
            ChartColorField::WickUp => self.wick_up,
            ChartColorField::WickDown => self.wick_down,
            ChartColorField::Background => self.background,
            ChartColorField::GradientTop => self.gradient_top,
            ChartColorField::GradientBottom => self.gradient_bottom,
            ChartColorField::Grid => self.grid_color,
            ChartColorField::Crosshair => self.crosshair_color,
            ChartColorField::AxisText => self.axis_text_color,
            ChartColorField::PriceLine => self.price_line_color,
            ChartColorField::Watermark => self.watermark_color,
        }
    }

    /// Replaces the override for `field`.
    pub fn set_color(&mut self, field: ChartColorField, color: Option<Color>) {
        match field {
            ChartColorField::BodyUp => self.candle_body_up = color,
            ChartColorField::BodyDown => self.candle_body_down = color,
            ChartColorField::BorderUp => self.candle_border_up = color,
            ChartColorField::BorderDown => self.candle_border_down = color,
            ChartColorField::WickUp => self.wick_up = color,
            ChartColorField::WickDown => self.wick_down = color,
            ChartColorField::Background => self.background = color,
            ChartColorField::GradientTop => self.gradient_top = color,
            ChartColorField::GradientBottom => self.gradient_bottom = color,
            ChartColorField::Grid => self.grid_color = color,
            ChartColorField::Crosshair => self.crosshair_color = color,
            ChartColorField::AxisText => self.axis_text_color = color,
            ChartColorField::PriceLine => self.price_line_color = color,
            ChartColorField::Watermark => self.watermark_color = color,
        }
    }

    /// Normalizes fields that accept free text (watermark) before storing.
    pub fn sanitized(mut self) -> Self {
        self.watermark_text = clean_watermark_text(&self.watermark_text);
        if self.watermark_text.is_empty() {
            self.watermark_text = String::from(DEFAULT_WATERMARK_TEXT);
        }
        self
    }

    /// Applies every override onto a DPI-scaled base `theme` (built from the active theme kind).
    /// Never touches `selection` (active-pane outline), which the caller controls.
    pub fn apply_to_theme(&self, theme: &mut ChartTheme) {
        if let Some(color) = self.candle_body_up {
            theme.candle_body_up = color;
        }
        if let Some(color) = self.candle_body_down {
            theme.candle_body_down = color;
        }
        if let Some(color) = self.candle_border_up {
            theme.candle_border_up = color;
        }
        if let Some(color) = self.candle_border_down {
            theme.candle_border_down = color;
        }
        if let Some(color) = self.wick_up {
            theme.wick_up = color;
        }
        if let Some(color) = self.wick_down {
            theme.wick_down = color;
        }
        theme.candle_parts = CandlePartVisibility {
            body_up: self.show_body_up,
            body_down: self.show_body_down,
            border_up: self.show_border_up,
            border_down: self.show_border_down,
            wick_up: self.show_wick_up,
            wick_down: self.show_wick_down,
        };
        match self.background_mode {
            BackgroundMode::Solid => {
                if let Some(color) = self.background {
                    theme.background = color;
                    theme.pane_background = color;
                }
                theme.pane_gradient = None;
            }
            BackgroundMode::Gradient => {
                let top = self
                    .gradient_top
                    .or(self.background)
                    .unwrap_or(theme.pane_background);
                let bottom = self.gradient_bottom.unwrap_or(if theme.high_contrast {
                    top
                } else {
                    theme.axis_background
                });
                theme.background = top;
                theme.pane_background = top;
                theme.pane_gradient = Some((top, bottom));
            }
        }
        theme.show_grid = self.show_grid;
        if let Some(color) = self.grid_color {
            theme.grid_color = Some(color);
        }
        theme.show_crosshair = self.show_crosshair;
        if let Some(color) = self.crosshair_color {
            theme.crosshair = color;
        }
        theme.show_price_axis = self.show_price_scale;
        theme.show_time_axis = self.show_time_scale;
        if let Some(color) = self.axis_text_color {
            theme.axis_text_color = Some(color);
        }
        theme.show_price_line = self.show_price_line;
        if let Some(color) = self.price_line_color {
            theme.price_line_color = Some(color);
        }
    }

    /// Resolved top plot background colour (override or theme default).
    pub fn resolved_background_top(&self, base: &ChartTheme) -> Color {
        match self.background_mode {
            BackgroundMode::Solid => self.background.unwrap_or(base.pane_background),
            BackgroundMode::Gradient => self
                .gradient_top
                .or(self.background)
                .unwrap_or(base.pane_background),
        }
    }

    /// Resolved gradient bottom colour (override or theme default).
    pub fn resolved_gradient_bottom(&self, base: &ChartTheme) -> Color {
        let top = self.resolved_background_top(base);
        self.gradient_bottom.unwrap_or(if base.high_contrast {
            top
        } else {
            base.axis_background
        })
    }

    /// Resolved watermark colour (override or muted theme text at
    /// [`DEFAULT_WATERMARK_ALPHA`]).
    pub fn resolved_watermark_color(&self, base: &ChartTheme) -> Color {
        self.watermark_color
            .unwrap_or_else(|| base.text_muted.with_alpha(DEFAULT_WATERMARK_ALPHA))
    }

    /// Resolved colour shown in the dialog colour row and picker for `field` under the active
    /// base `theme`.
    pub fn resolved_color(&self, field: ChartColorField, base: &ChartTheme) -> Color {
        match field {
            ChartColorField::BodyUp => self
                .candle_body_up
                .unwrap_or_else(|| self.resolved_background_top(base)),
            ChartColorField::BodyDown => self.candle_body_down.unwrap_or(base.candle_body_down),
            ChartColorField::BorderUp => self.candle_border_up.unwrap_or(base.candle_border_up),
            ChartColorField::BorderDown => {
                self.candle_border_down.unwrap_or(base.candle_border_down)
            }
            ChartColorField::WickUp => self.wick_up.unwrap_or(base.wick_up),
            ChartColorField::WickDown => self.wick_down.unwrap_or(base.wick_down),
            ChartColorField::Background => self.background.unwrap_or(base.pane_background),
            ChartColorField::GradientTop => self
                .gradient_top
                .or(self.background)
                .unwrap_or(base.pane_background),
            ChartColorField::GradientBottom => self.resolved_gradient_bottom(base),
            ChartColorField::Grid => self.grid_color.unwrap_or(base.grid_major),
            ChartColorField::Crosshair => self.crosshair_color.unwrap_or(base.crosshair),
            ChartColorField::AxisText => self.axis_text_color.unwrap_or(base.axis_text),
            ChartColorField::PriceLine => self.price_line_color.unwrap_or(base.bullish),
            ChartColorField::Watermark => self.resolved_watermark_color(base),
        }
    }
}

/// Draft state of the open colour picker for one chart colour field.
///
/// Opening snapshots the field's current resolved colour (its own override, otherwise the
/// effective unset colour of the current settings: the active theme default, or for fields that
/// derive from other settings - `Candle body up` from the current background/gradient top and
/// `Gradient top` from the current background - the colour the dialog row shows with the field
/// cleared). Presets, valid hex input and opacity edits write the preview settings immediately
/// (an explicit override); invalid hex input records a visible error and leaves the previous
/// preview colour untouched. "Use theme default" clears the override (`None`) so the field
/// follows that effective unset colour again.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorPickerState {
    field: ChartColorField,
    theme_default: Color,
    hex_draft: String,
    error: Option<String>,
    opacity: f32,
    using_default: bool,
}

impl ColorPickerState {
    /// Opens the picker for `field` from the current `settings` and `base_theme`.
    ///
    /// The unset colour is resolved from the current settings with the field's own override
    /// cleared, so it always equals what the dialog row displays when the field is unset
    /// (for example `Candle body up` follows a custom `Background (solid)` colour).
    pub fn open(field: ChartColorField, settings: &ChartSettings, base_theme: &ChartTheme) -> Self {
        let mut probe = settings.clone();
        probe.set_color(field, None);
        let theme_default = probe.resolved_color(field, base_theme);
        let current = settings.color(field).unwrap_or(theme_default);
        Self {
            field,
            theme_default,
            hex_draft: format_hex_color(current),
            error: None,
            opacity: opacity_percent(current.a),
            using_default: settings.color(field).is_none(),
        }
    }

    /// Colour field edited by this picker.
    pub fn field(&self) -> ChartColorField {
        self.field
    }

    /// Effective unset colour for the field under the settings the picker was opened from
    /// (the field's own override cleared; used by "Use theme default").
    pub fn theme_default(&self) -> Color {
        self.theme_default
    }

    /// Current hex text in the picker input (raw while typing).
    pub fn hex_draft(&self) -> &str {
        &self.hex_draft
    }

    /// Current hex validation error, when the draft is invalid.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Current opacity percentage (whole number 0..=100).
    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    /// True when the field has no override and follows the theme default.
    pub fn using_default(&self) -> bool {
        self.using_default
    }

    /// Colour currently previewed in `settings` for this field.
    pub fn current(&self, settings: &ChartSettings) -> Color {
        settings.color(self.field).unwrap_or(self.theme_default)
    }

    /// Index of the preset swatch that matches the current RGB (alpha ignored), if any.
    pub fn selected_preset(&self, settings: &ChartSettings) -> Option<usize> {
        let current = self.current(settings);
        PRESET_COLORS.iter().position(|preset| {
            preset.r == current.r && preset.g == current.g && preset.b == current.b
        })
    }

    /// Applies a hex input edit to the preview `settings`.
    ///
    /// A valid `#RRGGBB` / `#RRGGBBAA` value sets the override and syncs the opacity; anything
    /// else records a visible error and leaves `settings` unchanged. Returns `Ok(true)` when
    /// the override changed, `Ok(false)` when it was already that colour and `Err(message)`
    /// for invalid input.
    pub fn apply_hex(&mut self, text: &str, settings: &mut ChartSettings) -> Result<bool, String> {
        self.hex_draft = text.to_owned();
        match parse_hex_color(text) {
            Ok(color) => {
                self.error = None;
                let changed = settings.color(self.field) != Some(color);
                settings.set_color(self.field, Some(color));
                self.opacity = opacity_percent(color.a);
                self.using_default = false;
                Ok(changed)
            }
            Err(message) => {
                self.error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Sets the opacity percentage (0..=100), keeping the current RGB and storing an explicit
    /// override with the resulting alpha. Refreshes the hex draft and clears any hex error.
    pub fn set_opacity(&mut self, percent: f32, settings: &mut ChartSettings) {
        let percent = if percent.is_finite() {
            percent.round().clamp(0.0, 100.0)
        } else {
            100.0
        };
        self.opacity = percent;
        let base = self.current(settings);
        let next = Color::rgba(base.r, base.g, base.b, alpha_from_percent(percent));
        settings.set_color(self.field, Some(next));
        self.using_default = false;
        self.hex_draft = format_hex_color(next);
        self.error = None;
    }

    /// Applies an opaque preset RGB while keeping the current opacity, storing an override.
    pub fn apply_preset(&mut self, preset: Color, settings: &mut ChartSettings) {
        let next = Color::rgba(
            preset.r,
            preset.g,
            preset.b,
            alpha_from_percent(self.opacity),
        );
        settings.set_color(self.field, Some(next));
        self.using_default = false;
        self.hex_draft = format_hex_color(next);
        self.error = None;
    }

    /// Clears the field override so it follows the active theme default again; the picker then
    /// shows the theme default colour and opacity.
    pub fn use_theme_default(&mut self, settings: &mut ChartSettings) {
        settings.set_color(self.field, None);
        self.using_default = true;
        self.hex_draft = format_hex_color(self.theme_default);
        self.opacity = opacity_percent(self.theme_default.a);
        self.error = None;
    }
}

/// Draft and live-preview state of the open Chart settings dialog.
///
/// `baseline_chart` / `baseline_timezone` are the committed values snapshotted when the dialog
/// opened; `preview` / `preview_timezone` are what every pane and the status strip render while
/// the dialog is open. OK commits the preview, Cancel/Esc/X and Reset roll back or reset it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartDialogState {
    /// Active left-tab page.
    pub tab: ChartSettingsTab,
    /// Live previewed chart settings.
    pub preview: ChartSettings,
    /// Live previewed display timezone (IANA name; previewed on the time axis and status line).
    pub preview_timezone: String,
    /// Committed chart settings snapshotted on open (Cancel/Esc restores them).
    pub baseline_chart: ChartSettings,
    /// Committed display timezone snapshotted on open.
    pub baseline_timezone: String,
    /// Open colour picker, when one is shown above the dialog.
    pub picker: Option<ColorPickerState>,
}

impl ChartDialogState {
    /// True when the preview differs from the snapshot taken on open.
    pub fn is_modified(&self) -> bool {
        self.preview != self.baseline_chart || self.preview_timezone != self.baseline_timezone
    }
}

/// Raw draft text of free-text chart settings fields (watermark) while the dialog is open.
///
/// The watermark draft keeps the raw text while typing; the preview setting stores the
/// sanitized, capped text. Empty or whitespace-only drafts keep the last non-empty watermark so
/// a visible watermark never disappears while editing and reloads identically from the sidecar.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartSettingsForm {
    watermark_draft: String,
}

impl Default for ChartSettingsForm {
    fn default() -> Self {
        Self {
            watermark_draft: String::from(DEFAULT_WATERMARK_TEXT),
        }
    }
}

impl ChartSettingsForm {
    /// Creates a form with the default watermark draft.
    pub fn new() -> Self {
        Self::default()
    }

    /// Resets the watermark draft from `settings` (called when the dialog opens and on Reset).
    pub fn sync_from(&mut self, settings: &ChartSettings) {
        self.watermark_draft = settings.watermark_text.clone();
    }

    /// Current raw text for the watermark input while typing.
    pub fn watermark_draft(&self) -> &str {
        &self.watermark_draft
    }

    /// Applies a watermark text edit: the draft keeps raw text, the setting stores the
    /// sanitized single-line value capped at [`WATERMARK_MAX_CHARS`] characters. Empty or
    /// whitespace-only drafts keep the last non-empty setting.
    pub fn apply_watermark_text(&mut self, text: &str, settings: &mut ChartSettings) -> bool {
        self.watermark_draft = text.to_owned();
        let cleaned = clean_watermark_text(text);
        if cleaned.is_empty() || cleaned == settings.watermark_text {
            return false;
        }
        settings.watermark_text = cleaned;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_engine::WATERMARK_MAX_CHARS;

    #[test]
    fn hex_colours_parse_format_and_reject_invalid_input() {
        assert_eq!(parse_hex_color("#2FBF8F"), Ok(Color::rgb(0x2F, 0xBF, 0x8F)));
        assert_eq!(
            parse_hex_color("  #0d1117  "),
            Ok(Color::rgb(0x0D, 0x11, 0x17))
        );
        assert_eq!(
            parse_hex_color("#2FBF8F80"),
            Ok(Color::rgba(0x2F, 0xBF, 0x8F, 0x80))
        );
        assert_eq!(format_hex_color(Color::rgb(0x2F, 0xBF, 0x8F)), "#2FBF8F");
        assert_eq!(
            format_hex_color(Color::rgba(0x2F, 0xBF, 0x8F, 0x80)),
            "#2FBF8F80"
        );
        for (input, needle) in [
            ("", "#"),
            ("2FBF8F", "'#'"),
            ("#12345", "#RRGGBB"),
            ("#1234567", "#RRGGBB"),
            ("#123456789", "#RRGGBB"),
            ("#GGGGGG", "hex digits"),
            ("#12 456", "hex digits"),
            ("#+1+2+3", "hex digits"),
            ("#-1-2-3", "hex digits"),
            ("re d", "'#'"),
            ("#éééééé", "hex digits"),
        ] {
            let error = parse_hex_color(input).expect_err("invalid colour");
            assert!(error.starts_with("Invalid colour"), "{input:?}: {error}");
            assert!(error.contains(needle), "{input:?}: {error}");
        }
        assert_eq!(opacity_percent(0xFF), 100.0);
        assert_eq!(opacity_percent(0x00), 0.0);
        assert_eq!(opacity_percent(0x80), 50.0);
        assert_eq!(alpha_from_percent(100.0), 0xFF);
        assert_eq!(alpha_from_percent(50.0), 0x80);
        assert_eq!(alpha_from_percent(-5.0), 0x00);
        assert_eq!(alpha_from_percent(250.0), 0xFF);
        assert_eq!(alpha_from_percent(f32::NAN), 0xFF);
    }

    #[test]
    fn presets_are_distinct_and_include_theme_defaults() {
        let mut seen: Vec<(u8, u8, u8)> = Vec::new();
        for preset in PRESET_COLORS {
            assert_eq!(preset.a, 0xFF, "presets are opaque RGB seeds");
            let rgb = (preset.r, preset.g, preset.b);
            assert!(!seen.contains(&rgb), "duplicate preset {rgb:?}");
            seen.push(rgb);
        }
        for kind in [
            ochart_engine::ThemeKind::Dark,
            ochart_engine::ThemeKind::Light,
        ] {
            let theme = kind.theme();
            for color in [
                theme.background,
                theme.pane_background,
                theme.axis_background,
                theme.grid_major,
                theme.axis_text,
                theme.crosshair,
                theme.bullish,
                theme.bearish,
                theme.neutral,
            ] {
                assert!(
                    PRESET_COLORS.iter().any(|preset| preset.r == color.r
                        && preset.g == color.g
                        && preset.b == color.b),
                    "{kind:?} default {color:?} is not offered as a preset"
                );
            }
        }
    }

    #[test]
    fn tabs_and_candle_part_toggles_cover_every_field() {
        assert_eq!(
            ChartSettingsTab::ALL.map(ChartSettingsTab::label),
            ["Symbol", "Status line", "Scales and lines", "Canvas"]
        );
        assert_eq!(ChartSettingsTab::default(), ChartSettingsTab::Symbol);
        for (index, tab) in ChartSettingsTab::ALL.into_iter().enumerate() {
            assert_eq!(tab.index(), index);
            assert_eq!(ChartSettingsTab::from_index(index), tab);
        }
        assert_eq!(ChartSettingsTab::from_index(99), ChartSettingsTab::Canvas);
        // Every colour field is shown on exactly one tab; the Symbol tab holds the six candle
        // colours paired with the six candle part switches.
        for field in ChartColorField::ALL {
            assert!(ChartSettingsTab::ALL.contains(&field.tab()));
        }
        for toggle in CandlePartToggle::ALL {
            assert_eq!(toggle.field().tab(), ChartSettingsTab::Symbol);
            assert_eq!(CandlePartToggle::from_key(toggle.key()), Some(toggle));
            assert_eq!(toggle.label(), toggle.field().label());
            let mut settings = ChartSettings::default();
            assert!(toggle.get(&settings), "{toggle:?} defaults on");
            toggle.set(&mut settings, false);
            assert!(!toggle.get(&settings));
        }
        assert_eq!(CandlePartToggle::from_key("nope"), None);
        assert!(ChartColorField::WickUp.label().contains("wick up"));
        assert!(ChartColorField::WickDown.label().contains("wick down"));
    }

    #[test]
    fn defaults_leave_the_theme_untouched() {
        let settings = ChartSettings::default();
        for kind in ochart_engine::ThemeKind::ALL {
            let base = kind.theme();
            let mut themed = base.clone();
            settings.apply_to_theme(&mut themed);
            assert_eq!(themed, base, "{kind:?} default look must be unchanged");
        }
        for field in ChartColorField::ALL {
            assert_eq!(settings.color(field), None);
        }
        for toggle in CandlePartToggle::ALL {
            assert!(toggle.get(&settings), "{toggle:?} default visible");
        }
        assert!(settings.show_grid);
        assert!(settings.show_crosshair);
        assert!(settings.show_price_scale);
        assert!(settings.show_time_scale);
        assert!(settings.show_price_line);
        assert!(settings.show_countdown);
        assert!(settings.show_status_ohlc);
        assert!(!settings.show_watermark);
        assert_eq!(settings.background_mode, BackgroundMode::Solid);
        assert_eq!(settings.watermark_text, "OCHART");
        assert_eq!(
            settings.resolved_watermark_color(&ChartTheme::dark()).a,
            0x59
        );
    }

    #[test]
    fn overrides_apply_to_theme_and_gradient_uses_resolved_colours() {
        let settings = ChartSettings {
            candle_body_up: Some(Color::rgb(0x10, 0x20, 0x30)),
            candle_body_down: Some(Color::rgb(0x40, 0x50, 0x60)),
            candle_border_up: Some(Color::rgb(0x70, 0x80, 0x90)),
            candle_border_down: Some(Color::rgb(0xA0, 0xB0, 0xC0)),
            wick_up: Some(Color::rgb(0xD0, 0xE0, 0xF0)),
            wick_down: Some(Color::rgb(0x01, 0x02, 0x03)),
            show_body_up: false,
            show_border_down: false,
            show_wick_up: false,
            background_mode: BackgroundMode::Gradient,
            gradient_top: Some(Color::rgb(0x11, 0x22, 0x33)),
            gradient_bottom: Some(Color::rgb(0x44, 0x55, 0x66)),
            show_grid: false,
            grid_color: Some(Color::rgb(0x12, 0x34, 0x56)),
            show_crosshair: false,
            crosshair_color: Some(Color::rgb(0x65, 0x43, 0x21)),
            show_price_scale: false,
            show_time_scale: false,
            axis_text_color: Some(Color::rgb(0xAA, 0xBB, 0xCC)),
            show_price_line: false,
            price_line_color: Some(Color::rgb(0xFF, 0xC8, 0x57)),
            ..ChartSettings::default()
        };
        let mut theme = ChartTheme::dark();
        settings.apply_to_theme(&mut theme);
        assert_eq!(theme.candle_body_up, Color::rgb(0x10, 0x20, 0x30));
        assert_eq!(theme.candle_body_down, Color::rgb(0x40, 0x50, 0x60));
        assert_eq!(theme.candle_border_up, Color::rgb(0x70, 0x80, 0x90));
        assert_eq!(theme.candle_border_down, Color::rgb(0xA0, 0xB0, 0xC0));
        assert_eq!(theme.wick_up, Color::rgb(0xD0, 0xE0, 0xF0));
        assert_eq!(theme.wick_down, Color::rgb(0x01, 0x02, 0x03));
        assert_eq!(
            theme.candle_parts,
            CandlePartVisibility {
                body_up: false,
                body_down: true,
                border_up: true,
                border_down: false,
                wick_up: false,
                wick_down: true,
            }
        );
        assert_eq!(
            theme.pane_gradient,
            Some((Color::rgb(0x11, 0x22, 0x33), Color::rgb(0x44, 0x55, 0x66)))
        );
        assert_eq!(theme.pane_background, Color::rgb(0x11, 0x22, 0x33));
        assert_eq!(theme.background, Color::rgb(0x11, 0x22, 0x33));
        assert!(!theme.show_grid);
        assert_eq!(theme.grid_color, Some(Color::rgb(0x12, 0x34, 0x56)));
        assert!(!theme.show_crosshair);
        assert_eq!(theme.crosshair, Color::rgb(0x65, 0x43, 0x21));
        assert!(!theme.show_price_axis);
        assert!(!theme.show_time_axis);
        assert_eq!(theme.axis_text_color(), Color::rgb(0xAA, 0xBB, 0xCC));
        assert!(!theme.show_price_line);
        assert_eq!(theme.price_line_color, Some(Color::rgb(0xFF, 0xC8, 0x57)));

        // Every candle part switch maps onto the matching ChartTheme visibility flag.
        for toggle in CandlePartToggle::ALL {
            let mut settings = ChartSettings::default();
            toggle.set(&mut settings, false);
            let mut theme = ChartTheme::dark();
            settings.apply_to_theme(&mut theme);
            let parts = theme.candle_parts;
            match toggle {
                CandlePartToggle::BodyUp => assert!(!parts.body_up),
                CandlePartToggle::BodyDown => assert!(!parts.body_down),
                CandlePartToggle::BorderUp => assert!(!parts.border_up),
                CandlePartToggle::BorderDown => assert!(!parts.border_down),
                CandlePartToggle::WickUp => assert!(!parts.wick_up),
                CandlePartToggle::WickDown => assert!(!parts.wick_down),
            }
        }

        // Gradient without explicit colours falls back to the theme pane/axis backgrounds, and
        // a solid override in gradient mode becomes the top colour.
        let settings = ChartSettings {
            background_mode: BackgroundMode::Gradient,
            ..ChartSettings::default()
        };
        let mut theme = ChartTheme::dark();
        settings.apply_to_theme(&mut theme);
        assert_eq!(
            theme.pane_gradient,
            Some((
                ChartTheme::dark().pane_background,
                ChartTheme::dark().axis_background
            ))
        );
        let settings = ChartSettings {
            background_mode: BackgroundMode::Gradient,
            background: Some(Color::rgb(0x01, 0x01, 0x01)),
            ..ChartSettings::default()
        };
        let mut theme = ChartTheme::dark();
        settings.apply_to_theme(&mut theme);
        assert_eq!(
            theme.pane_gradient,
            Some((
                Color::rgb(0x01, 0x01, 0x01),
                ChartTheme::dark().axis_background
            ))
        );
        // Solid mode ignores gradient colours and clears any gradient.
        let settings = ChartSettings {
            background: Some(Color::rgb(0x09, 0x08, 0x07)),
            gradient_top: Some(Color::rgb(0xAA, 0xAA, 0xAA)),
            gradient_bottom: Some(Color::rgb(0xBB, 0xBB, 0xBB)),
            ..ChartSettings::default()
        };
        let mut theme = ChartTheme::dark();
        settings.apply_to_theme(&mut theme);
        assert_eq!(theme.pane_background, Color::rgb(0x09, 0x08, 0x07));
        assert_eq!(theme.background, Color::rgb(0x09, 0x08, 0x07));
        assert_eq!(theme.pane_gradient, None);
    }

    #[test]
    fn resolved_colors_track_overrides_and_theme_defaults() {
        let base = ChartTheme::light();
        let mut settings = ChartSettings::default();
        for field in ChartColorField::ALL {
            let resolved = settings.resolved_color(field, &base);
            match field {
                ChartColorField::BodyUp => {
                    assert_eq!(resolved.a, 255, "hollow body shows background")
                }
                ChartColorField::Watermark => assert_eq!(resolved.a, DEFAULT_WATERMARK_ALPHA),
                _ => assert_eq!(resolved.a, 255, "{field:?}"),
            }
        }
        assert_eq!(
            settings.resolved_color(ChartColorField::Background, &base),
            base.pane_background
        );
        assert_eq!(
            settings.resolved_color(ChartColorField::BodyUp, &base),
            base.pane_background
        );
        assert_eq!(
            settings.resolved_color(ChartColorField::BorderUp, &base),
            base.bullish
        );
        settings.background = Some(Color::rgb(0x10, 0x20, 0x30));
        settings.background_mode = BackgroundMode::Gradient;
        settings.gradient_bottom = Some(Color::rgb(0x40, 0x50, 0x60));
        settings.candle_body_up = Some(Color::rgba(0x01, 0x02, 0x03, 0x80));
        assert_eq!(
            settings.resolved_color(ChartColorField::BodyUp, &base),
            Color::rgba(0x01, 0x02, 0x03, 0x80)
        );
        assert_eq!(
            settings.resolved_color(ChartColorField::GradientTop, &base),
            Color::rgb(0x10, 0x20, 0x30)
        );
        assert_eq!(
            settings.resolved_color(ChartColorField::GradientBottom, &base),
            Color::rgb(0x40, 0x50, 0x60)
        );
        for field in ChartColorField::ALL {
            let c = Color::rgb(
                field.index() as u8,
                field.index() as u8 + 1,
                field.index() as u8 + 2,
            );
            settings.set_color(field, Some(c));
            assert_eq!(settings.color(field), Some(c));
            assert_eq!(settings.resolved_color(field, &base), c);
        }
    }

    #[test]
    fn color_picker_presets_hex_opacity_and_theme_default() {
        let base = ChartTheme::dark();
        let mut settings = ChartSettings::default();
        let mut picker = ColorPickerState::open(ChartColorField::Grid, &settings, &base);
        assert_eq!(picker.field(), ChartColorField::Grid);
        assert!(picker.using_default());
        assert_eq!(picker.theme_default(), base.grid_major);
        assert_eq!(picker.hex_draft(), format_hex_color(base.grid_major));
        assert_eq!(picker.opacity(), 100.0);
        assert_eq!(
            picker.selected_preset(&settings),
            Some(2),
            "dark grid colour is offered as preset 2"
        );
        assert_eq!(picker.current(&settings), base.grid_major);

        // Valid hex sets an override, clears the error and syncs opacity from alpha.
        assert_eq!(picker.apply_hex("#112233", &mut settings), Ok(true));
        assert_eq!(settings.grid_color, Some(Color::rgb(0x11, 0x22, 0x33)));
        assert_eq!(picker.error(), None);
        assert!(!picker.using_default());
        assert_eq!(picker.selected_preset(&settings), None);
        assert_eq!(picker.apply_hex("#112233", &mut settings), Ok(false));
        assert_eq!(picker.apply_hex("#11223380", &mut settings), Ok(true));
        assert_eq!(
            settings.grid_color,
            Some(Color::rgba(0x11, 0x22, 0x33, 0x80))
        );
        assert_eq!(picker.opacity(), 50.0);
        assert_eq!(picker.hex_draft(), "#11223380");

        // Invalid input records the error, keeps the draft and leaves the preview unchanged.
        let error = picker
            .apply_hex("#12345", &mut settings)
            .expect_err("invalid");
        assert!(error.contains("Invalid colour"));
        assert_eq!(picker.hex_draft(), "#12345");
        assert_eq!(picker.error(), Some(error.as_str()));
        assert_eq!(
            settings.grid_color,
            Some(Color::rgba(0x11, 0x22, 0x33, 0x80))
        );

        // Opacity keeps the RGB, sets the alpha, refreshes the hex draft and clears the error.
        picker.set_opacity(25.0, &mut settings);
        assert_eq!(
            settings.grid_color,
            Some(Color::rgba(0x11, 0x22, 0x33, 0x40))
        );
        assert_eq!(picker.opacity(), 25.0);
        assert_eq!(picker.hex_draft(), "#11223340");
        assert_eq!(picker.error(), None);
        picker.set_opacity(250.0, &mut settings);
        assert_eq!(settings.grid_color, Some(Color::rgb(0x11, 0x22, 0x33)));
        assert_eq!(picker.opacity(), 100.0);
        picker.set_opacity(f32::NAN, &mut settings);
        assert_eq!(picker.opacity(), 100.0);

        // Presets keep the current opacity; the matching preset is reported as selected.
        picker.set_opacity(50.0, &mut settings);
        let preset = PRESET_COLORS[12];
        picker.apply_preset(preset, &mut settings);
        assert_eq!(
            settings.grid_color,
            Some(Color::rgba(preset.r, preset.g, preset.b, 0x80))
        );
        assert_eq!(
            picker.selected_preset(&settings),
            Some(12),
            "preset highlight ignores alpha"
        );
        assert_eq!(
            picker.hex_draft(),
            format_hex_color(Color::rgba(preset.r, preset.g, preset.b, 0x80))
        );

        // Use theme default clears the override and shows the theme colour/opacity.
        let mut watermark_picker =
            ColorPickerState::open(ChartColorField::Watermark, &settings, &base);
        assert!(watermark_picker.using_default());
        assert_eq!(watermark_picker.opacity(), 35.0);
        watermark_picker.apply_preset(PRESET_COLORS[13], &mut settings);
        assert_eq!(
            settings.watermark_color,
            Some(Color::rgba(0x0B, 0x7C, 0x57, 0x59))
        );
        assert!(!watermark_picker.using_default());
        watermark_picker
            .apply_hex("bad", &mut settings)
            .expect_err("invalid");
        watermark_picker.use_theme_default(&mut settings);
        assert_eq!(settings.watermark_color, None);
        assert!(watermark_picker.using_default());
        assert_eq!(watermark_picker.error(), None);
        assert_eq!(
            watermark_picker.theme_default(),
            base.text_muted.with_alpha(0x59)
        );
        assert_eq!(watermark_picker.opacity(), 35.0);
    }

    #[test]
    fn picker_effective_default_follows_current_background_and_gradient_top() {
        let base = ChartTheme::dark();
        let mut settings = ChartSettings {
            background: Some(Color::rgb(0x2F, 0xBF, 0x8F)),
            ..ChartSettings::default()
        };
        // Candle body up falls back to the current background: the dialog row, picker current
        // value, hex draft, preset highlight and "Use theme default" all agree on #2FBF8F.
        let row = settings.resolved_color(ChartColorField::BodyUp, &base);
        assert_eq!(row, Color::rgb(0x2F, 0xBF, 0x8F));
        let mut picker = ColorPickerState::open(ChartColorField::BodyUp, &settings, &base);
        assert!(picker.using_default());
        assert_eq!(picker.theme_default(), row);
        assert_eq!(picker.current(&settings), row);
        assert_eq!(picker.hex_draft(), "#2FBF8F");
        assert_eq!(picker.opacity(), 100.0);
        assert_eq!(picker.selected_preset(&settings), Some(12));
        picker.apply_preset(PRESET_COLORS[0], &mut settings);
        assert_eq!(settings.candle_body_up, Some(PRESET_COLORS[0]));
        picker.use_theme_default(&mut settings);
        assert_eq!(settings.candle_body_up, None);
        assert!(picker.using_default());
        assert_eq!(picker.hex_draft(), "#2FBF8F");
        assert_eq!(settings.resolved_color(ChartColorField::BodyUp, &base), row);

        // Gradient top falls back to the current Background override, and Candle body up
        // follows Gradient top once it is set; explicit overrides on the field itself win.
        settings.background_mode = BackgroundMode::Gradient;
        let top = ColorPickerState::open(ChartColorField::GradientTop, &settings, &base);
        assert!(top.using_default());
        assert_eq!(top.theme_default(), row);
        assert_eq!(top.current(&settings), row);
        assert_eq!(top.hex_draft(), "#2FBF8F");
        assert_eq!(top.selected_preset(&settings), Some(12));
        settings.gradient_top = Some(Color::rgb(0x11, 0x22, 0x33));
        let body = ColorPickerState::open(ChartColorField::BodyUp, &settings, &base);
        assert!(body.using_default());
        assert_eq!(body.theme_default(), Color::rgb(0x11, 0x22, 0x33));
        assert_eq!(body.current(&settings), Color::rgb(0x11, 0x22, 0x33));
        assert_eq!(body.hex_draft(), "#112233");
        let top = ColorPickerState::open(ChartColorField::GradientTop, &settings, &base);
        assert!(!top.using_default());
        assert_eq!(top.current(&settings), Color::rgb(0x11, 0x22, 0x33));
        settings.candle_body_up = Some(Color::rgb(0xAA, 0xBB, 0xCC));
        let body = ColorPickerState::open(ChartColorField::BodyUp, &settings, &base);
        assert!(!body.using_default());
        assert_eq!(body.current(&settings), Color::rgb(0xAA, 0xBB, 0xCC));
        assert_eq!(body.theme_default(), Color::rgb(0x11, 0x22, 0x33));
        // An explicit body override ignores the background/gradient top entirely.
        let mut explicit = settings.clone();
        explicit.background_mode = BackgroundMode::Solid;
        explicit.gradient_top = None;
        explicit.candle_body_up = Some(Color::rgb(0xAA, 0xBB, 0xCC));
        let body = ColorPickerState::open(ChartColorField::BodyUp, &explicit, &base);
        assert_eq!(body.current(&explicit), Color::rgb(0xAA, 0xBB, 0xCC));
    }

    #[test]
    fn dialog_state_tracks_modified_and_watermark_form_keeps_raw_draft() {
        let mut settings = ChartSettings::default();
        let mut state = ChartDialogState {
            tab: ChartSettingsTab::StatusLine,
            preview: settings.clone(),
            preview_timezone: String::from("UTC"),
            baseline_chart: settings.clone(),
            baseline_timezone: String::from("UTC"),
            picker: None,
        };
        assert!(!state.is_modified());
        state.preview.show_grid = false;
        assert!(state.is_modified());
        state.preview = settings.clone();
        assert!(!state.is_modified());
        state.preview_timezone = String::from("America/New_York");
        assert!(state.is_modified());
        assert_eq!(state.tab.index(), 1);

        let mut form = ChartSettingsForm::new();
        form.sync_from(&settings);
        assert_eq!(form.watermark_draft(), "OCHART");
        // Watermark draft keeps raw text while the setting stores sanitized, capped text.
        assert!(form.apply_watermark_text("  My\nMark  ", &mut settings));
        assert_eq!(form.watermark_draft(), "  My\nMark  ");
        assert_eq!(settings.watermark_text, "My Mark");
        let long = "x".repeat(80);
        assert!(form.apply_watermark_text(&long, &mut settings));
        assert_eq!(settings.watermark_text.chars().count(), WATERMARK_MAX_CHARS);
        // An empty draft keeps the last non-empty watermark text while typing.
        let kept = settings.watermark_text.clone();
        assert!(!form.apply_watermark_text("   ", &mut settings));
        assert_eq!(settings.watermark_text, kept);
        assert_eq!(form.watermark_draft(), "   ");
        let mut normalized = settings.clone();
        normalized.watermark_text = String::from("  A\nB ");
        assert_eq!(normalized.sanitized().watermark_text, "A B");
        let mut empty = settings;
        empty.watermark_text = String::from("   ");
        assert_eq!(empty.sanitized().watermark_text, "OCHART");
    }

    #[test]
    fn background_mode_round_trips_ids() {
        for mode in BackgroundMode::ALL {
            assert_eq!(BackgroundMode::from_id(mode.id()), Some(mode));
        }
        assert_eq!(BackgroundMode::from_id("unknown"), None);
        assert_eq!(BackgroundMode::default(), BackgroundMode::Solid);
        for field in ChartColorField::ALL {
            assert_eq!(ChartColorField::from_key(field.key()), Some(field));
            assert_eq!(ChartColorField::ALL[field.index()], field);
        }
        assert_eq!(ChartColorField::from_key("nope"), None);
    }
}

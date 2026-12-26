//! Chart appearance settings (chart settings dialog model), hex colour validation, theme
//! resolution and the in-dialog form draft state.
//!
//! Every colour override is optional: `None` means "use the active theme's default", so the
//! default `ChartSettings` reproduces the theme palette exactly. `apply_to_theme` layers all
//! overrides onto a DPI-scaled [`ChartTheme`]; the app re-resolves every pane's theme each frame
//! so changes apply instantly without resetting views, drawings or studies.

use ochart_engine::{ChartTheme, sanitize_watermark_text};
use ochart_render::Color;

/// Default watermark text shown when the watermark is enabled without custom text.
pub const DEFAULT_WATERMARK_TEXT: &str = "OCHART";

/// Default watermark alpha applied to the theme's muted text colour when no colour is chosen.
pub const DEFAULT_WATERMARK_ALPHA: u8 = 0x59;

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

/// Colour override fields edited as hex strings in the chart settings dialog.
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
    /// Upper wick.
    WickUp,
    /// Lower wick.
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
    /// All colour fields in dialog order.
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

    /// Human-readable label used for the dialog row, input accessible name and tooltips.
    pub const fn label(self) -> &'static str {
        match self {
            Self::BodyUp => "Candle body up",
            Self::BodyDown => "Candle body down",
            Self::BorderUp => "Candle border up",
            Self::BorderDown => "Candle border down",
            Self::WickUp => "Wick up",
            Self::WickDown => "Wick down",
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

    /// Looks up a field by its stable key.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.key() == key)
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

/// Truncates and sanitizes watermark text to at most [`WATERMARK_MAX_CHARS`] characters.
pub fn clean_watermark_text(text: &str) -> String {
    sanitize_watermark_text(text)
}

/// Chart appearance settings. Defaults keep the active theme look exactly (no overrides, grid
/// and crosshair visible, countdown and status OHLC on, watermark off) with only the intended
/// layout and status-line additions.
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
    /// Upper wick colour.
    pub wick_up: Option<Color>,
    /// Lower wick colour.
    pub wick_down: Option<Color>,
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
    /// Whether the last-price line, tag and countdown are shown.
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

    /// Resolved colour shown in the dialog swatch and empty-input placeholder for `field` under
    /// the active base `theme`.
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

/// Draft hex strings and validation errors for the open chart settings dialog.
///
/// A draft is empty when the field uses the theme default; the dialog shows the resolved colour
/// in the swatch and as the empty input's placeholder. Invalid drafts keep the last valid
/// setting and expose a visible, accessible error message until corrected.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartSettingsForm {
    drafts: Vec<String>,
    errors: Vec<Option<String>>,
    watermark_draft: String,
}

impl Default for ChartSettingsForm {
    fn default() -> Self {
        let count = ChartColorField::ALL.len();
        Self {
            drafts: vec![String::new(); count],
            errors: vec![None; count],
            watermark_draft: String::from(DEFAULT_WATERMARK_TEXT),
        }
    }
}

impl ChartSettingsForm {
    /// Creates an empty form.
    pub fn new() -> Self {
        Self::default()
    }

    /// Resets drafts and errors from `settings` (called when the dialog opens and on Reset).
    pub fn sync_from(&mut self, settings: &ChartSettings) {
        for field in ChartColorField::ALL {
            let index = field.index();
            self.drafts[index] = settings
                .color(field)
                .map(format_hex_color)
                .unwrap_or_default();
            self.errors[index] = None;
        }
        self.watermark_draft = settings.watermark_text.clone();
    }

    /// Current text for a colour field input.
    pub fn draft(&self, field: ChartColorField) -> &str {
        &self.drafts[field.index()]
    }

    /// Current validation error for a colour field, when the draft is invalid.
    pub fn error(&self, field: ChartColorField) -> Option<&str> {
        self.errors[field.index()].as_deref()
    }

    /// Current text for the watermark input (raw while typing; the setting stays sanitized).
    pub fn watermark_draft(&self) -> &str {
        &self.watermark_draft
    }

    /// Applies a colour input edit to `settings`.
    ///
    /// - empty/whitespace text clears the override (`None` = theme default);
    /// - a valid `#RRGGBB` / `#RRGGBBAA` value sets the override;
    /// - anything else records a visible error and leaves `settings` unchanged.
    ///
    /// Returns `Ok(true)` when `settings` changed, `Ok(false)` when unchanged and
    /// `Err(message)` for invalid input.
    pub fn apply_color_input(
        &mut self,
        field: ChartColorField,
        text: &str,
        settings: &mut ChartSettings,
    ) -> Result<bool, String> {
        let index = field.index();
        self.drafts[index] = text.to_owned();
        let parsed = if text.trim().is_empty() {
            Ok(None)
        } else {
            parse_hex_color(text).map(Some)
        };
        match parsed {
            Ok(color) => {
                self.errors[index] = None;
                let changed = settings.color(field) != color;
                if changed {
                    settings.set_color(field, color);
                }
                Ok(changed)
            }
            Err(message) => {
                self.errors[index] = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Applies a watermark text edit: the draft keeps raw text, the setting stores the
    /// sanitized single-line value capped at [`WATERMARK_MAX_CHARS`] characters. Empty or
    /// whitespace-only drafts keep the last non-empty setting so a visible watermark never
    /// disappears while editing and reloads identically from the sidecar.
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
    fn form_validates_hex_and_ignores_invalid_input() {
        let mut settings = ChartSettings::default();
        let mut form = ChartSettingsForm::new();
        form.sync_from(&settings);
        assert!(form.draft(ChartColorField::Grid).is_empty());
        // Valid input applies immediately and clears the error.
        assert_eq!(
            form.apply_color_input(ChartColorField::Grid, "#112233", &mut settings),
            Ok(true)
        );
        assert_eq!(settings.grid_color, Some(Color::rgb(0x11, 0x22, 0x33)));
        assert_eq!(form.error(ChartColorField::Grid), None);
        // Invalid input sets an error, keeps the draft and leaves the setting unchanged.
        let error = form
            .apply_color_input(ChartColorField::Grid, "#12345", &mut settings)
            .expect_err("invalid");
        assert!(error.contains("Invalid colour"));
        assert_eq!(form.draft(ChartColorField::Grid), "#12345");
        assert_eq!(form.error(ChartColorField::Grid), Some(error.as_str()));
        assert_eq!(settings.grid_color, Some(Color::rgb(0x11, 0x22, 0x33)));
        // Fixing the draft clears the error; empty text clears the override.
        assert_eq!(
            form.apply_color_input(ChartColorField::Grid, "#445566", &mut settings),
            Ok(true)
        );
        assert_eq!(form.error(ChartColorField::Grid), None);
        assert_eq!(
            form.apply_color_input(ChartColorField::Grid, "  ", &mut settings),
            Ok(true)
        );
        assert_eq!(settings.grid_color, None);
        assert_eq!(form.draft(ChartColorField::Grid), "  ");
        // Each field has its own draft and error slot.
        assert!(
            form.apply_color_input(ChartColorField::WickUp, "nope", &mut settings)
                .is_err()
        );
        assert!(form.error(ChartColorField::Grid).is_none());
        assert!(form.error(ChartColorField::WickUp).is_some());
        // Reset sync restores drafts and errors from the settings.
        form.sync_from(&settings);
        assert!(form.error(ChartColorField::WickUp).is_none());
        assert!(form.draft(ChartColorField::WickUp).is_empty());
        // Watermark draft keeps raw text while the setting stores sanitized, capped text.
        let changed = form.apply_watermark_text("  My\nMark  ", &mut settings);
        assert!(changed);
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

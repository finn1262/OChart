//! Chart color themes mirroring the OChart design tokens (dark, light and high-contrast).

use ochart_render::{Color, TextStyle};

/// Built-in theme selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeKind {
    /// Default dark theme.
    #[default]
    Dark,
    /// Light theme.
    Light,
    /// High-contrast dark theme.
    HighContrastDark,
    /// High-contrast light theme.
    HighContrastLight,
}

impl ThemeKind {
    /// All theme kinds in display order.
    pub const ALL: [Self; 4] = [
        Self::Dark,
        Self::Light,
        Self::HighContrastDark,
        Self::HighContrastLight,
    ];

    /// Stable identifier used by the app and storage (`"dark"`, `"light"`, `"hc_dark"`, `"hc_light"`).
    pub const fn id(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::HighContrastDark => "hc_dark",
            Self::HighContrastLight => "hc_light",
        }
    }

    /// Builds the theme for this kind.
    pub const fn theme(self) -> ChartTheme {
        match self {
            Self::Dark => ChartTheme::dark(),
            Self::Light => ChartTheme::light(),
            Self::HighContrastDark => ChartTheme::high_contrast_dark(),
            Self::HighContrastLight => ChartTheme::high_contrast_light(),
        }
    }
}

/// Per-part, per-direction candle visibility flags used by the candle renderer.
///
/// All six flags default to `true`, which reproduces the full candle. Hidden parts are omitted
/// from the display list: a hidden body removes the body rectangle (fill and outline), a hidden
/// border removes only the outline so the body fill alone remains when the body is visible, and
/// a hidden wick removes the wick line. Doji bars use the neutral colour and follow the combined
/// up/down switch for each part: the neutral wick is drawn when either wick flag is on and the
/// 1 px neutral body tick when either body flag is on (border flags do not apply to doji ticks,
/// which have no outline). `Ohlc` bars are unaffected and keep using the border colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CandlePartVisibility {
    /// Bullish (`close > open`) body fill/rectangle.
    pub body_up: bool,
    /// Bearish (`close < open`) body fill/rectangle.
    pub body_down: bool,
    /// Bullish body outline.
    pub border_up: bool,
    /// Bearish body outline.
    pub border_down: bool,
    /// Bullish wick line.
    pub wick_up: bool,
    /// Bearish wick line.
    pub wick_down: bool,
}

impl CandlePartVisibility {
    /// Every part visible (the default candle look).
    pub const ALL: Self = Self {
        body_up: true,
        body_down: true,
        border_up: true,
        border_down: true,
        wick_up: true,
        wick_down: true,
    };

    /// Body visibility for an up (`true`) or down (`false`) candle.
    pub const fn body(self, up: bool) -> bool {
        if up { self.body_up } else { self.body_down }
    }

    /// Border visibility for an up (`true`) or down (`false`) candle.
    pub const fn border(self, up: bool) -> bool {
        if up { self.border_up } else { self.border_down }
    }

    /// Wick visibility for an up (`true`) or down (`false`) candle.
    pub const fn wick(self, up: bool) -> bool {
        if up { self.wick_up } else { self.wick_down }
    }
}

impl Default for CandlePartVisibility {
    fn default() -> Self {
        Self::ALL
    }
}

/// Colors, fonts and fixed metrics used to render a chart.
///
/// Color values mirror `docs/design/tokens.md` (sRGB, straight alpha). The engine never measures
/// text: font sizes are used only for vertical offsets, estimated label boxes and text styles
/// passed to the renderer.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartTheme {
    /// Which built-in theme this is.
    pub kind: ThemeKind,
    /// True for the two high-contrast palettes (thicker strokes, no minor grid).
    pub high_contrast: bool,
    /// Canvas background behind panes.
    pub background: Color,
    /// Plot area background.
    pub pane_background: Color,
    /// Axis column and time-axis background.
    pub axis_background: Color,
    /// Pane borders, axis lines and splitters.
    pub border: Color,
    /// Major horizontal grid lines.
    pub grid_major: Color,
    /// Minor vertical grid lines.
    pub grid_minor: Color,
    /// Axis rules and pane separators.
    pub axis_line: Color,
    /// Price and time axis labels.
    pub axis_text: Color,
    /// Primary text (legend values, drawing text).
    pub text: Color,
    /// Secondary text (titles, study names).
    pub text_secondary: Color,
    /// Muted text (placeholder drawing labels).
    pub text_muted: Color,
    /// Bullish candle border, wick and up volume base color.
    pub bullish: Color,
    /// Bearish candle fill, border, wick and down volume base color.
    pub bearish: Color,
    /// Doji and flat-price color.
    pub neutral: Color,
    /// Text on a bullish tag fill (last-price tag).
    pub bullish_label: Color,
    /// Text on a bearish tag fill (last-price tag).
    pub bearish_label: Color,
    /// Upper wick color.
    pub wick_up: Color,
    /// Lower wick color.
    pub wick_down: Color,
    /// Fill color of bullish candle bodies. `Color::TRANSPARENT` keeps bodies hollow so the
    /// plot background (solid or gradient) shows through.
    pub candle_body_up: Color,
    /// Fill color of bearish candle bodies.
    pub candle_body_down: Color,
    /// Border color of bullish candle bodies.
    pub candle_border_up: Color,
    /// Border color of bearish candle bodies.
    pub candle_border_down: Color,
    /// Which candle parts (body, border, wick; up and down separately) are drawn.
    pub candle_parts: CandlePartVisibility,
    /// Up volume column color.
    pub volume_up: Color,
    /// Down volume column color.
    pub volume_down: Color,
    /// Crosshair lines.
    pub crosshair: Color,
    /// Crosshair and cursor tag background.
    pub crosshair_label_bg: Color,
    /// Crosshair and cursor tag text.
    pub crosshair_label_text: Color,
    /// Selected drawing outline, resize handles and active pane border.
    pub selection: Color,
    /// Interior fill of resize handles.
    pub handle_fill: Color,
    /// Measure tool rectangle fill.
    pub measure_fill: Color,
    /// Default drawing and study stroke.
    pub drawing: Color,
    /// Alert price line and tag fill.
    pub alert: Color,
    /// Text on an alert tag.
    pub alert_label: Color,
    /// Eight-slot study/overlay series palette.
    pub series: [Color; 8],
    /// Price and time axis label size in physical pixels.
    pub axis_font_px: f32,
    /// Drawing and study label size in physical pixels.
    pub label_font_px: f32,
    /// Price axis column width in physical pixels.
    pub axis_width: f32,
    /// Shared time axis height in physical pixels.
    pub time_axis_height: f32,
    /// Gap between panes that hosts the splitter grip.
    pub pane_gap: f32,
    /// Default study/drawing stroke width.
    pub stroke_width: f32,
    /// Candle wick and border width.
    pub candle_stroke_width: f32,
    /// Grid line width.
    pub grid_width: f32,
    /// Crosshair line width.
    pub crosshair_width: f32,
    /// Whether the horizontal price grid and vertical time grid are drawn.
    pub show_grid: bool,
    /// Optional single color for horizontal and vertical grid lines; `None` uses
    /// `grid_major` and `grid_minor`.
    pub grid_color: Option<Color>,
    /// Whether the crosshair lines and axis tags are drawn.
    pub show_crosshair: bool,
    /// Whether the right price axis column is reserved and drawn.
    pub show_price_axis: bool,
    /// Whether the shared bottom time axis strip is reserved and drawn.
    pub show_time_axis: bool,
    /// Optional color for price/time axis tick labels; `None` uses `axis_text`.
    pub axis_text_color: Option<Color>,
    /// Whether the dashed last-price line, its tag and the candle-close countdown are drawn.
    pub show_price_line: bool,
    /// Optional color for the last-price line and tag fill; `None` derives the line and tag
    /// fill from the last bar direction and palette.
    pub price_line_color: Option<Color>,
    /// Optional plot background gradient `(top, bottom)` drawn as horizontal bands; `None`
    /// fills the plot with `pane_background`.
    pub pane_gradient: Option<(Color, Color)>,
}

impl ChartTheme {
    /// Dark theme (default).
    pub const fn dark() -> Self {
        Self {
            kind: ThemeKind::Dark,
            high_contrast: false,
            background: Color::rgb(0x0D, 0x11, 0x17),
            pane_background: Color::rgb(0x0D, 0x11, 0x17),
            axis_background: Color::rgb(0x13, 0x19, 0x20),
            border: Color::rgb(0x2E, 0x3A, 0x49),
            grid_major: Color::rgb(0x2C, 0x3B, 0x4C),
            grid_minor: Color::rgb(0x1B, 0x25, 0x32),
            axis_line: Color::rgb(0x2E, 0x3A, 0x49),
            axis_text: Color::rgb(0x95, 0xA4, 0xB6),
            text: Color::rgb(0xE8, 0xEE, 0xF5),
            text_secondary: Color::rgb(0xA9, 0xB6, 0xC6),
            text_muted: Color::rgb(0x95, 0xA4, 0xB7),
            bullish: Color::rgb(0x2F, 0xBF, 0x8F),
            bearish: Color::rgb(0xF0, 0x61, 0x6D),
            neutral: Color::rgb(0x9A, 0xA7, 0xB8),
            bullish_label: Color::rgb(0x04, 0x20, 0x2A),
            bearish_label: Color::rgb(0x23, 0x05, 0x07),
            wick_up: Color::rgb(0x2F, 0xBF, 0x8F),
            wick_down: Color::rgb(0xF0, 0x61, 0x6D),
            candle_body_up: Color::TRANSPARENT,
            candle_body_down: Color::rgb(0xF0, 0x61, 0x6D),
            candle_border_up: Color::rgb(0x2F, 0xBF, 0x8F),
            candle_border_down: Color::rgb(0xF0, 0x61, 0x6D),
            candle_parts: CandlePartVisibility::ALL,
            volume_up: Color::rgba(0x2F, 0xBF, 0x8F, 0x73),
            volume_down: Color::rgba(0xF0, 0x61, 0x6D, 0x73),
            crosshair: Color::rgb(0x8F, 0xA0, 0xB3),
            crosshair_label_bg: Color::rgb(0xE8, 0xEE, 0xF5),
            crosshair_label_text: Color::rgb(0x0D, 0x11, 0x17),
            selection: Color::rgb(0x2B, 0xB3, 0xC7),
            handle_fill: Color::rgb(0x0D, 0x11, 0x17),
            measure_fill: Color::rgba(0x2B, 0xB3, 0xC7, 0x2E),
            drawing: Color::rgb(0xA9, 0xB6, 0xC6),
            alert: Color::rgb(0xF2, 0xB5, 0x44),
            alert_label: Color::rgb(0x23, 0x18, 0x00),
            series: [
                Color::rgb(0x4E, 0xA8, 0xFF),
                Color::rgb(0xF5, 0xA5, 0x24),
                Color::rgb(0xC7, 0x92, 0xEA),
                Color::rgb(0x3F, 0xD0, 0xC9),
                Color::rgb(0xFF, 0x7E, 0xB6),
                Color::rgb(0xA6, 0xD1, 0x5B),
                Color::rgb(0xFF, 0x8A, 0x4C),
                Color::rgb(0x9C, 0xA9, 0xFF),
            ],
            axis_font_px: 11.0,
            label_font_px: 12.0,
            axis_width: 68.0,
            time_axis_height: 24.0,
            pane_gap: 6.0,
            stroke_width: 1.5,
            candle_stroke_width: 1.0,
            grid_width: 1.0,
            crosshair_width: 1.0,
            show_grid: true,
            grid_color: None,
            show_crosshair: true,
            show_price_axis: true,
            show_time_axis: true,
            axis_text_color: None,
            show_price_line: true,
            price_line_color: None,
            pane_gradient: None,
        }
    }

    /// Light theme.
    pub const fn light() -> Self {
        Self {
            kind: ThemeKind::Light,
            high_contrast: false,
            background: Color::rgb(0xFF, 0xFF, 0xFF),
            pane_background: Color::rgb(0xFF, 0xFF, 0xFF),
            axis_background: Color::rgb(0xFF, 0xFF, 0xFF),
            border: Color::rgb(0xC3, 0xCE, 0xDA),
            grid_major: Color::rgb(0xC6, 0xD0, 0xDB),
            grid_minor: Color::rgb(0xE6, 0xEB, 0xF1),
            axis_line: Color::rgb(0xC3, 0xCE, 0xDA),
            axis_text: Color::rgb(0x48, 0x58, 0x6B),
            text: Color::rgb(0x10, 0x19, 0x23),
            text_secondary: Color::rgb(0x43, 0x52, 0x67),
            text_muted: Color::rgb(0x58, 0x69, 0x7D),
            bullish: Color::rgb(0x0B, 0x7C, 0x57),
            bearish: Color::rgb(0xC4, 0x2B, 0x3A),
            neutral: Color::rgb(0x5A, 0x6A, 0x7E),
            bullish_label: Color::rgb(0xFF, 0xFF, 0xFF),
            bearish_label: Color::rgb(0xFF, 0xFF, 0xFF),
            wick_up: Color::rgb(0x0B, 0x7C, 0x57),
            wick_down: Color::rgb(0xC4, 0x2B, 0x3A),
            candle_body_up: Color::TRANSPARENT,
            candle_body_down: Color::rgb(0xC4, 0x2B, 0x3A),
            candle_border_up: Color::rgb(0x0B, 0x7C, 0x57),
            candle_border_down: Color::rgb(0xC4, 0x2B, 0x3A),
            candle_parts: CandlePartVisibility::ALL,
            volume_up: Color::rgba(0x0B, 0x7C, 0x57, 0x73),
            volume_down: Color::rgba(0xC4, 0x2B, 0x3A, 0x73),
            crosshair: Color::rgb(0x5F, 0x6F, 0x82),
            crosshair_label_bg: Color::rgb(0x10, 0x19, 0x23),
            crosshair_label_text: Color::rgb(0xFF, 0xFF, 0xFF),
            selection: Color::rgb(0x0D, 0x7B, 0x8F),
            handle_fill: Color::rgb(0xFF, 0xFF, 0xFF),
            measure_fill: Color::rgba(0x0D, 0x7B, 0x8F, 0x2E),
            drawing: Color::rgb(0x43, 0x52, 0x67),
            alert: Color::rgb(0x9A, 0x62, 0x00),
            alert_label: Color::rgb(0xFF, 0xFF, 0xFF),
            series: [
                Color::rgb(0x10, 0x64, 0xC4),
                Color::rgb(0x9A, 0x5B, 0x00),
                Color::rgb(0x6B, 0x3F, 0xC4),
                Color::rgb(0x0A, 0x7C, 0x7A),
                Color::rgb(0xB0, 0x24, 0x6E),
                Color::rgb(0x4E, 0x7A, 0x0F),
                Color::rgb(0xB4, 0x40, 0x0F),
                Color::rgb(0x3F, 0x4D, 0xB8),
            ],
            axis_font_px: 11.0,
            label_font_px: 12.0,
            axis_width: 68.0,
            time_axis_height: 24.0,
            pane_gap: 6.0,
            stroke_width: 1.5,
            candle_stroke_width: 1.0,
            grid_width: 1.0,
            crosshair_width: 1.0,
            show_grid: true,
            grid_color: None,
            show_crosshair: true,
            show_price_axis: true,
            show_time_axis: true,
            axis_text_color: None,
            show_price_line: true,
            price_line_color: None,
            pane_gradient: None,
        }
    }

    /// High-contrast dark theme.
    pub const fn high_contrast_dark() -> Self {
        Self {
            kind: ThemeKind::HighContrastDark,
            high_contrast: true,
            background: Color::rgb(0x00, 0x00, 0x00),
            pane_background: Color::rgb(0x00, 0x00, 0x00),
            axis_background: Color::rgb(0x00, 0x00, 0x00),
            border: Color::rgb(0xFF, 0xFF, 0xFF),
            grid_major: Color::rgb(0x8C, 0x8C, 0x8C),
            grid_minor: Color::rgb(0x00, 0x00, 0x00),
            axis_line: Color::rgb(0xFF, 0xFF, 0xFF),
            axis_text: Color::rgb(0xFF, 0xFF, 0xFF),
            text: Color::rgb(0xFF, 0xFF, 0xFF),
            text_secondary: Color::rgb(0xF2, 0xF2, 0xF2),
            text_muted: Color::rgb(0xD6, 0xD6, 0xD6),
            bullish: Color::rgb(0x3D, 0xFF, 0xA8),
            bearish: Color::rgb(0xFF, 0x7A, 0x7A),
            neutral: Color::rgb(0xFF, 0xFF, 0xFF),
            bullish_label: Color::rgb(0x03, 0x21, 0x17),
            bearish_label: Color::rgb(0x29, 0x05, 0x05),
            wick_up: Color::rgb(0x3D, 0xFF, 0xA8),
            wick_down: Color::rgb(0xFF, 0x7A, 0x7A),
            candle_body_up: Color::TRANSPARENT,
            candle_body_down: Color::rgb(0xFF, 0x7A, 0x7A),
            candle_border_up: Color::rgb(0x3D, 0xFF, 0xA8),
            candle_border_down: Color::rgb(0xFF, 0x7A, 0x7A),
            candle_parts: CandlePartVisibility::ALL,
            volume_up: Color::rgba(0x3D, 0xFF, 0xA8, 0x80),
            volume_down: Color::rgba(0xFF, 0x7A, 0x7A, 0x80),
            crosshair: Color::rgb(0xFF, 0xFF, 0xFF),
            crosshair_label_bg: Color::rgb(0xFF, 0xFF, 0xFF),
            crosshair_label_text: Color::rgb(0x00, 0x00, 0x00),
            selection: Color::rgb(0x00, 0xE5, 0xFF),
            handle_fill: Color::rgb(0x00, 0x00, 0x00),
            measure_fill: Color::rgba(0x00, 0xE5, 0xFF, 0x4D),
            drawing: Color::rgb(0xFF, 0xFF, 0xFF),
            alert: Color::rgb(0xFF, 0xD4, 0x00),
            alert_label: Color::rgb(0x00, 0x00, 0x00),
            series: [
                Color::rgb(0xFF, 0xD4, 0x00),
                Color::rgb(0x00, 0xE5, 0xFF),
                Color::rgb(0xFF, 0x8A, 0xE2),
                Color::rgb(0x7D, 0xFF, 0x9B),
                Color::rgb(0xFF, 0xA2, 0x4D),
                Color::rgb(0x9D, 0xB8, 0xFF),
                Color::rgb(0xFF, 0x6B, 0x6B),
                Color::rgb(0xFF, 0xFF, 0xFF),
            ],
            axis_font_px: 11.0,
            label_font_px: 12.0,
            axis_width: 68.0,
            time_axis_height: 24.0,
            pane_gap: 6.0,
            stroke_width: 2.0,
            candle_stroke_width: 2.0,
            grid_width: 1.0,
            crosshair_width: 1.0,
            show_grid: true,
            grid_color: None,
            show_crosshair: true,
            show_price_axis: true,
            show_time_axis: true,
            axis_text_color: None,
            show_price_line: true,
            price_line_color: None,
            pane_gradient: None,
        }
    }

    /// High-contrast light theme.
    pub const fn high_contrast_light() -> Self {
        Self {
            kind: ThemeKind::HighContrastLight,
            high_contrast: true,
            background: Color::rgb(0xFF, 0xFF, 0xFF),
            pane_background: Color::rgb(0xFF, 0xFF, 0xFF),
            axis_background: Color::rgb(0xFF, 0xFF, 0xFF),
            border: Color::rgb(0x00, 0x00, 0x00),
            grid_major: Color::rgb(0x6E, 0x6E, 0x6E),
            grid_minor: Color::rgb(0xFF, 0xFF, 0xFF),
            axis_line: Color::rgb(0x00, 0x00, 0x00),
            axis_text: Color::rgb(0x00, 0x00, 0x00),
            text: Color::rgb(0x00, 0x00, 0x00),
            text_secondary: Color::rgb(0x1A, 0x1A, 0x1A),
            text_muted: Color::rgb(0x3D, 0x3D, 0x3D),
            bullish: Color::rgb(0x00, 0x6B, 0x3C),
            bearish: Color::rgb(0xB3, 0x00, 0x1B),
            neutral: Color::rgb(0x00, 0x00, 0x00),
            bullish_label: Color::rgb(0xFF, 0xFF, 0xFF),
            bearish_label: Color::rgb(0xFF, 0xFF, 0xFF),
            wick_up: Color::rgb(0x00, 0x6B, 0x3C),
            wick_down: Color::rgb(0xB3, 0x00, 0x1B),
            candle_body_up: Color::TRANSPARENT,
            candle_body_down: Color::rgb(0xB3, 0x00, 0x1B),
            candle_border_up: Color::rgb(0x00, 0x6B, 0x3C),
            candle_border_down: Color::rgb(0xB3, 0x00, 0x1B),
            candle_parts: CandlePartVisibility::ALL,
            volume_up: Color::rgba(0x00, 0x6B, 0x3C, 0x80),
            volume_down: Color::rgba(0xB3, 0x00, 0x1B, 0x80),
            crosshair: Color::rgb(0x00, 0x00, 0x00),
            crosshair_label_bg: Color::rgb(0x00, 0x00, 0x00),
            crosshair_label_text: Color::rgb(0xFF, 0xFF, 0xFF),
            selection: Color::rgb(0xB3, 0x00, 0x1B),
            handle_fill: Color::rgb(0xFF, 0xFF, 0xFF),
            measure_fill: Color::rgba(0xB3, 0x00, 0x1B, 0x4D),
            drawing: Color::rgb(0x00, 0x00, 0x00),
            alert: Color::rgb(0x7A, 0x4B, 0x00),
            alert_label: Color::rgb(0xFF, 0xFF, 0xFF),
            series: [
                Color::rgb(0x00, 0x3D, 0x99),
                Color::rgb(0x8A, 0x3B, 0x00),
                Color::rgb(0x6B, 0x1F, 0x8A),
                Color::rgb(0x00, 0x62, 0x3A),
                Color::rgb(0xB3, 0x00, 0x1B),
                Color::rgb(0x00, 0x42, 0x7A),
                Color::rgb(0x5A, 0x46, 0x00),
                Color::rgb(0x3F, 0x3F, 0x3F),
            ],
            axis_font_px: 11.0,
            label_font_px: 12.0,
            axis_width: 68.0,
            time_axis_height: 24.0,
            pane_gap: 6.0,
            stroke_width: 2.0,
            candle_stroke_width: 2.0,
            grid_width: 1.0,
            crosshair_width: 1.0,
            show_grid: true,
            grid_color: None,
            show_crosshair: true,
            show_price_axis: true,
            show_time_axis: true,
            axis_text_color: None,
            show_price_line: true,
            price_line_color: None,
            pane_gradient: None,
        }
    }

    /// Shorthand for the default high-contrast palette ([`ChartTheme::high_contrast_dark`]).
    pub const fn high_contrast() -> Self {
        Self::high_contrast_dark()
    }

    /// Theme for a [`ThemeKind`].
    pub const fn from_kind(kind: ThemeKind) -> Self {
        kind.theme()
    }

    /// Study or overlay series color for a palette slot (wraps every eight slots).
    pub const fn series_color(&self, slot: usize) -> Color {
        self.series[slot % 8]
    }

    /// Effective color for price/time axis tick labels (override or palette default).
    pub fn axis_text_color(&self) -> Color {
        self.axis_text_color.unwrap_or(self.axis_text)
    }

    /// Effective color for horizontal price grid lines (override or palette default).
    pub fn grid_major_color(&self) -> Color {
        self.grid_color.unwrap_or(self.grid_major)
    }

    /// Effective color for vertical time grid lines (override or palette default).
    pub fn grid_minor_color(&self) -> Color {
        self.grid_color.unwrap_or(self.grid_minor)
    }

    /// Text style used for axis labels.
    pub fn axis_style(&self) -> TextStyle {
        TextStyle::new("Segoe UI", self.axis_font_px, 400, false)
    }

    /// Text style used for drawing labels and study titles.
    pub fn label_style(&self) -> TextStyle {
        TextStyle::new("Segoe UI", self.label_font_px, 400, false)
    }

    /// Text style with a custom pixel size (for drawing text labels).
    pub fn text_style(&self, size_px: f32) -> TextStyle {
        let size = if size_px.is_finite() {
            size_px.clamp(8.0, 48.0)
        } else {
            self.label_font_px
        };
        TextStyle::new("Segoe UI", size, 400, false)
    }
}

impl Default for ChartTheme {
    fn default() -> Self {
        Self::dark()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_kinds_map_to_palettes_and_ids() {
        assert_eq!(ThemeKind::default(), ThemeKind::Dark);
        assert_eq!(ThemeKind::Dark.theme(), ChartTheme::dark());
        assert_eq!(ThemeKind::Light.theme(), ChartTheme::light());
        assert_eq!(
            ThemeKind::HighContrastDark.theme(),
            ChartTheme::high_contrast_dark()
        );
        assert_eq!(
            ThemeKind::HighContrastLight.theme(),
            ChartTheme::high_contrast_light()
        );
        assert_eq!(
            ChartTheme::high_contrast(),
            ChartTheme::high_contrast_dark()
        );
        assert_eq!(ChartTheme::default(), ChartTheme::dark());
        let ids: Vec<&str> = ThemeKind::ALL.iter().map(|kind| kind.id()).collect();
        assert_eq!(ids, vec!["dark", "light", "hc_dark", "hc_light"]);
        for kind in ThemeKind::ALL {
            let theme = kind.theme();
            assert_eq!(theme.kind, kind);
            assert_eq!(
                theme.high_contrast,
                matches!(
                    kind,
                    ThemeKind::HighContrastDark | ThemeKind::HighContrastLight
                )
            );
        }
    }

    #[test]
    fn dark_and_light_tokens_follow_the_design_table() {
        let dark = ChartTheme::dark();
        assert_eq!(dark.background, Color::rgb(0x0D, 0x11, 0x17));
        assert_eq!(dark.bullish, Color::rgb(0x2F, 0xBF, 0x8F));
        assert_eq!(dark.bearish, Color::rgb(0xF0, 0x61, 0x6D));
        assert_eq!(dark.volume_up, Color::rgba(0x2F, 0xBF, 0x8F, 0x73));
        assert_eq!(dark.series[0], Color::rgb(0x4E, 0xA8, 0xFF));
        assert_eq!(dark.selection, Color::rgb(0x2B, 0xB3, 0xC7));
        assert_eq!(dark.axis_font_px, 11.0);
        let light = ChartTheme::light();
        assert_eq!(light.background, Color::rgb(0xFF, 0xFF, 0xFF));
        assert_eq!(light.bullish, Color::rgb(0x0B, 0x7C, 0x57));
        assert_eq!(light.bearish, Color::rgb(0xC4, 0x2B, 0x3A));
        assert_eq!(light.series[0], Color::rgb(0x10, 0x64, 0xC4));
        assert_eq!(light.crosshair_label_text, Color::rgb(0xFF, 0xFF, 0xFF));
        let hc = ChartTheme::high_contrast_light();
        assert_eq!(hc.background, Color::rgb(0xFF, 0xFF, 0xFF));
        assert_eq!(hc.grid_minor, hc.background);
        assert_eq!(hc.stroke_width, 2.0);
        assert_eq!(hc.candle_stroke_width, 2.0);
        assert_eq!(hc.border, Color::rgb(0x00, 0x00, 0x00));
    }

    #[test]
    fn palette_wraps_and_styles_are_sanitized() {
        let theme = ChartTheme::dark();
        assert_eq!(theme.series_color(0), theme.series[0]);
        assert_eq!(theme.series_color(8), theme.series[0]);
        assert_eq!(theme.series_color(9), theme.series[1]);
        assert_eq!(theme.axis_style().size_px, 11.0);
        assert_eq!(theme.label_style().size_px, 12.0);
        assert_eq!(theme.text_style(f32::NAN).size_px, 12.0);
        assert_eq!(theme.text_style(4.0).size_px, 8.0);
        assert_eq!(theme.text_style(100.0).size_px, 48.0);
    }
}

//! Design tokens and built-in themes (dark, light, high-contrast dark, high-contrast light).
//!
//! Every value mirrors `docs/design/tokens.md`, the normative token table. Colours are
//! [`ochart_render::Color`] values (sRGB, straight alpha); sizes, spacing, radii and strokes are
//! logical DIPs at 100% DPI and are multiplied by the window's `dpi_scale` at paint time. Font
//! sizes are logical DIPs and become physical pixels (`size * dpi_scale * text_scale`) when a
//! [`ochart_text::TextStyle`] is built.
//!
//! The unit tests at the bottom of this module compute WCAG 2.x contrast ratios for every pair
//! listed in `docs/design/accessibility.md` and fail when any pair drops below its recorded
//! minimum.

use ochart_render::Color;
use ochart_text::TextStyle;

/// Parses an opaque `0xRRGGBB` literal into a [`Color`].
pub const fn hex(rgb: u32) -> Color {
    Color::rgb(
        ((rgb >> 16) & 0xff) as u8,
        ((rgb >> 8) & 0xff) as u8,
        (rgb & 0xff) as u8,
    )
}

/// Parses a `0xRRGGBBAA` literal (straight alpha) into a [`Color`].
pub const fn hexa(rgba: u32) -> Color {
    Color::rgba(
        ((rgba >> 24) & 0xff) as u8,
        ((rgba >> 16) & 0xff) as u8,
        ((rgba >> 8) & 0xff) as u8,
        (rgba & 0xff) as u8,
    )
}

/// Identifier of a built-in theme, matching the stored `appearance.theme` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ThemeKind {
    /// Dark theme (default).
    #[default]
    Dark,
    /// Light theme.
    Light,
    /// High-contrast dark palette.
    HighContrastDark,
    /// High-contrast light palette.
    HighContrastLight,
}

impl ThemeKind {
    /// Stored identifier: `"dark"`, `"light"`, `"hc_dark"` or `"hc_light"`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::HighContrastDark => "hc_dark",
            Self::HighContrastLight => "hc_light",
        }
    }

    /// Parses a stored identifier.
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            "hc_dark" => Some(Self::HighContrastDark),
            "hc_light" => Some(Self::HighContrastLight),
            _ => None,
        }
    }

    /// True for the two high-contrast palettes.
    pub const fn is_high_contrast(self) -> bool {
        matches!(self, Self::HighContrastDark | Self::HighContrastLight)
    }

    /// Builds the theme for this kind.
    pub fn theme(self) -> Theme {
        Theme::for_kind(self)
    }
}

/// Surface (background) colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surfaces {
    /// Window background behind panels and the chart backdrop.
    pub canvas: Color,
    /// Panels, bars, dialog body.
    pub panel: Color,
    /// Menus, popovers, palette, tooltips, toasts, cards.
    pub raised: Color,
    /// Text and numeric inputs, select fields.
    pub input: Color,
    /// Hovered rows, buttons, menu items.
    pub hover: Color,
    /// Pressed buttons, active tool button, pressed fills.
    pub active: Color,
    /// Selected list rows, active tab.
    pub selected: Color,
    /// Modal scrim over the app.
    pub scrim: Color,
}

/// Border colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Borders {
    /// Row separators, inner hairlines, pane borders.
    pub subtle: Color,
    /// Panel/toolbar dividers, raised-surface outline, splitter line.
    pub default: Color,
    /// Control boundaries (inputs, selects, checkboxes, toggles), tooltip outline.
    pub strong: Color,
}

/// Text colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextColors {
    /// Default text, values, headings.
    pub primary: Color,
    /// Labels and secondary columns.
    pub secondary: Color,
    /// Units, timestamps, placeholders, hints.
    pub muted: Color,
    /// Disabled labels and icons.
    pub disabled: Color,
    /// Text and icons on accent fills.
    pub on_accent: Color,
}

/// Accent colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentColors {
    /// Primary button fill, active indicator, toggle-on track.
    pub default: Color,
    /// Primary button hover.
    pub hover: Color,
    /// Primary button pressed.
    pub active: Color,
    /// Links, accent labels/icons, selection text accents.
    pub text: Color,
    /// Accent-tinted subtle background.
    pub subtle: Color,
}

/// Focus ring colours (dual ring: inner then outer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusColors {
    /// Inner 2 DIP ring.
    pub inner: Color,
    /// Outer 2 DIP ring.
    pub ring: Color,
}

/// Status colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusColors {
    /// Errors, destructive accents.
    pub danger: Color,
    /// Warnings.
    pub warning: Color,
    /// Success.
    pub success: Color,
    /// Information.
    pub info: Color,
}

/// Chart colours (tokens `color.chart.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartColors {
    /// Plot area fill.
    pub background: Color,
    /// Major grid lines.
    pub grid_major: Color,
    /// Minor grid lines (disabled in HC themes).
    pub grid_minor: Color,
    /// Axis rules and pane borders.
    pub axis_line: Color,
    /// Price and time axis labels.
    pub axis_text: Color,
    /// Crosshair lines.
    pub crosshair: Color,
    /// Axis tags and crosshair readout background.
    pub crosshair_label_bg: Color,
    /// Text on crosshair tags.
    pub crosshair_label_text: Color,
    /// Up candle border/wick and up volume.
    pub up: Color,
    /// Down candle fill/wick and down volume.
    pub down: Color,
    /// Doji / flat change.
    pub neutral: Color,
    /// Text on an up last-price tag.
    pub up_label: Color,
    /// Text on a down last-price tag.
    pub down_label: Color,
    /// Up volume columns (45% alpha).
    pub volume_up: Color,
    /// Down volume columns (45% alpha).
    pub volume_down: Color,
    /// Alert price line and tag fill.
    pub alert: Color,
    /// Text on an alert tag.
    pub alert_label: Color,
    /// Default drawing and study stroke.
    pub drawing: Color,
    /// Selected drawing outline and handles.
    pub selection: Color,
    /// Resize handle interior.
    pub handle_fill: Color,
    /// Measure-tool rectangle fill.
    pub measure_fill: Color,
    /// Up colour in colour-blind-safe mode.
    pub up_alt: Color,
    /// Down colour in colour-blind-safe mode.
    pub down_alt: Color,
}

/// Feed state colours (foreground and chip tint).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeedColors {
    /// Live feed foreground.
    pub live: Color,
    /// Live feed chip background.
    pub live_subtle: Color,
    /// Reconnecting feed foreground.
    pub reconnecting: Color,
    /// Reconnecting chip background.
    pub reconnecting_subtle: Color,
    /// Stale feed foreground.
    pub stale: Color,
    /// Stale chip background.
    pub stale_subtle: Color,
    /// Delayed feed foreground.
    pub delayed: Color,
    /// Delayed chip background.
    pub delayed_subtle: Color,
    /// Offline feed foreground.
    pub offline: Color,
    /// Offline chip background.
    pub offline_subtle: Color,
    /// Replay foreground.
    pub replay: Color,
    /// Replay chip background.
    pub replay_subtle: Color,
}

/// Spacing scale (logical DIPs, 2/4 base grid).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    /// 2 DIP.
    pub xxs: f32,
    /// 4 DIP (inline gaps, focus gutter).
    pub xs: f32,
    /// 8 DIP.
    pub sm: f32,
    /// 12 DIP.
    pub md: f32,
    /// 16 DIP.
    pub lg: f32,
    /// 20 DIP.
    pub xl: f32,
    /// 24 DIP.
    pub xxl: f32,
    /// 32 DIP.
    pub xxxl: f32,
    /// 48 DIP.
    pub xxxxl: f32,
}

/// Control, shell and overlay size tokens (logical DIPs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    /// Top bar height (40).
    pub topbar_height: f32,
    /// Status strip height (24).
    pub statusbar_height: f32,
    /// Top bar text/icon button height (28).
    pub toolbar_button: f32,
    /// Right tool rail width (44).
    pub rail_width: f32,
    /// Rail button size (32).
    pub rail_button: f32,
    /// Default watchlist width (248).
    pub watchlist_width: f32,
    /// Default row height (28).
    pub row_default: f32,
    /// Tree row height (24).
    pub row_tree: f32,
    /// Compact control height (24).
    pub control_sm: f32,
    /// Default control height (28).
    pub control_md: f32,
    /// Large control height (36).
    pub control_lg: f32,
    /// Minimum text button width (72).
    pub button_min_width: f32,
    /// Checkbox / radio glyph size (16).
    pub checkbox: f32,
    /// Toggle width (32).
    pub toggle_w: f32,
    /// Toggle height (18).
    pub toggle_h: f32,
    /// Toggle knob diameter (14).
    pub toggle_knob: f32,
    /// Tab strip height (32).
    pub tab_height: f32,
    /// Minimum tab width (80).
    pub tab_min_width: f32,
    /// Scrollbar lane width (10).
    pub scrollbar: f32,
    /// Scrollbar thumb thickness (6).
    pub scrollbar_thumb: f32,
    /// Minimum scrollbar thumb length (32).
    pub scrollbar_min_thumb: f32,
    /// Small dialog width (400).
    pub dialog_sm: f32,
    /// Medium dialog width (520).
    pub dialog_md: f32,
    /// Large dialog width (680).
    pub dialog_lg: f32,
    /// Extra-large dialog width (760).
    pub dialog_xl: f32,
    /// Dialog maximum height as a fraction of window height (0.85).
    pub dialog_max_height_fraction: f32,
    /// Dialog horizontal padding (20).
    pub dialog_padding_x: f32,
    /// Dialog header height (52).
    pub dialog_header: f32,
    /// Dialog footer minimum height (60).
    pub dialog_footer_min: f32,
    /// Command palette width (640).
    pub palette_width: f32,
    /// Command palette minimum width (480).
    pub palette_min_width: f32,
    /// Palette search row height (44).
    pub palette_input_row: f32,
    /// Palette result row height (36).
    pub palette_row: f32,
    /// Palette section header height (28).
    pub palette_section_header: f32,
    /// Palette footer height (28).
    pub palette_footer: f32,
    /// Palette maximum height (440).
    pub palette_max_height: f32,
    /// Tooltip maximum width (280).
    pub tooltip_max_width: f32,
    /// Toast width (360).
    pub toast_width: f32,
    /// Toast offset from window edges (12).
    pub toast_offset: f32,
    /// Splitter visual thickness (6).
    pub splitter: f32,
    /// Splitter hit thickness (8).
    pub splitter_hit: f32,
    /// Menu / popup row height (28).
    pub menu_row: f32,
    /// Menu / popup padding (4).
    pub menu_padding: f32,
    /// Minimum logical window width (1024).
    pub window_min_width: f32,
    /// Minimum logical window height (640).
    pub window_min_height: f32,
}

/// Corner radii (logical DIPs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    /// 2 DIP (badges, scrollbar thumb).
    pub xs: f32,
    /// 4 DIP (buttons, inputs, selects, menu items, row highlights).
    pub sm: f32,
    /// 6 DIP (popovers, menus, palette, tooltips, toasts, cards).
    pub md: f32,
    /// 8 DIP (dialogs).
    pub lg: f32,
    /// Fully rounded.
    pub pill: f32,
}

/// Stroke widths (logical DIPs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strokes {
    /// 1 DIP hairline.
    pub hairline: f32,
    /// 2 DIP emphasis (selection bar, tab underline, focus ring layers).
    pub emphasis: f32,
    /// 1.5 DIP default series stroke.
    pub series: f32,
}

/// Motion tokens (milliseconds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    /// Hover/press instant.
    pub instant_ms: i64,
    /// Fast indicator changes (80 ms).
    pub fast_ms: i64,
    /// Toast fade (5000 ms).
    pub toast_dwell_ms: i64,
    /// Toast dwell with an Undo/action (8000 ms).
    pub toast_dwell_action_ms: i64,
    /// Tooltip hover / focus dwell (400 ms).
    pub tooltip_delay_ms: i64,
    /// One spinner revolution (900 ms).
    pub spinner_period_ms: i64,
    /// Caret blink half-period (530 ms).
    pub caret_blink_ms: i64,
    /// Double-click window (400 ms).
    pub double_click_ms: i64,
}

/// Font families used by the toolkit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fonts {
    /// UI font family (regular text below 20 DIP and headings).
    pub ui: &'static str,
    /// Monospace family (diagnostics, identifiers).
    pub mono: &'static str,
}

impl Fonts {
    /// System font stack used in v1: Segoe UI and Consolas (present on Windows 10 and 11).
    pub const DEFAULT: Self = Self {
        ui: "Segoe UI",
        mono: "Consolas",
    };
}

/// Typography scale tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeScale {
    /// Caption 11 DIP, line height 14, weight 500.
    pub caption: TypeTokenSpec,
    /// Small 12 DIP, line height 16, weight 400.
    pub small: TypeTokenSpec,
    /// Small strong 12 DIP, line height 16, weight 600.
    pub small_strong: TypeTokenSpec,
    /// Body 13 DIP, line height 18, weight 400.
    pub body: TypeTokenSpec,
    /// Body strong 13 DIP, line height 18, weight 600.
    pub body_strong: TypeTokenSpec,
    /// Title small 15 DIP, line height 20, weight 600.
    pub title_sm: TypeTokenSpec,
    /// Title 18 DIP, line height 24, weight 600.
    pub title: TypeTokenSpec,
    /// Heading 22 DIP, line height 28, weight 600.
    pub heading: TypeTokenSpec,
    /// Mono 12 DIP, line height 16, weight 400 (monospace family).
    pub mono: TypeTokenSpec,
}

/// Size, line height and weight of one typography token (logical DIPs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeTokenSpec {
    /// Font size in logical DIPs.
    pub size: f32,
    /// Line height in logical DIPs.
    pub line_height: f32,
    /// Numeric weight (400, 500, 600).
    pub weight: u16,
}

/// Complete design-token theme.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// Which built-in palette this is.
    pub kind: ThemeKind,
    /// Surface colours.
    pub surfaces: Surfaces,
    /// Border colours.
    pub borders: Borders,
    /// Text colours.
    pub text: TextColors,
    /// Accent colours.
    pub accent: AccentColors,
    /// Focus ring colours.
    pub focus: FocusColors,
    /// Status colours.
    pub status: StatusColors,
    /// Chart colours.
    pub chart: ChartColors,
    /// Feed state colours.
    pub feed: FeedColors,
    /// Study / overlay series palette (8 slots).
    pub series: [Color; 8],
    /// Font families.
    pub fonts: Fonts,
    /// Typography scale.
    pub type_scale: TypeScale,
    /// Spacing scale.
    pub spacing: Spacing,
    /// Control and shell sizes.
    pub sizes: Sizes,
    /// Corner radii.
    pub radii: Radii,
    /// Stroke widths.
    pub strokes: Strokes,
    /// Motion timings.
    pub motion: Motion,
}

const TYPE_SCALE: TypeScale = TypeScale {
    caption: TypeTokenSpec {
        size: 11.0,
        line_height: 14.0,
        weight: 500,
    },
    small: TypeTokenSpec {
        size: 12.0,
        line_height: 16.0,
        weight: 400,
    },
    small_strong: TypeTokenSpec {
        size: 12.0,
        line_height: 16.0,
        weight: 600,
    },
    body: TypeTokenSpec {
        size: 13.0,
        line_height: 18.0,
        weight: 400,
    },
    body_strong: TypeTokenSpec {
        size: 13.0,
        line_height: 18.0,
        weight: 600,
    },
    title_sm: TypeTokenSpec {
        size: 15.0,
        line_height: 20.0,
        weight: 600,
    },
    title: TypeTokenSpec {
        size: 18.0,
        line_height: 24.0,
        weight: 600,
    },
    heading: TypeTokenSpec {
        size: 22.0,
        line_height: 28.0,
        weight: 600,
    },
    mono: TypeTokenSpec {
        size: 12.0,
        line_height: 16.0,
        weight: 400,
    },
};

const SPACING: Spacing = Spacing {
    xxs: 2.0,
    xs: 4.0,
    sm: 8.0,
    md: 12.0,
    lg: 16.0,
    xl: 20.0,
    xxl: 24.0,
    xxxl: 32.0,
    xxxxl: 48.0,
};

const SIZES: Sizes = Sizes {
    topbar_height: 40.0,
    statusbar_height: 24.0,
    toolbar_button: 28.0,
    rail_width: 44.0,
    rail_button: 32.0,
    watchlist_width: 248.0,
    row_default: 28.0,
    row_tree: 24.0,
    control_sm: 24.0,
    control_md: 28.0,
    control_lg: 36.0,
    button_min_width: 72.0,
    checkbox: 16.0,
    toggle_w: 32.0,
    toggle_h: 18.0,
    toggle_knob: 14.0,
    tab_height: 32.0,
    tab_min_width: 80.0,
    scrollbar: 10.0,
    scrollbar_thumb: 6.0,
    scrollbar_min_thumb: 32.0,
    dialog_sm: 400.0,
    dialog_md: 520.0,
    dialog_lg: 680.0,
    dialog_xl: 760.0,
    dialog_max_height_fraction: 0.85,
    dialog_padding_x: 20.0,
    dialog_header: 52.0,
    dialog_footer_min: 60.0,
    palette_width: 640.0,
    palette_min_width: 480.0,
    palette_input_row: 44.0,
    palette_row: 36.0,
    palette_section_header: 28.0,
    palette_footer: 28.0,
    palette_max_height: 440.0,
    tooltip_max_width: 280.0,
    toast_width: 360.0,
    toast_offset: 12.0,
    splitter: 6.0,
    splitter_hit: 8.0,
    menu_row: 28.0,
    menu_padding: 4.0,
    window_min_width: 1024.0,
    window_min_height: 640.0,
};

const RADII: Radii = Radii {
    xs: 2.0,
    sm: 4.0,
    md: 6.0,
    lg: 8.0,
    pill: 999.0,
};

const STROKES: Strokes = Strokes {
    hairline: 1.0,
    emphasis: 2.0,
    series: 1.5,
};

const MOTION: Motion = Motion {
    instant_ms: 0,
    fast_ms: 80,
    toast_dwell_ms: 5000,
    toast_dwell_action_ms: 8000,
    tooltip_delay_ms: 400,
    spinner_period_ms: 900,
    caret_blink_ms: 530,
    double_click_ms: 400,
};

impl Theme {
    /// Returns the built-in theme for `kind`.
    pub fn for_kind(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Dark => Self::dark(),
            ThemeKind::Light => Self::light(),
            ThemeKind::HighContrastDark => Self::high_contrast_dark(),
            ThemeKind::HighContrastLight => Self::high_contrast_light(),
        }
    }

    fn base(kind: ThemeKind) -> Self {
        Self {
            kind,
            surfaces: Surfaces {
                canvas: Color::BLACK,
                panel: Color::BLACK,
                raised: Color::BLACK,
                input: Color::BLACK,
                hover: Color::BLACK,
                active: Color::BLACK,
                selected: Color::BLACK,
                scrim: Color::BLACK,
            },
            borders: Borders {
                subtle: Color::BLACK,
                default: Color::BLACK,
                strong: Color::BLACK,
            },
            text: TextColors {
                primary: Color::BLACK,
                secondary: Color::BLACK,
                muted: Color::BLACK,
                disabled: Color::BLACK,
                on_accent: Color::BLACK,
            },
            accent: AccentColors {
                default: Color::BLACK,
                hover: Color::BLACK,
                active: Color::BLACK,
                text: Color::BLACK,
                subtle: Color::BLACK,
            },
            focus: FocusColors {
                inner: Color::BLACK,
                ring: Color::BLACK,
            },
            status: StatusColors {
                danger: Color::BLACK,
                warning: Color::BLACK,
                success: Color::BLACK,
                info: Color::BLACK,
            },
            chart: ChartColors {
                background: Color::BLACK,
                grid_major: Color::BLACK,
                grid_minor: Color::BLACK,
                axis_line: Color::BLACK,
                axis_text: Color::BLACK,
                crosshair: Color::BLACK,
                crosshair_label_bg: Color::BLACK,
                crosshair_label_text: Color::BLACK,
                up: Color::BLACK,
                down: Color::BLACK,
                neutral: Color::BLACK,
                up_label: Color::BLACK,
                down_label: Color::BLACK,
                volume_up: Color::BLACK,
                volume_down: Color::BLACK,
                alert: Color::BLACK,
                alert_label: Color::BLACK,
                drawing: Color::BLACK,
                selection: Color::BLACK,
                handle_fill: Color::BLACK,
                measure_fill: Color::BLACK,
                up_alt: Color::BLACK,
                down_alt: Color::BLACK,
            },
            feed: FeedColors {
                live: Color::BLACK,
                live_subtle: Color::BLACK,
                reconnecting: Color::BLACK,
                reconnecting_subtle: Color::BLACK,
                stale: Color::BLACK,
                stale_subtle: Color::BLACK,
                delayed: Color::BLACK,
                delayed_subtle: Color::BLACK,
                offline: Color::BLACK,
                offline_subtle: Color::BLACK,
                replay: Color::BLACK,
                replay_subtle: Color::BLACK,
            },
            series: [Color::BLACK; 8],
            fonts: Fonts::DEFAULT,
            type_scale: TYPE_SCALE,
            spacing: SPACING,
            sizes: SIZES,
            radii: RADII,
            strokes: STROKES,
            motion: MOTION,
        }
    }

    /// Built-in dark theme (default).
    pub fn dark() -> Self {
        let mut theme = Self::base(ThemeKind::Dark);
        theme.surfaces = Surfaces {
            canvas: hex(0x0D1117),
            panel: hex(0x131920),
            raised: hex(0x1A222C),
            input: hex(0x0F141B),
            hover: hex(0x1F2935),
            active: hex(0x283545),
            selected: hex(0x123C49),
            scrim: hexa(0x05070A9E),
        };
        theme.borders = Borders {
            subtle: hex(0x222C38),
            default: hex(0x2E3A49),
            strong: hex(0x647A93),
        };
        theme.text = TextColors {
            primary: hex(0xE8EEF5),
            secondary: hex(0xA9B6C6),
            muted: hex(0x95A4B7),
            disabled: hex(0x5E6E82),
            on_accent: hex(0x04202A),
        };
        theme.accent = AccentColors {
            default: hex(0x2BB3C7),
            hover: hex(0x45C4D6),
            active: hex(0x1E9FB2),
            text: hex(0x5ED0E0),
            subtle: hex(0x12363F),
        };
        theme.focus = FocusColors {
            inner: hex(0xFFFFFF),
            ring: hex(0x39B8FF),
        };
        theme.status = StatusColors {
            danger: hex(0xFF6B72),
            warning: hex(0xF2B544),
            success: hex(0x2FBF8F),
            info: hex(0x5EB0FF),
        };
        theme.chart = ChartColors {
            background: hex(0x0D1117),
            grid_major: hex(0x2C3B4C),
            grid_minor: hex(0x1B2532),
            axis_line: hex(0x2E3A49),
            axis_text: hex(0x95A4B6),
            crosshair: hex(0x8FA0B3),
            crosshair_label_bg: hex(0xE8EEF5),
            crosshair_label_text: hex(0x0D1117),
            up: hex(0x2FBF8F),
            down: hex(0xF0616D),
            neutral: hex(0x9AA7B8),
            up_label: hex(0x04202A),
            down_label: hex(0x230507),
            volume_up: hexa(0x2FBF8F73),
            volume_down: hexa(0xF0616D73),
            alert: hex(0xF2B544),
            alert_label: hex(0x231800),
            drawing: hex(0xA9B6C6),
            selection: hex(0x2BB3C7),
            handle_fill: hex(0x0D1117),
            measure_fill: hexa(0x2BB3C72E),
            up_alt: hex(0x4C9AFF),
            down_alt: hex(0xFF9F43),
        };
        theme.feed = FeedColors {
            live: hex(0x2FBF8F),
            live_subtle: hex(0x173432),
            reconnecting: hex(0xF5C542),
            reconnecting_subtle: hex(0x373525),
            stale: hex(0xF08A3C),
            stale_subtle: hex(0x362B24),
            delayed: hex(0xC9A0FF),
            delayed_subtle: hex(0x302F44),
            offline: hex(0xFF6B72),
            offline_subtle: hex(0x39262D),
            replay: hex(0x5EB0FF),
            replay_subtle: hex(0x1F3144),
        };
        theme.series = [
            hex(0x4EA8FF),
            hex(0xF5A524),
            hex(0xC792EA),
            hex(0x3FD0C9),
            hex(0xFF7EB6),
            hex(0xA6D15B),
            hex(0xFF8A4C),
            hex(0x9CA9FF),
        ];
        theme
    }

    /// Built-in light theme.
    pub fn light() -> Self {
        let mut theme = Self::base(ThemeKind::Light);
        theme.surfaces = Surfaces {
            canvas: hex(0xF2F5F8),
            panel: hex(0xFFFFFF),
            raised: hex(0xFFFFFF),
            input: hex(0xFFFFFF),
            hover: hex(0xEDF2F7),
            active: hex(0xE1E8F0),
            selected: hex(0xD3EDF3),
            scrim: hexa(0x0B152066),
        };
        theme.borders = Borders {
            subtle: hex(0xE1E7EE),
            default: hex(0xC3CEDA),
            strong: hex(0x768899),
        };
        theme.text = TextColors {
            primary: hex(0x101923),
            secondary: hex(0x435267),
            muted: hex(0x58697D),
            disabled: hex(0x93A1B1),
            on_accent: hex(0xFFFFFF),
        };
        theme.accent = AccentColors {
            default: hex(0x0D7B8F),
            hover: hex(0x0A6878),
            active: hex(0x085866),
            text: hex(0x0B6C7E),
            subtle: hex(0xDDF2F6),
        };
        theme.focus = FocusColors {
            inner: hex(0x0B1520),
            ring: hex(0x0D7B8F),
        };
        theme.status = StatusColors {
            danger: hex(0xC22633),
            warning: hex(0x9A6200),
            success: hex(0x0B7C57),
            info: hex(0x0B62B8),
        };
        theme.chart = ChartColors {
            background: hex(0xFFFFFF),
            grid_major: hex(0xC6D0DB),
            grid_minor: hex(0xE6EBF1),
            axis_line: hex(0xC3CEDA),
            axis_text: hex(0x48586B),
            crosshair: hex(0x5F6F82),
            crosshair_label_bg: hex(0x101923),
            crosshair_label_text: hex(0xFFFFFF),
            up: hex(0x0B7C57),
            down: hex(0xC42B3A),
            neutral: hex(0x5A6A7E),
            up_label: hex(0xFFFFFF),
            down_label: hex(0xFFFFFF),
            volume_up: hexa(0x0B7C5773),
            volume_down: hexa(0xC42B3A73),
            alert: hex(0x9A6200),
            alert_label: hex(0xFFFFFF),
            drawing: hex(0x435267),
            selection: hex(0x0D7B8F),
            handle_fill: hex(0xFFFFFF),
            measure_fill: hexa(0x0D7B8F2E),
            up_alt: hex(0x0B5FC0),
            down_alt: hex(0xB35200),
        };
        theme.feed = FeedColors {
            live: hex(0x0A7452),
            live_subtle: hex(0xE2EEEA),
            reconnecting: hex(0x7A5B00),
            reconnecting_subtle: hex(0xEFEBE0),
            stale: hex(0xA34800),
            stale_subtle: hex(0xF4E9E0),
            delayed: hex(0x6336B8),
            delayed_subtle: hex(0xECE7F6),
            offline: hex(0xBC1F2D),
            offline_subtle: hex(0xF7E4E6),
            replay: hex(0x0A57A6),
            replay_subtle: hex(0xE2EBF4),
        };
        theme.series = [
            hex(0x1064C4),
            hex(0x9A5B00),
            hex(0x6B3FC4),
            hex(0x0A7C7A),
            hex(0xB0246E),
            hex(0x4E7A0F),
            hex(0xB4400F),
            hex(0x3F4DB8),
        ];
        theme
    }

    /// Built-in high-contrast dark theme.
    pub fn high_contrast_dark() -> Self {
        let mut theme = Self::base(ThemeKind::HighContrastDark);
        theme.surfaces = Surfaces {
            canvas: hex(0x000000),
            panel: hex(0x000000),
            raised: hex(0x000000),
            input: hex(0x000000),
            hover: hex(0x1F1F1F),
            active: hex(0x333333),
            selected: hex(0x003B46),
            scrim: hexa(0x000000CC),
        };
        theme.borders = Borders {
            subtle: hex(0x8C8C8C),
            default: hex(0xFFFFFF),
            strong: hex(0xFFFFFF),
        };
        theme.text = TextColors {
            primary: hex(0xFFFFFF),
            secondary: hex(0xF2F2F2),
            muted: hex(0xD6D6D6),
            disabled: hex(0xA6A6A6),
            on_accent: hex(0x000000),
        };
        theme.accent = AccentColors {
            default: hex(0xFFD400),
            hover: hex(0xFFE066),
            active: hex(0xE6BF00),
            text: hex(0xFFD400),
            subtle: hex(0x3D3300),
        };
        theme.focus = FocusColors {
            inner: hex(0x000000),
            ring: hex(0x00E5FF),
        };
        theme.status = StatusColors {
            danger: hex(0xFF8080),
            warning: hex(0xFFD400),
            success: hex(0x3DFFA8),
            info: hex(0x66CCFF),
        };
        theme.chart = ChartColors {
            background: hex(0x000000),
            grid_major: hex(0x8C8C8C),
            grid_minor: hex(0x000000),
            axis_line: hex(0xFFFFFF),
            axis_text: hex(0xFFFFFF),
            crosshair: hex(0xFFFFFF),
            crosshair_label_bg: hex(0xFFFFFF),
            crosshair_label_text: hex(0x000000),
            up: hex(0x3DFFA8),
            down: hex(0xFF7A7A),
            neutral: hex(0xFFFFFF),
            up_label: hex(0x032117),
            down_label: hex(0x290505),
            volume_up: hexa(0x3DFFA880),
            volume_down: hexa(0xFF7A7A80),
            alert: hex(0xFFD400),
            alert_label: hex(0x000000),
            drawing: hex(0xFFFFFF),
            selection: hex(0x00E5FF),
            handle_fill: hex(0x000000),
            measure_fill: hexa(0x00E5FF4D),
            up_alt: hex(0x66CCFF),
            down_alt: hex(0xFFA24D),
        };
        theme.feed = FeedColors {
            live: hex(0x3DFFA8),
            live_subtle: hex(0x000000),
            reconnecting: hex(0xFFD400),
            reconnecting_subtle: hex(0x000000),
            stale: hex(0xFFA24D),
            stale_subtle: hex(0x000000),
            delayed: hex(0xD9B8FF),
            delayed_subtle: hex(0x000000),
            offline: hex(0xFF8080),
            offline_subtle: hex(0x000000),
            replay: hex(0x66CCFF),
            replay_subtle: hex(0x000000),
        };
        theme.series = [
            hex(0xFFD400),
            hex(0x00E5FF),
            hex(0xFF8AE2),
            hex(0x7DFF9B),
            hex(0xFFA24D),
            hex(0x9DB8FF),
            hex(0xFF6B6B),
            hex(0xFFFFFF),
        ];
        theme
    }

    /// Built-in high-contrast light theme.
    pub fn high_contrast_light() -> Self {
        let mut theme = Self::base(ThemeKind::HighContrastLight);
        theme.surfaces = Surfaces {
            canvas: hex(0xFFFFFF),
            panel: hex(0xFFFFFF),
            raised: hex(0xFFFFFF),
            input: hex(0xFFFFFF),
            hover: hex(0xEBEBEB),
            active: hex(0xD9D9D9),
            selected: hex(0xCCE5F5),
            scrim: hexa(0xFFFFFFCC),
        };
        theme.borders = Borders {
            subtle: hex(0x6E6E6E),
            default: hex(0x000000),
            strong: hex(0x000000),
        };
        theme.text = TextColors {
            primary: hex(0x000000),
            secondary: hex(0x1A1A1A),
            muted: hex(0x3D3D3D),
            disabled: hex(0x595959),
            on_accent: hex(0xFFFFFF),
        };
        theme.accent = AccentColors {
            default: hex(0x003D99),
            hover: hex(0x002E73),
            active: hex(0x00265E),
            text: hex(0x003D99),
            subtle: hex(0xD9E8F9),
        };
        theme.focus = FocusColors {
            inner: hex(0xFFFFFF),
            ring: hex(0xB3001B),
        };
        theme.status = StatusColors {
            danger: hex(0xA80016),
            warning: hex(0x7A4B00),
            success: hex(0x00623A),
            info: hex(0x00427A),
        };
        theme.chart = ChartColors {
            background: hex(0xFFFFFF),
            grid_major: hex(0x6E6E6E),
            grid_minor: hex(0xFFFFFF),
            axis_line: hex(0x000000),
            axis_text: hex(0x000000),
            crosshair: hex(0x000000),
            crosshair_label_bg: hex(0x000000),
            crosshair_label_text: hex(0xFFFFFF),
            up: hex(0x006B3C),
            down: hex(0xB3001B),
            neutral: hex(0x000000),
            up_label: hex(0xFFFFFF),
            down_label: hex(0xFFFFFF),
            volume_up: hexa(0x006B3C80),
            volume_down: hexa(0xB3001B80),
            alert: hex(0x7A4B00),
            alert_label: hex(0xFFFFFF),
            drawing: hex(0x000000),
            selection: hex(0xB3001B),
            handle_fill: hex(0xFFFFFF),
            measure_fill: hexa(0xB3001B4D),
            up_alt: hex(0x00427A),
            down_alt: hex(0x8A3B00),
        };
        theme.feed = FeedColors {
            live: hex(0x00623A),
            live_subtle: hex(0xFFFFFF),
            reconnecting: hex(0x6B4A00),
            reconnecting_subtle: hex(0xFFFFFF),
            stale: hex(0x8A3B00),
            stale_subtle: hex(0xFFFFFF),
            delayed: hex(0x4B2A8F),
            delayed_subtle: hex(0xFFFFFF),
            offline: hex(0xA80016),
            offline_subtle: hex(0xFFFFFF),
            replay: hex(0x00427A),
            replay_subtle: hex(0xFFFFFF),
        };
        theme.series = [
            hex(0x003D99),
            hex(0x8A3B00),
            hex(0x6B1F8A),
            hex(0x00623A),
            hex(0xB3001B),
            hex(0x00427A),
            hex(0x5A4600),
            hex(0x3F3F3F),
        ];
        theme
    }

    /// True when this is a high-contrast theme.
    pub fn is_high_contrast(&self) -> bool {
        self.kind.is_high_contrast()
    }

    /// Returns the typography token spec for `token`.
    pub fn type_spec(&self, token: TypeToken) -> TypeTokenSpec {
        match token {
            TypeToken::Caption => self.type_scale.caption,
            TypeToken::Small => self.type_scale.small,
            TypeToken::SmallStrong => self.type_scale.small_strong,
            TypeToken::Body => self.type_scale.body,
            TypeToken::BodyStrong => self.type_scale.body_strong,
            TypeToken::TitleSm => self.type_scale.title_sm,
            TypeToken::Title => self.type_scale.title,
            TypeToken::Heading => self.type_scale.heading,
            TypeToken::Mono => self.type_scale.mono,
        }
    }

    /// Builds the physical-pixel [`ochart_text::TextStyle`] for `token`.
    ///
    /// `size_px = size_dip * dpi_scale * text_scale`.
    pub fn text_style(&self, token: TypeToken, dpi_scale: f32, text_scale: f32) -> TextStyle {
        let spec = self.type_spec(token);
        let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
            dpi_scale
        } else {
            1.0
        };
        let text_scale = if text_scale.is_finite() && text_scale > 0.0 {
            text_scale
        } else {
            1.0
        };
        let family = match token {
            TypeToken::Mono => self.fonts.mono,
            _ => self.fonts.ui,
        };
        TextStyle {
            family: family.to_owned(),
            size_px: spec.size * scale * text_scale,
            weight: spec.weight,
            italic: false,
        }
    }

    /// Line height of `token` in logical DIPs including text scaling.
    pub fn line_height(&self, token: TypeToken, text_scale: f32) -> f32 {
        let spec = self.type_spec(token);
        let text_scale = if text_scale.is_finite() && text_scale > 0.0 {
            text_scale
        } else {
            1.0
        };
        spec.line_height * text_scale
    }

    /// Status colour for a semantic status kind.
    pub fn status_color(&self, kind: StatusKind) -> Color {
        match kind {
            StatusKind::Info => self.status.info,
            StatusKind::Success => self.status.success,
            StatusKind::Warning => self.status.warning,
            StatusKind::Error => self.status.danger,
        }
    }

    /// Fill colour for a primary action in the given interaction state.
    pub fn accent_fill(&self, hovered: bool, pressed: bool) -> Color {
        if pressed {
            self.accent.active
        } else if hovered {
            self.accent.hover
        } else {
            self.accent.default
        }
    }

    /// Text colour drawn on a status-coloured fill (danger buttons, status bars).
    pub fn text_on_status(&self, kind: StatusKind) -> Color {
        match self.kind {
            ThemeKind::Light | ThemeKind::HighContrastLight => {
                if kind == StatusKind::Warning {
                    self.text.primary
                } else {
                    hex(0xFFFFFF)
                }
            }
            ThemeKind::Dark => hex(0x0B1118),
            ThemeKind::HighContrastDark => self.text.on_accent,
        }
    }
}

/// Typography scale token names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TypeToken {
    /// Caption 11 DIP / 500.
    Caption,
    /// Small 12 DIP / 400.
    Small,
    /// Small strong 12 DIP / 600.
    SmallStrong,
    /// Body 13 DIP / 400.
    Body,
    /// Body strong 13 DIP / 600.
    BodyStrong,
    /// Title small 15 DIP / 600.
    TitleSm,
    /// Title 18 DIP / 600.
    Title,
    /// Heading 22 DIP / 600.
    Heading,
    /// Monospace 12 DIP / 400.
    Mono,
}

/// Semantic status kinds used for toasts, progress and badges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatusKind {
    /// Informational (accent / info colour).
    Info,
    /// Success.
    Success,
    /// Warning.
    Warning,
    /// Error / danger.
    Error,
}

impl StatusKind {
    /// Role of a toast: errors are announced assertively and persist until dismissed.
    pub const fn is_error(self) -> bool {
        matches!(self, Self::Error)
    }
}

/// WCAG 2.x relative luminance of an opaque colour (straight alpha ignored).
pub fn relative_luminance(color: Color) -> f32 {
    fn channel(value: u8) -> f32 {
        let srgb = f32::from(value) / 255.0;
        if srgb <= 0.04045 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// WCAG 2.x contrast ratio between two opaque colours (`1.0` to `21.0`).
pub fn contrast_ratio(foreground: Color, background: Color) -> f32 {
    let a = relative_luminance(foreground);
    let b = relative_luminance(background);
    let (lighter, darker) = if a >= b { (a, b) } else { (b, a) };
    (lighter + 0.05) / (darker + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(theme: &Theme, name: &str, fg: Color, bg: Color, minimum: f32) {
        let ratio = contrast_ratio(fg, bg);
        assert!(
            ratio >= minimum,
            "{} ({:?}): contrast {:.2} < {:.2} for {name}",
            theme.kind.id(),
            theme.kind,
            ratio,
            minimum
        );
    }

    fn check_theme(theme: &Theme, minimum_text: f32, minimum_hc_text: f32) {
        let text_min = if theme.is_high_contrast() {
            minimum_hc_text
        } else {
            minimum_text
        };
        let s = &theme.surfaces;
        let t = &theme.text;
        check(
            theme,
            "text.primary on bg.panel",
            t.primary,
            s.panel,
            text_min,
        );
        check(
            theme,
            "text.primary on bg.selected",
            t.primary,
            s.selected,
            text_min,
        );
        check(
            theme,
            "text.secondary on bg.panel",
            t.secondary,
            s.panel,
            text_min,
        );
        check(
            theme,
            "text.secondary on bg.selected",
            t.secondary,
            s.selected,
            text_min,
        );
        check(theme, "text.muted on bg.panel", t.muted, s.panel, text_min);
        check(theme, "text.muted on bg.hover", t.muted, s.hover, text_min);
        check(
            theme,
            "text.muted on bg.selected",
            t.muted,
            s.selected,
            text_min,
        );
        check(
            theme,
            "text.muted on bg.canvas",
            t.muted,
            s.canvas,
            text_min,
        );
        check(
            theme,
            "accent.text on bg.panel",
            theme.accent.text,
            s.panel,
            text_min,
        );
        check(
            theme,
            "accent.text on bg.selected",
            theme.accent.text,
            s.selected,
            text_min,
        );
        check(
            theme,
            "accent.text on accent.subtle",
            theme.accent.text,
            theme.accent.subtle,
            text_min,
        );
        check(
            theme,
            "text.on_accent on accent.default",
            t.on_accent,
            theme.accent.default,
            text_min,
        );
        check(
            theme,
            "text.on_accent on accent.hover",
            t.on_accent,
            theme.accent.hover,
            text_min,
        );
        check(
            theme,
            "text.on_accent on accent.active",
            t.on_accent,
            theme.accent.active,
            text_min,
        );

        check(
            theme,
            "border.strong vs bg.panel",
            theme.borders.strong,
            s.panel,
            3.0,
        );
        check(
            theme,
            "border.strong vs bg.raised",
            theme.borders.strong,
            s.raised,
            3.0,
        );
        check(
            theme,
            "border.strong vs bg.hover",
            theme.borders.strong,
            s.hover,
            3.0,
        );
        check(
            theme,
            "focus.ring vs bg.panel",
            theme.focus.ring,
            s.panel,
            if theme.is_high_contrast() { 7.0 } else { 3.0 },
        );
        check(
            theme,
            "focus.ring vs bg.raised",
            theme.focus.ring,
            s.raised,
            3.0,
        );
        check(
            theme,
            "focus.ring vs bg.selected",
            theme.focus.ring,
            s.selected,
            3.0,
        );
        check(
            theme,
            "focus.ring vs chart.background",
            theme.focus.ring,
            theme.chart.background,
            3.0,
        );
        if theme.is_high_contrast() {
            // HC focus ring: focus.inner equals the panel surface (a 2px separator); the visible
            // indicator is the outer focus.ring tested above.
            assert_eq!(
                theme.focus.inner, s.panel,
                "HC focus.inner equals the panel surface"
            );
        } else {
            check(
                theme,
                "focus.inner vs bg.panel",
                theme.focus.inner,
                s.panel,
                3.0,
            );
            check(
                theme,
                "focus.inner vs bg.selected",
                theme.focus.inner,
                s.selected,
                3.0,
            );
        }

        let c = &theme.chart;
        let mark_min = 3.0;
        check(
            theme,
            "chart.up vs chart.background",
            c.up,
            c.background,
            mark_min,
        );
        check(
            theme,
            "chart.down vs chart.background",
            c.down,
            c.background,
            mark_min,
        );
        check(
            theme,
            "chart.neutral vs chart.background",
            c.neutral,
            c.background,
            mark_min,
        );
        check(
            theme,
            "chart.up.alt vs chart.background",
            c.up_alt,
            c.background,
            3.0,
        );
        check(
            theme,
            "chart.down.alt vs chart.background",
            c.down_alt,
            c.background,
            3.0,
        );
        check(theme, "chart.up.label on chart.up", c.up_label, c.up, 4.5);
        check(
            theme,
            "chart.down.label on chart.down",
            c.down_label,
            c.down,
            4.5,
        );
        check(
            theme,
            "chart.alert.label on chart.alert",
            c.alert_label,
            c.alert,
            4.5,
        );
        check(
            theme,
            "chart.axis.text vs chart.background",
            c.axis_text,
            c.background,
            4.5,
        );
        check(
            theme,
            "chart.crosshair vs chart.background",
            c.crosshair,
            c.background,
            3.0,
        );
        check(
            theme,
            "crosshair.label.text on label.bg",
            c.crosshair_label_text,
            c.crosshair_label_bg,
            4.5,
        );
        for (index, color) in theme.series.iter().enumerate() {
            let ratio = contrast_ratio(*color, c.background);
            assert!(
                ratio >= 3.0,
                "{} series.{} contrast {:.2} < 3.0",
                theme.kind.id(),
                index + 1,
                ratio
            );
        }

        let status_min = if theme.is_high_contrast() { 7.0 } else { 4.5 };
        for (name, color) in [
            ("status.danger", theme.status.danger),
            ("status.warning", theme.status.warning),
            ("status.success", theme.status.success),
            ("status.info", theme.status.info),
        ] {
            check(theme, name, color, s.panel, status_min);
        }

        for (name, fg, subtle) in [
            ("live", theme.feed.live, theme.feed.live_subtle),
            (
                "reconnecting",
                theme.feed.reconnecting,
                theme.feed.reconnecting_subtle,
            ),
            ("stale", theme.feed.stale, theme.feed.stale_subtle),
            ("delayed", theme.feed.delayed, theme.feed.delayed_subtle),
            ("offline", theme.feed.offline, theme.feed.offline_subtle),
            ("replay", theme.feed.replay, theme.feed.replay_subtle),
        ] {
            check(
                theme,
                &format!("feed.{name} on bg.panel"),
                fg,
                s.panel,
                text_min,
            );
            check(theme, &format!("feed.{name} on chip"), fg, subtle, text_min);
        }
    }

    #[test]
    fn dark_and_light_meet_contrast_targets() {
        check_theme(&Theme::dark(), 4.5, 4.5);
        check_theme(&Theme::light(), 4.5, 4.5);
    }

    #[test]
    fn high_contrast_themes_meet_their_targets() {
        check_theme(&Theme::high_contrast_dark(), 7.0, 7.0);
        check_theme(&Theme::high_contrast_light(), 7.0, 7.0);
    }

    #[test]
    fn token_values_mirror_the_design_table() {
        let dark = Theme::dark();
        assert_eq!(dark.surfaces.canvas, hex(0x0D1117));
        assert_eq!(dark.surfaces.raised, hex(0x1A222C));
        assert_eq!(dark.surfaces.scrim, hexa(0x05070A9E));
        assert_eq!(dark.accent.default, hex(0x2BB3C7));
        assert_eq!(dark.focus.ring, hex(0x39B8FF));
        assert_eq!(dark.chart.up, hex(0x2FBF8F));
        assert_eq!(dark.chart.volume_up, hexa(0x2FBF8F73));
        assert_eq!(dark.feed.live_subtle, hex(0x173432));
        assert_eq!(dark.series[7], hex(0x9CA9FF));
        let light = Theme::light();
        assert_eq!(light.surfaces.canvas, hex(0xF2F5F8));
        assert_eq!(light.text.primary, hex(0x101923));
        assert_eq!(light.borders.strong, hex(0x768899));
        assert_eq!(light.surfaces.scrim, hexa(0x0B152066));
        let hc_dark = Theme::high_contrast_dark();
        assert_eq!(hc_dark.accent.default, hex(0xFFD400));
        assert_eq!(hc_dark.focus.ring, hex(0x00E5FF));
        assert_eq!(hc_dark.chart.grid_minor, hc_dark.chart.background);
        assert_eq!(hc_dark.focus.inner, hc_dark.surfaces.panel);
        let hc_light = Theme::high_contrast_light();
        assert_eq!(hc_light.accent.default, hex(0x003D99));
        assert_eq!(hc_light.focus.ring, hex(0xB3001B));
        assert_eq!(hc_light.surfaces.scrim, hexa(0xFFFFFFCC));
        assert_eq!(hc_light.focus.inner, hc_light.surfaces.panel);
    }

    #[test]
    fn theme_kind_round_trips_and_scales() {
        for kind in [
            ThemeKind::Dark,
            ThemeKind::Light,
            ThemeKind::HighContrastDark,
            ThemeKind::HighContrastLight,
        ] {
            assert_eq!(ThemeKind::from_id(kind.id()), Some(kind));
            assert_eq!(kind.theme().kind, kind);
            assert_eq!(ThemeKind::default(), ThemeKind::Dark);
        }
        assert_eq!(ThemeKind::from_id("nope"), None);
        assert!(ThemeKind::HighContrastDark.is_high_contrast());
        assert!(!ThemeKind::Light.is_high_contrast());

        let theme = Theme::dark();
        let style = theme.text_style(TypeToken::Body, 1.5, 1.0);
        assert!((style.size_px - 19.5).abs() < 1e-4);
        assert_eq!(style.weight, 400);
        assert_eq!(style.family, "Segoe UI");
        let mono = theme.text_style(TypeToken::Mono, 2.0, 1.25);
        assert_eq!(mono.family, "Consolas");
        assert!((mono.size_px - 30.0).abs() < 1e-4);
        assert!((theme.line_height(TypeToken::Title, 2.0) - 48.0).abs() < 1e-4);
        assert_eq!(
            theme.text_style(TypeToken::Body, f32::NAN, -1.0).size_px,
            13.0
        );
        assert_eq!(theme.status_color(StatusKind::Error), theme.status.danger);
        assert_eq!(theme.accent_fill(true, true), theme.accent.active);
        assert_eq!(theme.accent_fill(true, false), theme.accent.hover);
        assert_eq!(theme.accent_fill(false, false), theme.accent.default);
        assert!(StatusKind::Error.is_error());
        assert!(!StatusKind::Info.is_error());
        let _ = theme.text_on_status(StatusKind::Error);
        assert!(contrast_ratio(Color::WHITE, Color::BLACK) > 20.9);
    }
}

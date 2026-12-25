//! CPU reference golden snapshots for the UI toolkit.
//!
//! Every scene drives the toolkit headlessly for a few frames (synthetic pointer/key events where
//! a scene shows hover, focus, selection or open overlays), rasterizes the resulting display
//! list with `Renderer` + `RenderTextBridge(BitmapTextRasterizer)` + the CPU reference rasterizer
//! and compares the PNG byte-for-byte and pixel-for-pixel against `tests/goldens/<name>.png`.
//! Regenerate intentionally with `OCHART_BLESS_GOLDENS=1 cargo test -p ochart-ui --test goldens
//! --locked` and inspect every changed image before committing.

mod common;

use common::{Harness, check_golden, ctrl};
use ochart_platform::{Key, Modifiers};
use ochart_render::Color;
use ochart_ui::{
    BuiltinIcon, CommandSpec, EmptyStateOptions, FrameStyle, Insets, MenuItemOptions, ModalOptions,
    NumericInputOptions, SliderOptions, StatusKind, TextInputOptions, Theme, ThemeKind,
    ToastOptions, TypeToken, UiFrame, VirtualListConfig, id,
};

// ----- shared application scenes --------------------------------------------------------

fn app_menu_items(ui: &mut UiFrame<'_>) {
    ui.menu_item(id("menu.modified"), "Modified only", Some("Ctrl+M"));
    ui.menu_item_with(
        id("menu.disabled"),
        MenuItemOptions::new("Import (read-only)").enabled(false),
    );
    ui.menu_separator();
    ui.menu_item_with(
        id("menu.grid"),
        MenuItemOptions::new("Show grid").checked(true),
    );
    ui.menu_item_with(
        id("menu.delete"),
        MenuItemOptions::new("Delete workspace").danger(),
    );
}

fn title_logo(ui: &mut UiFrame<'_>) {
    ui.custom(18.0, 18.0, |p| {
        p.rounded_rect(
            0.0,
            0.0,
            18.0,
            18.0,
            4.0,
            Some(Color::rgb(43, 179, 199)),
            None,
        );
        p.line(5.0, 5.0, 5.0, 13.0, Color::rgb(4, 32, 42), 1.5);
        p.fill_rect(3.5, 7.0, 3.0, 4.0, Color::rgb(4, 32, 42));
        p.line(12.0, 4.0, 12.0, 14.0, Color::rgb(4, 32, 42), 1.5);
        p.fill_rect(10.5, 6.0, 3.0, 5.0, Color::rgb(4, 32, 42));
    });
}

/// Paints a miniature candlestick chart inside a custom painter (theme aware).
fn chart_canvas(ui: &mut UiFrame<'_>, width: f32, height: f32) {
    let theme = ui.theme().clone();
    let colors = ChartPalette {
        grid: theme.chart.grid_major,
        grid_minor: theme.chart.grid_minor,
        up: theme.chart.up,
        down: theme.chart.down,
        neutral: theme.chart.neutral,
        background: theme.chart.background,
        alert: theme.chart.alert,
        alert_label: theme.chart.alert_label,
        axis_text: theme.chart.axis_text,
        handle: theme.chart.handle_fill,
        font_muted: theme.text.muted,
        high_contrast: theme.is_high_contrast(),
    };
    ui.custom(width, height, move |p| {
        let (w, h) = p.size();
        // horizontal grid lines + price labels
        for row in 0..5 {
            let y = 6.0 + (h - 16.0) * (row as f32) / 4.0;
            p.line(
                0.0,
                y,
                w - 40.0,
                y,
                if row % 2 == 0 {
                    colors.grid
                } else {
                    colors.grid_minor
                },
                1.0,
            );
            p.text(
                w - 36.0,
                y - 6.0,
                &format!("{}", 64_300 - row * 100),
                TypeToken::Caption,
                colors.axis_text,
            );
        }
        // volume lane
        let base_y = h - 8.0;
        let volume_h = (h * 0.16).max(10.0);
        let step = (w - 60.0) / 22.0;
        let opens: [f32; 12] = [
            64_040.0, 64_060.0, 64_030.0, 64_080.0, 64_130.0, 64_110.0, 64_150.0, 64_190.0,
            64_170.0, 64_210.0, 64_230.0, 64_200.0,
        ];
        let closes: [f32; 12] = [
            64_070.0, 64_040.0, 64_090.0, 64_140.0, 64_120.0, 64_160.0, 64_200.0, 64_180.0,
            64_220.0, 64_240.0, 64_210.0, 64_231.0,
        ];
        let highs: [f32; 12] = [
            64_090.0, 64_075.0, 64_105.0, 64_155.0, 64_140.0, 64_180.0, 64_215.0, 64_195.0,
            64_235.0, 64_255.0, 64_230.0, 64_250.0,
        ];
        let lows: [f32; 12] = [
            64_020.0, 64_025.0, 64_020.0, 64_070.0, 64_100.0, 64_105.0, 64_140.0, 64_165.0,
            64_160.0, 64_200.0, 64_195.0, 64_195.0,
        ];
        let price_y = |price: f32| -> f32 {
            let top = 64_300.0_f32;
            let low = 64_000.0_f32;
            6.0 + (top - price) / (top - low) * (h - 16.0 - volume_h)
        };
        for (i, _) in opens.iter().enumerate() {
            let x = 8.0 + (i as f32) * step + step * 0.5;
            let up = closes[i] >= opens[i];
            let color = if (closes[i] - opens[i]).abs() < 1.0 {
                colors.neutral
            } else if up {
                colors.up
            } else {
                colors.down
            };
            let high = price_y(highs[i]);
            let low = price_y(lows[i]);
            let open = price_y(opens[i]);
            let close = price_y(closes[i]);
            let body_top = open.min(close);
            let body_h = (open - close).abs().max(2.0);
            let body_w = (step * 0.6).max(4.0);
            let stroke = if colors.high_contrast { 2.0 } else { 1.0 };
            p.line(x, high, x, low, color, stroke);
            if up {
                p.rounded_rect(
                    x - body_w * 0.5,
                    body_top,
                    body_w,
                    body_h,
                    0.0,
                    Some(colors.background),
                    Some((stroke, color)),
                );
            } else {
                p.fill_rect(x - body_w * 0.5, body_top, body_w, body_h, color);
            }
            // volume bar
            let vh = volume_h * (0.35 + 0.55 * ((i * 7) % 5 + 1) as f32 / 5.0);
            let vcolor = if up { colors.up } else { colors.down };
            p.fill_rect(
                x - body_w * 0.5,
                base_y - vh,
                body_w,
                vh,
                vcolor.with_alpha(if colors.high_contrast { 128 } else { 90 }),
            );
            // wick caps for volume align ignored
            let _ = base_y;
        }
        // last price line and alert line
        let last_y = price_y(64_231.5);
        p.line(
            0.0,
            last_y,
            w - 40.0,
            last_y,
            colors.up,
            if colors.high_contrast { 2.0 } else { 1.0 },
        );
        let alert_y = price_y(64_250.0);
        p.line(0.0, alert_y, w - 40.0, alert_y, colors.alert, 1.0);
        for x in (0..((w - 40.0) as i32)).step_by(8) {
            p.fill_rect(x as f32, alert_y, 4.0, 1.5, colors.alert);
        }
        // last price tag
        p.rounded_rect(
            w - 40.0,
            last_y - 7.0,
            40.0,
            14.0,
            2.0,
            Some(colors.up),
            None,
        );
        p.text(
            w - 37.0,
            last_y - 6.0,
            "64,231",
            TypeToken::Caption,
            Color::rgb(4, 32, 42),
        );
        // alert tag
        p.rounded_rect(
            w - 40.0,
            alert_y - 14.0,
            40.0,
            13.0,
            2.0,
            Some(colors.alert),
            None,
        );
        p.text(
            w - 37.0,
            alert_y - 13.0,
            "ALERT",
            TypeToken::Caption,
            colors.alert_label,
        );
        let _ = (colors.handle, colors.font_muted);
    });
}

struct ChartPalette {
    grid: Color,
    grid_minor: Color,
    up: Color,
    down: Color,
    neutral: Color,
    background: Color,
    alert: Color,
    alert_label: Color,
    axis_text: Color,
    handle: Color,
    font_muted: Color,
    high_contrast: bool,
}

const WATCH_SYMBOLS: [(&str, &str, &str); 40] = [
    ("BTC/USDT", "64,231", "+0.18%"),
    ("ETH/USDT", "3182.4", "-0.42%"),
    ("SOL/USDT", "142.07", "+1.07%"),
    ("BNB/USDT", "592.10", "-0.11%"),
    ("XRP/USDT", "2.4180", "+0.64%"),
    ("ADA/USDT", "0.9820", "-0.20%"),
    ("DOGE/USDT", "0.3145", "+2.40%"),
    ("AVAX/USDT", "38.270", "-1.22%"),
    ("DOT/USDT", "7.2450", "+0.31%"),
    ("LINK/USDT", "22.840", "-0.57%"),
    ("LTC/USDT", "104.30", "+0.09%"),
    ("ATOM/USDT", "8.9120", "-0.75%"),
    ("UNI/USDT", "12.440", "+0.55%"),
    ("NEAR/USDT", "5.3820", "+1.82%"),
    ("APT/USDT", "11.770", "-0.30%"),
    ("ARB/USDT", "1.0240", "+0.90%"),
    ("OP/USDT", "2.4150", "-0.62%"),
    ("FIL/USDT", "5.9100", "+0.12%"),
    ("INJ/USDT", "26.350", "+3.10%"),
    ("SUI/USDT", "3.8120", "-0.88%"),
    ("TIA/USDT", "7.9050", "+0.41%"),
    ("SEI/USDT", "0.5730", "-1.05%"),
    ("PEPE/USDT", "0.0010", "+4.70%"),
    ("WIF/USDT", "3.0270", "-2.11%"),
    ("AAVE/USDT", "312.40", "+0.72%"),
    ("MKR/USDT", "1840.0", "-0.25%"),
    ("RUNE/USDT", "5.4220", "+1.20%"),
    ("ETC/USDT", "29.800", "-0.14%"),
    ("BCH/USDT", "512.30", "+0.33%"),
    ("XLM/USDT", "0.4210", "-0.45%"),
    ("TRX/USDT", "0.2431", "+0.07%"),
    ("ALGO/USDT", "0.3512", "-0.60%"),
    ("VET/USDT", "0.0521", "+0.95%"),
    ("ICP/USDT", "12.800", "-0.18%"),
    ("HBAR/USDT", "0.288", "+1.31%"),
    ("GRT/USDT", "0.2450", "-0.84%"),
    ("SAND/USDT", "0.6120", "+0.22%"),
    ("MANA/USDT", "0.5855", "-0.37%"),
    ("CHZ/USDT", "0.0942", "+0.66%"),
    ("CRV/USDT", "0.7810", "-1.12%"),
];

fn watchlist_panel(ui: &mut UiFrame<'_>, selected: Option<usize>, count: usize) {
    ui.panel_fill(id("watchlist"), |ui| {
        ui.row(id("watchlist.header"), |ui| {
            ui.label_strong("Watchlist");
            ui.spacer();
            ui.caption("40 SYMBOLS");
        });
        let cfg = VirtualListConfig::new(24.0, count)
            .selected(selected)
            .overscan(3);
        ui.virtual_list(id("watchlist.list"), cfg, |ui, index| {
            let (symbol, last, _change) = WATCH_SYMBOLS[index % WATCH_SYMBOLS.len()];
            ui.label_strong(symbol);
            ui.spacer();
            ui.label(last);
        });
    });
}

fn shell_scene(ui: &mut UiFrame<'_>, watchlist_selected: Option<usize>) {
    let theme = ui.theme().clone();
    ui.stack(id("root"), |ui| {
        ui.page(
            id("app"),
            0.0,
            |ui| {
                ui.toolbar(id("topbar"), |ui| {
                    title_logo(ui);
                    ui.label_strong("OChart");
                    ui.spacer();
                    ui.dropdown_with(
                        id("timeframe"),
                        &["1m", "5m", "15m", "1h", "4h", "1d"],
                        0,
                        ochart_ui::DropdownOptions::new()
                            .width(56.0)
                            .label("Timeframe"),
                    );
                    ui.text_input_with(
                        id("symbol.search"),
                        TextInputOptions::new("Search...")
                            .width(150.0)
                            .label("Search symbol"),
                    );
                    ui.primary_button(id("add.symbol"), "Add symbol");
                    ui.icon_button(id("settings"), BuiltinIcon::Gear, "Settings");
                });
            },
            |ui| {
                ui.split_h(
                    id("shell.split"),
                    240.0,
                    120.0,
                    300.0,
                    |ui| watchlist_panel(ui, watchlist_selected, 40),
                    |ui| {
                        ui.column_fill(id("main"), 8.0, |ui| {
                            ui.frame_box_fill(
                                id("chart.card"),
                                FrameStyle::new()
                                    .fill(theme.chart.background)
                                    .border(
                                        if theme.is_high_contrast() { 2.0 } else { 1.0 },
                                        theme.borders.default,
                                    )
                                    .radius(theme.radii.md)
                                    .padding(Insets::all(10.0))
                                    .gap(6.0),
                                |ui| {
                                    ui.row_centered(id("chart.header"), 8.0, |ui| {
                                        ui.label_strong("BTC/USDT");
                                        ui.label_secondary("Binance 1m");
                                        ui.spacer();
                                        ui.styled_text(
                                            "+0.18%",
                                            TypeToken::SmallStrong,
                                            theme.chart.up,
                                        );
                                    });
                                    ui.row_centered(id("chart.header2"), 8.0, |ui| {
                                        ui.styled_text(
                                            "O 64,118 H 64,250 L 64,050 C 64,231",
                                            TypeToken::Caption,
                                            theme.text.secondary,
                                        );
                                        ui.spacer();
                                        ui.styled_text(
                                            "SMA 20  64,102",
                                            TypeToken::Caption,
                                            theme.accent.text,
                                        );
                                    });
                                    chart_canvas(ui, 331.0, 202.0);
                                },
                            );
                            ui.row_centered(id("chart.options"), 12.0, |ui| {
                                ui.checkbox(id("opt.volume"), true, "Volume");
                                ui.toggle(id("opt.autoscale"), true, "Auto scale");
                                ui.spacer();
                                ui.caption("UTC");
                            });
                        });
                    },
                );
            },
            |ui| {
                ui.status_bar(id("status"), |ui| {
                    ui.styled_text("LIVE", TypeToken::Caption, theme.status.success);
                    ui.label_secondary("Binance | BTC/USDT | 1m");
                    ui.spacer();
                    ui.caption("Delay 0.0s | 14:32:05 UTC");
                });
            },
        );
    });
}

fn render_shell(theme_kind: ThemeKind, name: &str) {
    let mut h = Harness::with_theme(Theme::for_kind(theme_kind), 600.0, 360.0);
    let mut selected: Option<usize> = Some(2);
    // Select the third watchlist row with a click so it is focused and highlighted.
    let out = h.frame(|ui| shell_scene(ui, selected));
    let list = out.find(id("watchlist.list")).expect("list").bounds;
    h.click_at(list.x + 80.0, list.y + 24.0 * 2.0 + 12.0);
    let out = h.frame(|ui| shell_scene(ui, selected));
    selected = h.ui.list_selected(id("watchlist.list"));
    assert_eq!(selected, Some(2));
    let image = h.render_validated(&out);
    assert_eq!((image.width, image.height), (600, 360));
    check_golden(name, &image);
}

#[test]
fn golden_shell_dark() {
    render_shell(ThemeKind::Dark, "shell_dark");
}

#[test]
fn golden_shell_light() {
    render_shell(ThemeKind::Light, "shell_light");
}

#[test]
fn golden_shell_high_contrast_dark() {
    render_shell(ThemeKind::HighContrastDark, "shell_high_contrast_dark");
}

#[test]
fn golden_shell_high_contrast_light() {
    render_shell(ThemeKind::HighContrastLight, "shell_high_contrast_light");
}

// ----- modal dialog ---------------------------------------------------------------------

fn modal_background(ui: &mut UiFrame<'_>) {
    ui.stack(id("root"), |ui| {
        ui.page(
            id("app"),
            0.0,
            |ui| {
                ui.toolbar(id("topbar"), |ui| {
                    title_logo(ui);
                    ui.label_strong("OChart");
                    ui.spacer();
                    ui.button(id("bg.import"), "Import");
                    ui.button(id("bg.export"), "Export");
                    ui.icon_button(id("bg.settings"), BuiltinIcon::Gear, "Settings");
                });
            },
            |ui| {
                ui.column(id("body"), |ui| {
                    ui.label_strong("Workspace");
                    ui.label_secondary("BTC/USDT | 1m | Binance");
                    ui.checkbox(id("bg.alerts"), true, "Price alerts");
                    ui.toggle(id("bg.sound"), false, "Sound");
                });
            },
            |ui| {
                ui.status_bar(id("status"), |ui| {
                    ui.label_secondary("LIVE");
                    ui.spacer();
                    ui.caption("UTC 14:32:05");
                });
            },
        );
    });
}

#[test]
fn golden_modal_dialog() {
    let mut h = Harness::new(480.0, 340.0);
    let build = |ui: &mut UiFrame<'_>| {
        modal_background(ui);
        ui.modal_with(
            id("settings.dialog"),
            ModalOptions::new("Settings").width(360.0),
            |ui| {
                ui.label_secondary("Appearance");
                ui.checkbox(id("settings.contrast"), true, "Use system high contrast");
                ui.toggle(id("settings.motion"), true, "Reduce motion");
                ui.radio_group(id("settings.theme"), &["Dark", "Light", "System"], 0);
                ui.row(id("settings.footer"), |ui| {
                    ui.spacer();
                    ui.button(id("settings.cancel"), "Cancel");
                    ui.primary_button(id("settings.apply"), "Apply");
                });
            },
        );
    };
    let _ = h.frame(build);
    let _ = h.frame(build);
    let out = h.frame(build);
    assert_eq!(out.focused, Some(id("settings.contrast")));
    check_golden("modal_dialog", &h.render_validated(&out));
}

// ----- command palette ------------------------------------------------------------------

fn register_palette_commands(h: &mut Harness) {
    h.ui.register_command(
        CommandSpec::new("import", "Import data...")
            .with_shortcut_str("Ctrl+Shift+I")
            .expect("shortcut"),
    );
    h.ui.register_command(
        CommandSpec::new("settings", "Open Settings")
            .with_shortcut_str("Ctrl+,")
            .expect("shortcut"),
    );
    h.ui.register_command(
        CommandSpec::new("save", "Save snapshot")
            .with_shortcut_str("Ctrl+S")
            .expect("shortcut"),
    );
    h.ui.register_command(
        CommandSpec::new("about", "About OChart")
            .with_shortcut_str("F1")
            .expect("shortcut"),
    );
    h.ui.register_command(
        CommandSpec::new("export", "Export chart as PNG...")
            .with_shortcut_str("Ctrl+E")
            .expect("shortcut"),
    );
    h.ui.register_command(
        CommandSpec::new("toggle.watchlist", "Toggle watchlist")
            .with_shortcut_str("Ctrl+B")
            .expect("shortcut"),
    );
    h.ui.register_command(
        CommandSpec::new("toggle.theme", "Toggle light / dark theme")
            .with_shortcut_str("Ctrl+Shift+T")
            .expect("shortcut"),
    );
}

#[test]
fn golden_command_palette() {
    let mut h = Harness::new(560.0, 380.0);
    register_palette_commands(&mut h);
    let build = |ui: &mut UiFrame<'_>| {
        modal_background(ui);
        ui.panel(id("welcome"), |ui| {
            ui.subheading("Welcome to OChart");
            ui.label_secondary("Press Ctrl+K to open the command palette.");
        });
    };
    let _ = h.frame(build);
    h.key(Key::Char('k'), ctrl());
    let _ = h.frame(build);
    h.text("togg");
    let _ = h.frame(build);
    h.key(Key::Down, Modifiers::NONE);
    let out = h.frame(build);
    assert!(out.palette_open);
    check_golden("command_palette", &h.render_validated(&out));
}

// ----- text input selection -------------------------------------------------------------

#[test]
fn golden_text_input_selection() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel(id("alert.form"), |ui| {
            ui.subheading("Create alert");
            ui.label_secondary("Symbol");
            ui.text_input_with(
                id("alert.symbol"),
                TextInputOptions::new("e.g. BTC/USDT").fill(),
            );
            ui.row_centered(id("row2"), 8.0, |ui| {
                ui.numeric_input_with(
                    id("alert.price"),
                    64_500.0,
                    NumericInputOptions::new()
                        .range(0.0, 1_000_000.0)
                        .step(10.0)
                        .decimals(2)
                        .width(170.0),
                );
                ui.dropdown_with(
                    id("alert.dir"),
                    &["Crosses above", "Crosses below"],
                    0,
                    ochart_ui::DropdownOptions::new().width(168.0),
                );
            });
            ui.row_centered(id("row3"), 12.0, |ui| {
                ui.checkbox(id("alert.enabled"), true, "Enabled");
                ui.toggle(id("alert.sound"), true, "Sound");
                ui.spacer();
                ui.button(id("alert.cancel"), "Cancel");
            });
        });
    }
    let mut h = Harness::new(480.0, 260.0);
    h.ui.set_text(id("alert.symbol"), "BTC/USDT");
    let _ = h.frame(scene);
    // Tab focuses the first field (caret at the end of "BTC/USDT"); Shift+Left selects "USDT".
    h.key(Key::Tab, Modifiers::NONE);
    let _ = h.frame(scene);
    for _ in 0..4 {
        h.key(Key::Left, Modifiers::NONE.with_shift());
        let _ = h.frame(scene);
    }
    let out = h.frame(scene);
    assert_eq!(out.focused, Some(id("alert.symbol")));
    check_golden("text_input_selection", &h.render_validated(&out));
}

// ----- tabs, slider, progress, spinner --------------------------------------------------

#[test]
fn golden_tabs() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel(id("settings.panel"), |ui| {
            ui.tabs(
                id("settings.tabs"),
                &[
                    "General",
                    "Appearance",
                    "Chart",
                    "Data & Feeds",
                    "Shortcuts",
                ],
                1,
            );
            ui.label_secondary("Theme, motion and text size apply immediately.");
            ui.checkbox(id("app.animations"), true, "Enable interface animations");
            ui.toggle(id("app.system"), true, "Follow Windows contrast theme");
            ui.slider_with(
                id("app.textsize"),
                1.25,
                1.0,
                2.0,
                0.05,
                SliderOptions::new().label("Text size").width(170.0),
            );
            ui.row_centered(id("app.progress.row"), 12.0, |ui| {
                ui.spinner(id("app.spinner"), Some("Loading fonts..."));
                ui.progress(id("app.progress"), 0.65, Some("65%"));
            });
        });
    }
    let mut h = Harness::new(680.0, 300.0);
    let _ = h.frame(scene);
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(scene);
    assert_eq!(out.focused, Some(id("settings.tabs")));
    check_golden("tabs", &h.render_validated(&out));
}

// ----- dropdown open --------------------------------------------------------------------

#[test]
fn golden_dropdown_open() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel_fill(id("chart.toolbar"), |ui| {
            ui.row_centered(id("row"), 8.0, |ui| {
                ui.label("Timeframe");
                ui.dropdown_with(
                    id("tf"),
                    &["1m", "5m", "15m", "30m", "1h", "4h", "1d", "1w"],
                    2,
                    ochart_ui::DropdownOptions::new()
                        .width(84.0)
                        .label("Timeframe"),
                );
                ui.toggle(id("tf.live"), true, "Live");
            });
            ui.label_secondary("Select the candle interval for the active pane.");
            ui.row(id("row2"), |ui| {
                ui.checkbox(id("tf.volume"), true, "Show volume");
                ui.spacer();
                ui.button(id("tf.cancel"), "Cancel");
                ui.primary_button(id("tf.apply"), "Apply");
            });
        });
    }
    let mut h = Harness::new(480.0, 320.0);
    let out = h.frame(scene);
    let tf = out.find(id("tf")).expect("tf").bounds;
    h.click_at(tf.x + 20.0, tf.y + tf.h * 0.5);
    let _ = h.frame(scene);
    h.key(Key::Down, Modifiers::NONE);
    let out = h.frame(scene);
    assert!(
        out.find(id("tf"))
            .expect("tf")
            .state
            .contains(ochart_ui::StateFlags::EXPANDED)
    );
    check_golden("dropdown_open", &h.render_validated(&out));
}

// ----- tooltip --------------------------------------------------------------------------

#[test]
fn golden_tooltip() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.stack(id("root"), |ui| {
            ui.column_fill(id("app"), 0.0, |ui| {
                ui.toolbar(id("bar"), |ui| {
                    ui.tooltip("Refresh market data", |ui| {
                        ui.icon_button(id("btn.refresh"), BuiltinIcon::Refresh, "Refresh");
                    });
                    ui.icon_button(id("btn.bell"), BuiltinIcon::Bell, "Alerts");
                    ui.icon_button(id("btn.gear"), BuiltinIcon::Gear, "Settings");
                    ui.spacer();
                    ui.label_secondary("Hover icons for tooltips");
                });
                ui.column(id("content"), |ui| {
                    ui.panel(id("card"), |ui| {
                        ui.subheading("Tooltip dwell");
                        ui.label_secondary("Tooltips appear after 400 ms of hover or keyboard focus and hide on press, scroll or Escape.");
                        ui.slider_with(id("dwell"), 0.4, 0.0, 1.0, 0.05, SliderOptions::new().label("Dwell").width(160.0));
                    });
                });
            });
        });
    }
    let mut h = Harness::new(480.0, 260.0);
    h.time_ms = 0;
    let out = h.frame(scene);
    let refresh = out.find(id("btn.refresh")).expect("refresh").bounds;
    h.mouse_move(refresh.x + refresh.w * 0.5, refresh.y + refresh.h * 0.5);
    let _ = h.frame(scene);
    h.time_ms = 520;
    let out = h.frame(scene);
    let mut tips = Vec::new();
    out.semantics_root()
        .expect("root")
        .find_all(ochart_ui::Role::ToolTip, &mut tips);
    assert_eq!(tips.len(), 1);
    check_golden("tooltip", &h.render_validated(&out));
}

// ----- virtual list (1000 rows) ---------------------------------------------------------

#[test]
fn golden_virtual_list() {
    fn scene(ui: &mut UiFrame<'_>) {
        let theme = ui.theme().clone();
        ui.panel_fill(id("wl"), |ui| {
            ui.row_centered(id("wl.header"), 8.0, |ui| {
                ui.label_strong("Watchlist");
                ui.spacer();
                ui.caption("1,000 SYMBOLS");
            });
            ui.row_centered(id("wl.columns"), 8.0, |ui| {
                ui.caption("SYMBOL");
                ui.spacer();
                ui.caption("LAST");
                ui.caption("CHG%");
            });
            let cfg = VirtualListConfig::new(28.0, 1000).overscan(4);
            ui.virtual_list(id("wl.list"), cfg, |ui, index| {
                let up = index % 3 != 1;
                ui.label_strong(&format!("SYM{index:04}"));
                ui.custom(36.0, 16.0, move |p| {
                    let mut points = Vec::new();
                    for step in 0..8 {
                        let x = 1.0 + step as f32 * 4.8;
                        let wave =
                            ((index as f32 * 0.7 + step as f32 * 1.3).sin() * 0.5 + 0.5) * 10.0;
                        points.push((x, 14.0 - wave));
                    }
                    let color = if up { theme.chart.up } else { theme.chart.down };
                    p.polyline(&points, color, 1.5, false);
                });
                ui.spacer();
                ui.label(&format!("{:05}.{:02}", 100 + index % 900, index % 100));
                ui.styled_text(
                    &format!(
                        "{}{}.{:02}%",
                        if up { "+" } else { "-" },
                        1 + index % 5,
                        (index * 7) % 100
                    ),
                    TypeToken::Body,
                    if up { theme.chart.up } else { theme.chart.down },
                );
            });
        });
    }
    let mut h = Harness::new(480.0, 360.0);
    let _ = h.frame(scene);
    h.ui.set_scroll_offset(id("wl.list"), 28.0 * 500.0);
    let out = h.frame(scene);
    let list = out.find(id("wl.list")).expect("list").bounds;
    // Click the fourth visible row (index 503) to select and focus the list.
    h.click_at(list.x + 90.0, list.y + 28.0 * 3.0 + 14.0);
    let _ = h.frame(scene);
    let out = h.frame(scene);
    assert_eq!(h.ui.list_selected(id("wl.list")), Some(503));
    check_golden("virtual_list", &h.render_validated(&out));
}

// ----- toasts ---------------------------------------------------------------------------

#[test]
fn golden_toast() {
    fn scene(ui: &mut UiFrame<'_>) {
        modal_background(ui);
        ui.panel(id("panel"), |ui| {
            ui.subheading("Workspace");
            ui.label_secondary(
                "Three stacked toasts: success with Undo, info and a persistent error.",
            );
        });
        ui.toast(
            id("toast.saved"),
            ToastOptions::success("Workspace saved", "Snapshot written to disk")
                .action(id("toast.undo"), "Undo"),
        );
        ui.toast(
            id("toast.live"),
            ToastOptions::info(
                "Connected",
                "Binance BTC/USDT 1m live feed is delivering ticks.",
            ),
        );
        ui.toast(
            id("toast.error"),
            ToastOptions::error(
                "Import failed",
                "Line 12: invalid price \"abc\" in column Close.",
            ),
        );
    }
    let mut h = Harness::new(500.0, 320.0);
    h.time_ms = 1_000;
    let _ = h.frame(scene);
    let out = h.frame(scene);
    let group = out.find(id("toast.saved")).expect("toast");
    assert_eq!(group.role, ochart_ui::Role::Group);
    check_golden("toast", &h.render_validated(&out));
    let _ = StatusKind::Info;
}

// ----- empty state ----------------------------------------------------------------------

#[test]
fn golden_empty_state() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.stack(id("root"), |ui| {
            ui.page(
                id("app"),
                0.0,
                |ui| {
                    ui.toolbar(id("bar"), |ui| {
                        title_logo(ui);
                        ui.label_strong("OChart");
                        ui.spacer();
                        ui.icon_button(id("bar.gear"), BuiltinIcon::Gear, "Settings");
                    });
                },
                |ui| {
                    ui.panel_fill(id("watchlist"), |ui| {
                        ui.row(id("wl.header"), |ui| {
                            ui.label_strong("Watchlist");
                            ui.spacer();
                            ui.caption("EMPTY");
                        });
                        ui.empty_state(
                            id("wl.empty"),
                            EmptyStateOptions::new(
                                BuiltinIcon::Chart,
                                "No symbols yet",
                                "Add a symbol to your watchlist to start tracking markets and live prices.",
                            )
                            .action(id("wl.add"), "Add symbol"),
                        );
                    });
                },
                |ui| {
                    ui.status_bar(id("status"), |ui| {
                        ui.label_secondary("OFFLINE");
                        ui.spacer();
                        ui.caption("No data loaded");
                    });
                },
            );
        });
    }
    let mut h = Harness::new(480.0, 320.0);
    let _ = h.frame(scene);
    h.key(Key::Tab, Modifiers::NONE);
    let _ = h.frame(scene);
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(scene);
    assert_eq!(out.focused, Some(id("wl.add")));
    check_golden("empty_state", &h.render_validated(&out));
}

// ----- menu button open -----------------------------------------------------------------

#[test]
fn golden_menu() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel(id("panel"), |ui| {
            ui.row(id("row"), |ui| {
                ui.menu_button(id("file.menu"), "File", app_menu_items);
                ui.button(id("edit"), "Edit");
                ui.button(id("view"), "View");
            });
            ui.label_secondary("Popup menu: raised surface, check glyph, shortcut hints, disabled and danger items.");
            ui.row(id("row2"), |ui| {
                ui.radio_group(id("menu.radio"), &["Every crossing", "Once"], 0);
                ui.checkbox(id("menu.notify"), true, "Notification");
                ui.toggle(id("menu.sound"), true, "Sound");
            });
        });
    }
    let mut h = Harness::new(500.0, 300.0);
    let _ = h.frame(scene);
    let out = h.frame(scene);
    let menu = out.find(id("file.menu")).expect("menu").bounds;
    h.click_at(menu.x + 20.0, menu.y + menu.h * 0.5);
    let out = h.frame(scene);
    assert!(out.find(id("file.menu").child("popup")).is_some());
    check_golden("menu", &h.render_validated(&out));
}

// ----- custom painter in a scrolled area & dropdown inside a modal ----------------------

#[test]
fn golden_scroll_custom() {
    fn scene(ui: &mut UiFrame<'_>) {
        let theme = ui.theme().clone();
        ui.panel_fill(id("p"), |ui| {
            ui.scroll_area(id("scroll"), |ui| {
                ui.label_strong("Custom painter in a scrolled area");
                for i in 0..3 {
                    ui.button(id(&format!("top{i}")), "Row");
                }
                ui.custom_with_id(id("art"), 260.0, 56.0, move |p| {
                    p.rounded_rect(
                        0.0,
                        0.0,
                        260.0,
                        56.0,
                        4.0,
                        Some(theme.chart.background),
                        Some((1.0, theme.borders.default)),
                    );
                    let bars = [18.0, 30.0, 22.0, 44.0, 36.0, 50.0, 28.0, 40.0];
                    for (i, h) in bars.iter().enumerate() {
                        let x = 8.0 + i as f32 * 20.0;
                        p.fill_rect(
                            x,
                            52.0 - h,
                            12.0,
                            *h,
                            if i % 2 == 0 {
                                theme.chart.up
                            } else {
                                theme.chart.down
                            },
                        );
                    }
                    p.polyline(
                        &[
                            (8.0, 30.0),
                            (60.0, 18.0),
                            (110.0, 26.0),
                            (160.0, 10.0),
                            (220.0, 16.0),
                        ],
                        theme.accent.text,
                        1.5,
                        false,
                    );
                    p.text(
                        184.0,
                        4.0,
                        "SPARK",
                        TypeToken::Caption,
                        theme.text.secondary,
                    );
                });
                for i in 0..4 {
                    ui.button(id(&format!("bottom{i}")), "Bottom row");
                }
            });
        });
    }
    let mut h = Harness::new(360.0, 260.0);
    let _ = h.frame(scene);
    h.ui.set_scroll_offset(id("scroll"), 48.0);
    let out = h.frame(scene);
    check_golden("scroll_custom", &h.render_validated(&out));
}

#[test]
fn golden_modal_dropdown() {
    fn scene(open: bool, selected: usize, ui: &mut UiFrame<'_>) {
        ui.panel_fill(id("bg"), |ui| {
            ui.label("Background");
        });
        if open {
            ui.modal(id("dlg"), "Alert", |ui| {
                ui.row_centered(id("dlg.row"), 8.0, |ui| {
                    ui.label("Condition");
                    ui.dropdown_with(
                        id("dlg.dir"),
                        &["Crosses above", "Crosses below", "Either direction"],
                        selected,
                        ochart_ui::DropdownOptions::new().width(180.0),
                    );
                });
                ui.custom_with_id(id("dlg.art"), 300.0, 24.0, |p| {
                    p.fill_rect(0.0, 0.0, 300.0, 24.0, Color::rgb(18, 54, 63));
                    p.text(
                        8.0,
                        5.0,
                        "Alert preview: BTC/USDT above 64,500.00",
                        TypeToken::Caption,
                        Color::rgb(94, 208, 224),
                    );
                });
                ui.row(id("dlg.footer"), |ui| {
                    ui.spacer();
                    ui.button(id("dlg.cancel"), "Cancel");
                    ui.primary_button(id("dlg.ok"), "Save");
                });
            });
        }
    }
    let mut h = Harness::new(480.0, 360.0);
    let _ = h.frame(|ui| scene(false, 0, ui));
    let _ = h.frame(|ui| scene(true, 0, ui));
    let out = h.frame(|ui| scene(true, 0, ui));
    let dd = out.find(id("dlg.dir")).expect("dropdown").bounds;
    h.click_at(dd.x + 20.0, dd.y + dd.h * 0.5);
    let _ = h.frame(|ui| scene(true, 0, ui));
    h.key(Key::Down, Modifiers::NONE);
    let out = h.frame(|ui| scene(true, 0, ui));
    assert!(out.find(id("dlg.dir").child("popup")).is_some());
    assert_eq!(out.active_modal, Some(id("dlg")));
    check_golden("modal_dropdown", &h.render_validated(&out));
}

//! Immediate-mode shell renderer: top bar, watchlist, chart pane grid, right tool rail, notice
//! banner, status strip and toasts. Built entirely from `ochart-ui` widgets plus small custom
//! vector icons.

use ochart_alerts::AlertEngine;
use ochart_core::Timeframe;
use ochart_core::civil::TimeZone;
use ochart_core::format::{decimals_for_range, format_price, format_time_short};
use ochart_engine::DrawingTool;
use ochart_render::Color;
use ochart_ui::painter::paint_icon;
use ochart_ui::{
    BuiltinIcon, DropdownOptions, EmptyStateOptions, FrameStyle, Insets, MenuItemOptions,
    StatusKind, TextInputOptions, Theme, ToastOptions, TypeToken, UiFrame, VirtualListConfig, id,
};

use crate::ids;
use crate::replay_ui::ReplayController;
use crate::state::{
    APP_NAME, AppData, BUILTIN_STUDIES, DEMO_SYMBOLS, DEMO_VENUE, FeedState, LayoutMode,
    NOTICE_BANNER_HEIGHT, PANE_HEADER_HEIGHT, PaneFeedState, PaneLoadState, PaneRuntime,
    STATUS_STRIP_HEIGHT, TOP_BAR_HEIGHT, VenueInfo,
};

/// Height of the replay control bar shown below the top bar while replay is active.
pub(crate) const REPLAY_BAR_HEIGHT: f32 = 36.0;

/// Marker fill color identifying the chart body placeholder of pane `index`.
pub(crate) fn marker_color(index: usize) -> Color {
    Color::rgba(1, 2, index as u8 + 1, 255)
}

/// Returns the pane index for a marker rect fill color, when it is one of ours.
pub(crate) fn marker_index(color: Color) -> Option<usize> {
    if color.r == 1 && color.g == 2 && color.a == 255 && color.b >= 1 && color.b <= 4 {
        Some(usize::from(color.b - 1))
    } else {
        None
    }
}

/// Filters the demo symbol list by a case-insensitive substring search.
pub(crate) fn filtered_symbols(query: &str) -> Vec<&'static str> {
    let needle = query.trim().to_ascii_lowercase();
    DEMO_SYMBOLS
        .iter()
        .copied()
        .filter(|symbol| needle.is_empty() || symbol.to_ascii_lowercase().contains(&needle))
        .collect()
}

/// Symbols offered by the symbol dropdown for `venue` (`DEMO` symbols or the venue's canonical
/// default symbols), filtered by a case-insensitive substring of `query`.
pub(crate) fn filter_symbols_for_venue(
    catalog: &[VenueInfo],
    venue: &str,
    query: &str,
) -> Vec<String> {
    let needle = query.trim().to_ascii_lowercase();
    let _ = DEMO_SYMBOLS;
    if venue.eq_ignore_ascii_case(DEMO_VENUE)
        || venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE)
    {
        return filtered_symbols(query)
            .into_iter()
            .map(str::to_owned)
            .collect();
    }
    match crate::live_feed::venue_for(catalog, venue) {
        Some(info) => info
            .symbols
            .iter()
            .filter(|symbol| needle.is_empty() || symbol.to_ascii_lowercase().contains(&needle))
            .cloned()
            .collect(),
        None => Vec::new(),
    }
}

/// Symbol matches for the active pane's venue and the current search text.
pub(crate) fn filtered_symbols_for(data: &AppData, query: &str) -> Vec<String> {
    let venue = &data.panes[data.active_index()].config.venue;
    filter_symbols_for_venue(&data.venue_catalog, venue, query)
}

/// Tooltip text summarizing venue attribution, terms and rate limits for the picker.
fn venue_tooltip(catalog: &[VenueInfo], venue: &str) -> String {
    if venue.eq_ignore_ascii_case(DEMO_VENUE) {
        return String::from("DEMO: deterministic synthetic bars, no network access");
    }
    match crate::live_feed::venue_for(catalog, venue) {
        Some(info) => format!(
            "{}: {} | terms {} (snapshot {}) | rate limit {} | {}",
            info.display_name,
            info.attribution,
            info.terms_class,
            info.terms_snapshot,
            info.rate_limit,
            info.docs_url
        ),
        None => format!("{venue}: no metadata"),
    }
}

/// Formats a possibly negative zero percent with an explicit sign.
pub(crate) fn format_percent(value: f64) -> String {
    if !value.is_finite() {
        return String::from("--");
    }
    let value = if value.abs() < 0.005 { 0.0 } else { value };
    if value >= 0.0 {
        format!("+{value:.2}%")
    } else {
        format!("{value:.2}%")
    }
}

fn quote_cells(data: &AppData, symbol: &str, theme: &Theme) -> (String, String, Color) {
    match data.quotes.get(symbol) {
        Some(quote) => {
            let color = if quote.change_percent > 0.005 {
                theme.chart.up
            } else if quote.change_percent < -0.005 {
                theme.chart.down
            } else {
                theme.chart.neutral
            };
            (
                format!("{:.2}", quote.last),
                format_percent(quote.change_percent),
                color,
            )
        }
        None => (String::from("--"), String::from("--"), theme.text.muted),
    }
}

fn pane_decimals(pane: &PaneRuntime) -> u32 {
    let start = pane.bars.len().saturating_sub(120);
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for bar in &pane.bars[start..] {
        low = low.min(bar.low());
        high = high.max(bar.high());
    }
    if low.is_finite() && high.is_finite() {
        decimals_for_range(low, high).clamp(2, 4)
    } else {
        2
    }
}

fn pane_readout(pane: &PaneRuntime) -> String {
    let decimals = pane_decimals(pane);
    if let Some(legend) = pane.chart.legend_info(0)
        && let Some(bar) = legend.bar
    {
        let change = legend.change_percent.unwrap_or(0.0);
        return format!(
            "O {} H {} L {} C {} {}",
            format_price(bar.open, decimals),
            format_price(bar.high, decimals),
            format_price(bar.low, decimals),
            format_price(bar.close, decimals),
            format_percent(change)
        );
    }
    if let Some(bar) = pane.bars.last() {
        let previous = pane
            .bars
            .get(pane.bars.len().saturating_sub(2))
            .map(|bar| bar.close())
            .unwrap_or(bar.open());
        let change = if previous > 0.0 {
            (bar.close() - previous) / previous * 100.0
        } else {
            0.0
        };
        return format!(
            "O {} H {} L {} C {} {}",
            format_price(bar.open(), decimals),
            format_price(bar.high(), decimals),
            format_price(bar.low(), decimals),
            format_price(bar.close(), decimals),
            format_percent(change)
        );
    }
    String::new()
}

fn format_clock(now_ms: i64, timezone: &str) -> String {
    let tz = TimeZone::bundled(timezone).unwrap_or_else(TimeZone::utc);
    tz.format(now_ms, "%H:%M:%S")
}

fn delay_text(data: &AppData, replay: &ReplayController) -> String {
    let tz = TimeZone::bundled(&data.settings.timezone).unwrap_or_else(TimeZone::utc);
    let active = data.active_index();
    let pane_bars = &data.panes[active].bars;
    let last_bar = pane_bars.last().map(|bar| bar.time());
    match data.feed_state {
        FeedState::Live => String::from("Delay 0.0s"),
        FeedState::Delayed => String::from("Delay 0.8s"),
        FeedState::Reconnecting => String::from("Reconnecting"),
        FeedState::Stale | FeedState::Offline => match last_bar {
            Some(time) => format!("Last bar {}", format_time_short(time, tz)),
            None => String::from("No cached bars"),
        },
        FeedState::Replay => {
            let cursor = if replay.is_active() && replay.pane() == active {
                replay
                    .revealed()
                    .checked_sub(1)
                    .and_then(|index| pane_bars.get(index))
                    .map(|bar| bar.time())
            } else {
                None
            };
            match cursor.or(last_bar) {
                Some(time) => format!("Cursor {}", format_time_short(time, tz)),
                None => String::from("Replay"),
            }
        }
    }
}

fn autosave_text(data: &AppData) -> String {
    match &data.autosave {
        crate::state::AutosaveState::Saved => String::from("Autosave: Saved"),
        crate::state::AutosaveState::Pending => String::from("Autosave: Saving..."),
        crate::state::AutosaveState::Failed(_) => String::from("Autosave: Failed"),
    }
}

fn tool_code(tool: DrawingTool) -> &'static str {
    match tool {
        DrawingTool::Select => "SEL",
        DrawingTool::Trendline => "TL",
        DrawingTool::Ray => "RAY",
        DrawingTool::HorizontalLine => "HL",
        DrawingTool::VerticalLine => "VL",
        DrawingTool::Rectangle => "BOX",
        DrawingTool::Fibonacci => "FIB",
        DrawingTool::Text => "TXT",
        DrawingTool::Measure => "MEA",
    }
}

fn tool_icon(tool: DrawingTool) -> BuiltinIcon {
    match tool {
        DrawingTool::Select => BuiltinIcon::Check,
        DrawingTool::Trendline => BuiltinIcon::Edit,
        DrawingTool::Ray => BuiltinIcon::ChevronRight,
        DrawingTool::HorizontalLine => BuiltinIcon::Minus,
        DrawingTool::VerticalLine => BuiltinIcon::Dots,
        DrawingTool::Rectangle => BuiltinIcon::List,
        DrawingTool::Fibonacci => BuiltinIcon::SortAsc,
        DrawingTool::Text => BuiltinIcon::Info,
        DrawingTool::Measure => BuiltinIcon::Search,
    }
}

fn tool_hint(tool: DrawingTool) -> &'static str {
    if tool == DrawingTool::Select {
        "cursor: select and pan"
    } else if tool.requires_two_clicks() {
        "click two points"
    } else if tool.is_one_click() {
        "click once to place"
    } else {
        "drag between two points"
    }
}

/// Renders the complete shell for one frame into `ui`.
pub(crate) fn build(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    alerts: &AlertEngine,
    replay: &ReplayController,
) {
    ui.stack(id("root"), |ui| {
        ui.page(
            id("shell"),
            0.0,
            |ui| top_bar(ui, data, alerts, replay),
            |ui| body(ui, data, replay),
            |ui| status_strip(ui, data, replay),
        );
        // Toasts float above the shell; while a modal dialog is open they are suppressed so
        // their overlay can never cover or intercept modal footer buttons.
        if data.dialog.is_none() {
            toasts(ui, data);
        }
        crate::dialogs::build(ui, data, alerts, replay);
    });
}

fn top_bar(ui: &mut UiFrame<'_>, data: &AppData, alerts: &AlertEngine, replay: &ReplayController) {
    let theme = ui.theme().clone();
    let active = &data.panes[data.active_index()].config;
    // While the active pane is replaying its source pickers are disabled; the replayed pane's
    // series must stay intact until replay exits (App methods refuse those resets as well).
    let source_locked = replay.is_active() && replay.pane() == data.active_index();
    let venue_codes = crate::live_feed::venue_codes(&data.venue_catalog);
    let venue_selected = venue_codes
        .iter()
        .position(|code| code.eq_ignore_ascii_case(&active.venue))
        .unwrap_or(0);
    let venue_tip = venue_tooltip(&data.venue_catalog, &active.venue);
    let unread = data
        .notifications
        .iter()
        .filter(|entry| !entry.read)
        .count();
    let rule_count = alerts.rules().len();
    ui.toolbar(id("topbar"), |ui| {
        ui.styled_text(APP_NAME, TypeToken::TitleSm, theme.accent.text);
        ui.tooltip(
            "Filter symbols of the active venue by typing part of a symbol",
            |ui| {
                ui.text_input_with(
                    ids::top_search(),
                    TextInputOptions::new("Search symbol")
                        .label("Search symbols")
                        .width(158.0),
                );
            },
        );
        let venue_tip = if source_locked {
            format!("{venue_tip} | exit replay to change the venue")
        } else {
            venue_tip
        };
        ui.with_enabled(!source_locked, |ui| {
            ui.tooltip(&venue_tip, |ui| {
                ui.dropdown_with(
                    ids::top_venue(),
                    &venue_codes,
                    venue_selected,
                    DropdownOptions::new().width(104.0).label("Venue"),
                );
            });
        });
        let matches = filtered_symbols_for(data, &data.search_text);
        let options: Vec<&str> = if matches.is_empty() {
            vec!["No matches"]
        } else {
            matches.iter().map(String::as_str).collect()
        };
        let selected = matches
            .iter()
            .position(|symbol| symbol == &active.symbol)
            .unwrap_or(0);
        ui.with_enabled(!source_locked, |ui| {
            ui.tooltip("Open a matching symbol on the active pane's venue", |ui| {
                ui.dropdown_with(
                    ids::top_symbol(),
                    &options,
                    selected,
                    DropdownOptions::new().width(112.0).label("Symbol"),
                );
            });
        });
        let tf_labels: Vec<&str> = Timeframe::ALL.iter().map(|tf| tf.code()).collect();
        let tf_selected = Timeframe::ALL
            .iter()
            .position(|tf| *tf == active.timeframe)
            .unwrap_or(0);
        ui.with_enabled(!source_locked, |ui| {
            ui.tooltip("Timeframe of the active pane", |ui| {
                ui.dropdown_with(
                    ids::top_timeframe(),
                    &tf_labels,
                    tf_selected,
                    DropdownOptions::new().width(62.0).label("Timeframe"),
                );
            });
        });
        ui.menu_button(ids::top_indicator(), "Indicator", |ui| {
            for (key, label, placement) in BUILTIN_STUDIES {
                ui.menu_item_with(
                    ids::indicator_item(key),
                    MenuItemOptions::new(label).shortcut(placement),
                );
            }
        });
        ui.menu_button(ids::top_layout(), "Layout", |ui| {
            for (mode, item_id, shortcut) in [
                (LayoutMode::Single, ids::layout_single(), "Ctrl+Shift+1"),
                (
                    LayoutMode::TwoVertical,
                    ids::layout_vertical(),
                    "Ctrl+Shift+2",
                ),
                (
                    LayoutMode::TwoHorizontal,
                    ids::layout_horizontal(),
                    "Ctrl+Shift+3",
                ),
                (LayoutMode::FourGrid, ids::layout_grid(), "Ctrl+Shift+4"),
            ] {
                ui.menu_item_with(
                    item_id,
                    MenuItemOptions::new(mode.menu_label())
                        .shortcut(shortcut)
                        .checked(data.layout_mode == mode),
                );
            }
        });
        ui.tooltip("Replay: start at a date or bar, or play/pause", |ui| {
            ui.icon_button(ids::top_replay(), BuiltinIcon::Play, "Replay");
        });
        let alerts_tip = format!("Alerts ({rule_count} rules)");
        ui.tooltip(&alerts_tip, |ui| {
            ui.icon_button(ids::top_alerts(), BuiltinIcon::Bell, "Alerts");
        });
        let notify_tip = if unread > 0 {
            format!("Notification center ({unread} unread)")
        } else {
            String::from("Notification center")
        };
        ui.tooltip(&notify_tip, |ui| {
            ui.icon_button(
                ids::top_notifications(),
                BuiltinIcon::Info,
                "Notification center",
            );
        });
        ui.tooltip("Studies panel (active pane)", |ui| {
            ui.icon_button(ids::top_studies(), BuiltinIcon::List, "Studies");
        });
        ui.tooltip("Export and import", |ui| {
            ui.icon_button(ids::top_export(), BuiltinIcon::Folder, "Export and import");
        });
        ui.spacer();
        ui.tooltip("Command palette (Ctrl+K)", |ui| {
            ui.icon_button(ids::top_palette(), BuiltinIcon::Search, "Command palette");
        });
        ui.tooltip("Settings (Ctrl+,)", |ui| {
            ui.icon_button(ids::top_settings(), BuiltinIcon::Gear, "Settings");
        });
    });
}

fn body(ui: &mut UiFrame<'_>, data: &AppData, replay: &ReplayController) {
    let theme = ui.theme().clone();
    let dpi = data.viewport.dpi_scale.max(0.5);
    let logical_w = data.viewport.width_px as f32 / dpi;
    let logical_h = data.viewport.height_px as f32 / dpi;
    let rail_w = theme.sizes.rail_width;
    let watch_w = theme.sizes.watchlist_width;
    let handle = theme.sizes.splitter;
    if data.show_watchlist {
        let rest_w = (logical_w - watch_w - handle).max(200.0);
        ui.split_h(
            id("body.split"),
            watch_w,
            160.0,
            420.0,
            |ui| watchlist_panel(ui, data),
            |ui| chart_rail_split(ui, data, replay, rest_w, logical_h, handle, rail_w),
        );
    } else {
        chart_rail_split(ui, data, replay, logical_w, logical_h, handle, rail_w);
    }
}

fn chart_rail_split(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    replay: &ReplayController,
    avail_w: f32,
    logical_h: f32,
    handle: f32,
    rail_w: f32,
) {
    let chart_w = (avail_w - handle - rail_w).max(220.0);
    ui.split_h(
        id("chart.rail.split"),
        chart_w,
        220.0,
        chart_w,
        |ui| chart_column(ui, data, replay, chart_w, logical_h, handle),
        |ui| rail(ui, data),
    );
}

fn chart_column(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    replay: &ReplayController,
    chart_w: f32,
    logical_h: f32,
    handle: f32,
) {
    let banner = data.recovery_notice.is_some();
    let replay_active = replay.is_active();
    ui.column_fill(id("chart.column"), 0.0, |ui| {
        if let Some(notice) = &data.recovery_notice {
            notice_banner(ui, notice);
        }
        if replay_active {
            replay_bar(ui, data, replay);
        }
        let banner_h = if banner { NOTICE_BANNER_HEIGHT } else { 0.0 };
        let replay_h = if replay_active {
            REPLAY_BAR_HEIGHT
        } else {
            0.0
        };
        let grid_h =
            (logical_h - TOP_BAR_HEIGHT - STATUS_STRIP_HEIGHT - banner_h - replay_h).max(120.0);
        let body_h_top = (grid_h - PANE_HEADER_HEIGHT).max(10.0);
        match data.layout_mode {
            LayoutMode::Single => {
                pane(ui, data, replay, 0, body_h_top);
            }
            LayoutMode::TwoVertical => {
                let part_h = ((grid_h - handle) * 0.5).max(80.0);
                let second_h = (grid_h - handle - part_h).max(80.0);
                ui.split_v(
                    id("grid.vertical"),
                    part_h,
                    80.0,
                    (grid_h - handle - 80.0).max(80.0),
                    |ui| pane(ui, data, replay, 0, (part_h - PANE_HEADER_HEIGHT).max(10.0)),
                    |ui| {
                        pane(
                            ui,
                            data,
                            replay,
                            1,
                            (second_h - PANE_HEADER_HEIGHT).max(10.0),
                        )
                    },
                );
            }
            LayoutMode::TwoHorizontal => {
                let part_w = ((chart_w - handle) * 0.5).max(140.0);
                ui.split_h(
                    id("grid.horizontal"),
                    part_w,
                    140.0,
                    (chart_w - handle - 140.0).max(140.0),
                    |ui| pane(ui, data, replay, 0, body_h_top),
                    |ui| pane(ui, data, replay, 1, body_h_top),
                );
            }
            LayoutMode::FourGrid => {
                let row_h = ((grid_h - handle) * 0.5).max(80.0);
                let cell_w = ((chart_w - handle) * 0.5).max(140.0);
                let row_body_h = (row_h - PANE_HEADER_HEIGHT).max(10.0);
                ui.split_v(
                    id("grid.four.rows"),
                    row_h,
                    80.0,
                    (grid_h - handle - 80.0).max(80.0),
                    |ui| {
                        ui.split_h(
                            id("grid.four.row0"),
                            cell_w,
                            140.0,
                            (chart_w - handle - 140.0).max(140.0),
                            |ui| pane(ui, data, replay, 0, row_body_h),
                            |ui| pane(ui, data, replay, 1, row_body_h),
                        );
                    },
                    |ui| {
                        ui.split_h(
                            id("grid.four.row1"),
                            cell_w,
                            140.0,
                            (chart_w - handle - 140.0).max(140.0),
                            |ui| pane(ui, data, replay, 2, row_body_h),
                            |ui| pane(ui, data, replay, 3, row_body_h),
                        );
                    },
                );
            }
        }
    });
}

fn replay_bar(ui: &mut UiFrame<'_>, data: &AppData, replay: &ReplayController) {
    let theme = ui.theme().clone();
    let cursor = replay.cursor();
    let speed = replay.speed();
    let speed_labels: Vec<&str> = ochart_replay::Speed::ALL
        .iter()
        .map(|s| s.label())
        .collect();
    let speed_index = ochart_replay::Speed::ALL
        .iter()
        .position(|item| *item == speed)
        .unwrap_or(0);
    let pane_index = replay.pane();
    let cursor_time = if cursor.revealed == 0 {
        None
    } else {
        data.panes
            .get(pane_index)
            .and_then(|pane| pane.bars.get(cursor.revealed - 1))
            .map(|bar| bar.time())
    };
    let info = match cursor_time {
        Some(time) => format!(
            "Bar {} / {} | {} | alerts preview only",
            cursor.revealed,
            cursor.total,
            crate::replay_ui::format_cursor_time(time, &data.settings.timezone)
        ),
        None => format!(
            "Bar {} / {} | alerts preview only",
            cursor.revealed, cursor.total
        ),
    };
    ui.frame_box(
        ids::replay_bar(),
        FrameStyle::new()
            .fill(theme.feed.replay_subtle)
            .border(1.0, theme.feed.replay)
            .padding(Insets::symmetric(10.0, 3.0))
            .gap(0.0),
        |ui| {
            ui.row_centered(ids::replay_bar().child("row"), 8.0, |ui| {
                ui.custom(14.0, 14.0, |p| {
                    paint_icon(
                        p,
                        FeedState::Replay.icon(),
                        0.0,
                        0.0,
                        14.0,
                        theme.feed.replay,
                    );
                });
                ui.styled_text("REPLAY", TypeToken::SmallStrong, theme.feed.replay);
                if replay.buffering() {
                    ui.styled_text("BUFFERING", TypeToken::SmallStrong, theme.status.warning);
                }
                ui.tooltip("Play or pause replay (Space)", |ui| {
                    ui.icon_button(
                        ids::replay_play_pause(),
                        if cursor.playing {
                            BuiltinIcon::Pause
                        } else {
                            BuiltinIcon::Play
                        },
                        if cursor.playing {
                            "Pause replay"
                        } else {
                            "Play replay"
                        },
                    );
                });
                ui.tooltip("Step back one bar (Left arrow)", |ui| {
                    ui.icon_button(
                        ids::replay_step_back(),
                        BuiltinIcon::ChevronLeft,
                        "Step back",
                    );
                });
                ui.tooltip("Step forward one bar (Right arrow)", |ui| {
                    ui.icon_button(
                        ids::replay_step(),
                        BuiltinIcon::ChevronRight,
                        "Step forward",
                    );
                });
                ui.dropdown_with(
                    ids::replay_speed(),
                    &speed_labels,
                    speed_index,
                    DropdownOptions::new().width(62.0).label("Replay speed"),
                );
                ui.text_input_with(
                    ids::replay_jump_input(),
                    TextInputOptions::new("YYYY-MM-DD or unix ms")
                        .label("Jump to date, Unix ms or bar #")
                        .width(168.0),
                );
                ui.button(ids::replay_jump_go(), "Jump");
                ui.caption(&info);
                ui.spacer();
                ui.button_with_icon(ids::replay_exit(), BuiltinIcon::Close, "Exit replay");
            });
        },
    );
}

fn notice_banner(ui: &mut UiFrame<'_>, notice: &crate::state::RecoveryNotice) {
    let theme = ui.theme().clone();
    ui.frame_box(
        ids::notice_banner(),
        FrameStyle::new()
            .fill(theme.surfaces.raised)
            .border(1.0, theme.status.warning)
            .padding(Insets::symmetric(12.0, 4.0))
            .gap(0.0),
        |ui| {
            ui.row_centered(ids::notice_banner().child("row"), 8.0, |ui| {
                ui.custom(16.0, 16.0, |p| {
                    paint_icon(
                        p,
                        BuiltinIcon::Warning,
                        0.0,
                        0.0,
                        16.0,
                        theme.status.warning,
                    );
                });
                ui.label(&notice.summary);
                ui.spacer();
                ui.button(ids::notice_details(), "Details");
                ui.button(ids::notice_dismiss(), "Dismiss");
            });
        },
    );
}

fn watchlist_panel(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.frame_box_fill(
        ids::wl_frame(),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .padding(Insets::ZERO)
            .gap(0.0),
        |ui| {
            ui.frame_box(
                id("wl.head"),
                FrameStyle::new().padding(Insets::symmetric(12.0, 6.0)),
                |ui| {
                    ui.row_centered(id("wl.head.row"), 8.0, |ui| {
                        ui.label_strong("Watchlist");
                        ui.spacer();
                        ui.caption(&format!("{} symbols", data.watchlist.len()));
                    });
                },
            );
            ui.frame_box(
                id("wl.controls"),
                FrameStyle::new().padding(Insets::symmetric(12.0, 2.0)),
                |ui| {
                    ui.row_centered(id("wl.controls.row"), 6.0, |ui| {
                        let candidates = data.add_candidates();
                        let options: Vec<&str> = if candidates.is_empty() {
                            vec!["All added"]
                        } else {
                            candidates.clone()
                        };
                        let sel = data.wl_candidate.min(options.len().saturating_sub(1));
                        ui.dropdown_with(
                            ids::wl_candidate(),
                            &options,
                            sel,
                            DropdownOptions::new().width(104.0).label("Symbol to add"),
                        );
                        ui.with_enabled(!candidates.is_empty(), |ui| {
                            ui.button(ids::wl_add(), "Add");
                        });
                        ui.with_enabled(!data.watchlist.is_empty(), |ui| {
                            ui.tooltip("Remove the selected or active symbol", |ui| {
                                ui.icon_button(
                                    ids::wl_remove(),
                                    BuiltinIcon::Trash,
                                    "Remove symbol",
                                );
                            });
                        });
                    });
                },
            );
            if data.watchlist.is_empty() {
                ui.column_fill(id("wl.empty.wrap"), 0.0, |ui| {
                    ui.space(0.0, 24.0);
                    ui.empty_state(
                        ids::wl_empty(),
                        EmptyStateOptions::new(
                            BuiltinIcon::Chart,
                            "No symbols yet",
                            "Pick a demo symbol above and press Add to start tracking it.",
                        ),
                    );
                });
            } else {
                let selected = data.active_watchlist_index();
                let config = VirtualListConfig::new(28.0, data.watchlist.len())
                    .selected(selected)
                    .overscan(4);
                ui.virtual_list(ids::wl_list(), config, |ui, index| {
                    let symbol = data
                        .watchlist
                        .get(index)
                        .map(String::as_str)
                        .unwrap_or_default();
                    let (last, change, color) = quote_cells(data, symbol, &theme);
                    ui.label_strong(symbol);
                    ui.spacer();
                    ui.label(&last);
                    ui.styled_text(&change, TypeToken::Caption, color);
                });
            }
        },
    );
}

fn rail(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let active_index = data.active_index();
    let active_pane = &data.panes[active_index];
    let active_tool = active_pane.chart.drawing_tool;
    ui.frame_box_fill(
        id("rail"),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .padding(Insets::symmetric(4.0, 6.0))
            .gap(4.0),
        |ui| {
            ui.styled_text("TOOL", TypeToken::Caption, theme.text.muted);
            ui.styled_text(
                tool_code(active_tool),
                TypeToken::BodyStrong,
                theme.accent.text,
            );
            for (index, tool) in DrawingTool::ALL.iter().enumerate() {
                let tip = format!("{} ({})", tool.label(), tool_hint(*tool));
                ui.tooltip(&tip, |ui| {
                    ui.icon_button(ids::rail_tool(index), tool_icon(*tool), tool.label());
                });
            }
            ui.space(0.0, 4.0);
            ui.styled_text("MAG", TypeToken::Caption, theme.text.muted);
            let magnet_tip = if data.settings.magnet {
                "Magnet snap to OHLC: on (click to turn off)"
            } else {
                "Magnet snap to OHLC: off (click to turn on)"
            };
            ui.tooltip(magnet_tip, |ui| {
                ui.toggle(ids::rail_magnet(), data.settings.magnet, "");
            });
            ui.styled_text("HIDE", TypeToken::Caption, theme.text.muted);
            let hide_tip = if data.hide_drawings {
                "Hide all drawings: on"
            } else {
                "Hide all drawings: off"
            };
            ui.tooltip(hide_tip, |ui| {
                ui.toggle(ids::rail_hide(), data.hide_drawings, "");
            });
            ui.styled_text("LOCK", TypeToken::Caption, theme.text.muted);
            let lock_tip = if data.lock_drawings {
                "Lock all drawings: on"
            } else {
                "Lock all drawings: off"
            };
            ui.tooltip(lock_tip, |ui| {
                ui.toggle(ids::rail_lock(), data.lock_drawings, "");
            });
            ui.space(0.0, 4.0);
            let undo_tip = data
                .history
                .next_undo_label()
                .map(|label| format!("Undo {label}"))
                .unwrap_or_else(|| String::from("Nothing to undo"));
            ui.with_enabled(data.history.undo_depth() > 0, |ui| {
                ui.tooltip(&undo_tip, |ui| {
                    ui.icon_button(ids::rail_undo(), BuiltinIcon::ChevronLeft, "Undo");
                });
            });
            let redo_tip = data
                .history
                .next_redo_label()
                .map(|label| format!("Redo {label}"))
                .unwrap_or_else(|| String::from("Nothing to redo"));
            ui.with_enabled(data.history.redo_depth() > 0, |ui| {
                ui.tooltip(&redo_tip, |ui| {
                    ui.icon_button(ids::rail_redo(), BuiltinIcon::ChevronRight, "Redo");
                });
            });
            let has_selection =
                active_pane.chart.selection.is_some() || !data.selected_drawings.is_empty();
            ui.with_enabled(has_selection, |ui| {
                ui.tooltip("Delete the selected drawing", |ui| {
                    ui.icon_button(ids::rail_delete(), BuiltinIcon::Trash, "Delete drawing");
                });
            });
        },
    );
}

fn status_strip(ui: &mut UiFrame<'_>, data: &AppData, replay: &ReplayController) {
    let theme = ui.theme().clone();
    let active = &data.panes[data.active_index()].config;
    let feed = data.feed_state;
    let feed_color = feed.color(&theme);
    let zones = TimeZone::available();
    let zone_index = zones
        .iter()
        .position(|zone| *zone == data.settings.timezone)
        .unwrap_or(0);
    let delay = delay_text(data, replay);
    let clock = format_clock(data.now_ms, &data.settings.timezone);
    let autosave = autosave_text(data);
    let active_studies = data.panes[data.active_index()].studies.len();
    let jobs = if data.pending_jobs == 1 {
        String::from("1 job")
    } else {
        format!("{} jobs", data.pending_jobs)
    };
    let swarm = if data.settings.study_swarm_enabled {
        String::from("Swarm: on")
    } else {
        String::from("Swarm: off")
    };
    let studies_label = if active_studies == 0 {
        String::new()
    } else if active_studies == 1 {
        String::from("1 study")
    } else {
        format!("{active_studies} studies")
    };
    ui.frame_box(
        id("status.frame"),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .border(1.0, theme.borders.default)
            .padding(Insets::symmetric(12.0, 2.0))
            .gap(0.0),
        |ui| {
            ui.row_centered(ids::status_bar(), 12.0, |ui| {
                ui.custom(12.0, 12.0, |p| {
                    paint_icon(p, feed.icon(), 0.0, 0.0, 12.0, feed_color);
                });
                ui.styled_text(feed.label(), TypeToken::SmallStrong, feed_color);
                ui.caption(&format!(
                    "{} {} {}",
                    active.venue,
                    active.symbol,
                    active.timeframe.code()
                ));
                if !studies_label.is_empty() {
                    ui.styled_text(&studies_label, TypeToken::Caption, theme.accent.text);
                }
                ui.styled_text("|", TypeToken::Caption, theme.borders.strong);
                ui.dropdown_with(
                    ids::status_timezone(),
                    zones,
                    zone_index,
                    DropdownOptions::new()
                        .width(128.0)
                        .label("Display timezone"),
                );
                ui.styled_text("|", TypeToken::Caption, theme.borders.strong);
                ui.caption(&delay);
                ui.caption(&clock);
                ui.spacer();
                if data.recovery_notice.is_some() {
                    ui.tooltip("Review workspace recovery details", |ui| {
                        ui.button_with_icon(
                            ids::status_recovered(),
                            BuiltinIcon::Warning,
                            "Recovered",
                        );
                    });
                }
                ui.styled_text(&swarm, TypeToken::Caption, theme.text.secondary);
                ui.caption(&autosave);
                ui.caption(&jobs);
            });
        },
    );
}

fn toasts(ui: &mut UiFrame<'_>, data: &AppData) {
    let start = data.toasts.len().saturating_sub(3);
    for item in &data.toasts[start..] {
        let mut options = match item.kind {
            StatusKind::Info => ToastOptions::info(&item.title, &item.message),
            StatusKind::Success => ToastOptions::success(&item.title, &item.message),
            StatusKind::Warning => ToastOptions::warning(&item.title, &item.message),
            StatusKind::Error => ToastOptions::error(&item.title, &item.message),
        };
        if let Some((action_id, label)) = &item.action {
            options = options.action(*action_id, label);
        }
        ui.toast(item.id, options);
    }
}

fn pane_feed_chip(
    data: &AppData,
    pane: &PaneRuntime,
    index: usize,
    replay: &ReplayController,
    theme: &Theme,
) -> Option<(String, BuiltinIcon, Color)> {
    if replay.is_active() && replay.pane() == index {
        let state = FeedState::Replay;
        return Some((state.label().to_owned(), state.icon(), state.color(theme)));
    }
    match &pane.feed_state {
        PaneFeedState::Demo => {
            // The global REPLAY state belongs only to the replayed pane (handled above); other
            // demo panes must never show a REPLAY chip.
            if data.feed_state == FeedState::Replay && replay.is_active() {
                None
            } else if data.feed_state != FeedState::Live {
                let state = data.feed_state;
                Some((state.label().to_owned(), state.icon(), state.color(theme)))
            } else {
                None
            }
        }
        state => Some((state.label().to_owned(), state.icon(), state.color(theme))),
    }
}

fn pane(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    replay: &ReplayController,
    index: usize,
    body_h: f32,
) {
    let Some(pane) = data.panes.get(index) else {
        return;
    };
    let active = data.active_index() == index;
    ui.page(
        ids::pane(index),
        0.0,
        |ui| pane_header(ui, data, replay, pane, index, active),
        |ui| pane_body(ui, data, pane, index, body_h),
        |_ui| {},
    );
}

fn pane_header(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    replay: &ReplayController,
    pane: &PaneRuntime,
    index: usize,
    active: bool,
) {
    let theme = ui.theme().clone();
    let header_fill = if active {
        theme.surfaces.selected
    } else {
        theme.surfaces.panel
    };
    let readout = pane_readout(pane);
    let chip = pane_feed_chip(data, pane, index, replay, &theme);
    ui.frame_box(
        ids::pane_header(index),
        FrameStyle::new()
            .fill(header_fill)
            .padding(Insets::symmetric(8.0, 5.0))
            .gap(6.0),
        |ui| {
            ui.row_centered(id("pane.header.row"), 6.0, |ui| {
                if active {
                    ui.custom(3.0, 16.0, |p| {
                        p.fill_rect(0.0, 0.0, 3.0, 16.0, theme.accent.default);
                    });
                } else {
                    ui.space(3.0, 16.0);
                }
                let symbol_color = if active {
                    theme.text.primary
                } else {
                    theme.text.secondary
                };
                ui.styled_text(&pane.config.symbol, TypeToken::BodyStrong, symbol_color);
                ui.caption(&format!(
                    "{} {}",
                    pane.config.venue,
                    pane.config.timeframe.code()
                ));
                ui.spacer();
                if let Some((label, icon, color)) = &chip {
                    if let Some(detail) = pane.feed_state.detail() {
                        ui.tooltip(detail, |ui| {
                            ui.custom(12.0, 12.0, |p| {
                                paint_icon(p, *icon, 0.0, 0.0, 12.0, *color);
                            });
                        });
                    } else {
                        ui.custom(12.0, 12.0, |p| {
                            paint_icon(p, *icon, 0.0, 0.0, 12.0, *color);
                        });
                    }
                    ui.styled_text(label, TypeToken::Caption, *color);
                    if matches!(pane.feed_state, PaneFeedState::Offline(_))
                        && !(replay.is_active() && replay.pane() == index)
                    {
                        ui.button(ids::pane_feed_retry(index), "Retry");
                    }
                }
                match &pane.load {
                    PaneLoadState::Loaded => {
                        if pane.older_loading {
                            ui.caption("Loading older...");
                        } else if !readout.is_empty() {
                            let _ = ui.label_ellipsis(&readout);
                        }
                    }
                    PaneLoadState::Loading => {
                        ui.caption("Loading...");
                    }
                    PaneLoadState::Empty(_) => {
                        ui.caption("No data");
                    }
                    PaneLoadState::Error(_) => {
                        if chip.is_none() {
                            ui.styled_text("ERROR", TypeToken::Caption, theme.status.danger);
                        }
                    }
                }
            });
        },
    );
}

fn pane_body(ui: &mut UiFrame<'_>, data: &AppData, pane: &PaneRuntime, index: usize, body_h: f32) {
    let theme = ui.theme().clone();
    match &pane.load {
        PaneLoadState::Loaded => {
            ui.custom_with_id(ids::pane_body(index), 100_000.0, body_h.max(1.0), |p| {
                let (w, h) = p.size();
                p.fill_rect(0.0, 0.0, w, h, marker_color(index));
            });
        }
        PaneLoadState::Loading => {
            ui.frame_box_fill(
                ids::pane_body(index),
                FrameStyle::new()
                    .fill(theme.surfaces.panel)
                    .padding(Insets::ZERO)
                    .gap(0.0),
                |ui| {
                    ui.space(0.0, 36.0);
                    let hint = match &pane.config.dataset {
                        Some(dataset) => format!(
                            "Loading dataset '{dataset}' from the local datasets folder on a background worker."
                        ),
                        None if pane.config.venue.eq_ignore_ascii_case(DEMO_VENUE) => format!(
                            "Generating {} deterministic demo bars for {} on a background worker.",
                            data.demo_bars,
                            pane.config.display_key()
                        ),
                        None => format!(
                            "Fetching {} {} {} history on a background worker; live updates follow over WebSocket.",
                            pane.config.venue,
                            pane.config.symbol,
                            pane.config.timeframe.code()
                        ),
                    };
                    ui.empty_state(
                        ids::pane_body(index).child("loading"),
                        EmptyStateOptions::new(BuiltinIcon::Refresh, "Loading history...", &hint),
                    );
                },
            );
        }
        PaneLoadState::Empty(message) => {
            show_pane_empty(ui, index, "No bars for this range", message);
        }
        PaneLoadState::Error(message) => {
            let title = format!("Couldn't load {}", pane.config.symbol);
            show_pane_empty(ui, index, &title, message);
        }
    }
}

fn show_pane_empty(ui: &mut UiFrame<'_>, index: usize, title: &str, hint: &str) {
    let theme = ui.theme().clone();
    ui.frame_box_fill(
        ids::pane_body(index),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .padding(Insets::ZERO)
            .gap(0.0),
        |ui| {
            ui.space(0.0, 36.0);
            ui.empty_state(
                ids::pane_body(index).child("empty"),
                EmptyStateOptions::new(BuiltinIcon::Warning, title, hint)
                    .action(ids::pane_retry(index), "Retry"),
            );
        },
    );
}

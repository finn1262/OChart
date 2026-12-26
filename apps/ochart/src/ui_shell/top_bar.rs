//! Top toolbar: brand, symbol search, venue/symbol/timeframe pickers, menus and action buttons.

use super::*;

/// True when the active pane's timeframe is a tick interval (wider selector label needed).
fn timeframe_is_tick(data: &AppData) -> bool {
    data.panes[data.active_index()].config.timeframe.is_tick()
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

pub(super) fn top_bar(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    alerts: &AlertEngine,
    replay: &ReplayController,
) {
    let theme = ui.theme().clone();
    // Compact control widths on narrow windows keep the toolbar (including the chart settings
    // entry) inside 1024 logical pixels; 1440-wide windows keep the full widths.
    let dpi = data.viewport.dpi_scale.max(0.5);
    let compact = data.viewport.width_px as f32 / dpi < 1180.0;
    let search_w = if compact { 88.0 } else { 158.0 };
    let venue_w = if compact { 84.0 } else { 104.0 };
    let symbol_w = if compact { 92.0 } else { 112.0 };
    let timeframe_w = if timeframe_is_tick(data) {
        if compact { 72.0 } else { 88.0 }
    } else if compact {
        56.0
    } else {
        62.0
    };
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
                        .width(search_w),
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
                    DropdownOptions::new().width(venue_w).label("Venue"),
                );
            });
        });
        let symbol_pick = top_symbol_options(data, &data.search_text);
        let options: Vec<&str> = symbol_pick.options.iter().map(String::as_str).collect();
        let selected = symbol_pick
            .symbols
            .iter()
            .position(|symbol| symbol == &active.symbol)
            .unwrap_or(0);
        let symbol_tip = if active.venue.eq_ignore_ascii_case(DEMO_VENUE)
            || active
                .venue
                .eq_ignore_ascii_case(crate::state::DATASET_VENUE)
        {
            String::from("Open a matching symbol on the active pane's venue")
        } else {
            format!(
                "Open a matching symbol on the active pane's venue | {}",
                data.symbol_catalog.status_text(&active.venue)
            )
        };
        ui.with_enabled(!source_locked, |ui| {
            ui.tooltip(&symbol_tip, |ui| {
                ui.dropdown_with(
                    ids::top_symbol(),
                    &options,
                    selected,
                    DropdownOptions::new().width(symbol_w).label("Symbol"),
                );
            });
        });
        let tf_labels = timeframe_dropdown_labels();
        let tf_selected = timeframe_dropdown_selection(active.timeframe);
        let tf_disabled = timeframe_dropdown_disabled(active, &data.venue_catalog);
        let tf_tip = if tf_disabled.is_empty() {
            String::from(
                "Timeframe of the active pane (tick bars 1T/10T/100T/1000T/Custom build bars from venue trades)",
            )
        } else {
            String::from(
                "Timeframe of the active pane; tick bars need a live venue trade feed",
            )
        };
        ui.with_enabled(!source_locked, |ui| {
            ui.tooltip(&tf_tip, |ui| {
                ui.dropdown_with(
                    ids::top_timeframe(),
                    &tf_labels,
                    tf_selected,
                    DropdownOptions::new()
                        .width(timeframe_w)
                        .label("Timeframe")
                        .disabled(tf_disabled),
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
        ui.tooltip(
            "Chart settings: candles, background, grid, scales, countdown, watermark",
            |ui| {
                ui.icon_button(
                    ids::top_chart_settings(),
                    BuiltinIcon::Chart,
                    "Chart settings",
                );
            },
        );
        ui.spacer();
        ui.tooltip("Command palette (Ctrl+K)", |ui| {
            ui.icon_button(ids::top_palette(), BuiltinIcon::Search, "Command palette");
        });
        ui.tooltip("Settings (Ctrl+,)", |ui| {
            ui.icon_button(ids::top_settings(), BuiltinIcon::Gear, "Settings");
        });
    });
}

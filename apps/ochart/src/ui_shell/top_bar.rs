//! Top toolbar: brand, single ticker button, timeframe/menus, and action buttons.

use super::*;

pub(super) fn top_bar(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    alerts: &AlertEngine,
    replay: &ReplayController,
) {
    let theme = ui.theme().clone();
    // Compact control widths on narrow windows keep the toolbar (including the chart settings
    // entry) inside 1024 logical pixels; 1440-wide windows keep the full widths.
    let active = &data.panes[data.active_index()].config;
    // While the active pane is replaying its source pickers are disabled; the replayed pane's
    // series must stay intact until replay exits (App methods refuse those resets as well).
    let source_locked = replay.is_active() && replay.pane() == data.active_index();
    let unread = data
        .notifications
        .iter()
        .filter(|entry| !entry.read)
        .count();
    let rule_count = alerts.rules().len();
    ui.toolbar(id("topbar"), |ui| {
        ui.styled_text(APP_NAME, TypeToken::TitleSm, theme.accent.text);
        let ticker_label = if active.market_type == ochart_adapters::MarketType::Spot
            && active.expiry.is_none()
        {
            format!("{}: {}", active.venue, active.symbol)
        } else {
            match active.expiry {
                Some(expiry) => format!(
                    "{}: {} {} ({expiry})",
                    active.venue,
                    active.symbol,
                    active.market_type.label()
                ),
                None => format!(
                    "{}: {} {}",
                    active.venue,
                    active.symbol,
                    active.market_type.label()
                ),
            }
        };
        let ticker_tip = if source_locked {
            "Change symbol and source (ticker search) | exit replay to change the symbol/source"
        } else {
            "Change symbol and source (ticker search)"
        };
        ui.with_enabled(!source_locked, |ui| {
            ui.tooltip(ticker_tip, |ui| {
                ui.button(ids::top_ticker(), &ticker_label);
            });
        });
        let tf_tip = format!(
            "Timeframe of the active pane ({}) — open grouped interval menu, Edit list favourites or type a custom interval (number keys / ,)",
            active.timeframe.display_code()
        );
        ui.with_enabled(!source_locked, |ui| {
            ui.tooltip(&tf_tip, |ui| {
                ui.button_with_icon(
                    ids::top_timeframe(),
                    BuiltinIcon::ChevronDown,
                    &active.timeframe.display_code(),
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
        ui.tooltip("Commands (Ctrl+K)", |ui| {
            ui.icon_button(ids::top_palette(), BuiltinIcon::Search, "Command palette");
        });
        ui.tooltip("Settings (Ctrl+,)", |ui| {
            ui.icon_button(ids::top_settings(), BuiltinIcon::Gear, "Settings");
        });
    });
}

//! Chart column: recovery banner, replay bar, pane grid/layout, pane header/body placeholders
//! and empty/error states.

use super::*;

fn pane_readout(pane: &PaneRuntime) -> String {
    let decimals = pane.price_decimals();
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

pub(super) fn chart_column(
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
            crate::replay_ui::format_cursor_time(time, data.effective_timezone())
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
                // Clicking the pane header symbol opens the centred multi-source symbol
                // search (same flat text metrics as a label, focusable button semantics).
                let symbol_label =
                    if pane.config.market_type == ochart_adapters::MarketType::Spot
                        && pane.config.expiry.is_none()
                    {
                        pane.config.symbol.clone()
                    } else {
                        match pane.config.expiry {
                            Some(expiry) => format!(
                                "{} {} ({expiry})",
                                pane.config.symbol,
                                pane.config.market_type.label()
                            ),
                            None => format!(
                                "{} {}",
                                pane.config.symbol,
                                pane.config.market_type.label()
                            ),
                        }
                    };
                ui.tooltip("Search symbols (Ctrl+Shift+S)", |ui| {
                    ui.link_button(ids::pane_symbol(index), &symbol_label);
                });
                ui.caption(&format!(
                    "{} {}",
                    pane.config.venue,
                    pane.config.timeframe.code()
                ));
                if crate::trade_bars::uses_trade_feed(pane.config.timeframe) {
                    let forming = if pane.forming.is_some() {
                        pane.tick_forming_trades
                    } else {
                        0
                    };
                    let tf = pane.config.timeframe;
                    let mut caption = if let Some(ticks) = tf.tick_count() {
                        format!("Tick {forming}/{ticks}")
                    } else if let Some(ranges) = tf.range_count() {
                        format!("Range {forming} trades / {ranges}R")
                    } else {
                        format!("{}s from trades", tf.nominal_seconds().unwrap_or(1))
                    };
                    if let Some(start) = pane.tick_history_start_ms {
                        caption.push_str(&format!(
                            " · {}",
                            TimeZone::utc().format(start, "%Y-%m-%d %H:%M UTC")
                        ));
                    }
                    let tip = pane.tick_history_note.clone().unwrap_or_else(|| {
                        String::from(
                            "Bars build from venue trades; no synthetic or interpolated bars are added.",
                        )
                    });
                    ui.tooltip(&tip, |ui| {
                        ui.caption(&caption);
                    });
                }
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

//! Bottom status strip: feed chip, active series, studies, timezone picker, delay/clock,
//! active or hovered bar OHLC + signed change, recovery, swarm/autosave and job count.

use super::*;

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

fn compact_autosave_text(data: &AppData) -> String {
    match &data.autosave {
        crate::state::AutosaveState::Saved => String::from("Saved"),
        crate::state::AutosaveState::Pending => String::from("Saving..."),
        crate::state::AutosaveState::Failed(_) => String::from("Failed"),
    }
}

fn status_decimals(pane: &PaneRuntime) -> u32 {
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

/// Signed absolute change with an explicit sign (never relying on colour): `+0.50`, `-1.25`.
fn format_signed_change(delta: f64, decimals: u32) -> String {
    if !delta.is_finite() {
        return String::from("--");
    }
    let factor = 10f64.powi(decimals as i32);
    let rounded = (delta * factor).round() / factor;
    if rounded >= 0.0 {
        format!("+{}", format_price(rounded, decimals))
    } else {
        format_price(rounded, decimals)
    }
}

/// OHLC + signed change and percent of the active pane's hovered bar (when the crosshair is on
/// that pane) or its latest bar, formatted with the pane's display decimals.
pub(crate) fn status_ohlc_text(pane: &PaneRuntime) -> String {
    let Some(legend) = pane.chart.legend_info(0) else {
        return String::new();
    };
    let Some(bar) = legend.bar else {
        return String::new();
    };
    let decimals = status_decimals(pane);
    let delta = bar.close - bar.open;
    let percent = if bar.open != 0.0 {
        Some(delta / bar.open * 100.0)
    } else {
        None
    };
    let change = match percent {
        Some(value) if value.is_finite() => format!(
            "{} ({})",
            format_signed_change(delta, decimals),
            format_percent(value)
        ),
        _ => format_signed_change(delta, decimals),
    };
    format!(
        "O {} H {} L {} C {} {}",
        format_price(bar.open, decimals),
        format_price(bar.high, decimals),
        format_price(bar.low, decimals),
        format_price(bar.close, decimals),
        change
    )
}

pub(super) fn status_strip(ui: &mut UiFrame<'_>, data: &AppData, replay: &ReplayController) {
    let theme = ui.theme().clone();
    let active_index = data.active_index();
    let active = &data.panes[active_index].config;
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
    let active_studies = data.panes[active_index].studies.len();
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
    // Narrow windows (for example 1024x640) drop secondary status items so the OHLC readout and
    // every control stay inside the strip without clipping or overlap.
    let logical_w = data.viewport.width_px as f32 / data.viewport.dpi_scale.max(0.5);
    let compact = logical_w < 1180.0;
    let ohlc = if data.settings.chart.show_status_ohlc {
        status_ohlc_text(&data.panes[active_index])
    } else {
        String::new()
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
                if !compact && !studies_label.is_empty() {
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
                if !compact {
                    ui.caption(&delay);
                }
                ui.caption(&clock);
                if !ohlc.is_empty() {
                    ui.styled_text("|", TypeToken::Caption, theme.borders.strong);
                    ui.caption(&ohlc);
                }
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
                if !compact {
                    ui.styled_text(&swarm, TypeToken::Caption, theme.text.secondary);
                }
                ui.caption(&if compact {
                    compact_autosave_text(data)
                } else {
                    autosave
                });
                ui.caption(&jobs);
            });
        },
    );
}

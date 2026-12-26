//! Bottom status strip: feed chip, active series, timezone picker, delay/clock, recovery,
//! swarm/autosave and job count.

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

pub(super) fn status_strip(ui: &mut UiFrame<'_>, data: &AppData, replay: &ReplayController) {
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

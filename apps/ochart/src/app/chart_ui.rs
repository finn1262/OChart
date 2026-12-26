//! App-side chart settings operations and candle-close countdown computation.
//!
//! The chart settings dialog edits `AppSettings::chart`; every edit marks the workspace dirty
//! (persisted through the preferences sidecar) and the next frame re-resolves every pane's
//! theme, watermark and countdown in `attach_charts` without resetting views, drawings or
//! studies. Countdown remaining time follows the pane's data source clock: demo panes use the
//! deterministic demo clock anchored at `end_time_ms`, live venue panes add the venue clock
//! offset sampled by the background source-clock worker (0 = local clock fallback), and replay,
//! dataset, offline/reconnecting and empty panes hide the countdown.

use super::*;
use crate::chart_settings::{ChartColorField, ChartSettings};
use crate::source_clock::{SourceClockMessage, countdown_remaining_ms};

/// Boolean chart appearance switches toggled from the chart settings dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChartToggle {
    /// Grid lines.
    Grid,
    /// Crosshair.
    Crosshair,
    /// Right price scale / axis.
    PriceScale,
    /// Bottom time scale / axis.
    TimeScale,
    /// Last-price line, tag and countdown.
    PriceLine,
    /// Candle-close countdown.
    Countdown,
    /// OHLC + change in the bottom status line.
    StatusOhlc,
    /// Plot watermark.
    Watermark,
}

impl App {
    // ----- chart settings --------------------------------------------------------------

    /// Current chart appearance settings.
    pub fn chart_settings(&self) -> &ChartSettings {
        &self.data.settings.chart
    }

    /// Replaces the chart settings (watermark text is sanitized). Marks the workspace dirty so
    /// the next autosave persists the sidecar.
    pub fn set_chart_settings(&mut self, chart: ChartSettings) {
        let chart = chart.sanitized();
        if self.data.settings.chart != chart {
            self.data.settings.chart = chart;
            self.mark_dirty();
        }
    }

    /// Edits the chart settings in place; marks dirty only when the sanitized value changed.
    pub fn update_chart_settings(&mut self, change: impl FnOnce(&mut ChartSettings)) {
        let mut next = self.data.settings.chart.clone();
        change(&mut next);
        self.set_chart_settings(next);
    }

    /// Restores the default chart appearance and the UTC display timezone immediately and marks
    /// the workspace dirty so the reset persists across reloads.
    pub fn reset_chart_settings(&mut self) {
        let defaults = ChartSettings::default();
        let mut changed = false;
        if self.data.settings.chart != defaults {
            self.data.settings.chart = defaults.clone();
            changed = true;
        }
        if self.data.settings.timezone != "UTC" {
            self.data.settings.timezone = String::from("UTC");
            for pane in &mut self.data.panes {
                let _ = pane.chart.set_timezone("UTC");
            }
            changed = true;
        }
        self.data.chart_form.sync_from(&defaults);
        if changed {
            self.mark_dirty();
        }
    }

    pub(crate) fn set_chart_toggle(&mut self, which: ChartToggle, value: bool) {
        self.update_chart_settings(|chart| match which {
            ChartToggle::Grid => chart.show_grid = value,
            ChartToggle::Crosshair => chart.show_crosshair = value,
            ChartToggle::PriceScale => chart.show_price_scale = value,
            ChartToggle::TimeScale => chart.show_time_scale = value,
            ChartToggle::PriceLine => chart.show_price_line = value,
            ChartToggle::Countdown => chart.show_countdown = value,
            ChartToggle::StatusOhlc => chart.show_status_ohlc = value,
            ChartToggle::Watermark => chart.show_watermark = value,
        });
    }

    pub(crate) fn apply_chart_color_text(&mut self, field: ChartColorField, text: &str) {
        let AppData {
            chart_form,
            settings,
            ..
        } = &mut self.data;
        if let Ok(true) = chart_form.apply_color_input(field, text, &mut settings.chart) {
            self.mark_dirty();
        }
    }

    pub(crate) fn apply_chart_watermark_text(&mut self, text: &str) {
        let AppData {
            chart_form,
            settings,
            ..
        } = &mut self.data;
        if chart_form.apply_watermark_text(text, &mut settings.chart) {
            self.mark_dirty();
        }
    }

    // ----- source clock & countdown ----------------------------------------------------

    /// Deterministic demo clock: `end_time_ms` plus app-clock time elapsed since the first tick.
    pub fn demo_clock_now_ms(&self) -> i64 {
        self.data.demo_now_ms
    }

    /// Venue clock offset in milliseconds (0 = local clock fallback).
    pub fn source_clock_offset_ms(&self, venue: &str) -> i64 {
        self.data.source_clock.offset_ms(venue)
    }

    /// True once a venue server-time sample succeeded.
    pub fn source_clock_synced(&self, venue: &str) -> bool {
        self.data.source_clock.is_synced(venue)
    }

    /// Last source-clock failure for `venue`, if any.
    pub fn source_clock_error(&self, venue: &str) -> Option<&str> {
        self.data
            .source_clock
            .venue_clock(venue)
            .and_then(|clock| clock.last_error.as_deref())
    }

    /// Immediately requests a venue clock sample on a worker thread (ignores the refresh
    /// interval; still refuses to duplicate an in-flight request). Returns true when spawned.
    pub fn force_source_clock_sync(&mut self, venue: &str) -> bool {
        self.source_clock.request(venue).is_some()
    }

    /// Source-clock timestamp used for the pane's countdown: the deterministic demo clock for
    /// demo panes, `now_ms + venue offset` for live venue panes, and `None` for dataset panes.
    pub fn pane_source_now_ms(&self, index: usize) -> Option<i64> {
        let pane = self.data.panes.get(index)?;
        if pane.config.dataset.is_some()
            || pane
                .config
                .venue
                .eq_ignore_ascii_case(crate::state::DATASET_VENUE)
        {
            return None;
        }
        if pane.config.venue.eq_ignore_ascii_case(DEMO_VENUE) {
            return Some(self.data.demo_now_ms);
        }
        Some(
            self.data
                .source_clock
                .source_now_ms(&pane.config.venue, self.data.now_ms),
        )
    }

    /// Remaining milliseconds until the pane's current candle closes, when the countdown should
    /// be shown.
    ///
    /// Hidden when the countdown or the last-price label is disabled, the pane has no loaded
    /// bars, the active pane is replaying, the pane is a frozen dataset, or a live venue pane is
    /// not streaming (Connecting / Reconnecting / Offline / Error). Stale and Delayed live
    /// panes keep counting from the source clock.
    pub fn countdown_for_pane(&self, index: usize) -> Option<i64> {
        let chart_settings = &self.data.settings.chart;
        if !chart_settings.show_countdown || !chart_settings.show_price_line {
            return None;
        }
        let pane = self.data.panes.get(index)?;
        if pane.load != PaneLoadState::Loaded || (pane.bars.is_empty() && pane.forming.is_none()) {
            return None;
        }
        if self.replay.is_active() && self.replay.pane() == index {
            return None;
        }
        let venue = pane.config.venue.as_str();
        let is_demo = venue.eq_ignore_ascii_case(DEMO_VENUE);
        if !is_demo {
            if pane.config.dataset.is_some()
                || venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE)
            {
                return None;
            }
            if !matches!(
                pane.feed_state,
                PaneFeedState::Live | PaneFeedState::Delayed | PaneFeedState::Stale
            ) {
                return None;
            }
        }
        let source_now = self.pane_source_now_ms(index)?;
        let forming_open = pane.forming.map(|forming| forming.time());
        countdown_remaining_ms(pane.config.timeframe, source_now, forming_open)
    }

    /// Remaining countdown milliseconds currently stored on the pane's chart (what the engine
    /// renders under the last-price tag).
    pub fn pane_countdown_ms(&self, index: usize) -> Option<i64> {
        self.data
            .panes
            .get(index)
            .and_then(|pane| pane.chart.countdown)
    }

    /// Formatted countdown text for the pane's chart, when the countdown is shown.
    pub fn pane_countdown_text(&self, index: usize) -> Option<String> {
        self.pane_countdown_ms(index)
            .map(ochart_engine::format_countdown)
    }

    /// Current text of a chart colour field input draft (for tests and diagnostics).
    pub fn chart_form_draft(&self, field: ChartColorField) -> &str {
        self.data.chart_form.draft(field)
    }

    /// Current validation error of a chart colour field input, when invalid.
    pub fn chart_form_error(&self, field: ChartColorField) -> Option<&str> {
        self.data.chart_form.error(field)
    }

    /// Current raw watermark text draft in the chart settings dialog.
    pub fn chart_form_watermark_draft(&self) -> &str {
        self.data.chart_form.watermark_draft()
    }

    // ----- background source-clock pump ------------------------------------------------

    pub(crate) fn pump_source_clock(&mut self) {
        let messages = self.source_clock.poll();
        let now = self.data.now_ms;
        for message in messages {
            match message {
                SourceClockMessage::Synced {
                    venue, offset_ms, ..
                } => self
                    .data
                    .source_clock
                    .record_success(&venue, offset_ms, now),
                SourceClockMessage::Failed { venue, reason, .. } => {
                    self.data.source_clock.record_failure(&venue, reason, now)
                }
            }
        }
    }

    /// Schedules venue clock samples for visible live-venue panes when due (refresh 60 s,
    /// failure retry 15 s) and no sample is already in flight for that venue.
    pub(crate) fn ensure_source_clocks(&mut self) {
        let now = self.data.now_ms;
        let visible = self.data.visible_panes();
        let mut venues: Vec<String> = Vec::new();
        for index in 0..visible {
            let Some(pane) = self.data.panes.get(index) else {
                continue;
            };
            if pane.config.dataset.is_some() {
                continue;
            }
            let venue = pane.config.venue.trim();
            if venue.is_empty()
                || venue.eq_ignore_ascii_case(DEMO_VENUE)
                || venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE)
            {
                continue;
            }
            let key = venue.to_ascii_uppercase();
            if !venues.contains(&key) {
                venues.push(key);
            }
        }
        for venue in venues {
            if self.source_clock.is_in_flight(&venue) {
                continue;
            }
            if self.data.source_clock.is_due(&venue, now) {
                self.source_clock.request(&venue);
            }
        }
    }
}

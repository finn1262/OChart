//! App-side chart settings operations and candle-close countdown computation.
//!
//! The Chart settings dialog works on a live preview (`AppData::chart_dialog`): opening snapshots
//! the committed settings and timezone, every edit changes only the preview (which
//! `attach_charts`, the status strip and `countdown_for_pane` read through
//! `effective_chart`/`effective_timezone`) and OK commits the preview, marks the workspace dirty
//! (persisted through the preferences sidecar) and closes the dialog. Cancel, Esc and the close
//! button drop the preview so the committed settings render again; Reset defaults resets the
//! preview. The next frame re-resolves every pane's theme, watermark and countdown in
//! `attach_charts` without resetting views, drawings or studies. Countdown remaining time
//! follows the pane's data source clock: demo panes use the deterministic demo clock anchored
//! at `end_time_ms`, live venue panes add the venue clock offset sampled by the background
//! source-clock worker (0 = local clock fallback), and replay, dataset, offline/reconnecting and
//! empty panes hide the countdown.

use super::*;
use crate::chart_settings::{
    ChartColorField, ChartDialogState, ChartSettings, ChartSettingsTab, ColorPickerState,
    PRESET_COLORS,
};
use crate::source_clock::{SourceClockMessage, countdown_remaining_ms};

/// Boolean chart appearance switches toggled from the Chart settings dialog.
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
    /// Bullish candle bodies.
    BodyUp,
    /// Bearish candle bodies.
    BodyDown,
    /// Bullish candle borders.
    BorderUp,
    /// Bearish candle borders.
    BorderDown,
    /// Bullish candle wicks.
    WickUp,
    /// Bearish candle wicks.
    WickDown,
}

impl App {
    // ----- chart settings --------------------------------------------------------------

    /// Current committed chart appearance settings (what OK stores and the sidecar persists).
    pub fn chart_settings(&self) -> &ChartSettings {
        &self.data.settings.chart
    }

    /// Chart settings currently rendered: the open Chart settings dialog's live preview, or the
    /// committed settings when the dialog is closed.
    pub fn effective_chart_settings(&self) -> &ChartSettings {
        self.data.effective_chart()
    }

    /// Display timezone currently in effect (the dialog's live preview while Chart settings is
    /// open, otherwise the committed timezone).
    pub fn effective_timezone(&self) -> &str {
        self.data.effective_timezone()
    }

    /// Draft, live preview and revert snapshot of the open Chart settings dialog.
    pub fn chart_dialog(&self) -> Option<&ChartDialogState> {
        self.data.chart_dialog.as_ref()
    }

    /// Active left tab of the open Chart settings dialog.
    pub fn chart_settings_tab(&self) -> Option<ChartSettingsTab> {
        self.data.chart_dialog.as_ref().map(|dialog| dialog.tab)
    }

    /// Open colour picker state, when the picker is showing above the dialog.
    pub fn chart_picker(&self) -> Option<&ColorPickerState> {
        self.data
            .chart_dialog
            .as_ref()
            .and_then(|dialog| dialog.picker.as_ref())
    }

    /// Current hex text draft of the open colour picker.
    pub fn chart_picker_hex_draft(&self) -> Option<&str> {
        self.chart_picker().map(ColorPickerState::hex_draft)
    }

    /// Current hex validation error of the open colour picker.
    pub fn chart_picker_error(&self) -> Option<&str> {
        self.chart_picker().and_then(ColorPickerState::error)
    }

    /// Current opacity percentage (0..=100) of the open colour picker.
    pub fn chart_picker_opacity(&self) -> Option<f32> {
        self.chart_picker().map(ColorPickerState::opacity)
    }

    /// Replaces the committed chart settings (watermark text is sanitized). Marks the workspace
    /// dirty so the next autosave persists the sidecar. An open Chart settings dialog re-syncs
    /// its preview and snapshot to the committed value.
    pub fn set_chart_settings(&mut self, chart: ChartSettings) {
        let chart = chart.sanitized();
        if self.data.settings.chart != chart {
            self.data.settings.chart = chart.clone();
            self.mark_dirty();
        }
        if let Some(dialog) = self.data.chart_dialog.as_mut() {
            dialog.preview = chart.clone();
            dialog.baseline_chart = chart.clone();
            dialog.picker = None;
            self.data.chart_form.sync_from(&chart);
        }
    }

    /// Edits the committed chart settings in place; marks dirty only when the sanitized value
    /// changed. Programmatic API: the dialog UI edits the preview instead.
    pub fn update_chart_settings(&mut self, change: impl FnOnce(&mut ChartSettings)) {
        let mut next = self.data.settings.chart.clone();
        change(&mut next);
        self.set_chart_settings(next);
    }

    /// Resets chart settings to defaults.
    ///
    /// Inside the open Chart settings dialog (`Reset defaults`) this resets the live preview to
    /// `ChartSettings::default()` and UTC without touching the committed settings, so Cancel
    /// still restores the snapshot and OK commits the defaults. Outside the dialog it restores
    /// the defaults and UTC immediately and marks the workspace dirty.
    pub fn reset_chart_settings(&mut self) {
        if self.data.chart_dialog.is_some() {
            let preview = ChartSettings::default();
            self.data.chart_form.sync_from(&preview);
            if let Some(dialog) = self.data.chart_dialog.as_mut() {
                dialog.preview = preview;
                dialog.preview_timezone = String::from("UTC");
                dialog.picker = None;
            }
            return;
        }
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

    /// Snapshots the committed chart settings and timezone and starts the dialog preview.
    pub(crate) fn begin_chart_settings_dialog(&mut self) {
        if self.data.chart_dialog.is_some() {
            return;
        }
        let chart = self.data.settings.chart.clone().sanitized();
        let timezone = self.data.settings.timezone.clone();
        self.data.chart_form.sync_from(&chart);
        self.data.chart_dialog = Some(ChartDialogState {
            tab: ChartSettingsTab::Symbol,
            preview: chart.clone(),
            preview_timezone: timezone.clone(),
            baseline_chart: chart,
            baseline_timezone: timezone,
            picker: None,
        });
    }

    /// OK: commits the dialog preview (chart settings + timezone) to the app settings, marks
    /// the workspace dirty when anything changed and closes the dialog.
    pub(crate) fn commit_chart_settings(&mut self) {
        let Some(dialog) = self.data.chart_dialog.take() else {
            return;
        };
        let chart = dialog.preview.sanitized();
        let mut changed = false;
        if self.data.settings.chart != chart {
            self.data.settings.chart = chart.clone();
            changed = true;
        }
        if self.data.settings.timezone != dialog.preview_timezone
            && TimeZone::bundled(&dialog.preview_timezone).is_some()
        {
            let timezone = dialog.preview_timezone;
            self.data.settings.timezone = timezone.clone();
            for pane in &mut self.data.panes {
                let _ = pane.chart.set_timezone(&timezone);
            }
            changed = true;
        }
        self.data.chart_form.sync_from(&chart);
        if changed {
            self.mark_dirty();
        }
        self.close_dialog();
    }

    /// Switches the active left tab of the open Chart settings dialog.
    pub(crate) fn set_chart_settings_tab(&mut self, index: usize) {
        if let Some(dialog) = self.data.chart_dialog.as_mut() {
            dialog.tab = ChartSettingsTab::from_index(index);
        }
    }

    /// Edits the dialog preview when the dialog is open, otherwise the committed settings.
    pub(crate) fn edit_chart_preview(&mut self, change: impl FnOnce(&mut ChartSettings)) {
        if let Some(dialog) = self.data.chart_dialog.as_mut() {
            change(&mut dialog.preview);
        } else {
            let mut next = self.data.settings.chart.clone();
            change(&mut next);
            self.set_chart_settings(next);
        }
    }

    pub(crate) fn set_chart_toggle(&mut self, which: ChartToggle, value: bool) {
        self.edit_chart_preview(|chart| match which {
            ChartToggle::Grid => chart.show_grid = value,
            ChartToggle::Crosshair => chart.show_crosshair = value,
            ChartToggle::PriceScale => chart.show_price_scale = value,
            ChartToggle::TimeScale => chart.show_time_scale = value,
            ChartToggle::PriceLine => chart.show_price_line = value,
            ChartToggle::Countdown => chart.show_countdown = value,
            ChartToggle::StatusOhlc => chart.show_status_ohlc = value,
            ChartToggle::Watermark => chart.show_watermark = value,
            ChartToggle::BodyUp => chart.show_body_up = value,
            ChartToggle::BodyDown => chart.show_body_down = value,
            ChartToggle::BorderUp => chart.show_border_up = value,
            ChartToggle::BorderDown => chart.show_border_down = value,
            ChartToggle::WickUp => chart.show_wick_up = value,
            ChartToggle::WickDown => chart.show_wick_down = value,
        });
    }

    /// Previews a display timezone in the open Chart settings dialog (falls back to the
    /// committed `set_timezone` when the dialog is closed).
    pub(crate) fn preview_chart_timezone(&mut self, name: &str) {
        if TimeZone::bundled(name).is_none() {
            return;
        }
        if let Some(dialog) = self.data.chart_dialog.as_mut() {
            dialog.preview_timezone = name.to_owned();
        } else {
            self.set_timezone(name);
        }
    }

    pub(crate) fn apply_chart_watermark_text(&mut self, text: &str) {
        let AppData {
            chart_form,
            settings,
            chart_dialog,
            ..
        } = &mut self.data;
        if let Some(dialog) = chart_dialog.as_mut() {
            let _ = chart_form.apply_watermark_text(text, &mut dialog.preview);
        } else if chart_form.apply_watermark_text(text, &mut settings.chart) {
            self.mark_dirty();
        }
    }

    // ----- colour picker ---------------------------------------------------------------

    /// Opens the colour picker for `field` from the dialog's current preview colour.
    pub(crate) fn open_color_picker(&mut self, field: ChartColorField) {
        let kind = self.data.settings.theme.chart_kind();
        let base_theme = chart_theme(kind, 1.0, true);
        let Some(dialog) = self.data.chart_dialog.as_mut() else {
            return;
        };
        dialog.picker = Some(ColorPickerState::open(field, &dialog.preview, &base_theme));
    }

    /// Closes the colour picker, keeping whatever colour was already previewed.
    pub(crate) fn close_color_picker(&mut self) {
        if let Some(dialog) = self.data.chart_dialog.as_mut() {
            dialog.picker = None;
        }
    }

    pub(crate) fn apply_picker_hex(&mut self, text: &str) {
        let Some(dialog) = self.data.chart_dialog.as_mut() else {
            return;
        };
        let ChartDialogState {
            picker, preview, ..
        } = dialog;
        if let Some(picker) = picker.as_mut() {
            let _ = picker.apply_hex(text, preview);
        }
    }

    pub(crate) fn set_picker_opacity(&mut self, percent: f32) {
        let Some(dialog) = self.data.chart_dialog.as_mut() else {
            return;
        };
        let ChartDialogState {
            picker, preview, ..
        } = dialog;
        if let Some(picker) = picker.as_mut() {
            picker.set_opacity(percent, preview);
        }
    }

    pub(crate) fn apply_picker_preset(&mut self, index: usize) {
        let Some(preset) = PRESET_COLORS.get(index).copied() else {
            return;
        };
        let Some(dialog) = self.data.chart_dialog.as_mut() else {
            return;
        };
        let ChartDialogState {
            picker, preview, ..
        } = dialog;
        if let Some(picker) = picker.as_mut() {
            picker.apply_preset(preset, preview);
        }
    }

    pub(crate) fn picker_use_theme_default(&mut self) {
        let Some(dialog) = self.data.chart_dialog.as_mut() else {
            return;
        };
        let ChartDialogState {
            picker, preview, ..
        } = dialog;
        if let Some(picker) = picker.as_mut() {
            picker.use_theme_default(preview);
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
        let chart_settings = self.data.effective_chart();
        if !chart_settings.show_countdown || !chart_settings.show_price_line {
            return None;
        }
        let pane = self.data.panes.get(index)?;
        // Tick and range bars close on trade activity, not elapsed time: no candle countdown.
        if pane.config.timeframe.is_trade_defined() {
            return None;
        }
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

    /// Current raw watermark text draft in the Chart settings dialog.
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

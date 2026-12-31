//! Replay session control: start, reveal, play/pause, stepping, seeking, exit and replay state
//! accessors.

use super::*;

impl App {
    /// True while a replay session is active.
    pub fn replay_active(&self) -> bool {
        self.replay.is_active()
    }

    /// Replay cursor snapshot (revealed/total/playing/speed/buffering).
    pub fn replay_cursor(&self) -> ochart_replay::ReplayCursor {
        self.replay.cursor()
    }

    /// Pane slot being replayed.
    pub fn replay_pane(&self) -> usize {
        self.replay.pane()
    }

    /// True while replay playback is running (including buffering).
    pub fn replay_playing(&self) -> bool {
        self.replay.playing()
    }

    /// True while replay is waiting for more bars to become available.
    pub fn replay_buffering(&self) -> bool {
        self.replay.buffering()
    }

    /// Current replay speed preset.
    pub fn replay_speed(&self) -> ochart_replay::Speed {
        self.replay.speed()
    }

    /// Number of live updates buffered while replay is active.
    pub fn replay_buffered_updates(&self) -> usize {
        self.replay.buffered().len()
    }

    /// Validation error currently shown in the replay start dialog.
    pub fn replay_start_error(&self) -> Option<&str> {
        self.data.replay_ui.start_error.as_deref()
    }

    /// Sandbox alert events produced by the current replay session (never delivered).
    pub fn replay_alert_preview_events(&self) -> &[ochart_alerts::AlertEvent] {
        self.replay_alert_sandbox
            .as_ref()
            .map_or(&[], crate::alerts_ui::ReplayAlertSandbox::events)
    }

    /// Sandbox preview baseline bar time for `rule_id` during replay (not persisted).
    pub fn replay_alert_preview_last_bar_time(&self, rule_id: &str) -> Option<i64> {
        self.replay_alert_sandbox
            .as_ref()
            .and_then(|sandbox| sandbox.last_bar_time(rule_id))
    }

    /// Sandbox preview trigger count for `rule_id` during replay (not persisted).
    pub fn replay_alert_preview_trigger_count(&self, rule_id: &str) -> u64 {
        self.replay_alert_sandbox
            .as_ref()
            .map_or(0, |sandbox| sandbox.trigger_count(rule_id))
    }

    /// True when `index` is the pane currently locked by an active replay session.
    pub fn replay_locked_pane_index(&self, index: usize) -> bool {
        self.replay.is_active() && self.replay.pane() == index
    }

    /// Refuses an operation that would reset the replayed pane while replay is active,
    /// raising a visible notice. Returns true when the operation was blocked.
    pub(super) fn block_replay_pane_reset(&mut self, index: usize, action: &str) -> bool {
        if !self.replay_locked_pane_index(index) {
            return false;
        }
        let _ = self.push_toast(
            ochart_ui::StatusKind::Warning,
            "Exit replay first",
            format!(
                "{action} is unavailable while this pane is replaying; exit replay to change its source."
            ),
            None,
        );
        true
    }

    /// Ends replay cleanly before an operation that restores a snapshot (undo/redo, workspace
    /// import): the live series is restored and buffered live updates are applied first.
    pub(crate) fn end_replay_for_reset(&mut self, reason: &str) -> bool {
        if !self.replay.is_active() {
            return false;
        }
        let ended = self.exit_replay();
        if ended {
            let _ = self.push_toast(
                ochart_ui::StatusKind::Info,
                "Replay ended",
                format!("{reason} restored the live view for the replayed pane."),
                None,
            );
        }
        ended
    }

    /// Open the replay start dialog, or toggle play/pause when replay is already active.
    pub fn open_replay_start(&mut self) {
        if self.replay.is_active() {
            self.replay_toggle();
            return;
        }
        self.data.replay_ui.start_error = None;
        self.open_dialog(Dialog::ReplayStart);
    }

    /// Starts a replay session on the active pane. `input` is only used for
    /// `ReplayStartMode::DateOrBar` (YYYY-MM-DD, Unix ms or bar number, clamped).
    pub fn start_replay(&mut self, mode: ReplayStartMode, input: &str) -> Result<(), String> {
        if self.replay.is_active() {
            return Err(String::from("Replay is already active."));
        }
        let pane_index = self.data.active_index();
        let pane = &self.data.panes[pane_index];
        if !pane.is_loaded() || pane.bars.is_empty() {
            return Err(String::from(
                "Load a pane with bars before starting replay.",
            ));
        }
        let Some(series) = pane.config.series_key() else {
            return Err(String::from("Invalid series identifier."));
        };
        let start = match mode {
            ReplayStartMode::FirstBar => 1,
            ReplayStartMode::LastBar => pane.bars.len(),
            ReplayStartMode::DateOrBar => resolve_revealed(input, &pane.bars)?,
        };
        let session = ReplaySession {
            pane: pane_index,
            series,
            previous_feed_state: self.data.feed_state,
            total_bars: pane.bars.len(),
        };
        self.replay.start(
            &session,
            start,
            self.replay_base_interval_ms,
            self.data.now_ms,
        );
        self.data.feed_state = FeedState::Replay;
        self.data.replay_ui.jump_input.clear();
        self.data.replay_ui.start_error = None;
        // Alerts during replay are evaluated only in an ephemeral sandbox: no persisted
        // baselines/log/dedupe, no notifications, no beeps and no webhook deliveries.
        self.replay_alert_sandbox = Some(crate::alerts_ui::ReplayAlertSandbox::new(
            self.alerts.engine.rules(),
        ));
        let revealed = self.replay.revealed();
        self.apply_replay_reveal(pane_index, revealed, revealed);
        Ok(())
    }

    /// Applies the revealed-slice series to the replayed pane's chart/studies and evaluates
    /// alerts only for bars revealed by a forward move since the last application.
    fn apply_replay_reveal(&mut self, pane_index: usize, old_revealed: usize, new_revealed: usize) {
        let Some(pane) = self.data.panes.get(pane_index) else {
            return;
        };
        let Some(key) = pane.config.series_key() else {
            return;
        };
        let total = pane.bars.len();
        let new_count = new_revealed.min(total);
        let old_count = old_revealed.min(total);
        let display_key = pane.config.display_key();
        let slice: Vec<ClosedBar> = pane.bars[..new_count].to_vec();
        let series = SeriesData::new(display_key, SeriesKind::Candles, slice)
            .with_volume(true)
            .with_irregular_time(pane.config.timeframe.is_trade_defined());
        let Some(pane) = self.data.panes.get_mut(pane_index) else {
            return;
        };
        if let Some(model) = pane.chart.panes.first_mut() {
            model.series = series;
        }
        pane.chart.refresh_scales();
        pane.invalidate_study_bars();
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(pane_index);
        self.submit_studies(pane_index);
        if new_count > old_count
            && let Some(sandbox) = self.replay_alert_sandbox.as_mut()
        {
            // Replay reveals never touch the production alert engine, notifications,
            // persistence or webhook delivery: only the sandbox preview sees them.
            let now = self.data.now_ms;
            let bars: Vec<ClosedBar> =
                self.data.panes[pane_index].bars[old_count..new_count].to_vec();
            for bar in &bars {
                sandbox.evaluate(&key, bar, now);
            }
        }
    }

    pub(super) fn advance_replay(&mut self) {
        if !self.replay.is_active() {
            return;
        }
        let pane = self.replay.pane();
        let old = self.replay.revealed();
        let _ = self.replay.advance(self.data.now_ms);
        let new = self.replay.revealed();
        if new != old {
            self.apply_replay_reveal(pane, old, new);
        }
    }

    /// Starts or resumes replay playback.
    pub fn replay_play(&mut self) {
        if self.replay.is_active() {
            self.replay.play(self.data.now_ms);
        }
    }

    /// Pauses replay playback immediately.
    pub fn replay_pause(&mut self) {
        self.replay.pause();
    }

    /// Toggles replay play/pause.
    pub fn replay_toggle(&mut self) {
        if self.replay.is_active() {
            self.replay.toggle(self.data.now_ms);
        }
    }

    /// Reveals exactly one more bar (no-op at end or while buffering at the loaded edge).
    pub fn replay_step_forward(&mut self) -> bool {
        if !self.replay.is_active() {
            return false;
        }
        let pane = self.replay.pane();
        let old = self.replay.revealed();
        let moved = self.replay.step(self.data.now_ms);
        if moved {
            let new = self.replay.revealed();
            self.apply_replay_reveal(pane, old, new);
        }
        moved
    }

    /// Hides the cursor bar (steps back one revealed bar). Does not move below the first bar.
    pub fn replay_step_back(&mut self) -> bool {
        if !self.replay.is_active() {
            return false;
        }
        let pane = self.replay.pane();
        let old = self.replay.revealed();
        if self.replay.step_back(self.data.now_ms) {
            let new = self.replay.revealed();
            self.apply_replay_reveal(pane, new.min(old), new);
            true
        } else {
            false
        }
    }

    /// Changes the replay speed preset without skipping or duplicating bars.
    pub fn replay_set_speed(&mut self, speed: ochart_replay::Speed) {
        if self.replay.is_active() {
            self.replay.set_speed(speed, self.data.now_ms);
        }
    }

    /// Seeks the replay cursor to `revealed` bars (clamped to the loaded series, min 1).
    pub fn replay_seek_revealed(&mut self, revealed: usize) {
        if !self.replay.is_active() {
            return;
        }
        let pane = self.replay.pane();
        let total = self.data.panes.get(pane).map_or(0, |pane| pane.bars.len());
        if total == 0 {
            return;
        }
        let target = revealed.clamp(1, total);
        let old = self.replay.revealed();
        self.replay.seek(target, self.data.now_ms);
        let new = self.replay.revealed();
        if new != old {
            self.apply_replay_reveal(pane, old.min(new), new);
        }
    }

    /// Resolves a YYYY-MM-DD / Unix-ms / bar-number input and seeks the replay cursor.
    pub fn replay_jump(&mut self, input: &str) -> Result<usize, String> {
        if !self.replay.is_active() {
            return Err(String::from("Replay is not active."));
        }
        let pane = self.replay.pane();
        let bars = self
            .data
            .panes
            .get(pane)
            .map(|pane| pane.bars.as_slice())
            .unwrap_or(&[]);
        let revealed = resolve_revealed(input, bars)?;
        self.replay_seek_revealed(revealed);
        Ok(self.replay.revealed())
    }

    /// Updates how many bars are currently available to reveal (simulates partial history
    /// availability; the cursor is clamped and `buffering` reflects the stall).
    pub fn replay_set_available(&mut self, available: usize) {
        if !self.replay.is_active() {
            return;
        }
        let pane = self.replay.pane();
        let total = self.data.panes.get(pane).map_or(0, |pane| pane.bars.len());
        let old = self.replay.revealed();
        self.replay
            .set_available(available.min(total), self.data.now_ms);
        let new = self.replay.revealed();
        if new != old {
            self.apply_replay_reveal(pane, old.min(new), new);
        }
    }

    /// Exits replay, applying buffered live updates to the pane and restoring the full series.
    pub fn exit_replay(&mut self) -> bool {
        if !self.replay.is_active() {
            return false;
        }
        let exit = self.replay.exit();
        self.replay_alert_sandbox = None;
        let pane_index = exit.pane;
        let Some(pane) = self.data.panes.get(pane_index) else {
            return false;
        };
        // Use the series captured when replay started and only touch live series state when
        // the pane still shows that series (source changes are refused while replaying).
        let key = exit.series.clone().or_else(|| pane.config.series_key());
        let series_matches = key
            .as_ref()
            .is_some_and(|series| pane.config.series_key().as_ref() == Some(series));
        let previous_last = pane.bars.last().map(|bar| bar.time());
        let previous_forming_time = pane.forming.as_ref().map(FormingBar::time);
        let mut buffered = exit.buffered.closed;
        buffered.sort_by_key(ClosedBar::time);
        let mut accepted: Vec<ClosedBar> = Vec::new();
        let mut last_seen = previous_last;
        for bar in buffered {
            if last_seen.is_none_or(|last| bar.time() > last) {
                last_seen = Some(bar.time());
                accepted.push(bar);
            }
        }
        let forming = exit
            .buffered
            .forming
            .filter(|bar| last_seen.is_none_or(|last| bar.time() > last))
            .filter(|bar| previous_forming_time.is_none_or(|last| bar.time() >= last));
        let has_buffer = !accepted.is_empty() || forming.is_some();
        if let Some(pane) = self.data.panes.get_mut(pane_index) {
            pane.bars.extend(accepted.iter().cloned());
            if let Some(forming) = forming {
                pane.forming = Some(forming);
            }
        }
        if series_matches
            && let (Some(series), Some(pane)) = (&key, self.data.panes.get(pane_index))
            && self.live_feed.active_conn(pane_index).is_some()
        {
            self.live_feed
                .resync_series(pane_index, series.clone(), &pane.bars, pane.forming);
        }
        let (display_key, bars, forming_now, irregular_time) = {
            let pane = &self.data.panes[pane_index];
            (
                pane.config.display_key(),
                pane.bars.clone(),
                pane.forming,
                pane.config.timeframe.is_trade_defined(),
            )
        };
        let series = SeriesData::new(display_key, SeriesKind::Candles, bars)
            .with_volume(true)
            .with_irregular_time(irregular_time)
            .with_forming(forming_now);
        if let Some(pane) = self.data.panes.get_mut(pane_index) {
            if let Some(model) = pane.chart.panes.first_mut() {
                model.series = series;
            }
            pane.chart.refresh_scales();
            pane.invalidate_study_bars();
            pane.series_revision = pane.series_revision.saturating_add(1);
            pane.study_job_id = 0;
            for study in &mut pane.studies {
                study.mark_calculating();
            }
        }
        self.rebuild_pane_study_plots(pane_index);
        self.submit_studies(pane_index);
        if series_matches && let Some(series) = &key {
            for bar in &accepted {
                self.evaluate_alerts_closed(series, bar);
            }
        }
        if has_buffer {
            self.mark_dirty();
        }
        self.data.feed_state = exit.previous_feed_state;
        self.refresh_status_feed_state();
        true
    }
}

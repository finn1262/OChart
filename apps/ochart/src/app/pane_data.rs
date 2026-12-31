//! Live/pane data application: history requests, live feed updates, gap healing, older-history
//! paging and pane source switching.

use super::*;

/// Bound on WebSocket updates buffered per pane while its history refresh is in flight.
const MAX_EARLY_LIVE_UPDATES: usize = 2048;
/// Bound on the retained live-update latency samples (probes drain them every frame).
const MAX_LIVE_LATENCY_SAMPLES: usize = 512;

/// One WebSocket update message waiting to be coalesced with the other messages drained in
/// the same frame pump for a pane: (conn_id, updates, received_at).
type PendingLiveUpdates = Vec<(u64, Vec<BarUpdate>, std::time::Instant)>;
/// One WebSocket trade message waiting for the same pane frame pump: (conn_id, trades,
/// received_at).
type PendingLiveTrades = Vec<(u64, Vec<Trade>, std::time::Instant)>;
/// Bound on tick trades buffered per pane while its tick history refresh is in flight.
const MAX_EARLY_LIVE_TRADES: usize = 8192;
/// Bound on live tick trades buffered per pane while a tick gap refetch is pending.
const MAX_TICK_GAP_TRADES: usize = 16_384;

/// Human-readable kind label for a trade-derived timeframe, preserving existing tick wording.
fn trade_bar_kind(timeframe: Timeframe) -> &'static str {
    if timeframe.is_seconds() {
        "Second"
    } else if timeframe.is_range() {
        "Range"
    } else {
        "Tick"
    }
}

/// Size label used in history notes (`10-trade`, `10R`, `5s`), preserving tick wording.
fn trade_bar_units_label(timeframe: Timeframe) -> String {
    if let Some(count) = timeframe.tick_count() {
        format!("{count}-trade")
    } else if let Some(count) = timeframe.range_count() {
        format!("{count}R")
    } else {
        format!("{}s", timeframe.nominal_seconds().unwrap_or(1))
    }
}

fn quote_from_bars(bars: &[ClosedBar]) -> Option<Quote> {
    let last = bars.last()?;
    let previous = if bars.len() >= 2 {
        bars[bars.len() - 2].close()
    } else {
        last.open()
    };
    Some(feed::quote_from_closes(previous, last.close()))
}

impl App {
    /// Recomputes the status-strip feed chip from replay/live state of the active pane.
    pub(crate) fn refresh_status_feed_state(&mut self) {
        if self.replay.is_active() {
            self.data.feed_state = FeedState::Replay;
            return;
        }
        let index = self.data.active_index();
        let state = self.data.panes[index].feed_state.clone();
        self.data.feed_state = match state {
            PaneFeedState::Demo => FeedState::Live,
            other => other.to_feed_state(),
        };
    }

    pub(super) fn refresh_status_if_pane(&mut self, pane: usize) {
        if pane == self.data.active_index() {
            self.refresh_status_feed_state();
        }
    }

    pub(super) fn pump_live_feed(&mut self) {
        let messages = self.live_feed.poll();
        // Routing key is the pane's full SeriesKey identity (venue, market type, symbol,
        // expiry, timeframe). Messages carrying any other identity are dropped so spot and
        // perpetual/dated streams can never leak into each other during a pane switch.
        let expected: [Option<SeriesKey>; MAX_PANES] = std::array::from_fn(|index| {
            self.data
                .panes
                .get(index)
                .and_then(|pane| pane.config.series_key())
        });
        let mut pending: [PendingLiveUpdates; MAX_PANES] = std::array::from_fn(|_| Vec::new());
        let mut pending_trades: [PendingLiveTrades; MAX_PANES] =
            std::array::from_fn(|_| Vec::new());
        for message in messages {
            match message {
                LiveMessage::Updates {
                    conn_id,
                    pane,
                    series,
                    updates,
                    received_at,
                } => {
                    if pane < MAX_PANES
                        && expected[pane].as_ref() == Some(&series)
                        && updates.iter().all(|update| update.series() == &series)
                    {
                        pending[pane].push((conn_id, updates, received_at));
                    }
                }
                LiveMessage::Trades {
                    conn_id,
                    pane,
                    series,
                    trades,
                    received_at,
                } => {
                    if pane < MAX_PANES && expected[pane].as_ref() == Some(&series) {
                        pending_trades[pane].push((conn_id, trades, received_at));
                    }
                }
                other => {
                    let pane = match &other {
                        LiveMessage::History { pane, .. }
                        | LiveMessage::TickHistory { pane, .. }
                        | LiveMessage::State { pane, .. }
                        | LiveMessage::ProtocolIssue { pane, .. }
                        | LiveMessage::Fatal { pane, .. }
                        | LiveMessage::GapHistory { pane, .. }
                        | LiveMessage::TickGapStarted { pane, .. }
                        | LiveMessage::TickGap { pane, .. }
                        | LiveMessage::TickGapUnavailable { pane, .. }
                        | LiveMessage::OlderHistory { pane, .. }
                        | LiveMessage::OlderTickTrades { pane, .. } => *pane,
                        LiveMessage::Updates { .. } | LiveMessage::Trades { .. } => continue,
                    };
                    if pane < MAX_PANES
                        && matches!(
                            &other,
                            LiveMessage::GapHistory { series, .. }
                                | LiveMessage::TickGap { series, .. }
                            if expected[pane].as_ref() != Some(series)
                        )
                    {
                        continue;
                    }
                    if pane < MAX_PANES {
                        self.flush_pending_live_updates(pane, &mut pending[pane]);
                        self.flush_pending_live_trades(pane, &mut pending_trades[pane]);
                    }
                    self.handle_live_message(other);
                }
            }
        }
        for pane in 0..MAX_PANES {
            self.flush_pending_live_updates(pane, &mut pending[pane]);
            self.flush_pending_live_trades(pane, &mut pending_trades[pane]);
        }
    }

    /// Flushes the WebSocket trade messages drained for `pane` in this frame pump as one
    /// coalesced trade batch, or buffers them while the pane's tick history is still in flight.
    fn flush_pending_live_trades(&mut self, pane: usize, pending: &mut PendingLiveTrades) {
        if pending.is_empty() {
            return;
        }
        let drained = std::mem::take(pending);
        let Some(conn_id) = self.live_feed.active_conn(pane) else {
            return;
        };
        let history_ready =
            self.live_history_conn.get(pane).and_then(|conn| *conn) == Some(conn_id);
        let replay_live = self.replay.is_active() && self.replay.pane() == pane;
        let mut trades: Vec<Trade> = Vec::new();
        let mut receipts: Vec<(std::time::Instant, usize)> = Vec::new();
        for (message_conn, message_trades, received_at) in drained {
            if message_conn != conn_id || message_trades.is_empty() {
                continue;
            }
            if history_ready || replay_live {
                receipts.push((received_at, message_trades.len()));
                trades.extend(message_trades);
            } else {
                self.buffer_early_live_trades(pane, message_trades);
            }
        }
        if !trades.is_empty() {
            self.on_live_trades(pane, trades, &receipts);
        }
    }

    /// Buffers tick trades received before the pane's tick history snapshot was applied.
    fn buffer_early_live_trades(&mut self, pane: usize, trades: Vec<Trade>) {
        let Some(buffer) = self.live_early_trades.get_mut(pane) else {
            return;
        };
        for trade in trades {
            if buffer.len() >= MAX_EARLY_LIVE_TRADES {
                buffer.remove(0);
            }
            buffer.push(trade);
        }
    }

    /// Flushes the WebSocket update messages drained for `pane` in this frame pump as one
    /// coalesced batch (or buffers them while the pane's history refresh is still in flight).
    fn flush_pending_live_updates(&mut self, pane: usize, pending: &mut PendingLiveUpdates) {
        if pending.is_empty() {
            return;
        }
        let drained = std::mem::take(pending);
        let Some(conn_id) = self.live_feed.active_conn(pane) else {
            return;
        };
        let history_ready =
            self.live_history_conn.get(pane).and_then(|conn| *conn) == Some(conn_id);
        let replay_live = self.replay.is_active() && self.replay.pane() == pane;
        let mut updates: Vec<BarUpdate> = Vec::new();
        let mut receipts: Vec<(std::time::Instant, usize)> = Vec::new();
        for (update_conn, message_updates, received_at) in drained {
            if update_conn != conn_id || message_updates.is_empty() {
                continue;
            }
            if history_ready || replay_live {
                receipts.push((received_at, message_updates.len()));
                updates.extend(message_updates);
            } else {
                self.buffer_early_live_updates(pane, message_updates);
            }
        }
        if !updates.is_empty() {
            self.on_live_updates(pane, updates, &receipts);
        }
    }

    /// Handles one non-update live-feed message. Update messages are coalesced per pane by
    /// `pump_live_feed` so every frame applies at most one batch per pane.
    fn handle_live_message(&mut self, message: LiveMessage) {
        match message {
            LiveMessage::History {
                conn_id,
                pane,
                job_id,
                series,
                venue,
                result,
                elapsed_ms: _,
            } => {
                if self.live_feed.active_conn(pane) != Some(conn_id) {
                    return;
                }
                let matches = self.data.panes.get(pane).is_some_and(|pane_rt| {
                    pane_rt.request_id == job_id
                        && pane_rt.config.series_key().as_ref() == Some(&series)
                });
                if !matches {
                    return;
                }
                match result {
                    Ok(updates) => {
                        match self.live_feed.insert_history(pane, series.clone(), updates) {
                            Ok(history) => {
                                self.apply_live_history_to_pane(
                                    pane, conn_id, &series, &venue, history,
                                );
                                // Drain socket messages that arrived while the REST refresh
                                // was in flight, in arrival order, once the series store is
                                // ready.
                                self.drain_early_live_messages(pane, conn_id);
                            }
                            Err(error) => self.fail_live_history(pane, &venue, &series, &error),
                        }
                    }
                    Err(error) => self.fail_live_history(pane, &venue, &series, &error),
                }
            }
            LiveMessage::State {
                conn_id,
                pane,
                state,
            } => {
                if self.live_feed.active_conn(pane) != Some(conn_id) {
                    return;
                }
                let history_ready =
                    self.live_history_conn.get(pane).and_then(|conn| *conn) == Some(conn_id);
                if history_ready {
                    // History is already applied: this state is the latest socket state and
                    // can be shown immediately.
                    if let Some(slot) = self.live_pending_state.get_mut(pane) {
                        *slot = None;
                    }
                    self.apply_live_state(pane, state);
                    return;
                }
                // History is still in flight. Always keep the latest socket state (not the
                // first one) so a stale pending Live cannot override a later Reconnecting
                // or Connecting when early updates drain; reconnect/connecting states are
                // still shown immediately on any cached preview.
                let visible_now = matches!(
                    state,
                    PaneFeedState::Connecting | PaneFeedState::Reconnecting { .. }
                );
                let state_for_later = state.clone();
                if let Some(slot) = self.live_pending_state.get_mut(pane) {
                    *slot = Some((conn_id, state_for_later));
                }
                if visible_now {
                    self.apply_live_state(pane, state);
                }
            }
            LiveMessage::Updates { .. } | LiveMessage::Trades { .. } => {}
            LiveMessage::TickHistory {
                conn_id,
                pane,
                job_id,
                series,
                venue,
                result,
                elapsed_ms: _,
            } => {
                if self.live_feed.active_conn(pane) != Some(conn_id) {
                    return;
                }
                let matches = self.data.panes.get(pane).is_some_and(|pane_rt| {
                    pane_rt.request_id == job_id
                        && pane_rt.config.series_key().as_ref() == Some(&series)
                        && crate::trade_bars::uses_trade_feed(series.timeframe())
                });
                if !matches {
                    return;
                }
                match result {
                    Ok(trades) => {
                        self.apply_tick_history_to_pane(pane, conn_id, &series, &venue, trades)
                    }
                    Err(error) => self.fail_live_history(pane, &venue, &series, &error),
                }
            }
            LiveMessage::TickGapStarted {
                conn_id,
                pane,
                gap_id,
            } => {
                if self.live_feed.active_conn(pane) == Some(conn_id) && pane < MAX_PANES {
                    let previous = self.tick_gap_pending[pane];
                    self.tick_gap_pending[pane] = Some((conn_id, gap_id));
                    if previous.is_some_and(|(_, previous_id)| previous_id != gap_id) {
                        // A newer reconnect superseded the previous gap refetch; drop its
                        // unmerged result but keep buffered live trades for the new merge.
                        self.tick_gap_ready[pane] = None;
                    }
                }
            }
            LiveMessage::TickGap {
                conn_id,
                pane,
                gap_id,
                trades,
                error,
                series: _,
                elapsed_ms: _,
            } => {
                if self.live_feed.active_conn(pane) != Some(conn_id) || pane >= MAX_PANES {
                    return;
                }
                if self.tick_gap_pending[pane] != Some((conn_id, gap_id)) {
                    // Stale gap refetch (superseded by a newer reconnect): never apply it out
                    // of order.
                    return;
                }
                if let Some(detail) = error {
                    if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                        pane_rt.feed_error = Some(format!(
                            "trade history refetch after reconnect failed (retrying): {detail}"
                        ));
                    }
                } else {
                    let clear_issue = self.data.panes.get(pane).is_some_and(|pane_rt| {
                        pane_rt.feed_error.as_deref().is_some_and(|error| {
                            error.starts_with("trade history refetch after reconnect failed")
                        })
                    });
                    if clear_issue && let Some(pane_rt) = self.data.panes.get_mut(pane) {
                        pane_rt.feed_error = None;
                    }
                    self.tick_gap_ready[pane] = Some((conn_id, gap_id, trades));
                    self.try_apply_tick_gap(pane);
                }
            }
            LiveMessage::TickGapUnavailable {
                conn_id,
                pane,
                detail,
            } => {
                if self.live_feed.active_conn(pane) == Some(conn_id)
                    && let Some(pane_rt) = self.data.panes.get_mut(pane)
                {
                    let short: String = detail.chars().take(160).collect();
                    // Keep the informative history-start note; surface the unrecoverable gap as
                    // the pane's feed error detail instead of overwriting it.
                    if pane_rt.tick_history_note.is_none() {
                        pane_rt.tick_history_note = Some(detail);
                    }
                    pane_rt.feed_error = Some(format!("tick history gap unavailable: {short}"));
                }
            }
            LiveMessage::OlderTickTrades {
                conn_id,
                pane,
                job_id,
                series,
                before_time,
                result,
                elapsed_ms: _,
            } => {
                if self.live_feed.active_conn(pane) == Some(conn_id) {
                    self.on_older_tick_trades(pane, job_id, &series, before_time, result);
                }
            }
            LiveMessage::ProtocolIssue {
                conn_id,
                pane,
                detail,
            } => {
                if self.live_feed.active_conn(pane) == Some(conn_id)
                    && let Some(pane_rt) = self.data.panes.get_mut(pane)
                {
                    pane_rt.feed_malformed = pane_rt.feed_malformed.saturating_add(1);
                    pane_rt.feed_error = Some(detail);
                }
            }
            LiveMessage::Fatal {
                conn_id,
                pane,
                detail,
            } => {
                if self.live_feed.active_conn(pane) != Some(conn_id) {
                    return;
                }
                let offline = PaneFeedState::Offline(detail);
                if self.live_history_conn.get(pane).and_then(|conn| *conn) == Some(conn_id) {
                    if let Some(slot) = self.live_pending_state.get_mut(pane) {
                        *slot = None;
                    }
                    self.apply_live_state(pane, offline);
                } else if let Some(slot) = self.live_pending_state.get_mut(pane) {
                    // A fatal socket error arrived before the history refresh landed: report
                    // OFFLINE only after the fresh history (or cached bars) is on screen,
                    // replacing any earlier pending Live/Reconnecting state.
                    *slot = Some((conn_id, offline));
                }
            }
            LiveMessage::GapHistory {
                conn_id,
                pane,
                updates,
                error,
                series: _,
                elapsed_ms: _,
            } => {
                if self.live_feed.active_conn(pane) == Some(conn_id) {
                    if let Some(detail) = error {
                        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                            pane_rt.feed_error = Some(format!(
                                "history refetch after reconnect failed (retrying): {detail}"
                            ));
                        }
                    } else {
                        // A retry succeeded: clear the gap-refetch error detail, then merge
                        // any missing closed bars and refresh the history cache.
                        let clear_issue = self.data.panes.get(pane).is_some_and(|pane_rt| {
                            pane_rt.feed_error.as_deref().is_some_and(|error| {
                                error.starts_with("history refetch after reconnect failed")
                            })
                        });
                        if clear_issue && let Some(pane_rt) = self.data.panes.get_mut(pane) {
                            pane_rt.feed_error = None;
                        }
                        if !updates.is_empty() {
                            self.on_gap_history(pane, updates);
                        }
                    }
                }
            }
            LiveMessage::OlderHistory {
                conn_id,
                pane,
                job_id,
                series,
                before_time,
                result,
                elapsed_ms: _,
            } => {
                if self.live_feed.active_conn(pane) == Some(conn_id) {
                    self.on_older_history(pane, job_id, &series, before_time, result);
                }
            }
        }
    }

    fn fail_live_history(&mut self, pane: usize, venue: &str, series: &SeriesKey, error: &str) {
        if self.replay_locked_pane_index(pane) {
            return;
        }
        // Stop the live socket started alongside the history fetch and drop buffered early
        // messages; the pane stays offline/error until an explicit Retry.
        self.live_feed.cancel_pane(pane);
        self.clear_live_buffers(pane);
        let keep_cached = self
            .data
            .panes
            .get(pane)
            .is_some_and(|pane_rt| pane_rt.is_loaded() && !pane_rt.bars.is_empty());
        if keep_cached {
            // Cached history stays visible with an explicit OFFLINE state and header Retry;
            // cached bars are never displayed as LIVE.
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.older_loading = false;
                pane_rt.older_requested = 0;
                if crate::trade_bars::uses_trade_feed(pane_rt.config.timeframe) {
                    pane_rt.tick_builder = None;
                    pane_rt.tick_history_note =
                        Some(format!("Showing cached tick bars while offline: {error}"));
                }
            }
            self.apply_live_state(pane, PaneFeedState::Offline(error.to_owned()));
            return;
        }
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            pane_rt.load = PaneLoadState::Error(format!("{venue} {}: {error}", series.symbol()));
            pane_rt.feed_state = PaneFeedState::Offline(error.to_owned());
            pane_rt.feed_error = Some(error.to_owned());
            pane_rt.bars.clear();
            pane_rt.forming = None;
            pane_rt.clear_tick_state();
            pane_rt.invalidate_study_bars();
            pane_rt.older_loading = false;
            pane_rt.older_requested = 0;
            pane_rt.older_retries = 0;
            pane_rt.older_retry_after_ms = 0;
            pane_rt.series_revision = pane_rt.series_revision.saturating_add(1);
            pane_rt.study_job_id = 0;
            for study in &mut pane_rt.studies {
                study.mark_calculating();
            }
        }
        self.rebuild_pane_study_plots(pane);
        self.refresh_status_if_pane(pane);
    }

    /// Applies a socket state transition to the pane (transition log, feed state and error
    /// detail for explicit failure states).
    fn apply_live_state(&mut self, pane: usize, state: PaneFeedState) {
        self.record_feed_transition(pane, state.clone());
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            if let PaneFeedState::Offline(detail) | PaneFeedState::Error(detail) = &state {
                pane_rt.feed_error = Some(detail.clone());
            }
            pane_rt.feed_state = state;
        }
        self.refresh_status_if_pane(pane);
    }

    /// Clears per-pane live buffering and history-applied tracking.
    pub(super) fn clear_live_buffers(&mut self, pane: usize) {
        if pane < MAX_PANES {
            self.live_history_conn[pane] = None;
            self.live_early_updates[pane].clear();
            self.live_early_trades[pane].clear();
            self.tick_gap_pending[pane] = None;
            self.tick_gap_ready[pane] = None;
            self.tick_gap_buffer[pane].clear();
            self.live_pending_state[pane] = None;
        }
    }

    /// Drains buffered early tick trades once the tick history snapshot landed.
    fn drain_early_tick_trades(&mut self, pane: usize, conn_id: u64) {
        if self.live_history_conn.get(pane).and_then(|conn| *conn) != Some(conn_id)
            || self.live_feed.active_conn(pane) != Some(conn_id)
        {
            return;
        }
        let Some(buffer) = self.live_early_trades.get_mut(pane) else {
            return;
        };
        let trades = std::mem::take(buffer);
        if !trades.is_empty() {
            self.on_live_trades(pane, trades, &[]);
        }
    }

    /// Buffers a WebSocket update received before the pane's history refresh was applied.
    ///
    /// Bounded to [`MAX_EARLY_LIVE_UPDATES`]: when full, the oldest forming update is dropped
    /// first (forming bars are superseded snapshots), keeping closed bars in arrival order.
    fn buffer_early_live_updates(&mut self, pane: usize, updates: Vec<BarUpdate>) {
        let Some(buffer) = self.live_early_updates.get_mut(pane) else {
            return;
        };
        for update in updates {
            if buffer.len() >= MAX_EARLY_LIVE_UPDATES {
                if let Some(position) = buffer.iter().position(BarUpdate::is_forming) {
                    buffer.remove(position);
                } else {
                    buffer.remove(0);
                }
            }
            buffer.push(update);
        }
    }

    /// Drains buffered early updates and a held socket state once the history refresh landed.
    fn drain_early_live_messages(&mut self, pane: usize, conn_id: u64) {
        if self.live_history_conn.get(pane).and_then(|conn| *conn) != Some(conn_id)
            || self.live_feed.active_conn(pane) != Some(conn_id)
        {
            return;
        }
        let Some(buffer) = self.live_early_updates.get_mut(pane) else {
            return;
        };
        let updates = std::mem::take(buffer);
        if !updates.is_empty() {
            self.on_live_updates(pane, updates, &[]);
        }
        if self.live_feed.active_conn(pane) != Some(conn_id) {
            return;
        }
        // Early updates can set the feed state through `live_state_for_bar`; the latest socket
        // state recorded for this connection must win after them (for example RECONNECTING
        // while the socket is in backoff, never a stale LIVE).
        let pending = self.live_pending_state.get_mut(pane).and_then(Option::take);
        if let Some((pending_conn, state)) = pending
            && pending_conn == conn_id
        {
            self.apply_live_state(pane, state);
        }
    }

    fn apply_live_history_to_pane(
        &mut self,
        pane_index: usize,
        conn_id: u64,
        series: &SeriesKey,
        _venue: &str,
        history: crate::live_feed::LiveHistory,
    ) {
        // Defense in depth: live history never overwrites a pane that is replaying.
        if self.replay_locked_pane_index(pane_index) {
            return;
        }
        let dpi = self.data.viewport.dpi_scale;
        let settings = self.data.settings.clone();
        let now = self.data.now_ms;
        let forming = history.forming;
        let last_closed = history.bars.last().copied();
        let Some(pane) = self.data.panes.get_mut(pane_index) else {
            return;
        };
        let mut chart = build_chart(
            &settings,
            &pane.config,
            &history.bars,
            forming,
            pane.chart_rect,
            dpi,
        );
        let drawings = pane.chart.snapshot_drawings();
        let selection = pane.chart.selection;
        chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = chart.select_drawing(Some(id));
        }
        pane.bars = history.bars;
        pane.forming = forming;
        pane.load = PaneLoadState::Loaded;
        pane.chart = chart;
        pane.invalidate_study_bars();
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        // History is loaded, but the feed stays CONNECTING until the socket worker reports
        // LIVE (or a pending subscription error is drained right after this call). Keep any
        // malformed-message detail already recorded from this connection's socket before the
        // history result landed (request_pane_history cleared stale errors for the new request).
        pane.feed_state = PaneFeedState::Connecting;
        pane.feed_last_message_ms = Some(now);
        pane.older_loading = false;
        pane.older_requested = 0;
        pane.history_exhausted = false;
        pane.older_retries = 0;
        pane.older_retry_after_ms = 0;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        if let Some(quote) = quote_from_bars(&pane.bars) {
            self.data.quotes.insert(series.symbol().to_owned(), quote);
        }
        self.rebuild_pane_study_plots(pane_index);
        self.prune_selection();
        self.submit_studies(pane_index);
        if pane_index < MAX_PANES {
            self.live_history_conn[pane_index] = Some(conn_id);
        }
        // Cache the fresh closed history on a worker thread for instant cached revisits.
        self.cache_pane_history(pane_index, true);
        if let Some(last) = &last_closed {
            self.reconcile_alert_baselines(series, last);
        }
        self.refresh_status_if_pane(pane_index);
    }

    /// Applies the initial trade-history snapshot for `pane_index`: builds second, tick or
    /// range bars with [`crate::trade_bars::TradeBarBuilder`], registers the snapshot with the
    /// live feed, paints
    /// the pane (empty snapshots are valid for stream-only venues), records the history-start
    /// marker/note and drains early trades buffered while the snapshot was in flight.
    fn apply_tick_history_to_pane(
        &mut self,
        pane_index: usize,
        conn_id: u64,
        series: &SeriesKey,
        venue: &str,
        trades: Vec<Trade>,
    ) {
        if self.replay_locked_pane_index(pane_index) {
            return;
        }
        let timeframe = series.timeframe();
        let bar_kind = trade_bar_kind(timeframe);
        if timeframe.is_range() && trades.is_empty() {
            // No minimum price increment can be inferred without observed distinct prices;
            // wait for live trades instead of inventing a tick size or synthetic bars.
            if let Some(pane_rt) = self.data.panes.get_mut(pane_index) {
                pane_rt.clear_tick_state();
                pane_rt.tick_history_note = Some(format!(
                    "{bar_kind} bars need distinct trade prices to determine the minimum tick size; waiting for live {venue} trades."
                ));
                pane_rt.history_exhausted = !self
                    .adapter_provider
                    .adapter(venue)
                    .is_some_and(|adapter| adapter.descriptor().trade_history().paginates());
            }
            self.drain_early_tick_trades(pane_index, conn_id);
            self.drain_early_live_messages(pane_index, conn_id);
            return;
        }
        let (builder, history) =
            match crate::trade_bars::TradeBarBuilder::from_trades(timeframe, None, &trades) {
                Ok(value) => value,
                Err(error) => {
                    self.fail_live_history(pane_index, venue, series, &error.to_string());
                    return;
                }
            };
        let live_history = match self.live_feed.insert_tick_history(
            pane_index,
            series.clone(),
            history.closed.clone(),
            history.forming,
        ) {
            Ok(history) => history,
            Err(error) => {
                self.fail_live_history(pane_index, venue, series, &error);
                return;
            }
        };
        let support = self
            .adapter_provider
            .adapter(venue)
            .map(|adapter| adapter.descriptor().trade_history());
        let stream_only = support.is_some_and(|support| !support.supports_history());
        let can_page = support.is_some_and(|support| support.paginates());
        let recent_cap = match support {
            Some(ochart_adapters::TradeHistorySupport::Recent { max_trades }) => Some(max_trades),
            _ => None,
        };
        self.apply_live_history_to_pane(pane_index, conn_id, series, venue, live_history);
        let start_ms = history
            .first_trade_time
            .or_else(|| history.closed.first().map(ClosedBar::time));
        let mut note = if history.trades == 0 {
            if stream_only {
                format!(
                    "{venue} streams live trades only: no public trade history, so {bar_kind} bars start from the first live trade."
                )
            } else {
                format!(
                    "{venue} returned no recent trades; tick bars will start from the next live trade."
                )
            }
        } else if stream_only {
            format!(
                "Live trades only: no public trade history. {bar_kind} history starts at the first observed trade ({} loaded).",
                history.trades
            )
        } else if history.closed.is_empty() && history.forming.is_some() {
            format!(
                "Recent trade backfill: forming bar has {} traded fills ({}).",
                history.forming_units,
                timeframe.display_code()
            )
        } else {
            format!(
                "{bar_kind} history starts with the oldest loaded trade ({} trades loaded).",
                history.trades
            )
        };
        if let Some(cap) = recent_cap {
            note.push_str(&format!(
                " Older {bar_kind} bars are unavailable: {venue} returns only the newest {cap} trades with no end-time cursor."
            ));
        }
        if timeframe.is_range() {
            note.push_str(
                " Minimum tick size inferred from the smallest positive difference between distinct observed trade prices.",
            );
        }
        if let Some(pane_rt) = self.data.panes.get_mut(pane_index) {
            pane_rt.tick_builder = Some(builder);
            pane_rt.tick_forming_trades = history.forming_units;
            pane_rt.tick_history_trades = history.trades;
            pane_rt.tick_history_start_ms = start_ms;
            pane_rt.tick_stream_only = stream_only;
            pane_rt.tick_history_note = Some(note);
            pane_rt.history_exhausted = !can_page;
        }
        // While a tick gap barrier is pending, early trades must wait for the refetch so
        // missed trades between the snapshot and socket open are merged chronologically
        // instead of being dropped as late behind a newer early live trade.
        let pending_gap = self.tick_gap_pending[pane_index]
            .is_some_and(|(conn, _)| self.live_feed.active_conn(pane_index) == Some(conn));
        if pending_gap {
            let early = std::mem::take(&mut self.live_early_trades[pane_index]);
            if !early.is_empty() {
                self.buffer_tick_gap_trades(pane_index, early);
            }
        } else {
            self.drain_early_tick_trades(pane_index, conn_id);
        }
        self.try_apply_tick_gap(pane_index);
        self.drain_early_live_messages(pane_index, conn_id);
    }

    /// Applies one coalesced batch of live trades to a tick pane, or buffers them while a tick
    /// gap refetch barrier is pending so missed trades and post-reconnect live trades are merged
    /// in one chronologically sorted, deduplicated batch.
    fn on_live_trades(
        &mut self,
        pane: usize,
        trades: Vec<Trade>,
        receipts: &[(std::time::Instant, usize)],
    ) {
        if pane >= MAX_PANES {
            return;
        }
        let pending = self.tick_gap_pending[pane]
            .is_some_and(|(conn_id, _)| self.live_feed.active_conn(pane) == Some(conn_id));
        if pending {
            self.buffer_tick_gap_trades(pane, trades);
            let now = self.data.now_ms;
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.feed_last_message_ms = Some(now);
            }
            self.refresh_status_if_pane(pane);
            return;
        }
        self.apply_tick_trades_now(pane, trades, receipts);
    }

    /// Buffers live tick trades received while the pane's tick gap refetch is pending.
    fn buffer_tick_gap_trades(&mut self, pane: usize, trades: Vec<Trade>) {
        let Some(buffer) = self.tick_gap_buffer.get_mut(pane) else {
            return;
        };
        for trade in trades {
            if buffer.len() >= MAX_TICK_GAP_TRADES {
                buffer.remove(0);
            }
            buffer.push(trade);
        }
    }

    /// Merges and applies a completed tick gap refetch together with any live trades buffered
    /// while the barrier was pending. Does nothing until both the tick history builder exists
    /// and the matching gap result has arrived.
    fn try_apply_tick_gap(&mut self, pane: usize) {
        if pane >= MAX_PANES {
            return;
        }
        let Some((conn_id, gap_id)) = self.tick_gap_pending[pane] else {
            return;
        };
        if self.live_feed.active_conn(pane) != Some(conn_id) {
            self.tick_gap_pending[pane] = None;
            self.tick_gap_ready[pane] = None;
            self.tick_gap_buffer[pane].clear();
            return;
        }
        let ready_matches =
            self.tick_gap_ready[pane]
                .as_ref()
                .is_some_and(|(ready_conn, ready_gap, _)| {
                    *ready_conn == conn_id && *ready_gap == gap_id
                });
        if !ready_matches
            || !self.data.panes.get(pane).is_some_and(|pane_rt| {
                pane_rt
                    .config
                    .series_key()
                    .is_some_and(|key| crate::trade_bars::uses_trade_feed(key.timeframe()))
            })
        {
            return;
        }
        let Some((_, _, gap_trades)) = self.tick_gap_ready[pane].take() else {
            return;
        };
        self.tick_gap_pending[pane] = None;
        let mut combined = gap_trades;
        combined.append(&mut self.tick_gap_buffer[pane]);
        self.apply_tick_trades_now(pane, combined, &[]);
    }

    /// Applies one ordered batch of raw trades to a trade-derived pane's [`crate::trade_bars::TradeBarBuilder`]
    /// and feeds the resulting closed/forming bar updates through the normal live commit path.
    fn apply_tick_trades_now(
        &mut self,
        pane: usize,
        trades: Vec<Trade>,
        receipts: &[(std::time::Instant, usize)],
    ) {
        let now = self.data.now_ms;
        let Some(series) = self
            .data
            .panes
            .get(pane)
            .and_then(|pane_rt| pane_rt.config.series_key())
        else {
            return;
        };
        let applied = (|| -> Option<crate::trade_bars::TradeBarUpdate> {
            let pane_rt = self.data.panes.get_mut(pane)?;
            if pane_rt.tick_builder.is_none()
                && crate::trade_bars::uses_trade_feed(series.timeframe())
            {
                return match crate::trade_bars::TradeBarBuilder::from_trades(
                    series.timeframe(),
                    None,
                    &trades,
                ) {
                    Ok((builder, history)) => {
                        let update = crate::trade_bars::TradeBarUpdate {
                            closed: history.closed,
                            forming: history.forming,
                            forming_units: history.forming_units,
                            accepted: history.trades,
                            duplicates: history.duplicates,
                            late_dropped: history.late_dropped,
                            first_trade_time: history.first_trade_time,
                            last_trade_time: history.last_trade_time,
                        };
                        pane_rt.tick_builder = Some(builder);
                        pane_rt.tick_forming_trades = update.forming_units;
                        pane_rt.tick_history_trades = update.accepted;
                        if pane_rt.tick_history_start_ms.is_none() {
                            pane_rt.tick_history_start_ms = update.first_trade_time;
                        }
                        Some(update)
                    }
                    Err(error) => {
                        pane_rt.feed_error = Some(format!("trade bar build failed: {error}"));
                        None
                    }
                };
            }
            let builder = pane_rt.tick_builder.as_mut()?;
            let update = match builder.apply_trades(&trades) {
                Ok(update) => update,
                Err(error) => {
                    pane_rt.feed_error = Some(format!("trade bar build failed: {error}"));
                    return None;
                }
            };
            pane_rt.tick_forming_trades = update.forming_units;
            pane_rt.tick_history_trades =
                pane_rt.tick_history_trades.saturating_add(update.accepted);
            if update.late_dropped > 0 {
                pane_rt.feed_error = Some(format!(
                    "ignored {} late trade(s) older than the open forming or last closed trade bar",
                    update.late_dropped
                ));
            } else if pane_rt
                .feed_error
                .as_deref()
                .is_some_and(|error| error.starts_with("ignored "))
            {
                // A successful later batch clears a transient late-trade notice.
                pane_rt.feed_error = None;
            }
            if pane_rt.tick_history_start_ms.is_none() {
                pane_rt.tick_history_start_ms = builder.first_trade_time();
            }
            Some(update)
        })();
        let Some(update) = applied else {
            return;
        };
        let mut updates: Vec<BarUpdate> = update
            .closed
            .iter()
            .map(|bar| BarUpdate::Closed(series.clone(), *bar))
            .collect();
        if let Some(forming) = update.forming {
            updates.push(BarUpdate::Forming(series.clone(), forming));
        }
        if updates.is_empty() {
            // Duplicate-only or late-only batches still prove the feed delivered live data.
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.feed_last_message_ms = Some(now);
            }
            self.refresh_status_if_pane(pane);
        } else {
            self.on_live_updates(pane, updates, receipts);
        }
        if let Some(pane_rt) = self.data.panes.get_mut(pane)
            && pane_rt.tick_history_start_ms.is_none()
            && let Some(first) = update.first_trade_time
        {
            pane_rt.tick_history_start_ms = Some(first);
        }
    }
    /// Handles an older tick-trades page fetched for scroll-left pagination. The page is
    /// aligned to complete N-trade bars ending at the current oldest bar and prepended through
    /// the live feed's merge (existing history is never rewritten).
    fn on_older_tick_trades(
        &mut self,
        pane: usize,
        job_id: u64,
        series: &SeriesKey,
        before_time: i64,
        result: Result<Vec<Trade>, String>,
    ) {
        let Some(pane_rt) = self.data.panes.get(pane) else {
            return;
        };
        if pane_rt.request_id != job_id
            || !pane_rt.is_loaded()
            || pane_rt.config.series_key().as_ref() != Some(series)
        {
            return;
        }
        if pane_rt.bars.first().map(|bar| bar.time()) != Some(before_time) {
            return;
        }
        let requested_trades = pane_rt.older_requested.max(1);
        let min_tick = pane_rt
            .tick_builder
            .as_ref()
            .and_then(|builder| builder.min_tick());
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            pane_rt.older_loading = false;
            pane_rt.older_requested = 0;
        }
        if self.replay_locked_pane_index(pane) {
            return;
        }
        let trades = match result {
            Ok(trades) => trades,
            Err(error) => {
                self.note_older_history_failure(
                    pane,
                    &format!("older tick history fetch failed: {error}"),
                );
                return;
            }
        };
        let timeframe = series.timeframe();
        let units_label = trade_bar_units_label(timeframe);
        let has_more_trades = trades.len() >= requested_trades;
        // Tick older pages align to complete N-trade bars ending at the current oldest bar
        // (drop the leading `len % n` trades), matching `build_aligned_tick_bars`.
        let page: &[Trade] = if let Some(count) = timeframe.tick_count() {
            let skip = trades.len() % (count as usize).max(1);
            &trades[skip..]
        } else {
            &trades[..]
        };
        let build_result = || -> Result<Vec<ClosedBar>, String> {
            let (_, history) =
                crate::trade_bars::TradeBarBuilder::from_trades(timeframe, min_tick, page)
                    .map_err(|error| error.to_string())?;
            let mut bars = history.closed;
            // A second builder leaves its last UTC bucket in `forming`; an older page bounded by
            // `endTime = before_time - 1` can contain a complete bucket ending at `before_time`.
            // Finalize it so no bar is dropped at the page boundary.
            if let (Some(duration), Some(forming)) = (timeframe.duration_ms(), history.forming)
                && forming
                    .time()
                    .checked_add(duration)
                    .is_some_and(|end| end <= before_time)
            {
                let closed = ClosedBar::new(
                    forming.time(),
                    forming.open(),
                    forming.high(),
                    forming.low(),
                    forming.close(),
                    forming.volume(),
                )
                .map_err(|error| format!("older second history build failed: {error}"))?;
                bars.push(closed);
            }
            Ok(bars)
        };
        let aligned = match build_result() {
            Ok(bars) => bars,
            Err(error) => {
                self.note_older_history_failure(
                    pane,
                    &format!("older tick history build failed: {error}"),
                );
                return;
            }
        };
        let older_closed: Vec<ClosedBar> = aligned
            .into_iter()
            .filter(|bar| bar.time() < before_time)
            .collect();
        if older_closed.is_empty() {
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.history_exhausted = true;
                pane_rt.older_retries = 0;
                pane_rt.older_retry_after_ms = 0;
                if !trades.is_empty() {
                    pane_rt.tick_history_note = Some(format!(
                        "No older complete {units_label} bars are available from this venue."
                    ));
                }
            }
            return;
        }
        let heal = match self.live_feed.apply_older_history(pane, older_closed) {
            Ok(heal) => heal,
            Err(error) => {
                self.note_older_history_failure(
                    pane,
                    &format!("older tick history merge failed: {error}"),
                );
                return;
            }
        };
        if heal.added == 0 {
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.history_exhausted = true;
                pane_rt.older_retries = 0;
                pane_rt.older_retry_after_ms = 0;
            }
            return;
        }
        let dpi = self.data.viewport.dpi_scale;
        let settings = self.data.settings.clone();
        let Some(pane_rt) = self.data.panes.get_mut(pane) else {
            return;
        };
        let old_scale = pane_rt.chart.panes.first().map(|model| model.time_scale);
        let old_forming = pane_rt.forming;
        let mut chart = build_chart(
            &settings,
            &pane_rt.config,
            &heal.bars,
            old_forming,
            pane_rt.chart_rect,
            dpi,
        );
        let drawings = pane_rt.chart.snapshot_drawings();
        let selection = pane_rt.chart.selection;
        chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = chart.select_drawing(Some(id));
        }
        if let (Some(scale), Some(model)) = (old_scale, chart.panes.first_mut()) {
            model.time_scale = scale;
        }
        chart.refresh_scales();
        pane_rt.chart = chart;
        pane_rt.bars = heal.bars;
        pane_rt.tick_history_start_ms = pane_rt.bars.first().map(ClosedBar::time);
        pane_rt.tick_history_note = Some(format!(
            "{} history paged back with {units_label} bars ({} older bars loaded).",
            trade_bar_kind(pane_rt.config.timeframe),
            heal.added
        ));
        pane_rt.invalidate_study_bars();
        pane_rt.series_revision = pane_rt.series_revision.saturating_add(1);
        pane_rt.study_job_id = 0;
        for study in &mut pane_rt.studies {
            study.mark_calculating();
        }
        if !has_more_trades {
            pane_rt.history_exhausted = true;
        }
        pane_rt.older_retries = 0;
        pane_rt.older_retry_after_ms = 0;
        if pane_rt
            .feed_error
            .as_deref()
            .is_some_and(|error| error.starts_with("older tick history fetch failed"))
        {
            pane_rt.feed_error = None;
        }
        if heal.conflicts > 0 {
            pane_rt.feed_error = Some(format!(
                "older history conflicted with {} existing bar(s); kept existing bars",
                heal.conflicts
            ));
        }
        self.rebuild_pane_study_plots(pane);
        self.submit_studies(pane);
        self.cache_pane_history(pane, true);
    }

    /// Stores the pane's closed history in the live history cache (memory on this thread,
    /// disk on the cache writer thread). `force` bypasses the per-series save throttle.
    pub(super) fn cache_pane_history(&mut self, pane: usize, force: bool) {
        let Some(pane_rt) = self.data.panes.get(pane) else {
            return;
        };
        if pane_rt.config.is_dataset()
            || pane_rt.config.venue.eq_ignore_ascii_case(DEMO_VENUE)
            || pane_rt
                .config
                .venue
                .eq_ignore_ascii_case(crate::state::DATASET_VENUE)
            || pane_rt.bars.is_empty()
        {
            return;
        }
        let Some(key) = pane_rt.config.series_key() else {
            return;
        };
        let now = self.data.now_ms;
        // The app clock is 0 until the first tick publishes it (a restored live pane can
        // refresh during `App::open`); `HistoryCache::store` also ignores non-positive clocks.
        if now <= 0 {
            return;
        }
        self.history_cache.store(&key, &pane_rt.bars, now, force);
    }

    /// Applies one coalesced batch of live WebSocket updates to `pane`.
    ///
    /// Forming updates and closed bars are validated sequentially in arrival order through
    /// the live feed's `SeriesStore`; the pane history and chart series are then updated once:
    /// closed bars are appended in place (no history clone and no `SeriesData` rebuild), the
    /// latest forming bar is committed once, auto price scales refresh once and studies are
    /// marked/submitted at most once for the batch. `receipts` carries `(received_at,
    /// updates)` for every message coalesced into the batch (receipt -> apply latency
    /// samples). While replaying, updates only go to the replay buffer.
    fn on_live_updates(
        &mut self,
        pane: usize,
        updates: Vec<BarUpdate>,
        receipts: &[(std::time::Instant, usize)],
    ) {
        let now = self.data.now_ms;
        if self.replay.is_active() && self.replay.pane() == pane {
            let mut latest: Option<i64> = None;
            for update in updates {
                let time = match &update {
                    BarUpdate::Forming(_, bar) => bar.time(),
                    BarUpdate::Closed(_, bar) => bar.time(),
                };
                latest = Some(latest.map_or(time, |current| current.max(time)));
                self.replay.buffer_update(update);
            }
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.feed_last_message_ms = Some(now);
                if matches!(
                    pane_rt.feed_state,
                    PaneFeedState::Live | PaneFeedState::Delayed | PaneFeedState::Stale
                ) {
                    pane_rt.feed_state = live_state_for_bar(
                        &self.live_options,
                        pane_rt.config.timeframe,
                        latest,
                        now,
                    );
                }
            }
            self.refresh_status_if_pane(pane);
            return;
        }
        if updates.is_empty() {
            return;
        }
        let Some((timeframe, series_key)) = self
            .data
            .panes
            .get(pane)
            .map(|pane_rt| (pane_rt.config.timeframe, pane_rt.config.series_key()))
        else {
            return;
        };
        let update_count = updates.len();
        let batch = self.live_feed.apply_batch(pane, &updates);
        self.live_stats.batches = self.live_stats.batches.saturating_add(1);
        self.live_stats.updates = self.live_stats.updates.saturating_add(update_count as u64);
        let rejected = !batch.rejected.is_empty();
        if let Some(reason) = batch.rejected.last()
            && let Some(pane_rt) = self.data.panes.get_mut(pane)
        {
            pane_rt.feed_error = Some(format!("ignored update: {reason}"));
        }
        if batch.has_series && batch.changed {
            self.commit_live_batch(pane, &batch, now, timeframe);
            if let Some(key) = &series_key {
                for bar in &batch.closed {
                    self.evaluate_alerts_closed(key, bar);
                }
            }
            if !batch.closed.is_empty() {
                // Refresh the cache for instant revisits (disk write throttled per series).
                self.cache_pane_history(pane, false);
                self.mark_dirty();
            }
            let applied_at = std::time::Instant::now();
            let latest_price = self.data.panes.get(pane).and_then(|pane_rt| {
                pane_rt
                    .forming
                    .map(|bar| bar.close())
                    .or_else(|| pane_rt.bars.last().map(|bar| bar.close()))
            });
            for (received_at, count) in receipts {
                self.live_latency_samples.push(LiveLatencySample {
                    pane,
                    received_at: *received_at,
                    applied_at,
                    updates: *count,
                    closed_bars: batch.closed.len(),
                    latest_price,
                });
            }
            if self.live_latency_samples.len() > MAX_LIVE_LATENCY_SAMPLES {
                let overflow = self.live_latency_samples.len() - MAX_LIVE_LATENCY_SAMPLES;
                self.live_latency_samples.drain(0..overflow);
            }
            self.refresh_status_if_pane(pane);
        } else if rejected {
            self.refresh_status_if_pane(pane);
        }
    }

    /// Commits one validated coalesced live batch to `pane`.
    ///
    /// Closed bars are appended in place to the pane history and chart series, the latest
    /// forming bar is committed once, auto price scales refresh once and studies are marked
    /// calculating and submitted at most once (only when closed bars arrived). The UI thread
    /// never clones the closed history here.
    fn commit_live_batch(
        &mut self,
        pane: usize,
        batch: &LiveBatch,
        now: i64,
        timeframe: Timeframe,
    ) {
        let closed_count = batch.closed.len();
        let mut latest_time: Option<i64> = batch.last_closed_time();
        if let Some(forming) = batch.forming {
            latest_time =
                Some(latest_time.map_or(forming.time(), |current| current.max(forming.time())));
        }
        let mut quote_update: Option<(String, Quote)> = None;
        let mut forming_committed = false;
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            let previous_forming = pane_rt.forming;
            if batch.evicted_closed > 0 && !pane_rt.bars.is_empty() {
                let drain = batch.evicted_closed.min(pane_rt.bars.len());
                pane_rt.bars.drain(0..drain);
            }
            if closed_count > 0 {
                pane_rt.bars.extend_from_slice(&batch.closed);
                pane_rt.series_revision =
                    pane_rt.series_revision.saturating_add(closed_count as u64);
            }
            pane_rt.forming = batch.forming;
            forming_committed = batch.forming_updated || batch.forming != previous_forming;
            pane_rt.feed_last_message_ms = Some(now);
            pane_rt.feed_state =
                live_state_for_bar(&self.live_options, timeframe, latest_time, now);
            // Chart series: append the closed bars and commit the forming bar in place, then
            // refresh auto price scales once for the whole batch (no history clone and no
            // SeriesData rebuild).
            if batch.evicted_closed > 0
                && let Some(model) = pane_rt.chart.panes.first_mut()
                && !model.series.bars.is_empty()
            {
                let drain = batch.evicted_closed.min(model.series.bars.len());
                model.series.bars.drain(0..drain);
            }
            let added = pane_rt
                .chart
                .append_live_bars(0, &batch.closed, batch.forming);
            debug_assert_eq!(added, closed_count, "validated closed bars append in order");
            if closed_count > 0 {
                pane_rt.study_job_id = 0;
                for study in &mut pane_rt.studies {
                    study.mark_calculating();
                }
            }
            if let Some(quote) = quote_from_bars(&pane_rt.bars) {
                quote_update = Some((pane_rt.config.symbol.clone(), quote));
            }
        }
        self.live_stats.chart_commits = self.live_stats.chart_commits.saturating_add(1);
        self.live_stats.closed_bars = self
            .live_stats
            .closed_bars
            .saturating_add(closed_count as u64);
        if forming_committed {
            self.live_stats.forming_commits = self.live_stats.forming_commits.saturating_add(1);
        }
        if let Some((symbol, quote)) = quote_update {
            self.data.quotes.insert(symbol, quote);
        }
        if closed_count > 0 {
            self.rebuild_pane_study_plots(pane);
            self.submit_studies(pane);
        }
    }

    /// Applies a merged gap-heal history to `pane`: replaces the closed history and forming
    /// bar, extends the chart series in place when the merged history keeps the existing
    /// history as a prefix (otherwise copies the merged history into the existing series
    /// buffer), refreshes scales once, invalidates the study worker mirror (history changed)
    /// and submits studies once.
    fn apply_gap_heal_to_pane(
        &mut self,
        pane: usize,
        bars: Vec<ClosedBar>,
        forming: Option<FormingBar>,
        newly_closed: &[ClosedBar],
    ) {
        let mut quote_update: Option<(String, Quote)> = None;
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            pane_rt.bars = bars;
            pane_rt.forming = forming;
            if let Some(model) = pane_rt.chart.panes.first_mut() {
                if pane_rt.bars.starts_with(&model.series.bars) {
                    let old_len = model.series.bars.len();
                    model.series.extend_closed(&pane_rt.bars[old_len..]);
                    model.series.set_forming(forming);
                } else {
                    model.series.replace_bars(pane_rt.bars.clone());
                    model.series.set_forming(forming);
                    pane_rt.chart.invalidate_display_cache();
                }
            }
            pane_rt.chart.refresh_scales();
            pane_rt.series_revision = pane_rt
                .series_revision
                .saturating_add(newly_closed.len().max(1) as u64);
            pane_rt.study_job_id = 0;
            pane_rt.invalidate_study_bars();
            for study in &mut pane_rt.studies {
                study.mark_calculating();
            }
            if let Some(quote) = quote_from_bars(&pane_rt.bars) {
                quote_update = Some((pane_rt.config.symbol.clone(), quote));
            }
        }
        if let Some((symbol, quote)) = quote_update {
            self.data.quotes.insert(symbol, quote);
        }
        self.rebuild_pane_study_plots(pane);
        self.submit_studies(pane);
    }

    /// Merges a gap-heal REST refetch into the pane's live series on the UI thread (closed
    /// bars closed while the socket was down are inserted, existing bars are kept).
    fn on_gap_history(&mut self, pane: usize, updates: Vec<BarUpdate>) {
        if self.replay_locked_pane_index(pane) {
            return;
        }
        let series_key = self
            .data
            .panes
            .get(pane)
            .and_then(|pane_rt| pane_rt.config.series_key());
        let heal = self.live_feed.apply_gap_history(pane, updates);
        if heal.conflicts > 0
            && let Some(pane_rt) = self.data.panes.get_mut(pane)
        {
            pane_rt.feed_error = Some(format!(
                "history refetch conflicted with {} existing closed bar(s); kept existing bars",
                heal.conflicts
            ));
        }
        if heal.changed {
            self.apply_gap_heal_to_pane(pane, heal.bars, heal.forming, &heal.newly_closed);
            if let Some(key) = &series_key {
                for bar in &heal.newly_closed {
                    self.evaluate_alerts_closed(key, bar);
                }
            }
            self.cache_pane_history(pane, true);
            self.mark_dirty();
        }
    }

    /// Handles a scroll-left older-history page result for a live pane.
    fn on_older_history(
        &mut self,
        pane: usize,
        job_id: u64,
        series: &SeriesKey,
        before_time: i64,
        result: Result<Vec<BarUpdate>, String>,
    ) {
        let Some(pane_rt) = self.data.panes.get(pane) else {
            return;
        };
        if pane_rt.request_id != job_id
            || !pane_rt.is_loaded()
            || pane_rt.config.series_key().as_ref() != Some(series)
        {
            return;
        }
        if pane_rt.bars.first().map(|bar| bar.time()) != Some(before_time) {
            // The oldest bar changed while the page was in flight; drop the stale page.
            return;
        }
        let requested = pane_rt.older_requested.max(1);
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            pane_rt.older_loading = false;
            pane_rt.older_requested = 0;
        }
        if self.replay_locked_pane_index(pane) {
            return;
        }
        let updates = match result {
            Ok(updates) => updates,
            Err(error) => {
                self.note_older_history_failure(
                    pane,
                    &format!("older history fetch failed: {error}"),
                );
                return;
            }
        };
        let older_closed: Vec<ClosedBar> = updates
            .into_iter()
            .filter_map(|update| match update {
                BarUpdate::Closed(key, bar) if &key == series && bar.time() < before_time => {
                    Some(bar)
                }
                _ => None,
            })
            .collect();
        if older_closed.is_empty() {
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.history_exhausted = true;
                pane_rt.older_retries = 0;
                pane_rt.older_retry_after_ms = 0;
            }
            return;
        }
        let heal = match self.live_feed.apply_older_history(pane, older_closed) {
            Ok(heal) => heal,
            Err(error) => {
                self.note_older_history_failure(
                    pane,
                    &format!("older history merge failed: {error}"),
                );
                return;
            }
        };
        if heal.added == 0 {
            if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                pane_rt.history_exhausted = true;
                pane_rt.older_retries = 0;
                pane_rt.older_retry_after_ms = 0;
            }
            return;
        }
        let dpi = self.data.viewport.dpi_scale;
        let settings = self.data.settings.clone();
        let Some(pane_rt) = self.data.panes.get_mut(pane) else {
            return;
        };
        let old_scale = pane_rt.chart.panes.first().map(|model| model.time_scale);
        let old_forming = pane_rt.forming;
        let mut chart = build_chart(
            &settings,
            &pane_rt.config,
            &heal.bars,
            old_forming,
            pane_rt.chart_rect,
            dpi,
        );
        let drawings = pane_rt.chart.snapshot_drawings();
        let selection = pane_rt.chart.selection;
        chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = chart.select_drawing(Some(id));
        }
        // Prepending older bars shifts every existing bar index by `heal.added` while the newest
        // index grows by the same amount, so copying bar_width and right_offset preserves the
        // visible bar window and right edge exactly.
        if let (Some(scale), Some(model)) = (old_scale, chart.panes.first_mut()) {
            model.time_scale = scale;
        }
        chart.refresh_scales();
        pane_rt.chart = chart;
        pane_rt.bars = heal.bars;
        pane_rt.invalidate_study_bars();
        pane_rt.series_revision = pane_rt.series_revision.saturating_add(1);
        pane_rt.study_job_id = 0;
        for study in &mut pane_rt.studies {
            study.mark_calculating();
        }
        if heal.added < requested {
            pane_rt.history_exhausted = true;
        }
        pane_rt.older_retries = 0;
        pane_rt.older_retry_after_ms = 0;
        if pane_rt
            .feed_error
            .as_deref()
            .is_some_and(|error| error.starts_with("older history fetch failed"))
        {
            pane_rt.feed_error = None;
        }
        if heal.conflicts > 0 {
            pane_rt.feed_error = Some(format!(
                "older history conflicted with {} existing bar(s); kept existing bars",
                heal.conflicts
            ));
        }
        self.rebuild_pane_study_plots(pane);
        self.submit_studies(pane);
        self.cache_pane_history(pane, true);
    }

    /// Records a failed older-history fetch and starts (or grows) the per-pane retry cooldown so
    /// a persistent failure does not spawn a new worker request on every frame while the chart
    /// stays at its left edge.
    fn note_older_history_failure(&mut self, pane: usize, message: &str) {
        let now = self.data.now_ms;
        if let Some(pane_rt) = self.data.panes.get_mut(pane) {
            pane_rt.older_retries = pane_rt.older_retries.saturating_add(1);
            let exponent = pane_rt.older_retries.saturating_sub(1).min(4);
            let delay = crate::live_feed::OLDER_HISTORY_RETRY_BASE_MS
                .saturating_mul(1i64 << exponent)
                .min(crate::live_feed::OLDER_HISTORY_RETRY_MAX_MS);
            pane_rt.older_retry_after_ms = now.saturating_add(delay);
            pane_rt.feed_error = Some(message.to_owned());
        }
    }

    /// Requests an older-history page when a live pane is panned or zoomed so its leftmost
    /// visible bar reaches the oldest loaded bar. Stops once the venue returns a short/empty
    /// page or no new bars.
    pub(crate) fn maybe_request_older_history(&mut self) {
        let visible = self.data.visible_panes();
        let mut plans = Vec::new();
        for pane in 0..visible {
            let Some(pane_rt) = self.data.panes.get(pane) else {
                continue;
            };
            if !pane_rt.is_loaded()
                || pane_rt.older_loading
                || pane_rt.history_exhausted
                || pane_rt.config.is_dataset()
                || pane_rt.config.venue.eq_ignore_ascii_case(DEMO_VENUE)
            {
                continue;
            }
            // Failed older-history pages back off exponentially instead of retrying every frame.
            if pane_rt.older_retries > 0 && self.data.now_ms < pane_rt.older_retry_after_ms {
                continue;
            }
            if !matches!(
                pane_rt.feed_state,
                PaneFeedState::Connecting
                    | PaneFeedState::Live
                    | PaneFeedState::Delayed
                    | PaneFeedState::Stale
                    | PaneFeedState::Reconnecting { .. }
            ) {
                continue;
            }
            if self.live_feed.active_conn(pane).is_none() {
                continue;
            }
            let Some(oldest) = pane_rt.bars.first().map(|bar| bar.time()) else {
                continue;
            };
            let Some(plot_width) = pane_rt.chart.plot_rect(0).map(|rect| rect.w) else {
                continue;
            };
            let Some(model) = pane_rt.chart.panes.first() else {
                continue;
            };
            let Some((first_visible, _)) = model
                .time_scale
                .data_range(plot_width, model.series.total_slots())
            else {
                continue;
            };
            if first_visible > 1 {
                continue;
            }
            let Some(series) = pane_rt.config.series_key() else {
                continue;
            };
            let venue = pane_rt.config.venue.clone();
            let job_id = pane_rt.request_id;
            plans.push((pane, series, venue, oldest, job_id));
        }
        for (pane, series, venue, oldest, job_id) in plans {
            let Some(adapter) = self.live_feed.adapter_for(&venue) else {
                continue;
            };
            let limit = if crate::trade_bars::uses_trade_feed(series.timeframe()) {
                let support = adapter.descriptor().trade_history();
                if !support.paginates() {
                    let note = match support {
                        ochart_adapters::TradeHistorySupport::StreamOnly => format!(
                            "Older tick bars are unavailable: {venue} streams live trades only and has no public trade history."
                        ),
                        ochart_adapters::TradeHistorySupport::Recent { max_trades } => format!(
                            "Older tick bars are unavailable: {venue} returns only the newest {max_trades} recent trades with no end-time cursor."
                        ),
                        _ => format!("Older tick bars are unavailable for {venue}."),
                    };
                    if let Some(pane_rt) = self.data.panes.get_mut(pane) {
                        pane_rt.history_exhausted = true;
                        pane_rt.tick_history_note = Some(note);
                    }
                    continue;
                }
                crate::live_feed::LIVE_OLDER_TICK_TRADES
                    .min(support.max_trades().unwrap_or(1).max(1) as usize)
                    .max(1)
            } else {
                let cap = adapter.max_history_bars(series.timeframe()).max(1);
                crate::live_feed::LIVE_OLDER_HISTORY_BARS.min(cap).max(1)
            };
            if self
                .live_feed
                .request_older_history(pane, job_id, &series, &venue, oldest, limit)
                .is_ok()
                && let Some(pane_rt) = self.data.panes.get_mut(pane)
            {
                pane_rt.older_loading = true;
                pane_rt.older_requested = limit;
            }
        }
    }

    pub(super) fn update_live_stale(&mut self) {
        let now = self.data.now_ms;
        let stale_after = self.live_options.stale_after_ms;
        let mut changed: Vec<usize> = Vec::new();
        for (index, pane) in self.data.panes.iter_mut().enumerate() {
            if matches!(
                pane.feed_state,
                PaneFeedState::Live | PaneFeedState::Delayed
            ) && let Some(last) = pane.feed_last_message_ms
                && now.saturating_sub(last) > stale_after
            {
                pane.feed_state = PaneFeedState::Stale;
                changed.push(index);
            }
        }
        for index in changed {
            self.record_feed_transition(index, PaneFeedState::Stale);
            self.refresh_status_if_pane(index);
        }
    }

    /// Records a bounded per-pane feed state transition for diagnostics and tests.
    fn record_feed_transition(&mut self, pane: usize, state: PaneFeedState) {
        self.data.feed_transitions.push((pane, state));
        if self.data.feed_transitions.len() > 256 {
            let overflow = self.data.feed_transitions.len() - 256;
            self.data.feed_transitions.drain(0..overflow);
        }
    }

    pub(super) fn rebuild_pane_study_plots(&mut self, pane: usize) {
        let catalog = &self.data.catalog;
        if let Some(pane_runtime) = self.data.panes.get_mut(pane) {
            studies::rebuild_chart_study_plots(
                &mut pane_runtime.chart,
                &pane_runtime.studies,
                catalog,
            );
        }
    }

    pub(super) fn prune_selection(&mut self) {
        let active = self.data.active_index();
        let Some(pane) = self.data.panes.get(active) else {
            self.data.selected_drawings.clear();
            return;
        };
        let existing: Vec<DrawingId> = pane.chart.drawings.iter().map(|d| d.id).collect();
        let current_selection = pane.chart.selection;
        self.data
            .selected_drawings
            .retain(|id| existing.contains(id));
        if let Some(primary) = current_selection
            && !existing.contains(&primary)
        {
            let next = self.data.selected_drawings.last().copied();
            let chart = &mut self.data.panes[active].chart;
            let _ = chart.select_drawing(next);
        }
        let selection = self.data.panes[active].chart.selection;
        if self.data.selected_drawings.is_empty()
            && let Some(primary) = selection
        {
            self.data.selected_drawings.push(primary);
        }
    }

    /// Appends one newly closed bar to pane `index` (live/replay style update), bumps the series
    /// revision by one so studies update incrementally, and never keeps stale study values.
    pub fn append_closed_bar(&mut self, index: usize, bar: ClosedBar) -> bool {
        let Some(pane) = self.data.panes.get(index) else {
            return false;
        };
        if let Some(last) = pane.bars.last()
            && bar.time() <= last.time()
        {
            return false;
        }
        if pane.bars.is_empty() || !pane.is_loaded() {
            return false;
        }
        if self.replay.is_active() && self.replay.pane() == index {
            // Live updates during replay never enter the revealed view: buffer for exit.
            if let Some(key) = pane.config.series_key() {
                self.replay.buffer_update(BarUpdate::Closed(key, bar));
                return true;
            }
            return false;
        }
        let series_key = pane.config.series_key();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return false;
        };
        pane.bars.push(bar);
        // A closed bar finalizes (replaces) a forming bar with the same or older open time.
        if pane
            .forming
            .is_some_and(|forming| forming.time() <= bar.time())
        {
            pane.forming = None;
        }
        pane.series_revision = pane.series_revision.saturating_add(1);
        // Append in place: the chart series reuses its history buffer and the study worker
        // mirror stays incremental (no full bars Vec clone and no SeriesData rebuild).
        let added = pane
            .chart
            .append_live_bars(0, std::slice::from_ref(&bar), pane.forming);
        debug_assert_eq!(added, 1, "bar is strictly newer than the last closed bar");
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(index);
        self.submit_studies(index);
        if let Some(key) = &series_key {
            self.evaluate_alerts_closed(key, &bar);
        }
        self.mark_dirty();
        true
    }

    /// Injects a provisional forming bar into pane `index` (for tests and injected feeds).
    ///
    /// The forming bar is provisional: it never enters closed history, is never written to the
    /// workspace and never triggers alerts. Returns false when the pane is not loaded, the bar
    /// is not newer than the last closed bar, or the pane is replaying (replay buffers live
    /// updates separately and applies them on exit).
    pub fn apply_forming_bar(&mut self, index: usize, bar: FormingBar) -> bool {
        let Some(pane) = self.data.panes.get(index) else {
            return false;
        };
        if !pane.is_loaded() {
            return false;
        }
        if pane
            .bars
            .last()
            .is_some_and(|last| bar.time() <= last.time())
        {
            return false;
        }
        if self.replay.is_active() && self.replay.pane() == index {
            if let Some(key) = pane.config.series_key() {
                self.replay.buffer_update(BarUpdate::Forming(key, bar));
                return true;
            }
            return false;
        }
        let forming = Some(bar);
        let Some(pane) = self.data.panes.get_mut(index) else {
            return false;
        };
        pane.forming = forming;
        // In-place provisional-bar update: O(1) in the closed-history length (no bars clone
        // and no SeriesData rebuild).
        if let Some(model) = pane.chart.panes.first_mut() {
            model.series.set_forming(forming);
        }
        pane.chart.refresh_scales();
        pane.series_revision = pane.series_revision.saturating_add(1);
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(index);
        self.submit_studies(index);
        true
    }

    pub(crate) fn submit_studies(&mut self, pane_index: usize) {
        if let Some(token) = self.study_tokens[pane_index].take() {
            token.cancel();
        }
        // While replay is active on this pane, studies only ever receive the revealed slice
        // (cursor bar closed, no forming bar, nothing to the right of the cursor).
        let replay_revealed = if self.replay.is_active() && self.replay.pane() == pane_index {
            Some(self.replay.revealed())
        } else {
            None
        };
        let prepared = {
            let Some(pane) = self.data.panes.get(pane_index) else {
                return;
            };
            if pane.studies.is_empty() || !pane.is_loaded() || pane.bars.is_empty() {
                return;
            }
            pane.config.series_key().map(|series| {
                let specs: Vec<StudySpec> = pane
                    .studies
                    .iter()
                    .map(|study| StudySpec {
                        instance_id: study.id.clone(),
                        indicator_id: study.indicator_id.clone(),
                        settings: study.settings.clone(),
                    })
                    .collect();
                let total = pane.bars.len();
                let (bars, forming, next_mirror_len) = match replay_revealed {
                    Some(revealed) => {
                        let len = revealed.min(total);
                        (
                            StudyBarsUpdate::Snapshot(Arc::new(pane.bars[..len].to_vec())),
                            None,
                            len,
                        )
                    }
                    None => {
                        // Share bars with the study worker without cloning the whole history:
                        // when the worker mirror already holds this series' history, send only
                        // the bars appended since (usually zero or one bar).
                        let mirror =
                            pane.study_worker_bars
                                .as_ref()
                                .filter(|(mirror_series, len)| {
                                    *mirror_series == series && *len <= total
                                });
                        match mirror {
                            Some((_, base_len)) => {
                                let base_len = *base_len;
                                let anchor = base_len
                                    .checked_sub(1)
                                    .and_then(|index| pane.bars.get(index))
                                    .map(ClosedBar::time);
                                (
                                    StudyBarsUpdate::Append {
                                        base_len,
                                        anchor,
                                        appended: pane.bars[base_len..].to_vec(),
                                    },
                                    pane.forming,
                                    total,
                                )
                            }
                            None => (
                                StudyBarsUpdate::Snapshot(Arc::new(pane.bars.clone())),
                                pane.forming,
                                total,
                            ),
                        }
                    }
                };
                (
                    series,
                    pane.series_revision,
                    bars,
                    forming,
                    next_mirror_len,
                    specs,
                )
            })
        };
        let Some((series, revision, bars, forming, next_mirror_len, specs)) = prepared else {
            return;
        };
        let job_id = self.data.study_job_counter;
        self.data.study_job_counter = self.data.study_job_counter.wrapping_add(1).max(1);
        self.study_mgr.set_latest(pane_index, job_id);
        self.data.panes[pane_index].study_job_id = job_id;
        let mode = if self.data.settings.study_swarm_enabled {
            StudyExecMode::Swarm {
                workers: self.data.settings.swarm_workers as usize,
                budget_units: self.data.settings.swarm_budget_units,
            }
        } else {
            StudyExecMode::Runtime
        };
        let cancel = CancelToken::new();
        let request = StudyRequestMsg::Compute {
            job_id,
            pane: pane_index,
            series: series.clone(),
            revision,
            bars,
            forming,
            mode,
            specs,
            cancel: cancel.clone(),
        };
        self.study_tokens[pane_index] = Some(cancel);
        if self.study_mgr.request_compute(request) {
            // The worker syncs its closed-bar mirror from every queued request in channel
            // order (even superseded ones), so record the length the mirror will hold once
            // this request is processed.
            if let Some(pane) = self.data.panes.get_mut(pane_index) {
                pane.study_worker_bars = Some((series, next_mirror_len));
            }
            self.live_stats.study_submits = self.live_stats.study_submits.saturating_add(1);
        } else {
            if let Some(pane) = self.data.panes.get_mut(pane_index) {
                pane.study_worker_bars = None;
            }
            for study in &mut self.data.panes[pane_index].studies {
                study.status =
                    studies::StudyStatus::Error(String::from("study worker is not running"));
                study.plots.clear();
            }
        }
    }

    pub(crate) fn reset_pane_runtime(&mut self, index: usize) {
        // Callers must refuse or end replay for `index` before resetting it; the replayed pane's
        // full series lives in `pane.bars` and must stay intact until `exit_replay` restores it.
        debug_assert!(
            !self.replay_locked_pane_index(index),
            "reset_pane_runtime called on the pane being replayed"
        );
        self.clear_live_buffers(index);
        let dpi = self.viewport_dpi();
        let theme_kind = self.data.settings.theme.chart_kind();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        let drawings = pane.chart.snapshot_drawings();
        let selection = pane.chart.selection;
        pane.request_id = 0;
        pane.load = PaneLoadState::Loading;
        pane.bars.clear();
        pane.forming = None;
        pane.clear_tick_state();
        pane.invalidate_study_bars();
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme_kind, dpi, true));
        pane.chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = pane.chart.select_drawing(Some(id));
        }
        pane.feed_state =
            if pane.config.is_dataset() || pane.config.venue.eq_ignore_ascii_case(DEMO_VENUE) {
                PaneFeedState::Demo
            } else {
                PaneFeedState::Connecting
            };
        pane.feed_last_message_ms = None;
        pane.feed_error = None;
        pane.older_loading = false;
        pane.older_requested = 0;
        pane.history_exhausted = false;
        pane.older_retries = 0;
        pane.older_retry_after_ms = 0;
    }

    pub(super) fn on_history_done(
        &mut self,
        job_id: u64,
        pane_index: usize,
        series: SeriesKey,
        bars: Vec<ClosedBar>,
        forming: Option<FormingBar>,
    ) {
        // Defense in depth: a late history result must never replace a replaying pane's chart.
        if self.replay_locked_pane_index(pane_index) {
            return;
        }
        let dpi = self.data.viewport.dpi_scale;
        let matches = self.data.panes.get(pane_index).is_some_and(|pane| {
            pane.request_id == job_id && pane.config.series_key().as_ref() == Some(&series)
        });
        if !matches {
            return;
        }
        if bars.is_empty() {
            if let Some(pane) = self.data.panes.get_mut(pane_index) {
                pane.bars.clear();
                pane.forming = None;
                pane.invalidate_study_bars();
                pane.load = PaneLoadState::Empty(format!(
                    "No demo bars were generated for {} {}.",
                    pane.config.symbol,
                    pane.config.timeframe.code()
                ));
                for study in &mut pane.studies {
                    study.mark_calculating();
                }
                self.rebuild_pane_study_plots(pane_index);
            }
            return;
        }
        if let Some(quote) = quote_from_bars(&bars) {
            // Dataset panes do not overwrite demo watchlist quotes.
            if self.data.panes[pane_index].config.dataset.is_none() {
                self.data.quotes.insert(series.symbol().to_owned(), quote);
            }
        }
        let last_closed = bars.last().copied();
        let settings = self.data.settings.clone();
        let Some(pane) = self.data.panes.get_mut(pane_index) else {
            return;
        };
        let mut chart = build_chart(
            &settings,
            &pane.config,
            &bars,
            forming,
            pane.chart_rect,
            dpi,
        );
        let drawings = pane.chart.snapshot_drawings();
        let selection = pane.chart.selection;
        chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = chart.select_drawing(Some(id));
        }
        pane.bars = bars;
        pane.forming = forming;
        pane.load = PaneLoadState::Loaded;
        pane.chart = chart;
        pane.invalidate_study_bars();
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        pane.feed_state = PaneFeedState::Demo;
        pane.feed_error = None;
        pane.feed_last_message_ms = None;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(pane_index);
        self.prune_selection();
        self.submit_studies(pane_index);
        if let Some(last) = &last_closed {
            self.reconcile_alert_baselines(&series, last);
        }
        self.refresh_status_if_pane(pane_index);
    }

    pub(super) fn on_dataset_loaded(
        &mut self,
        job_id: u64,
        pane_index: usize,
        dataset: String,
        result: Result<Vec<ClosedBar>, String>,
    ) {
        if self.replay_locked_pane_index(pane_index) {
            return;
        }
        let matches = self.data.panes.get(pane_index).is_some_and(|pane| {
            pane.request_id == job_id && pane.config.dataset.as_deref() == Some(dataset.as_str())
        });
        if !matches {
            return;
        }
        match result {
            Ok(bars) if !bars.is_empty() => {
                let dpi = self.data.viewport.dpi_scale;
                let settings = self.data.settings.clone();
                let Some(pane) = self.data.panes.get_mut(pane_index) else {
                    return;
                };
                let mut chart =
                    build_chart(&settings, &pane.config, &bars, None, pane.chart_rect, dpi);
                let drawings = pane.chart.snapshot_drawings();
                let selection = pane.chart.selection;
                chart.restore_drawings(drawings);
                if let Some(id) = selection {
                    let _ = chart.select_drawing(Some(id));
                }
                pane.bars = bars;
                pane.forming = None;
                pane.load = PaneLoadState::Loaded;
                pane.chart = chart;
                pane.invalidate_study_bars();
                pane.series_revision = pane.series_revision.saturating_add(1);
                pane.study_job_id = 0;
                for study in &mut pane.studies {
                    study.mark_calculating();
                }
                pane.feed_state =
                    PaneFeedState::Offline(String::from("Local dataset (cached, not live)"));
                pane.feed_error = None;
                pane.feed_last_message_ms = None;
                self.rebuild_pane_study_plots(pane_index);
                // A local dataset is cached data, never live: show OFFLINE explicitly.
                self.data.feed_state = FeedState::Offline;
                self.prune_selection();
                self.submit_studies(pane_index);
            }
            Ok(_) => {
                if let Some(pane) = self.data.panes.get_mut(pane_index) {
                    pane.load = PaneLoadState::Empty(format!(
                        "Dataset '{dataset}' contains no closed bars."
                    ));
                }
            }
            Err(error) => {
                if let Some(pane) = self.data.panes.get_mut(pane_index) {
                    pane.load = PaneLoadState::Error(format!("Dataset load failed: {error}"));
                }
            }
        }
    }

    pub(super) fn on_import_done(&mut self, job_id: u64, summary: ImportSummary) {
        // Always keep the latest report, even when the dialog was closed or the import was
        // cancelled while the worker was finishing (the dataset may already be on disk).
        self.data.last_import = Some(summary.clone());
        let success_toast = summary.ok;
        if self.data.dialog == Some(Dialog::Import) {
            let phase = self.data.import.phase.clone();
            if phase == (ImportPhase::Running { job_id }) || phase == ImportPhase::Configure {
                self.data.import.phase = ImportPhase::Done(summary.clone());
                self.data.import_cancel = None;
                if success_toast {
                    self.push_toast(
                        ochart_ui::StatusKind::Success,
                        "Import complete",
                        format!("{} bars saved to dataset {}", summary.bars, summary.dataset),
                        None,
                    );
                } else {
                    let message = summary
                        .error
                        .clone()
                        .unwrap_or_else(|| String::from("Import failed"));
                    self.push_error_toast("Import failed", message);
                }
                return;
            }
        }
        if success_toast {
            self.push_toast(
                ochart_ui::StatusKind::Success,
                "Import complete",
                format!(
                    "{} bars saved to dataset {} (report kept in the last import summary).",
                    summary.bars, summary.dataset
                ),
                None,
            );
        } else if let Some(message) = summary.error.clone() {
            self.push_error_toast("Import failed", message);
        }
    }

    pub(super) fn request_pane_history(&mut self, index: usize) {
        if self.block_replay_pane_reset(index, "Reloading the pane") {
            return;
        }
        // A new pane request invalidates buffered socket messages of the previous connection.
        self.clear_live_buffers(index);
        let dpi = self.data.viewport.dpi_scale;
        let job_id = self.data.request_counter;
        self.data.request_counter = self.data.request_counter.wrapping_add(1);
        let demo_bars_count = self.data.demo_bars;
        let end_time_ms = self.data.end_time_ms;
        let theme = self.data.settings.theme.chart_kind();
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        let drawings = pane.chart.snapshot_drawings();
        let selection = pane.chart.selection;
        pane.request_id = job_id;
        pane.bars.clear();
        pane.forming = None;
        pane.clear_tick_state();
        pane.invalidate_study_bars();
        pane.load = PaneLoadState::Loading;
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme, dpi, true));
        pane.chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = pane.chart.select_drawing(Some(id));
        }
        let Some(series) = pane.config.series_key() else {
            pane.load = PaneLoadState::Error(String::from("Invalid series identifier"));
            return;
        };
        let dataset = pane.config.dataset.clone();
        let venue = pane.config.venue.clone();
        pane.feed_state = if dataset.is_some() || venue.eq_ignore_ascii_case(DEMO_VENUE) {
            PaneFeedState::Demo
        } else {
            PaneFeedState::Connecting
        };
        pane.feed_error = None;
        pane.feed_last_message_ms = None;
        pane.older_loading = false;
        pane.older_requested = 0;
        pane.history_exhausted = false;
        pane.older_retries = 0;
        pane.older_retry_after_ms = 0;
        if crate::trade_bars::uses_trade_feed(series.timeframe())
            && (dataset.is_some()
                || venue.eq_ignore_ascii_case(DEMO_VENUE)
                || venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE))
        {
            let message = String::from(
                "Tick bars need a live venue trade feed; choose a live venue pane or a time timeframe.",
            );
            if let Some(pane) = self.data.panes.get_mut(index) {
                pane.load = PaneLoadState::Error(message.clone());
                pane.feed_state = PaneFeedState::Error(message.clone());
                pane.feed_error = Some(message);
            }
            self.rebuild_pane_study_plots(index);
            self.refresh_status_if_pane(index);
            return;
        }
        let mut live_error: Option<String> = None;
        let sent = if let Some(dataset) = dataset.clone() {
            self.feed
                .request_dataset(job_id, index, dataset, self.data.dirs.datasets_dir.clone())
        } else if venue.eq_ignore_ascii_case(DEMO_VENUE) {
            self.feed
                .request_history(job_id, index, series, demo_bars_count, end_time_ms)
        } else if crate::trade_bars::uses_trade_feed(series.timeframe()) {
            let validation = self
                .adapter_provider
                .adapter(&venue)
                .ok_or_else(|| format!("Venue {venue} adapter is not available."))
                .and_then(|adapter| {
                    adapter
                        .validate_series(&series)
                        .map(|_| adapter)
                        .map_err(|error| error.message().to_owned())
                });
            match validation {
                Ok(adapter) => {
                    let stream_only = !adapter.descriptor().trade_history().supports_history();
                    if let Some(pane_rt) = self.data.panes.get_mut(index) {
                        pane_rt.tick_stream_only = stream_only;
                        pane_rt.tick_history_note = Some(if stream_only {
                            format!(
                                "{venue} streams live trades only: no public trade history. Tick bars start from the first live trade."
                            )
                        } else {
                            format!("Loading recent {venue} trades for tick bars...")
                        });
                    }
                    match self.live_feed.request_history(
                        index,
                        job_id,
                        series.clone(),
                        &venue,
                        crate::live_feed::LIVE_INITIAL_HISTORY_BARS,
                    ) {
                        Ok(_) => {
                            if let Some(cached) = self.history_cache.get(&series, self.data.now_ms)
                            {
                                self.paint_cached_history(index, cached, job_id);
                                if let Some(pane_rt) = self.data.panes.get_mut(index) {
                                    pane_rt.tick_history_start_ms =
                                        pane_rt.bars.first().map(ClosedBar::time);
                                    pane_rt.tick_history_note = Some(String::from(
                                        "Showing cached tick bars while reconnecting...",
                                    ));
                                }
                            }
                            true
                        }
                        Err(error) => {
                            live_error = Some(error);
                            false
                        }
                    }
                }
                Err(error) => {
                    live_error = Some(error);
                    false
                }
            }
        } else {
            // Live panes request only a small first batch so the first candles paint quickly;
            // older bars page in on demand when the chart is panned/zoomed to its left edge.
            // The history fetch and WebSocket start together; when a cached copy of this
            // series exists it paints in this same frame with CONNECTING until the refresh
            // applies (cached bars are never shown as LIVE).
            match self.live_feed.request_history(
                index,
                job_id,
                series.clone(),
                &venue,
                crate::live_feed::LIVE_INITIAL_HISTORY_BARS,
            ) {
                Ok(_) => {
                    if let Some(cached) = self.history_cache.get(&series, self.data.now_ms) {
                        self.paint_cached_history(index, cached, job_id);
                    }
                    true
                }
                Err(error) => {
                    live_error = Some(error);
                    false
                }
            }
        };
        if let Some(error) = live_error {
            if let Some(pane) = self.data.panes.get_mut(index) {
                pane.load = PaneLoadState::Error(error.clone());
                pane.feed_state = PaneFeedState::Error(error.clone());
                pane.feed_error = Some(error);
                pane.request_id = job_id;
            }
        } else if !sent && let Some(pane) = self.data.panes.get_mut(index) {
            pane.load = PaneLoadState::Error(String::from("Data worker is not running"));
            pane.feed_state = PaneFeedState::Error(String::from("Data worker is not running"));
        }
        self.rebuild_pane_study_plots(index);
        self.refresh_status_if_pane(index);
        self.data.pending_jobs = self.feed.pending_jobs() + self.live_feed.pending_jobs();
    }

    /// Paints cached closed history for a live pane in the same frame as the request.
    ///
    /// The pane becomes LOADED with the cached bars while the feed state stays CONNECTING (the
    /// request already set it): the background history refresh and WebSocket replace the
    /// preview with fresh data, and a failed refresh keeps these bars visible as OFFLINE.
    fn paint_cached_history(&mut self, pane_index: usize, bars: Vec<ClosedBar>, job_id: u64) {
        if self.replay_locked_pane_index(pane_index) || bars.is_empty() {
            return;
        }
        let dpi = self.data.viewport.dpi_scale;
        let settings = self.data.settings.clone();
        let Some(pane) = self.data.panes.get_mut(pane_index) else {
            return;
        };
        if pane.request_id != job_id {
            return;
        }
        let mut chart = build_chart(&settings, &pane.config, &bars, None, pane.chart_rect, dpi);
        let drawings = pane.chart.snapshot_drawings();
        let selection = pane.chart.selection;
        chart.restore_drawings(drawings);
        if let Some(id) = selection {
            let _ = chart.select_drawing(Some(id));
        }
        pane.bars = bars;
        pane.forming = None;
        pane.load = PaneLoadState::Loaded;
        pane.chart = chart;
        pane.invalidate_study_bars();
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        pane.feed_error = None;
        pane.feed_last_message_ms = None;
        pane.history_exhausted = false;
        pane.older_loading = false;
        pane.older_requested = 0;
        pane.older_retries = 0;
        pane.older_retry_after_ms = 0;
        for study in &mut pane.studies {
            study.mark_calculating();
        }
        self.rebuild_pane_study_plots(pane_index);
        self.prune_selection();
        self.submit_studies(pane_index);
        self.refresh_status_if_pane(pane_index);
    }

    pub(crate) fn sync_visible_loads(&mut self) {
        let visible = self.data.visible_panes();
        for index in 0..visible {
            if self
                .data
                .panes
                .get(index)
                .is_some_and(|pane| pane.request_id == 0)
            {
                self.request_pane_history(index);
            }
        }
    }

    pub(crate) fn request_quotes(&mut self) {
        let symbols = self.data.watchlist.clone();
        let end_time_ms = self.data.end_time_ms;
        let bars = self.data.demo_bars;
        if self.feed.request_quotes(symbols, bars, end_time_ms) {
            self.data.pending_jobs = self.feed.pending_jobs();
        }
    }

    pub(crate) fn set_pane_symbol_impl(&mut self, index: usize, symbol: &str, label: &str) {
        if self.block_replay_pane_reset(index, &format!("Changing the symbol ({label})")) {
            return;
        }
        let Some(pane) = self.data.panes.get(index) else {
            return;
        };
        let was_dataset = pane.config.dataset.is_some();
        let venue = pane.config.venue.clone();
        let live_venue = !was_dataset
            && !venue.eq_ignore_ascii_case(DEMO_VENUE)
            && !venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE);
        if pane.config.symbol == symbol && !was_dataset {
            if live_venue {
                // Re-selecting the same symbol on an offline/error live pane retries the feed.
                let _ = self.retry_pane_feed(index);
            }
            return;
        }
        if live_venue {
            let canonical_ok = self
                .adapter_provider
                .adapter(&venue)
                .and_then(|adapter| adapter.canonical_symbol(symbol))
                .is_some_and(|canonical| canonical.symbol() == symbol);
            if !canonical_ok {
                return;
            }
        } else if !DEMO_SYMBOLS.contains(&symbol) {
            return;
        }
        let target_venue = if venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE) {
            String::from(DEMO_VENUE)
        } else {
            venue.clone()
        };
        let target_supports_trades = self
            .adapter_provider
            .adapter(&target_venue)
            .is_some_and(|adapter| adapter.descriptor().supports_trades());
        let before = self.capture_edit();
        self.stash_pane_drawings(index);
        self.live_feed.cancel_pane(index);
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        pane.config.symbol = symbol.to_owned();
        pane.config.dataset = None;
        if pane.config.venue == crate::state::DATASET_VENUE {
            pane.config.venue = String::from(DEMO_VENUE);
        }
        if crate::trade_bars::uses_trade_feed(pane.config.timeframe) && !target_supports_trades {
            pane.config.timeframe = Timeframe::M1;
        }
        self.reset_pane_runtime(index);
        self.load_pane_series_drawings(index);
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        } else {
            self.refresh_status_if_pane(index);
        }
        self.record_edit(label, before);
    }

    pub(crate) fn set_pane_timeframe_impl(
        &mut self,
        index: usize,
        timeframe: Timeframe,
        label: &str,
    ) {
        if self.block_replay_pane_reset(index, &format!("Changing the timeframe ({label})")) {
            return;
        }
        let Some(pane) = self.data.panes.get(index) else {
            return;
        };
        let venue = pane.config.venue.clone();
        let live_venue = !pane.config.is_dataset() && !venue.eq_ignore_ascii_case(DEMO_VENUE);
        if pane.config.timeframe == timeframe {
            if live_venue {
                // Re-selecting the same timeframe on an offline/error live pane retries the feed.
                let _ = self.retry_pane_feed(index);
            }
            return;
        }
        if live_venue {
            // Live venues only support the intervals declared by their adapter descriptor.
            let supported = pane
                .config
                .series_key_for_timeframe(timeframe)
                .is_some_and(|key| {
                    self.adapter_provider
                        .adapter(&venue)
                        .is_some_and(|adapter| adapter.validate_series(&key).is_ok())
                });
            if !supported {
                let message = if crate::trade_bars::uses_trade_feed(timeframe) {
                    let supports_trades = self
                        .adapter_provider
                        .adapter(&venue)
                        .is_some_and(|adapter| adapter.descriptor().supports_trades());
                    if supports_trades {
                        let note = self
                            .adapter_provider
                            .adapter(&venue)
                            .map(|adapter| adapter.descriptor().trade_history_note().to_owned())
                            .unwrap_or_default();
                        format!(
                            "{venue} {} cannot build {} {} bars; {note}",
                            pane.config.symbol,
                            timeframe.display_code(),
                            trade_bar_kind(timeframe).to_lowercase()
                        )
                    } else {
                        format!(
                            "{} bars need a live venue trade feed; {venue} does not publish one.",
                            trade_bar_kind(timeframe)
                        )
                    }
                } else {
                    format!(
                        "{venue} {} does not offer {} live data.",
                        pane.config.symbol,
                        timeframe.code()
                    )
                };
                let _ = self.push_toast(
                    ochart_ui::StatusKind::Warning,
                    "Timeframe not supported",
                    message,
                    None,
                );
                return;
            }
        } else if crate::trade_bars::uses_trade_feed(timeframe) {
            let _ = self.push_toast(
                ochart_ui::StatusKind::Warning,
                if timeframe.is_tick() {
                    "Tick bars need a live venue trade feed"
                } else {
                    "Trade bars need a live venue trade feed"
                },
                format!(
                    "{} is not a live venue source; second, tick and range timeframes need a venue with a trade feed.",
                    pane.config.source_label()
                ),
                None,
            );
            return;
        }
        let before = self.capture_edit();
        self.live_feed.cancel_pane(index);
        let Some(pane) = self.data.panes.get_mut(index) else {
            return;
        };
        pane.config.timeframe = timeframe;
        self.reset_pane_runtime(index);
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        } else {
            self.refresh_status_if_pane(index);
        }
        self.record_edit(label, before);
    }

    /// Sets the symbol of the active pane and starts loading its demo history.
    pub fn set_active_pane_symbol(&mut self, symbol: &str) -> bool {
        if !DEMO_SYMBOLS.contains(&symbol) {
            return false;
        }
        let index = self.data.active_index();
        if self.block_replay_pane_reset(index, "Changing the symbol") {
            return false;
        }
        let venue = self.data.panes[index].config.venue.clone();
        if self.data.panes[index].config.dataset.is_some()
            || !venue.eq_ignore_ascii_case(DEMO_VENUE)
        {
            // Picking a demo symbol switches the pane back to the demo feed.
            let before = self.capture_edit();
            self.stash_pane_drawings(index);
            self.live_feed.cancel_pane(index);
            if let Some(pane) = self.data.panes.get_mut(index) {
                pane.config.venue = String::from(DEMO_VENUE);
                pane.config.dataset = None;
                pane.config.symbol = symbol.to_owned();
                if crate::trade_bars::uses_trade_feed(pane.config.timeframe) {
                    pane.config.timeframe = Timeframe::M1;
                }
            }
            self.reset_pane_runtime(index);
            self.load_pane_series_drawings(index);
            if index < self.data.visible_panes() {
                self.request_pane_history(index);
            }
            self.refresh_status_if_pane(index);
            self.record_edit("Change symbol", before);
            return true;
        }
        self.set_pane_symbol_impl(index, symbol, "Change symbol");
        true
    }

    /// Sets the timeframe of the active pane and starts loading its demo history.
    pub fn set_active_pane_timeframe(&mut self, timeframe: Timeframe) -> bool {
        let index = self.data.active_index();
        if self.block_replay_pane_reset(index, "Changing the timeframe") {
            return false;
        }
        self.set_pane_timeframe_impl(index, timeframe, "Change timeframe");
        true
    }
}

impl App {
    /// Retries a live venue pane whose history fetch failed or whose adapter/endpoint is
    /// unavailable (`OFFLINE`/`ERROR`).
    ///
    /// Cancels any prior feed work, resets the pane runtime, starts a fresh history fetch and
    /// moves the pane to `CONNECTING` until the new WebSocket handshake succeeds. Returns false
    /// for demo/dataset panes, panes that are not `OFFLINE`/`ERROR`, or while the pane is
    /// replaying.
    pub fn retry_pane_feed(&mut self, index: usize) -> bool {
        if self.block_replay_pane_reset(index, "Retrying the feed") {
            return false;
        }
        let Some(pane) = self.data.panes.get(index) else {
            return false;
        };
        if pane.config.is_dataset() || pane.config.venue.eq_ignore_ascii_case(DEMO_VENUE) {
            return false;
        }
        if !matches!(
            pane.feed_state,
            PaneFeedState::Offline(_) | PaneFeedState::Error(_)
        ) {
            return false;
        }
        self.live_feed.cancel_pane(index);
        self.reset_pane_runtime(index);
        self.request_pane_history(index);
        true
    }

    /// Switches the active pane to `venue` (`DEMO` or a wave-1 venue code). Refused with a
    /// notice while the active pane is replaying. Returns true when the pane shows `venue`
    /// afterwards.
    pub fn set_pane_venue(&mut self, venue: &str) -> bool {
        let index = self.data.active_index();
        if self.block_replay_pane_reset(index, "Changing the venue") {
            return false;
        }
        self.set_pane_venue_impl(index, venue, "Change venue");
        self.data.panes[index]
            .config
            .venue
            .eq_ignore_ascii_case(venue.trim())
    }

    /// Switches the active pane to `symbol` on its current venue. Refused with a notice while
    /// the active pane is replaying. Returns true when the pane shows `symbol` afterwards.
    pub fn set_pane_symbol(&mut self, symbol: &str) -> bool {
        let index = self.data.active_index();
        if self.block_replay_pane_reset(index, "Changing the symbol") {
            return false;
        }
        self.set_pane_symbol_impl(index, symbol, "Change symbol");
        self.data.panes[index].config.symbol == symbol
    }
}

fn live_state_for_bar(
    options: &LiveFeedOptions,
    timeframe: Timeframe,
    bar_time: Option<i64>,
    now_ms: i64,
) -> PaneFeedState {
    match bar_time {
        Some(time) => {
            let lag = timeframe.duration_ms().map_or(0, |duration| {
                now_ms.saturating_sub(time.saturating_add(duration))
            });
            if lag > options.delayed_after_ms {
                PaneFeedState::Delayed
            } else {
                PaneFeedState::Live
            }
        }
        None => PaneFeedState::Live,
    }
}

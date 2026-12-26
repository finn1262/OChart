//! Background worker pumps: demo data feed, persistence, study compute, exports and alert
//! delivery/validation results.

use super::*;

impl App {
    pub(super) fn pump_workers(&mut self) {
        self.pump_feed();
        self.pump_live_feed();
        self.pump_symbol_catalog();
        self.pump_source_clock();
        self.ensure_source_clocks();
        self.pump_alerts();
        self.pump_persist();
        self.pump_studies();
        self.pump_exports();
        self.update_live_stale();
        self.advance_replay();
        self.data.pending_jobs = self.feed.pending_jobs() + self.live_feed.pending_jobs();
    }

    /// Applies finished symbol-catalog refresh results and keeps the visible live venues'
    /// catalogs fresh (stale-while-revalidate; failed venues wait for an explicit retry).
    pub(super) fn pump_symbol_catalog(&mut self) {
        let messages = self.symbol_catalog.poll();
        for message in messages {
            match message {
                crate::symbol_catalog::SymbolCatalogMessage::Fetched {
                    venue,
                    generation: _,
                    fetched_at_ms,
                    result,
                } => match result {
                    Ok(outcome) => self.data.symbol_catalog.apply_fetched(
                        &venue,
                        outcome.symbols,
                        fetched_at_ms,
                        outcome.cache_warning,
                    ),
                    Err(message) => {
                        self.data.symbol_catalog.apply_failed(&venue, message);
                    }
                },
            }
        }
        self.ensure_visible_symbol_catalogs();
        self.prewarm_symbol_catalogs();
    }

    pub(super) fn pump_alerts(&mut self) {
        if self.alerts.apply_finished_deliveries() {
            self.mark_dirty();
        }
        let saves = self.alerts.poll_webhook_saves();
        for result in saves {
            // Apply a worker result only when it belongs to the rule's latest save generation,
            // the rule still exists, and its webhook is still pending. Results from an earlier
            // save/edit, a re-save without a webhook, or a deleted rule are dropped silently
            // (no state overwrite, toast, notification or error log).
            let current_generation = self
                .data
                .alert_ui
                .webhook_generations
                .get(&result.rule_id)
                .copied();
            let pending = matches!(
                self.data.alert_ui.webhook_validation.get(&result.rule_id),
                Some(crate::alerts_ui::WebhookValidationState::Pending)
            );
            if current_generation != Some(result.generation)
                || !pending
                || self.alerts.engine.rule(&result.rule_id).is_none()
            {
                continue;
            }
            match result.outcome {
                Ok(()) => {
                    self.data.alert_ui.webhook_validation.insert(
                        result.rule_id,
                        crate::alerts_ui::WebhookValidationState::Valid,
                    );
                }
                Err(reason) => {
                    let rule_id = result.rule_id;
                    self.data.alert_ui.webhook_validation.insert(
                        rule_id.clone(),
                        crate::alerts_ui::WebhookValidationState::Invalid(reason.clone()),
                    );
                    let title = format!("Webhook disabled for {rule_id}");
                    let message = format!(
                        "{reason}. The rule stays active for chart alerts; webhook delivery is disabled until the URL is saved again."
                    );
                    let id = self.data.next_notification_id;
                    self.data.next_notification_id = id.wrapping_add(1).max(1);
                    self.data
                        .notifications
                        .push(crate::alerts_ui::NotificationEntry {
                            id,
                            rule_id: rule_id.clone(),
                            title: title.clone(),
                            message: message.clone(),
                            timestamp_ms: self.data.now_ms,
                            read: false,
                        });
                    if self.data.notifications.len() > MAX_NOTIFICATIONS {
                        let overflow = self.data.notifications.len() - MAX_NOTIFICATIONS;
                        self.data.notifications.drain(0..overflow);
                    }
                    let _ = self.push_toast(
                        ochart_ui::StatusKind::Warning,
                        title.clone(),
                        message.clone(),
                        Some((ids::toast_action_notifications(), String::from("View"))),
                    );
                    crate::crashlog::record_error_default(
                        "alerts",
                        &format!("webhook validation failed for {rule_id}: {reason}"),
                    );
                    self.mark_dirty();
                }
            }
        }
    }

    pub(super) fn pump_feed(&mut self) {
        let messages = self.feed.poll();
        for message in messages {
            match message {
                WorkerMessage::HistoryDone {
                    job_id,
                    pane,
                    series,
                    bars,
                    forming,
                    ..
                } => self.on_history_done(job_id, pane, series, bars, forming),
                WorkerMessage::QuotesDone { quotes } => {
                    for (symbol, quote) in quotes {
                        self.data.quotes.insert(symbol, quote);
                    }
                }
                WorkerMessage::ImportDone { job_id, summary } => {
                    self.on_import_done(job_id, summary);
                }
                WorkerMessage::ImportPreviewDone { job_id, result } => {
                    if self.data.import.preview == (ImportPreviewState::Running { job_id }) {
                        self.data.import.preview = match result {
                            Ok(preview) => ImportPreviewState::Done(preview),
                            Err(error) => ImportPreviewState::Failed(error),
                        };
                    }
                }
                WorkerMessage::DatasetLoaded {
                    job_id,
                    pane,
                    dataset,
                    result,
                } => self.on_dataset_loaded(job_id, pane, dataset, result),
            }
        }
        self.data.pending_jobs = self.feed.pending_jobs();
    }

    pub(super) fn pump_persist(&mut self) {
        let messages = self.persist.poll();
        for message in messages {
            match message {
                PersistMessage::Saved {
                    seq,
                    snapshot,
                    now_ms,
                } => {
                    if seq == self.data.persist_sent_seq {
                        self.data.persist_in_flight = false;
                    }
                    if snapshot {
                        self.data.last_snapshot_ms = now_ms.max(self.data.now_ms);
                        self.data.persist_unsnapshotted = false;
                    } else {
                        self.data.persist_unsnapshotted = true;
                    }
                    if self.data.dirty {
                        self.data.autosave = AutosaveState::Pending;
                    } else {
                        self.data.autosave = AutosaveState::Saved;
                    }
                    let notify = self.data.persist_notify_save;
                    let pending_snapshot = self.data.persist_pending_snapshot;
                    if snapshot && notify && !pending_snapshot {
                        self.data.persist_notify_save = false;
                        self.push_toast(
                            ochart_ui::StatusKind::Success,
                            "Workspace saved",
                            "Snapshot written to the local workspace by the background worker.",
                            None,
                        );
                    }
                    if pending_snapshot && !self.data.persist_in_flight {
                        self.data.persist_pending_snapshot = false;
                        self.enqueue_persist(true);
                    }
                }
                PersistMessage::SaveFailed {
                    seq,
                    snapshot,
                    error,
                } => {
                    if seq == self.data.persist_sent_seq {
                        self.data.persist_in_flight = false;
                    }
                    self.data.autosave = AutosaveState::Failed(error.clone());
                    self.data.persist_pending_snapshot = false;
                    self.data.persist_notify_save = false;
                    let _ = snapshot;
                    self.push_error_toast("Autosave failed", error);
                }
                PersistMessage::Exported {
                    request_id,
                    path,
                    result,
                } => self.on_workspace_exported(request_id, path, result),
                PersistMessage::Imported {
                    request_id,
                    path,
                    result,
                } => self.on_workspace_imported(request_id, path, result.map(|doc| *doc)),
            }
        }
    }

    pub(super) fn pump_studies(&mut self) {
        let messages = self.study_mgr.poll();
        for message in messages {
            match message {
                StudyMessage::Done {
                    job_id,
                    pane,
                    revision,
                    results,
                    swarm,
                    elapsed_ms,
                    cancelled,
                } => {
                    if let Some(info) = swarm {
                        self.data.swarm_last = Some(info);
                    }
                    let Some(pane_runtime) = self.data.panes.get(pane) else {
                        continue;
                    };
                    if pane_runtime.study_job_id != job_id
                        || pane_runtime.series_revision != revision
                    {
                        continue;
                    }
                    if cancelled {
                        // A superseded job never publishes values; its replacement job owns the
                        // Loading state and will fill values when it finishes.
                        continue;
                    }
                    let mut any_recomputed = false;
                    let mut any_result = false;
                    for item in results {
                        any_result = true;
                        any_recomputed |= item.recomputed;
                        if let Some(instance) = self.data.panes[pane]
                            .studies
                            .iter_mut()
                            .find(|study| study.id == item.instance_id)
                        {
                            match item.outcome {
                                StudyOutcome::Ok(plots) => {
                                    instance.plots = plots;
                                    instance.status = studies::StudyStatus::Ready;
                                    instance.revision = revision;
                                }
                                StudyOutcome::Err(message) => {
                                    instance.plots.clear();
                                    instance.status = studies::StudyStatus::Error(message);
                                    instance.revision = 0;
                                }
                            }
                        }
                    }
                    if any_result {
                        self.data.panes[pane].last_study_incremental = Some(!any_recomputed);
                        self.data.panes[pane].last_study_elapsed_ms = Some(elapsed_ms);
                    }
                    self.rebuild_pane_study_plots(pane);
                    // A study added while the job was running may have no result: resubmit.
                    let missing = self.data.panes[pane]
                        .studies
                        .iter()
                        .any(|study| study.status == studies::StudyStatus::Loading);
                    if missing && self.data.panes[pane].is_loaded() {
                        self.submit_studies(pane);
                    }
                }
                StudyMessage::Resync {
                    job_id,
                    pane,
                    revision,
                } => {
                    // The worker's closed-bar mirror did not match an incremental append:
                    // force the next job for this pane to carry a full snapshot, and resubmit
                    // now when the rejected request is still the pane's current one.
                    if let Some(pane_runtime) = self.data.panes.get_mut(pane) {
                        pane_runtime.invalidate_study_bars();
                    }
                    let current = self.data.panes.get(pane).is_some_and(|pane_runtime| {
                        pane_runtime.study_job_id == job_id
                            && pane_runtime.series_revision == revision
                    });
                    if current && self.data.panes[pane].is_loaded() {
                        self.submit_studies(pane);
                    }
                }
                StudyMessage::Compared { request_id, result } => {
                    if self.data.swarm_compare == Some(SwarmCompareState::Running { request_id }) {
                        self.data.swarm_compare_result = Some(result);
                        self.data.swarm_compare = None;
                    }
                }
                StudyMessage::CompareFailed { request_id, error } => {
                    if self.data.swarm_compare == Some(SwarmCompareState::Running { request_id }) {
                        self.data.swarm_compare = None;
                        self.data.swarm_compare_result = None;
                        self.data.swarm_compare_error = Some(error);
                    }
                }
            }
        }
    }

    pub(super) fn pump_exports(&mut self) {
        let messages = self.export_mgr.poll();
        for message in messages {
            match message {
                crate::export::ExportMessage::Done { job_id, result } => {
                    self.on_export_done(job_id, result);
                }
            }
        }
    }
}

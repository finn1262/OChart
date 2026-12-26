//! Alert rule evaluation on closed bars, notification/delivery event handling and alert state
//! accessors.

use super::*;

impl App {
    /// Reconciles rule baselines after a pane's history loads: when every rule bound to
    /// `series` has no baseline yet, the last closed bar is evaluated once to warm the
    /// baseline. The first closed bar only bootstraps and never triggers, so old bars can never
    /// fire alerts on startup. When any rule already has a persisted baseline the history is
    /// not evaluated at all (new rules bootstrap on their first live closed bar).
    pub(super) fn reconcile_alert_baselines(&mut self, series: &SeriesKey, last_bar: &ClosedBar) {
        let matching: Vec<String> = self
            .alerts
            .engine
            .rules()
            .iter()
            .filter(|rule| rule.series.matches_series(series))
            .map(|rule| rule.id.clone())
            .collect();
        if matching.is_empty() {
            return;
        }
        let any_baseline = matching.iter().any(|id| {
            self.alerts
                .engine
                .status(id)
                .and_then(|status| status.last_bar_time)
                .is_some()
        });
        if any_baseline {
            return;
        }
        let now = self.data.now_ms;
        let events = self.alerts.engine.evaluate_closed(series, last_bar, now);
        self.mark_dirty();
        if !events.is_empty() {
            self.handle_alert_events(events);
        }
    }

    /// Evaluates all alert rules bound to `series` for one newly closed bar and raises
    /// notifications, beeps and webhook deliveries for every triggered event.
    pub(crate) fn evaluate_alerts_closed(&mut self, series: &SeriesKey, bar: &ClosedBar) {
        let has_rule = self
            .alerts
            .engine
            .rules()
            .iter()
            .any(|rule| rule.series.matches_series(series));
        if !has_rule {
            return;
        }
        let now = self.data.now_ms;
        let events = self.alerts.engine.evaluate_closed(series, bar, now);
        self.mark_dirty();
        if !events.is_empty() {
            self.handle_alert_events(events);
        }
    }

    pub(super) fn handle_alert_events(&mut self, events: Vec<AlertEvent>) {
        for event in events {
            let summary = self
                .alerts
                .engine
                .rule(&event.rule_id)
                .map(crate::alerts_ui::rule_summary);
            let title = match summary {
                Some(summary) => {
                    format!("{}: {summary}", crate::alerts_ui::ALERT_NOTIFICATION_PREFIX)
                }
                None => format!(
                    "{}: {}",
                    crate::alerts_ui::ALERT_NOTIFICATION_PREFIX,
                    event.rule_id
                ),
            };
            let message = event.message();
            let id = self.data.next_notification_id;
            self.data.next_notification_id = id.wrapping_add(1).max(1);
            self.data
                .notifications
                .push(crate::alerts_ui::NotificationEntry {
                    id,
                    rule_id: event.rule_id.clone(),
                    title: title.clone(),
                    message: message.clone(),
                    timestamp_ms: event.triggered_at_ms,
                    read: false,
                });
            if self.data.notifications.len() > MAX_NOTIFICATIONS {
                let overflow = self.data.notifications.len() - MAX_NOTIFICATIONS;
                self.data.notifications.drain(0..overflow);
            }
            self.push_toast(
                ochart_ui::StatusKind::Warning,
                title.clone(),
                message.clone(),
                Some((ids::toast_action_notifications(), String::from("View"))),
            );
            self.notifier.notify(&title, &message);
            if event.sound && self.data.settings.sound {
                self.notifier.beep();
            }
            if event.webhook_url.is_some() {
                let allow_local = self.data.settings.local_webhook_opt_in;
                // A saved webhook stays disabled while its background validation is pending or
                // after validation failed; the blocked attempt is recorded in the alert log.
                let blocked_reason = match self.data.alert_ui.webhook_validation.get(&event.rule_id)
                {
                    Some(crate::alerts_ui::WebhookValidationState::Pending) => {
                        Some(String::from("webhook validation is pending"))
                    }
                    Some(crate::alerts_ui::WebhookValidationState::Invalid(_)) => {
                        Some(String::from("webhook disabled after URL validation failed"))
                    }
                    _ => None,
                };
                if let Some(reason) = blocked_reason {
                    let attempts = vec![DeliveryAttempt::new(
                        1,
                        event.triggered_at_ms,
                        DeliveryOutcome::Blocked(reason),
                    )];
                    self.alerts.engine.apply_delivery(&event, attempts);
                } else {
                    let submitted = self.alerts.submit_delivery(event.clone(), allow_local);
                    if !submitted {
                        let attempts = vec![DeliveryAttempt::new(
                            1,
                            event.triggered_at_ms,
                            DeliveryOutcome::Blocked(String::from(
                                "delivery worker is not running",
                            )),
                        )];
                        self.alerts.engine.apply_delivery(&event, attempts);
                    }
                }
            }
        }
        self.mark_dirty();
    }

    /// Configured alert rules in engine order.
    pub fn alert_rules(&self) -> &[ochart_alerts::AlertRule] {
        self.alerts.engine.rules()
    }

    /// One alert rule by id.
    pub fn alert_rule(&self, id: &str) -> Option<&ochart_alerts::AlertRule> {
        self.alerts.engine.rule(id)
    }

    /// Persisted runtime status (baseline, once flag, trigger count) of a rule.
    pub fn alert_status(&self, id: &str) -> Option<&ochart_alerts::RuleStatus> {
        self.alerts.engine.status(id)
    }

    /// Alert history log in chronological order (newest last).
    pub fn alert_log(&self) -> &[ochart_alerts::AlertLogEntry] {
        self.alerts.engine.log()
    }

    /// In-app notification center entries, oldest first.
    pub fn alert_notifications(&self) -> &[crate::alerts_ui::NotificationEntry] {
        &self.data.notifications
    }

    /// Number of unread notification center entries.
    pub fn unread_notifications(&self) -> usize {
        self.data
            .notifications
            .iter()
            .filter(|entry| !entry.read)
            .count()
    }

    /// UI-side webhook validation status of a saved rule, when the rule was saved with a
    /// webhook in this session (rules loaded from disk have no entry and stay enabled).
    pub fn alert_webhook_state(
        &self,
        rule_id: &str,
    ) -> Option<&crate::alerts_ui::WebhookValidationState> {
        self.data.alert_ui.webhook_validation.get(rule_id)
    }

    /// Open alert rule editor draft, when the editor modal is open.
    pub fn alert_editor(&self) -> Option<&crate::alerts_ui::AlertEditorState> {
        self.data.alert_ui.editor.as_ref()
    }

    /// Selected tab of the Alerts dialog (0 rules, 1 history, 2 notifications).
    pub fn alert_tab(&self) -> usize {
        self.data.alert_ui.tab
    }

    /// All notifications, oldest first (alias of `alert_notifications`).
    pub fn notifications(&self) -> &[crate::alerts_ui::NotificationEntry] {
        &self.data.notifications
    }
}

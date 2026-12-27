//! Bar-close alert evaluation engine with persisted dedupe state.
//!
//! [`AlertEngine`] owns the rule list and the persisted [`AlertState`]. Evaluation is a pure
//! state-machine step driven by validated [`ClosedBar`] values: the engine has no overload for
//! forming bars, so a provisional bar can never trigger an alert.
//!
//! # Evaluation contract
//!
//! - **Bar close only.** Only [`AlertEngine::evaluate_closed`] exists and it takes a
//!   [`ClosedBar`]; forming bars are rejected by the type system.
//! - **No lookahead.** An evaluation reads only the supplied closed bar and the persisted
//!   baseline for the rule (the previous closed bar's close and time).
//! - **Bootstrap.** The first closed bar seen for a rule after it is added (or loaded without a
//!   baseline) sets the baseline without triggering.
//! - **Touch is not a cross.** Above triggers when `prev_close <= level && close > level`;
//!   below triggers when `prev_close >= level && close < level`. A bar that closes exactly at
//!   the level does not trigger.
//! - **Gaps / missed bars.** When the new bar's open time is more than one timeframe interval
//!   after the last evaluated bar, [`MissedPolicy::IgnoreMissed`] skips the bar (advances the
//!   baseline, logs `MissedOffline`, no trigger) and [`MissedPolicy::EvaluateMissed`] compares
//!   the last known close with the new close and triggers if that crosses.
//! - **Idempotence.** A trigger records a dedupe key of rule id + bar open time + crossing
//!   condition. Re-evaluating the same closed bar (duplicate delivery, replay or restart) logs
//!   `SuppressedDuplicate` and returns no event. Older bars are never evaluated.
//! - **Once vs every crossing.** `Once` sets a persisted `once_triggered` flag and stops
//!   triggering until [`AlertEngine::rearm_rule`] is called. `EveryCrossing` triggers on every
//!   new crossing that has no dedupe key.
//! - **Disabled rules.** Disabled rules never emit events. Their baseline stays warm and a
//!   crossing observed while disabled is logged as `Disabled`.
//! - **Log bounds.** The newest [`MAX_LOG_ENTRIES`] log entries and newest [`MAX_DEDUPE_KEYS`]
//!   dedupe keys (oldest bars evicted first) are retained.
//!
//! Webhook I/O is intentionally not performed here: `evaluate_closed` returns
//! [`AlertEvent`] values, the application runs [`crate::WebhookSender::deliver`] on an I/O
//! thread and records the attempts with [`AlertEngine::record_delivery`].

use std::collections::BTreeSet;

use ochart_core::{ClosedBar, SeriesKey};
use serde_json::Value;

use crate::error::AlertError;
use crate::rule::{AlertCondition, AlertRule, MissedPolicy, crossing_condition};
use crate::state::{
    ALERT_STATE_SCHEMA_VERSION, AlertEvent, AlertLogEntry, AlertLogKind, AlertState, DedupeKey,
    DeliveryAttempt, DeliveryOutcome, MAX_DEDUPE_KEYS, MAX_LOG_ENTRIES,
    MAX_RECORDED_DELIVERY_ATTEMPTS, MAX_RULES, RuleStatus, sanitize_delivery_detail,
};

/// Stateful alert evaluator with persisted dedupe keys, statuses and log.
#[derive(Clone, Debug, Default)]
pub struct AlertEngine {
    state: AlertState,
}

impl AlertEngine {
    /// Creates an empty engine with schema version [`ALERT_STATE_SCHEMA_VERSION`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: AlertState::new(),
        }
    }

    /// Builds an engine from a persisted state, validating and sanitizing it.
    ///
    /// Sanitization drops statuses and dedupe keys that reference rules no longer present and
    /// fills a default status for any rule missing one. Everything else is validated strictly;
    /// limit violations, non-finite values and malformed log entries return
    /// [`AlertError::InvalidState`].
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::UnsupportedSchemaVersion`] for a different schema version and
    /// [`AlertError::InvalidState`] when validation fails.
    pub fn from_state(mut state: AlertState) -> Result<Self, AlertError> {
        sanitize_state(&mut state);
        state.validate()?;
        Ok(Self { state })
    }

    /// Parses and validates an engine from JSON produced by [`AlertEngine::to_json`].
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidJson`], [`AlertError::UnsupportedSchemaVersion`] or
    /// [`AlertError::InvalidState`].
    pub fn from_json(json: &str) -> Result<Self, AlertError> {
        let value: Value = serde_json::from_str(json)
            .map_err(|error| AlertError::InvalidJson(error.to_string()))?;
        Self::from_value(value)
    }

    /// Parses and validates an engine from a JSON value.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::UnsupportedSchemaVersion`], [`AlertError::InvalidJson`] or
    /// [`AlertError::InvalidState`].
    pub fn from_value(value: Value) -> Result<Self, AlertError> {
        let version = match value.get("schema_version") {
            Some(Value::Number(number)) => number.as_u64().ok_or_else(|| {
                AlertError::InvalidState("schema_version must be a non-negative integer".to_owned())
            })?,
            Some(_) => {
                return Err(AlertError::InvalidState(
                    "schema_version must be a non-negative integer".to_owned(),
                ));
            }
            None => {
                return Err(AlertError::InvalidState(
                    "schema_version is missing".to_owned(),
                ));
            }
        };
        if version != u64::from(ALERT_STATE_SCHEMA_VERSION) {
            return Err(AlertError::UnsupportedSchemaVersion(
                u32::try_from(version).unwrap_or(u32::MAX),
            ));
        }
        let state: AlertState = serde_json::from_value(value)
            .map_err(|error| AlertError::InvalidJson(error.to_string()))?;
        Self::from_state(state)
    }

    /// Serializes the complete persisted state as compact JSON.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::Serialization`] if serialization fails.
    pub fn to_json(&self) -> Result<String, AlertError> {
        serde_json::to_string(&self.state)
            .map_err(|error| AlertError::Serialization(error.to_string()))
    }

    /// Serializes the complete persisted state as pretty-printed JSON for inspection or export.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::Serialization`] if serialization fails.
    pub fn to_json_pretty(&self) -> Result<String, AlertError> {
        serde_json::to_string_pretty(&self.state)
            .map_err(|error| AlertError::Serialization(error.to_string()))
    }

    /// Converts the complete persisted state into a JSON value for embedding in another document.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::Serialization`] if conversion fails.
    pub fn to_value(&self) -> Result<Value, AlertError> {
        serde_json::to_value(&self.state)
            .map_err(|error| AlertError::Serialization(error.to_string()))
    }

    /// Returns the complete persisted state.
    #[must_use]
    pub fn state(&self) -> &AlertState {
        &self.state
    }

    /// Returns the configured rules in evaluation order.
    #[must_use]
    pub fn rules(&self) -> &[AlertRule] {
        &self.state.rules
    }

    /// Looks up a rule by identifier.
    #[must_use]
    pub fn rule(&self, id: &str) -> Option<&AlertRule> {
        self.state.rules.iter().find(|rule| rule.id == id)
    }

    /// Adds a rule after validating it.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidRule`] when validation fails,
    /// [`AlertError::DuplicateRuleId`] when the id is already present and
    /// [`AlertError::RuleLimitReached`] when [`MAX_RULES`] is exceeded.
    pub fn add_rule(&mut self, rule: AlertRule) -> Result<(), AlertError> {
        rule.validate()?;
        if self
            .state
            .rules
            .iter()
            .any(|existing| existing.id == rule.id)
        {
            return Err(AlertError::DuplicateRuleId(rule.id));
        }
        if self.state.rules.len() >= MAX_RULES {
            return Err(AlertError::RuleLimitReached { limit: MAX_RULES });
        }
        let id = rule.id.clone();
        self.state.rules.push(rule);
        self.state.statuses.entry(id).or_default();
        Ok(())
    }

    /// Replaces an existing rule definition while preserving its runtime identity.
    ///
    /// Dedupe keys and log history are kept. Changing series, level or direction resets the
    /// rule's baseline so the next closed bar sets a fresh baseline without triggering. Changing
    /// the mode clears the `Once` exhaustion flag. The `once_triggered` flag otherwise stays
    /// set until [`AlertEngine::rearm_rule`] is called explicitly.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::InvalidRule`] when validation fails and
    /// [`AlertError::UnknownRule`] when no rule with the id exists.
    pub fn update_rule(&mut self, rule: AlertRule) -> Result<(), AlertError> {
        rule.validate()?;
        let position = self
            .state
            .rules
            .iter()
            .position(|existing| existing.id == rule.id)
            .ok_or_else(|| AlertError::UnknownRule(rule.id.clone()))?;
        let previous = &self.state.rules[position];
        let definition_changed = previous.series != rule.series
            || previous.level != rule.level
            || previous.direction != rule.direction;
        let mode_changed = previous.mode != rule.mode;
        let id = rule.id.clone();
        self.state.rules[position] = rule;
        let status = self.state.statuses.entry(id).or_default();
        if definition_changed {
            status.last_bar_time = None;
            status.last_close = None;
        }
        if mode_changed {
            status.once_triggered = false;
        }
        Ok(())
    }

    /// Removes a rule, its runtime status and its dedupe keys. Log history is retained.
    ///
    /// Returns `true` when a rule was removed.
    pub fn remove_rule(&mut self, id: &str) -> bool {
        let Some(position) = self.state.rules.iter().position(|rule| rule.id == id) else {
            return false;
        };
        self.state.rules.remove(position);
        self.state.statuses.remove(id);
        self.state.dedupe_keys.retain(|key| key.rule_id != id);
        true
    }

    /// Enables or disables a rule. The baseline stays warm while disabled.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::UnknownRule`] when no rule with the id exists.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<(), AlertError> {
        let rule = self
            .state
            .rules
            .iter_mut()
            .find(|rule| rule.id == id)
            .ok_or_else(|| AlertError::UnknownRule(id.to_owned()))?;
        rule.enabled = enabled;
        Ok(())
    }

    /// Re-arms a rule after a `Once` trigger.
    ///
    /// Clears the persisted `once_triggered` flag while keeping the baseline, dedupe keys and log
    /// history. The rule can trigger on the next new crossing bar; re-evaluating the bar that
    /// already triggered remains suppressed by its dedupe key.
    ///
    /// # Errors
    ///
    /// Returns [`AlertError::UnknownRule`] when no rule with the id exists.
    pub fn rearm_rule(&mut self, id: &str) -> Result<(), AlertError> {
        if !self.state.rules.iter().any(|rule| rule.id == id) {
            return Err(AlertError::UnknownRule(id.to_owned()));
        }
        let status = self.state.statuses.entry(id.to_owned()).or_default();
        status.once_triggered = false;
        Ok(())
    }

    /// Returns the persisted runtime status of a rule.
    #[must_use]
    pub fn status(&self, id: &str) -> Option<&RuleStatus> {
        self.state.statuses.get(id)
    }

    /// Returns persisted evaluation/delivery log entries, oldest first.
    #[must_use]
    pub fn log(&self) -> &[AlertLogEntry] {
        &self.state.log
    }

    /// Removes all persisted log entries (rules, statuses and dedupe keys are unaffected).
    pub fn clear_log(&mut self) {
        self.state.log.clear();
    }

    /// Evaluates every enabled or disabled rule bound to `series` for one **closed** bar.
    ///
    /// `now_ms` is the wall-clock UTC epoch millisecond timestamp recorded on triggered events
    /// and log entries. Returns the triggered [`AlertEvent`] values in rule order; suppressed,
    /// disabled and missed-offline outcomes only add log entries. Evaluation is deterministic and
    /// performs no I/O.
    pub fn evaluate_closed(
        &mut self,
        series: &SeriesKey,
        bar: &ClosedBar,
        now_ms: i64,
    ) -> Vec<AlertEvent> {
        let mut events = Vec::new();
        let AlertState {
            rules,
            statuses,
            dedupe_keys,
            log,
            ..
        } = &mut self.state;
        for rule in rules.iter() {
            if !rule.series.matches_series(series) {
                continue;
            }
            let interval_ms = match rule.series.timeframe_duration_ms() {
                Ok(Some(interval_ms)) => interval_ms,
                Ok(None) => 0,
                Err(_) => continue,
            };
            let status = statuses.entry(rule.id.clone()).or_default();
            if let Some(event) =
                evaluate_rule(rule, status, bar, interval_ms, now_ms, dedupe_keys, log)
            {
                events.push(event);
            }
        }
        events
    }

    /// Records webhook delivery attempts on the most recent `Triggered` log entry matching the
    /// rule id, bar time and crossing condition.
    ///
    /// Detail strings are sanitized (control characters removed, bounded to
    /// [`crate::MAX_DELIVERY_DETAIL_LEN`] bytes) and at most
    /// [`MAX_RECORDED_DELIVERY_ATTEMPTS`] attempts are stored. Returns `true` when a matching
    /// triggered entry was found and updated.
    pub fn record_delivery(
        &mut self,
        rule_id: &str,
        bar_time: i64,
        condition: AlertCondition,
        mut attempts: Vec<DeliveryAttempt>,
    ) -> bool {
        attempts.truncate(MAX_RECORDED_DELIVERY_ATTEMPTS);
        for attempt in &mut attempts {
            match &mut attempt.outcome {
                DeliveryOutcome::TransportError(detail) | DeliveryOutcome::Blocked(detail) => {
                    *detail = sanitize_delivery_detail(detail, None);
                }
                DeliveryOutcome::Success { .. } | DeliveryOutcome::HttpStatus(_) => {}
            }
        }
        for entry in self.state.log.iter_mut().rev() {
            if entry.kind == AlertLogKind::Triggered
                && entry.rule_id == rule_id
                && entry.bar_time == bar_time
                && entry.condition == Some(condition)
            {
                entry.delivery = attempts;
                return true;
            }
        }
        false
    }

    /// Convenience wrapper around [`AlertEngine::record_delivery`] using the event's rule id, bar
    /// time and condition.
    pub fn apply_delivery(&mut self, event: &AlertEvent, attempts: Vec<DeliveryAttempt>) -> bool {
        self.record_delivery(&event.rule_id, event.bar_time, event.condition, attempts)
    }
}

fn sanitize_state(state: &mut AlertState) {
    let known: BTreeSet<String> = state.rules.iter().map(|rule| rule.id.clone()).collect();
    state.statuses.retain(|id, _| known.contains(id));
    for id in &known {
        state.statuses.entry(id.clone()).or_default();
    }
    state.dedupe_keys.retain(|key| known.contains(&key.rule_id));
    for status in state.statuses.values_mut() {
        if status.last_bar_time.is_none() || status.last_close.is_none() {
            status.last_bar_time = None;
            status.last_close = None;
        }
    }
}

fn evaluate_rule(
    rule: &AlertRule,
    status: &mut RuleStatus,
    bar: &ClosedBar,
    interval_ms: i64,
    now_ms: i64,
    dedupe_keys: &mut BTreeSet<DedupeKey>,
    log: &mut Vec<AlertLogEntry>,
) -> Option<AlertEvent> {
    let bar_time = bar.time();
    let close = bar.close();
    let Some((prev_time, prev_close)) = status.last_bar_time.zip(status.last_close) else {
        // Bootstrap: the first closed bar seen for a rule establishes its baseline.
        status.last_bar_time = Some(bar_time);
        status.last_close = Some(close);
        return None;
    };

    if bar_time <= prev_time {
        // Duplicate or stale closed bar: idempotent. Only already-recorded crossings produce a
        // suppressed-duplicate log entry; out-of-order bars never trigger.
        for condition in rule.direction.conditions() {
            let key = DedupeKey {
                bar_time,
                rule_id: rule.id.clone(),
                condition: *condition,
            };
            if dedupe_keys.contains(&key) {
                push_log(
                    log,
                    AlertLogEntry {
                        timestamp_ms: now_ms,
                        rule_id: rule.id.clone(),
                        series: rule.series.clone(),
                        bar_time,
                        condition: Some(*condition),
                        price: close,
                        level: rule.level,
                        kind: AlertLogKind::SuppressedDuplicate,
                        delivery: Vec::new(),
                    },
                );
            }
        }
        return None;
    }

    let gap = interval_ms > 0
        && prev_time
            .checked_add(interval_ms)
            .is_none_or(|next_bar_time| bar_time > next_bar_time);
    if gap && rule.missed_policy == MissedPolicy::IgnoreMissed {
        status.last_bar_time = Some(bar_time);
        status.last_close = Some(close);
        push_log(
            log,
            AlertLogEntry {
                timestamp_ms: now_ms,
                rule_id: rule.id.clone(),
                series: rule.series.clone(),
                bar_time,
                condition: None,
                price: close,
                level: rule.level,
                kind: AlertLogKind::MissedOffline,
                delivery: Vec::new(),
            },
        );
        return None;
    }

    let crossing = crossing_condition(prev_close, close, rule.level);
    status.last_bar_time = Some(bar_time);
    status.last_close = Some(close);
    let condition = crossing?;
    if !rule.direction.includes(condition) {
        return None;
    }

    if !rule.enabled {
        push_log(
            log,
            AlertLogEntry {
                timestamp_ms: now_ms,
                rule_id: rule.id.clone(),
                series: rule.series.clone(),
                bar_time,
                condition: Some(condition),
                price: close,
                level: rule.level,
                kind: AlertLogKind::Disabled,
                delivery: Vec::new(),
            },
        );
        return None;
    }

    if rule.mode == crate::rule::AlertMode::Once && status.once_triggered {
        // Once-only rule already exhausted; re-arm_rule is required before it can fire again.
        return None;
    }

    let key = DedupeKey {
        bar_time,
        rule_id: rule.id.clone(),
        condition,
    };
    if !dedupe_keys.insert(key) {
        push_log(
            log,
            AlertLogEntry {
                timestamp_ms: now_ms,
                rule_id: rule.id.clone(),
                series: rule.series.clone(),
                bar_time,
                condition: Some(condition),
                price: close,
                level: rule.level,
                kind: AlertLogKind::SuppressedDuplicate,
                delivery: Vec::new(),
            },
        );
        return None;
    }
    while dedupe_keys.len() > MAX_DEDUPE_KEYS {
        dedupe_keys.pop_first();
    }

    if rule.mode == crate::rule::AlertMode::Once {
        status.once_triggered = true;
    }
    status.last_triggered_ms = Some(now_ms);
    status.trigger_count = status.trigger_count.saturating_add(1);

    push_log(
        log,
        AlertLogEntry {
            timestamp_ms: now_ms,
            rule_id: rule.id.clone(),
            series: rule.series.clone(),
            bar_time,
            condition: Some(condition),
            price: close,
            level: rule.level,
            kind: AlertLogKind::Triggered,
            delivery: Vec::new(),
        },
    );
    Some(AlertEvent {
        rule_id: rule.id.clone(),
        series: rule.series.clone(),
        bar_time,
        condition,
        price: close,
        level: rule.level,
        triggered_at_ms: now_ms,
        sound: rule.sound,
        webhook_url: rule.webhook_url.clone(),
        webhook_secret_id: rule.webhook_secret_id.clone(),
    })
}

fn push_log(log: &mut Vec<AlertLogEntry>, entry: AlertLogEntry) {
    if log.len() >= MAX_LOG_ENTRIES {
        let overflow = log.len() + 1 - MAX_LOG_ENTRIES;
        log.drain(..overflow);
    }
    log.push(entry);
}

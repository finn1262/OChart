//! Alerts dialog tab state, alert rule editor lifecycle, notification center and replay dialog
//! actions.

use super::*;

impl App {
    /// Opens the Alerts dialog on the given tab (0 rules, 1 history, 2 notifications).
    pub(crate) fn open_alerts_tab(&mut self, tab: usize) {
        self.data.dialog = Some(Dialog::Alerts);
        self.set_alert_tab(tab);
    }

    /// Selects the Alerts dialog tab; opening the notifications tab marks entries read.
    pub(crate) fn set_alert_tab(&mut self, tab: usize) {
        let tab = tab.min(crate::alerts_ui::ALERT_TABS.len().saturating_sub(1));
        self.data.alert_ui.tab = tab;
        if tab == crate::alerts_ui::TAB_NOTIFICATIONS {
            self.mark_notifications_read();
        }
    }

    /// Marks every notification center entry as read.
    pub(crate) fn mark_notifications_read(&mut self) {
        for entry in &mut self.data.notifications {
            entry.read = true;
        }
    }

    /// Opens the Alerts dialog on the notification center tab.
    pub(crate) fn open_notifications_center(&mut self) {
        self.open_alerts_tab(crate::alerts_ui::TAB_NOTIFICATIONS);
    }

    /// Sets the global alert sound switch.
    pub fn set_sound(&mut self, on: bool) {
        if self.data.settings.sound != on {
            self.data.settings.sound = on;
            self.mark_dirty();
        }
    }

    /// Sets the explicit opt-in that allows loopback/private webhook endpoints.
    pub fn set_local_webhook_opt_in(&mut self, on: bool) {
        if self.data.settings.local_webhook_opt_in != on {
            self.data.settings.local_webhook_opt_in = on;
            self.mark_dirty();
        }
    }

    fn editor_error(&mut self, message: impl Into<String>) {
        if let Some(editor) = self.data.alert_ui.editor.as_mut() {
            editor.error = Some(message.into());
        }
    }

    /// Opens the alert rule editor for a new rule (`None`) or an existing rule id.
    pub(crate) fn open_alert_editor(&mut self, rule_id: Option<&str>) {
        let active = self.data.active_index();
        let existing = rule_id.and_then(|id| self.alerts.engine.rule(id).cloned());
        let active_key = self.data.panes[active]
            .config
            .series_key()
            .map(|key| AlertSeriesKey::from_series_key(&key));
        let Some(active_key) = active_key else {
            self.push_error_toast("Alert rule", "The active pane has no valid series.");
            return;
        };
        let pane_keys: Vec<AlertSeriesKey> = self
            .data
            .panes
            .iter()
            .filter_map(|pane| {
                pane.config
                    .series_key()
                    .map(|key| AlertSeriesKey::from_series_key(&key))
            })
            .collect();
        let pane_refs: Vec<&AlertSeriesKey> = pane_keys.iter().collect();
        let choices = crate::alerts_ui::series_choices(
            &active_key,
            &pane_refs,
            existing.as_ref().map(|rule| rule.series.clone()),
        );
        let editor = match &existing {
            Some(rule) => {
                let series_index = choices
                    .iter()
                    .position(|choice| choice == &rule.series)
                    .unwrap_or(0);
                AlertEditorState {
                    editing_id: Some(rule.id.clone()),
                    series_choices: choices,
                    series_index,
                    level_text: format!("{}", rule.level),
                    direction: rule.direction,
                    mode: rule.mode,
                    missed: rule.missed_policy,
                    sound: rule.sound,
                    webhook_url: rule.webhook_url.clone().unwrap_or_default(),
                    webhook_secret: String::new(),
                    error: None,
                }
            }
            None => {
                let default_level = self.data.panes[active]
                    .bars
                    .last()
                    .map(|bar| bar.close())
                    .filter(|close| close.is_finite())
                    .unwrap_or(0.0);
                AlertEditorState {
                    editing_id: None,
                    series_choices: choices,
                    series_index: 0,
                    level_text: format!("{default_level:.2}"),
                    direction: AlertDirection::Above,
                    mode: AlertMode::EveryCrossing,
                    missed: MissedPolicy::IgnoreMissed,
                    sound: true,
                    webhook_url: String::new(),
                    webhook_secret: String::new(),
                    error: None,
                }
            }
        };
        self.data.alert_ui.editor = Some(editor);
        self.data.dialog = Some(Dialog::AlertEditor);
    }

    /// Cancels the rule editor, wiping the secret draft and returning to the Alerts dialog.
    pub(crate) fn close_alert_editor(&mut self) {
        if let Some(editor) = self.data.alert_ui.editor.as_mut() {
            editor.webhook_secret.clear();
        }
        self.data.alert_ui.editor = None;
        if self.data.dialog == Some(Dialog::AlertEditor) {
            self.data.dialog = Some(Dialog::Alerts);
        }
    }

    /// Saves the alert editor draft into the engine (and DPAPI store for webhook secrets).
    pub(crate) fn save_alert_editor(&mut self) {
        let Some(draft) = self.data.alert_ui.editor.clone() else {
            return;
        };
        let Some(series) = draft.series_choices.get(draft.series_index).cloned() else {
            self.editor_error("Pick a series for the rule.");
            return;
        };
        let level = match crate::alerts_ui::parse_level(&draft.level_text) {
            Ok(level) => level,
            Err(error) => {
                self.editor_error(error);
                return;
            }
        };
        let existing = draft
            .editing_id
            .as_deref()
            .and_then(|id| self.alerts.engine.rule(id).cloned());
        let url = draft.webhook_url.trim().to_owned();
        let secret_draft = draft
            .webhook_secret
            .trim_end_matches(['\r', '\n'])
            .to_owned();
        let existing_secret_id = existing
            .as_ref()
            .and_then(|rule| rule.webhook_secret_id.clone());
        // Cheap UI-thread checks only (no DNS, no DPAPI, no file access): URL syntax, scheme,
        // userinfo, IP-literal SSRF policy, and whether the draft/rule carries a signing-secret
        // id. Whether that secret blob actually exists, the full resolve-then-check SSRF
        // validation, and every DPAPI/file secret operation run on `ochart-alert-save`.
        if !url.is_empty()
            && let Err(error) = crate::alerts_ui::validate_webhook_url_syntax(
                &url,
                self.data.settings.local_webhook_opt_in,
            )
        {
            self.editor_error(format!("Webhook URL rejected: {error}"));
            return;
        }
        if url.is_empty() && !secret_draft.trim().is_empty() {
            self.editor_error("Enter a webhook URL or clear the webhook secret.");
            return;
        }
        if !url.is_empty() && secret_draft.trim().is_empty() && existing_secret_id.is_none() {
            self.editor_error("Enter the webhook signing secret (stored encrypted with DPAPI).");
            return;
        }
        // Rule ids are only consumed once the cheap checks above pass (a rejected draft never
        // skips a sequence number).
        let id = match &draft.editing_id {
            Some(id) => id.clone(),
            None => loop {
                let seq = self.data.alert_ui.next_rule_seq.max(1);
                self.data.alert_ui.next_rule_seq = seq.wrapping_add(1).max(1);
                let candidate = format!("rule-{seq}");
                if self.alerts.engine.rule(&candidate).is_none() {
                    break candidate;
                }
            },
        };
        let webhook: Option<(String, String, Option<String>)> = if url.is_empty() {
            None
        } else if secret_draft.trim().is_empty() {
            existing_secret_id
                .clone()
                .map(|secret_id| (url.clone(), secret_id, None))
        } else {
            let secret_id = existing_secret_id
                .clone()
                .unwrap_or_else(|| format!("{id}-webhook"));
            Some((url.clone(), secret_id, Some(secret_draft)))
        };
        let created_ms = existing
            .as_ref()
            .map(|rule| rule.created_ms)
            .unwrap_or(self.data.now_ms);
        let enabled = existing.as_ref().map(|rule| rule.enabled).unwrap_or(true);
        let built = AlertRule::new(id.clone(), series, level, draft.direction).map(|rule| {
            rule.with_mode(draft.mode)
                .with_enabled(enabled)
                .with_sound(draft.sound)
                .with_missed_policy(draft.missed)
                .with_created_ms(created_ms)
        });
        let mut rule = match built {
            Ok(rule) => rule,
            Err(error) => {
                self.editor_error(format!("Invalid rule: {error}"));
                return;
            }
        };
        let mut pending_validation: Option<(String, String, Option<String>)> = None;
        rule = match webhook {
            Some((url, secret_id, new_secret)) => {
                pending_validation = Some((url.clone(), secret_id.clone(), new_secret));
                rule.with_webhook(url, secret_id)
            }
            None => rule.without_webhook(),
        };
        let outcome = match &draft.editing_id {
            Some(_editing) => self.alerts.engine.update_rule(rule),
            None => self.alerts.engine.add_rule(rule),
        };
        if let Err(error) = outcome {
            self.editor_error(format!("Could not save rule: {error}"));
            return;
        }
        // The rule is saved immediately. Full webhook validation (+ DPAPI secret write) is
        // queued on the `ochart-alert-save` worker; until it succeeds the rule's webhook shows
        // as validating and webhook deliveries are skipped (the alert itself stays active).
        let mut validation_note = None;
        match pending_validation {
            Some((url, secret_id, new_secret)) => {
                let generation = self.data.alert_ui.next_webhook_generation.max(1);
                self.data.alert_ui.next_webhook_generation = generation.wrapping_add(1).max(1);
                self.data
                    .alert_ui
                    .webhook_generations
                    .insert(id.clone(), generation);
                self.data.alert_ui.webhook_validation.insert(
                    id.clone(),
                    crate::alerts_ui::WebhookValidationState::Pending,
                );
                let allow_local = self.data.settings.local_webhook_opt_in;
                if self.alerts.queue_webhook_validation(
                    &id,
                    generation,
                    &url,
                    &secret_id,
                    new_secret,
                    allow_local,
                ) {
                    validation_note = Some(String::from(" Validating the webhook URL..."));
                } else {
                    self.data.alert_ui.webhook_validation.insert(
                        id.clone(),
                        crate::alerts_ui::WebhookValidationState::Invalid(String::from(
                            "validation worker is not running",
                        )),
                    );
                    validation_note = Some(String::from(
                        " Webhook validation worker is not running; webhook disabled.",
                    ));
                }
            }
            None => {
                self.data.alert_ui.webhook_validation.remove(&id);
                self.data.alert_ui.webhook_generations.remove(&id);
            }
        }
        // Old secrets are removed on the worker when no remaining rule references them.
        if let Some(old_secret) = existing
            .as_ref()
            .and_then(|rule| rule.webhook_secret_id.clone())
        {
            let still_used = self
                .alerts
                .engine
                .rule(&id)
                .and_then(|rule| rule.webhook_secret_id.as_deref())
                == Some(old_secret.as_str());
            if !still_used {
                self.alerts.prune_secret(&old_secret);
            }
        }
        if let Some(editor) = self.data.alert_ui.editor.as_mut() {
            editor.webhook_secret.clear();
        }
        self.data.alert_ui.editor = None;
        self.data.alert_ui.tab = crate::alerts_ui::TAB_RULES;
        self.data.dialog = Some(Dialog::Alerts);
        self.mark_dirty();
        let _ = self.push_toast(
            StatusKind::Success,
            "Alert rule saved",
            format!(
                "Rule {id} is evaluated on closed bars only.{}",
                validation_note.unwrap_or_default()
            ),
            None,
        );
    }

    /// Deletes a rule (and its DPAPI secret blob when no rule references it).
    pub(crate) fn delete_alert_rule(&mut self, rule_id: &str) {
        let secret_id = self
            .alerts
            .engine
            .rule(rule_id)
            .and_then(|rule| rule.webhook_secret_id.clone());
        if self.alerts.engine.remove_rule(rule_id) {
            // Forget the rule's webhook validation state/generation so an in-flight save result
            // for the deleted rule is ignored (no state entry, toast or notification).
            self.data.alert_ui.webhook_validation.remove(rule_id);
            self.data.alert_ui.webhook_generations.remove(rule_id);
            if let Some(secret_id) = secret_id {
                self.alerts.prune_secret(&secret_id);
            }
            self.mark_dirty();
            let _ = self.push_toast(
                StatusKind::Info,
                "Alert rule deleted",
                format!("Rule {rule_id} was removed."),
                None,
            );
        }
    }

    /// Deletes the rule open in the editor and returns to the Alerts dialog.
    pub(crate) fn delete_editing_alert(&mut self) {
        let Some(editing) = self
            .data
            .alert_ui
            .editor
            .as_ref()
            .and_then(|editor| editor.editing_id.clone())
        else {
            return;
        };
        self.delete_alert_rule(&editing);
        if let Some(editor) = self.data.alert_ui.editor.as_mut() {
            editor.webhook_secret.clear();
        }
        self.data.alert_ui.editor = None;
        self.data.alert_ui.tab = crate::alerts_ui::TAB_RULES;
        self.data.dialog = Some(Dialog::Alerts);
    }

    /// Starts replay from the start dialog's current draft, or shows the error in the dialog.
    pub(crate) fn start_replay_from_dialog(&mut self) {
        let mode = self.data.replay_ui.start_mode;
        let input = self.data.replay_ui.start_input.clone();
        match self.start_replay(mode, &input) {
            Ok(()) => {
                self.data.replay_ui.start_error = None;
                self.data.dialog = None;
            }
            Err(error) => {
                self.data.replay_ui.start_error = Some(error);
            }
        }
    }

    /// Applies the replay bar jump-to-date input.
    pub(crate) fn do_replay_jump(&mut self) {
        let input = self.data.replay_ui.jump_input.clone();
        match self.replay_jump(&input) {
            Ok(_) => {
                self.data.replay_ui.jump_input.clear();
            }
            Err(error) => {
                let _ = self.push_toast(StatusKind::Warning, "Replay jump", error, None);
            }
        }
    }
}

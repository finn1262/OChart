//! Alerts dialog tabs (rules, history, notifications) and the alert rule editor dialog.

use super::*;

pub(super) fn alerts_dialog(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    engine: &AlertEngine,
    replay: &ReplayController,
) {
    ui.modal_with(
        ids::dlg_alerts(),
        ModalOptions::new("Alerts").width(780.0),
        |ui| {
            ui.tabs(ids::alerts_tabs(), &ALERT_TABS, data.alert_ui.tab);
            match data.alert_ui.tab {
                TAB_HISTORY => alerts_history_view(ui, data, engine),
                TAB_NOTIFICATIONS => notifications_view(ui, data),
                _ => alerts_rules_view(ui, data, engine, replay.is_active()),
            }
            ui.row_centered(id("alerts.footer"), 8.0, |ui| {
                ui.caption("Secrets use DPAPI; webhook logs are redacted.");
                ui.spacer();
                ui.primary_button(ids::alerts_close(), "Close");
            });
        },
    );
}

fn alerts_rules_view(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    engine: &AlertEngine,
    replay_active: bool,
) {
    let theme = ui.theme().clone();
    ui.row_centered(id("alerts.rules.head"), 8.0, |ui| {
        ui.caption("Rules evaluate closed bars only; forming bars never trigger.");
        ui.spacer();
        ui.primary_button(ids::alerts_new(), "New rule");
    });
    if replay_active {
        ui.styled_text(
            "Replay is active: alerts preview in a sandbox only - no notifications, beeps, webhooks or saved state changes.",
            TypeToken::Caption,
            theme.status.warning,
        );
    }
    let _ = data;
    if engine.rules().is_empty() {
        ui.empty_state(
            id("alerts.empty"),
            EmptyStateOptions::new(
                BuiltinIcon::Bell,
                "No alert rules yet",
                "Create a rule to watch a price level on closed bars, with optional sound and signed webhook delivery.",
            ),
        );
        return;
    }
    ui.scroll_area(ids::alerts_list(), |ui| {
        for rule in engine.rules() {
            let status = engine.status(&rule.id);
            let row_id = ids::alerts_list().child(&format!("row:{}", rule.id));
            ui.frame_box(
                row_id,
                FrameStyle::new()
                    .border(1.0, theme.borders.default)
                    .padding(Insets::symmetric(10.0, 6.0))
                    .gap(4.0),
                |ui| {
                    ui.row_centered(row_id.child("head"), 8.0, |ui| {
                        ui.toggle(ids::alert_enable(&rule.id), rule.enabled, "");
                        ui.label_strong(&rule.id);
                        ui.caption(&series_label(&rule.series));
                        ui.spacer();
                        ui.button(ids::alert_edit(&rule.id), "Edit");
                        ui.danger_button(ids::alert_delete(&rule.id), "Delete");
                    });
                    let webhook = if rule.webhook_url.is_some() {
                        match data.alert_ui.webhook_validation.get(&rule.id) {
                            Some(crate::alerts_ui::WebhookValidationState::Pending) => {
                                String::from("Webhook: validating...")
                            }
                            Some(crate::alerts_ui::WebhookValidationState::Invalid(reason)) => {
                                format!("Webhook disabled: {reason}")
                            }
                            _ => String::from("Webhook: signed POST"),
                        }
                    } else {
                        String::from("No webhook")
                    };
                    let sound = if rule.sound { "Sound on" } else { "Sound off" };
                    ui.caption(&format!(
                        "{} {} | {} | {} | {} | {}",
                        direction_label(rule.direction),
                        format_price(rule.level, 2),
                        mode_label(rule.mode),
                        missed_label(rule.missed_policy),
                        sound,
                        webhook
                    ));
                    let triggered = status.map_or(0, |status| status.trigger_count);
                    let once_done = status.is_some_and(|status| status.once_triggered);
                    let status_text = if !rule.enabled {
                        String::from(
                            "Disabled - baseline stays warm; crossings are logged, not triggered",
                        )
                    } else if once_done {
                        String::from("Once triggered - re-arm to use again")
                    } else if triggered > 0 {
                        format!("Armed - triggered {triggered} time(s)")
                    } else {
                        String::from("Armed - waiting for a closed-bar crossing")
                    };
                    ui.row_centered(row_id.child("status"), 8.0, |ui| {
                        ui.styled_text(
                            &status_text,
                            TypeToken::Caption,
                            if rule.enabled {
                                theme.status.success
                            } else {
                                theme.text.muted
                            },
                        );
                        if rule.enabled && once_done {
                            ui.button(ids::alert_rearm(&rule.id), "Re-arm");
                        }
                    });
                },
            );
        }
    });
}

fn alerts_history_view(ui: &mut UiFrame<'_>, data: &AppData, engine: &AlertEngine) {
    let theme = ui.theme().clone();
    let entries = engine.log();
    if entries.is_empty() {
        ui.empty_state(
            ids::alerts_history_tab(),
            EmptyStateOptions::new(
                BuiltinIcon::List,
                "No alert history yet",
                "Triggered alerts, suppressed duplicates, disabled crossings and missed-bar skips appear here with redacted webhook delivery attempts.",
            ),
        );
        return;
    }
    ui.row_centered(id("alerts.history.head"), 8.0, |ui| {
        ui.caption("Newest first | redacted: no URLs, secrets or response bodies");
        ui.spacer();
        ui.button(ids::alert_history_clear(), "Clear history");
    });
    ui.scroll_area(ids::alerts_history_tab(), |ui| {
        for entry in entries.iter().rev() {
            let condition = entry
                .condition
                .map(|condition| format!(" {}", condition.as_str()))
                .unwrap_or_default();
            let header = format!(
                "{} | {} | {}{} | {}",
                format_log_time(entry.timestamp_ms, &data.settings.timezone),
                entry.rule_id,
                series_label(&entry.series),
                condition,
                log_outcome_label(entry)
            );
            ui.label_strong(&header);
            let detail = format!(
                "bar close {} | price {} | level {} | {}",
                format_log_time(entry.bar_time, &data.settings.timezone),
                format_price(entry.price, 2),
                format_price(entry.level, 2),
                delivery_summary(entry)
            );
            ui.caption(&detail);
            let _ = theme;
        }
    });
}

fn notifications_view(ui: &mut UiFrame<'_>, data: &AppData) {
    if data.notifications.is_empty() {
        ui.empty_state(
            ids::notifications_list(),
            EmptyStateOptions::new(
                BuiltinIcon::Bell,
                "No notifications yet",
                "Triggered alerts are collected here, shown as a toast, sent as a native notification and optionally beep.",
            ),
        );
        return;
    }
    ui.row_centered(id("notifications.head"), 8.0, |ui| {
        ui.caption("Newest first | opening this tab marks entries read");
        ui.spacer();
        ui.button(ids::notifications_read_all(), "Mark all read");
        ui.button(ids::notifications_clear(), "Clear");
    });
    ui.scroll_area(ids::notifications_list(), |ui| {
        for entry in data.notifications.iter().rev() {
            let marker = if entry.read { "Read" } else { "Unread" };
            ui.label_strong(&format!("{marker} | {}", entry.title));
            ui.caption(&format!(
                "{} | {}",
                format_log_time(entry.timestamp_ms, &data.settings.timezone),
                entry.message
            ));
            ui.space(0.0, 2.0);
        }
    });
}

pub(super) fn alert_editor_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let Some(editor) = data.alert_ui.editor.as_ref() else {
        return;
    };
    ui.modal_with(
        ids::dlg_alert_editor(),
        ModalOptions::new(if editor.editing_id.is_some() {
            "Edit alert rule"
        } else {
            "New alert rule"
        })
        .width(680.0),
        |ui| {
            ui.label_secondary("Bar-close alert: evaluated only when a closed bar crosses the level. Forming bars never trigger.");
            let series_labels: Vec<String> = editor
                .series_choices
                .iter()
                .map(series_label)
                .collect();
            let series_refs: Vec<&str> = series_labels.iter().map(String::as_str).collect();
            ui.row_centered(id("alert.editor.row.series"), 8.0, |ui| {
                ui.caption("Series");
                ui.spacer();
                ui.dropdown_with(
                    ids::alert_editor_series(),
                    &series_refs,
                    editor.series_index,
                    DropdownOptions::new().width(280.0).label("Series"),
                );
            });
            ui.row_centered(id("alert.editor.row.level"), 8.0, |ui| {
                ui.caption("Trigger level");
                ui.spacer();
                ui.text_input_with(
                    ids::alert_editor_level(),
                    TextInputOptions::new("e.g. 42000.50")
                        .label("Trigger level")
                        .width(180.0),
                );
            });
            let direction_labels: Vec<&str> = crate::alerts_ui::direction_options()
                .iter()
                .map(|direction| direction_label(*direction))
                .collect();
            let direction_index = crate::alerts_ui::direction_options()
                .iter()
                .position(|direction| *direction == editor.direction)
                .unwrap_or(0);
            ui.row_centered(id("alert.editor.row.direction"), 8.0, |ui| {
                ui.caption("Direction");
                ui.spacer();
                ui.dropdown_with(
                    ids::alert_editor_direction(),
                    &direction_labels,
                    direction_index,
                    DropdownOptions::new().width(200.0).label("Direction"),
                );
            });
            let mode_labels: Vec<&str> = crate::alerts_ui::mode_options()
                .iter()
                .map(|mode| mode_label(*mode))
                .collect();
            let mode_index = crate::alerts_ui::mode_options()
                .iter()
                .position(|mode| *mode == editor.mode)
                .unwrap_or(0);
            ui.row_centered(id("alert.editor.row.mode"), 8.0, |ui| {
                ui.caption("Trigger mode");
                ui.spacer();
                ui.dropdown_with(
                    ids::alert_editor_mode(),
                    &mode_labels,
                    mode_index,
                    DropdownOptions::new().width(200.0).label("Trigger mode"),
                );
            });
            let missed_labels: Vec<&str> = crate::alerts_ui::missed_options()
                .iter()
                .map(|policy| missed_label(*policy))
                .collect();
            let missed_index = crate::alerts_ui::missed_options()
                .iter()
                .position(|policy| *policy == editor.missed)
                .unwrap_or(0);
            ui.row_centered(id("alert.editor.row.missed"), 8.0, |ui| {
                ui.caption("Missed bars");
                ui.spacer();
                ui.dropdown_with(
                    ids::alert_editor_missed(),
                    &missed_labels,
                    missed_index,
                    DropdownOptions::new().width(280.0).label("Missed bars"),
                );
            });
            ui.toggle(
                ids::alert_editor_sound(),
                editor.sound,
                "Play sound on trigger (Settings > Alert sound)",
            );
            ui.space(0.0, 4.0);
            ui.label_secondary("Webhook (optional)");
            ui.caption("Signed POST (HMAC-SHA-256) on trigger. The secret input shows mask bullets while typing and is stored only as a DPAPI-encrypted blob under app data secrets/; it is never shown in the workspace, logs, notifications or UIA value.");
            ui.text_input_with(
                ids::alert_editor_webhook_url(),
                TextInputOptions::new("https://example.com/hook")
                    .label("Webhook URL")
                    .fill(),
            );
            ui.row_centered(id("alert.editor.row.secret"), 8.0, |ui| {
                ui.text_input_with(
                    ids::alert_editor_webhook_secret(),
                    TextInputOptions::new("Webhook signing secret")
                        .label("Webhook secret (masked)")
                        .width(320.0),
                );
                let keep_hint = if editor.editing_id.is_some() {
                    "Leave blank to keep the stored secret; it is never displayed again."
                } else {
                    "Masked input; stored with Windows DPAPI and never written to the workspace or logs."
                };
                ui.caption(keep_hint);
            });
            if let Some(error) = &editor.error {
                ui.styled_text(error, TypeToken::Caption, theme.status.danger);
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("alert.editor.footer"), 8.0, |ui| {
                if editor.editing_id.is_some() {
                    ui.danger_button(ids::alert_editor_delete(), "Delete rule");
                }
                ui.spacer();
                ui.button(ids::alert_editor_cancel(), "Cancel");
                ui.primary_button(ids::alert_editor_save(), "Save rule");
            });
        },
    );
}

//! Alerts dialog, rule editor and notification center ids.

use super::*;

/// Alerts placeholder dialog ids.
pub fn dlg_alerts() -> Id {
    ochart_ui::id("dlg.alerts")
}

/// Alerts dialog close button.
pub fn alerts_close() -> Id {
    ochart_ui::id("alerts.close")
}

/// Alert editor modal id.
pub fn dlg_alert_editor() -> Id {
    ochart_ui::id("dlg.alert_editor")
}

/// Alert editor series picker.
pub fn alert_editor_series() -> Id {
    ochart_ui::id("alert.editor.series")
}

/// Alert editor trigger level input.
pub fn alert_editor_level() -> Id {
    ochart_ui::id("alert.editor.level")
}

/// Alert editor direction dropdown.
pub fn alert_editor_direction() -> Id {
    ochart_ui::id("alert.editor.direction")
}

/// Alert editor trigger mode dropdown.
pub fn alert_editor_mode() -> Id {
    ochart_ui::id("alert.editor.mode")
}

/// Alert editor missed-bar policy dropdown.
pub fn alert_editor_missed() -> Id {
    ochart_ui::id("alert.editor.missed")
}

/// Alert editor sound toggle.
pub fn alert_editor_sound() -> Id {
    ochart_ui::id("alert.editor.sound")
}

/// Alert editor webhook URL input.
pub fn alert_editor_webhook_url() -> Id {
    ochart_ui::id("alert.editor.webhook_url")
}

/// Alert editor webhook secret input (moved to DPAPI storage on save; never persisted in plaintext).
pub fn alert_editor_webhook_secret() -> Id {
    ochart_ui::id("alert.editor.webhook_secret")
}

/// Alert editor Save button.
pub fn alert_editor_save() -> Id {
    ochart_ui::id("alert.editor.save")
}

/// Alert editor Cancel button.
pub fn alert_editor_cancel() -> Id {
    ochart_ui::id("alert.editor.cancel")
}

/// Alert editor Delete button.
pub fn alert_editor_delete() -> Id {
    ochart_ui::id("alert.editor.delete")
}

/// Alerts dialog New rule button.
pub fn alerts_new() -> Id {
    ochart_ui::id("alerts.new")
}

/// Alerts dialog History button.
pub fn alerts_history() -> Id {
    ochart_ui::id("alerts.history")
}

/// Alerts dialog Notifications button.
pub fn alerts_notifications() -> Id {
    ochart_ui::id("alerts.notifications")
}

/// Alerts dialog tab strip.
pub fn alerts_tabs() -> Id {
    ochart_ui::id("alerts.tabs")
}

/// Alerts dialog rules tab body.
pub fn alerts_rules_tab() -> Id {
    ochart_ui::id("alerts.tab.rules")
}

/// Alerts dialog history tab body.
pub fn alerts_history_tab() -> Id {
    ochart_ui::id("alerts.tab.history")
}

/// Alerts dialog notifications tab body.
pub fn alerts_notifications_tab() -> Id {
    ochart_ui::id("alerts.tab.notifications")
}

/// Alerts dialog rule list container.
pub fn alerts_list() -> Id {
    ochart_ui::id("alerts.list")
}

/// Enable/disable toggle for rule `rule_id`.
pub fn alert_enable(rule_id: &str) -> Id {
    alerts_list().child(&format!("enable:{rule_id}"))
}

/// Edit button for rule `rule_id`.
pub fn alert_edit(rule_id: &str) -> Id {
    alerts_list().child(&format!("edit:{rule_id}"))
}

/// Delete button for rule `rule_id`.
pub fn alert_delete(rule_id: &str) -> Id {
    alerts_list().child(&format!("delete:{rule_id}"))
}

/// Re-arm button for an exhausted once rule `rule_id`.
pub fn alert_rearm(rule_id: &str) -> Id {
    alerts_list().child(&format!("rearm:{rule_id}"))
}

/// Clear history log button.
pub fn alert_history_clear() -> Id {
    ochart_ui::id("alerts.history.clear")
}

/// Mark all notifications read button.
pub fn notifications_read_all() -> Id {
    ochart_ui::id("notifications.read_all")
}

/// Clear notifications button.
pub fn notifications_clear() -> Id {
    ochart_ui::id("notifications.clear")
}

/// Notification list container.
pub fn notifications_list() -> Id {
    ochart_ui::id("notifications.list")
}

/// Capacity label for the Alerts dialog rule list.
pub fn alerts_count() -> Id {
    ochart_ui::id("alerts.count")
}

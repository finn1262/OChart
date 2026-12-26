//! Alerts acceptance tests: DPAPI secret store, rule editor/list/status UI, closed-bar-only
//! evaluation, once/every, missed policy, dedupe persistence across restart, signed local
//! webhook delivery + retry log, notification center/toast/native/beep, alert level line and
//! UI-thread probe counters.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use common::mocks::{RecordingNotifier, WebhookServer};
use common::{START_TIME_MS, TestApp, TestRoot, no_live_venues};
use ochart::alerts_ui::{
    AlertEditorState, AlertSecretStore, AlertWebhookOptions, DpapiSecretStore, TAB_HISTORY,
    TAB_NOTIFICATIONS, TAB_RULES, WebhookValidationState, WebhookValidator, delivery_summary,
};
use ochart::app::App;
use ochart::commands::{CMD_ALERTS, CMD_NOTIFICATIONS};
use ochart::ids;
use ochart::probe::BlockingProbe;
use ochart::state::{AppOptions, Dialog, FeedState};
use ochart_alerts::{
    AlertDirection, AlertLogKind, AlertMode, MissedPolicy, SecretStore,
    WEBHOOK_TIMESTAMP_TOLERANCE_MS, verify_webhook_signature_at,
};
use ochart_core::{ClosedBar, FormingBar, SeriesKey, Timeframe};
use ochart_render::DisplayItem;

const BARS: usize = 60;
const MINUTE: i64 = 60_000;

fn options_with(root: &TestRoot, notifier: &RecordingNotifier) -> AppOptions {
    AppOptions::headless(root.path())
        .with_demo_bars(BARS)
        .with_notifier(Box::new(notifier.clone()))
        .with_webhook_options(AlertWebhookOptions {
            backoff_base_ms: 10,
            max_attempts: 3,
            timeout_ms: 5_000,
        })
}

fn launch(root: &TestRoot, notifier: &RecordingNotifier) -> TestApp {
    let app = App::open(no_live_venues(options_with(root, notifier))).expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t
}

fn last_time_and_close(t: &TestApp) -> (i64, f64) {
    let chart = t.app.pane_chart(0).expect("chart");
    let last = chart.panes[0].series.bars.last().expect("last bar");
    (last.time(), last.close())
}

fn bar(time: i64, close: f64) -> ClosedBar {
    ClosedBar::new(time, close, close + 1.0, close - 1.0, close, 10.0).expect("valid bar")
}

fn forming(time: i64, close: f64) -> FormingBar {
    FormingBar::new(time, close, close + 2.0, close - 2.0, close, 5.0).expect("valid forming bar")
}

fn open_new_rule_editor(t: &mut TestApp) {
    t.click_id(ids::top_alerts());
    assert_eq!(t.app.dialog(), Some(Dialog::Alerts));
    t.click_id(ids::alerts_new());
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    assert!(t.app.alert_editor().is_some());
}

fn save_rule(t: &mut TestApp) {
    t.click_id(ids::alert_editor_save());
    t.frame();
    assert_eq!(
        t.app.dialog(),
        Some(Dialog::Alerts),
        "editor closes back to the Alerts dialog; error: {:?}",
        t.app.alert_editor().map(|editor| editor.error.clone())
    );
}

/// Waits for the background webhook validation + secret write of a saved rule to succeed.
fn wait_webhook_valid(t: &mut TestApp, rule_id: &str) {
    t.wait_until(Duration::from_secs(10), |app| {
        app.app.alert_webhook_state(rule_id) == Some(&WebhookValidationState::Valid)
    });
    t.frame();
}

fn close_alerts(t: &mut TestApp) {
    if t.app.dialog().is_some() {
        t.click_id(ids::alerts_close());
        t.frame();
    }
    assert_eq!(t.app.dialog(), None);
}

fn create_simple_rule(t: &mut TestApp, level: &str) -> String {
    open_new_rule_editor(t);
    t.set_text_input(ids::alert_editor_level(), level);
    save_rule(t);
    let id = t.app.alert_rules().last().expect("rule saved").id.clone();
    close_alerts(t);
    id
}

fn seed_baseline(t: &mut TestApp, close: f64) -> i64 {
    let (last_time, _) = last_time_and_close(t);
    let t0 = last_time + MINUTE;
    assert!(t.app.append_closed_bar(0, bar(t0, close)));
    t.frame();
    t0
}

fn folder_contains(dir: &Path, needle: &[u8]) -> Option<String> {
    if !dir.exists() {
        return None;
    }
    for entry in fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = folder_contains(&path, needle) {
                return Some(found);
            }
        } else if let Ok(bytes) = fs::read(&path)
            && bytes.windows(needle.len()).any(|window| window == needle)
        {
            return Some(path.display().to_string());
        }
    }
    None
}

#[test]
fn dpapi_secret_store_roundtrip_encrypts_plaintext() {
    let root = TestRoot::new();
    let dir = root.path().join("secrets");
    let store = DpapiSecretStore::new(dir.clone());
    assert_eq!(store.get_secret("missing"), None);
    assert!(!store.store("../escape", "x").is_ok());
    store.store("hook-key", "top-secret-value").expect("store");
    let blob = store.blob_path("hook-key").expect("blob path");
    assert!(blob.is_file());
    let cipher = fs::read(&blob).expect("read blob");
    assert!(!cipher.is_empty());
    assert!(
        !cipher
            .windows(b"top-secret-value".len())
            .any(|w| w == b"top-secret-value"),
        "DPAPI blob must not contain the plaintext"
    );
    assert_ne!(cipher, b"top-secret-value");
    assert_eq!(
        store.get_secret("hook-key").as_deref(),
        Some("top-secret-value")
    );
    assert!(store.contains("hook-key"));
    assert!(store.remove("hook-key"));
    assert_eq!(store.get_secret("hook-key"), None);
    assert!(!store.remove("hook-key"));
}

#[test]
fn alert_rule_editor_creates_edits_toggles_and_deletes_rule() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let mut t = launch(&root, &notifier);
    let (_, last_close) = last_time_and_close(&t);
    let default_level = format!("{last_close:.2}");

    // Open through the command registry as well (Ctrl+Shift+A / palette).
    assert!(t.app.run_command(CMD_ALERTS));
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::Alerts));
    assert!(t.semantics_text().contains("No alert rules yet"));
    t.click_id(ids::alerts_new());
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    let editor: AlertEditorState = t.app.alert_editor().cloned().expect("editor draft");
    assert_eq!(editor.series_index, 0);
    assert_eq!(editor.series_choices[0].venue, "DEMO");
    assert_eq!(editor.series_choices[0].symbol, "BTCUSD");
    assert_eq!(editor.series_choices[0].timeframe, "1m");
    assert_eq!(
        editor.level_text, default_level,
        "defaults to the last close"
    );
    assert!(editor.sound);
    assert!(t.semantics_text().contains("Bar-close alert"));
    assert!(t.semantics_text().contains("DPAPI"));

    t.set_text_input(ids::alert_editor_level(), "120.5");
    save_rule(&mut t);
    assert_eq!(t.app.alert_rules().len(), 1);
    let rule = &t.app.alert_rules()[0];
    assert_eq!(rule.id, "rule-1");
    assert_eq!(rule.level, 120.5);
    assert_eq!(rule.direction, AlertDirection::Above);
    assert_eq!(rule.mode, AlertMode::EveryCrossing);
    assert_eq!(rule.missed_policy, MissedPolicy::IgnoreMissed);
    assert!(rule.enabled);
    assert!(rule.sound);
    assert!(rule.webhook_url.is_none());
    let text = t.semantics_text();
    assert!(text.contains("rule-1"), "{text}");
    assert!(text.contains("Crosses above 120.50"), "{text}");
    assert!(text.contains("Armed"), "{text}");

    // Edit: level, direction, mode, missed policy, sound.
    t.click_id(ids::alert_edit("rule-1"));
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    t.set_text_input(ids::alert_editor_level(), "119");
    t.choose_dropdown(ids::alert_editor_direction(), 1);
    t.choose_dropdown(ids::alert_editor_mode(), 0);
    t.choose_dropdown(ids::alert_editor_missed(), 1);
    t.click_id(ids::alert_editor_sound());
    save_rule(&mut t);
    let rule = t.app.alert_rule("rule-1").expect("rule").clone();
    assert_eq!(rule.level, 119.0);
    assert_eq!(rule.direction, AlertDirection::Below);
    assert_eq!(rule.mode, AlertMode::Once);
    assert_eq!(rule.missed_policy, MissedPolicy::EvaluateMissed);
    assert!(!rule.sound);

    // Invalid level keeps the editor open with an error and never saves.
    t.click_id(ids::alert_edit("rule-1"));
    t.set_text_input(ids::alert_editor_level(), "not-a-number");
    t.click_id(ids::alert_editor_save());
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    assert!(t.app.alert_editor().and_then(|e| e.error.clone()).is_some());
    assert_eq!(t.app.alert_rule("rule-1").expect("rule").level, 119.0);
    t.click_id(ids::alert_editor_cancel());
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::Alerts));

    // Enable toggle via the switch.
    t.click_id(ids::alert_enable("rule-1"));
    assert!(!t.app.alert_rule("rule-1").expect("rule").enabled);
    t.click_id(ids::alert_enable("rule-1"));
    assert!(t.app.alert_rule("rule-1").expect("rule").enabled);

    // Delete from the rule list.
    t.click_id(ids::alert_delete("rule-1"));
    assert!(t.app.alert_rules().is_empty());
    assert!(t.semantics_text().contains("No alert rules yet"));
    close_alerts(&mut t);
}

#[test]
fn forming_bars_never_trigger_and_closed_bars_do() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let mut t = launch(&root, &notifier);
    t.app.set_sound(true);
    let rule_id = create_simple_rule(&mut t, "120");

    // Baseline (first closed bar only sets the baseline, never triggers).
    let t0 = seed_baseline(&mut t, 110.0);
    assert_eq!(t.app.alert_status(&rule_id).unwrap().trigger_count, 0);
    assert!(t.app.alert_notifications().is_empty());

    // A forming bar trading well above the level is provisional: no trigger, no log entry.
    assert!(t.app.apply_forming_bar(0, forming(t0 + MINUTE, 130.0)));
    t.frame();
    assert!(t.app.pane_forming(0).is_some());
    assert_eq!(t.app.alert_status(&rule_id).unwrap().trigger_count, 0);
    assert!(t.app.alert_notifications().is_empty());
    assert!(t.app.alert_log().is_empty());
    assert!(notifier.notifications().is_empty());
    // The forming bar did not enter closed history.
    assert_eq!(t.app.pane_bar_count(0), BARS + 1);

    // The closed bar replaces the forming bar and triggers exactly once.
    assert!(t.app.append_closed_bar(0, bar(t0 + MINUTE, 130.0)));
    t.frame();
    assert_eq!(t.app.pane_forming(0), None, "closed bar finalizes forming");
    let status = t.app.alert_status(&rule_id).unwrap();
    assert_eq!(status.trigger_count, 1);
    assert_eq!(status.last_bar_time, Some(t0 + MINUTE));
    assert_eq!(t.app.alert_log().len(), 1);
    assert_eq!(t.app.alert_log()[0].kind, AlertLogKind::Triggered);
    assert_eq!(t.app.alert_notifications().len(), 1);
    assert_eq!(notifier.notifications().len(), 1, "native notification");
    assert_eq!(
        notifier.beep_count(),
        1,
        "beep when rule sound + global alert sound are on"
    );

    // Duplicate closed bar (same open time) is rejected by the pane and never re-triggers.
    assert!(!t.app.append_closed_bar(0, bar(t0 + MINUTE, 131.0)));
    t.frame();
    assert_eq!(t.app.alert_status(&rule_id).unwrap().trigger_count, 1);

    // The toast + notification center + history tab reflect the trigger.
    let text = t.semantics_text();
    assert!(
        text.contains("Alert: DEMO:BTCUSD 1m crosses above 120.00"),
        "{text}"
    );
    assert!(text.contains("View"), "alert toast offers a View action");
    assert_eq!(t.app.unread_notifications(), 1);
    t.click_id(ids::top_notifications());
    assert_eq!(t.app.dialog(), Some(Dialog::Alerts));
    assert_eq!(t.app.alert_tab(), TAB_NOTIFICATIONS);
    assert_eq!(t.app.unread_notifications(), 0);
    let text = t.semantics_text();
    assert!(text.contains("Read | Alert:"), "{text}");
    assert!(text.contains("close 130 crossed above 120"), "{text}");
    // History tab shows the redacted entry.
    t.click_id(ids::alerts_tabs().child("tab#1"));
    t.frame();
    assert_eq!(t.app.alert_tab(), TAB_HISTORY);
    let text = t.semantics_text();
    assert!(text.contains("rule-1"), "{text}");
    assert!(text.contains("Triggered"), "{text}");
    close_alerts(&mut t);
}

#[test]
fn once_mode_exhausts_until_rearmed_every_mode_triggers_each_crossing() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let mut t = launch(&root, &notifier);
    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "50");
    t.choose_dropdown(ids::alert_editor_mode(), 0); // Once
    save_rule(&mut t);
    close_alerts(&mut t);

    let t0 = seed_baseline(&mut t, 40.0);
    assert!(t.app.append_closed_bar(0, bar(t0 + MINUTE, 60.0)));
    assert!(t.app.append_closed_bar(0, bar(t0 + 2 * MINUTE, 40.0)));
    assert!(t.app.append_closed_bar(0, bar(t0 + 3 * MINUTE, 60.0)));
    t.frame();
    let status = t.app.alert_status("rule-1").unwrap();
    assert_eq!(status.trigger_count, 1, "once mode fires only once");
    assert!(status.once_triggered);

    // The list shows the exhausted status and a Re-arm button.
    t.click_id(ids::top_alerts());
    let text = t.semantics_text();
    assert!(
        text.contains("Once triggered - re-arm to use again"),
        "{text}"
    );
    t.click_id(ids::alert_rearm("rule-1"));
    t.frame();
    assert!(!t.app.alert_status("rule-1").unwrap().once_triggered);
    close_alerts(&mut t);

    assert!(t.app.append_closed_bar(0, bar(t0 + 4 * MINUTE, 40.0)));
    assert!(t.app.append_closed_bar(0, bar(t0 + 5 * MINUTE, 60.0)));
    t.frame();
    assert_eq!(t.app.alert_status("rule-1").unwrap().trigger_count, 2);
    assert_eq!(notifier.notifications().len(), 2);

    // EveryCrossing on a fresh root triggers on each crossing.
    let root2 = TestRoot::new();
    let notifier2 = RecordingNotifier::new();
    let mut t2 = launch(&root2, &notifier2);
    open_new_rule_editor(&mut t2);
    t2.set_text_input(ids::alert_editor_level(), "50");
    // default mode is Every crossing
    save_rule(&mut t2);
    close_alerts(&mut t2);
    let t0 = seed_baseline(&mut t2, 40.0);
    for (offset, close) in [(1, 60.0), (2, 40.0), (3, 60.0), (4, 40.0), (5, 60.0)] {
        assert!(
            t2.app
                .append_closed_bar(0, bar(t0 + offset * MINUTE, close))
        );
    }
    t2.frame();
    assert_eq!(t2.app.alert_status("rule-1").unwrap().trigger_count, 3);
    assert_eq!(notifier2.notifications().len(), 3);
}

#[test]
fn missed_bar_policy_ignore_versus_evaluate() {
    for (mode_index, expect_trigger) in [(0usize, false), (1usize, true)] {
        let root = TestRoot::new();
        let notifier = RecordingNotifier::new();
        let mut t = launch(&root, &notifier);
        open_new_rule_editor(&mut t);
        t.set_text_input(ids::alert_editor_level(), "100");
        t.choose_dropdown(ids::alert_editor_missed(), mode_index);
        save_rule(&mut t);
        close_alerts(&mut t);
        let t0 = seed_baseline(&mut t, 90.0);
        // Gap: five interval steps after the baseline, closing above the level.
        assert!(t.app.append_closed_bar(0, bar(t0 + 5 * MINUTE, 110.0)));
        t.frame();
        let status = t.app.alert_status("rule-1").unwrap();
        if expect_trigger {
            assert_eq!(
                status.trigger_count, 1,
                "EvaluateMissed triggers across the gap"
            );
            assert!(
                t.app
                    .alert_log()
                    .iter()
                    .all(|entry| entry.kind != AlertLogKind::MissedOffline)
            );
        } else {
            assert_eq!(status.trigger_count, 0, "IgnoreMissed skips the gap");
            assert!(
                t.app
                    .alert_log()
                    .iter()
                    .any(|entry| entry.kind == AlertLogKind::MissedOffline)
            );
            assert!(notifier.notifications().is_empty());
        }
    }
}

#[test]
fn webhook_secret_stays_out_of_workspace_logs_and_delivery_is_signed_once() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let server = WebhookServer::start(&[200]);
    let mut t = launch(&root, &notifier);
    t.app.set_local_webhook_opt_in(true);

    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "100");
    t.set_text_input(ids::alert_editor_webhook_url(), &server.url);
    t.set_text_input(ids::alert_editor_webhook_secret(), "s3cr3t-webhook-key");
    save_rule(&mut t);
    // The rule is saved immediately; the DPAPI secret write + SSRF validation finish on the
    // `ochart-alert-save` worker. The worker may already have validated the secret by the
    // time the click handler returns, so accept Pending or Valid here (never Failed/Invalid),
    // then wait deterministically for Valid below.
    let state = t.app.alert_webhook_state("rule-1").cloned();
    assert!(
        matches!(
            state,
            Some(WebhookValidationState::Pending | WebhookValidationState::Valid)
        ),
        "webhook validation must be Pending or Valid right after save, got {state:?}"
    );
    wait_webhook_valid(&mut t, "rule-1");
    close_alerts(&mut t);
    let rule = t.app.alert_rule("rule-1").expect("rule").clone();
    assert_eq!(rule.webhook_url.as_deref(), Some(server.url.as_str()));
    assert_eq!(rule.webhook_secret_id.as_deref(), Some("rule-1-webhook"));
    let blob = root.path().join("secrets").join("rule-1-webhook.bin");
    assert!(blob.is_file(), "DPAPI blob stored under app data secrets/");
    let blob_bytes = fs::read(&blob).unwrap();
    assert!(!blob_bytes.windows(19).any(|w| w == b"s3cr3t-webhook-key"));
    assert_eq!(
        DpapiSecretStore::new(root.path().join("secrets"))
            .get_secret("rule-1-webhook")
            .as_deref(),
        Some("s3cr3t-webhook-key")
    );

    let t0 = seed_baseline(&mut t, 90.0);
    assert!(t.app.append_closed_bar(0, bar(t0 + MINUTE, 110.0)));
    t.frame();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app
            .alert_log()
            .iter()
            .any(|entry| entry.kind == AlertLogKind::Triggered && !entry.delivery.is_empty())
    });
    let entry = t.app.alert_log().last().expect("log entry").clone();
    assert_eq!(entry.kind, AlertLogKind::Triggered);
    assert!(entry.delivery[0].outcome.is_success());
    assert_eq!(entry.delivery.len(), 1);
    assert_eq!(
        server.count(),
        1,
        "exactly one webhook request per eligible bar"
    );

    // Verify HMAC signature and payload on the recorded HTTP request.
    let request = server.snapshot().remove(0);
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/hook");
    let timestamp = request
        .header("X-OChart-Timestamp")
        .expect("timestamp header");
    let signature = request
        .header("X-OChart-Signature")
        .expect("signature header");
    assert!(signature.starts_with("sha256="));
    let ts_ms: i64 = timestamp.parse().expect("numeric timestamp");
    verify_webhook_signature_at(
        "s3cr3t-webhook-key",
        timestamp,
        signature,
        &request.body,
        ts_ms,
        WEBHOOK_TIMESTAMP_TOLERANCE_MS,
    )
    .expect("valid HMAC-SHA-256 webhook signature");
    let body = String::from_utf8(request.body.clone()).expect("json body");
    assert!(body.contains("\"event\":\"alert_triggered\""));
    assert!(body.contains("\"rule_id\":\"rule-1\""));
    assert!(body.contains("\"bar_time\":"));
    assert!(!body.contains("s3cr3t-webhook-key"));
    assert!(!body.contains(&server.url));
    let _ = ts_ms;

    // Persist the workspace + alert sidecar and prove the secret is nowhere on disk as plaintext.
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    assert!(root.workspace_dir().join("alert-state.json").is_file());
    let leaked = folder_contains(root.path(), b"s3cr3t-webhook-key");
    assert_eq!(leaked, None, "secret plaintext leaked into {leaked:?}");
    let state = fs::read_to_string(root.workspace_dir().join("alert-state.json")).unwrap();
    assert!(state.contains("rule-1-webhook"));
    assert!(!state.contains("s3cr3t-webhook-key"));
    // UI text (log, history tab, toasts, notifications) never shows the secret or URL.
    t.click_id(ids::top_notifications());
    t.click_id(ids::alerts_tabs().child("tab#1"));
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("delivered (HTTP 200)"), "{text}");
    assert!(!text.contains("s3cr3t-webhook-key"));
    assert!(
        !text.contains(&server.url),
        "webhook URL must not appear in the history log"
    );
    assert!(!delivery_summary(&entry).contains(&server.url));
    close_alerts(&mut t);

    // Restart: state, rule, dedupe key and delivery log survive; replaying the same closed bar
    // neither re-triggers nor re-delivers.
    drop(t);
    let mut t2 = launch(&root, &notifier);
    assert_eq!(t2.app.alert_rules().len(), 1);
    assert_eq!(t2.app.alert_rules()[0].level, 100.0);
    let trigger_count = t2.app.alert_status("rule-1").unwrap().trigger_count;
    assert_eq!(trigger_count, 1);
    let triggered_before = t2
        .app
        .alert_log()
        .iter()
        .filter(|entry| entry.kind == AlertLogKind::Triggered)
        .count();
    assert_eq!(triggered_before, 1);
    assert!(
        t2.app
            .alert_log()
            .iter()
            .any(|entry| !entry.delivery.is_empty())
    );
    assert!(
        t2.app.alert_notifications().is_empty(),
        "restart does not replay notifications"
    );

    // Re-deliver the same closed bar (same open time) to the restarted engine: suppressed.
    let (demo_last, _) = last_time_and_close(&t2);
    let replay_time = t0 + MINUTE;
    assert!(replay_time > demo_last);
    assert!(t2.app.append_closed_bar(0, bar(replay_time, 111.0)));
    t2.frame();
    for _ in 0..40 {
        t2.advance_ms(10);
        t2.frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(t2.app.alert_status("rule-1").unwrap().trigger_count, 1);
    assert_eq!(
        t2.app
            .alert_log()
            .iter()
            .filter(|entry| entry.kind == AlertLogKind::Triggered)
            .count(),
        1
    );
    assert_eq!(server.count(), 1, "no duplicate webhook after restart");
    assert!(
        t2.app
            .alert_log()
            .iter()
            .any(|entry| entry.kind == AlertLogKind::SuppressedDuplicate)
    );
    // The webhook secret is still readable after restart and re-delivers for a NEW crossing.
    assert!(
        t2.app
            .append_closed_bar(0, bar(replay_time + 2 * MINUTE, 90.0))
    );
    assert!(
        t2.app
            .append_closed_bar(0, bar(replay_time + 3 * MINUTE, 120.0))
    );
    t2.frame();
    t2.wait_until(Duration::from_secs(10), |app| {
        app.app.alert_status("rule-1").unwrap().trigger_count == 2
            && app
                .app
                .alert_log()
                .iter()
                .filter(|entry| entry.kind == AlertLogKind::Triggered && !entry.delivery.is_empty())
                .count()
                == 2
    });
    assert_eq!(server.count(), 2);
}

#[test]
fn webhook_retries_are_logged_and_ssrf_opt_in_controls_local_targets() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let server = WebhookServer::start(&[500, 500, 200]);
    let mut t = launch(&root, &notifier);
    // A local URL is rejected while the explicit local-endpoint opt-in is off.
    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "100");
    t.set_text_input(ids::alert_editor_webhook_url(), &server.url);
    t.set_text_input(ids::alert_editor_webhook_secret(), "retry-secret");
    t.click_id(ids::alert_editor_save());
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    assert!(t.app.alert_rules().is_empty());
    let error = t
        .app
        .alert_editor()
        .and_then(|e| e.error.clone())
        .unwrap_or_default();
    assert!(error.contains("Webhook URL rejected"), "{error}");
    assert!(!error.contains("retry-secret"));
    t.click_id(ids::alert_editor_cancel());
    t.frame();
    close_alerts(&mut t);

    // With the explicit opt-in the same local URL is accepted and the rule saves.
    t.app.set_local_webhook_opt_in(true);
    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "100");
    t.set_text_input(ids::alert_editor_webhook_url(), &server.url);
    t.set_text_input(ids::alert_editor_webhook_secret(), "retry-secret");
    save_rule(&mut t);
    wait_webhook_valid(&mut t, "rule-1");
    close_alerts(&mut t);

    let t0 = seed_baseline(&mut t, 90.0);
    assert!(t.app.append_closed_bar(0, bar(t0 + MINUTE, 110.0)));
    t.frame();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app
            .alert_log()
            .iter()
            .any(|entry| entry.kind == AlertLogKind::Triggered && entry.delivery.len() == 3)
    });
    assert_eq!(server.count(), 3, "two 5xx responses are retried once each");
    let entry = t.app.alert_log().last().unwrap().clone();
    let summary = delivery_summary(&entry);
    assert!(summary.contains("attempt 1: HTTP 500"), "{summary}");
    assert!(summary.contains("attempt 2: HTTP 500"), "{summary}");
    assert!(
        summary.contains("attempt 3: delivered (HTTP 200)"),
        "{summary}"
    );
    assert!(!summary.contains("retry-secret"));

    // Toggling the local-endpoint opt-in off blocks delivery before any network attempt.
    t.app.set_local_webhook_opt_in(false);
    let before = server.count();
    // Rule has no baseline-conflict: cross below then above again.
    assert!(t.app.append_closed_bar(0, bar(t0 + 2 * MINUTE, 90.0)));
    assert!(t.app.append_closed_bar(0, bar(t0 + 3 * MINUTE, 110.0)));
    t.frame();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app
            .alert_log()
            .iter()
            .filter(|entry| entry.kind == AlertLogKind::Triggered)
            .count()
            == 2
            && app
                .app
                .alert_log()
                .iter()
                .rev()
                .find(|entry| entry.kind == AlertLogKind::Triggered)
                .is_some_and(|entry| !entry.delivery.is_empty())
    });
    assert_eq!(
        server.count(),
        before,
        "blocked URL never touches the network"
    );
    let blocked = t
        .app
        .alert_log()
        .iter()
        .rev()
        .find(|e| e.kind == AlertLogKind::Triggered)
        .unwrap();
    let summary = delivery_summary(blocked);
    assert!(summary.contains("blocked:"), "{summary}");
    assert!(!summary.contains("retry-secret"));
}

#[test]
fn native_notification_and_beep_follow_rule_and_global_sound_switches() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let mut t = launch(&root, &notifier);
    assert!(!t.app.settings().sound);
    let rule_id = create_simple_rule(&mut t, "100");
    assert!(t.app.alert_rule(&rule_id).unwrap().sound);
    let t0 = seed_baseline(&mut t, 90.0);
    assert!(t.app.append_closed_bar(0, bar(t0 + MINUTE, 110.0)));
    t.frame();
    assert_eq!(
        notifier.notifications().len(),
        1,
        "native notification always fires"
    );
    assert_eq!(
        notifier.beep_count(),
        0,
        "no beep while global Alert sound is off"
    );

    // Turn Alert sound on through Settings, then cross again.
    t.click_id(ids::top_settings());
    t.click_id(ids::settings_sound());
    t.click_id(ids::settings_done());
    assert!(t.app.settings().sound);
    assert!(t.app.append_closed_bar(0, bar(t0 + 2 * MINUTE, 90.0)));
    assert!(t.app.append_closed_bar(0, bar(t0 + 3 * MINUTE, 110.0)));
    t.frame();
    assert_eq!(notifier.notifications().len(), 2);
    assert_eq!(notifier.beep_count(), 1);

    // Rule-level sound off: native notification still fires, no beep.
    t.click_id(ids::top_alerts());
    t.click_id(ids::alert_edit(&rule_id));
    t.click_id(ids::alert_editor_sound());
    save_rule(&mut t);
    close_alerts(&mut t);
    assert!(!t.app.alert_rule(&rule_id).unwrap().sound);
    assert!(t.app.append_closed_bar(0, bar(t0 + 4 * MINUTE, 90.0)));
    assert!(t.app.append_closed_bar(0, bar(t0 + 5 * MINUTE, 110.0)));
    t.frame();
    assert_eq!(notifier.notifications().len(), 3);
    assert_eq!(notifier.beep_count(), 1);

    // Notification center lists every trigger and marks them read when opened.
    assert_eq!(t.app.alert_notifications().len(), 3);
    assert_eq!(t.app.unread_notifications(), 3);
    assert!(t.app.run_command(CMD_NOTIFICATIONS));
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::Alerts));
    assert_eq!(t.app.alert_tab(), TAB_NOTIFICATIONS);
    assert_eq!(t.app.unread_notifications(), 0);
    let text = t.semantics_text();
    assert!(text.contains("Read | Alert:"), "{text}");
    t.click_id(ids::notifications_clear());
    assert!(t.app.alert_notifications().is_empty());
    close_alerts(&mut t);
}

#[test]
fn webhook_delivery_worker_keeps_ui_thread_clear_and_probe_stays_green() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let server = WebhookServer::start(&[200]);
    let probe = std::sync::Arc::new(BlockingProbe::new());
    let options = AppOptions::headless(root.path())
        .with_demo_bars(BARS)
        .with_notifier(Box::new(notifier.clone()))
        .with_work_hook(probe.clone())
        .with_webhook_options(AlertWebhookOptions {
            backoff_base_ms: 10,
            max_attempts: 3,
            timeout_ms: 5_000,
        });
    let app = App::open(no_live_venues(options)).expect("open");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t.app.set_local_webhook_opt_in(true);
    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "100");
    t.set_text_input(ids::alert_editor_webhook_url(), &server.url);
    t.set_text_input(ids::alert_editor_webhook_secret(), "probe-secret");
    save_rule(&mut t);
    wait_webhook_valid(&mut t, "rule-1");
    close_alerts(&mut t);
    assert!(
        probe.alert_save_calls() >= 1,
        "webhook validation + DPAPI secret write ran on the save worker"
    );
    let t0 = seed_baseline(&mut t, 90.0);
    assert!(t.app.append_closed_bar(0, bar(t0 + MINUTE, 110.0)));
    t.frame();
    // While the delivery runs, ticking/framing must not block or perform network I/O on the UI.
    let started = std::time::Instant::now();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app
            .alert_log()
            .iter()
            .any(|entry| entry.kind == AlertLogKind::Triggered && !entry.delivery.is_empty())
    });
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        probe.alert_delivery_calls() >= 1,
        "delivery ran on the worker hook"
    );
    assert_eq!(
        probe.violations(),
        0,
        "no data/webhook work ran on the UI thread"
    );
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    assert!(root.workspace_dir().join("alert-state.json").is_file());
    assert!(
        probe.persistence_calls() > 0,
        "sidecar save ran on the persistence worker"
    );
}

#[test]
fn alert_level_line_is_drawn_for_active_series_rules() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let mut t = launch(&root, &notifier);
    let (_, last_close) = last_time_and_close(&t);
    let level = format!("{:.2}", last_close);
    let rule_id = create_simple_rule(&mut t, &level);
    t.frame();
    let output = t.output();
    let has_alert_tag = output.display_list.items.iter().any(|item| {
        matches!(item, DisplayItem::Text { text, .. } if text.contains(&format!("ALERT {rule_id}")))
    });
    assert!(
        has_alert_tag,
        "alert level tag for the active series is drawn on the chart"
    );
    let has_alert_line = output.display_list.items.iter().any(|item| {
        matches!(item, DisplayItem::Line { color, .. } if (color.r, color.g, color.b) == (0xF2, 0xB5, 0x44))
    });
    assert!(
        has_alert_line,
        "alert level line uses the chart alert color"
    );
    // Rendering succeeds and includes the level overlay pixels.
    let image = t.render();
    let count = image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] == 0xF2 && px[1] == 0xB5 && px[2] == 0x44)
        .count();
    assert!(count > 0, "rendered frame contains alert color pixels");
    // Disabling the rule keeps a muted line/tag (never the alert colour) and stops evaluation.
    t.click_id(ids::top_alerts());
    t.click_id(ids::alert_enable(&rule_id));
    close_alerts(&mut t);
    t.frame();
    assert!(!t.app.alert_rule(&rule_id).unwrap().enabled);
    let output = t.output();
    assert!(
        !output.display_list.items.iter().any(|item| {
            matches!(item, DisplayItem::Line { color, .. } if (color.r, color.g, color.b) == (0xF2, 0xB5, 0x44))
        }),
        "disabled rule line must not use the alert colour"
    );
    let muted_tag_color = output
        .display_list
        .items
        .iter()
        .find_map(|item| match item {
            DisplayItem::Text { text, color, .. } if text.contains(&format!("ALERT {rule_id}")) => {
                Some(*color)
            }
            _ => None,
        });
    let muted_color = muted_tag_color.expect("disabled rule still draws a muted level tag");
    assert_ne!(muted_color, ochart_render::Color::rgb(0xF2, 0xB5, 0x44));
    let image = t.render();
    let alert_pixels = image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] == 0xF2 && px[1] == 0xB5 && px[2] == 0x44)
        .count();
    assert_eq!(
        alert_pixels, 0,
        "disabled rule must not render alert-coloured pixels"
    );
}

#[test]
fn alert_series_picker_lists_pane_series() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let mut t = launch(&root, &notifier);
    t.app
        .set_layout_mode(ochart::state::LayoutMode::TwoVertical);
    t.wait_ready();
    t.app.set_active_pane(1);
    open_new_rule_editor(&mut t);
    let editor = t.app.alert_editor().cloned().unwrap();
    assert!(editor.series_choices.len() >= 2);
    assert_eq!(
        editor.series_choices[0].symbol, "ETHUSD",
        "active pane series is the default"
    );
    assert!(
        editor
            .series_choices
            .iter()
            .any(|choice| choice.symbol == "BTCUSD")
    );
    t.choose_dropdown(ids::alert_editor_series(), 1);
    t.set_text_input(ids::alert_editor_level(), "2500");
    save_rule(&mut t);
    let rule = &t.app.alert_rules()[0];
    assert_eq!(
        rule.series.symbol, "BTCUSD",
        "second pane's series was chosen"
    );
    let key = SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).unwrap();
    assert!(rule.series.matches_series(&key));
    let _ = START_TIME_MS;
}

#[test]
fn corrupt_alert_state_is_quarantined_with_visible_warning() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    fs::create_dir_all(root.workspace_dir()).unwrap();
    fs::write(
        root.workspace_dir().join("alert-state.json"),
        b"{not valid json",
    )
    .unwrap();
    let mut t = launch(&root, &notifier);
    t.frame();
    assert!(
        root.workspace_dir()
            .join("alert-state.json.corrupt")
            .is_file()
    );
    assert!(!root.workspace_dir().join("alert-state.json").exists());
    assert!(
        t.app
            .load_warnings()
            .iter()
            .any(|w| w.contains("alert state"))
    );
    assert!(t.app.recovery_notice().is_some());
    assert!(t.app.alert_rules().is_empty());
    let _ = TAB_RULES;
    let _ = FeedState::Live;
}

#[test]
fn webhook_secret_input_is_masked_and_never_exposed_in_semantics_ui_or_debug() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let server = WebhookServer::start(&[200]);
    let mut t = launch(&root, &notifier);
    t.app.set_local_webhook_opt_in(true);
    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "100");
    t.set_text_input(ids::alert_editor_webhook_url(), &server.url);
    t.set_text_input(ids::alert_editor_webhook_secret(), "TopSecret123");
    t.frame();
    let editor = t.app.alert_editor().expect("editor draft");
    assert_eq!(editor.webhook_secret, "TopSecret123");
    let debug = format!("{editor:?}");
    assert!(
        !debug.contains("TopSecret123"),
        "Debug leaked secret: {debug}"
    );
    assert!(debug.contains("<redacted>"), "{debug}");

    // Semantics value, UIA value and display list only ever contain mask bullets.
    let mask = "\u{2022}".repeat("TopSecret123".chars().count());
    let node = t
        .node(ids::alert_editor_webhook_secret())
        .expect("secret field node");
    assert_eq!(node.name, "Webhook secret (masked)");
    assert_eq!(node.value.as_deref(), Some(mask.as_str()));
    let tree = t.app.uia_tree().expect("uia tree");
    let uia_node = tree
        .node(ids::alert_editor_webhook_secret().raw())
        .expect("uia secret node");
    assert_eq!(uia_node.value_text(), mask);
    assert!(!t.semantics_text().contains("TopSecret123"));
    assert!(!t.output().display_list.items.iter().any(|item| {
        matches!(item, DisplayItem::Text { text, .. } if text.contains("TopSecret123"))
    }));

    // Masked edit mapping: typed characters append, backspace removes, bullets are not data.
    let mut draft = String::from("abc");
    let old = ochart::alerts_ui::masked_secret(&draft);
    ochart::alerts_ui::apply_masked_secret_edit(&mut draft, &old, "\u{2022}\u{2022}\u{2022}X");
    assert_eq!(draft, "abcX");
    let old = ochart::alerts_ui::masked_secret(&draft);
    ochart::alerts_ui::apply_masked_secret_edit(&mut draft, &old, "\u{2022}\u{2022}\u{2022}");
    assert_eq!(draft, "abc");

    // UIA SetValue replaces the key through the mask, and Save stores the real secret.
    assert!(
        t.app
            .dispatch_uia_request(ochart_platform::uia::UiaActionRequest::set_value(
                ids::alert_editor_webhook_secret().raw(),
                "RotatedSecret9",
            ))
    );
    t.frame();
    assert_eq!(
        t.app.alert_editor().unwrap().webhook_secret,
        "RotatedSecret9"
    );
    let mask2 = "\u{2022}".repeat("RotatedSecret9".chars().count());
    let node = t.node(ids::alert_editor_webhook_secret()).unwrap();
    assert_eq!(node.value.as_deref(), Some(mask2.as_str()));
    assert!(!t.semantics_text().contains("RotatedSecret9"));
    t.click_id(ids::alert_editor_save());
    t.frame();
    assert_eq!(
        t.app.dialog(),
        Some(Dialog::Alerts),
        "editor error: {:?}",
        t.app.alert_editor().and_then(|e| e.error.clone())
    );
    wait_webhook_valid(&mut t, "rule-1");
    assert_eq!(
        t.app
            .alert_rule("rule-1")
            .unwrap()
            .webhook_secret_id
            .as_deref(),
        Some("rule-1-webhook")
    );
    let stored = DpapiSecretStore::new(root.path().join("secrets")).get_secret("rule-1-webhook");
    assert_eq!(stored.as_deref(), Some("RotatedSecret9"));
    assert_eq!(folder_contains(root.path(), b"TopSecret123"), None);
    assert_eq!(folder_contains(root.path(), b"RotatedSecret9"), None);

    // The stored (rotated) secret signs a real delivery after the rule triggers.
    close_alerts(&mut t);
    let t0 = seed_baseline(&mut t, 90.0);
    assert!(t.app.append_closed_bar(0, bar(t0 + MINUTE, 110.0)));
    t.frame();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app
            .alert_log()
            .iter()
            .any(|entry| entry.kind == AlertLogKind::Triggered && !entry.delivery.is_empty())
    });
    assert_eq!(server.count(), 1);
    let request = server.snapshot().remove(0);
    let timestamp = request.header("X-OChart-Timestamp").expect("timestamp");
    let signature = request.header("X-OChart-Signature").expect("signature");
    ochart_alerts::verify_webhook_signature_at(
        "RotatedSecret9",
        timestamp,
        signature,
        &request.body,
        timestamp.parse().unwrap(),
        ochart_alerts::WEBHOOK_TIMESTAMP_TOLERANCE_MS,
    )
    .expect("delivery signed with the rotated secret");
}

#[test]
fn oversized_alert_state_is_quarantined_without_being_loaded() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    fs::create_dir_all(root.workspace_dir()).unwrap();
    let huge = vec![b' '; (ochart::alerts_ui::MAX_ALERT_STATE_BYTES + 16) as usize];
    fs::write(root.workspace_dir().join("alert-state.json"), &huge).unwrap();
    let mut t = launch(&root, &notifier);
    t.frame();
    assert!(
        root.workspace_dir()
            .join("alert-state.json.corrupt")
            .is_file()
    );
    assert!(!root.workspace_dir().join("alert-state.json").exists());
    assert!(
        t.app
            .load_warnings()
            .iter()
            .any(|warning| warning.contains("too large"))
    );
    assert!(t.app.recovery_notice().is_some());
    assert!(t.app.alert_rules().is_empty());
}

/// Gate that keeps the injected slow validator blocked until the test releases it.
#[derive(Default)]
struct SlowGate {
    released: Mutex<bool>,
    ready: Condvar,
}

/// Releases the gate on drop (including test panics) so the save worker can always exit and
/// `App::shutdown` can never deadlock on a blocked validator.
struct ReleaseGateOnDrop(Arc<SlowGate>);

impl Drop for ReleaseGateOnDrop {
    fn drop(&mut self) {
        self.0.release();
    }
}

impl SlowGate {
    fn new() -> Self {
        Self::default()
    }

    fn block(&self) {
        let mut released = self.released.lock().expect("gate lock");
        while !*released {
            released = self.ready.wait(released).expect("gate wait");
        }
    }

    fn release(&self) {
        *self.released.lock().expect("gate lock") = true;
        self.ready.notify_all();
    }
}

struct SlowValidator {
    fail: AtomicBool,
    block_first: AtomicBool,
    gate: Arc<SlowGate>,
    calls: Mutex<Vec<(ThreadId, String)>>,
}

impl SlowValidator {
    fn new(gate: Arc<SlowGate>) -> Self {
        Self {
            fail: AtomicBool::new(true),
            block_first: AtomicBool::new(true),
            gate,
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<(ThreadId, String)> {
        self.calls.lock().expect("calls").clone()
    }
}

impl WebhookValidator for SlowValidator {
    fn validate(&self, url: &str, _allow_local: bool) -> Result<(), String> {
        self.calls
            .lock()
            .expect("calls")
            .push((std::thread::current().id(), url.to_owned()));
        // Capture the scripted outcome at call start so a test can flip `fail` while this
        // call is blocked (a later queued save then sees the new outcome).
        let fail = self.fail.load(Ordering::SeqCst);
        if self.block_first.swap(false, Ordering::SeqCst) {
            self.gate.block();
        }
        if fail {
            Err(String::from(
                "webhook host 'slow.invalid' could not be resolved",
            ))
        } else {
            Ok(())
        }
    }
}

struct RecordingSecretStore {
    blobs: Mutex<BTreeMap<String, String>>,
    calls: Mutex<Vec<(&'static str, String, ThreadId)>>,
}

impl RecordingSecretStore {
    fn new() -> Self {
        Self {
            blobs: Mutex::new(BTreeMap::new()),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<(&'static str, String, ThreadId)> {
        self.calls.lock().expect("calls").clone()
    }

    fn count(&self, op: &'static str, id: &str) -> usize {
        self.calls()
            .iter()
            .filter(|(kind, call_id, _)| *kind == op && call_id == id)
            .count()
    }
}

impl AlertSecretStore for RecordingSecretStore {
    fn contains(&self, id: &str) -> bool {
        self.calls.lock().expect("calls").push((
            "contains",
            id.to_owned(),
            std::thread::current().id(),
        ));
        self.blobs.lock().expect("blobs").contains_key(id)
    }

    fn store(&self, id: &str, plaintext: &str) -> Result<(), String> {
        self.calls.lock().expect("calls").push((
            "store",
            id.to_owned(),
            std::thread::current().id(),
        ));
        self.blobs
            .lock()
            .expect("blobs")
            .insert(id.to_owned(), plaintext.to_owned());
        Ok(())
    }

    fn remove(&self, id: &str) -> bool {
        self.calls.lock().expect("calls").push((
            "remove",
            id.to_owned(),
            std::thread::current().id(),
        ));
        self.blobs.lock().expect("blobs").remove(id).is_some()
    }
}

fn assert_secret_calls_off_ui_thread(store: &RecordingSecretStore, ui_thread: ThreadId) {
    for (op, id, thread) in store.calls() {
        assert_ne!(
            thread, ui_thread,
            "secret-store op {op}({id}) must never run on the UI thread"
        );
    }
}

fn wait_secret_op(t: &mut TestApp, store: &RecordingSecretStore, op: &'static str, id: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        t.frame();
        if store.count(op, id) > 0 {
            return;
        }
        if Instant::now() > deadline {
            panic!(
                "secret-store op {op}({id}) did not run on the worker; calls={:?}",
                store.calls()
            );
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

fn wait_webhook_invalid(t: &mut TestApp, rule_id: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        t.frame();
        if let Some(WebhookValidationState::Invalid(reason)) = t.app.alert_webhook_state(rule_id) {
            let reason = reason.clone();
            t.frame();
            return reason;
        }
        if Instant::now() > deadline {
            panic!(
                "webhook for {rule_id} did not become invalid; state={:?}",
                t.app.alert_webhook_state(rule_id)
            );
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn alert_webhook_save_is_async_and_never_blocks_ui_thread() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let gate = Arc::new(SlowGate::new());
    let _gate_release = ReleaseGateOnDrop(Arc::clone(&gate));
    let validator = Arc::new(SlowValidator::new(Arc::clone(&gate)));
    let secret_store = Arc::new(RecordingSecretStore::new());
    let probe = Arc::new(BlockingProbe::new());
    let ui_thread = std::thread::current().id();
    let options = options_with(&root, &notifier)
        .with_work_hook(probe.clone())
        .with_webhook_validator(Arc::clone(&validator) as Arc<dyn WebhookValidator>)
        .with_alert_secret_store(Arc::clone(&secret_store) as Arc<dyn AlertSecretStore>);
    let app = App::open(no_live_venues(options)).expect("open");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t.app.set_local_webhook_opt_in(true);

    // Saving a rule with a webhook returns immediately on the UI thread even though the
    // injected validator blocks (simulating a slow DNS lookup) until this test releases it.
    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "100");
    t.set_text_input(
        ids::alert_editor_webhook_url(),
        "https://slow.invalid:8443/hook?token=querysecret",
    );
    t.set_text_input(ids::alert_editor_webhook_secret(), "async-secret-1");
    let started = Instant::now();
    t.click_id(ids::alert_editor_save());
    t.frame();
    let save_elapsed = started.elapsed();
    assert!(
        save_elapsed < Duration::from_millis(500),
        "save returned immediately while the validator was blocked: {save_elapsed:?}"
    );
    assert_eq!(
        t.app.dialog(),
        Some(Dialog::Alerts),
        "editor closed at once"
    );
    let rule = t.app.alert_rule("rule-1").expect("rule saved immediately");
    assert!(rule.enabled, "rule itself is active");
    assert_eq!(
        rule.webhook_url.as_deref(),
        Some("https://slow.invalid:8443/hook?token=querysecret")
    );
    assert_eq!(rule.webhook_secret_id.as_deref(), Some("rule-1-webhook"));
    assert_eq!(
        t.app.alert_webhook_state("rule-1"),
        Some(&WebhookValidationState::Pending),
        "webhook starts pending validation"
    );
    assert!(
        t.semantics_text().contains("Webhook: validating..."),
        "pending state is visible in the rule list: {}",
        t.semantics_text()
    );
    assert!(
        secret_store.calls().is_empty(),
        "save does no file/DPAPI/secret-store work on the UI thread or before validation"
    );
    assert_eq!(probe.violations(), 0, "no save work ran on the UI thread");

    // While validation is blocked the UI keeps ticking and drawing frames, the worker owns the
    // blocking validation call, and nothing ran DNS/DPAPI work on the UI thread.
    let tick_started = Instant::now();
    let worker_deadline = Instant::now() + Duration::from_secs(10);
    while validator.calls().is_empty() {
        t.frame();
        t.advance_ms(16);
        if Instant::now() > worker_deadline {
            panic!("save worker never picked up the validation job");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..4 {
        t.frame();
        t.advance_ms(16);
    }
    assert!(
        tick_started.elapsed() < Duration::from_secs(2),
        "frames kept running while validation was blocked"
    );
    assert_eq!(
        t.app.alert_webhook_state("rule-1"),
        Some(&WebhookValidationState::Pending),
        "still pending while the validator is blocked"
    );
    let validation_calls = validator.calls();
    assert_eq!(validation_calls.len(), 1, "one validation call");
    assert_ne!(
        validation_calls[0].0, ui_thread,
        "validator ran on the worker thread"
    );
    assert_eq!(
        validation_calls[0].1,
        "https://slow.invalid:8443/hook?token=querysecret"
    );
    assert!(secret_store.calls().is_empty());
    assert!(
        probe.alert_save_calls() >= 1,
        "save work hit the worker hook"
    );
    assert_eq!(probe.violations(), 0, "no save work ran on the UI thread");

    // A crossing while the webhook is Pending still alerts normally and records a blocked
    // delivery attempt in the alert log (never a webhook request).
    let t0 = seed_baseline(&mut t, 90.0);
    assert!(t.app.append_closed_bar(0, bar(t0 + MINUTE, 110.0)));
    t.frame();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app
            .alert_log()
            .iter()
            .any(|entry| entry.kind == AlertLogKind::Triggered && !entry.delivery.is_empty())
    });
    let pending_entry = t
        .app
        .alert_log()
        .last()
        .expect("pending trigger log")
        .clone();
    let pending_summary = delivery_summary(&pending_entry);
    assert!(
        pending_summary.contains("blocked: webhook validation is pending"),
        "trigger while Pending is logged as blocked: {pending_summary}"
    );
    assert!(!pending_summary.contains("querysecret"));
    assert!(!pending_summary.contains("async-secret-1"));
    assert_eq!(
        t.app.alert_webhook_state("rule-1"),
        Some(&WebhookValidationState::Pending),
        "triggering while pending does not change validation state"
    );

    // Release the blocked validator: it fails (DNS failure). The rule stays saved and active
    // for chart alerts, its webhook is disabled, a toast + notification explain why, and the
    // reason never echoes the URL path/query or the secret.
    gate.release();
    let reason = wait_webhook_invalid(&mut t, "rule-1");
    assert!(reason.contains("could not be resolved"), "{reason}");
    assert!(
        !reason.contains("querysecret"),
        "reason leaked query: {reason}"
    );
    assert!(!reason.contains("async-secret-1"), "reason leaked secret");
    assert!(t.app.alert_rule("rule-1").is_some_and(|rule| rule.enabled));
    let notification = t
        .app
        .notifications()
        .iter()
        .rev()
        .find(|entry| entry.rule_id == "rule-1")
        .expect("visible notification center entry for the failed webhook")
        .clone();
    assert!(notification.title.contains("Webhook disabled for rule-1"));
    assert!(!notification.message.contains("querysecret"));
    let text = t.semantics_text();
    assert!(
        text.contains("Webhook disabled:") && text.contains("could not be resolved"),
        "disabled webhook status visible in the rule list: {text}"
    );
    assert!(
        secret_store.calls().is_empty(),
        "failed validation never touches the signing secret (no contains/store/remove)"
    );

    // Toasts float above the shell only once no modal is open; closing the Alerts dialog shows
    // the visible warning toast for the disabled webhook. A later crossing while the webhook
    // is disabled still alerts normally and records a blocked delivery attempt.
    close_alerts(&mut t);
    assert!(
        t.semantics_text().contains("Webhook disabled for rule-1"),
        "visible toast for the disabled webhook: {}",
        t.semantics_text()
    );
    assert!(t.app.append_closed_bar(0, bar(t0 + 2 * MINUTE, 90.0)));
    assert!(t.app.append_closed_bar(0, bar(t0 + 3 * MINUTE, 110.0)));
    t.frame();
    t.wait_until(Duration::from_secs(10), |app| {
        app.app
            .alert_log()
            .iter()
            .filter(|entry| entry.kind == AlertLogKind::Triggered)
            .count()
            == 2
            && app
                .app
                .alert_log()
                .last()
                .is_some_and(|entry| !entry.delivery.is_empty())
    });
    let entry = t.app.alert_log().last().expect("trigger log").clone();
    let summary = delivery_summary(&entry);
    assert!(
        summary.contains("blocked: webhook disabled after URL validation failed"),
        "{summary}"
    );
    assert!(!summary.contains("querysecret"));

    // Editing the rule again with the validator now succeeding stores the new secret on the
    // worker, validates the URL, and re-enables the webhook.
    validator.fail.store(false, Ordering::SeqCst);
    open_rule_editor_for_edit(&mut t, "rule-1");
    t.set_text_input(ids::alert_editor_webhook_secret(), "async-secret-2");
    let edit_started = Instant::now();
    t.click_id(ids::alert_editor_save());
    t.frame();
    assert!(
        edit_started.elapsed() < Duration::from_millis(500),
        "second save also returned immediately"
    );
    wait_webhook_valid(&mut t, "rule-1");
    let secret_calls = secret_store.calls();
    assert!(
        secret_calls
            .iter()
            .any(|(op, id, _)| *op == "store" && id == "rule-1-webhook"),
        "secret stored on the worker: {secret_calls:?}"
    );
    assert_secret_calls_off_ui_thread(&secret_store, ui_thread);
    assert!(
        validator
            .calls()
            .iter()
            .all(|(thread, _)| *thread != ui_thread),
        "DNS validation never ran on the UI thread"
    );
    assert_eq!(
        secret_store
            .blobs
            .lock()
            .expect("blobs")
            .get("rule-1-webhook"),
        Some(&String::from("async-secret-2"))
    );
    assert_eq!(probe.violations(), 0, "no save work ran on the UI thread");

    // Editing again and leaving the secret blank must not check the blob on the UI thread: the
    // worker validates the URL and then calls `contains` itself.
    let contains_before = secret_store.count("contains", "rule-1-webhook");
    open_rule_editor_for_edit(&mut t, "rule-1");
    let blank_started = Instant::now();
    t.click_id(ids::alert_editor_save());
    t.frame();
    assert!(
        blank_started.elapsed() < Duration::from_millis(500),
        "editing an existing webhook rule without re-entering the secret stays immediate"
    );
    wait_webhook_valid(&mut t, "rule-1");
    wait_secret_op(&mut t, &secret_store, "contains", "rule-1-webhook");
    assert!(
        secret_store.count("contains", "rule-1-webhook") > contains_before,
        "worker checked secret existence"
    );
    assert_secret_calls_off_ui_thread(&secret_store, ui_thread);
    assert_eq!(probe.violations(), 0, "no save work ran on the UI thread");

    // If the referenced secret blob is missing, the worker reports a sanitized failure (the UI
    // cannot know without doing file I/O): the rule stays, the webhook is disabled and nothing
    // is stored.
    secret_store
        .blobs
        .lock()
        .expect("blobs")
        .remove("rule-1-webhook");
    let store_calls_before = secret_store.count("store", "rule-1-webhook");
    open_rule_editor_for_edit(&mut t, "rule-1");
    t.click_id(ids::alert_editor_save());
    t.frame();
    let missing_reason = wait_webhook_invalid(&mut t, "rule-1");
    assert!(
        missing_reason.contains("signing secret is missing"),
        "{missing_reason}"
    );
    assert!(
        t.semantics_text()
            .contains("Webhook disabled: webhook signing secret is missing"),
        "missing-secret status visible: {}",
        t.semantics_text()
    );
    assert!(t.app.alert_rule("rule-1").is_some_and(|rule| rule.enabled));
    assert_eq!(
        secret_store.count("store", "rule-1-webhook"),
        store_calls_before,
        "missing-secret check stores nothing"
    );
    assert!(secret_store.blobs.lock().expect("blobs").is_empty());
    assert_secret_calls_off_ui_thread(&secret_store, ui_thread);

    // Deleting the rule queues secret removal on the worker (never a UI-thread file delete).
    close_alerts_if_open(&mut t);
    t.click_id(ids::top_alerts());
    t.frame();
    t.click_id(ids::alert_delete("rule-1"));
    t.frame();
    wait_secret_op(&mut t, &secret_store, "remove", "rule-1-webhook");
    assert_eq!(t.app.alert_webhook_state("rule-1"), None);
    assert!(
        secret_store
            .calls()
            .iter()
            .filter(|(op, _, _)| *op == "remove")
            .all(|(_, _, thread)| *thread != ui_thread),
        "secret removal never ran on the UI thread"
    );
    assert_secret_calls_off_ui_thread(&secret_store, ui_thread);
    assert_eq!(probe.violations(), 0);
    assert!(secret_store.blobs.lock().expect("blobs").is_empty());
    let ops: BTreeSet<&'static str> = secret_store.calls().iter().map(|(op, _, _)| *op).collect();
    assert!(ops.contains("contains") && ops.contains("store") && ops.contains("remove"));
}

#[test]
fn stale_webhook_save_result_from_earlier_save_is_ignored() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let gate = Arc::new(SlowGate::new());
    let _gate_release = ReleaseGateOnDrop(Arc::clone(&gate));
    let validator = Arc::new(SlowValidator::new(Arc::clone(&gate)));
    let secret_store = Arc::new(RecordingSecretStore::new());
    let ui_thread = std::thread::current().id();
    let options = options_with(&root, &notifier)
        .with_webhook_validator(Arc::clone(&validator) as Arc<dyn WebhookValidator>)
        .with_alert_secret_store(Arc::clone(&secret_store) as Arc<dyn AlertSecretStore>);
    let app = App::open(no_live_venues(options)).expect("open");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t.app.set_local_webhook_opt_in(true);

    // Save #1: validator blocks and will fail once released (outcome captured at call start).
    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "100");
    t.set_text_input(
        ids::alert_editor_webhook_url(),
        "https://slow.invalid/first",
    );
    t.set_text_input(ids::alert_editor_webhook_secret(), "stale-secret-1");
    t.click_id(ids::alert_editor_save());
    t.frame();
    let deadline = Instant::now() + Duration::from_secs(10);
    while validator.calls().is_empty() {
        t.frame();
        if Instant::now() > deadline {
            panic!("first validation call never started");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        t.app.alert_webhook_state("rule-1"),
        Some(&WebhookValidationState::Pending)
    );

    // Save #2 (same rule) happens while save #1 is still blocked in the worker: it gets a new
    // generation and queues a second job whose validator call will succeed.
    validator.fail.store(false, Ordering::SeqCst);
    open_rule_editor_for_edit(&mut t, "rule-1");
    t.set_text_input(
        ids::alert_editor_webhook_url(),
        "https://slow.invalid/second",
    );
    t.set_text_input(ids::alert_editor_webhook_secret(), "stale-secret-2");
    t.click_id(ids::alert_editor_save());
    t.frame();
    assert_eq!(
        t.app.alert_webhook_state("rule-1"),
        Some(&WebhookValidationState::Pending)
    );

    // Release save #1: its stale failure arrives first, followed by save #2's success. Only the
    // latest generation may be applied; the stale failure must not overwrite state or raise a
    // phantom "Webhook disabled" toast/notification.
    gate.release();
    wait_webhook_valid(&mut t, "rule-1");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        t.frame();
        if secret_store
            .blobs
            .lock()
            .expect("blobs")
            .get("rule-1-webhook")
            .is_some_and(|secret| secret == "stale-secret-2")
        {
            break;
        }
        if Instant::now() > deadline {
            panic!("second save's secret was not stored");
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    for _ in 0..5 {
        t.frame();
    }
    assert_eq!(validator.calls().len(), 2);
    assert_eq!(
        t.app.alert_webhook_state("rule-1"),
        Some(&WebhookValidationState::Valid),
        "stale failure must not overwrite the newer generation's Valid state"
    );
    assert!(
        t.app
            .notifications()
            .iter()
            .all(|entry| !entry.title.contains("Webhook disabled")),
        "stale failure must not raise a notification: {:?}",
        t.app.notifications()
    );
    close_alerts_if_open(&mut t);
    t.frame();
    assert!(
        !t.semantics_text().contains("Webhook disabled for rule-1"),
        "stale failure must not raise a toast: {}",
        t.semantics_text()
    );
    assert_secret_calls_off_ui_thread(&secret_store, ui_thread);
}

#[test]
fn stale_webhook_save_result_for_deleted_rule_is_ignored() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let gate = Arc::new(SlowGate::new());
    let _gate_release = ReleaseGateOnDrop(Arc::clone(&gate));
    let validator = Arc::new(SlowValidator::new(Arc::clone(&gate)));
    let secret_store = Arc::new(RecordingSecretStore::new());
    let options = options_with(&root, &notifier)
        .with_webhook_validator(Arc::clone(&validator) as Arc<dyn WebhookValidator>)
        .with_alert_secret_store(Arc::clone(&secret_store) as Arc<dyn AlertSecretStore>);
    let app = App::open(no_live_venues(options)).expect("open");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t.app.set_local_webhook_opt_in(true);

    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "100");
    t.set_text_input(
        ids::alert_editor_webhook_url(),
        "https://slow.invalid/deleted",
    );
    t.set_text_input(ids::alert_editor_webhook_secret(), "deleted-secret");
    t.click_id(ids::alert_editor_save());
    t.frame();
    let deadline = Instant::now() + Duration::from_secs(10);
    while validator.calls().is_empty() {
        t.frame();
        if Instant::now() > deadline {
            panic!("validation call never started");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        t.app.alert_webhook_state("rule-1"),
        Some(&WebhookValidationState::Pending)
    );

    // Delete the rule while its validation is still blocked.
    t.click_id(ids::alert_delete("rule-1"));
    t.frame();
    assert!(t.app.alert_rule("rule-1").is_none());
    assert_eq!(t.app.alert_webhook_state("rule-1"), None);

    // The stale failure must be dropped silently: no state entry, notification or toast.
    gate.release();
    let settle = Instant::now() + Duration::from_millis(400);
    while Instant::now() < settle {
        t.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..3 {
        t.frame();
    }
    assert_eq!(t.app.alert_webhook_state("rule-1"), None);
    assert!(
        t.app
            .notifications()
            .iter()
            .all(|entry| entry.rule_id != "rule-1"),
        "deleted rule must not raise a notification: {:?}",
        t.app.notifications()
    );
    close_alerts_if_open(&mut t);
    t.frame();
    assert!(
        !t.semantics_text().contains("Webhook disabled for rule-1"),
        "deleted rule must not raise a phantom toast: {}",
        t.semantics_text()
    );
    assert!(
        secret_store.calls().iter().all(|(op, _, _)| *op != "store"),
        "failed validation never stores the secret: {:?}",
        secret_store.calls()
    );
}

#[test]
fn alert_save_shutdown_is_bounded_while_validator_blocked() {
    let root = TestRoot::new();
    let notifier = RecordingNotifier::new();
    let gate = Arc::new(SlowGate::new());
    let _gate_release = ReleaseGateOnDrop(Arc::clone(&gate));
    let validator = Arc::new(SlowValidator::new(Arc::clone(&gate)));
    let secret_store = Arc::new(RecordingSecretStore::new());
    let options = options_with(&root, &notifier)
        .with_webhook_validator(Arc::clone(&validator) as Arc<dyn WebhookValidator>)
        .with_alert_secret_store(Arc::clone(&secret_store) as Arc<dyn AlertSecretStore>);
    let app = App::open(no_live_venues(options)).expect("open");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t.app.set_local_webhook_opt_in(true);
    open_new_rule_editor(&mut t);
    t.set_text_input(ids::alert_editor_level(), "100");
    t.set_text_input(
        ids::alert_editor_webhook_url(),
        "https://slow.invalid/shutdown",
    );
    t.set_text_input(ids::alert_editor_webhook_secret(), "shutdown-secret");
    t.click_id(ids::alert_editor_save());
    t.frame();
    let deadline = Instant::now() + Duration::from_secs(10);
    while validator.calls().is_empty() {
        t.frame();
        if Instant::now() > deadline {
            panic!("validation call never started");
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    // The save worker is blocked in the validator; app shutdown waits only the bounded grace
    // period (500 ms) and detaches the worker instead of hanging on the uncancellable call.
    let started = Instant::now();
    t.app.shutdown();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(3),
        "shutdown must be bounded while a validator is blocked, took {elapsed:?}"
    );
    gate.release();
    std::thread::sleep(Duration::from_millis(80));
}

fn open_rule_editor_for_edit(t: &mut TestApp, rule_id: &str) {
    close_alerts_if_open(t);
    t.click_id(ids::top_alerts());
    t.frame();
    t.click_id(ids::alert_edit(rule_id));
    t.frame();
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
}

fn close_alerts_if_open(t: &mut TestApp) {
    if t.app.dialog().is_some() {
        t.click_id(ids::alerts_close());
        t.frame();
    }
}

#[test]
fn webhook_url_syntax_check_is_dns_free_and_rejects_bad_inputs() {
    use ochart::alerts_ui::validate_webhook_url_syntax;
    assert!(validate_webhook_url_syntax("", false).is_err());
    assert!(validate_webhook_url_syntax("ftp://example.com/hook", false).is_err());
    assert!(validate_webhook_url_syntax("not a url", false).is_err());
    assert!(validate_webhook_url_syntax("https://user:pw@example.com/hook", false).is_err());
    assert!(validate_webhook_url_syntax("https:///nohost", false).is_err());
    // IP literals are classified without DNS; hostnames are deferred to the worker.
    let loopback = validate_webhook_url_syntax("http://127.0.0.1:8080/hook", false)
        .expect_err("loopback literal rejected without opt-in");
    assert!(loopback.contains("loopback"), "{loopback}");
    assert!(validate_webhook_url_syntax("http://127.0.0.1:8080/hook", true).is_ok());
    assert!(validate_webhook_url_syntax("https://hooks.example.invalid/hook?x=1", false).is_ok());
    // System validator errors never echo the path or query string.
    let error = ochart::alerts_ui::SystemWebhookValidator
        .validate("http://127.0.0.1:9/hook?token=abc123", false)
        .expect_err("blocked loopback");
    assert!(
        !error.contains("token=abc123") && !error.contains("/hook"),
        "{error}"
    );
}

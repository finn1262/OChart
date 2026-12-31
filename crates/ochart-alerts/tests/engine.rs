//! Engine state-machine, persistence, bounds and redaction tests (issue #24).

use ochart_alerts::{
    AlertCondition, AlertDirection, AlertEngine, AlertError, AlertLogKind, AlertMode, AlertRule,
    AlertSeriesKey, DedupeKey, DeliveryAttempt, DeliveryOutcome, MAX_DEDUPE_KEYS, MAX_LOG_ENTRIES,
    MAX_RECORDED_DELIVERY_ATTEMPTS, MAX_RULES, MemorySecretStore, MissedPolicy, RuleStatus,
    SecretStore, crossing_condition,
};
use ochart_core::{ClosedBar, SeriesKey, Timeframe};

fn series() -> SeriesKey {
    SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).expect("valid series")
}

fn series_key() -> AlertSeriesKey {
    AlertSeriesKey::from_series_key(&series())
}

fn bar(minute: i64, close: f64) -> ClosedBar {
    ClosedBar::new(minute * 60_000, close, close + 1.0, close - 1.0, close, 1.0).expect("valid bar")
}

fn rule(id: &str, level: f64, direction: AlertDirection) -> AlertRule {
    AlertRule::new(id, series_key(), level, direction).expect("valid rule")
}

fn conditions(events: &[ochart_alerts::AlertEvent]) -> Vec<AlertCondition> {
    events.iter().map(|event| event.condition).collect()
}

#[test]
fn touch_is_not_a_cross_and_strict_crossings_trigger() {
    assert_eq!(crossing_condition(100.0, 100.0, 100.0), None);
    assert_eq!(crossing_condition(99.0, 100.0, 100.0), None);
    assert_eq!(crossing_condition(101.0, 100.0, 100.0), None);
    assert_eq!(
        crossing_condition(100.0, 100.5, 100.0),
        Some(AlertCondition::CrossAbove)
    );
    assert_eq!(
        crossing_condition(99.9, 100.1, 100.0),
        Some(AlertCondition::CrossAbove)
    );
    assert_eq!(
        crossing_condition(100.0, 99.5, 100.0),
        Some(AlertCondition::CrossBelow)
    );
    assert_eq!(
        crossing_condition(100.1, 99.9, 100.0),
        Some(AlertCondition::CrossBelow)
    );
    assert_eq!(crossing_condition(99.0, 99.5, 100.0), None);
    assert_eq!(crossing_condition(101.0, 101.5, 100.0), None);

    let series = series();
    let mut engine = AlertEngine::new();
    engine
        .add_rule(rule("above", 100.0, AlertDirection::Above))
        .expect("add rule");

    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    // Touch exactly at the level from below: no cross.
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 100.0), 2_000)
            .is_empty()
    );
    // Repeated touch: still no cross.
    assert!(
        engine
            .evaluate_closed(&series, &bar(2, 100.0), 3_000)
            .is_empty()
    );
    // Strict cross above: triggers.
    let events = engine.evaluate_closed(&series, &bar(3, 100.5), 4_000);
    assert_eq!(conditions(&events), vec![AlertCondition::CrossAbove]);
    assert_eq!(events[0].price, 100.5);
    assert_eq!(events[0].level, 100.0);
    assert_eq!(events[0].bar_time, 3 * 60_000);
    assert_eq!(events[0].triggered_at_ms, 4_000);
    // Staying above: no new cross.
    assert!(
        engine
            .evaluate_closed(&series, &bar(4, 102.0), 5_000)
            .is_empty()
    );
    // Touching the level from above is not a cross below.
    assert!(
        engine
            .evaluate_closed(&series, &bar(5, 100.0), 6_000)
            .is_empty()
    );
    // Cross below is not an upward rule trigger.
    assert!(
        engine
            .evaluate_closed(&series, &bar(6, 99.5), 7_000)
            .is_empty()
    );
    // Crossing above again triggers.
    let events = engine.evaluate_closed(&series, &bar(7, 100.5), 8_000);
    assert_eq!(conditions(&events), vec![AlertCondition::CrossAbove]);
    assert_eq!(engine.status("above").expect("status").trigger_count, 2);
}

#[test]
fn below_and_both_directions_use_strict_closes() {
    let series = series();
    let mut engine = AlertEngine::new();
    engine
        .add_rule(rule("below", 100.0, AlertDirection::Below))
        .expect("add rule");
    engine
        .add_rule(rule("both", 100.0, AlertDirection::Both))
        .expect("add rule");

    // Baseline for both rules at 101.
    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 101.0), 1_000)
            .is_empty()
    );
    // Touch from above.
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 100.0), 2_000)
            .is_empty()
    );
    // Strict cross below triggers both below and both rules.
    let events = engine.evaluate_closed(&series, &bar(2, 99.5), 3_000);
    assert_eq!(
        conditions(&events),
        vec![AlertCondition::CrossBelow, AlertCondition::CrossBelow]
    );
    assert_eq!(events[0].rule_id, "below");
    assert_eq!(events[1].rule_id, "both");
    // Cross above: only the both rule reacts.
    assert!(
        engine
            .evaluate_closed(&series, &bar(3, 100.0), 4_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(4, 100.5), 5_000);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].rule_id, "both");
    assert_eq!(events[0].condition, AlertCondition::CrossAbove);
    // Starting exactly at the level and moving below is a cross below for both rules.
    assert!(
        engine
            .evaluate_closed(&series, &bar(5, 100.0), 6_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(6, 99.0), 7_000);
    assert_eq!(
        conditions(&events),
        vec![AlertCondition::CrossBelow, AlertCondition::CrossBelow]
    );
    assert_eq!(events[0].rule_id, "below");
    assert_eq!(events[1].rule_id, "both");
}

#[test]
fn first_closed_bar_only_sets_the_baseline() {
    let series = series();
    let mut engine = AlertEngine::new();
    engine
        .add_rule(rule("above", 100.0, AlertDirection::Above))
        .expect("add rule");

    // The very first bar is already far above the level but must not trigger.
    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 150.0), 1_000)
            .is_empty()
    );
    assert!(engine.log().is_empty());
    // Staying above is not a crossing.
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 151.0), 2_000)
            .is_empty()
    );
    // Come back below the level, then cross above.
    assert!(
        engine
            .evaluate_closed(&series, &bar(2, 99.0), 3_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(3, 101.0), 4_000);
    assert_eq!(events.len(), 1);

    // A rule added later bootstraps on the next closed bar only.
    engine
        .add_rule(rule("late", 100.0, AlertDirection::Below))
        .expect("add rule");
    assert!(
        engine
            .evaluate_closed(&series, &bar(4, 50.0), 5_000)
            .is_empty()
    );
    assert!(
        engine
            .evaluate_closed(&series, &bar(5, 49.0), 6_000)
            .is_empty()
    );
    assert!(
        engine
            .status("late")
            .expect("status")
            .last_bar_time
            .is_some()
    );
}

#[test]
fn ignore_missed_skips_gap_and_logs_missed_offline() {
    let series = series();
    let mut engine = AlertEngine::new();
    let mut gap_rule = rule("gap", 100.0, AlertDirection::Above);
    gap_rule.missed_policy = MissedPolicy::IgnoreMissed;
    engine.add_rule(gap_rule).expect("add rule");

    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    // Minute 3 is more than one 1m interval after minute 0: missed bars at minutes 1 and 2.
    let events = engine.evaluate_closed(&series, &bar(3, 101.0), 2_000);
    assert!(events.is_empty());
    assert_eq!(engine.log().len(), 1);
    let entry = &engine.log()[0];
    assert_eq!(entry.kind, AlertLogKind::MissedOffline);
    assert_eq!(entry.condition, None);
    assert_eq!(entry.bar_time, 3 * 60_000);
    assert_eq!(entry.price, 101.0);
    assert_eq!(entry.level, 100.0);
    assert!(entry.delivery.is_empty());
    let status = engine.status("gap").expect("status");
    assert_eq!(status.last_bar_time, Some(3 * 60_000));
    assert_eq!(status.last_close, Some(101.0));
    assert!(engine.state().dedupe_keys.is_empty());

    // Re-delivering the gap bar is a duplicate and adds nothing.
    assert!(
        engine
            .evaluate_closed(&series, &bar(3, 101.0), 2_500)
            .is_empty()
    );
    assert_eq!(engine.log().len(), 1);

    // The next contiguous bar evaluates normally.
    assert!(
        engine
            .evaluate_closed(&series, &bar(4, 99.5), 3_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(5, 101.0), 4_000);
    assert_eq!(conditions(&events), vec![AlertCondition::CrossAbove]);
    assert_eq!(engine.status("gap").expect("status").trigger_count, 1);
}

#[test]
fn evaluate_missed_uses_last_known_close_across_gap() {
    let series = series();
    let mut engine = AlertEngine::new();
    let mut gap_rule = rule("eval-gap", 100.0, AlertDirection::Above);
    gap_rule.missed_policy = MissedPolicy::EvaluateMissed;
    engine.add_rule(gap_rule).expect("add rule");

    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    // Gap with a close above the level: evaluated from the last known close and triggers.
    let events = engine.evaluate_closed(&series, &bar(5, 101.0), 2_000);
    assert_eq!(conditions(&events), vec![AlertCondition::CrossAbove]);
    assert_eq!(engine.log().len(), 1);
    assert_eq!(engine.log()[0].kind, AlertLogKind::Triggered);
    // No MissedOffline entry for evaluated gaps.
    assert!(
        engine
            .log()
            .iter()
            .all(|entry| entry.kind != AlertLogKind::MissedOffline)
    );

    // Gap that would only cross (not included in Above) records nothing.
    assert!(
        engine
            .evaluate_closed(&series, &bar(6, 102.0), 3_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(10, 90.0), 4_000);
    assert!(events.is_empty());
    // Gap ending exactly at the level is a touch, not a cross.
    let events = engine.evaluate_closed(&series, &bar(15, 100.0), 5_000);
    assert!(events.is_empty());
    // Gap from exactly-at-level 100 to above 101 triggers (prev_close <= level && close > level).
    let events = engine.evaluate_closed(&series, &bar(20, 101.0), 6_000);
    assert_eq!(conditions(&events), vec![AlertCondition::CrossAbove]);
    assert_eq!(engine.status("eval-gap").expect("status").trigger_count, 2);
}

#[test]
fn duplicate_closed_bar_is_idempotent_and_logged_as_suppressed() {
    let series = series();
    let mut engine = AlertEngine::new();
    engine
        .add_rule(rule("dup", 100.0, AlertDirection::Above))
        .expect("add rule");

    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(1, 101.0), 2_000);
    assert_eq!(events.len(), 1);
    assert_eq!(engine.state().dedupe_keys.len(), 1);
    let key = DedupeKey {
        bar_time: 60_000,
        rule_id: "dup".to_owned(),
        condition: AlertCondition::CrossAbove,
    };
    assert!(engine.state().dedupe_keys.contains(&key));

    // Duplicate of the triggering bar: no event, one SuppressedDuplicate log entry.
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 101.0), 2_100)
            .is_empty()
    );
    let entry = engine.log().last().expect("log entry");
    assert_eq!(entry.kind, AlertLogKind::SuppressedDuplicate);
    assert_eq!(entry.condition, Some(AlertCondition::CrossAbove));
    assert_eq!(entry.bar_time, 60_000);
    assert_eq!(entry.price, 101.0);
    assert_eq!(engine.status("dup").expect("status").trigger_count, 1);

    // Later bars continue normally without touching the old key.
    assert!(
        engine
            .evaluate_closed(&series, &bar(2, 99.0), 3_000)
            .is_empty()
    );
    // Re-delivering the old triggering bar after a newer bar is still suppressed.
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 101.0), 3_100)
            .is_empty()
    );
    assert_eq!(
        engine.log().last().expect("log entry").kind,
        AlertLogKind::SuppressedDuplicate
    );
    // An older bar that never triggered is ignored silently.
    let log_len = engine.log().len();
    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 500.0), 3_200)
            .is_empty()
    );
    assert_eq!(engine.log().len(), log_len);
    // Baseline was not rewound by the stale bar.
    let events = engine.evaluate_closed(&series, &bar(3, 101.0), 4_000);
    assert_eq!(conditions(&events), vec![AlertCondition::CrossAbove]);
}

#[test]
fn once_mode_triggers_once_until_explicitly_rearmed() {
    let series = series();
    let mut engine = AlertEngine::new();
    let mut once_rule = rule("once", 100.0, AlertDirection::Above).with_mode(AlertMode::Once);
    once_rule.sound = false;
    engine.add_rule(once_rule).expect("add rule");

    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(1, 101.0), 2_000);
    assert_eq!(events.len(), 1);
    assert!(!events[0].sound);
    let status = engine.status("once").expect("status");
    assert!(status.once_triggered);
    assert_eq!(status.trigger_count, 1);
    assert_eq!(status.last_triggered_ms, Some(2_000));

    // Another crossing while exhausted: no event and no new log entry.
    assert!(
        engine
            .evaluate_closed(&series, &bar(2, 99.0), 3_000)
            .is_empty()
    );
    let log_len = engine.log().len();
    assert!(
        engine
            .evaluate_closed(&series, &bar(3, 102.0), 4_000)
            .is_empty()
    );
    assert_eq!(engine.log().len(), log_len);
    assert_eq!(engine.status("once").expect("status").trigger_count, 1);

    // Duplicate of the original triggering bar is still logged as suppressed.
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 101.0), 4_100)
            .is_empty()
    );
    assert_eq!(
        engine.log().last().expect("entry").kind,
        AlertLogKind::SuppressedDuplicate
    );

    // Rearm clears the exhaustion flag; the next new crossing fires.
    engine.rearm_rule("once").expect("rearm");
    assert!(!engine.status("once").expect("status").once_triggered);
    assert!(
        engine
            .evaluate_closed(&series, &bar(4, 99.0), 5_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(5, 101.0), 6_000);
    assert_eq!(conditions(&events), vec![AlertCondition::CrossAbove]);
    assert_eq!(engine.status("once").expect("status").trigger_count, 2);
    assert!(engine.rearm_rule("missing").is_err());
    assert_eq!(
        engine.rearm_rule("missing"),
        Err(AlertError::UnknownRule("missing".to_owned()))
    );
}

#[test]
fn every_crossing_fires_for_each_direction_change() {
    let series = series();
    let mut engine = AlertEngine::new();
    engine
        .add_rule(rule("every", 100.0, AlertDirection::Both))
        .expect("add rule");

    let mut events = Vec::new();
    events.extend(engine.evaluate_closed(&series, &bar(0, 99.0), 1_000));
    for (minute, close) in [
        (1, 101.0),
        (2, 99.0),
        (3, 101.0),
        (4, 100.0),
        (5, 99.0),
        (6, 100.0),
        (7, 101.0),
    ] {
        events.extend(engine.evaluate_closed(&series, &bar(minute, close), minute * 1_000));
    }
    assert_eq!(
        conditions(&events),
        vec![
            AlertCondition::CrossAbove,
            AlertCondition::CrossBelow,
            AlertCondition::CrossAbove,
            AlertCondition::CrossBelow,
            AlertCondition::CrossAbove,
        ]
    );
    let status = engine.status("every").expect("status");
    assert_eq!(status.trigger_count, 5);
    assert!(!status.once_triggered);
    assert_eq!(engine.state().dedupe_keys.len(), 5);
    assert_eq!(
        engine
            .log()
            .iter()
            .filter(|entry| entry.kind == AlertLogKind::Triggered)
            .count(),
        5
    );
}

#[test]
fn disabled_rule_never_triggers_and_logs_disabled_crossings() {
    let series = series();
    let mut engine = AlertEngine::new();
    let disabled_rule = rule("off", 100.0, AlertDirection::Above).with_enabled(false);
    engine.add_rule(disabled_rule).expect("add rule");

    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    // A crossing while disabled produces a Disabled log entry but no event and no dedupe key.
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 101.0), 2_000)
            .is_empty()
    );
    assert_eq!(engine.log().len(), 1);
    let entry = &engine.log()[0];
    assert_eq!(entry.kind, AlertLogKind::Disabled);
    assert_eq!(entry.condition, Some(AlertCondition::CrossAbove));
    assert_eq!(entry.price, 101.0);
    assert!(engine.state().dedupe_keys.is_empty());
    assert_eq!(
        engine.status("off").expect("status").last_close,
        Some(101.0)
    );
    // Baseline stays warm while disabled; duplicate bar adds nothing.
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 101.0), 2_100)
            .is_empty()
    );
    assert_eq!(engine.log().len(), 1);

    engine.set_enabled("off", true).expect("enable");
    // Still above the level: no crossing.
    assert!(
        engine
            .evaluate_closed(&series, &bar(2, 102.0), 3_000)
            .is_empty()
    );
    assert!(
        engine
            .evaluate_closed(&series, &bar(3, 99.0), 4_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(4, 101.0), 5_000);
    assert_eq!(conditions(&events), vec![AlertCondition::CrossAbove]);

    // Disabling again suppresses subsequent crossings.
    engine.set_enabled("off", false).expect("disable");
    assert!(
        engine
            .evaluate_closed(&series, &bar(5, 99.0), 6_000)
            .is_empty()
    );
    assert!(
        engine
            .evaluate_closed(&series, &bar(6, 101.0), 7_000)
            .is_empty()
    );
    assert_eq!(
        engine.log().last().expect("entry").kind,
        AlertLogKind::Disabled
    );
    assert_eq!(engine.status("off").expect("status").trigger_count, 1);
    assert_eq!(
        engine.set_enabled("missing", true),
        Err(AlertError::UnknownRule("missing".to_owned()))
    );

    // A gap on a disabled rule is still a gap under IgnoreMissed.
    engine.evaluate_closed(&series, &bar(10, 101.0), 8_000);
    assert_eq!(
        engine.log().last().expect("entry").kind,
        AlertLogKind::MissedOffline
    );
}

#[test]
fn persisted_dedupe_survives_restart_and_duplicate_never_retriggers() {
    let series = series();
    let mut engine = AlertEngine::new();
    engine
        .add_rule(rule("every", 100.0, AlertDirection::Above))
        .expect("add rule");
    engine
        .add_rule(rule("once", 100.0, AlertDirection::Above).with_mode(AlertMode::Once))
        .expect("add rule");

    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(1, 101.0), 2_000);
    assert_eq!(events.len(), 2);
    let json = engine.to_json().expect("serialize state");
    let pretty = engine.to_json_pretty().expect("serialize pretty state");
    assert!(pretty.len() > json.len());
    assert_eq!(engine.to_json().expect("stable"), json);

    // Simulated restart: reload and re-deliver the same closed bar.
    let mut restored = AlertEngine::from_json(&json).expect("reload state");
    assert_eq!(restored.state(), engine.state());
    assert!(
        restored
            .evaluate_closed(&series, &bar(1, 101.0), 2_100)
            .is_empty()
    );
    assert_eq!(
        restored
            .log()
            .iter()
            .filter(|entry| entry.kind == AlertLogKind::SuppressedDuplicate)
            .count(),
        2
    );
    // Once rule stays exhausted after restart; every-crossing rule stays armed.
    assert!(
        restored
            .evaluate_closed(&series, &bar(2, 99.0), 3_000)
            .is_empty()
    );
    let events = restored.evaluate_closed(&series, &bar(3, 101.0), 4_000);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].rule_id, "every");
    // Round-trip through value as well.
    let value = restored.to_value().expect("to value");
    let mut again = AlertEngine::from_value(value).expect("from value");
    assert!(
        again
            .evaluate_closed(&series, &bar(3, 101.0), 4_100)
            .is_empty()
    );
    assert_eq!(again.status("once").expect("status").trigger_count, 1);
    again.rearm_rule("once").expect("rearm after restart");
    assert!(
        again
            .evaluate_closed(&series, &bar(4, 99.0), 5_000)
            .is_empty()
    );
    let events = again.evaluate_closed(&series, &bar(5, 101.0), 6_000);
    assert_eq!(events.len(), 2);
}

#[test]
fn state_load_sanitizes_stale_references_and_rejects_corruption() {
    let series = series();
    let mut engine = AlertEngine::new();
    engine
        .add_rule(rule("keep", 100.0, AlertDirection::Above))
        .expect("add rule");
    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 101.0), 2_000)
            .eq(&vec![events_one()])
    );

    let mut value = engine.to_value().expect("to value");
    // Remove the runtime status for "keep" and add a stale status + dedupe key for a removed rule.
    value["statuses"].as_object_mut().expect("statuses").clear();
    value["statuses"]["ghost"] = serde_json::json!({
        "once_triggered": true,
        "last_bar_time": 123,
        "last_close": 1.5,
        "last_triggered_ms": 99,
        "trigger_count": 7
    });
    value["dedupe_keys"]
        .as_array_mut()
        .expect("keys")
        .push(serde_json::json!({
            "bar_time": 60_000,
            "rule_id": "ghost",
            "condition": "cross_below"
        }));
    let mut sanitized = AlertEngine::from_value(value).expect("sanitize stale refs");
    assert_eq!(sanitized.rules().len(), 1);
    assert!(sanitized.status("ghost").is_none());
    let status = sanitized.status("keep").expect("default status");
    assert_eq!(status, &RuleStatus::default());
    assert_eq!(sanitized.state().dedupe_keys.len(), 1);
    // Baseline reset: first bar after load re-bootstraps without triggering.
    assert!(
        sanitized
            .evaluate_closed(&series, &bar(2, 150.0), 3_000)
            .is_empty()
    );

    // Wrong schema version.
    let mut wrong = engine.to_value().expect("value");
    wrong["schema_version"] = serde_json::json!(2);
    assert!(matches!(
        AlertEngine::from_value(wrong),
        Err(AlertError::UnsupportedSchemaVersion(2))
    ));
    // Missing schema version.
    assert!(matches!(
        AlertEngine::from_json(r#"{"rules":[],"statuses":{},"dedupe_keys":[],"log":[]}"#),
        Err(AlertError::InvalidState(_))
    ));
    // Malformed JSON.
    assert!(matches!(
        AlertEngine::from_json("{"),
        Err(AlertError::InvalidJson(_))
    ));

    // Invalid log entry: detail too long.
    let mut bad = engine.to_value().expect("value");
    bad["log"][0]["delivery"] = serde_json::json!([{
        "attempt": 1,
        "timestamp_ms": 5,
        "outcome": {"TransportError": "x".repeat(300)}
    }]);
    assert!(matches!(
        AlertEngine::from_value(bad),
        Err(AlertError::InvalidState(_))
    ));

    // Invalid log entry: condition mismatch for missed_offline.
    let mut bad = engine.to_value().expect("value");
    bad["log"] = serde_json::json!([{
        "timestamp_ms": 1,
        "rule_id": "keep",
        "series": {"venue": "DEMO", "symbol": "BTCUSD", "timeframe": "1m"},
        "bar_time": 0,
        "condition": "cross_above",
        "price": 1.0,
        "level": 2.0,
        "kind": "missed_offline",
        "delivery": []
    }]);
    assert!(matches!(
        AlertEngine::from_value(bad),
        Err(AlertError::InvalidState(_))
    ));

    // Non-finite values cannot be represented in JSON, but invalid rules are still rejected.
    let mut bad = engine.to_value().expect("value");
    bad["rules"][0]["level"] = serde_json::json!("not a number");
    assert!(matches!(
        AlertEngine::from_value(bad),
        Err(AlertError::InvalidJson(_))
    ));
    let mut bad = engine.to_value().expect("value");
    bad["rules"][0]["series"]["timeframe"] = serde_json::json!("2x");
    assert!(matches!(
        AlertEngine::from_value(bad),
        Err(AlertError::InvalidState(_))
    ));
}

fn events_one() -> ochart_alerts::AlertEvent {
    ochart_alerts::AlertEvent {
        rule_id: "keep".to_owned(),
        series: series_key(),
        bar_time: 60_000,
        condition: AlertCondition::CrossAbove,
        price: 101.0,
        level: 100.0,
        triggered_at_ms: 2_000,
        sound: true,
        webhook_url: None,
        webhook_secret_id: None,
    }
}

#[test]
fn log_and_dedupe_collections_evict_oldest_entries() {
    // 600 crossings -> log keeps the newest 512.
    let series = series();
    let mut engine = AlertEngine::new();
    engine
        .add_rule(rule("log-bound", 100.0, AlertDirection::Both))
        .expect("add rule");
    assert!(engine.evaluate_closed(&series, &bar(0, 99.0), 1).is_empty());
    let mut events = 0;
    for minute in 1..=600i64 {
        let close = if minute % 2 == 1 { 101.0 } else { 99.0 };
        events += engine
            .evaluate_closed(&series, &bar(minute, close), minute)
            .len();
    }
    assert_eq!(events, 600);
    assert_eq!(engine.log().len(), MAX_LOG_ENTRIES);
    assert_eq!(engine.log()[0].bar_time, 89 * 60_000);
    assert_eq!(engine.log()[MAX_LOG_ENTRIES - 1].bar_time, 600 * 60_000);
    assert_eq!(engine.log()[0].kind, AlertLogKind::Triggered);

    // 4100 crossings -> dedupe keys keep the newest 4096 (oldest 4 evicted).
    let mut engine = AlertEngine::new();
    engine
        .add_rule(rule("keys", 100.0, AlertDirection::Both))
        .expect("add rule");
    assert!(engine.evaluate_closed(&series, &bar(0, 99.0), 1).is_empty());
    let total = MAX_DEDUPE_KEYS + 4;
    for minute in 1..=total as i64 {
        let close = if minute % 2 == 1 { 101.0 } else { 99.0 };
        assert_eq!(
            engine
                .evaluate_closed(&series, &bar(minute, close), minute)
                .len(),
            1
        );
    }
    let state = engine.state();
    assert_eq!(state.dedupe_keys.len(), MAX_DEDUPE_KEYS);
    let oldest = state.dedupe_keys.first().expect("oldest key");
    assert_eq!(oldest.bar_time, 5 * 60_000);
    let newest = state.dedupe_keys.last().expect("newest key");
    assert_eq!(newest.bar_time, total as i64 * 60_000);
    // The persisted state still validates after eviction.
    assert!(state.validate().is_ok());
    assert!(AlertEngine::from_json(&engine.to_json().expect("json")).is_ok());
    assert_eq!(
        engine.status("keys").expect("status").trigger_count,
        total as u64
    );
}

#[test]
fn rule_validation_and_series_conversion() {
    let valid_series = series_key();
    assert_eq!(
        AlertSeriesKey::new("DEMO", "BTCUSD", "1m").expect("valid"),
        valid_series
    );
    assert_eq!(valid_series.to_series_key().expect("key"), series());
    assert_eq!(
        valid_series.timeframe_duration_ms().expect("ms"),
        Some(60_000)
    );
    assert!(valid_series.matches_series(&series()));
    assert!(
        !valid_series
            .matches_series(&SeriesKey::new("DEMO", "BTCUSD", Timeframe::M5).expect("key"))
    );
    assert!(AlertSeriesKey::new("", "BTCUSD", "1m").is_err());
    assert!(AlertSeriesKey::new("DEMO", "BAD SYMBOL", "1m").is_err());
    assert!(AlertSeriesKey::new("DEMO", "BTCUSD", "2x").is_err());
    assert!(AlertSeriesKey::new("DEMO", "BTCUSD", "2h").is_ok());
    assert!(
        AlertSeriesKey::new("DEMO", "BTCUSD", "1w")
            .expect("1w")
            .timeframe_duration_ms()
            == Ok(Some(7 * 24 * 60 * 60 * 1_000))
    );
    assert_eq!(valid_series.to_string(), "DEMO:BTCUSD [1m]");

    let base = rule("r-1", 100.0, AlertDirection::Above);
    assert!(base.enabled && base.sound);
    assert_eq!(base.mode, AlertMode::EveryCrossing);
    assert_eq!(base.missed_policy, MissedPolicy::IgnoreMissed);
    assert_eq!(base.created_ms, 0);
    assert_eq!(
        AlertRule::new("", valid_series.clone(), 100.0, AlertDirection::Above),
        Err(AlertError::InvalidRule(
            "rule id must be 1-64 bytes, start with an ASCII alphanumeric character and contain only ASCII alphanumeric characters or '-', '_', '.', ':'".to_owned()
        ))
    );
    assert!(AlertRule::new("-bad", valid_series.clone(), 100.0, AlertDirection::Above).is_err());
    assert!(
        AlertRule::new(
            "has space",
            valid_series.clone(),
            100.0,
            AlertDirection::Above
        )
        .is_err()
    );
    assert!(
        AlertRule::new(
            "a".repeat(65),
            valid_series.clone(),
            100.0,
            AlertDirection::Above
        )
        .is_err()
    );
    assert!(AlertRule::new("ok", valid_series.clone(), f64::NAN, AlertDirection::Above).is_err());
    assert!(
        AlertRule::new(
            "ok",
            valid_series.clone(),
            f64::INFINITY,
            AlertDirection::Above
        )
        .is_err()
    );
    assert!(AlertRule::new("ok", valid_series.clone(), 0.0, AlertDirection::Above).is_ok());

    // Webhook pair validation.
    let mut bad = base.clone();
    bad.webhook_url = Some("https://93.184.216.34/hook".to_owned());
    assert!(matches!(bad.validate(), Err(AlertError::InvalidRule(_))));
    let mut bad = base.clone();
    bad.webhook_secret_id = Some("secret-id".to_owned());
    assert!(matches!(bad.validate(), Err(AlertError::InvalidRule(_))));
    let mut bad = base.clone();
    bad.webhook_url = Some(String::new());
    bad.webhook_secret_id = Some("secret-id".to_owned());
    assert!(matches!(bad.validate(), Err(AlertError::InvalidRule(_))));
    let mut bad = base.clone();
    bad.webhook_url = Some("https://93.184.216.34/hook with space".to_owned());
    bad.webhook_secret_id = Some("secret-id".to_owned());
    assert!(matches!(bad.validate(), Err(AlertError::InvalidRule(_))));
    let mut bad = base.clone();
    bad.webhook_url = Some(format!("https://93.184.216.34/{}", "a".repeat(2100)));
    bad.webhook_secret_id = Some("secret-id".to_owned());
    assert!(matches!(bad.validate(), Err(AlertError::InvalidRule(_))));
    let mut bad = base.clone();
    bad.webhook_url = Some("https://93.184.216.34/hook".to_owned());
    bad.webhook_secret_id = Some(String::new());
    assert!(matches!(bad.validate(), Err(AlertError::InvalidRule(_))));
    let with_hook = base
        .clone()
        .with_webhook("https://93.184.216.34/hook", "secret-id")
        .with_sound(false)
        .with_missed_policy(MissedPolicy::EvaluateMissed)
        .with_created_ms(42)
        .with_mode(AlertMode::Once);
    assert!(with_hook.validate().is_ok());
    assert_eq!(with_hook.created_ms, 42);
    assert!(!with_hook.sound);
    let cleared = with_hook.without_webhook();
    assert!(cleared.webhook_url.is_none() && cleared.webhook_secret_id.is_none());
    assert!(cleared.validate().is_ok());

    // Direction condition sets.
    assert_eq!(
        AlertDirection::Above.conditions(),
        &[AlertCondition::CrossAbove]
    );
    assert_eq!(
        AlertDirection::Below.conditions(),
        &[AlertCondition::CrossBelow]
    );
    assert_eq!(
        AlertDirection::Both.conditions(),
        &[AlertCondition::CrossAbove, AlertCondition::CrossBelow]
    );
    assert!(AlertDirection::Both.includes(AlertCondition::CrossAbove));
    assert!(AlertDirection::Both.includes(AlertCondition::CrossBelow));
    assert!(!AlertDirection::Above.includes(AlertCondition::CrossBelow));
    assert_eq!(
        AlertCondition::CrossAbove.direction(),
        AlertDirection::Above
    );
    assert_eq!(AlertCondition::CrossBelow.as_str(), "cross_below");
}

#[test]
fn engine_rule_management_update_remove_and_limits() {
    let series = series();
    let mut engine = AlertEngine::new();
    let first = rule("first", 100.0, AlertDirection::Above);
    engine.add_rule(first.clone()).expect("add");
    assert_eq!(
        engine.add_rule(first.clone()),
        Err(AlertError::DuplicateRuleId("first".to_owned()))
    );
    assert_eq!(engine.rules().len(), 1);
    assert_eq!(engine.rule("first"), Some(&first));
    assert_eq!(engine.rule("other"), None);

    // Baseline and crossing.
    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    // Updating to an invalid rule changes nothing.
    let mut invalid = first.clone();
    invalid.level = f64::NAN;
    assert!(matches!(
        engine.update_rule(invalid),
        Err(AlertError::InvalidRule(_))
    ));
    assert_eq!(engine.rule("first"), Some(&first));
    assert_eq!(
        engine.update_rule(rule("ghost", 1.0, AlertDirection::Above)),
        Err(AlertError::UnknownRule("ghost".to_owned()))
    );

    // Changing the level resets the baseline: the next bar bootstraps without triggering.
    let mut moved = first.clone();
    moved.level = 50.0;
    engine.update_rule(moved.clone()).expect("update");
    assert_eq!(engine.rule("first"), Some(&moved));
    assert!(
        engine
            .evaluate_closed(&series, &bar(1, 60.0), 2_000)
            .is_empty()
    );
    assert_eq!(engine.status("first").expect("status").trigger_count, 0);
    // Now above 50 -> below 50 -> above 50 fires normally.
    assert!(
        engine
            .evaluate_closed(&series, &bar(2, 40.0), 3_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(3, 60.0), 4_000);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].level, 50.0);

    // Changing mode clears the Once exhaustion flag.
    let mut once = rule("once", 100.0, AlertDirection::Above).with_mode(AlertMode::Once);
    once.enabled = true;
    engine.add_rule(once.clone()).expect("add once");
    assert!(
        engine
            .evaluate_closed(&series, &bar(4, 99.0), 5_000)
            .is_empty()
    );
    assert_eq!(
        engine.evaluate_closed(&series, &bar(5, 101.0), 6_000).len(),
        1
    );
    assert!(engine.status("once").expect("status").once_triggered);
    let mut switched = once.clone();
    switched.mode = AlertMode::EveryCrossing;
    engine.update_rule(switched.clone()).expect("switch mode");
    assert!(!engine.status("once").expect("status").once_triggered);
    assert!(
        engine
            .evaluate_closed(&series, &bar(6, 99.0), 7_000)
            .is_empty()
    );
    assert_eq!(
        engine.evaluate_closed(&series, &bar(7, 101.0), 8_000).len(),
        1
    );

    // Remove drops rule, status and dedupe keys but keeps log history.
    assert!(engine.remove_rule("first"));
    assert!(!engine.remove_rule("first"));
    assert!(engine.rule("first").is_none());
    assert!(engine.status("first").is_none());
    assert!(
        engine
            .state()
            .dedupe_keys
            .iter()
            .all(|key| key.rule_id != "first")
    );
    let log_len = engine.log().len();
    assert!(
        engine
            .evaluate_closed(&series, &bar(8, 40.0), 9_000)
            .is_empty()
    );
    assert_eq!(engine.log().len(), log_len);
    engine.clear_log();
    assert!(engine.log().is_empty());

    // Rule limit.
    let mut limited = AlertEngine::new();
    for index in 0..MAX_RULES {
        limited
            .add_rule(rule(&format!("r{index}"), 100.0, AlertDirection::Above))
            .expect("add within limit");
    }
    assert_eq!(
        limited.add_rule(rule("overflow", 100.0, AlertDirection::Above)),
        Err(AlertError::RuleLimitReached { limit: MAX_RULES })
    );
    assert_eq!(limited.rules().len(), MAX_RULES);
}

#[test]
fn delivery_recording_redaction_and_secret_store() {
    let series = series();
    let mut engine = AlertEngine::new();
    let hooked = rule("hook", 100.0, AlertDirection::Above)
        .with_webhook(
            "https://93.184.216.34/hook?token=url-token-should-not-leak",
            "primary-secret-id",
        )
        .with_sound(true);
    engine.add_rule(hooked).expect("add rule");
    assert!(
        engine
            .evaluate_closed(&series, &bar(0, 99.0), 1_000)
            .is_empty()
    );
    let events = engine.evaluate_closed(&series, &bar(1, 101.0), 2_000);
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(
        event.webhook_url.as_deref(),
        Some("https://93.184.216.34/hook?token=url-token-should-not-leak")
    );
    assert_eq!(
        event.webhook_secret_id.as_deref(),
        Some("primary-secret-id")
    );
    assert_eq!(
        event.message(),
        "DEMO BTCUSD (1m) alert: close 101 crossed above 100"
    );
    let debug = format!("{event:?}");
    assert!(!debug.contains("url-token-should-not-leak"));
    assert!(debug.contains("<configured>"));

    // Triggered log entries carry no URL or secret fields.
    let entry_json = serde_json::to_string(&engine.log()[0]).expect("log json");
    assert!(!entry_json.contains("url-token-should-not-leak"));
    assert!(!entry_json.contains("primary-secret-id"));
    assert!(!entry_json.contains("webhook"));
    assert!(engine.log()[0].delivery.is_empty());

    // Recording delivery attempts fills the matching triggered entry.
    let attempts = vec![
        DeliveryAttempt::new(1, 10_000, DeliveryOutcome::HttpStatus(503)),
        DeliveryAttempt::new(2, 11_000, DeliveryOutcome::Success { status: 200 }),
    ];
    assert!(engine.apply_delivery(event, attempts.clone()));
    assert_eq!(engine.log()[0].delivery, attempts);
    // Applying again replaces the recorded attempts for the same triggered entry.
    assert!(engine.apply_delivery(event, attempts.clone()));
    assert_eq!(engine.log()[0].delivery, attempts);
    // Unknown triple does not modify any entry.
    assert!(!engine.record_delivery("nope", 1, AlertCondition::CrossAbove, Vec::new()));
    assert!(!engine.record_delivery("hook", 1, AlertCondition::CrossAbove, Vec::new()));

    // record_delivery strips control characters, bounds details and caps attempt count.
    let mut many: Vec<DeliveryAttempt> = (0..12)
        .map(|index| {
            DeliveryAttempt::new(
                index + 1,
                20_000 + index as i64,
                DeliveryOutcome::TransportError(format!("line\n{}", "x".repeat(400))),
            )
        })
        .collect();
    many.push(DeliveryAttempt::new(
        99,
        30_000,
        DeliveryOutcome::Blocked("blocked".to_owned()),
    ));
    assert!(engine.record_delivery("hook", 60_000, AlertCondition::CrossAbove, many));
    let stored = &engine.log()[0].delivery;
    assert_eq!(stored.len(), MAX_RECORDED_DELIVERY_ATTEMPTS);
    match &stored[0].outcome {
        DeliveryOutcome::TransportError(detail) => {
            assert!(detail.len() <= ochart_alerts::MAX_DELIVERY_DETAIL_LEN);
            assert!(!detail.contains('\n'));
            assert!(detail.starts_with("line"));
        }
        other => panic!("unexpected outcome {other:?}"),
    }
    assert!(engine.state().validate().is_ok());

    // The legacy test hook above is intentionally not allowed to wipe the recorded delivery
    // when called after recording is done; verify recording is keyed precisely.
    let before = engine.log()[0].delivery.clone();
    assert!(!engine.record_delivery("hook", 61_000, AlertCondition::CrossAbove, Vec::new()));
    assert_eq!(engine.log()[0].delivery, before);

    // MemorySecretStore values never appear in Debug output.
    let mut secrets = MemorySecretStore::new();
    assert!(secrets.is_empty());
    assert_eq!(secrets.get_secret("primary-secret-id"), None);
    secrets.insert("primary-secret-id", "super-secret-value-123");
    assert_eq!(secrets.len(), 1);
    assert_eq!(
        secrets.get_secret("primary-secret-id").as_deref(),
        Some("super-secret-value-123")
    );
    let debug = format!("{secrets:?}");
    assert!(!debug.contains("super-secret-value-123"));
    assert!(debug.contains("primary-secret-id"));
    assert!(secrets.remove("primary-secret-id"));
    assert!(!secrets.remove("primary-secret-id"));
}

#[test]
fn identical_inputs_produce_identical_events_and_state() {
    let run = || {
        let series = series();
        let mut engine = AlertEngine::new();
        engine
            .add_rule(rule("a", 100.0, AlertDirection::Both))
            .expect("add");
        engine
            .add_rule(rule("b", 100.0, AlertDirection::Above).with_mode(AlertMode::Once))
            .expect("add");
        let mut events = Vec::new();
        for (minute, close) in [(0, 99.0), (1, 101.0), (2, 99.0), (3, 102.0), (4, 98.0)] {
            events.extend(engine.evaluate_closed(&series, &bar(minute, close), minute * 1_000));
        }
        (events, engine.to_json().expect("json"))
    };
    let first = run();
    let second = run();
    assert_eq!(first.0, second.0);
    assert_eq!(first.1, second.1);
    assert_eq!(first.0.len(), 5);
}

//! Phase A persistence fixes: off-UI-thread persistence worker, hidden pane persistence,
//! high-contrast theme round trip and cancel-racing imports.

mod common;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use common::{TestApp, TestRoot};
use ochart::commands::{CMD_EXPORT, study_add_command};
use ochart::export::ExportJobState;
use ochart::ids;
use ochart::probe::BlockingProbe;
use ochart::state::{
    AppOptions, AppThemeKind, Dialog, ImportPhase, ImportPreviewState, LayoutMode, PaneLoadState,
};
use ochart::studies::StudyStatus;
use ochart_core::Timeframe;
use ochart_platform::{InputEvent, Key, Modifiers};

fn ctrl() -> Modifiers {
    Modifiers::NONE.with_ctrl()
}

#[test]
fn autosave_and_snapshot_run_on_persistence_worker_not_ui_thread() {
    let root = TestRoot::new();
    let probe = Arc::new(BlockingProbe::new());
    let options = AppOptions::headless(root.path())
        .with_demo_bars(140)
        .with_work_hook(probe.clone());
    let mut t = TestApp::launch_with(&root, options);
    assert_eq!(probe.violations(), 0);

    // Make an edit so autosave has work, then let the debounce elapse inside tick()/frame().
    let before = probe.persistence_calls();
    t.app.set_active_pane_timeframe(Timeframe::M5);
    t.advance_ms(400);
    t.frame();
    t.wait_saved();
    let after_autosave = probe.persistence_calls();
    assert!(
        after_autosave > before,
        "autosave must run on the persistence worker (before {before}, after {after_autosave})"
    );
    assert_eq!(probe.violations(), 0, "autosave ran on the UI thread");

    // Ctrl+S enqueues a snapshot on the worker and reports status when it is acknowledged.
    let before_snapshot = probe.persistence_calls();
    t.events.push(InputEvent::KeyDown {
        key: Key::Char('s'),
        modifiers: ctrl(),
        repeat: false,
    });
    t.events.push(InputEvent::KeyUp {
        key: Key::Char('s'),
        modifiers: ctrl(),
    });
    t.frame();
    assert!(
        t.app.persistence_pending(),
        "Ctrl+S should enqueue asynchronously"
    );
    t.frame();
    assert!(
        t.semantics_text().contains("Autosave: Saving...")
            || t.semantics_text().contains("Autosave: Saved")
    );
    t.wait_saved();
    assert!(probe.persistence_calls() > before_snapshot);
    assert_eq!(probe.violations(), 0, "snapshot ran on the UI thread");
    assert!(t.semantics_text().contains("Workspace saved"));
    assert!(root.workspace_dir().join("workspace.json").exists());
    assert!(root.workspace_dir().join("app-prefs.conf").exists());
    // A plain tick() frame with no edits performs no persistence work at all.
    let idle_before = probe.persistence_calls();
    t.advance_ms(1_000);
    t.frame();
    t.frame();
    assert_eq!(probe.persistence_calls(), idle_before);
    assert_eq!(probe.violations(), 0);
}

#[test]
fn all_worker_paths_report_through_blocking_probe_off_ui_thread() {
    let root = TestRoot::new();
    let probe = Arc::new(BlockingProbe::new());
    let options = AppOptions::headless(root.path())
        .with_demo_bars(120)
        .with_work_hook(probe.clone());
    let mut t = TestApp::launch_with(&root, options);
    assert!(probe.history_calls() > 0);
    assert!(probe.quotes_calls() > 0);
    assert_eq!(probe.violations(), 0);

    // Studies compute on the study worker.
    assert!(t.app.run_command(&study_add_command("sma")));
    t.wait_until(Duration::from_secs(20), |app| {
        app.app
            .pane_studies(0)
            .first()
            .is_some_and(|study| study.status == StudyStatus::Ready)
    });
    assert!(
        probe.studies_calls() > 0,
        "study compute reached the worker"
    );

    // Import preview, import and dataset load each run on the data worker.
    let csv = root.path().join("probe_flow.csv");
    fs::write(
        &csv,
        "time,open,high,low,close,volume\n1767225480000,100,102,99,101,10\n1767225540000,101,103,100,102,12\n1767225600000,102,104,101,103,14\n",
    )
    .expect("write csv");
    t.key_mods(Key::Char('o'), ctrl());
    t.set_text_input(ids::import_path(), &csv.display().to_string());
    t.set_text_input(ids::import_dataset(), "probe_ds");
    t.click_id(ids::import_preview());
    t.wait_until(Duration::from_secs(15), |app| {
        matches!(app.app.import_dialog().preview, ImportPreviewState::Done(_))
    });
    assert!(probe.import_preview_calls() > 0);
    t.click_id(ids::import_run());
    t.wait_until(Duration::from_secs(15), |app| {
        matches!(app.app.import_phase(), ImportPhase::Done(_))
    });
    assert!(probe.import_calls() > 0);
    t.click_id(ids::import_open());
    t.wait_until(Duration::from_secs(15), |app| {
        app.app.pane_dataset(0) == Some("probe_ds")
            && app.app.pending_jobs() == 0
            && app
                .app
                .pane_load_state(0)
                .is_some_and(|state| *state == PaneLoadState::Loaded)
    });
    assert!(probe.dataset_calls() > 0, "dataset load reached the worker");

    // CSV export runs on the export worker; snapshot on the persistence worker.
    t.app.run_command(CMD_EXPORT);
    t.frame();
    let csv_out = root.path().join("probe_out.csv");
    t.set_text_input(ids::export_csv_path(), &csv_out.display().to_string());
    t.click_id(ids::export_csv_run());
    t.wait_until(Duration::from_secs(20), |app| {
        matches!(app.app.export_dialog().csv, ExportJobState::Done(_))
    });
    assert!(csv_out.exists());
    assert!(probe.export_calls() > 0, "export reached the worker");
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    assert!(probe.persistence_calls() > 0);
    assert_eq!(
        probe.violations(),
        0,
        "background work ran on the UI thread"
    );
}

#[test]
fn hidden_pane_symbols_and_timeframes_persist_across_layouts_and_restart() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 140);
    t.app.set_layout_mode(LayoutMode::FourGrid);
    t.wait_ready();
    t.app.set_active_pane(2);
    assert_eq!(t.app.active_pane_index(), 2);
    assert!(t.app.set_active_pane_symbol("ADAUSD"));
    t.wait_ready();
    assert!(t.app.set_active_pane_timeframe(Timeframe::M15));
    t.wait_ready();
    assert_eq!(t.app.pane_symbol(2), Some("ADAUSD"));
    assert_eq!(t.app.pane_timeframe(2), Some(Timeframe::M15));

    // Collapse to a single pane: pane slot 2 is hidden but must still be persisted.
    t.app.set_layout_mode(LayoutMode::Single);
    assert_eq!(t.app.visible_pane_count(), 1);
    assert_eq!(t.app.pane_symbol(2), Some("ADAUSD"));
    t.app.save_snapshot().expect("enqueue snapshot");
    t.wait_saved();
    drop(t);

    let mut t2 = TestApp::launch(&root, 140);
    assert_eq!(t2.app.layout_mode(), LayoutMode::Single);
    assert_eq!(t2.app.visible_pane_count(), 1);
    assert_eq!(t2.app.pane_symbol(0), Some("BTCUSD"));
    assert_eq!(t2.app.pane_symbol(2), Some("ADAUSD"));
    assert_eq!(t2.app.pane_timeframe(2), Some(Timeframe::M15));
    assert_eq!(t2.app.pane_symbol(3), Some("XRPUSD"));
    // Expanding the layout shows the restored hidden pane loaded from the workspace config.
    t2.app.set_layout_mode(LayoutMode::FourGrid);
    t2.wait_ready();
    assert_eq!(t2.app.pane_symbol(2), Some("ADAUSD"));
    assert_eq!(t2.app.pane_timeframe(2), Some(Timeframe::M15));
    assert_eq!(t2.app.pane_bar_count(2), 140);
}

#[test]
fn high_contrast_theme_round_trips_with_workspace_and_sidecar() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 120);
    t.app.set_theme(AppThemeKind::HighContrast);
    t.frame();
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    let prefs_path = root.workspace_dir().join("app-prefs.conf");
    let prefs_text = fs::read_to_string(&prefs_path).expect("prefs sidecar");
    assert!(prefs_text.contains("theme=high_contrast"));
    drop(t);

    // With both workspace + sidecar, high contrast survives.
    let t2 = TestApp::launch(&root, 120);
    assert_eq!(t2.app.settings().theme, AppThemeKind::HighContrast);
    drop(t2);

    // Even without the sidecar, the workspace `system` mapping restores high contrast.
    fs::remove_file(&prefs_path).expect("remove sidecar");
    let mut t3 = TestApp::launch(&root, 120);
    assert_eq!(t3.app.settings().theme, AppThemeKind::HighContrast);
    // A new snapshot recreates the sidecar with the explicit high_contrast id.
    t3.app.save_snapshot().expect("snapshot");
    t3.wait_saved();
    assert!(
        fs::read_to_string(&prefs_path)
            .expect("recreated sidecar")
            .contains("theme=high_contrast")
    );
    // Switching to light persists light in both places.
    t3.app.set_theme(AppThemeKind::Light);
    t3.frame();
    t3.app.save_snapshot().expect("snapshot light");
    t3.wait_saved();
    assert!(
        fs::read_to_string(&prefs_path)
            .expect("sidecar light")
            .contains("theme=light")
    );
    drop(t3);
    let mut t4 = TestApp::launch(&root, 120);
    assert_eq!(t4.app.settings().theme, AppThemeKind::Light);
    // Switching to dark persists dark (workspace `dark`, sidecar `dark`).
    t4.app.set_theme(AppThemeKind::Dark);
    t4.app.save_snapshot().expect("snapshot dark");
    t4.wait_saved();
    drop(t4);
    fs::remove_file(&prefs_path).expect("remove sidecar again");
    let t5 = TestApp::launch(&root, 120);
    assert_eq!(t5.app.settings().theme, AppThemeKind::Dark);
}

#[test]
fn cancel_racing_import_done_preserves_saved_dataset_and_report() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 100);
    let csv_path = root.path().join("race.csv");
    let mut csv = String::from("time,open,high,low,close,volume\n");
    for row in 0..900 {
        let time = 1_767_225_600_000 + i64::from(row) * 60_000;
        csv.push_str(&format!(
            "{time},{},{},{},{},{}\n",
            100.0 + f64::from(row) * 0.01,
            102.0 + f64::from(row) * 0.01,
            99.0 + f64::from(row) * 0.01,
            101.0 + f64::from(row) * 0.01,
            10.0 + f64::from(row)
        ));
    }
    fs::write(&csv_path, csv).expect("write csv");

    // Cancel immediately after starting the import: whether the worker already saved or was
    // stopped cooperatively, the report is preserved.
    t.key_mods(Key::Char('o'), ctrl());
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.set_text_input(ids::import_path(), &csv_path.display().to_string());
    t.set_text_input(ids::import_dataset(), "race_ds");
    t.click_id(ids::import_run());
    if matches!(t.app.import_phase(), ImportPhase::Running { .. }) {
        t.click_id(ids::import_cancel());
    }
    t.wait_until(Duration::from_secs(20), |app| {
        app.app.pending_jobs() == 0 && app.app.last_import_summary().is_some()
    });
    let summary = t.app.last_import_summary().expect("summary kept").clone();
    assert_eq!(summary.dataset, "race_ds");
    if summary.ok {
        assert_eq!(summary.bars, 900);
        assert!(root.datasets_dir().join("race_ds.ochb").exists());
        assert!(summary.error.is_none());
    } else {
        assert!(summary.error.is_some());
    }
    assert_eq!(t.app.dialog(), Some(Dialog::Import));

    // Closing the dialog while a larger import runs keeps the report once the worker finishes.
    let big_path = root.path().join("race_closed.csv");
    let mut big = String::from("time,open,high,low,close,volume\n");
    for row in 0..4_000 {
        let time = 1_767_225_600_000 + i64::from(row) * 60_000;
        big.push_str(&format!(
            "{time},{},{},{},{},{}\n",
            200.0 + f64::from(row) * 0.001,
            201.0 + f64::from(row) * 0.001,
            199.0 + f64::from(row) * 0.001,
            200.5 + f64::from(row) * 0.001,
            5.0
        ));
    }
    fs::write(&big_path, big).expect("write big csv");
    t.click_id(ids::import_cancel()); // back to Configure (or already Configure)
    if !matches!(t.app.import_phase(), ImportPhase::Configure) {
        t.click_id(ids::import_cancel());
    }
    t.set_text_input(ids::import_path(), &big_path.display().to_string());
    t.set_text_input(ids::import_dataset(), "race_closed");
    t.click_id(ids::import_run());
    if matches!(t.app.import_phase(), ImportPhase::Running { .. }) {
        // Cancel stops waiting for the job; the dialog closes while the worker may still be
        // finishing the save in the background.
        t.click_id(ids::import_cancel());
    }
    t.click_id(ids::import_close());
    assert_eq!(t.app.dialog(), None);
    t.wait_until(Duration::from_secs(20), |app| {
        app.app.pending_jobs() == 0
            && app
                .app
                .last_import_summary()
                .is_some_and(|summary| summary.dataset == "race_closed")
    });
    let closed_summary = t.app.last_import_summary().expect("report").clone();
    assert_eq!(closed_summary.dataset, "race_closed");
    if closed_summary.ok {
        assert!(root.datasets_dir().join("race_closed.ochb").exists());
        assert_eq!(closed_summary.bars, 4_000);
    } else {
        assert!(closed_summary.error.is_some());
    }
    // Reopening the dialog is never stuck in a stale running phase.
    t.key_mods(Key::Char('o'), ctrl());
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    assert!(matches!(t.app.import_phase(), ImportPhase::Configure));
}

#[test]
fn pane_config_full_identity_flows_into_keys_labels_and_display() {
    use ochart::drawings_ui::{
        SeriesBinding, drawing_to_storage_binding, partition_stored_drawings_bindings,
    };
    use ochart::state::PaneConfig;
    use ochart_core::{Expiry, MarketType, SeriesKey, Timeframe};

    let spot = PaneConfig::for_market("BINANCE", "BTCUSDT", MarketType::Spot, None, Timeframe::M1);
    let perp = PaneConfig::for_market(
        "BINANCE",
        "BTCUSDT",
        MarketType::Perpetual,
        None,
        Timeframe::M1,
    );
    let expiry = Expiry::parse("2026-03-27").expect("expiry");
    let future = PaneConfig::for_market(
        "DERIBIT",
        "BTC-27MAR26",
        MarketType::Future,
        Some(expiry),
        Timeframe::M5,
    );

    assert_eq!(
        spot.series_key(),
        SeriesKey::new("BINANCE", "BTCUSDT", Timeframe::M1).ok()
    );
    assert_eq!(spot.display_key(), "BINANCE:BTCUSDT 1m");
    assert_eq!(spot.source_label(), "BINANCE BTCUSDT");
    assert_ne!(spot.series_key(), perp.series_key());
    assert_eq!(
        perp.series_key().unwrap().market_type(),
        MarketType::Perpetual
    );
    assert!(perp.display_key().contains("BINANCE:BTCUSDT:perp"));
    assert!(perp.source_label().contains("Perp"));
    assert_eq!(future.series_key().unwrap().expiry(), Some(expiry));
    assert!(future.display_key().contains("future:2026-03-27"));
    assert!(future.source_label().contains("2026-03-27"));

    // Drawings bound to spot/perp/future of the same symbol never cross-partition.
    let spot_binding = SeriesBinding::from_pane(&spot);
    let perp_binding = SeriesBinding::from_pane(&perp);
    let future_binding = SeriesBinding::from_pane(&future);
    let engine = ochart_engine::Drawing::new(
        ochart_engine::DrawingId::new(1),
        ochart_engine::DrawingTool::Trendline,
        vec![
            ochart_engine::DataAnchor {
                time: 0,
                price: 100.0,
            },
            ochart_engine::DataAnchor {
                time: 60_000,
                price: 101.0,
            },
        ],
    );
    let spot_drawing =
        drawing_to_storage_binding(0, "main.single", &spot_binding, &engine).expect("spot drawing");
    let perp_drawing =
        drawing_to_storage_binding(1, "main.single", &perp_binding, &engine).expect("perp drawing");
    let future_drawing = drawing_to_storage_binding(2, "main.single", &future_binding, &engine)
        .expect("future drawing");
    assert_ne!(spot_drawing.id, perp_drawing.id);
    assert_eq!(spot_drawing.market_type, MarketType::Spot);
    assert_eq!(perp_drawing.market_type, MarketType::Perpetual);
    assert_eq!(future_drawing.expiry, Some(expiry));
    assert!(spot_binding.matches_record(&spot_drawing));
    assert!(!spot_binding.matches_record(&perp_drawing));
    assert!(!perp_binding.matches_record(&spot_drawing));
    assert!(!future_binding.matches_record(&perp_drawing));

    let mut warnings = Vec::new();
    let (restored, inactive) = partition_stored_drawings_bindings(
        &[
            spot_drawing.clone(),
            perp_drawing.clone(),
            future_drawing.clone(),
        ],
        &["main.single"],
        &[
            spot_binding.clone(),
            perp_binding.clone(),
            future_binding.clone(),
        ],
        &mut warnings,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(restored[0].len(), 1, "spot drawings restored on spot pane");
    assert_eq!(restored[1].len(), 1, "perp drawings restored on perp pane");
    assert_eq!(
        restored[2].len(),
        1,
        "future drawings restored on future pane"
    );
    assert_eq!(inactive.len(), 0);

    // Legacy unbound drawings still match any market.
    let legacy = ochart_storage::Drawing {
        id: "legacy".into(),
        tool: "horizontal_line".into(),
        layout_id: Some("main.single".into()),
        pane_id: Some("pane0".into()),
        anchors: vec![ochart_storage::DrawingAnchor {
            time_ms: 0,
            price: 100.0,
        }],
        ..ochart_storage::Drawing::default()
    };
    let (restored, inactive) = partition_stored_drawings_bindings(
        &[legacy],
        &["main.single"],
        &[perp_binding],
        &mut warnings,
    );
    assert_eq!(restored[0].len(), 1);
    assert!(inactive.is_empty());
}

#[test]
fn legacy_workspace_hydrates_as_spot_panes_and_drawings() {
    use ochart_core::{MarketType, Timeframe};
    use ochart_storage::{
        ImportMode, WorkspaceStore, document_from_slice, export_workspace_to_bytes,
    };

    let root = TestRoot::new();
    let mut legacy_doc = ochart_storage::WorkspaceDocument::default();
    legacy_doc.layouts.push(ochart_storage::Layout {
        id: "main.single".into(),
        name: "Main".into(),
        active_pane: 0,
        panes: vec![ochart_storage::Pane {
            id: "pane0".into(),
            title: None,
            series: Some(ochart_storage::SeriesRef {
                symbol: "BTCUSDT".into(),
                venue: Some("DEMO".into()),
                timeframe: "5m".into(),
                ..ochart_storage::SeriesRef::default()
            }),
        }],
    });
    legacy_doc.active_layout = Some("main.single".into());
    legacy_doc.drawings.push(ochart_storage::Drawing {
        id: "p0-s0-d1".into(),
        tool: "horizontal_line".into(),
        layout_id: Some("main.single".into()),
        pane_id: Some("pane0".into()),
        venue: Some("DEMO".into()),
        symbol: Some("BTCUSDT".into()),
        anchors: vec![ochart_storage::DrawingAnchor {
            time_ms: 0,
            price: 100.0,
        }],
        ..ochart_storage::Drawing::default()
    });
    let modern =
        String::from_utf8(export_workspace_to_bytes(&legacy_doc).expect("export")).expect("utf8");
    let legacy_json = modern
        .lines()
        .filter(|line| !line.contains("\"market_type\"") && !line.contains("\"expiry\""))
        .collect::<Vec<_>>()
        .join("\n");
    let restored = document_from_slice(legacy_json.as_bytes()).expect("legacy document");
    assert_eq!(restored, legacy_doc);
    assert_eq!(
        restored.layouts[0].panes[0]
            .series
            .as_ref()
            .expect("series")
            .market_type,
        MarketType::Spot
    );
    assert_eq!(restored.drawings[0].market_type, MarketType::Spot);

    // Seed the workspace directory with the legacy document, then let the app hydrate it.
    {
        let (mut store, _) = WorkspaceStore::open(root.workspace_dir()).expect("open store");
        store
            .import(&restored, ImportMode::Replace)
            .expect("import");
        store.snapshot().expect("snapshot");
    }
    let t = TestApp::launch(&root, 140);
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSDT"));
    assert_eq!(t.app.pane_venue(0), Some("DEMO"));
    assert_eq!(t.app.pane_timeframe(0), Some(Timeframe::M5));
    assert!(
        t.app
            .pane_chart(0)
            .expect("chart")
            .drawings
            .iter()
            .any(|drawing| drawing.tool == ochart_engine::DrawingTool::HorizontalLine),
        "legacy spot drawing restored"
    );
}

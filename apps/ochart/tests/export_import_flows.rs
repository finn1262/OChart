//! Export/import wiring tests: PNG active pane (with/without drawings, 1x/2x) via ImageCodec,
//! CSV bars + study values, workspace export/import (Replace/Merge + confirmation + validation
//! errors), invalid record skipping and the enhanced Import dialog (column map, timestamp unit,
//! duplicate policy, preview, validation report, dataset open in pane, persistence).

mod common;

use std::fs;
use std::time::Duration;

use common::{TestApp, TestRoot};
use ochart::commands::*;
use ochart::export::ExportJobState;
use ochart::ids;
use ochart::state::{AppThemeKind, Dialog, FeedState, ImportPhase, ImportPreviewState};
use ochart::studies::StudyStatus;
use ochart_core::{SeriesKey, Timeframe};
use ochart_data::demo_bars;
use ochart_indicators::BuiltinCatalog;
use ochart_platform::{ImageCodec, Key, Modifiers};
use ochart_platform_windows::WicCodec;
use ochart_sdk::StudySettings;

const BARS: usize = 160;

fn ctrl() -> Modifiers {
    Modifiers::NONE.with_ctrl()
}

fn plot_rect(t: &TestApp) -> ochart_render::Rect {
    t.app.pane_chart(0).unwrap().plot_rect(0).expect("plot")
}

fn wait_png(t: &mut TestApp) {
    t.wait_until(Duration::from_secs(90), |app| {
        matches!(
            app.app.export_dialog().png,
            ExportJobState::Done(_) | ExportJobState::Failed(_)
        )
    });
    assert!(
        matches!(t.app.export_dialog().png, ExportJobState::Done(_)),
        "PNG export failed: {:?}",
        t.app.export_dialog().png
    );
}

fn wait_csv(t: &mut TestApp) {
    t.wait_until(Duration::from_secs(30), |app| {
        matches!(
            app.app.export_dialog().csv,
            ExportJobState::Done(_) | ExportJobState::Failed(_)
        )
    });
    assert!(
        matches!(t.app.export_dialog().csv, ExportJobState::Done(_)),
        "CSV export failed: {:?}",
        t.app.export_dialog().csv
    );
}

fn wait_workspace_export(t: &mut TestApp) {
    t.wait_until(Duration::from_secs(30), |app| {
        matches!(
            app.app.export_dialog().workspace_export,
            ExportJobState::Done(_) | ExportJobState::Failed(_)
        )
    });
    assert!(
        matches!(
            t.app.export_dialog().workspace_export,
            ExportJobState::Done(_)
        ),
        "workspace export failed: {:?}",
        t.app.export_dialog().workspace_export
    );
}

fn wait_studies_settled(t: &mut TestApp) {
    t.wait_until(Duration::from_secs(30), |app| {
        let studies = app.app.pane_studies(0);
        studies
            .iter()
            .all(|study| !matches!(study.status, StudyStatus::Loading))
    });
}

fn draw_rect(t: &mut TestApp) {
    let plot = plot_rect(t);
    t.click_id(ids::rail_tool(5));
    t.click_at(plot.x + plot.w * 0.30, plot.y + plot.h * 0.30);
    t.click_at(plot.x + plot.w * 0.55, plot.y + plot.h * 0.55);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
}

#[test]
fn png_export_via_image_codec_with_and_without_drawings_at_1x_and_2x() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_viewport(1024, 720, 1.0);
    t.frame();
    draw_rect(&mut t);
    let pane_rect = t.app.pane_chart_rect(0).expect("pane rect");

    // Open the export dialog from the top-bar Export button.
    t.click_id(ids::top_export());
    assert_eq!(t.app.dialog(), Some(Dialog::Export));
    assert!(!t.app.settings().export_scale_2x);
    assert!(t.app.settings().export_include_drawings);

    let path_with = root.path().join("exports").join("pane-drawings.png");
    t.set_text_input(ids::export_png_path(), &path_with.display().to_string());
    t.click_id(ids::export_png_run());
    wait_png(&mut t);
    let done_message = t.app.export_dialog().png.label();
    assert!(done_message.contains("PNG "), "{done_message}");
    assert!(done_message.contains("saved to"), "{done_message}");
    assert!(path_with.exists());
    let bytes_with = fs::read(&path_with).expect("png bytes");
    assert!(bytes_with.starts_with(&[0x89, b'P', b'N', b'G']));
    let mut codec = WicCodec::new();
    let image_with = codec.decode_png(&bytes_with).expect("decode 1x");
    assert_eq!(
        (image_with.width, image_with.height),
        (pane_rect.w.round() as u32, pane_rect.h.round() as u32)
    );

    // Without drawings: same dimensions, different pixels in the drawing area.
    t.click_id(ids::export_png_drawings());
    assert!(!t.app.settings().export_include_drawings);
    let path_without = root.path().join("exports").join("pane-nodrawings.png");
    t.set_text_input(ids::export_png_path(), &path_without.display().to_string());
    t.click_id(ids::export_png_run());
    wait_png(&mut t);
    let image_without = codec
        .decode_png(&fs::read(&path_without).expect("png bytes"))
        .expect("decode no drawings");
    assert_eq!(
        (image_without.width, image_without.height),
        (image_with.width, image_with.height)
    );
    assert_ne!(
        image_without.rgba, image_with.rgba,
        "PNG with drawings must differ from PNG without drawings"
    );
    let differing = image_with
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(image_without.rgba.as_chunks::<4>().0.iter())
        .filter(|(left, right)| left != right)
        .count();
    assert!(differing > 200, "only {differing} pixels differ");

    // 2x scale doubles the pixel dimensions via the persisted export option.
    t.click_id(ids::export_png_scale2x());
    assert!(t.app.settings().export_scale_2x);
    let path_2x = root.path().join("exports").join("pane-2x.png");
    t.set_text_input(ids::export_png_path(), &path_2x.display().to_string());
    t.click_id(ids::export_png_run());
    wait_png(&mut t);
    let image_2x = codec
        .decode_png(&fs::read(&path_2x).expect("png 2x"))
        .expect("decode 2x");
    assert_eq!(
        (image_2x.width, image_2x.height),
        (image_with.width * 2, image_with.height * 2)
    );
    // Export options persist in the preferences sidecar.
    t.click_id(ids::export_close());
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    let prefs = fs::read_to_string(root.workspace_dir().join("app-prefs.conf")).expect("prefs");
    assert!(prefs.contains("export_scale_2x=1"), "{prefs}");
    assert!(prefs.contains("export_include_drawings=0"), "{prefs}");
    drop(t);

    let t2 = TestApp::launch(&root, BARS);
    assert!(t2.app.settings().export_scale_2x);
    assert!(!t2.app.settings().export_include_drawings);
}

#[test]
fn csv_export_contains_bars_and_study_values() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    // Add SMA from the top-bar Indicator menu.
    t.click_id(ids::top_indicator());
    t.click_id(ids::indicator_item("sma"));
    t.wait_until(Duration::from_secs(20), |app| {
        app.app
            .pane_studies(0)
            .first()
            .is_some_and(|study| study.status == StudyStatus::Ready)
    });
    let study = t.app.pane_studies(0)[0].clone();
    assert_eq!(study.indicator_id, "sma");

    t.app.run_command(CMD_EXPORT);
    assert_eq!(t.app.dialog(), Some(Dialog::Export));
    let path = root.path().join("exports").join("btcusd.csv");
    t.set_text_input(ids::export_csv_path(), &path.display().to_string());
    t.click_id(ids::export_csv_run());
    wait_csv(&mut t);
    assert!(path.exists());
    let text = fs::read_to_string(&path).expect("csv");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), BARS + 1, "header + one row per displayed bar");
    let header: Vec<&str> = lines[0].split(',').collect();
    assert_eq!(
        &header[..6],
        ["time", "open", "high", "low", "close", "volume"]
    );
    assert_eq!(header.len(), 7, "one SMA plot column: {header:?}");
    assert_eq!(header[6], format!("{}.sma", study.id));

    let bars = demo_bars(
        &SeriesKey::new("DEMO", "BTCUSD", Timeframe::M1).unwrap(),
        BARS,
        ochart::state::DEMO_END_TIME_MS,
    );
    let first: Vec<&str> = lines[1].split(',').collect();
    assert_eq!(first.len(), 7);
    assert_eq!(first[0].parse::<i64>().unwrap(), bars[0].time());
    assert!((first[4].parse::<f64>().unwrap() - bars[0].close()).abs() < 1e-6);
    assert_eq!(
        first[6], "",
        "warmup SMA value is an empty cell, never zero or stale"
    );
    let last: Vec<&str> = lines[BARS].split(',').collect();
    let catalog = BuiltinCatalog::new().unwrap();
    let definition = catalog.get("sma").unwrap();
    let expected = definition
        .compute(
            &bars,
            &StudySettings::from_defaults(definition.descriptor()),
        )
        .unwrap();
    let expected_last = expected.plots()[0].values()[BARS - 1];
    let exported_last: f64 = last[6].parse().expect("SMA value");
    assert!(
        (exported_last - expected_last).abs() <= expected_last.abs() * 1e-6,
        "exported {exported_last} vs batch {expected_last}"
    );
    assert!((last[4].parse::<f64>().unwrap() - bars[BARS - 1].close()).abs() < 1e-6);
    t.click_id(ids::export_close());
}

fn export_workspace_to(t: &mut TestApp, path: &std::path::Path) {
    t.app.run_command(CMD_EXPORT);
    assert_eq!(t.app.dialog(), Some(Dialog::Export));
    t.set_text_input(ids::export_ws_path(), &path.display().to_string());
    t.click_id(ids::export_ws_run());
    wait_workspace_export(t);
    assert!(path.exists(), "workspace export file written");
    t.click_id(ids::export_close());
    assert_eq!(t.app.dialog(), None);
}

#[test]
fn workspace_export_import_roundtrip_replace_merge_confirm_and_validation_errors() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_theme(AppThemeKind::Light);
    t.click_id(ids::top_indicator());
    t.click_id(ids::indicator_item("sma"));
    t.wait_until(Duration::from_secs(20), |app| {
        app.app
            .pane_studies(0)
            .first()
            .is_some_and(|study| study.status == StudyStatus::Ready)
    });
    draw_rect(&mut t);
    let original_geometry = t.app.pane_chart(0).unwrap().drawings[0].anchors.clone();

    let export_path = root.path().join("exported-workspace.json");
    export_workspace_to(&mut t, &export_path);
    let exported_text = fs::read_to_string(&export_path).expect("workspace export text");
    assert!(exported_text.contains("\"studies\""));
    assert!(exported_text.contains("\"drawings\""));
    let parsed = ochart_storage::import_workspace(&export_path).expect("valid exported workspace");
    assert_eq!(parsed.studies.len(), 1);
    assert_eq!(parsed.drawings.len(), 1);
    assert_eq!(parsed.watchlists.len(), 1);

    // Invalid file: validation error is surfaced in the dialog and no confirm modal opens.
    let bad_path = root.path().join("bad-workspace.json");
    fs::write(&bad_path, b"{ this is not valid json").expect("write bad workspace");
    t.app.run_command(CMD_EXPORT);
    t.set_text_input(ids::export_import_path(), &bad_path.display().to_string());
    t.click_id(ids::export_import_run());
    t.wait_until(Duration::from_secs(20), |app| {
        matches!(
            app.app.export_dialog().workspace_import,
            ExportJobState::Failed(_)
        )
    });
    assert_eq!(t.app.dialog(), Some(Dialog::Export));
    assert!(t.app.pending_workspace_import().is_none());
    let failure = t.app.export_dialog().workspace_import.label();
    assert!(failure.starts_with("Failed:"), "{failure}");
    t.frame();
    assert!(
        t.semantics_text().contains("Failed:"),
        "error shown in dialog"
    );

    // Cancel on the confirmation modal leaves the current workspace untouched.
    t.set_text_input(
        ids::export_import_path(),
        &export_path.display().to_string(),
    );
    t.click_id(ids::export_import_run());
    t.wait_until(Duration::from_secs(20), |app| {
        app.app.dialog() == Some(Dialog::WorkspaceImportConfirm)
    });
    assert!(t.app.pending_workspace_import().is_some());
    let text = t.semantics_text();
    assert!(text.contains("Confirm Merge workspace import"), "{text}");
    assert!(text.contains("Document:"), "{text}");
    t.click_id(ids::ws_import_cancel());
    assert_eq!(t.app.dialog(), None);
    assert!(t.app.pending_workspace_import().is_none());
    assert_eq!(t.app.pane_studies(0).len(), 1);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);

    // Merge: current workspace has an extra RSI study and a differently placed rectangle;
    // imported content is added (conflicting drawing id remapped) without losing current items.
    t.click_id(ids::top_indicator());
    t.click_id(ids::indicator_item("rsi"));
    t.wait_until(Duration::from_secs(20), |app| {
        app.app
            .pane_studies(0)
            .iter()
            .any(|study| study.indicator_id == "rsi" && study.status == StudyStatus::Ready)
    });
    let plot = plot_rect(&t);
    t.click_id(ids::rail_tool(5));
    t.click_at(plot.x + plot.w * 0.62, plot.y + plot.h * 0.60);
    t.click_at(plot.x + plot.w * 0.80, plot.y + plot.h * 0.78);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);

    t.app.run_command(CMD_EXPORT);
    t.set_text_input(
        ids::export_import_path(),
        &export_path.display().to_string(),
    );
    t.choose_dropdown(ids::export_import_mode(), 1); // Merge
    t.click_id(ids::export_import_run());
    t.wait_until(Duration::from_secs(20), |app| {
        app.app.dialog() == Some(Dialog::WorkspaceImportConfirm)
    });
    t.frame();
    assert!(
        t.semantics_text()
            .contains("Confirm Merge workspace import")
    );
    t.click_id(ids::ws_import_confirm());
    assert_eq!(t.app.dialog(), None);
    t.wait_ready();
    wait_studies_settled(&mut t);
    let studies = t.app.pane_studies(0);
    assert_eq!(
        studies.len(),
        2,
        "merge kept RSI and the duplicate SMA did not add a third"
    );
    assert!(studies.iter().any(|study| study.indicator_id == "rsi"));
    assert!(studies.iter().any(|study| study.indicator_id == "sma"));
    assert!(
        studies
            .iter()
            .all(|study| study.status == StudyStatus::Ready)
    );
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawings.len(),
        2,
        "merge kept both current rectangles and skipped the identical imported rectangle"
    );
    let drawing_ids: std::collections::BTreeSet<u64> = t
        .app
        .pane_chart(0)
        .unwrap()
        .drawings
        .iter()
        .map(|drawing| drawing.id.raw())
        .collect();
    assert_eq!(drawing_ids.len(), 2, "merged drawings keep unique ids");
    assert!(
        t.app
            .export_dialog()
            .workspace_import
            .label()
            .contains("merge")
    );
    assert!(
        t.app.recovery_notice().is_none(),
        "clean merge has no warning notice"
    );

    // Replace: switch theme to dark, then replace with the exported workspace (light, 1 study,
    // 1 drawing at the original geometry).
    t.app.set_theme(AppThemeKind::Dark);
    t.app.run_command(CMD_EXPORT);
    t.set_text_input(
        ids::export_import_path(),
        &export_path.display().to_string(),
    );
    t.choose_dropdown(ids::export_import_mode(), 0); // Replace
    t.click_id(ids::export_import_run());
    t.wait_until(Duration::from_secs(20), |app| {
        app.app.dialog() == Some(Dialog::WorkspaceImportConfirm)
    });
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("Confirm Replace workspace import"), "{text}");
    assert!(text.contains("Replace discards"), "{text}");
    t.click_id(ids::ws_import_confirm());
    assert_eq!(t.app.dialog(), None);
    t.wait_ready();
    wait_studies_settled(&mut t);
    assert_eq!(t.app.settings().theme, AppThemeKind::Light);
    let studies = t.app.pane_studies(0);
    assert_eq!(studies.len(), 1);
    assert_eq!(studies[0].indicator_id, "sma");
    assert_eq!(studies[0].status, StudyStatus::Ready);
    let drawings = &t.app.pane_chart(0).unwrap().drawings;
    assert_eq!(drawings.len(), 1);
    assert_eq!(drawings[0].anchors.len(), original_geometry.len());
    assert_eq!(drawings[0].anchors[0].time, original_geometry[0].time);
    assert!((drawings[0].anchors[0].price - original_geometry[0].price).abs() < 1e-3);
    assert!(
        t.app
            .export_dialog()
            .workspace_import
            .label()
            .contains("replace")
    );
    // The replaced workspace is persisted by the background worker.
    t.wait_saved();
}

#[test]
fn invalid_saved_drawings_and_studies_are_skipped_with_visible_warning() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    draw_rect(&mut t);
    let plot = plot_rect(&t);
    t.click_id(ids::rail_tool(1)); // Trendline -> will be corrupted in the exported JSON
    t.click_at(plot.x + plot.w * 0.20, plot.y + plot.h * 0.20);
    t.click_at(plot.x + plot.w * 0.40, plot.y + plot.h * 0.35);
    t.click_id(ids::top_indicator());
    t.click_id(ids::indicator_item("sma"));
    t.wait_until(Duration::from_secs(20), |app| {
        app.app
            .pane_studies(0)
            .first()
            .is_some_and(|study| study.status == StudyStatus::Ready)
    });
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    let export_path = root.path().join("records.json");
    export_workspace_to(&mut t, &export_path);

    let text = fs::read_to_string(&export_path).expect("export");
    assert!(
        text.contains("\"trend_line\""),
        "exported JSON has the trend line tool"
    );
    assert!(text.contains("\"sma\""), "exported JSON has the sma study");
    let corrupted = text
        .replace("\"trend_line\"", "\"bogus_tool\"")
        .replace("\"sma\"", "\"bogus_indicator\"");
    let corrupted_path = root.path().join("records-corrupt.json");
    fs::write(&corrupted_path, corrupted).expect("write corrupted workspace");
    // The corrupted document still passes schema validation (tool/indicator ids are identifiers).
    let imported = ochart_storage::import_workspace(&corrupted_path).expect("schema-valid");
    assert_eq!(imported.drawings.len(), 2);
    assert_eq!(imported.studies.len(), 1);

    t.app.run_command(CMD_EXPORT);
    t.set_text_input(
        ids::export_import_path(),
        &corrupted_path.display().to_string(),
    );
    t.choose_dropdown(ids::export_import_mode(), 0); // Replace
    t.click_id(ids::export_import_run());
    t.wait_until(Duration::from_secs(20), |app| {
        app.app.dialog() == Some(Dialog::WorkspaceImportConfirm)
    });
    t.click_id(ids::ws_import_confirm());
    t.wait_ready();
    t.frame();
    let warnings = t.app.load_warnings().to_vec();
    assert_eq!(warnings.len(), 2, "warnings: {warnings:?}");
    assert!(
        warnings.iter().any(|line| line.contains("bogus_tool")),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().any(|line| line.contains("bogus_indicator")),
        "{warnings:?}"
    );
    let notice = t.app.recovery_notice().expect("visible warning notice");
    assert!(
        notice.summary.contains("Skipped 2 invalid saved record"),
        "{}",
        notice.summary
    );
    let text = t.semantics_text();
    assert!(text.contains("Skipped 2 invalid saved record"), "{text}");
    assert!(text.contains("Details"), "{text}");
    // Valid rectangle survived; the invalid trend line and study were skipped.
    let drawings = &t.app.pane_chart(0).unwrap().drawings;
    assert_eq!(drawings.len(), 1);
    assert_eq!(drawings[0].tool, ochart_engine::DrawingTool::Rectangle);
    assert!(t.app.pane_studies(0).is_empty());
    assert_eq!(t.app.pane_chart(0).unwrap().panes[0].studies.len(), 0);
    // Details opens the recovery dialog listing the skipped records.
    t.click_id(ids::notice_details());
    assert_eq!(t.app.dialog(), Some(Dialog::Recovery));
    let text = t.semantics_text();
    assert!(text.contains("bogus_tool"), "{text}");
    t.click_id(ids::recovery_close());
    assert_eq!(t.app.dialog(), None);
}

#[test]
fn import_dialog_mapping_unit_duplicate_preview_report_and_open_dataset() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let csv_path = root.path().join("custom.csv");
    fs::write(
        &csv_path,
        "when;o;h;l;c;vol\n\
1700000000;100;102;99;101;10\n\
1700000060;101;103;100;102;12\n\
1700000060;101;104;100;103;14\n\
badtime;1;2;0.5;1;1\n\
1700000120;103;105;102;104;16\n",
    )
    .expect("write csv");

    t.key_mods(Key::Char('o'), ctrl());
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.set_text_input(ids::import_path(), &csv_path.display().to_string());
    t.set_text_input(ids::import_dataset(), "custom_ds");

    // Partial column map: only time filled -> preview fails with a clear validation message.
    t.set_text_input(ids::import_map_field(0), "when");
    t.click_id(ids::import_preview());
    t.wait_until(Duration::from_secs(15), |app| {
        matches!(
            app.app.import_dialog().preview,
            ImportPreviewState::Failed(_)
        )
    });
    match &t.app.import_dialog().preview {
        ImportPreviewState::Failed(message) => {
            assert!(message.contains("all six fields"), "{message}");
        }
        other => panic!("unexpected preview state {other:?}"),
    }
    t.frame();
    assert!(t.semantics_text().contains("all six fields"));

    // Complete explicit column map, timestamp unit override (seconds), duplicate policy.
    for (index, field) in ["when", "o", "h", "l", "c", "vol"].iter().enumerate() {
        t.set_text_input(ids::import_map_field(index), field);
    }
    t.choose_dropdown(ids::import_unit(), 1); // Seconds
    assert_eq!(t.app.import_dialog().timestamp_unit.label(), "Seconds (s)");
    // Reject duplicates: duplicate row becomes a skipped row.
    t.choose_dropdown(ids::import_dup_policy(), 2); // Reject duplicates
    t.click_id(ids::import_preview());
    t.wait_until(Duration::from_secs(15), |app| {
        matches!(app.app.import_dialog().preview, ImportPreviewState::Done(_))
    });
    let preview = match &t.app.import_dialog().preview {
        ImportPreviewState::Done(preview) => preview.clone(),
        other => panic!("unexpected preview state {other:?}"),
    };
    assert_eq!(preview.rows_read, 5);
    assert_eq!(preview.rows_accepted, 3);
    assert_eq!(preview.rows_skipped, 2);
    assert_eq!(preview.duplicates_removed, 1);
    assert_eq!(preview.detected_unit, "seconds");
    assert_eq!(preview.headers, ["when", "o", "h", "l", "c", "vol"]);
    assert!(preview.header_detected);
    assert_eq!(preview.rows.len(), 3);
    assert_eq!(preview.rows[0].time(), 1_700_000_000_000);
    assert!((preview.rows[0].open() - 100.0).abs() < 1e-9);
    assert!(!preview.skipped_details.is_empty());

    // Switch back to Keep latest: duplicate collapses to the last row.
    t.choose_dropdown(ids::import_dup_policy(), 0);
    assert!(matches!(
        t.app.import_dialog().preview,
        ImportPreviewState::Idle
    ));
    t.click_id(ids::import_preview());
    t.wait_until(Duration::from_secs(15), |app| {
        matches!(app.app.import_dialog().preview, ImportPreviewState::Done(_))
    });
    let preview = match &t.app.import_dialog().preview {
        ImportPreviewState::Done(preview) => preview.clone(),
        other => panic!("unexpected preview state {other:?}"),
    };
    assert_eq!(preview.rows_read, 5);
    assert_eq!(preview.rows_accepted, 4);
    assert_eq!(preview.rows_skipped, 1);
    assert_eq!(preview.duplicates_removed, 1);
    assert_eq!(preview.rows.len(), 3);
    assert_eq!(
        preview.rows[1].close(),
        103.0,
        "Keep latest keeps the second duplicate row"
    );
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("First valid rows"), "{text}");
    assert!(text.contains("timestamp: seconds"), "{text}");
    assert!(text.contains("when, o, h, l, c, vol"), "{text}");

    // Run the import on the worker, save the dataset and inspect the validation report.
    t.click_id(ids::import_run());
    t.wait_until(Duration::from_secs(20), |app| {
        matches!(app.app.import_phase(), ImportPhase::Done(_))
    });
    let summary = match t.app.import_phase() {
        ImportPhase::Done(summary) => summary.clone(),
        other => panic!("unexpected phase {other:?}"),
    };
    assert!(summary.ok, "import failed: {:?}", summary.error);
    assert_eq!(summary.dataset, "custom_ds");
    assert_eq!(summary.bars, 3);
    assert_eq!(summary.rows_read, 5);
    assert_eq!(summary.rows_accepted, 4);
    assert_eq!(summary.rows_skipped, 1);
    assert_eq!(summary.duplicates_removed, 1);
    assert_eq!(summary.detected_unit, "seconds");
    assert!(summary.saved_path.ends_with("custom_ds.ochb"));
    assert!(root.datasets_dir().join("custom_ds.ochb").exists());
    assert!(root.datasets_dir().join("custom_ds.meta.json").exists());
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("bars imported into custom_ds"), "{text}");
    assert!(text.contains("Open in active pane"), "{text}");

    // Open in active pane: dataset bars become the series with an explicit DATASET source and
    // OFFLINE feed state.
    t.click_id(ids::import_open());
    assert_eq!(t.app.dialog(), None);
    t.wait_until(Duration::from_secs(20), |app| {
        app.app.pane_dataset(0) == Some("custom_ds")
            && app
                .app
                .pane_load_state(0)
                .is_some_and(|state| *state == ochart::state::PaneLoadState::Loaded)
            && app.app.pending_jobs() == 0
    });
    assert_eq!(t.app.pane_bar_count(0), 3);
    assert_eq!(t.app.pane_venue(0), Some("DATASET"));
    assert_eq!(t.app.pane_symbol(0), Some("custom_ds"));
    assert_eq!(t.app.feed_state(), FeedState::Offline);
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.panes[0].series.key, "DATASET:custom_ds");
    assert_eq!(chart.panes[0].series.bars.len(), 3);
    assert_eq!(chart.panes[0].series.bars[0].time(), 1_700_000_000_000);
    assert!((chart.panes[0].series.bars[2].close() - 104.0).abs() < 1e-9);
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("OFFLINE"), "{text}");
    assert!(text.contains("DATASET custom_ds 1m"), "{text}");

    // The dataset pane persists across restart and reloads from the datasets folder.
    t.app.save_snapshot().expect("snapshot");
    t.wait_saved();
    drop(t);
    let mut t2 = TestApp::launch(&root, BARS);
    t2.wait_until(Duration::from_secs(20), |app| {
        app.app.pane_dataset(0) == Some("custom_ds")
            && app
                .app
                .pane_load_state(0)
                .is_some_and(|state| *state == ochart::state::PaneLoadState::Loaded)
            && app.app.pending_jobs() == 0
    });
    assert_eq!(t2.app.pane_bar_count(0), 3);
    assert_eq!(t2.app.feed_state(), FeedState::Offline);
    assert_eq!(t2.app.pane_venue(0), Some("DATASET"));
    t2.frame();
    let text = t2.semantics_text();
    assert!(
        text.contains("OFFLINE") && text.contains("DATASET custom_ds"),
        "{text}"
    );

    // Switching the pane back to the demo venue leaves dataset mode and restores LIVE.
    assert!(t2.app.set_pane_venue("DEMO"));
    t2.frame();
    t2.wait_ready();
    assert_eq!(t2.app.pane_dataset(0), None);
    assert_eq!(t2.app.pane_symbol(0), Some("BTCUSD"));
    assert_eq!(t2.app.feed_state(), FeedState::Live);
    assert_eq!(t2.app.pane_bar_count(0), BARS);
}
#[test]
fn workspace_import_clears_undo_history_for_replace_and_merge() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_theme(AppThemeKind::Light);
    t.frame();
    t.click_id(ids::top_indicator());
    t.click_id(ids::indicator_item("sma"));
    t.wait_until(Duration::from_secs(20), |app| {
        app.app
            .pane_studies(0)
            .first()
            .is_some_and(|study| study.status == StudyStatus::Ready)
    });
    draw_rect(&mut t);
    let export_path = root.path().join("undo-workspace.json");
    export_workspace_to(&mut t, &export_path);

    // Pre-import state with plenty of undo history: different symbol, extra study, extra
    // drawing, extra watchlist symbol and dark theme.
    assert!(t.app.set_active_pane_symbol("ETHUSD"));
    t.wait_ready();
    t.click_id(ids::top_indicator());
    t.click_id(ids::indicator_item("rsi"));
    t.wait_until(Duration::from_secs(20), |app| {
        app.app
            .pane_studies(0)
            .iter()
            .any(|study| study.indicator_id == "rsi" && study.status == StudyStatus::Ready)
    });
    let plot = plot_rect(&t);
    t.click_id(ids::rail_tool(5));
    t.click_at(plot.x + plot.w * 0.60, plot.y + plot.h * 0.60);
    t.click_at(plot.x + plot.w * 0.78, plot.y + plot.h * 0.78);
    // Drawings are bound to their symbol: the BTCUSD rectangle stays on BTCUSD and the newly
    // switched ETHUSD pane only contains the rectangle drawn here.
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
    assert!(t.app.add_watchlist_symbol("XRPUSD"));
    t.app.set_theme(AppThemeKind::Dark);
    assert_eq!(t.app.watchlist().len(), 4);
    let pre_depth = t.app.undo_depth();
    assert!(pre_depth >= 5, "pre-import undo depth {pre_depth}");

    // Replace import: history is cleared and Ctrl+Z / undo is a no-op.
    t.app.run_command(CMD_EXPORT);
    t.frame();
    t.set_text_input(
        ids::export_import_path(),
        &export_path.display().to_string(),
    );
    t.choose_dropdown(ids::export_import_mode(), 0);
    t.click_id(ids::export_import_run());
    t.wait_until(Duration::from_secs(20), |app| {
        app.app.dialog() == Some(Dialog::WorkspaceImportConfirm)
    });
    t.click_id(ids::ws_import_confirm());
    assert_eq!(t.app.dialog(), None);
    t.wait_ready();
    wait_studies_settled(&mut t);
    assert_eq!(
        t.app.undo_depth(),
        0,
        "Replace clears undo history (was {pre_depth})"
    );
    assert_eq!(t.app.redo_depth(), 0);
    t.key_mods(Key::Char('z'), ctrl());
    assert!(!t.app.undo(), "undo after import is a no-op");
    t.frame();
    assert_eq!(t.app.pane_symbol(0), Some("BTCUSD"));
    assert_eq!(t.app.settings().theme, AppThemeKind::Light);
    assert_eq!(t.app.watchlist(), ["BTCUSD", "ETHUSD", "SOLUSD"]);
    let studies = t.app.pane_studies(0);
    assert_eq!(studies.len(), 1);
    assert_eq!(studies[0].indicator_id, "sma");
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);

    // Merge import: an undoable edit before the merge is discarded too and imported content
    // stays in place after Ctrl+Z.
    t.click_id(ids::top_indicator());
    t.click_id(ids::indicator_item("rsi"));
    t.wait_until(Duration::from_secs(20), |app| {
        app.app
            .pane_studies(0)
            .iter()
            .any(|study| study.indicator_id == "rsi" && study.status == StudyStatus::Ready)
    });
    assert!(t.app.undo_depth() >= 1);
    t.app.run_command(CMD_EXPORT);
    t.frame();
    t.set_text_input(
        ids::export_import_path(),
        &export_path.display().to_string(),
    );
    t.choose_dropdown(ids::export_import_mode(), 1);
    t.click_id(ids::export_import_run());
    t.wait_until(Duration::from_secs(20), |app| {
        app.app.dialog() == Some(Dialog::WorkspaceImportConfirm)
    });
    t.click_id(ids::ws_import_confirm());
    assert_eq!(t.app.dialog(), None);
    t.wait_ready();
    wait_studies_settled(&mut t);
    assert_eq!(t.app.undo_depth(), 0, "Merge clears undo history");
    t.key_mods(Key::Char('z'), ctrl());
    assert!(!t.app.undo());
    t.frame();
    let studies = t.app.pane_studies(0);
    assert_eq!(
        studies.len(),
        2,
        "merged studies remain after Ctrl+Z: {:?}",
        studies
            .iter()
            .map(|study| study.indicator_id.clone())
            .collect::<Vec<_>>()
    );
    assert!(studies.iter().any(|study| study.indicator_id == "rsi"));
    assert!(studies.iter().any(|study| study.indicator_id == "sma"));
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 1);
}

#[test]
fn in_flight_png_export_finishes_before_drop_returns() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    draw_rect(&mut t);
    t.app.run_command(CMD_EXPORT);
    t.frame();
    let path = root.path().join("drop-export.png");
    t.set_text_input(ids::export_png_path(), &path.display().to_string());
    t.click_id(ids::export_png_run());
    // Drop immediately while the export worker may still be rendering/encoding: shutdown joins
    // the export worker so the PNG write completes before drop(t) returns.
    drop(t);
    assert!(path.exists(), "in-flight PNG export was cut off on drop");
    let bytes = fs::read(&path).expect("png bytes");
    assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    let mut codec = WicCodec::new();
    let image = codec.decode_png(&bytes).expect("valid PNG after drop");
    assert!(image.width > 0 && image.height > 0);
}

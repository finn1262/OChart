//! Golden image tests rendered on the CPU reference rasterizer with the deterministic bitmap
//! font. Goldens live in `tests/goldens/`; regenerate intentionally with
//! `OCHART_BLESS_GOLDENS=1 cargo test -p ochart --test goldens` and inspect every changed image.

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use common::{TestApp, TestRoot};
use ochart::commands::{CMD_EXPORT, CMD_STUDIES_PANEL, study_add_command};
use ochart::ids;
use ochart::state::{AppThemeKind, Dialog, LayoutMode};
use ochart::studies::StudyStatus;
use ochart_platform::{ImageCodec, ImageData, Key};
use ochart_platform_windows::WicCodec;
use ochart_render::RgbaImage;

const BARS: usize = 500;

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join(format!("{name}.png"))
}

fn assert_golden(name: &str, image: &RgbaImage) {
    let path = golden_path(name);
    let mut codec = WicCodec::new();
    if std::env::var("OCHART_BLESS_GOLDENS").as_deref() == Ok("1") {
        let data = ImageData::new(image.width, image.height, image.pixels.clone())
            .expect("valid golden image data");
        let png = codec.encode_png(&data).expect("encode golden PNG");
        fs::create_dir_all(path.parent().expect("golden dir")).expect("create golden dir");
        fs::write(&path, &png).expect("write golden");
        return;
    }
    let bytes = fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "missing golden {}: {error}; regenerate with OCHART_BLESS_GOLDENS=1 and inspect",
            path.display()
        )
    });
    assert!(
        bytes.starts_with(&[0x89, b'P', b'N', b'G']),
        "{} is not a PNG",
        path.display()
    );
    let decoded = codec
        .decode_png(&bytes)
        .unwrap_or_else(|error| panic!("failed to decode golden {}: {error}", path.display()));
    assert_eq!(
        (decoded.width, decoded.height),
        (image.width, image.height),
        "golden {} dimensions differ",
        path.display()
    );
    if decoded.rgba != image.pixels {
        let index = decoded
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(image.pixels.as_chunks::<4>().0.iter())
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        let pixel = index as u32;
        panic!(
            "golden {} pixel mismatch at ({}, {}); regenerate with OCHART_BLESS_GOLDENS=1 and inspect the diff",
            path.display(),
            pixel % image.width,
            pixel / image.width
        );
    }
}

fn finish(t: &mut TestApp) {
    // Keep the status strip deterministic: a saved workspace after intentional setup edits.
    let _ = t.app.save_snapshot();
    t.wait_saved();
    t.frame();
    t.frame();
}

#[test]
fn golden_shell_dark() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    assert!(t.app.is_ready());
    finish(&mut t);
    assert_golden("shell_dark", &t.render());
}

#[test]
fn golden_shell_light() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_theme(AppThemeKind::Light);
    finish(&mut t);
    assert!(t.semantics_text().contains("Autosave: Saved"));
    assert_golden("shell_light", &t.render());
}

#[test]
fn golden_shell_high_contrast() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_theme(AppThemeKind::HighContrast);
    finish(&mut t);
    assert_golden("shell_high_contrast", &t.render());
}

#[test]
fn golden_command_palette() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.key_mods(Key::Char('k'), ochart_platform::Modifiers::NONE.with_ctrl());
    assert!(t.output().palette_open);
    t.type_text("theme");
    assert!(t.output().palette_open);
    assert_golden("command_palette", &t.render());
}

#[test]
fn golden_settings_modal() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.click_id(ids::top_settings());
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    assert_golden("settings_modal", &t.render());
}

#[test]
fn golden_import_dialog() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.click_id(ids::top_palette());
    t.type_text("import");
    t.key(Key::Enter);
    assert_eq!(t.app.dialog(), Some(Dialog::Import));
    t.set_text_input(ids::import_path(), "C:\\data\\btc_1m.csv");
    t.set_text_input(ids::import_dataset(), "btc_1m_2026_12");
    assert_golden("import_dialog", &t.render());
}

#[test]
fn golden_layout_four_panes() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.set_layout_mode(LayoutMode::FourGrid);
    t.wait_ready();
    finish(&mut t);
    assert_eq!(t.app.pane_bar_count(0), BARS);
    assert_eq!(t.app.pane_bar_count(3), BARS);
    assert_golden("layout_four_panes", &t.render());
}

#[test]
fn golden_pane_error_state() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app
        .set_pane_error(0, "Simulated error: DEMO venue history unavailable. Retry on the pane or pick another symbol.");
    t.frame();
    t.frame();
    assert!(t.semantics_text().contains("Couldn't load BTCUSD"));
    assert!(t.semantics_text().contains("Retry"));
    assert_golden("pane_error_state", &t.render());
}

#[test]
fn golden_drawing_tool_and_selection() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let p1 = (rect.x + rect.w * 0.32, rect.y + rect.h * 0.28);
    let p2 = (rect.x + rect.w * 0.62, rect.y + rect.h * 0.52);
    // Arm the Rectangle tool (ALL index 5) and place a drawing.
    t.click_id(ids::rail_tool(5));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.drawings.len(), 1);
    assert!(chart.selection.is_some());
    // Show the Trendline tool selected in the rail while the drawing keeps its handles.
    t.click_id(ids::rail_tool(1));
    t.frame();
    assert_eq!(
        t.app.pane_chart(0).unwrap().drawing_tool.label(),
        "Trendline"
    );
    assert_golden("drawing_tool_and_selection", &t.render());
}

fn wait_studies_ready(t: &mut TestApp) {
    t.wait_until(Duration::from_secs(25), |app| {
        let studies = app.app.pane_studies(0);
        !studies.is_empty()
            && studies
                .iter()
                .all(|study| study.status == StudyStatus::Ready)
    });
}

#[test]
fn golden_studies_pane_legend() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    assert!(t.app.run_command(&study_add_command("sma")));
    assert!(t.app.run_command(&study_add_command("rsi")));
    wait_studies_ready(&mut t);
    let plot = t
        .app
        .pane_chart(0)
        .unwrap()
        .plot_rect(0)
        .expect("plot rect");
    t.mouse_move(plot.x + plot.w * 0.62, plot.y + plot.h * 0.40);
    t.frame();
    assert!(t.app.legend_lines(0).len() == 2);
    assert!(t.semantics_text().contains("2 studies"));
    finish(&mut t);
    assert_golden("studies_pane_legend", &t.render());
}

#[test]
fn golden_study_settings_modal() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    assert!(t.app.run_command(&study_add_command("sma")));
    wait_studies_ready(&mut t);
    t.app.run_command(CMD_STUDIES_PANEL);
    assert_eq!(t.app.dialog(), Some(Dialog::Studies));
    t.click_id(ids::studies_row_settings(0));
    assert_eq!(t.app.dialog(), Some(Dialog::StudySettings));
    assert!(t.semantics_text().contains("Simple Moving Average"));
    finish(&mut t);
    assert_eq!(
        t.app.autosave_state(),
        &ochart::state::AutosaveState::Saved,
        "finish() persists the workspace so the status strip shows Saved"
    );
    assert_golden("study_settings_modal", &t.render());
}

#[test]
fn golden_drawing_fib_measure_handles() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let rect = t.app.pane_chart_rect(0).expect("chart rect");
    let p1 = (rect.x + rect.w * 0.16, rect.y + rect.h * 0.16);
    let p2 = (rect.x + rect.w * 0.42, rect.y + rect.h * 0.46);
    let p3 = (rect.x + rect.w * 0.58, rect.y + rect.h * 0.62);
    let p4 = (rect.x + rect.w * 0.80, rect.y + rect.h * 0.82);
    // Fibonacci retracement (rail index 6).
    t.click_id(ids::rail_tool(6));
    t.click_at(p1.0, p1.1);
    t.click_at(p2.0, p2.1);
    let fib_id = t.app.pane_chart(0).unwrap().drawings[0].id;
    // Measure (rail index 8).
    t.click_id(ids::rail_tool(8));
    t.click_at(p3.0, p3.1);
    t.click_at(p4.0, p4.1);
    assert_eq!(t.app.pane_chart(0).unwrap().drawings.len(), 2);
    // Re-select the Fibonacci drawing so its handles are visible above the measure box.
    t.click_at((p1.0 + p2.0) * 0.5, (p1.1 + p2.1) * 0.5);
    let chart = t.app.pane_chart(0).unwrap();
    assert_eq!(chart.selection, Some(fib_id));
    assert_eq!(t.app.selected_drawings(), &[fib_id]);
    finish(&mut t);
    assert_golden("drawing_fib_measure_handles", &t.render());
}

#[test]
fn golden_export_dialog() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.app.run_command(CMD_EXPORT);
    assert_eq!(t.app.dialog(), Some(Dialog::Export));
    t.frame();
    let text = t.semantics_text();
    assert!(text.contains("PNG image (active pane)"), "{text}");
    assert!(text.contains("Workspace JSON import"), "{text}");
    assert_golden("export_dialog", &t.render());
}

#[test]
fn goldens_exist_and_are_decodable_png() {
    // Non-bless runs must still see every committed golden on disk.
    for name in [
        "shell_dark",
        "shell_light",
        "shell_high_contrast",
        "command_palette",
        "settings_modal",
        "import_dialog",
        "layout_four_panes",
        "pane_error_state",
        "drawing_tool_and_selection",
        "studies_pane_legend",
        "study_settings_modal",
        "drawing_fib_measure_handles",
        "export_dialog",
    ] {
        let path = golden_path(name);
        if std::env::var("OCHART_BLESS_GOLDENS").as_deref() == Ok("1") {
            continue;
        }
        let bytes = fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert!(
            bytes.starts_with(&[0x89, b'P', b'N', b'G']),
            "{name} is a PNG"
        );
        assert!(bytes.len() > 10_000, "{name} has real content");
    }
}

//! Left drawing toolbar: drawing tool buttons, magnet/hide/lock toggles, undo/redo and delete.

use super::*;

fn tool_code(tool: DrawingTool) -> &'static str {
    match tool {
        DrawingTool::Select => "SEL",
        DrawingTool::Trendline => "TL",
        DrawingTool::Ray => "RAY",
        DrawingTool::HorizontalLine => "HL",
        DrawingTool::VerticalLine => "VL",
        DrawingTool::Rectangle => "BOX",
        DrawingTool::Fibonacci => "FIB",
        DrawingTool::Text => "TXT",
        DrawingTool::Measure => "MEA",
        DrawingTool::Circle => "CIR",
        DrawingTool::Path => "PATH",
        DrawingTool::Brush => "BRU",
        DrawingTool::LongPosition => "LONG",
        DrawingTool::ShortPosition => "SHRT",
        _ => match tool.spec().category {
            ochart_engine::ToolCategory::Lines => "LINE",
            ochart_engine::ToolCategory::Channels => "CHAN",
            ochart_engine::ToolCategory::Pitchforks => "PFRK",
            ochart_engine::ToolCategory::Fibonacci => "FIB",
            ochart_engine::ToolCategory::Gann => "GANN",
            ochart_engine::ToolCategory::ChartPatterns => "PAT",
            ochart_engine::ToolCategory::ElliottWaves => "ELL",
            ochart_engine::ToolCategory::Cycles => "CYC",
            ochart_engine::ToolCategory::Forecasting => "FORE",
            ochart_engine::ToolCategory::VolumeBased => "VOL",
            ochart_engine::ToolCategory::Measurers => "MEAS",
            ochart_engine::ToolCategory::OptionsStrategies => "OPT",
            ochart_engine::ToolCategory::Brushes => "BRU",
            ochart_engine::ToolCategory::Arrows => "ARW",
            ochart_engine::ToolCategory::Shapes => "SHAP",
            ochart_engine::ToolCategory::TextAndNotes => "NOTE",
            ochart_engine::ToolCategory::Content => "CONT",
            ochart_engine::ToolCategory::Icons => "ICON",
            ochart_engine::ToolCategory::Cursors => "CURS",
        },
    }
}

pub(super) fn tool_icon(tool: DrawingTool) -> BuiltinIcon {
    match tool {
        DrawingTool::Select => BuiltinIcon::Check,
        DrawingTool::Trendline => BuiltinIcon::Edit,
        DrawingTool::Ray => BuiltinIcon::ChevronRight,
        DrawingTool::HorizontalLine => BuiltinIcon::Minus,
        DrawingTool::VerticalLine => BuiltinIcon::Dots,
        DrawingTool::Rectangle => BuiltinIcon::List,
        DrawingTool::Fibonacci => BuiltinIcon::SortAsc,
        DrawingTool::Text => BuiltinIcon::Info,
        DrawingTool::Measure => BuiltinIcon::Search,
        DrawingTool::Circle => BuiltinIcon::Circle,
        DrawingTool::Path => BuiltinIcon::Path,
        DrawingTool::Brush => BuiltinIcon::Brush,
        DrawingTool::LongPosition => BuiltinIcon::LongPosition,
        DrawingTool::ShortPosition => BuiltinIcon::ShortPosition,
        _ => match tool.spec().category {
            ochart_engine::ToolCategory::Fibonacci | ochart_engine::ToolCategory::Gann => {
                BuiltinIcon::SortAsc
            }
            ochart_engine::ToolCategory::TextAndNotes | ochart_engine::ToolCategory::Content => {
                BuiltinIcon::Info
            }
            ochart_engine::ToolCategory::Measurers => BuiltinIcon::Search,
            ochart_engine::ToolCategory::Brushes => BuiltinIcon::Brush,
            ochart_engine::ToolCategory::Shapes | ochart_engine::ToolCategory::Arrows => {
                BuiltinIcon::Circle
            }
            ochart_engine::ToolCategory::Lines | ochart_engine::ToolCategory::Channels => {
                BuiltinIcon::Edit
            }
            _ => BuiltinIcon::List,
        },
    }
}

pub(super) fn tool_hint(tool: DrawingTool) -> &'static str {
    if tool == DrawingTool::Select {
        "cursor: select and pan"
    } else if tool == DrawingTool::Path {
        "click to add points; Enter, double-click or click the first/last point to finish; Esc cancels"
    } else if tool == DrawingTool::Brush {
        "drag to draw freehand; Esc cancels"
    } else if tool.is_position() {
        "click the entry, then the target/stop level"
    } else if tool.requires_two_clicks() {
        "click two points"
    } else if tool.is_one_click() {
        "click once to place"
    } else {
        "drag between two points"
    }
}

/// True when the window is short enough that the single-column 14-tool rail no longer fits;
/// the rail then widens and lays its tool buttons out in two columns so every control stays
/// visible without scrolling.
pub(super) fn compact_rail(data: &AppData) -> bool {
    let dpi = data.viewport.dpi_scale.max(0.5);
    (data.viewport.height_px as f32) / dpi < 760.0
}

/// Logical width of the left rail: the theme token normally, widened for the compact two-column
/// layout on short windows.
pub(super) fn rail_width(theme: &Theme, data: &AppData) -> f32 {
    if compact_rail(data) {
        72.0
    } else {
        theme.sizes.rail_width
    }
}

pub(super) fn rail(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let active_index = data.active_index();
    let active_pane = &data.panes[active_index];
    let active_tool = active_pane.chart.drawing_tool;
    let compact = compact_rail(data);
    ui.frame_box_fill(
        id("rail"),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .padding(Insets::symmetric(0.0, 6.0))
            .gap(4.0),
        |ui| {
            // The full 14-tool rail can exceed short windows; scroll it so every tool, toggle
            // and undo/redo/delete control stays reachable at any window height.
            ui.scroll_area(id("rail.scroll"), |ui| {
                ui.column_gap(id("rail.content"), 4.0, |ui| {
                    ui.styled_text("TOOL", TypeToken::Caption, theme.text.muted);
                    ui.styled_text(
                        tool_code(active_tool),
                        TypeToken::BodyStrong,
                        theme.accent.text,
                    );
                    ui.grid(
                        id("rail.tools"),
                        if compact { 2 } else { 1 },
                        if compact { 2.0 } else { 4.0 },
                        |ui| {
                            for (index, tool) in DrawingTool::ALL.iter().enumerate() {
                                let tip = format!("{} ({})", tool.label(), tool_hint(*tool));
                                ui.tooltip(&tip, |ui| {
                                    ui.icon_button(
                                        ids::rail_tool(index),
                                        tool_icon(*tool),
                                        tool.label(),
                                    );
                                });
                            }
                        },
                    );
                    ui.space(0.0, 4.0);
                    ui.styled_text("MAG", TypeToken::Caption, theme.text.muted);
                    let magnet_tip = if data.settings.magnet {
                        "Magnet snap to OHLC: on (click to turn off)"
                    } else {
                        "Magnet snap to OHLC: off (click to turn on)"
                    };
                    ui.tooltip(magnet_tip, |ui| {
                        ui.toggle(ids::rail_magnet(), data.settings.magnet, "");
                    });
                    let hide_active = crate::drawings_ui::rail_hide_active(data);
                    let has_selection =
                        !data.selected_drawings.is_empty() || active_pane.chart.selection.is_some();
                    ui.styled_text("HIDE", TypeToken::Caption, theme.text.muted);
                    let hide_tip = match (hide_active, has_selection) {
                        (true, true) => "Show the focused drawing(s)",
                        (true, false) => "Show all drawings",
                        (false, true) => "Hide the focused drawing(s)",
                        (false, false) => "Hide all drawings",
                    };
                    ui.tooltip(hide_tip, |ui| {
                        ui.toggle(ids::rail_hide(), hide_active, "");
                    });
                    let lock_active = crate::drawings_ui::rail_lock_active(data);
                    ui.styled_text("LOCK", TypeToken::Caption, theme.text.muted);
                    let lock_tip = match (lock_active, has_selection) {
                        (true, true) => "Unlock the focused drawing(s)",
                        (true, false) => "Unlock all drawings",
                        (false, true) => "Lock the focused drawing(s)",
                        (false, false) => "Lock all drawings",
                    };
                    ui.tooltip(lock_tip, |ui| {
                        ui.toggle(ids::rail_lock(), lock_active, "");
                    });
                    ui.space(0.0, 4.0);
                    let undo_tip = data
                        .history
                        .next_undo_label()
                        .map(|label| format!("Undo {label}"))
                        .unwrap_or_else(|| String::from("Nothing to undo"));
                    ui.with_enabled(data.history.undo_depth() > 0, |ui| {
                        ui.tooltip(&undo_tip, |ui| {
                            ui.icon_button(ids::rail_undo(), BuiltinIcon::ChevronLeft, "Undo");
                        });
                    });
                    let redo_tip = data
                        .history
                        .next_redo_label()
                        .map(|label| format!("Redo {label}"))
                        .unwrap_or_else(|| String::from("Nothing to redo"));
                    ui.with_enabled(data.history.redo_depth() > 0, |ui| {
                        ui.tooltip(&redo_tip, |ui| {
                            ui.icon_button(ids::rail_redo(), BuiltinIcon::ChevronRight, "Redo");
                        });
                    });
                    let has_selection =
                        active_pane.chart.selection.is_some() || !data.selected_drawings.is_empty();
                    ui.with_enabled(has_selection, |ui| {
                        ui.tooltip("Delete the selected drawing", |ui| {
                            ui.icon_button(
                                ids::rail_delete(),
                                BuiltinIcon::Trash,
                                "Delete drawing",
                            );
                        });
                    });
                });
            });
        },
    );
}

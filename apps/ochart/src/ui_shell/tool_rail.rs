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
    }
}

fn tool_icon(tool: DrawingTool) -> BuiltinIcon {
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
    }
}

fn tool_hint(tool: DrawingTool) -> &'static str {
    if tool == DrawingTool::Select {
        "cursor: select and pan"
    } else if tool.requires_two_clicks() {
        "click two points"
    } else if tool.is_one_click() {
        "click once to place"
    } else {
        "drag between two points"
    }
}

pub(super) fn rail(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let active_index = data.active_index();
    let active_pane = &data.panes[active_index];
    let active_tool = active_pane.chart.drawing_tool;
    ui.frame_box_fill(
        id("rail"),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .padding(Insets::symmetric(4.0, 6.0))
            .gap(4.0),
        |ui| {
            ui.styled_text("TOOL", TypeToken::Caption, theme.text.muted);
            ui.styled_text(
                tool_code(active_tool),
                TypeToken::BodyStrong,
                theme.accent.text,
            );
            for (index, tool) in DrawingTool::ALL.iter().enumerate() {
                let tip = format!("{} ({})", tool.label(), tool_hint(*tool));
                ui.tooltip(&tip, |ui| {
                    ui.icon_button(ids::rail_tool(index), tool_icon(*tool), tool.label());
                });
            }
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
            ui.styled_text("HIDE", TypeToken::Caption, theme.text.muted);
            let hide_tip = if data.hide_drawings {
                "Hide all drawings: on"
            } else {
                "Hide all drawings: off"
            };
            ui.tooltip(hide_tip, |ui| {
                ui.toggle(ids::rail_hide(), data.hide_drawings, "");
            });
            ui.styled_text("LOCK", TypeToken::Caption, theme.text.muted);
            let lock_tip = if data.lock_drawings {
                "Lock all drawings: on"
            } else {
                "Lock all drawings: off"
            };
            ui.tooltip(lock_tip, |ui| {
                ui.toggle(ids::rail_lock(), data.lock_drawings, "");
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
                    ui.icon_button(ids::rail_delete(), BuiltinIcon::Trash, "Delete drawing");
                });
            });
        },
    );
}

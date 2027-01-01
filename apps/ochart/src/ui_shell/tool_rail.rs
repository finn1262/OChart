//! Left drawing toolbar: legacy quick tools, OChart-native category buttons with `>` arrow
//! flyouts covering the full 102-tool catalogue, chart-management utilities and undo/redo.

use super::*;
use ochart_engine::ToolCategory;
use ochart_ui::BuiltinIcon;

/// Short code of the active tool shown in the rail header.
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
            ToolCategory::Lines => "LINE",
            ToolCategory::Channels => "CHAN",
            ToolCategory::Pitchforks => "PFRK",
            ToolCategory::Fibonacci => "FIB",
            ToolCategory::Gann => "GANN",
            ToolCategory::ChartPatterns => "PAT",
            ToolCategory::ElliottWaves => "ELL",
            ToolCategory::Cycles => "CYC",
            ToolCategory::Forecasting => "FORE",
            ToolCategory::VolumeBased => "VOL",
            ToolCategory::Measurers => "MEAS",
            ToolCategory::OptionsStrategies => "OPT",
            ToolCategory::Brushes => "BRU",
            ToolCategory::Arrows => "ARW",
            ToolCategory::Shapes => "SHAP",
            ToolCategory::TextAndNotes => "NOTE",
            ToolCategory::Content => "CONT",
            ToolCategory::Icons => "ICON",
            ToolCategory::Cursors => "CURS",
        },
    }
}

/// OChart-native vector icon for a tool, derived from its shared catalogue spec.
pub(super) fn tool_icon(tool: DrawingTool) -> BuiltinIcon {
    match tool {
        DrawingTool::Select => BuiltinIcon::Check,
        DrawingTool::Trendline => BuiltinIcon::Edit,
        DrawingTool::HorizontalLine => BuiltinIcon::Minus,
        DrawingTool::VerticalLine => BuiltinIcon::Dots,
        DrawingTool::Rectangle => BuiltinIcon::List,
        DrawingTool::Fibonacci => BuiltinIcon::Levels,
        DrawingTool::Text => BuiltinIcon::TextGlyph,
        DrawingTool::Measure => BuiltinIcon::Ruler,
        DrawingTool::Circle => BuiltinIcon::Circle,
        DrawingTool::Path => BuiltinIcon::Path,
        DrawingTool::Brush => BuiltinIcon::Brush,
        DrawingTool::LongPosition => BuiltinIcon::LongPosition,
        DrawingTool::ShortPosition => BuiltinIcon::ShortPosition,
        DrawingTool::Eraser => BuiltinIcon::Eraser,
        DrawingTool::CrossCursor => BuiltinIcon::Crosshair,
        _ => category_icon(tool.spec().category),
    }
}

/// OChart-native vector icon for a tool category.
pub(super) fn category_icon(category: ToolCategory) -> BuiltinIcon {
    match category {
        ToolCategory::Cursors => BuiltinIcon::Crosshair,
        ToolCategory::Lines => BuiltinIcon::Edit,
        ToolCategory::Channels => BuiltinIcon::Channel,
        ToolCategory::Pitchforks => BuiltinIcon::Path,
        ToolCategory::Fibonacci => BuiltinIcon::Levels,
        ToolCategory::Gann => BuiltinIcon::Gann,
        ToolCategory::ChartPatterns => BuiltinIcon::Shapes,
        ToolCategory::ElliottWaves => BuiltinIcon::SortAsc,
        ToolCategory::Cycles => BuiltinIcon::Refresh,
        ToolCategory::Forecasting => BuiltinIcon::LongPosition,
        ToolCategory::VolumeBased => BuiltinIcon::Chart,
        ToolCategory::Measurers => BuiltinIcon::Ruler,
        ToolCategory::OptionsStrategies => BuiltinIcon::SortDesc,
        ToolCategory::Brushes => BuiltinIcon::Brush,
        ToolCategory::Arrows => BuiltinIcon::Arrow,
        ToolCategory::Shapes => BuiltinIcon::Shapes,
        ToolCategory::TextAndNotes => BuiltinIcon::TextGlyph,
        ToolCategory::Content => BuiltinIcon::Folder,
        ToolCategory::Icons => BuiltinIcon::Info,
    }
}

/// Tooltip hint including placement instructions and the bound shortcut.
pub(super) fn tool_hint(tool: DrawingTool) -> String {
    let mut hint = String::new();
    if let Some(shortcut) = tool.spec().shortcut {
        hint.push_str(shortcut);
        hint.push_str(" — ");
    }
    hint.push_str(match tool {
        DrawingTool::Select => "cursor: select and pan",
        DrawingTool::Path => {
            "click to add points; Enter, double-click or click the first/last point to finish; Esc cancels"
        }
        DrawingTool::Brush => "drag to draw freehand; Esc cancels",
        DrawingTool::Eraser => "drag over drawings to erase; Ctrl+drag partially erases",
        _ if tool.is_position() => "click the entry, then the target/stop level",
        _ if tool.requires_two_clicks() => "click two points",
        _ if tool.is_one_click() => "click once to place",
        _ => "drag between two points",
    });
    hint
}

/// Logical width of the left rail (wide enough for a category icon and its `>` flyout arrow).
pub(super) fn rail_width(_theme: &Theme, _data: &AppData) -> f32 {
    72.0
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
            .padding(Insets::symmetric(1.0, 2.0))
            .gap(1.0),
        |ui| {
            ui.scroll_area(id("rail.scroll"), |ui| {
                ui.column_gap(id("rail.content"), 1.0, |ui| {
                    ui.tooltip(
                        &format!("{} — {}", tool_code(active_tool), tool_hint(active_tool)),
                        |ui| {
                            ui.styled_text(
                                &format!("TOOL: {}", tool_code(active_tool)),
                                TypeToken::BodyStrong,
                                theme.accent.text,
                            );
                        },
                    );
                    // Quick tools preserve the classic flat rail ids at the top of the rail
                    // while the category rows below cover the complete 102-tool catalogue.
                    ui.grid(id("rail.quick"), 2, 1.0, |ui| {
                        for (index, tool) in DrawingTool::ALL.iter().enumerate() {
                            let tip = format!("{} ({})", tool.spec().name, tool_hint(*tool));
                            ui.tooltip(&tip, |ui| {
                                ui.icon_button_active(
                                    ids::rail_tool(index),
                                    tool_icon(*tool),
                                    tool.spec().name,
                                    active_tool == *tool,
                                );
                            });
                        }
                    });
                    ui.grid(id("rail.util"), 2, 1.0, |ui| {
                        let magnet_tip = if data.settings.magnet {
                            format!(
                                "Magnet: {:?} (click to turn off, > for modes)",
                                data.settings.magnet_mode
                            )
                        } else {
                            String::from("Magnet: off (click for strong, > for modes)")
                        };
                        ui.tooltip(&magnet_tip, |ui| {
                            ui.icon_button_active(
                                ids::rail_magnet(),
                                BuiltinIcon::Magnet,
                                "Magnet",
                                data.settings.magnet,
                            );
                        });
                        ui.tooltip("Magnets: Off / Weak / Strong / Snap to indicators", |ui| {
                            ui.icon_button(
                                ids::rail_magnets(),
                                BuiltinIcon::ArrowRight,
                                "Magnets flyout",
                            );
                        });
                        let hide_active = crate::drawings_ui::rail_hide_active(data);
                        ui.tooltip("Hide / show drawings and indicators", |ui| {
                            ui.icon_button_active(
                                ids::rail_hide(),
                                if hide_active {
                                    BuiltinIcon::EyeOff
                                } else {
                                    BuiltinIcon::Eye
                                },
                                "Hide drawings",
                                hide_active,
                            );
                        });
                        ui.tooltip(
                            "Hide flyout (drawings, indicators, positions and orders)",
                            |ui| {
                                ui.icon_button(
                                    ids::rail_hide_flyout(),
                                    BuiltinIcon::ArrowRight,
                                    "Hide flyout",
                                );
                            },
                        );
                        let lock_active = crate::drawings_ui::rail_lock_active(data);
                        ui.tooltip("Lock / unlock drawings", |ui| {
                            ui.icon_button_active(
                                ids::rail_lock(),
                                if lock_active {
                                    BuiltinIcon::Lock
                                } else {
                                    BuiltinIcon::Unlock
                                },
                                "Lock drawings",
                                lock_active,
                            );
                        });
                        ui.tooltip("Lock flyout (drawings, indicators, all)", |ui| {
                            ui.icon_button(
                                ids::rail_lock_flyout(),
                                BuiltinIcon::ArrowRight,
                                "Lock flyout",
                            );
                        });
                        ui.tooltip("Remove objects (drawings / indicators / both)", |ui| {
                            ui.icon_button(
                                ids::rail_remove_flyout(),
                                BuiltinIcon::ArrowRight,
                                "Remove objects flyout",
                            );
                        });
                        ui.tooltip("Object tree / Data window panel", |ui| {
                            ui.icon_button_active(
                                ids::rail_object_tree(),
                                BuiltinIcon::List,
                                "Object tree",
                                data.show_object_tree,
                            );
                        });
                        ui.tooltip("Zoom in: drag a rectangle over the plot", |ui| {
                            ui.icon_button(
                                ids::rail_zoom_in_rect(),
                                BuiltinIcon::ZoomIn,
                                "Zoom in rectangle",
                            );
                        });
                    });
                    ui.checkbox(
                        ids::rail_keep_drawing(),
                        data.settings.keep_drawing,
                        "Keep drawing",
                    );
                    ui.grid(id("rail.history"), 3, 1.0, |ui| {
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
                        let has_selection = active_pane.chart.selection.is_some()
                            || !data.selected_drawings.is_empty();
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
                    ui.column_gap(id("rail.categories"), 1.0, |ui| {
                        for category in ToolCategory::ALL {
                            let tools = category.tools();
                            let default_tool = tools[0];
                            let tip = match default_tool.spec().shortcut {
                                Some(shortcut) => format!(
                                    "{} ({shortcut}) — > for {} tools in {}",
                                    default_tool.spec().name,
                                    tools.len(),
                                    category.label()
                                ),
                                None => format!(
                                    "{} — > for {} tools in {}",
                                    default_tool.spec().name,
                                    tools.len(),
                                    category.label()
                                ),
                            };
                            ui.row_gap(id(&format!("rail.cat.row.{category:?}")), 2.0, |ui| {
                                ui.tooltip(&tip, |ui| {
                                    ui.icon_button_active(
                                        ids::category_tool(category),
                                        category_icon(category),
                                        category.label(),
                                        active_tool == default_tool || tools.contains(&active_tool),
                                    );
                                });
                                ui.tooltip(
                                    &format!("{}: {} tools", category.label(), tools.len()),
                                    |ui| {
                                        ui.icon_button(
                                            ids::category_flyout(category),
                                            BuiltinIcon::ArrowRight,
                                            "More tools",
                                        );
                                    },
                                );
                            });
                        }
                    });
                });
            });
        },
    );
}

//! Right-side Object tree / Data window panel (P2-26).
//!
//! Lists the active symbol's drawings with type, visibility (eye), lock, select, clone and delete
//! controls, nested groups, multi-select, header actions and two-way sync with chart selection.

use super::*;
use ochart_core::format::format_price;
use ochart_engine::{Drawing, DrawingId};
use ochart_ui::{BuiltinIcon, Insets, TypeToken};

/// Tab labels of the right-side panel.
pub(crate) const TABS: [&str; 2] = ["Object tree", "Data window"];

pub(super) fn object_tree_panel(ui: &mut UiFrame<'_>, data: &AppData, width: f32) {
    let theme = ui.theme().clone();
    ui.frame_box_fill(
        ids::object_tree_panel(),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .border(theme.strokes.hairline, theme.borders.default)
            .padding(Insets::symmetric(4.0, 6.0))
            .gap(4.0),
        |ui| {
            ui.tabs(ids::object_tree_tabs(), &TABS, data.object_tree_tab);
            ui.space(0.0, 2.0);
            if data.object_tree_tab == 0 {
                object_tree(ui, data, width);
            } else {
                data_window(ui, data);
            }
        },
    );
}

fn object_tree(ui: &mut UiFrame<'_>, data: &AppData, width: f32) {
    let theme = ui.theme().clone();
    let pane = data.active_index();
    let drawings = &data.panes[pane].chart.drawings;
    let selected: Vec<DrawingId> = data
        .object_tree_selected
        .iter()
        .copied()
        .filter(|id| drawings.iter().any(|d| d.id == *id))
        .collect();
    // Header actions: Create a group of drawings, Clone/Copy, Move to, Manage layout drawings.
    ui.grid(ids::object_tree_actions(), 2, 2.0, |ui| {
        ui.with_enabled(selected.len() >= 2, |ui| {
            ui.tooltip("Create a group from the selected drawings", |ui| {
                ui.button_with_icon(ids::object_tree_group(), BuiltinIcon::Group, "Create group");
            });
        });
        ui.with_enabled(!selected.is_empty(), |ui| {
            ui.tooltip("Clone and copy the selected drawings", |ui| {
                ui.button_with_icon(ids::object_tree_clone(), BuiltinIcon::Keep, "Clone, Copy");
            });
        });
        ui.with_enabled(!selected.is_empty(), |ui| {
            ui.tooltip("Move the selected drawings to another pane", |ui| {
                ui.button(ids::object_tree_move_to(), "Move to");
            });
        });
        ui.tooltip("Show layout drawing summary", |ui| {
            ui.button(ids::object_tree_manage_layout(), "Manage layout");
        });
    });
    ui.styled_text(
        &format!("{} object(s)", drawings.len()),
        TypeToken::Caption,
        theme.text.muted,
    );
    ui.scroll_area(ids::object_tree_scroll(), |ui| {
        ui.column_gap(ids::object_tree_rows(), 2.0, |ui| {
            if drawings.is_empty() {
                ui.label_muted("No drawings on this symbol");
                return;
            }
            let mut groups: Vec<String> = Vec::new();
            for drawing in drawings {
                if let Some(group) = drawing.param("group")
                    && !groups.iter().any(|existing| existing == group)
                {
                    groups.push(group.to_owned());
                }
            }
            for group in &groups {
                ui.styled_text(group, TypeToken::BodyStrong, theme.accent.text);
                for (index, drawing) in drawings
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| d.param("group") == Some(group.as_str()))
                {
                    drawing_row(ui, data, pane, index, drawing, width);
                }
            }
            for (index, drawing) in drawings.iter().enumerate() {
                if drawing.param("group").is_none() {
                    drawing_row(ui, data, pane, index, drawing, width);
                }
            }
        });
    });
}

fn drawing_row(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    pane: usize,
    index: usize,
    drawing: &Drawing,
    width: f32,
) {
    let theme = ui.theme().clone();
    let drawing_id = drawing.id;
    let is_selected = data.selected_drawings.contains(&drawing_id)
        || data.panes[pane].chart.selection == Some(drawing_id)
        || data.object_tree_selected.contains(&drawing_id);
    let fill = if is_selected {
        theme.surfaces.active
    } else {
        theme.surfaces.panel
    };
    ui.frame_box(
        ids::object_tree_row(pane, drawing_id),
        FrameStyle::new()
            .fill(fill)
            .padding(Insets::symmetric(2.0, 2.0))
            .gap(1.0),
        |ui| {
            ui.row_gap(
                ochart_ui::id(&format!(
                    "object_tree.row.inner.{}.{}",
                    pane,
                    drawing_id.raw()
                )),
                2.0,
                |ui| {
                    // Fixed-width icon buttons first so the name button receives the remainder and
                    // no action is clipped in the 248 DIP right-side panel.
                    let _ = width;
                    ui.tooltip(
                        if drawing.visible {
                            "Hide drawing"
                        } else {
                            "Show drawing"
                        },
                        |ui| {
                            ui.icon_button(
                                ids::object_tree_visible(pane, drawing_id),
                                if drawing.visible {
                                    BuiltinIcon::Eye
                                } else {
                                    BuiltinIcon::EyeOff
                                },
                                "Visibility",
                            );
                        },
                    );
                    ui.tooltip(
                        if drawing.locked {
                            "Unlock drawing"
                        } else {
                            "Lock drawing"
                        },
                        |ui| {
                            ui.icon_button(
                                ids::object_tree_lock(pane, drawing_id),
                                if drawing.locked {
                                    BuiltinIcon::Lock
                                } else {
                                    BuiltinIcon::Unlock
                                },
                                "Lock",
                            );
                        },
                    );
                    ui.tooltip("Clone drawing", |ui| {
                        ui.icon_button(
                            ids::object_tree_clone_row(pane, drawing_id),
                            BuiltinIcon::Keep,
                            "Clone",
                        );
                    });
                    ui.tooltip("Delete drawing", |ui| {
                        ui.icon_button(
                            ids::object_tree_delete(pane, drawing_id),
                            BuiltinIcon::Trash,
                            "Delete",
                        );
                    });
                    let name = format!("#{} {}", index + 1, drawing.tool.spec().name);
                    ui.tooltip(
                        &format!("{name} — select (Ctrl+click for multi-select)"),
                        |ui| {
                            ui.button(ids::object_tree_select(pane, drawing_id), &name);
                        },
                    );
                },
            );
        },
    );
}

fn data_window(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let pane = data.active_index();
    let runtime = &data.panes[pane];
    let decimals = runtime.price_decimals();
    let bar = runtime.bars.last();
    ui.styled_text(
        &format!(
            "{} · {}",
            runtime.config.symbol,
            runtime.config.timeframe.code()
        ),
        TypeToken::BodyStrong,
        theme.text.primary,
    );
    if let Some(bar) = bar {
        for (label, value) in [
            ("Open", bar.open()),
            ("High", bar.high()),
            ("Low", bar.low()),
            ("Close", bar.close()),
        ] {
            ui.row_gap(id(&format!("data.window.{label}")), 4.0, |ui| {
                ui.label_muted(label);
                ui.label_strong(&format_price(value, decimals));
            });
        }
        ui.row_gap(id("data.window.volume"), 4.0, |ui| {
            ui.label_muted("Volume");
            ui.label_strong(&format!("{:.2}", bar.volume()));
        });
    } else {
        ui.label_muted("No bar data loaded");
    }
}

//! Studies panel, study settings editor inputs and compute diagnostics dialog.

use super::*;
use crate::studies;

pub(super) fn studies_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let pane_index = data.active_index();
    let pane = &data.panes[pane_index];
    let studies_list = &pane.studies;
    ui.modal_with(
        ids::dlg_studies(),
        ModalOptions::new("Studies").width(760.0),
        |ui| {
            ui.row_centered(id("studies.header.row"), 8.0, |ui| {
                ui.label_secondary(&format!(
                    "Active pane: {} ({})",
                    pane.config.display_key(),
                    studies::studies_summary(pane)
                ));
            });
            ui.row_centered(id("studies.add.row"), 8.0, |ui| {
                let labels: Vec<&str> = BUILTIN_STUDIES.iter().map(|(_, label, _)| *label).collect();
                let selected = data.studies_panel_add.min(labels.len().saturating_sub(1));
                ui.dropdown_with(
                    ids::studies_add_dropdown(),
                    &labels,
                    selected,
                    DropdownOptions::new().width(220.0).label("Study to add"),
                );
                ui.button(ids::studies_add(), "Add");
                ui.spacer();
                ui.button(ids::studies_diag(), "Diagnostics...");
            });
            ui.caption("Built-in studies compute on a background worker; loading studies never show old values.");
            if studies_list.is_empty() {
                ui.empty_state(
                    id("studies.empty"),
                    EmptyStateOptions::new(
                        BuiltinIcon::List,
                        "No studies on this pane",
                        "Pick a built-in study above and press Add, or choose one from the top-bar Indicator menu.",
                    ),
                );
            } else {
                ui.column(id("studies.list"), |ui| {
                    for (index, study) in studies_list.iter().enumerate() {
                        let placement = data
                            .catalog
                            .get(&study.indicator_id)
                            .and_then(|definition| definition.descriptor().plots().first().cloned())
                            .map(|plot| match plot.placement() {
                                PlotPlacement::Overlay => "Overlay",
                                PlotPlacement::OwnPane => "Own pane",
                            })
                            .unwrap_or("Overlay");
                        let (status_text, status_color) = match &study.status {
                            studies::StudyStatus::Ready => ("ready", theme.status.success),
                            studies::StudyStatus::Loading => ("calculating...", theme.status.info),
                            studies::StudyStatus::Error(_) => ("error", theme.status.danger),
                        };
                        ui.frame_box(
                            id(&format!("studies.row.{index}")),
                            ochart_ui::FrameStyle::new()
                                .fill(theme.surfaces.panel)
                                .border(1.0, theme.borders.default)
                                .padding(ochart_ui::Insets::symmetric(8.0, 3.0))
                                .gap(2.0),
                            |ui| {
                                ui.row_centered(
                                    id(&format!("studies.row.{index}.row")),
                                    6.0,
                                    |ui| {
                                        ui.label_strong(&study.name);
                                        ui.caption(placement);
                                        ui.tooltip(&study.status.label(), |ui| {
                                            ui.styled_text(
                                                status_text,
                                                TypeToken::Caption,
                                                status_color,
                                            );
                                        });
                                        ui.spacer();
                                        ui.with_enabled(index > 0, |ui| {
                                            ui.button(ids::studies_row_up(index), "Up");
                                        });
                                        ui.with_enabled(index + 1 < studies_list.len(), |ui| {
                                            ui.button(ids::studies_row_down(index), "Down");
                                        });
                                        ui.button(ids::studies_row_settings(index), "Settings");
                                        ui.button(ids::studies_row_remove(index), "Remove");
                                    },
                                );
                            },
                        );
                    }
                });
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("studies.footer"), 8.0, |ui| {
                ui.caption("Add, remove, reorder and settings changes are undoable with Ctrl+Z.");
                ui.spacer();
                ui.primary_button(ids::studies_done(), "Done");
            });
        },
    );
}

pub(super) fn study_settings_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let Some(editor) = data.study_editor.as_ref() else {
        return;
    };
    let Some(descriptor) = data
        .catalog
        .get(&editor.indicator_id)
        .map(|definition| definition.descriptor().clone())
    else {
        return;
    };
    ui.modal_with(
        ids::dlg_study_settings(),
        ModalOptions::new("Study settings").width(580.0),
        |ui| {
            ui.subheading(&format!("{} ({})", descriptor.name(), editor.instance_id));
            ui.caption(descriptor.description());
            ui.space(0.0, 2.0);
            for spec in descriptor.inputs() {
                input_row(ui, spec, editor, &theme);
            }
            let draft = editor.draft_settings();
            ui.caption(&format!("Draft: {}", studies::summary_of_settings(&draft)));
            if let Some(error) = &editor.error {
                ui.styled_text(
                    &format!("Invalid settings: {error}"),
                    TypeToken::Caption,
                    theme.status.danger,
                );
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("study.editor.footer"), 8.0, |ui| {
                ui.button(ids::study_editor_reset(), "Reset to defaults");
                ui.spacer();
                ui.button(ids::study_editor_cancel(), "Cancel");
                ui.primary_button(ids::study_editor_apply(), "Apply");
            });
        },
    );
}

fn input_row(
    ui: &mut UiFrame<'_>,
    spec: &InputSpec,
    editor: &studies::StudyEditorState,
    theme: &ochart_ui::Theme,
) {
    let widget_id = ids::study_editor_input(spec.id());
    let current = editor
        .draft
        .get(spec.id())
        .cloned()
        .unwrap_or_else(|| spec.default_value().clone());
    ui.row_centered(id(&format!("study.editor.row.{}", spec.id())), 8.0, |ui| {
        ui.caption(spec.label());
        if let Some(min) = spec.min() {
            ui.styled_text(&format!("min {min}"), TypeToken::Caption, theme.text.muted);
        }
        if let Some(max) = spec.max() {
            ui.styled_text(&format!("max {max}"), TypeToken::Caption, theme.text.muted);
        }
        ui.spacer();
        match spec.default_value() {
            InputValue::Int(_) => {
                let (min, max, step, _) = studies::numeric_input_bounds(spec);
                let value = match current {
                    InputValue::Int(number) => number as f64,
                    _ => 0.0,
                };
                ui.numeric_input_with(
                    widget_id,
                    value,
                    NumericInputOptions::new()
                        .range(min, max)
                        .step(step)
                        .decimals(0)
                        .width(140.0)
                        .label(spec.label()),
                );
            }
            InputValue::Float(_) => {
                let (min, max, step, decimals) = studies::numeric_input_bounds(spec);
                let value = match current {
                    InputValue::Float(number) => number,
                    _ => 0.0,
                };
                ui.numeric_input_with(
                    widget_id,
                    value,
                    NumericInputOptions::new()
                        .range(min, max)
                        .step(step)
                        .decimals(decimals)
                        .width(140.0)
                        .label(spec.label()),
                );
            }
            InputValue::Bool(_) => {
                let checked = matches!(current, InputValue::Bool(true));
                ui.toggle(widget_id, checked, spec.label());
            }
            InputValue::Choice(_) => {
                let choices: Vec<&str> = spec.choices().iter().map(String::as_str).collect();
                let current_choice = match &current {
                    InputValue::Choice(choice) => choice.as_str(),
                    _ => "",
                };
                let selected = choices
                    .iter()
                    .position(|choice| *choice == current_choice)
                    .unwrap_or(0);
                ui.dropdown_with(
                    widget_id,
                    &choices,
                    selected,
                    DropdownOptions::new().width(180.0).label(spec.label()),
                );
            }
        }
    });
}

pub(super) fn diagnostics_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_diagnostics(),
        ModalOptions::new("Compute diagnostics").width(820.0),
        |ui| {
            ui.toggle(
                ids::diagnostics_swarm_toggle(),
                data.settings.study_swarm_enabled,
                "Run studies through the compute swarm",
            );
            let mode = if data.settings.study_swarm_enabled {
                format!(
                    "Execution mode: ComputeSwarm ({} workers, {} work units) in ochart_indicators.",
                    data.settings.swarm_workers, data.settings.swarm_budget_units
                )
            } else {
                String::from(
                    "Execution mode: incremental IndicatorRuntime on the study worker thread.",
                )
            };
            ui.caption(&mode);
            ui.space(0.0, 2.0);
            ui.label_secondary("Last swarm run");
            match &data.swarm_last {
                None => {
                    ui.caption("No compute swarm run yet. Enable the swarm or run a comparison below.");
                }
                Some(info) => {
                    ui.caption(&format!(
                        "Studies: {} - workers: {} - budget: {} units - elapsed: {} ms - total cost: {} units - fallback to single: {}",
                        info.items,
                        info.workers,
                        info.budget_units,
                        info.elapsed_ms,
                        info.total_cost_units,
                        if info.fallback_to_single { "yes" } else { "no" }
                    ));
                    if !info.skipped_items.is_empty() {
                        ui.styled_text(
                            &format!("Skipped item ids (budget exhausted): {:?}", info.skipped_items),
                            TypeToken::Caption,
                            theme.status.warning,
                        );
                    }
                    ui.column_gap(id("diagnostics.logs"), 2.0, |ui| {
                        for (index, entry) in info.logs.iter().take(5).enumerate() {
                            let role = match entry.role() {
                                ochart_indicators::AgentRole::Producer => "producer",
                                ochart_indicators::AgentRole::Reviewer => "reviewer",
                            };
                            let line = format!(
                                "#{index} [{role}] {} | {} | {} ms | {} units | x{} | {}",
                                entry.agent_id(),
                                entry.task(),
                                entry.duration_ms(),
                                entry.cost_units(),
                                entry.attempts(),
                                entry.outcome()
                            );
                            let _ = ui.label_ellipsis(&line);
                        }
                    });
                }
            }
            ui.space(0.0, 4.0);
            ui.label_secondary("Swarm vs single comparison (active pane studies + bars)");
            ui.caption("Runs the same studies through ComputeSwarm and ComputeSwarm::run_single on the study worker and compares outputs within 1e-9.");
            ui.row_centered(id("diagnostics.compare.row"), 8.0, |ui| {
                ui.button(ids::diagnostics_compare(), "Run comparison");
                if let Some(SwarmCompareState::Running { request_id }) = &data.swarm_compare {
                    ui.spinner(
                        id("diagnostics.compare.spinner"),
                        Some("Comparing on a worker thread..."),
                    );
                    ui.caption(&format!("Job #{request_id}"));
                }
            });
            if let Some(error) = &data.swarm_compare_error {
                ui.styled_text(
                    &format!("Comparison could not run: {error}"),
                    TypeToken::Caption,
                    theme.status.danger,
                );
            }
            if let Some(result) = &data.swarm_compare_result {
                let _ = ui.label_ellipsis(&format!(
                    "Comparison: {} studies on {} bars - swarm {} ms ({} units) vs single {} ms ({} units)",
                    result.items,
                    result.bars,
                    result.swarm_elapsed_ms,
                    result.swarm_cost_units,
                    result.single_elapsed_ms,
                    result.single_cost_units
                ));
                let _ = ui.label_ellipsis(&format!(
                    "Equal within tolerance: {} - {}",
                    if result.equal { "yes" } else { "no" },
                    result.detail
                ));
                for (index, entry) in result.logs.iter().take(4).enumerate() {
                    let role = match entry.role() {
                        ochart_indicators::AgentRole::Producer => "producer",
                        ochart_indicators::AgentRole::Reviewer => "reviewer",
                    };
                    let line = format!(
                        "  #{index} [{role}] {} | {} ms | {} units | {}",
                        entry.agent_id(),
                        entry.duration_ms(),
                        entry.cost_units(),
                        entry.outcome()
                    );
                    let _ = ui.label_ellipsis(&line);
                }
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("diagnostics.footer"), 8.0, |ui| {
                ui.spacer();
                ui.primary_button(ids::diagnostics_close(), "Close");
            });
        },
    );
}

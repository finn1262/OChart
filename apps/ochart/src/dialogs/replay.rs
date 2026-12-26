//! Replay start dialog: mode picker, date/bar input and validation errors.

use super::*;

pub(super) fn replay_start_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    let active = &data.panes[data.active_index()].config;
    let bars = data.panes[data.active_index()].bars.len();
    let mode_labels: Vec<&str> = ReplayStartMode::ALL
        .iter()
        .map(|mode| mode.label())
        .collect();
    let mode_index = ReplayStartMode::ALL
        .iter()
        .position(|mode| *mode == data.replay_ui.start_mode)
        .unwrap_or(0);
    ui.modal_with(
        ids::dlg_replay_start(),
        ModalOptions::new("Start replay").width(600.0),
        |ui| {
            ui.caption(&format!(
                "Replay runs on the active pane ({}:{} {} {}) over {} loaded bars. Charts, studies and alerts only see bars up to the cursor; live updates are buffered until replay exits.",
                active.venue,
                active.symbol,
                active.timeframe.code(),
                if active.is_dataset() { "dataset" } else { "series" },
                bars
            ));
            ui.row_centered(id("replay.start.row.mode"), 8.0, |ui| {
                ui.caption("Start at");
                ui.spacer();
                ui.dropdown_with(
                    ids::replay_start_mode(),
                    &mode_labels,
                    mode_index,
                    DropdownOptions::new().width(220.0).label("Replay start position"),
                );
            });
            match data.replay_ui.start_mode {
                ReplayStartMode::DateOrBar => {
                    ui.text_input_with(
                        ids::replay_start_input(),
                        TextInputOptions::new("YYYY-MM-DD, unix ms or bar #")
                            .label("Start date, Unix ms or bar number")
                            .fill(),
                    );
                    ui.caption("YYYY-MM-DD uses UTC midnight (first bar at or after); values of 10,000,000,000 or more are Unix epoch milliseconds; smaller digits are 1-based bar numbers. Out-of-range values are clamped.");
                }
                ReplayStartMode::LastBar => {
                    ui.caption("Starts paused at the current last bar (already at the end until you seek back).");
                }
                ReplayStartMode::FirstBar => {
                    ui.caption("Starts paused with the first bar as the replay cursor.");
                }
            }
            if let Some(error) = &data.replay_ui.start_error {
                ui.styled_text(error, TypeToken::Caption, theme.status.danger);
            }
            ui.space(0.0, 4.0);
            ui.row_centered(id("replay.start.footer"), 8.0, |ui| {
                ui.caption("Space: play/pause | Left/Right: step | Up/Down: speed");
                ui.spacer();
                ui.button(ids::replay_start_cancel(), "Cancel");
                ui.primary_button(ids::replay_start_begin(), "Start replay");
            });
        },
    );
}

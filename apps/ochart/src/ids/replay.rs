//! Replay start dialog and replay control bar ids.

use super::*;

/// Replay start modal id.
pub fn dlg_replay_start() -> Id {
    ochart_ui::id("dlg.replay_start")
}

/// Replay start mode dropdown.
pub fn replay_start_mode() -> Id {
    ochart_ui::id("replay.start.mode")
}

/// Replay start date/bar input.
pub fn replay_start_input() -> Id {
    ochart_ui::id("replay.start.input")
}

/// Replay start Begin button.
pub fn replay_start_begin() -> Id {
    ochart_ui::id("replay.start.begin")
}

/// Replay start Cancel button.
pub fn replay_start_cancel() -> Id {
    ochart_ui::id("replay.start.cancel")
}

/// Active replay control bar container.
pub fn replay_bar() -> Id {
    ochart_ui::id("replay.bar")
}

/// Replay play/pause button.
pub fn replay_play_pause() -> Id {
    ochart_ui::id("replay.play_pause")
}

/// Replay step-forward button.
pub fn replay_step() -> Id {
    ochart_ui::id("replay.step")
}

/// Replay step-back button.
pub fn replay_step_back() -> Id {
    ochart_ui::id("replay.step_back")
}

/// Replay speed dropdown.
pub fn replay_speed() -> Id {
    ochart_ui::id("replay.speed")
}

/// Replay jump-to-date input.
pub fn replay_jump_input() -> Id {
    ochart_ui::id("replay.jump.input")
}

/// Replay jump-go button.
pub fn replay_jump_go() -> Id {
    ochart_ui::id("replay.jump.go")
}

/// Replay exit button.
pub fn replay_exit() -> Id {
    ochart_ui::id("replay.exit")
}

/// Alert editor series caption showing the selected series label.
pub fn replay_cursor_label() -> Id {
    ochart_ui::id("replay.cursor")
}

/// Replay buffering indicator.
pub fn replay_buffering() -> Id {
    ochart_ui::id("replay.buffering")
}

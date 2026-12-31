//! UI actions for the grouped timeframe dropdown, Edit list and custom interval entry.

use ochart_core::Timeframe;
use ochart_ui::Id;

use ochart_platform::{InputEvent, Key, MouseButton};
use ochart_ui::{Role, UiOutput};

use super::*;
use crate::state::TimeframeMenuState;
use crate::timeframe_menu::{
    IntervalAvailability, MenuRow, compact_rows, edit_list_rows, interval_capability,
    parse_custom_interval,
};

fn focused_role(out: &UiOutput) -> Option<Role> {
    let focused = out.focused?;
    out.semantics_root()?.find(focused).map(|node| node.role)
}

fn role_takes_typing(role: Option<Role>) -> bool {
    matches!(
        role,
        Some(
            Role::TextInput
                | Role::ComboBox
                | Role::TabList
                | Role::Tab
                | Role::Slider
                | Role::Menu
                | Role::MenuItem
        )
    )
}

impl App {
    /// Rows currently rendered by the timeframe menu, using the same capability rules.
    pub fn timeframe_menu_rows(&self) -> Vec<MenuRow> {
        let pane = &self.data.panes[self.data.active_index()];
        let active = pane.config.timeframe;
        let is_live_source =
            !pane.config.is_dataset() && !pane.config.venue.eq_ignore_ascii_case(DEMO_VENUE);
        let descriptor = if is_live_source {
            self.adapter_provider.adapter(&pane.config.venue)
        } else {
            None
        };
        let descriptor = descriptor.as_deref().map(|adapter| adapter.descriptor());
        if self.data.timeframe_menu.edit_list {
            edit_list_rows(
                &self.data.settings.timeframe_favourites,
                &self.data.settings.timeframe_menu_intervals,
                descriptor,
                is_live_source,
            )
        } else {
            compact_rows(
                &self.data.settings.timeframe_favourites,
                &self.data.settings.timeframe_menu_intervals,
                descriptor,
                is_live_source,
                active,
            )
        }
    }

    /// Toggles the floating grouped interval menu (and clears stale search errors).
    pub(crate) fn toggle_timeframe_menu(&mut self) {
        if self.data.timeframe_menu.open {
            self.close_timeframe_menu();
        } else {
            self.open_timeframe_menu_with_seed("");
        }
    }

    /// Closes the floating interval menu and clears its search draft.
    pub(crate) fn close_timeframe_menu(&mut self) {
        self.data.timeframe_menu = TimeframeMenuState::default();
        self.ui.set_text(ids::tf_search_input(), "");
    }

    /// Updates the search draft and inline validation message.
    pub(crate) fn set_timeframe_menu_search(&mut self, text: String) {
        self.data.timeframe_menu.search = text.clone();
        self.data.timeframe_menu.error = if text.trim().is_empty() {
            None
        } else {
            parse_custom_interval(&text).err()
        };
        self.ui.set_text(ids::tf_search_input(), &text);
    }

    /// Opens the interval menu with an optional keyboard-typed seed (number keys / Comma).
    pub(crate) fn open_timeframe_menu_with_seed(&mut self, seed: &str) {
        let menu = &mut self.data.timeframe_menu;
        menu.open = true;
        menu.edit_list = false;
        menu.search = seed.to_owned();
        menu.error = None;
        self.ui.set_text(ids::tf_search_input(), seed);
    }

    /// Handles a click on any timeframe-menu widget; returns true when consumed.
    pub(crate) fn handle_timeframe_menu_click(&mut self, widget: Id) -> bool {
        if widget == ids::top_timeframe() {
            self.toggle_timeframe_menu();
            return true;
        }
        if !self.data.timeframe_menu.open {
            return false;
        }
        if widget == ids::tf_edit_list_toggle() {
            self.data.timeframe_menu.edit_list = !self.data.timeframe_menu.edit_list;
            self.data.timeframe_menu.error = None;
            return true;
        }
        let rows = self.timeframe_menu_rows();
        for (index, row) in rows.iter().enumerate() {
            if widget == ids::tf_row_star(index) {
                self.toggle_timeframe_favourite(row.timeframe);
                return true;
            }
            if widget == ids::tf_row(index) && !self.data.timeframe_menu.edit_list {
                if !row.enabled {
                    self.data.timeframe_menu.error = Some(row.note.clone());
                } else {
                    self.apply_menu_timeframe(row.timeframe);
                }
                return true;
            }
        }
        false
    }

    /// Handles checkbox toggles in the Edit list view.
    pub(crate) fn handle_timeframe_menu_toggle(&mut self, widget: Id, value: bool) -> bool {
        if !self.data.timeframe_menu.open {
            return false;
        }
        let rows = self.timeframe_menu_rows();
        for (index, row) in rows.iter().enumerate() {
            if widget == ids::tf_row_check(index) {
                self.set_timeframe_shown(row.timeframe, value);
                return true;
            }
        }
        false
    }

    /// Handles live edits in the custom interval textbox with inline validation.
    pub(crate) fn handle_timeframe_menu_text(&mut self, widget: Id, text: &str) -> bool {
        if widget != ids::tf_search_input() || !self.data.timeframe_menu.open {
            return false;
        }
        self.data.timeframe_menu.search = text.to_owned();
        self.data.timeframe_menu.error = if text.trim().is_empty() {
            None
        } else {
            parse_custom_interval(text).err()
        };
        true
    }

    /// Applies the validated custom interval textbox on Enter.
    pub(crate) fn apply_custom_interval(&mut self) {
        let text = self.data.timeframe_menu.search.clone();
        let timeframe = match parse_custom_interval(&text) {
            Ok(timeframe) => timeframe,
            Err(error) => {
                self.data.timeframe_menu.error = Some(error);
                return;
            }
        };
        let pane = &self.data.panes[self.data.active_index()];
        let is_live_source =
            !pane.config.is_dataset() && !pane.config.venue.eq_ignore_ascii_case(DEMO_VENUE);
        let descriptor = if is_live_source {
            self.adapter_provider.adapter(&pane.config.venue)
        } else {
            None
        };
        let capability = interval_capability(
            descriptor.as_deref().map(|adapter| adapter.descriptor()),
            is_live_source,
            timeframe,
        );
        match capability {
            IntervalAvailability::Disabled { note } => {
                self.data.timeframe_menu.error = Some(format!(
                    "{} is unavailable on this source: {note}",
                    timeframe.display_code()
                ));
            }
            IntervalAvailability::Enabled { .. } => {
                self.apply_menu_timeframe(timeframe);
            }
        }
    }

    fn apply_menu_timeframe(&mut self, timeframe: Timeframe) {
        let pane_index = self.data.active_index();
        self.set_pane_timeframe_impl(pane_index, timeframe, "Change timeframe");
        self.close_timeframe_menu();
    }

    /// Stars or unstars an interval and marks preferences dirty for sidecar persistence.
    fn toggle_timeframe_favourite(&mut self, timeframe: Timeframe) {
        let favourites = &mut self.data.settings.timeframe_favourites;
        if let Some(index) = favourites.iter().position(|tf| *tf == timeframe) {
            favourites.remove(index);
        } else {
            favourites.push(timeframe);
        }
        if !favourites.contains(&timeframe)
            && !self
                .data
                .settings
                .timeframe_menu_intervals
                .contains(&timeframe)
        {
            // An unstarred interval stays visible in its group so it remains discoverable.
            self.data.settings.timeframe_menu_intervals.push(timeframe);
        }
        self.mark_dirty();
    }

    /// Checks or unchecks an interval for display in the compact menu (Edit list view).
    fn set_timeframe_shown(&mut self, timeframe: Timeframe, shown: bool) {
        let intervals = &mut self.data.settings.timeframe_menu_intervals;
        if shown {
            if !intervals.contains(&timeframe) {
                intervals.push(timeframe);
            }
        } else {
            intervals.retain(|tf| *tf != timeframe);
            self.data
                .settings
                .timeframe_favourites
                .retain(|tf| *tf != timeframe);
        }
        self.mark_dirty();
    }

    /// Handles raw input owned by the timeframe menu, and the number-key / Comma shortcut that
    /// opens it with a typed seed (TradingView "any number key or `,`" interval entry).
    ///
    /// Returns true when the event was consumed and must not reach the chart or symbol search.
    pub(crate) fn handle_timeframe_menu_input(
        &mut self,
        events: &[InputEvent],
        out: &UiOutput,
        dpi: f32,
        was_open: bool,
    ) -> bool {
        let menu_open = self.data.timeframe_menu.open;
        let search_focused = out.focused == Some(ids::tf_search_input());
        let menu_rect = crate::ui_shell::timeframe_menu_rect(&self.data);
        let mut consumed = false;
        for event in events {
            match event {
                InputEvent::MouseDown {
                    button: MouseButton::Left,
                    x,
                    y,
                    ..
                } if menu_open && was_open => {
                    let (lx, ly) = (*x / dpi.max(0.5), *y / dpi.max(0.5));
                    let (mx, my, mw, mh) = menu_rect;
                    let inside_menu = lx >= mx && lx <= mx + mw && ly >= my && ly <= my + mh;
                    // The top-bar button is allowed to toggle the menu closed on its own click.
                    let on_button = (mx..mx + 92.0).contains(&lx) && ly <= my;
                    if !inside_menu && !on_button {
                        self.close_timeframe_menu();
                        consumed = true;
                    }
                }
                InputEvent::KeyDown {
                    key,
                    modifiers,
                    repeat,
                } if menu_open => {
                    if *key == Key::Escape && !modifiers.ctrl && !modifiers.alt {
                        self.close_timeframe_menu();
                        consumed = true;
                        continue;
                    }
                    if search_focused || *repeat || modifiers.ctrl || modifiers.alt {
                        continue;
                    }
                    match key {
                        Key::Enter => {
                            self.apply_custom_interval();
                            consumed = true;
                        }
                        Key::Backspace => {
                            let mut text = self.data.timeframe_menu.search.clone();
                            if text.pop().is_some() {
                                self.set_timeframe_menu_search(text);
                            }
                            consumed = true;
                        }
                        _ => {}
                    }
                }
                InputEvent::TextInput(text) if menu_open => {
                    if search_focused || role_takes_typing(focused_role(out)) {
                        continue;
                    }
                    let filtered: String = text
                        .chars()
                        .filter(|character| character.is_ascii_alphanumeric() || *character == ',')
                        .take(24)
                        .collect();
                    if !filtered.is_empty() {
                        let mut next = self.data.timeframe_menu.search.clone();
                        next.push_str(&filtered);
                        self.set_timeframe_menu_search(next);
                        consumed = true;
                    }
                }
                InputEvent::TextInput(text) if !menu_open => {
                    let blocked = out.active_modal.is_some()
                        || out.palette_open
                        || out.popup_open
                        || crate::app::has_popup_semantics(out)
                        || role_takes_typing(focused_role(out))
                        || self.data.symbol_search.open
                        || self.modifiers.ctrl
                        || self.modifiers.alt;
                    if blocked {
                        continue;
                    }
                    let seed: String = text
                        .chars()
                        .filter(|character| character.is_ascii_digit() || *character == ',')
                        .take(1)
                        .collect();
                    if !seed.is_empty() {
                        let seed = if seed == "," { String::new() } else { seed };
                        self.open_timeframe_menu_with_seed(&seed);
                        consumed = true;
                    }
                }
                _ => {}
            }
        }
        consumed
    }
}

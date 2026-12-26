//! Overlay and shortcut tests: modal dialogs (focus trap, restore, Escape, close button, scrim,
//! non-dismissible), command registry and shortcuts, command palette filtering/navigation and
//! shortcut suppression while typing.

mod common;

use common::{Harness, ctrl, ctrl_shift, shift};
use ochart_platform::{Key, Modifiers};
use ochart_render::Color;
use ochart_ui::{
    CommandSpec, ModalOptions, Role, StateFlags, UiAction, UiFrame, VirtualListConfig, id,
};

fn modal_scene(open: bool, ui: &mut UiFrame<'_>) {
    ui.panel(id("app"), |ui| {
        ui.label("Application");
        ui.row(id("top"), |ui| {
            ui.button(id("open"), "Open settings");
            ui.button(id("behind"), "Behind");
            ui.text_input(id("behind.input"), "Behind input");
        });
    });
    if open {
        ui.modal(id("settings"), "Settings", |ui| {
            ui.label("Appearance");
            ui.text_input(id("dialog.name"), "Name");
            ui.checkbox(id("dialog.opt"), false, "Option");
            ui.row(id("dialog.footer"), |ui| {
                ui.spacer();
                ui.button(id("dialog.cancel"), "Cancel");
                ui.primary_button(id("dialog.apply"), "Apply");
            });
        });
    }
}

#[test]
fn modal_initial_focus_trap_escape_restore_and_inert_background() {
    let mut h = Harness::new(800.0, 520.0);
    let mut open = false;
    let out = h.frame(|ui| modal_scene(open, ui));
    let open_btn = out.find(id("open")).expect("open").bounds;
    h.click_at(open_btn.x + 10.0, open_btn.y + 10.0);
    let _ = open;
    let out = h.frame(|ui| modal_scene(open, ui));
    assert!(out.actions.contains(&UiAction::Clicked(id("open"))));
    assert_eq!(out.focused, Some(id("open")));

    // Capture the background widget geometry before the modal hides the base layer.
    let behind_rect = out.find(id("behind")).expect("behind").bounds;
    let behind_input_rect = out.find(id("behind.input")).expect("behind input").bounds;

    // Open the modal: initial focus moves to the first focusable inside the dialog.
    open = true;
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.active_modal, Some(id("settings")));
    assert_eq!(out.focused, Some(id("dialog.name")));
    assert!(h.ui.focus_visible());
    // The base layer is inert: its controls are not published in the semantics tree while the
    // dialog is open.
    assert!(
        out.find(id("behind")).is_none(),
        "base controls must be hidden from semantics under a modal"
    );
    assert!(out.find(id("behind.input")).is_none());
    assert!(out.find(id("open")).is_none());
    assert!(out.find(id("dialog.name")).is_some());
    let dialog = out.find(id("settings")).expect("dialog");
    assert_eq!(dialog.role, Role::Dialog);
    assert_eq!(dialog.name, "Settings");
    assert!(dialog.state.contains(StateFlags::MODAL));
    let close = out
        .find(id("settings").child("close"))
        .expect("close button");
    assert_eq!(close.role, Role::Button);
    assert_eq!(close.name, "Close");

    // Tab cycles within the dialog only (wrap after the last button back to the first field).
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("dialog.opt")));
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("dialog.cancel")));
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("dialog.apply")));
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("dialog.name")));
    h.key(Key::Tab, shift());
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("dialog.apply")));

    // A click on a background widget only hits the scrim: the modal closes and the background
    // button is NOT clicked or focused.
    let behind = behind_rect;
    h.click_at(behind.x + 10.0, behind.y + 10.0);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::ModalClosed(id("settings"))],
        "background click must not reach the button"
    );
    assert_eq!(out.active_modal, None);
    assert_ne!(out.focused, Some(id("behind")));
    open = false;
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("open")));
    open = true;
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("dialog.name")));
    // A background text input cannot receive focus or text while the modal is open (its location
    // is behind the scrim, so clicking closes the dialog and nothing is typed).
    let behind_input = behind_input_rect;
    h.click_at(behind_input.x + 10.0, behind_input.y + 10.0);
    let _ = h.frame(|ui| modal_scene(open, ui));
    open = false;
    let _ = h.frame(|ui| modal_scene(open, ui));
    h.text("nope");
    let out = h.frame(|ui| modal_scene(open, ui));
    assert!(out.actions.is_empty());
    assert_eq!(h.ui.text_value(id("behind.input")), Some(""));
    open = true;
    let out = h.frame(|ui| modal_scene(open, ui));

    // Typing goes to the focused field inside the dialog; Enter on the Apply button clicks it.
    h.click_at(
        out.find(id("dialog.name")).expect("name").bounds.x + 10.0,
        out.find(id("dialog.name")).expect("name").bounds.y + 10.0,
    );
    let _ = h.frame(|ui| modal_scene(open, ui));
    h.text("Dark");
    let out = h.frame(|ui| modal_scene(open, ui));
    assert!(out.actions.contains(&UiAction::TextChanged {
        id: id("dialog.name"),
        text: String::from("Dark")
    }));
    let apply = out.find(id("dialog.apply")).expect("apply").bounds;
    h.click_at(apply.x + 10.0, apply.y + 10.0);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.actions, vec![UiAction::Clicked(id("dialog.apply"))]);

    // Escape closes the dialog and restores focus to the invoking button.
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert!(
        out.actions.contains(&UiAction::ModalClosed(id("settings"))),
        "actions: {:?}",
        out.actions
    );
    assert_eq!(out.active_modal, None);
    open = false;
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("open")));
    assert!(h.ui.focus_visible());
    assert_eq!(out.active_modal, None);

    // Base shortcuts are suppressed while the modal is open.
    h.ui.register_command(
        CommandSpec::new("save", "Save")
            .with_shortcut_str("Ctrl+S")
            .expect("shortcut"),
    );
    open = true;
    let _ = h.frame(|ui| modal_scene(open, ui));
    h.key(Key::Char('s'), ctrl());
    let out = h.frame(|ui| modal_scene(open, ui));
    assert!(
        !out.actions
            .contains(&UiAction::Command(String::from("save"))),
        "shortcut fired under a modal"
    );
}

#[test]
fn modal_close_button_scrim_click_and_non_dismissible() {
    let mut h = Harness::new(800.0, 520.0);
    let mut open = false;
    let _ = h.frame(|ui| modal_scene(open, ui));
    // Focus the opener first so restoration is observable.
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("open")));
    open = true;
    let out = h.frame(|ui| modal_scene(open, ui));
    let close = out
        .find(id("settings").child("close"))
        .expect("close")
        .bounds;
    h.click_at(close.x + close.w * 0.5, close.y + close.h * 0.5);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.actions, vec![UiAction::ModalClosed(id("settings"))]);
    assert_eq!(out.active_modal, None);
    open = false;
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("open")));

    // Clicking the scrim closes a dismissible modal and does not click the widget behind it.
    open = true;
    let out = h.frame(|ui| modal_scene(open, ui));
    let dialog = out.find(id("settings")).expect("dialog").bounds;
    let scrim_x = dialog.x * 0.5;
    let scrim_y = dialog.y + dialog.h * 0.5;
    h.click_at(scrim_x, scrim_y);
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.actions, vec![UiAction::ModalClosed(id("settings"))]);
    assert_eq!(out.active_modal, None);
    open = false;
    let out = h.frame(|ui| modal_scene(open, ui));
    assert_eq!(out.focused, Some(id("open")));

    // Non-dismissible modal: no close button, Escape and scrim clicks do nothing.
    let build_blocking = |ui: &mut UiFrame<'_>| {
        ui.panel(id("app"), |ui| {
            ui.button(id("open"), "Open");
        });
        ui.modal_with(
            id("blocking"),
            ModalOptions::new("Blocking")
                .width(360.0)
                .dismissible(false),
            |ui| {
                ui.label("Resolve the conflict to continue.");
                ui.button(id("ok"), "OK");
            },
        );
    };
    let out = h.frame(build_blocking);
    assert!(out.find(id("blocking").child("close")).is_none());
    assert_eq!(out.focused, Some(id("ok")));
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(build_blocking);
    assert!(out.actions.is_empty());
    assert_eq!(out.active_modal, Some(id("blocking")));
    let ok_button = out.find(id("ok")).expect("ok").bounds;
    h.click_at(ok_button.x - 60.0, ok_button.y + 10.0);
    let out = h.frame(build_blocking);
    assert!(
        !out.actions.contains(&UiAction::ModalClosed(id("blocking"))),
        "scrim click closed non-dismissible modal"
    );
}

#[test]
fn modal_focus_restore_falls_back_when_opener_disappears() {
    fn scene(opener_exists: bool, open: bool, ui: &mut UiFrame<'_>) {
        ui.panel(id("app"), |ui| {
            if opener_exists {
                ui.button(id("opener"), "Open");
            }
            ui.button(id("fallback"), "Fallback");
        });
        if open {
            ui.modal(id("dlg"), "Dialog", |ui| {
                ui.button(id("dlg.ok"), "OK");
            });
        }
    }
    let mut h = Harness::new(640.0, 420.0);
    let _ = h.frame(|ui| scene(true, false, ui));
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(|ui| scene(true, false, ui));
    assert_eq!(out.focused, Some(id("opener")));
    let out = h.frame(|ui| scene(true, true, ui));
    assert_eq!(out.focused, Some(id("dlg.ok")));
    // Remove the opener while the modal is open, then close with Escape.
    let _ = h.frame(|ui| scene(false, true, ui));
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| scene(false, true, ui));
    assert!(out.actions.contains(&UiAction::ModalClosed(id("dlg"))));
    let out = h.frame(|ui| scene(false, false, ui));
    assert_eq!(
        out.focused,
        Some(id("fallback")),
        "focus falls back to the first base control"
    );
}

fn register_commands(h: &mut Harness) {
    h.ui.register_command(
        CommandSpec::new("import", "Import data...")
            .with_shortcut_str("Ctrl+Shift+I")
            .expect("shortcut"),
    );
    h.ui.register_command(
        CommandSpec::new("settings", "Open Settings")
            .with_shortcut_str("Ctrl+,")
            .expect("shortcut"),
    );
    h.ui.register_command(
        CommandSpec::new("save", "Save snapshot")
            .with_shortcut_str("Ctrl+S")
            .expect("shortcut"),
    );
    h.ui.register_command(
        CommandSpec::new("hidden", "Hidden action")
            .with_shortcut_str("Ctrl+D")
            .expect("shortcut")
            .disabled(),
    );
    h.ui.register_command(
        CommandSpec::new("delete", "Delete drawing")
            .with_shortcut_str("D")
            .expect("shortcut"),
    );
}

fn palette_scene(ui: &mut UiFrame<'_>) {
    ui.panel(id("p"), |ui| {
        ui.row(id("r"), |ui| {
            ui.button(id("focusme"), "Focus me");
            ui.text_input(id("name"), "Name");
            ui.button(id("other"), "Other");
        });
    });
}

#[test]
fn command_registry_shortcuts_and_suppression_while_typing() {
    let mut h = Harness::new(640.0, 300.0);
    register_commands(&mut h);
    assert_eq!(h.ui.shortcut_for("save").as_deref(), Some("Ctrl+S"));
    assert!(h.ui.shortcut_for("hidden").is_some());
    assert_eq!(
        h.ui.commands().filter("").len(),
        4,
        "disabled commands are hidden from the palette"
    );

    // Ctrl+S emits Command("save") while no text input is editing.
    h.key(Key::Char('s'), ctrl());
    let out = h.frame(palette_scene);
    assert_eq!(out.actions, vec![UiAction::Command(String::from("save"))]);

    // Ctrl+Shift+I has exact modifiers; Ctrl+I alone does nothing.
    h.key(Key::Char('i'), ctrl());
    let out = h.frame(palette_scene);
    assert!(out.actions.is_empty());
    h.key(Key::Char('i'), ctrl_shift());
    let out = h.frame(palette_scene);
    assert_eq!(out.actions, vec![UiAction::Command(String::from("import"))]);

    // Disabled command shortcut does not fire.
    h.key(Key::Char('d'), ctrl());
    let out = h.frame(palette_scene);
    assert!(out.actions.is_empty());

    // Single-key shortcut "D" fires in the base layer...
    h.key(Key::Char('d'), Modifiers::NONE);
    let out = h.frame(palette_scene);
    assert_eq!(out.actions, vec![UiAction::Command(String::from("delete"))]);

    // ...but not while a text input is focused: typing "d" edits the field instead.
    let out = h.frame(palette_scene);
    let name = out.find(id("name")).expect("name").bounds;
    h.click_at(name.x + 10.0, name.y + 10.0);
    let _ = h.frame(palette_scene);
    h.key(Key::Char('d'), Modifiers::NONE);
    h.text("d");
    let out = h.frame(palette_scene);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("d")
        }]
    );
    // Ctrl+S still fires while typing.
    h.key(Key::Char('s'), ctrl());
    let out = h.frame(palette_scene);
    assert_eq!(out.actions, vec![UiAction::Command(String::from("save"))]);
    // Ctrl+Comma shortcut label round-trips.
    assert_eq!(h.ui.shortcut_for("settings").as_deref(), Some("Ctrl+,"));
}

#[test]
fn command_palette_open_filter_navigate_run_click_and_escape() {
    let mut h = Harness::new(800.0, 520.0);
    register_commands(&mut h);
    // Focus the first button with Tab so restoration can be observed.
    let _ = h.frame(palette_scene);
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(palette_scene);
    assert_eq!(out.focused, Some(id("focusme")));

    // Ctrl+K opens the palette and keeps focus state; all enabled commands are listed.
    h.key(Key::Char('k'), ctrl());
    let out = h.frame(palette_scene);
    assert!(h.ui.palette_open() && out.palette_open);
    assert!(out.find(id("ui.palette")).is_some());
    let window = out.find(id("ui.palette")).expect("palette window");
    assert_eq!(window.role, Role::Window);
    assert!(window.state.contains(StateFlags::MODAL));
    let input = window
        .children
        .iter()
        .find(|c| c.role == Role::TextInput)
        .expect("palette input");
    assert!(input.state.contains(StateFlags::FOCUSED));
    let list = window
        .children
        .iter()
        .find(|c| c.role == Role::List)
        .expect("palette list");
    let labels: Vec<&str> = list.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        labels,
        vec![
            "Import data...",
            "Open Settings",
            "Save snapshot",
            "Delete drawing"
        ]
    );
    assert!(list.children[0].state.contains(StateFlags::SELECTED));
    assert_eq!(window.children.last().expect("footer").name, "4 results");

    // Typing filters the list; arrow keys and Enter run the selected command.
    h.text("o");
    let out = h.frame(palette_scene);
    let window = out.find(id("ui.palette")).expect("palette");
    let input = window
        .children
        .iter()
        .find(|c| c.role == Role::TextInput)
        .expect("input");
    assert_eq!(input.value.as_deref(), Some("o"));
    let list = window
        .children
        .iter()
        .find(|c| c.role == Role::List)
        .expect("list");
    // "o" subsequence: "Import data..." (has o), "Open Settings" (starts with O), "Save snapshot" (o), "Delete drawing" (no o? d-e-l-e-t-e d-r-a-w-i-n-g -> no o).
    let labels: Vec<&str> = list.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        labels,
        vec!["Import data...", "Open Settings", "Save snapshot"]
    );
    h.text("pe");
    let out = h.frame(palette_scene);
    let window = out.find(id("ui.palette")).expect("palette");
    let list = window
        .children
        .iter()
        .find(|c| c.role == Role::List)
        .expect("list");
    let labels: Vec<&str> = list.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(labels, vec!["Open Settings"]);
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(palette_scene);
    assert_eq!(
        out.actions,
        vec![UiAction::Command(String::from("settings"))]
    );
    assert!(!h.ui.palette_open());
    // Focus returns to the widget that was focused before the palette opened.
    assert_eq!(out.focused, Some(id("focusme")));
    assert!(h.ui.focus_visible());

    // Up wraps from the first result to the last: runs "delete".
    h.key(Key::Char('k'), ctrl());
    let _ = h.frame(palette_scene);
    h.key(Key::Up, Modifiers::NONE);
    let _ = h.frame(palette_scene);
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(palette_scene);
    assert_eq!(out.actions, vec![UiAction::Command(String::from("delete"))]);

    // Escape closes without running a command and restores focus.
    h.key(Key::Char('k'), ctrl());
    let _ = h.frame(palette_scene);
    h.text("save");
    let _ = h.frame(palette_scene);
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(palette_scene);
    assert!(out.actions.is_empty());
    assert!(!h.ui.palette_open());
    assert_eq!(out.focused, Some(id("focusme")));

    // Clicking a result row runs that command.
    h.key(Key::Char('k'), ctrl());
    let out = h.frame(palette_scene);
    let window = out.find(id("ui.palette")).expect("palette");
    let list = window
        .children
        .iter()
        .find(|c| c.role == Role::List)
        .expect("list");
    let second = list.children[1].bounds;
    h.click_at(second.x + 20.0, second.y + second.h * 0.5);
    let out = h.frame(palette_scene);
    assert_eq!(
        out.actions,
        vec![UiAction::Command(String::from("settings"))]
    );
    assert!(!h.ui.palette_open());

    // No matches: empty list, footer says 0 results, Enter does nothing.
    h.key(Key::Char('k'), ctrl());
    let _ = h.frame(palette_scene);
    h.text("zzzz");
    let out = h.frame(palette_scene);
    let window = out.find(id("ui.palette")).expect("palette");
    let list = window
        .children
        .iter()
        .find(|c| c.role == Role::List)
        .expect("list");
    assert!(list.children.is_empty());
    assert_eq!(window.children.last().expect("footer").name, "0 results");
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(palette_scene);
    assert!(out.actions.is_empty());
    assert!(
        h.ui.palette_open(),
        "Enter with no results keeps the palette open"
    );

    // While the palette is open, global shortcuts and Tab do not fire or leave the input.
    h.key(Key::Char('s'), ctrl());
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(palette_scene);
    assert!(
        out.actions.is_empty(),
        "actions while palette open: {:?}",
        out.actions
    );
    assert!(h.ui.palette_open());

    // Clicking the scrim closes the palette.
    h.click_at(4.0, 4.0);
    let out = h.frame(palette_scene);
    assert!(!h.ui.palette_open());
    assert!(out.actions.is_empty());
    assert_eq!(out.focused, Some(id("focusme")));

    // Programmatic open/close.
    h.ui.open_command_palette();
    let out = h.frame(palette_scene);
    assert!(out.palette_open);
    h.ui.close_command_palette();
    let out = h.frame(palette_scene);
    assert!(!out.palette_open);
}

#[test]
fn command_palette_paging_long_lists_and_window() {
    let mut h = Harness::new(800.0, 520.0);
    for i in 0..12 {
        h.ui.register_command(CommandSpec::new(
            format!("cmd{i}"),
            format!("Command {i:02}"),
        ));
    }
    let _ = h.frame(palette_scene);
    h.key(Key::Char('k'), ctrl());
    let out = h.frame(palette_scene);
    let window = out.find(id("ui.palette")).expect("palette");
    let list = window
        .children
        .iter()
        .find(|c| c.role == Role::List)
        .expect("list");
    assert_eq!(list.children.len(), 8, "at most 8 rows are shown");
    assert_eq!(list.children[0].name, "Command 00");

    // End jumps to the last result and the window scrolls to keep it visible.
    h.key(Key::End, Modifiers::NONE);
    let out = h.frame(palette_scene);
    let window = out.find(id("ui.palette")).expect("palette");
    let list = window
        .children
        .iter()
        .find(|c| c.role == Role::List)
        .expect("list");
    assert_eq!(list.children.len(), 8);
    assert_eq!(list.children.last().expect("last").name, "Command 11");
    assert!(
        list.children
            .last()
            .expect("last")
            .state
            .contains(StateFlags::SELECTED)
    );
    // PageUp moves 8 rows up (11 -> 3), Home to 0, Down to 1, PageDown to 9.
    h.key(Key::PageUp, Modifiers::NONE);
    let out = h.frame(palette_scene);
    let window = out.find(id("ui.palette")).expect("palette");
    let list = window
        .children
        .iter()
        .find(|c| c.role == Role::List)
        .expect("list");
    let selected = list
        .children
        .iter()
        .find(|c| c.state.contains(StateFlags::SELECTED))
        .expect("selected");
    assert_eq!(selected.name, "Command 03");
    h.key(Key::Home, Modifiers::NONE);
    let _ = h.frame(palette_scene);
    h.key(Key::Down, Modifiers::NONE);
    let _ = h.frame(palette_scene);
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(palette_scene);
    assert_eq!(out.actions, vec![UiAction::Command(String::from("cmd1"))]);
}

#[test]
fn ghost_link_button_and_badge_semantics_click_and_keyboard() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.column(id("stack"), |ui| {
            ui.link_button(id("link"), "BTCUSDT");
            ui.badge(
                id("badge"),
                "Perp",
                Color::WHITE,
                Color::rgba(30, 30, 30, 255),
                Color::WHITE,
            );
            ui.button(id("other"), "Other");
        });
    }
    let mut h = Harness::new(400.0, 240.0);
    let out = h.frame(scene);
    let link = out.find(id("link")).expect("link semantics");
    assert_eq!(link.role, Role::Button);
    assert_eq!(link.name, "BTCUSDT");
    assert!(link.state.contains(StateFlags::FOCUSABLE));
    let badge = out.find(id("badge")).expect("badge semantics");
    assert_eq!(badge.role, Role::Text);
    assert_eq!(badge.name, "Perp");
    assert!(!badge.state.contains(StateFlags::FOCUSABLE));
    assert!(badge.bounds.w > 0.0 && badge.bounds.h > 0.0);

    // Pointer click activates like a button.
    h.click_at(
        link.bounds.x + link.bounds.w * 0.5,
        link.bounds.y + link.bounds.h * 0.5,
    );
    let out = h.frame(scene);
    assert_eq!(out.actions, vec![UiAction::Clicked(id("link"))]);

    // Keyboard: Tab focuses the link first and Enter activates it.
    let mut keys = Harness::new(400.0, 240.0);
    let _ = keys.frame(scene);
    keys.key(Key::Tab, Modifiers::NONE);
    let out = keys.frame(scene);
    assert_eq!(out.focused, Some(id("link")));
    keys.key(Key::Enter, Modifiers::NONE);
    let out = keys.frame(scene);
    assert_eq!(out.actions, vec![UiAction::Clicked(id("link"))]);
}

#[test]
fn modal_virtual_list_scrolls_with_wheel_and_keeps_rows_clickable() {
    fn scene(open: bool, ui: &mut UiFrame<'_>) {
        ui.panel(id("app"), |ui| {
            ui.label("Behind");
            ui.text_input(id("behind.input"), "Behind input");
        });
        if open {
            ui.modal(id("search"), "Search", |ui| {
                ui.text_input(id("dialog.input"), "Query");
                let config = VirtualListConfig::new(40.0, 30).overscan(3).height(160.0);
                ui.virtual_list(id("list"), config, |ui, index| {
                    ui.label_strong(&format!("Row {index:02}"));
                    ui.spacer();
                    ui.label_secondary("right");
                });
            });
        }
    }
    let mut h = Harness::new(800.0, 600.0);
    let out = h.frame(|ui| scene(true, ui));
    let list = out.find(id("list")).expect("list semantics");
    assert_eq!(list.role, Role::List);
    // 160 DIP viewport / 40 DIP rows = 4 visible rows published to semantics.
    assert_eq!(list.children.len(), 4);
    assert_eq!(list.children[0].name, "Row 00 right");
    assert!(list.children.iter().all(|child| child.bounds.h > 0.0));
    let list_rect = list.bounds;
    assert!(
        list_rect.y + list_rect.h < 600.0,
        "list stays inside the centred modal: {list_rect:?}"
    );

    // Wheel over the list scrolls the inner virtual list, not the dialog body. The wheel
    // frame translates the already-realized rows; the next frame rebuilds the window.
    h.wheel(list_rect.x + 60.0, list_rect.y + 40.0, -120.0);
    let _ = h.frame(|ui| scene(true, ui));
    let out = h.frame(|ui| scene(true, ui));
    assert_eq!(h.ui.scroll_offset(id("list")), Some(120.0));
    let list = out.find(id("list")).expect("list after scroll");
    // Rows 0..6 are realized; only the four visible rows (3..6) are published.
    assert_eq!(list.children.len(), 4);
    let names: Vec<&str> = list.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "Row 03 right",
            "Row 04 right",
            "Row 05 right",
            "Row 06 right"
        ]
    );
    assert!(
        list.children.iter().all(|child| child.bounds.h > 0.0),
        "scrolled rows keep their translated clip: {:?}",
        list.children
    );

    // Clicking a visible row selects it through the modal (row 4 = second visible row).
    let row4 = list.children[1].bounds;
    h.click_at(row4.x + row4.w * 0.5, row4.y + row4.h * 0.5);
    let out = h.frame(|ui| scene(true, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::ListSelected {
            id: id("list"),
            index: 4
        }]
    );
}

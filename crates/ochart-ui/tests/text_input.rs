//! Text input editing tests: caret, selection (mouse drag, Shift+arrows, Ctrl+A), clipboard
//! (copy / cut / paste), undo / redo, Enter submit, Escape revert, Tab focus exit, numeric blur
//! commit, Unicode handling and `set_text` / `ensure_text` synchronisation.

mod common;

use common::{Harness, ctrl, ctrl_shift, shift};
use ochart_platform::{Key, Modifiers};
use ochart_ui::{UiAction, UiFrame, id};

fn one_input(ui: &mut UiFrame<'_>) {
    ui.panel(id("p"), |ui| {
        ui.text_input(id("name"), "Type a name...");
        ui.button(id("other"), "Other");
    });
}

fn panel_rect(h: &mut Harness, build: fn(&mut UiFrame<'_>)) -> ochart_render::Rect {
    let out = h.frame(build);
    out.find(id("name")).expect("name input").bounds
}

fn focus_input(h: &mut Harness, build: fn(&mut UiFrame<'_>)) -> ochart_render::Rect {
    let mut out = h.frame(build);
    let rect = out.find(id("name")).expect("name input").bounds;
    h.click_at(rect.x + 10.0, rect.y + rect.h * 0.5);
    out = h.frame(build);
    assert_eq!(out.focused, Some(id("name")));
    assert!(
        out.find(id("name"))
            .expect("name")
            .state
            .contains(ochart_ui::StateFlags::FOCUSED)
    );
    rect
}

#[test]
fn focus_typing_backspace_delete_and_placeholder() {
    let mut h = Harness::new(560.0, 220.0);
    let _ = h.frame(one_input);
    assert_eq!(h.ui.text_value(id("name")), Some(""));
    let out = h.frame(one_input);
    let node = out.find(id("name")).expect("name");
    assert_eq!(node.role, ochart_ui::Role::TextInput);
    assert_eq!(node.name, "Type a name...");
    assert_eq!(node.value.as_deref(), Some(""));

    let rect = focus_input(&mut h, one_input);
    h.text("BTC");
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("BTC")
        }]
    );
    assert!(h.ui.changed(id("name")));
    assert!(!h.ui.clicked(id("name")));
    assert_eq!(h.ui.text_value(id("name")), Some("BTC"));

    // Insert in the middle: click after the first character (12 px advance at 13 DIP bitmap).
    // (12 px per character at the 13 DIP bitmap scale; caret boundaries at 0, 12, 24...)
    h.click_at(rect.x + 8.0 + 11.0, rect.y + rect.h * 0.5);
    let _ = h.frame(one_input);
    h.text("X");
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("BXTC")
        }]
    );

    // Backspace at index 2 removes "X".
    h.key(Key::Backspace, Modifiers::NONE);
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("BTC")
        }]
    );
    // Home then Delete removes "B".
    h.key(Key::Home, Modifiers::NONE);
    let _ = h.frame(one_input);
    h.key(Key::Delete, Modifiers::NONE);
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("TC")
        }]
    );

    // Backspace at the start does nothing.
    h.key(Key::Backspace, Modifiers::NONE);
    let out = h.frame(one_input);
    assert!(out.actions.is_empty());

    // Unfocused typing is ignored.
    let other = out.find(id("other")).expect("other").bounds;
    h.click_at(other.x + 5.0, other.y + 5.0);
    let _ = h.frame(one_input);
    h.text("zzz");
    let out = h.frame(one_input);
    assert!(
        out.actions.is_empty(),
        "typing without a focused input must be ignored"
    );
    assert_eq!(h.ui.text_value(id("name")), Some("TC"));
    assert_eq!(out.focused, Some(id("other")));
    let _ = panel_rect(&mut h, one_input);
}

#[test]
fn selection_shift_arrows_ctrl_a_copy_cut_paste_and_mouse_drag() {
    let mut h = Harness::new(560.0, 220.0);
    let rect = focus_input(&mut h, one_input);
    h.text("hello world");
    let _ = h.frame(one_input);
    assert_eq!(h.ui.text_value(id("name")), Some("hello world"));

    // Shift+Left x5 selects "world".
    for _ in 0..5 {
        h.key(Key::Left, shift());
        let _ = h.frame(one_input);
    }
    h.key(Key::Char('c'), ctrl());
    let _ = h.frame(one_input);
    assert_eq!(h.clipboard.text.as_deref(), Some("world"));
    assert!(h.clipboard.sets >= 1);

    // Ctrl+X cuts the selection.
    h.key(Key::Char('x'), ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("hello ")
        }]
    );
    assert_eq!(h.clipboard.text.as_deref(), Some("world"));

    // End, then Ctrl+V pastes at the caret.
    h.key(Key::End, Modifiers::NONE);
    let _ = h.frame(one_input);
    h.key(Key::Char('v'), ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("hello world")
        }]
    );
    assert!(h.clipboard.gets >= 1);

    // Ctrl+A selects everything; typing replaces it.
    h.key(Key::Char('a'), ctrl());
    let _ = h.frame(one_input);
    h.text("abc");
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("abc")
        }]
    );

    // Ctrl+A then Backspace clears.
    h.key(Key::Char('a'), ctrl());
    let _ = h.frame(one_input);
    h.key(Key::Backspace, Modifiers::NONE);
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("")
        }]
    );

    // Mouse drag selection: text "abcdef" (6 chars = 72 px); drag from char 1 to char 4.
    h.text("abcdef");
    let _ = h.frame(one_input);
    let y = rect.y + rect.h * 0.5;
    h.mouse_move(rect.x + 8.0 + 12.0, y);
    h.mouse_down(rect.x + 8.0 + 12.0, y);
    let _ = h.frame(one_input);
    h.mouse_move(rect.x + 8.0 + 48.0, y);
    let _ = h.frame(one_input);
    h.mouse_up(rect.x + 8.0 + 48.0, y);
    let _ = h.frame(one_input);
    h.key(Key::Char('x'), ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("aef")
        }]
    );
    assert_eq!(h.clipboard.text.as_deref(), Some("bcd"));

    // Shift+click extends a selection from the caret (now at index 1 in "aef") to the end.
    h.mouse_move(rect.x + 8.0 + 12.0 * 3.0, y);
    h.events.push(ochart_platform::InputEvent::MouseDown {
        button: ochart_platform::MouseButton::Left,
        x: rect.x + 8.0 + 12.0 * 3.0,
        y,
        modifiers: shift(),
    });
    h.events.push(ochart_platform::InputEvent::MouseUp {
        button: ochart_platform::MouseButton::Left,
        x: rect.x + 8.0 + 12.0 * 3.0,
        y,
        modifiers: shift(),
    });
    let _ = h.frame(one_input);
    h.key(Key::Char('v'), ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("abcd")
        }]
    );
}

#[test]
fn undo_redo_stacks_and_shift_ctrl_z() {
    let mut h = Harness::new(560.0, 220.0);
    focus_input(&mut h, one_input);
    h.text("a");
    let _ = h.frame(one_input);
    h.text("b");
    let _ = h.frame(one_input);
    h.text("c");
    let _ = h.frame(one_input);
    assert_eq!(h.ui.text_value(id("name")), Some("abc"));

    h.key(Key::Char('z'), ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("ab")
        }]
    );
    h.key(Key::Char('z'), ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("a")
        }]
    );
    // Redo with Ctrl+Y, then Ctrl+Shift+Z.
    h.key(Key::Char('y'), ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("ab")
        }]
    );
    h.key(Key::Char('z'), ctrl_shift());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("abc")
        }]
    );
    // Nothing left to redo.
    h.key(Key::Char('y'), ctrl());
    let out = h.frame(one_input);
    assert!(out.actions.is_empty());

    // A new edit clears the redo stack; undo restores the replaced text.
    h.key(Key::Char('z'), ctrl());
    let _ = h.frame(one_input);
    h.key(Key::Char('a'), ctrl());
    let _ = h.frame(one_input);
    h.text("Z");
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("Z")
        }]
    );
    h.key(Key::Char('y'), ctrl());
    let out = h.frame(one_input);
    assert!(out.actions.is_empty());
    h.key(Key::Char('z'), ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("ab")
        }]
    );
}

#[test]
fn enter_submit_escape_revert_and_set_text_sync() {
    let mut h = Harness::new(560.0, 220.0);
    h.ui.set_text(id("name"), "initial");
    let out = h.frame(one_input);
    assert_eq!(
        out.find(id("name")).expect("name").value.as_deref(),
        Some("initial")
    );
    let rect = out.find(id("name")).expect("name").bounds;
    h.click_at(rect.right() - 10.0, rect.y + rect.h * 0.5);
    let _ = h.frame(one_input);
    h.text("!");
    let _ = h.frame(one_input);
    assert_eq!(h.ui.text_value(id("name")), Some("initial!"));
    // Enter emits TextSubmitted with the current text.
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextSubmitted {
            id: id("name"),
            text: String::from("initial!")
        }]
    );
    assert_eq!(out.focused, Some(id("name")), "Enter keeps focus");

    // Escape reverts the buffer to the value at focus time and emits TextCancelled + TextChanged.
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(one_input);
    assert!(
        out.actions.contains(&UiAction::TextCancelled {
            id: id("name"),
            text: String::from("initial")
        }),
        "actions: {:?}",
        out.actions
    );
    assert!(out.actions.contains(&UiAction::TextChanged {
        id: id("name"),
        text: String::from("initial")
    }));
    assert_eq!(h.ui.text_value(id("name")), Some("initial"));
    // A second Escape without edits still emits TextCancelled with the unchanged text.
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextCancelled {
            id: id("name"),
            text: String::from("initial")
        }]
    );

    // set_text overwrites when different and is a no-op when equal.
    h.ui.set_text(id("name"), "synced");
    let out = h.frame(one_input);
    assert_eq!(
        out.find(id("name")).expect("name").value.as_deref(),
        Some("synced")
    );
    h.ui.set_text(id("name"), "synced");
    let out = h.frame(one_input);
    assert_eq!(
        out.find(id("name")).expect("name").value.as_deref(),
        Some("synced")
    );
    // ensure_text never overwrites an existing buffer.
    h.ui.ensure_text(id("name"), "other");
    let out = h.frame(one_input);
    assert_eq!(
        out.find(id("name")).expect("name").value.as_deref(),
        Some("synced")
    );
    // ensure_text initialises a missing buffer.
    let mut h2 = Harness::new(560.0, 220.0);
    h2.ui.ensure_text(id("name"), "seeded");
    let out = h2.frame(one_input);
    assert_eq!(
        out.find(id("name")).expect("name").value.as_deref(),
        Some("seeded")
    );
}

#[test]
fn tab_leaves_input_and_numeric_blur_commits() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel(id("p"), |ui| {
            ui.text_input(id("first"), "First");
            ui.text_input(id("second"), "Second");
            ui.numeric_input(id("num"), 10.0);
        });
    }
    let mut h = Harness::new(560.0, 240.0);
    let out = h.frame(scene);
    let first = out.find(id("first")).expect("first").bounds;
    h.click_at(first.x + 10.0, first.y + first.h * 0.5);
    let _ = h.frame(scene);
    h.text("abc");
    let _ = h.frame(scene);
    assert_eq!(h.ui.text_value(id("first")), Some("abc"));
    // Tab moves to the second input and keeps the typed text.
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(scene);
    assert_eq!(out.focused, Some(id("second")));
    h.text("def");
    let _ = h.frame(scene);
    assert_eq!(h.ui.text_value(id("second")), Some("def"));
    assert_eq!(h.ui.text_value(id("first")), Some("abc"));
    // Tab to the numeric input, edit, then Tab away to commit on blur.
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(scene);
    assert_eq!(out.focused, Some(id("num")));
    h.key(Key::Char('a'), ctrl());
    let _ = h.frame(scene);
    h.text("25.5");
    let _ = h.frame(scene);
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(scene);
    assert!(
        out.actions.contains(&UiAction::NumericChanged {
            id: id("num"),
            value: 25.5
        }),
        "actions: {:?}",
        out.actions
    );
    assert_eq!(h.ui.numeric_value(id("num")), Some(25.5));
    assert_eq!(out.focused, Some(id("first")));
}

#[test]
fn unicode_word_delete_and_multiline_paste_is_sanitised() {
    let mut h = Harness::new(560.0, 220.0);
    focus_input(&mut h, one_input);
    h.text("café 中");
    let _ = h.frame(one_input);
    assert_eq!(h.ui.text_value(id("name")), Some("café 中"));
    h.key(Key::Backspace, Modifiers::NONE);
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("café ")
        }]
    );
    // Ctrl+Backspace removes the whole word "café".
    h.key(Key::Backspace, ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("")
        }]
    );

    // Pasting multi-line clipboard text strips line breaks (single-line input).
    h.clipboard.text = Some(String::from("line1\nline2 line3"));
    h.key(Key::Char('v'), ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("line1line2 line3")
        }]
    );

    // Ctrl+Left / Ctrl+Right move by word.
    h.key(Key::Home, Modifiers::NONE);
    let _ = h.frame(one_input);
    h.key(Key::Right, ctrl());
    let _ = h.frame(one_input);
    h.text("|");
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("line1line2| line3")
        }]
    );
    h.key(Key::Left, ctrl());
    let _ = h.frame(one_input);
    h.key(Key::Delete, ctrl());
    let out = h.frame(one_input);
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("name"),
            text: String::from("| line3")
        }]
    );
}

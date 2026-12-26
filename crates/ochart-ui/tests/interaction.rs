//! Headless interaction tests: focus order, pointer clicks, disabled states, toggles, tabs,
//! radio groups, dropdowns, menus, sliders, numeric inputs, splitters, tooltips, toasts,
//! scroll areas, custom paint and semantics.

mod common;

use common::{Harness, ctrl, shift};
use ochart_platform::{Key, Modifiers};
use ochart_ui::{
    BuiltinIcon, CommandSpec, DropdownOptions, EmptyStateOptions, FrameStyle, MenuItemOptions,
    Role, SemanticsAction, SliderOptions, StateFlags, StatusKind, Theme, ThemeKind, ToastOptions,
    UiAction, UiFrame, VirtualListConfig, id,
};

fn center(rect: ochart_render::Rect) -> (f32, f32) {
    (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
}

#[test]
fn focus_order_tab_shift_tab_skips_disabled_and_wraps() {
    let mut h = Harness::new(640.0, 320.0);
    let build = |ui: &mut UiFrame<'_>| {
        ui.panel(id("p"), |ui| {
            ui.button(id("a"), "Alpha");
            ui.button(id("b"), "Beta");
            ui.with_enabled(false, |ui| {
                ui.button(id("c"), "Gamma");
            });
            ui.checkbox(id("d"), false, "Delta");
        });
    };
    let out = h.frame(build);
    assert_eq!(out.focused, None);
    assert_eq!(
        out.find(id("c"))
            .map(|n| n.state.contains(StateFlags::DISABLED)),
        Some(true)
    );

    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(out.focused, Some(id("a")));
    assert!(h.ui.focus_visible());
    assert!(
        out.find(id("a"))
            .expect("a")
            .state
            .contains(StateFlags::FOCUSED)
    );
    assert!(
        out.find(id("a"))
            .expect("a")
            .state
            .contains(StateFlags::FOCUSABLE)
    );

    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(out.focused, Some(id("b")));

    // Disabled button "c" is skipped.
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(out.focused, Some(id("d")));

    // Wrap around to the first control.
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(out.focused, Some(id("a")));

    // Shift+Tab wraps backwards to the last control.
    h.key(Key::Tab, shift());
    let out = h.frame(build);
    assert_eq!(out.focused, Some(id("d")));

    // Clicking a button focuses it without the keyboard focus ring.
    let b = out.find(id("b")).expect("b").bounds;
    let (bx, by) = center(b);
    h.click_at(bx, by);
    let out = h.frame(build);
    assert_eq!(out.focused, Some(id("b")));
    assert!(!h.ui.focus_visible());
    assert!(out.actions.contains(&UiAction::Clicked(id("b"))));
}

#[test]
fn button_clicks_require_press_and_release_inside_and_respect_disabled() {
    let mut h = Harness::new(480.0, 200.0);
    let build = |ui: &mut UiFrame<'_>| {
        ui.row(id("row"), |ui| {
            ui.button(id("ok"), "OK");
            ui.primary_button(id("go"), "Go");
            ui.danger_button(id("del"), "Delete");
            ui.with_enabled(false, |ui| {
                ui.button(id("off"), "Off");
            });
        });
    };
    let out = h.frame(build);
    let ok = out.find(id("ok")).expect("ok").bounds;

    // Press inside, release outside: no click.
    h.mouse_move(ok.x + 5.0, ok.y + 5.0);
    h.mouse_down(ok.x + 5.0, ok.y + 5.0);
    let _ = h.frame(build);
    h.mouse_up(ok.x - 20.0, ok.y - 20.0);
    let out = h.frame(build);
    assert!(
        out.actions.is_empty(),
        "release outside must not click: {:?}",
        out.actions
    );

    // Normal click.
    h.click_at(ok.x + ok.w * 0.5, ok.y + ok.h * 0.5);
    let out = h.frame(build);
    assert_eq!(out.actions, vec![UiAction::Clicked(id("ok"))]);

    // Disabled button ignores pointer input.
    let off = out.find(id("off")).expect("off").bounds;
    h.click_at(off.x + 5.0, off.y + 5.0);
    let out = h.frame(build);
    assert!(
        out.actions.is_empty(),
        "disabled click emitted {:?}",
        out.actions
    );

    // Enter activates the focused primary button once.
    let go = out.find(id("go")).expect("go").bounds;
    h.click_at(go.x + 5.0, go.y + 5.0);
    let _ = h.frame(build);
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(out.actions, vec![UiAction::Clicked(id("go"))]);
    assert_eq!(out.find(id("go")).expect("go").role, Role::Button);
    assert!(out.find(id("del")).is_some());
}

#[test]
fn icon_button_checkbox_toggle_radio_and_tabs() {
    fn scene(checked: bool, on: bool, tab: usize, radio: usize, ui: &mut UiFrame<'_>) {
        ui.panel(id("p"), |ui| {
            ui.row(id("tools"), |ui| {
                ui.icon_button(id("refresh"), BuiltinIcon::Refresh, "Refresh data");
                ui.icon_button(id("gear"), BuiltinIcon::Gear, "Settings");
            });
            ui.checkbox(id("check"), checked, "Enable alerts");
            ui.toggle(id("toggle"), on, "Sound");
            ui.radio_group(id("radio"), &["Dark", "Light", "System"], radio);
            ui.tabs(
                id("tabs"),
                &["General", "Appearance", "Chart", "Shortcuts"],
                tab,
            );
        });
    }
    let mut h = Harness::new(640.0, 420.0);
    let mut checked = false;
    let mut on = false;
    let mut tab = 0usize;
    let mut radio = 1usize;

    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    let check = out.find(id("check")).expect("check").bounds;
    h.click_at(check.x + 8.0, check.y + check.h * 0.5);
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::Toggled {
            id: id("check"),
            value: true
        }]
    );
    checked = true;
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert!(
        out.find(id("check"))
            .expect("check")
            .state
            .contains(StateFlags::CHECKED)
    );

    // Toggle via Space once focused.
    let toggle = out.find(id("toggle")).expect("toggle").bounds;
    h.click_at(toggle.x + 10.0, toggle.y + toggle.h * 0.5);
    let _ = h.frame(|ui| scene(checked, on, tab, radio, ui));
    h.key(Key::Space, Modifiers::NONE);
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::Toggled {
            id: id("toggle"),
            value: true
        }]
    );
    on = true;
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert!(
        out.find(id("toggle"))
            .expect("toggle")
            .state
            .contains(StateFlags::CHECKED)
    );

    // Radio group: click the third option, then Down wraps to the first.
    let radio_rect = out.find(id("radio")).expect("radio").bounds;
    h.click_at(radio_rect.x + 12.0, radio_rect.y + 2.0 * 24.0 + 12.0);
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::RadioSelected {
            id: id("radio"),
            index: 2
        }]
    );
    radio = 2;
    let _ = h.frame(|ui| scene(checked, on, tab, radio, ui));
    h.key(Key::Down, Modifiers::NONE);
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::RadioSelected {
            id: id("radio"),
            index: 0
        }]
    );
    radio = 0;
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    let radios: Vec<_> = out
        .find(id("radio"))
        .expect("radio")
        .children
        .iter()
        .filter(|c| c.role == Role::RadioButton)
        .cloned()
        .collect();
    assert_eq!(radios.len(), 3);
    assert!(radios[0].state.contains(StateFlags::SELECTED));
    assert!(!radios[1].state.contains(StateFlags::SELECTED));
    assert!(radios[0].actions.contains(&SemanticsAction::Select));

    // Tabs: "General" is 7 chars (84 px) + 24 pad = 108, "Appearance" 10 chars = 144; click the
    // third tab ("Chart") selects index 2; Right moves to 3.
    let tabs = out.find(id("tabs")).expect("tabs").bounds;
    h.click_at(tabs.x + 108.0 + 144.0 + 10.0, tabs.y + 16.0);
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::TabSelected {
            id: id("tabs"),
            index: 2
        }]
    );
    tab = 2;
    let _ = h.frame(|ui| scene(checked, on, tab, radio, ui));
    h.key(Key::Right, Modifiers::NONE);
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::TabSelected {
            id: id("tabs"),
            index: 3
        }]
    );
    tab = 3;
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    let tabs_node = out.find(id("tabs")).expect("tabs");
    assert_eq!(tabs_node.role, Role::TabList);
    assert_eq!(tabs_node.children.len(), 4);
    assert_eq!(tabs_node.children[3].role, Role::Tab);
    assert!(tabs_node.children[3].state.contains(StateFlags::SELECTED));
    assert!(tabs_node.children[3].bounds.x > tabs_node.bounds.x + 200.0);
    assert!(tab == 3 && radio == 0 && checked && on);

    // Icon buttons are keyboard operable and expose their accessible name.
    let refresh = out.find(id("refresh")).expect("refresh");
    assert_eq!(refresh.name, "Refresh data");
    let (rx, ry) = center(refresh.bounds);
    h.click_at(rx, ry);
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert_eq!(out.actions, vec![UiAction::Clicked(id("refresh"))]);
    h.key(Key::Space, Modifiers::NONE);
    let out = h.frame(|ui| scene(checked, on, tab, radio, ui));
    assert_eq!(out.actions, vec![UiAction::Clicked(id("refresh"))]);
    let _ = (ctrl(), shift(), ThemeKind::Dark);
}

#[test]
fn slider_drag_keyboard_and_value_readback() {
    fn scene(value: f32, ui: &mut UiFrame<'_>) {
        let opts = SliderOptions::new().label("Opacity").width(200.0);
        ui.panel(id("p"), |ui| {
            ui.slider_with(id("s"), value, 0.0, 100.0, 5.0, opts);
        });
    }
    let mut h = Harness::new(520.0, 200.0);
    let out = h.frame(|ui| scene(20.0, ui));
    let slider = out.find(id("s")).expect("slider").bounds;
    // "Opacity" is 7 chars * 12 px = 84 px at the bitmap 13px scale, plus 8 px gap.
    let track_x = slider.x + 84.0 + 8.0;
    let cy = slider.y + slider.h * 0.5;
    h.mouse_move(track_x + 100.0, cy);
    h.mouse_down(track_x + 100.0, cy);
    let out = h.frame(|ui| scene(20.0, ui));
    assert!(
        matches!(out.actions.as_slice(), [UiAction::SliderChanged { id: i, value: v }] if *i == id("s") && (*v - 50.0).abs() <= 5.0),
        "actions: {:?}",
        out.actions
    );
    let value = h.ui.slider_value(id("s")).expect("slider value");
    assert!((value - 50.0).abs() <= 5.0, "value {value}");
    // Drag to the far right: clamped to 100.
    h.mouse_move(track_x + 400.0, cy);
    let out = h.frame(|ui| scene(value, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::SliderChanged {
            id: id("s"),
            value: 100.0
        }]
    );
    assert_eq!(h.ui.slider_value(id("s")), Some(100.0));
    h.mouse_up(track_x + 400.0, cy);
    let _ = h.frame(|ui| scene(value, ui));

    // Keyboard: focused slider steps by 5; Home to 0, End to 100, Shift+Left by 50.
    h.key(Key::Home, Modifiers::NONE);
    let out = h.frame(|ui| scene(value, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::SliderChanged {
            id: id("s"),
            value: 0.0
        }]
    );
    h.key(Key::Right, Modifiers::NONE);
    let out = h.frame(|ui| scene(value, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::SliderChanged {
            id: id("s"),
            value: 5.0
        }]
    );
    h.key(Key::End, Modifiers::NONE);
    let out = h.frame(|ui| scene(value, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::SliderChanged {
            id: id("s"),
            value: 100.0
        }]
    );
    h.key(Key::Left, shift());
    let out = h.frame(|ui| scene(value, ui));
    assert!(
        matches!(out.actions.as_slice(), [UiAction::SliderChanged { id: i, value: v }] if *i == id("s") && (*v - 50.0).abs() < 1e-4),
        "actions: {:?}",
        out.actions
    );
    let sem = out.find(id("s")).expect("slider semantics");
    assert_eq!(sem.role, Role::Slider);
    assert_eq!(sem.name, "Opacity");
    assert!(sem.state.contains(StateFlags::FOCUSED));
    assert_eq!(
        sem.actions,
        vec![
            SemanticsAction::SetValue,
            SemanticsAction::Increment,
            SemanticsAction::Decrement,
            SemanticsAction::Focus,
        ]
    );
}

#[test]
fn numeric_input_typing_stepping_clamp_and_escape() {
    let mut h = Harness::new(520.0, 200.0);
    let value = 64_500.0_f64;
    let build = |ui: &mut UiFrame<'_>| {
        ui.panel(id("p"), |ui| {
            ui.label("Alert price");
            ui.numeric_input_with(
                id("price"),
                value,
                ochart_ui::NumericInputOptions::new()
                    .range(0.0, 65_000.0)
                    .step(100.0)
                    .decimals(2)
                    .label("Price"),
            );
        });
    };
    let out = h.frame(build);
    let price = out.find(id("price")).expect("price").bounds;
    assert_eq!(out.find(id("price")).expect("price").role, Role::TextInput);
    // Click the plus button (right-most 24 px).
    h.click_at(price.x + price.w - 12.0, price.y + price.h * 0.5);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::NumericChanged {
            id: id("price"),
            value: 64_600.0
        }]
    );
    // Click the minus button twice.
    let minus_x = price.x + price.w - 36.0;
    h.click_at(minus_x, price.y + price.h * 0.5);
    h.click_at(minus_x, price.y + price.h * 0.5);
    let out = h.frame(build);
    assert_eq!(h.ui.numeric_value(id("price")), Some(64_400.0));
    assert!(out.actions.contains(&UiAction::NumericChanged {
        id: id("price"),
        value: 64_400.0
    }));
    let _ = out;

    // Focus the text area (select all), type a new value and press Enter.
    h.click_at(price.x + 20.0, price.y + price.h * 0.5);
    let out = h.frame(build);
    assert_eq!(out.focused, Some(id("price")));
    h.key(Key::Char('a'), ctrl());
    let _ = h.frame(build);
    h.text("1234.5");
    let out = h.frame(build);
    assert!(
        !out.actions
            .iter()
            .any(|a| matches!(a, UiAction::NumericChanged { .. })),
        "numeric edits only commit on Enter/blur"
    );
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(build);
    assert!(
        out.actions.contains(&UiAction::NumericChanged {
            id: id("price"),
            value: 1234.5
        }),
        "actions: {:?}",
        out.actions
    );
    assert!(out.actions.iter().any(|a| matches!(a, UiAction::TextSubmitted { id: i, text } if *i == id("price") && text == "1234.50")));
    assert_eq!(h.ui.numeric_value(id("price")), Some(1234.5));

    // Up steps by 100, Shift+Up steps by 1000, clamp at max 65000.
    h.key(Key::Up, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::NumericChanged {
            id: id("price"),
            value: 1334.5
        }]
    );
    h.key(Key::Up, shift());
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::NumericChanged {
            id: id("price"),
            value: 2334.5
        }]
    );
    h.text("70000");
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(build);
    assert!(
        out.actions.contains(&UiAction::NumericChanged {
            id: id("price"),
            value: 65_000.0
        }),
        "actions: {:?}",
        out.actions
    );

    // Esc cancels an in-progress edit and restores the committed value.
    h.key(Key::Down, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::NumericChanged {
            id: id("price"),
            value: 64_900.0
        }]
    );
    h.text("999");
    let _ = h.frame(build);
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(build);
    assert!(out.actions.iter().any(|a| matches!(a, UiAction::TextCancelled { id: i, text } if *i == id("price") && text == "64900.00")), "actions: {:?}", out.actions);
    assert_eq!(h.ui.numeric_value(id("price")), Some(64_900.0));
}

#[test]
fn dropdown_mouse_keyboard_outside_click_and_disabled() {
    fn scene(selected: usize, ui: &mut UiFrame<'_>) {
        let timeframes = ["1m", "5m", "15m", "30m", "1h", "4h", "1d", "1w"];
        ui.panel(id("p"), |ui| {
            ui.row(id("r"), |ui| {
                ui.label("Timeframe");
                ui.dropdown(id("tf"), &timeframes, selected);
                ui.button(id("other"), "Other");
            });
        });
    }
    fn disabled_scene(ui: &mut UiFrame<'_>) {
        let timeframes = ["1m", "5m", "15m", "30m", "1h", "4h", "1d", "1w"];
        ui.panel(id("p"), |ui| {
            ui.with_enabled(false, |ui| {
                ui.dropdown(id("tf"), &timeframes, 0);
            });
        });
    }
    let mut h = Harness::new(520.0, 300.0);
    let mut selected = 0usize;
    let out = h.frame(|ui| scene(selected, ui));
    let tf = out.find(id("tf")).expect("tf");
    assert_eq!(tf.role, Role::ComboBox);
    assert_eq!(tf.value.as_deref(), Some("1m"));
    let rect = tf.bounds;
    // Open the dropdown with a click.
    h.click_at(rect.x + 20.0, rect.y + rect.h * 0.5);
    let out = h.frame(|ui| scene(selected, ui));
    assert!(out.actions.is_empty());
    assert!(
        out.find(id("tf"))
            .expect("tf")
            .state
            .contains(StateFlags::EXPANDED)
    );
    let list = out.find(id("tf").child("popup")).expect("popup list");
    assert_eq!(list.role, Role::List);
    assert_eq!(list.children.len(), 8);
    // Click the 4th option (30m).
    let option = list.children[3].bounds;
    h.click_at(option.x + 10.0, option.y + option.h * 0.5);
    let out = h.frame(|ui| scene(selected, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("tf"),
            index: 3
        }]
    );
    assert!(
        !out.find(id("tf"))
            .expect("tf")
            .state
            .contains(StateFlags::EXPANDED)
    );
    selected = 3;
    let out = h.frame(|ui| scene(selected, ui));
    assert_eq!(
        out.find(id("tf")).expect("tf").value.as_deref(),
        Some("30m")
    );

    // Keyboard: click opens with highlight on selected, Down moves, Enter selects.
    let rect = out.find(id("tf")).expect("tf").bounds;
    h.click_at(rect.x + 10.0, rect.y + rect.h * 0.5);
    let _ = h.frame(|ui| scene(selected, ui));
    h.key(Key::Down, Modifiers::NONE);
    let _ = h.frame(|ui| scene(selected, ui));
    h.key(Key::Down, Modifiers::NONE);
    let _ = h.frame(|ui| scene(selected, ui));
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| scene(selected, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("tf"),
            index: 5
        }]
    );

    // Esc closes without selecting and emits MenuClosed.
    let rect = out.find(id("tf")).expect("tf").bounds;
    h.click_at(rect.x + 10.0, rect.y + rect.h * 0.5);
    let _ = h.frame(|ui| scene(selected, ui));
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| scene(selected, ui));
    assert_eq!(out.actions, vec![UiAction::MenuClosed(id("tf"))]);

    // Clicking outside closes the popup and swallows the click.
    let rect = out.find(id("tf")).expect("tf").bounds;
    h.click_at(rect.x + 10.0, rect.y + rect.h * 0.5);
    let _ = h.frame(|ui| scene(selected, ui));
    h.click_at(10.0, 280.0);
    let out = h.frame(|ui| scene(selected, ui));
    assert_eq!(out.actions, vec![UiAction::MenuClosed(id("tf"))]);

    // Disabled dropdown ignores clicks.
    let out = h.frame(disabled_scene);
    let rect = out.find(id("tf")).expect("tf").bounds;
    h.click_at(rect.x + 10.0, rect.y + rect.h * 0.5);
    let out = h.frame(disabled_scene);
    assert!(out.actions.is_empty());
    assert!(
        !out.find(id("tf"))
            .expect("tf")
            .state
            .contains(StateFlags::EXPANDED)
    );
}

#[test]
fn dropdown_disabled_options_are_skipped_by_pointer_keyboard_and_semantics() {
    fn scene(selected: usize, ui: &mut UiFrame<'_>) {
        let options = ["1m", "10T", "100T", "Custom..."];
        ui.panel(id("p"), |ui| {
            ui.dropdown_with(
                id("tf"),
                &options,
                selected,
                DropdownOptions::new().label("Timeframe").disabled([1, 99]),
            );
        });
    }
    let mut h = Harness::new(480.0, 300.0);
    let out = h.frame(|ui| scene(0, ui));
    let rect = out.find(id("tf")).expect("tf").bounds;
    h.click_at(rect.x + 12.0, rect.y + rect.h * 0.5);
    let out = h.frame(|ui| scene(0, ui));
    let list = out.find(id("tf").child("popup")).expect("popup");
    assert_eq!(list.children.len(), 4);
    assert!(list.children[1].state.contains(StateFlags::DISABLED));
    assert!(!list.children[1].state.contains(StateFlags::FOCUSABLE));
    assert!(list.children[1].actions.is_empty());
    assert!(list.children[0].state.contains(StateFlags::FOCUSABLE));
    assert!(list.children[2].state.contains(StateFlags::FOCUSABLE));
    // Clicking the disabled option does not select or close the popup.
    let disabled_rect = list.children[1].bounds;
    h.click_at(
        disabled_rect.x + 8.0,
        disabled_rect.y + disabled_rect.h * 0.5,
    );
    let out = h.frame(|ui| scene(0, ui));
    assert!(out.actions.is_empty());
    assert!(
        out.find(id("tf"))
            .expect("tf")
            .state
            .contains(StateFlags::EXPANDED)
    );
    // Keyboard navigation skips the disabled option: Down from 0 highlights 2.
    h.key(Key::Down, Modifiers::NONE);
    let out = h.frame(|ui| scene(0, ui));
    assert!(out.actions.is_empty());
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| scene(0, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("tf"),
            index: 2
        }]
    );
    // Home/End land on enabled extremes; a disabled selected value opens on the first enabled.
    let rect = out.find(id("tf")).expect("tf").bounds;
    h.click_at(rect.x + 12.0, rect.y + rect.h * 0.5);
    let out = h.frame(|ui| scene(1, ui));
    assert!(
        out.find(id("tf"))
            .expect("tf")
            .state
            .contains(StateFlags::EXPANDED)
    );
    h.key(Key::End, Modifiers::NONE);
    let _ = h.frame(|ui| scene(1, ui));
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| scene(1, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("tf"),
            index: 3
        }]
    );
    let rect = out.find(id("tf")).expect("tf").bounds;
    h.click_at(rect.x + 12.0, rect.y + rect.h * 0.5);
    let _ = h.frame(|ui| scene(1, ui));
    h.key(Key::Home, Modifiers::NONE);
    let _ = h.frame(|ui| scene(1, ui));
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| scene(1, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("tf"),
            index: 0
        }]
    );
}

#[test]
fn menu_button_and_context_menu() {
    let mut h = Harness::new(560.0, 320.0);
    let build = |ui: &mut UiFrame<'_>| {
        ui.panel(id("p"), |ui| {
            ui.row(id("r"), |ui| {
                ui.menu_button(id("menu"), "File", |ui| {
                    ui.menu_item(id("modified"), "Modified only", Some("Ctrl+M"));
                    ui.menu_item_with(
                        id("disabled_item"),
                        MenuItemOptions::new("Disabled").enabled(false),
                    );
                    ui.menu_separator();
                    ui.menu_item_with(
                        id("checked"),
                        MenuItemOptions::new("Show grid").checked(true),
                    );
                    ui.menu_item_with(
                        id("danger"),
                        MenuItemOptions::new("Delete workspace").danger(),
                    );
                });
            });
        });
    };
    let out = h.frame(build);
    let menu = out.find(id("menu")).expect("menu").bounds;
    h.click_at(menu.x + 20.0, menu.y + menu.h * 0.5);
    let out = h.frame(build);
    assert!(h.ui.last_actions().is_empty());
    let popup = out.find(id("menu").child("popup")).expect("menu popup");
    assert_eq!(popup.role, Role::Menu);
    // 4 labelled items; the separator is skipped.
    let labels: Vec<&str> = popup.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        labels,
        vec!["Modified only", "Disabled", "Show grid", "Delete workspace"]
    );
    assert!(popup.children[1].state.contains(StateFlags::DISABLED));
    assert!(popup.children[2].state.contains(StateFlags::CHECKED));

    // Hovering the disabled item does not highlight it; Down skips it: highlight starts at
    // "Modified only", Down moves to "Show grid", Enter clicks it.
    h.key(Key::Down, Modifiers::NONE);
    let _ = h.frame(build);
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(out.actions, vec![UiAction::Clicked(id("checked"))]);

    // Click an item directly.
    let menu = out.find(id("menu")).expect("menu").bounds;
    h.click_at(menu.x + 20.0, menu.y + menu.h * 0.5);
    let out = h.frame(build);
    let popup = out.find(id("menu").child("popup")).expect("menu popup");
    let first = popup.children[0].bounds;
    h.click_at(first.x + 10.0, first.y + first.h * 0.5);
    let out = h.frame(build);
    assert_eq!(out.actions, vec![UiAction::Clicked(id("modified"))]);

    // Context menu opened programmatically.
    let menu_id = id("ctx");
    h.ui.open_context_menu(menu_id, 100.0, 80.0);
    let build_ctx = |ui: &mut UiFrame<'_>| {
        ui.panel(id("p"), |ui| {
            ui.button(id("target"), "Row");
            ui.context_menu(menu_id, |ui| {
                ui.menu_item(id("ctx.copy"), "Copy symbol", None);
                ui.menu_item(id("ctx.remove"), "Remove", Some("Del"));
            });
        });
    };
    let out = h.frame(build_ctx);
    let popup = out.find(menu_id.child("popup")).expect("context popup");
    assert_eq!(popup.role, Role::Menu);
    assert!((popup.bounds.x - 100.0).abs() < 1.0);
    let second = popup.children[1].bounds;
    h.click_at(second.x + 10.0, second.y + second.h * 0.5);
    let out = h.frame(build_ctx);
    assert_eq!(out.actions, vec![UiAction::Clicked(id("ctx.remove"))]);
}

#[test]
fn empty_state_progress_spinner_and_custom_painter() {
    let mut h = Harness::new(560.0, 380.0);
    let build = |ui: &mut UiFrame<'_>| {
        ui.panel(id("p"), |ui| {
            ui.empty_state(
                id("empty"),
                EmptyStateOptions::new(
                    BuiltinIcon::Chart,
                    "No symbols yet",
                    "Add a symbol to start tracking a market.",
                )
                .action(id("add"), "Add symbol"),
            );
            ui.progress(id("progress"), 0.6, Some("60%"));
            ui.spinner(id("spinner"), Some("Loading..."));
            ui.row(id("spark-row"), |ui| {
                ui.label("Sparkline");
                ui.custom(80.0, 20.0, |p| {
                    let (w, h) = p.size();
                    p.rounded_rect(
                        0.0,
                        0.0,
                        w,
                        h,
                        2.0,
                        Some(ochart_render::Color::rgb(20, 30, 40)),
                        None,
                    );
                    p.polyline(
                        &[
                            (2.0, h - 4.0),
                            (20.0, 12.0),
                            (40.0, 15.0),
                            (60.0, 5.0),
                            (w - 2.0, 8.0),
                        ],
                        ochart_render::Color::rgb(60, 200, 220),
                        1.5,
                        false,
                    );
                    p.text(
                        4.0,
                        1.0,
                        "UP",
                        ochart_ui::TypeToken::Caption,
                        ochart_render::Color::WHITE,
                    );
                });
            });
        });
    };
    let out = h.frame(build);
    let add = out.find(id("add")).expect("add action button");
    assert_eq!(add.role, Role::Button);
    let (ax, ay) = center(add.bounds);
    h.click_at(ax, ay);
    let out = h.frame(build);
    assert_eq!(out.actions, vec![UiAction::Clicked(id("add"))]);
    let progress = out.find(id("progress")).expect("progress");
    assert_eq!(progress.role, Role::ProgressBar);
    assert_eq!(progress.value.as_deref(), Some("60%"));
    let spinner = out.find(id("spinner")).expect("spinner");
    assert_eq!(spinner.role, Role::ProgressBar);
    assert!(spinner.state.contains(StateFlags::BUSY));
    assert_eq!(spinner.name, "Loading...");
    // Custom painter output is rendered: look for accent-ish pixels in the rendered image.
    let image = h.render_validated(&out);
    assert!(
        image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[2] > 150 && px[0] < 120),
        "custom sparkline colour must be visible"
    );
    let custom = out
        .display_list
        .items
        .iter()
        .any(|item| matches!(item, ochart_render::DisplayItem::Polyline { .. }));
    assert!(
        custom,
        "custom painter polyline must reach the display list"
    );
}

#[test]
fn scroll_area_wheel_set_offset_and_clamped() {
    let mut h = Harness::new(400.0, 260.0);
    let build = |ui: &mut UiFrame<'_>| {
        ui.panel_fill(id("p"), |ui| {
            ui.scroll_area(id("scroll"), |ui| {
                for i in 0..30 {
                    ui.button(id(&format!("row{i}")), &format!("Row {i}"));
                }
            });
        });
    };
    let out = h.frame(build);
    let area = out.find(id("scroll")).expect("scroll").bounds;
    assert_eq!(h.ui.scroll_offset(id("scroll")), Some(0.0));
    h.wheel(area.x + 40.0, area.y + 40.0, -60.0);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::Scroll {
            id: id("scroll"),
            offset: 60.0
        }]
    );
    assert_eq!(h.ui.scroll_offset(id("scroll")), Some(60.0));
    // Content moved up: first button starts at area.y + 4 - 60.
    let first = out.find(id("row0")).expect("row0").bounds;
    assert!(
        first.y < area.y,
        "scrolled content must move up: {first:?} vs {area:?}"
    );
    // Clamp to bottom.
    h.ui.set_scroll_offset(id("scroll"), 100_000.0);
    let _ = h.frame(build);
    let max = h.ui.scroll_offset(id("scroll")).expect("offset");
    assert!(max > 500.0 && max < 900.0, "clamped offset {max}");
    // Wheel up at top clamps to zero.
    h.ui.set_scroll_offset(id("scroll"), 0.0);
    let _ = h.frame(build);
    h.wheel(area.x + 40.0, area.y + 40.0, 60.0);
    let _ = h.frame(build);
    assert_eq!(h.ui.scroll_offset(id("scroll")), Some(0.0));
}

fn watchlist(
    ui: &mut UiFrame<'_>,
    selected: Option<usize>,
    count: &mut usize,
    realized: &mut Vec<usize>,
) {
    let items: Vec<(String, String, String)> = (0..1000)
        .map(|i| {
            (
                format!("SYM{i:03}"),
                format!("{:02}.{:02}", 1 + i % 97, i % 100),
                format!(
                    "{:+}.{:02}%",
                    if i % 2 == 0 { "+" } else { "-" },
                    (i % 7) as f32 * 0.13
                ),
            )
        })
        .collect();
    let cfg = VirtualListConfig::new(28.0, 1000)
        .selected(selected)
        .overscan(4)
        .height(280.0);
    ui.panel(id("watchlist"), |ui| {
        ui.label_strong("Watchlist");
        ui.virtual_list(id("list"), cfg, |ui, index| {
            *count += 1;
            realized.push(index);
            let (sym, last, chg) = &items[index];
            ui.label_strong(sym);
            ui.spacer();
            ui.label(last);
            ui.label_secondary(chg);
        });
    });
}

#[test]
fn virtual_list_realizes_only_visible_rows_with_overscan_and_scrolls() {
    let mut h = Harness::new(360.0, 420.0);
    let mut count = 0usize;
    let mut realized = Vec::new();
    let mut selected: Option<usize> = None;
    let out = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    // Viewport 280 / 28 = 10 visible rows + 4 overscan below.
    assert_eq!(count, 14, "realized rows: {realized:?}");
    assert_eq!(realized, (0..14).collect::<Vec<_>>());
    let list = out.find(id("list")).expect("list semantics");
    assert_eq!(list.role, Role::List);
    // Semantics publishes only the visible rows (overscan rows with empty bounds are hidden).
    assert_eq!(list.children.len(), 10);
    assert_eq!(
        list.children[0].name.split_whitespace().next(),
        Some("SYM000")
    );
    assert!(list.children.iter().all(|c| c.bounds.h > 0.0));
    let list_rect = list.bounds;

    // Scroll to the middle: rows around index 500 are realized, at most 10 + 8 overscan.
    h.ui.set_scroll_offset(id("list"), 28.0 * 500.0);
    count = 0;
    realized.clear();
    let out = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(count, 18, "realized rows at middle: {realized:?}");
    assert_eq!(realized.first(), Some(&496));
    assert_eq!(realized.last(), Some(&513));
    let list = out.find(id("list")).expect("list");
    assert_eq!(list.children.len(), 10);
    assert!(list.children.iter().all(|c| c.bounds.h > 0.0));
    assert_eq!(
        list.children[0].name.split_whitespace().next(),
        Some("SYM500")
    );
    assert_eq!(
        list.children[9].name.split_whitespace().next(),
        Some("SYM509")
    );

    // Wheel scroll up by 84 px (3 rows).
    h.wheel(list_rect.x + 60.0, list_rect.y + 60.0, 84.0);
    count = 0;
    realized.clear();
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(h.ui.scroll_offset(id("list")), Some(28.0 * 497.0));
    count = 0;
    realized.clear();
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(realized.first(), Some(&493));
    assert!(count <= 18);

    // Click row index 500 -> ListSelected, focus the list.
    h.click_at(list_rect.x + 80.0, list_rect.y + 28.0 * 3.0 + 14.0);
    count = 0;
    realized.clear();
    let out = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(
        out.actions,
        vec![UiAction::ListSelected {
            id: id("list"),
            index: 500
        }]
    );
    assert_eq!(h.ui.list_selected(id("list")), Some(500));
    selected = Some(500);
    let out = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert!(
        out.find(id("list"))
            .expect("list")
            .state
            .contains(StateFlags::FOCUSED)
    );
    let rows: Vec<_> = out
        .find(id("list"))
        .expect("list")
        .children
        .iter()
        .map(|c| c.name.split_whitespace().next().unwrap_or("").to_owned())
        .collect();
    assert!(rows.contains(&"SYM500".to_owned()));

    // Regression: with a selected row (500) wheel scrolling must not snap back to it.
    h.ui.set_scroll_offset(id("list"), 28.0 * 500.0);
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    h.wheel(list_rect.x + 60.0, list_rect.y + 60.0, 84.0);
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(h.ui.scroll_offset(id("list")), Some(28.0 * 500.0 - 84.0));
    count = 0;
    realized.clear();
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(
        h.ui.scroll_offset(id("list")),
        Some(28.0 * 500.0 - 84.0),
        "wheel scroll with a selected row must persist (no re-pin)"
    );
    assert_eq!(realized.first(), Some(&493));

    // Regression: scrollbar thumb drag with a selected row also persists across frames.
    let offset_before = 28.0 * 500.0 - 84.0;
    let content_h = 1000.0 * 28.0;
    let track_top = list_rect.y + 2.0;
    let track_h = list_rect.h - 4.0;
    let thumb_h = ((list_rect.h / content_h) * track_h)
        .max(32.0_f32.min(track_h))
        .min(track_h);
    let max_scroll = content_h - list_rect.h;
    let thumb_top = track_top + (offset_before / max_scroll) * (track_h - thumb_h);
    let thumb_x = list_rect.right() - 5.0;
    let grab_y = thumb_top + thumb_h * 0.5;
    h.mouse_move(thumb_x, grab_y);
    h.mouse_down(thumb_x, grab_y);
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    h.mouse_move(thumb_x, grab_y + 40.0);
    let out = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    let after_drag = h.ui.scroll_offset(id("list")).expect("offset");
    assert!(
        after_drag > offset_before + 100.0,
        "scrollbar drag should scroll down: {after_drag} vs {offset_before}"
    );
    assert!(
        out.actions
            .iter()
            .any(|a| matches!(a, UiAction::Scroll { id: i, .. } if *i == id("list")))
    );
    h.mouse_up(thumb_x, grab_y + 40.0);
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(
        h.ui.scroll_offset(id("list")),
        Some(after_drag),
        "scrollbar drag offset with a selected row must persist"
    );
    // Restore the middle position for the End/Home checks below.
    h.ui.set_scroll_offset(id("list"), 28.0 * 500.0);
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));

    // End jumps to the last item and keeps the realized window bounded.
    h.key(Key::End, Modifiers::NONE);
    count = 0;
    realized.clear();
    let out = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(
        out.actions.first(),
        Some(&UiAction::ListSelected {
            id: id("list"),
            index: 999
        })
    );
    assert!(out.actions.contains(&UiAction::Scroll {
        id: id("list"),
        offset: 1000.0 * 28.0 - 280.0
    }));
    assert_eq!(h.ui.list_selected(id("list")), Some(999));
    // The realized window follows the new scroll offset on the next build pass.
    count = 0;
    realized.clear();
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert!(count <= 18, "rows realized at end: {count}");
    assert_eq!(realized.last(), Some(&999));
    assert!(
        (h.ui.scroll_offset(id("list")).expect("offset") - (1000.0 * 28.0 - 280.0)).abs() < 0.5
    );

    // Home jumps back to the first item.
    h.key(Key::Home, Modifiers::NONE);
    count = 0;
    realized.clear();
    let out = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(
        out.actions.first(),
        Some(&UiAction::ListSelected {
            id: id("list"),
            index: 0
        })
    );
    assert_eq!(h.ui.scroll_offset(id("list")), Some(0.0));
    count = 0;
    realized.clear();
    let _ = h.frame(|ui| watchlist(ui, selected, &mut count, &mut realized));
    assert_eq!(realized.first(), Some(&0));
    assert!(count <= 18);
    let _ = StatusKind::Info;
}

#[test]
fn splitter_drag_keyboard_clamp_and_reset() {
    let mut h = Harness::new(700.0, 360.0);
    let build = |ui: &mut UiFrame<'_>| {
        ui.split_h(
            id("split"),
            200.0,
            120.0,
            320.0,
            |ui| {
                ui.panel_fill(id("left"), |ui| {
                    ui.label("Watchlist");
                    ui.button(id("left.btn"), "Add");
                });
            },
            |ui| {
                ui.panel_fill(id("right"), |ui| {
                    ui.label("Chart");
                    ui.button(id("right.btn"), "Analyse");
                });
            },
        );
    };
    let out = h.frame(build);
    let splitter = out
        .semantics_root()
        .expect("root")
        .find(id("split").child("group"))
        .and_then(|group| group.children.iter().find(|c| c.role == Role::Splitter))
        .expect("splitter semantics")
        .clone();
    assert_eq!(splitter.role, Role::Splitter);
    assert_eq!(splitter.value.as_deref(), Some("200"));
    let left = out.find(id("left")).expect("left").bounds;
    let right = out.find(id("right")).expect("right").bounds;
    assert_eq!(left.w, 200.0);
    assert_eq!(right.x, 206.0);
    assert_eq!(right.w, 494.0);

    // Drag the handle 60 px to the right.
    let hx = splitter.bounds.x;
    let hy = splitter.bounds.y + 60.0;
    h.mouse_move(hx, hy);
    h.mouse_down(hx, hy);
    let _ = h.frame(build);
    h.mouse_move(hx + 60.0, hy);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::SplitterChanged {
            id: id("split"),
            value: 260.0
        }]
    );
    assert_eq!(h.ui.splitter_size(id("split")), Some(260.0));
    h.mouse_up(hx + 60.0, hy);
    let out = h.frame(build);
    assert_eq!(out.find(id("left")).expect("left").bounds.w, 260.0);
    assert_eq!(out.focused, Some(id("split")));

    // Keyboard: Right +8 -> 268, Shift+Right +32 -> 300, clamp End -> 320, Home -> 120.
    h.key(Key::Right, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::SplitterChanged {
            id: id("split"),
            value: 268.0
        }]
    );
    h.key(Key::Right, shift());
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::SplitterChanged {
            id: id("split"),
            value: 300.0
        }]
    );
    h.key(Key::End, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::SplitterChanged {
            id: id("split"),
            value: 320.0
        }]
    );
    h.key(Key::Home, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::SplitterChanged {
            id: id("split"),
            value: 120.0
        }]
    );
    // Enter restores the default (200).
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::SplitterChanged {
            id: id("split"),
            value: 200.0
        }]
    );

    // Vertical split.
    let build_v = |ui: &mut UiFrame<'_>| {
        ui.split_v(
            id("splitv"),
            120.0,
            60.0,
            200.0,
            |ui| {
                ui.panel_fill(id("top"), |ui| {
                    ui.label("Top");
                });
            },
            |ui| {
                ui.panel_fill(id("bottom"), |ui| {
                    ui.label("Bottom");
                });
            },
        );
    };
    let out = h.frame(build_v);
    let top = out.find(id("top")).expect("top").bounds;
    let bottom = out.find(id("bottom")).expect("bottom").bounds;
    assert_eq!(top.h, 120.0);
    assert_eq!(bottom.y, 126.0);
}

#[test]
fn tooltip_shows_after_hover_or_focus_dwell_and_hides_on_press_or_escape() {
    let mut h = Harness::new(480.0, 240.0);
    let build = |ui: &mut UiFrame<'_>| {
        ui.toolbar(id("bar"), |ui| {
            ui.tooltip("Refresh market data", |ui| {
                ui.icon_button(id("refresh"), BuiltinIcon::Refresh, "Refresh");
            });
            ui.button(id("save"), "Save");
        });
    };
    let out = h.frame(build);
    let refresh = out.find(id("refresh")).expect("refresh").bounds;
    assert!(out.find(id("refresh").child("tip")).is_none());

    // Hover: no tooltip before the 400 ms dwell.
    h.mouse_move(refresh.x + refresh.w * 0.5, refresh.y + refresh.h * 0.5);
    h.time_ms = 0;
    let out = h.frame(build);
    assert!(out.find(id("refresh").child("tip")).is_none());
    h.time_ms = 250;
    let out = h.frame(build);
    assert!(out.find(id("refresh").child("tip")).is_none());
    h.time_ms = 450;
    let out = h.frame(build);
    let mut tips = Vec::new();
    out.semantics_root()
        .expect("root")
        .find_all(Role::ToolTip, &mut tips);
    assert_eq!(tips.len(), 1, "one tooltip after dwell");
    assert_eq!(tips[0].name, "Refresh market data");

    // Pressing the mouse hides the tooltip and restarts the dwell.
    h.mouse_down(refresh.x + refresh.w * 0.5, refresh.y + refresh.h * 0.5);
    let _ = h.frame(build);
    let mut tips = Vec::new();
    h.time_ms = 500;
    let out = h.frame(build);
    out.semantics_root()
        .expect("root")
        .find_all(Role::ToolTip, &mut tips);
    assert!(tips.is_empty(), "tooltip hidden while pressing");
    h.mouse_up(refresh.x + refresh.w * 0.5, refresh.y + refresh.h * 0.5);
    let _ = h.frame(build);
    // Wrapper id changed (auto sequence shifted by dynamic items?) — find tooltip by role again.
    let mut tips = Vec::new();
    out.semantics_root()
        .expect("root")
        .find_all(Role::ToolTip, &mut tips);
    assert!(tips.is_empty());

    // Keyboard focus dwell also shows the tooltip.
    let mut h = Harness::new(480.0, 240.0);
    let _ = h.frame(build);
    h.key(Key::Tab, Modifiers::NONE);
    h.time_ms = 100;
    let _ = h.frame(build);
    h.time_ms = 520;
    let out = h.frame(build);
    let mut tips = Vec::new();
    out.semantics_root()
        .expect("root")
        .find_all(Role::ToolTip, &mut tips);
    assert_eq!(tips.len(), 1, "tooltip after keyboard focus dwell");
    // Escape hides it.
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(build);
    let mut tips = Vec::new();
    out.semantics_root()
        .expect("root")
        .find_all(Role::ToolTip, &mut tips);
    assert!(tips.is_empty(), "Escape hides the tooltip");
}

#[test]
fn toast_dwell_hover_pause_error_persist_and_action() {
    let mut h = Harness::new(480.0, 300.0);
    let build = |ui: &mut UiFrame<'_>| {
        ui.panel_fill(id("p"), |ui| {
            ui.label("Body");
        });
        ui.toast(
            id("t.info"),
            ToastOptions::success("Saved", "Workspace saved to disk").action(id("t.undo"), "Undo"),
        );
        ui.toast(
            id("t.err"),
            ToastOptions::error("Import failed", "Line 12: invalid price"),
        );
    };
    h.time_ms = 0;
    let out = h.frame(build);
    let info = out.find(id("t.info")).expect("toast group");
    assert_eq!(info.role, Role::Group);
    assert!(info.state.contains(StateFlags::LIVE_POLITE));
    assert!(out.find(id("t.info").child("title")).is_some());
    let err = out.find(id("t.err")).expect("error toast");
    assert!(err.state.contains(StateFlags::LIVE_ASSERTIVE));
    let action = out.find(id("t.undo")).expect("toast action button");
    assert_eq!(action.role, Role::Button);

    // Click the Undo action.
    let (ax, ay) = center(action.bounds);
    h.click_at(ax, ay);
    let out = h.frame(build);
    assert!(
        out.actions.contains(&UiAction::ToastAction {
            toast: id("t.info"),
            action: id("t.undo")
        }),
        "actions: {:?}",
        out.actions
    );

    // Info toast with an action dwells 8 s; hover pauses the timer.
    let toast_rect = out.find(id("t.info")).expect("toast group").bounds;
    h.time_ms = 4_000;
    let _ = h.frame(build);
    // Hover to pause.
    h.mouse_move(toast_rect.x + 30.0, toast_rect.y + 20.0);
    h.time_ms = 12_000;
    let out = h.frame(build);
    assert!(out.find(id("t.info")).is_some(), "hovered toast must stay");
    // Unhover: full dwell restarts from the last hovered frame.
    h.mouse_move(10.0, 10.0);
    h.time_ms = 12_100;
    let out = h.frame(build);
    assert!(out.find(id("t.info")).is_some());
    h.time_ms = 20_000;
    let out = h.frame(build);
    assert!(
        out.find(id("t.info")).is_none(),
        "info toast expires after dwell"
    );
    assert!(
        out.actions
            .contains(&UiAction::ToastDismissed(id("t.info")))
    );
    // Error toast persists.
    assert!(out.find(id("t.err")).is_some());
    h.time_ms = 500_000;
    let out = h.frame(build);
    assert!(out.find(id("t.err")).is_some(), "error toast persists");
    assert!(out.find(id("t.info")).is_none());
}

#[test]
fn semantics_roles_cover_required_widgets_and_bounds_are_physical() {
    let mut h = Harness::new(640.0, 400.0);
    let build = |ui: &mut UiFrame<'_>| {
        ui.panel(id("p"), |ui| {
            ui.heading("Heading");
            ui.label("Body text");
            ui.button(id("btn"), "Run");
            ui.checkbox(id("chk"), true, "Check");
            ui.text_input(id("txt"), "Search...");
            ui.dropdown(id("dd"), &["A", "B"], 1);
            ui.slider(id("sl"), 0.5, 0.0, 1.0, 0.1);
            ui.tabs(id("tb"), &["One", "Two"], 1);
        });
    };
    let out = h.frame(build);
    let root = out.semantics_root().expect("root");
    assert_eq!(root.role, Role::Window);
    let mut roles = Vec::new();
    root.visit(&mut |node| roles.push(node.role));
    for role in [
        Role::Group,
        Role::Heading,
        Role::Text,
        Role::Button,
        Role::CheckBox,
        Role::TextInput,
        Role::ComboBox,
        Role::Slider,
        Role::Tab,
    ] {
        assert!(roles.contains(&role), "missing role {role:?} in {roles:?}");
    }
    let btn = out.find(id("btn")).expect("btn");
    assert!(btn.bounds.w > 0.0 && btn.bounds.h > 0.0);
    assert!(btn.actions.contains(&SemanticsAction::Invoke));
    assert!(
        out.find(id("chk"))
            .expect("chk")
            .state
            .contains(StateFlags::CHECKED)
    );
    assert_eq!(out.find(id("dd")).expect("dd").value.as_deref(), Some("B"));
    // High-DPI: bounds scale with dpi_scale.
    let mut hidpi = Harness::with_theme(Theme::for_kind(ThemeKind::Light), 1280.0, 800.0);
    hidpi.dpi = 2.0;
    let out = hidpi.frame(build);
    let btn = out.find(id("btn")).expect("btn");
    assert!(btn.bounds.y > 0.0);
    // 640x400 logical at 2x -> chip button height stays 28 logical = 56 physical.
    assert_eq!(btn.bounds.h, 56.0);
    let image = hidpi.render_validated(&out);
    assert_eq!((image.width, image.height), (1280, 800));
}

#[test]
fn styled_frame_and_fill_containers_fill_available_space() {
    let mut h = Harness::new(600.0, 300.0);
    // Simple layout assertions using grid + custom frame.
    let build2 = |ui: &mut UiFrame<'_>| {
        ui.column(id("col"), |ui| {
            ui.frame_box(
                id("box"),
                FrameStyle::new()
                    .fill(ochart_render::Color::BLACK)
                    .padding(ochart_ui::Insets::all(10.0))
                    .gap(4.0),
                |ui| {
                    ui.label("A");
                    ui.label("B");
                },
            );
            ui.grid(id("grid"), 3, 8.0, |ui| {
                ui.button(id("g1"), "One");
                ui.button(id("g2"), "Two");
                ui.button(id("g3"), "Three");
                ui.button(id("g4"), "Four");
            });
        });
    };
    let out = h.frame(build2);
    let col = out.find(id("col")).expect("col").bounds;
    let box_ = out.find(id("box")).expect("box").bounds;
    assert_eq!(box_.w, col.w);
    assert_eq!((box_.x, box_.y), (0.0, 0.0));
    // Box content: two 16 DIP label lines with a 4 DIP gap plus 10 DIP padding = 56 DIP.
    assert_eq!(box_.h, 56.0);
    let grid = out.find(id("grid")).expect("grid").bounds;
    // Containers advance the parent cursor exactly once: the 8 DIP column gap separates them.
    assert_eq!(grid.y, box_.bottom() + 8.0);
    // 3 equal columns across 600 px with two 8 px gaps: cell = (600 - 16) / 3.
    let cell = (600.0 - 16.0) / 3.0;
    let g1 = out.find(id("g1")).expect("g1").bounds;
    let g2 = out.find(id("g2")).expect("g2").bounds;
    let g3 = out.find(id("g3")).expect("g3").bounds;
    let g4 = out.find(id("g4")).expect("g4").bounds;
    assert!((g1.x - 0.0).abs() < 0.01 && (g1.y - grid.y).abs() < 0.01);
    assert!((g2.x - (cell + 8.0)).abs() < 0.01, "g2.x={}", g2.x);
    assert!((g3.x - 2.0 * (cell + 8.0)).abs() < 0.01, "g3.x={}", g3.x);
    assert_eq!(
        (g4.x, g4.y),
        (0.0, grid.y + 28.0 + 8.0),
        "second grid row wraps with 8 DIP gap"
    );
    // Buttons hug their natural width (min 72 DIP) inside the 194.67 DIP cells.
    assert_eq!(g1.w, 72.0);
    assert_eq!(grid.h, 28.0 + 8.0 + 28.0);
}

#[test]
fn alternative_shortcut_fires_and_clear_focus_restores_it() {
    let mut h = Harness::new(560.0, 320.0);
    h.ui.register_command(
        CommandSpec::new("draw.delete", "Delete drawing")
            .with_shortcut_str("Delete")
            .expect("shortcut")
            .with_extra_shortcut_str("Backspace")
            .expect("shortcut"),
    );
    let build = |ui: &mut UiFrame<'_>| {
        ui.panel(id("p"), |ui| {
            ui.text_input(id("search"), "Search");
            ui.label("canvas");
        });
    };
    let _ = h.frame(build);
    // With no focused field both Delete and Backspace fire the command.
    h.key(Key::Delete, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::Command(String::from("draw.delete"))]
    );
    h.key(Key::Backspace, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::Command(String::from("draw.delete"))]
    );
    // A focused text input consumes both keys as editing keys instead of firing the command.
    let search = out.find(id("search")).expect("search").bounds;
    h.click_at(search.x + 10.0, search.y + search.h * 0.5);
    let _ = h.frame(build);
    h.text("ab");
    let _ = h.frame(build);
    assert_eq!(h.ui.text_value(id("search")), Some("ab"));
    h.key(Key::Backspace, Modifiers::NONE);
    let out = h.frame(build);
    assert!(!out.has_action(|action| matches!(action, UiAction::Command(_))));
    assert_eq!(h.ui.text_value(id("search")), Some("a"));
    h.key(Key::Delete, Modifiers::NONE);
    let out = h.frame(build);
    assert!(!out.has_action(|action| matches!(action, UiAction::Command(_))));
    // Clearing focus restores single-key shortcuts (app calls this on canvas right-click).
    h.ui.clear_focus();
    h.key(Key::Backspace, Modifiers::NONE);
    let out = h.frame(build);
    assert_eq!(
        out.actions,
        vec![UiAction::Command(String::from("draw.delete"))]
    );
    assert_eq!(h.ui.focused(), None);
}

#[test]
fn vertical_tabs_and_swatch_click_keyboard_and_semantics() {
    fn scene(tab: usize, picked: usize, ui: &mut UiFrame<'_>) {
        ui.panel(id("p"), |ui| {
            ui.tabs_vertical(
                id("vtabs"),
                &["Symbol", "Status line", "Scales and lines", "Canvas"],
                tab,
            );
            for (index, color) in [
                ochart_render::Color::rgb(0x2F, 0xBF, 0x8F),
                ochart_render::Color::rgb(0xF0, 0x61, 0x6D),
            ]
            .into_iter()
            .enumerate()
            {
                ui.swatch(
                    id(&format!("sw{index}")),
                    color,
                    &format!("#{index}"),
                    picked == index,
                );
            }
        });
    }
    let mut h = Harness::new(640.0, 420.0);
    let mut tab = 0usize;
    let mut picked = 0usize;
    let out = h.frame(|ui| scene(tab, picked, ui));
    let vtabs = out.find(id("vtabs")).expect("vtabs");
    assert_eq!(vtabs.role, Role::TabList);
    assert_eq!(vtabs.children.len(), 4);
    for index in 1..4 {
        assert!(
            (vtabs.children[index].bounds.y - vtabs.children[index - 1].bounds.y - 32.0).abs()
                < 0.01
        );
        assert!((vtabs.children[index].bounds.x - vtabs.children[0].bounds.x).abs() < 0.01);
    }
    assert!(vtabs.children[0].state.contains(StateFlags::SELECTED));
    let (tx, ty) = center(vtabs.children[3].bounds);
    h.click_at(tx, ty);
    let out = h.frame(|ui| scene(tab, picked, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::TabSelected {
            id: id("vtabs"),
            index: 3
        }]
    );
    tab = 3;
    let _ = h.frame(|ui| scene(tab, picked, ui));
    // Down wraps to the first tab; Up wraps back to the last.
    h.key(Key::Down, Modifiers::NONE);
    let out = h.frame(|ui| scene(tab, picked, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::TabSelected {
            id: id("vtabs"),
            index: 0
        }]
    );
    tab = 0;
    let out = h.frame(|ui| scene(tab, picked, ui));
    assert!(
        out.find(id("vtabs")).expect("vtabs").children[0]
            .state
            .contains(StateFlags::SELECTED)
    );

    // Swatch: accessible button with selected state; click, Space and Enter emit Clicked.
    let sw1 = out.find(id("sw1")).expect("swatch");
    assert_eq!(sw1.role, Role::Button);
    assert_eq!(sw1.name, "#1");
    assert!(!sw1.state.contains(StateFlags::SELECTED));
    assert!(sw1.state.contains(StateFlags::FOCUSABLE));
    assert!(sw1.actions.contains(&SemanticsAction::Invoke));
    let (sx, sy) = center(sw1.bounds);
    h.click_at(sx, sy);
    let out = h.frame(|ui| scene(tab, picked, ui));
    assert_eq!(out.actions, vec![UiAction::Clicked(id("sw1"))]);
    picked = 1;
    let out = h.frame(|ui| scene(tab, picked, ui));
    assert!(
        out.find(id("sw1"))
            .expect("swatch")
            .state
            .contains(StateFlags::SELECTED)
    );
    h.key(Key::Space, Modifiers::NONE);
    let out = h.frame(|ui| scene(tab, picked, ui));
    assert_eq!(out.actions, vec![UiAction::Clicked(id("sw1"))]);
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| scene(tab, picked, ui));
    assert_eq!(out.actions, vec![UiAction::Clicked(id("sw1"))]);
    let image = h.render_validated(&out);
    assert_eq!((image.width, image.height), (640, 420));
}

#[test]
fn slider_inside_centered_modal_tracks_its_visible_position() {
    fn scene(value: f32, ui: &mut UiFrame<'_>) {
        ui.modal(id("m"), "Slider modal", |ui| {
            ui.slider_with(
                id("opacity"),
                value,
                0.0,
                100.0,
                1.0,
                SliderOptions::new()
                    .width(200.0)
                    .label("Opacity")
                    .show_value(false),
            );
        });
    }
    let mut h = Harness::new(640.0, 480.0);
    let out = h.frame(|ui| scene(20.0, ui));
    assert!(out.actions.is_empty());
    let slider = out.find(id("opacity")).expect("slider in modal").bounds;
    // The modal is centered vertically far below the top of the window; clicking the middle of
    // the visible slider node must map to ~50% (the stored track follows the modal translation).
    let click_x = slider.x + 84.0 + 8.0 + 100.0;
    let click_y = slider.y + slider.h * 0.5;
    h.mouse_move(click_x, click_y);
    h.mouse_down(click_x, click_y);
    let out = h.frame(|ui| scene(20.0, ui));
    assert!(
        matches!(
            out.actions.as_slice(),
            [UiAction::SliderChanged { id: i, value: v }] if *i == id("opacity") && (*v - 50.0).abs() <= 5.0
        ),
        "modal slider click actions: {:?} (slider {:?})",
        out.actions,
        slider
    );
    h.mouse_up(click_x, click_y);
    let _ = h.frame(|ui| scene(20.0, ui));
}

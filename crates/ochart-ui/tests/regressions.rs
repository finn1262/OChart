//! Regression tests for independent-review findings on PR #42: virtual-list scroll re-pin,
//! custom painter translations, non-finite numeric/splitter bounds, modal text editing, long
//! dropdown keyboard navigation, popups inside modals, semantics inertness under overlays and
//! routing edge cases.

mod common;

use common::{Harness, ctrl};
use ochart_platform::{InputEvent, Key, Modifiers};
use ochart_render::{Color, RgbaImage};
use ochart_ui::{
    CommandSpec, DropdownOptions, NumericInputOptions, Role, SliderOptions, StateFlags,
    ToastOptions, UiAction, UiFrame, VirtualListConfig, id,
};

fn magenta() -> Color {
    Color::rgb(255, 0, 255)
}

fn green() -> Color {
    Color::rgb(0, 255, 0)
}

fn pixels_of(image: &RgbaImage, color: Color) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for y in 0..image.height {
        for x in 0..image.width {
            if image.pixel(x, y) == Some([color.r, color.g, color.b, 255]) {
                out.push((x, y));
            }
        }
    }
    out
}

fn bounds_of(points: &[(u32, u32)]) -> Option<(u32, u32, u32, u32)> {
    let first = *points.first()?;
    let mut min_x = first.0;
    let mut min_y = first.1;
    let mut max_x = first.0;
    let mut max_y = first.1;
    for &(x, y) in points {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    Some((min_x, min_y, max_x, max_y))
}

// ----- custom painter translations ------------------------------------------------------

fn custom_scroll_scene(ui: &mut UiFrame<'_>) {
    ui.panel_fill(id("p"), |ui| {
        ui.scroll_area(id("scroll"), |ui| {
            ui.button(id("b0"), "Top");
            ui.custom_with_id(id("art"), 80.0, 16.0, |p| {
                p.fill_rect(0.0, 0.0, 80.0, 16.0, magenta());
                p.fill_rect(0.0, 0.0, 20.0, 16.0, green());
            });
            for i in 0..6 {
                ui.button(id(&format!("row{i}")), "Row");
            }
        });
    });
}

#[test]
fn custom_painter_follows_scroll_area_scroll_and_clip() {
    let mut h = Harness::new(360.0, 240.0);
    let out = h.frame(custom_scroll_scene);
    let scroll = out.find(id("scroll")).expect("scroll area").bounds;
    // Content origin = viewport + 4 DIP gutter. Top button 28 + gap 8 -> art at y = 4 + 36 = 40
    // relative to the viewport, x = 4.
    let base_y = scroll.y + 40.0;
    let image = h.render_validated(&out);
    let px = pixels_of(&image, magenta());
    let (min_x, min_y, max_x, max_y) = bounds_of(&px).expect("custom paint visible before scroll");
    // The green strip covers the first 20 DIP, so magenta spans x = origin + 20 .. origin + 79.
    assert_eq!(min_x as f32, scroll.x + 4.0 + 20.0);
    assert_eq!(min_y as f32, base_y);
    assert_eq!(max_x as f32, scroll.x + 4.0 + 79.0);
    assert_eq!(max_y as f32, base_y + 15.0);

    // Scroll down 30 DIP: the art must move up by 30 (items follow the translated node rect).
    h.ui.set_scroll_offset(id("scroll"), 30.0);
    let out = h.frame(custom_scroll_scene);
    let image = h.render_validated(&out);
    let px = pixels_of(&image, magenta());
    let (min_x, min_y, _, max_y) = bounds_of(&px).expect("custom paint visible after scroll");
    assert_eq!(
        min_x as f32,
        scroll.x + 4.0 + 20.0,
        "x unchanged by vertical scroll"
    );
    assert_eq!(min_y as f32, base_y - 30.0);
    assert_eq!(max_y as f32, base_y - 30.0 + 15.0);
    // The green strip (first 20 DIP) is part of the same custom widget and moved with it.
    let green_px = pixels_of(&image, green());
    let (gx, gy, gx2, _) = bounds_of(&green_px).expect("green strip");
    assert_eq!(gx as f32, scroll.x + 4.0);
    assert_eq!(gy as f32, base_y - 30.0);
    assert_eq!(gx2 as f32, scroll.x + 4.0 + 19.0);

    // Scroll past the art: it is clipped away by the scroll viewport, nothing leaks outside.
    h.ui.set_scroll_offset(id("scroll"), 120.0);
    let out = h.frame(custom_scroll_scene);
    let image = h.render_validated(&out);
    assert!(
        pixels_of(&image, magenta()).is_empty(),
        "scrolled-out custom art must be clipped"
    );
    assert!(pixels_of(&image, green()).is_empty());
}

#[test]
fn custom_painter_follows_row_spacer_reflow() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel(id("p"), |ui| {
            ui.row_centered(id("row"), 8.0, |ui| {
                ui.label("Left");
                ui.spacer();
                ui.custom_with_id(id("art"), 24.0, 12.0, |p| {
                    p.fill_rect(0.0, 0.0, 24.0, 12.0, green());
                });
                ui.button(id("right"), "Right");
            });
        });
    }
    let mut h = Harness::new(360.0, 120.0);
    let out = h.frame(scene);
    let right = out.find(id("right")).expect("right button").bounds;
    let image = h.render_validated(&out);
    let px = pixels_of(&image, green());
    let (min_x, _, max_x, max_y) = bounds_of(&px).expect("custom art visible");
    // The art sits immediately left of the Right button (24 wide, 8 DIP gap) after spacer reflow,
    // not at its build-time position right after the spacer was first measured.
    assert_eq!(
        max_x as f32,
        right.x - 8.0 - 1.0,
        "art ends 8 DIP before the button"
    );
    assert_eq!(min_x as f32, right.x - 8.0 - 24.0);
    assert!(
        max_x as f32 > 200.0,
        "art is pushed to the right side: max_x={max_x}"
    );
    assert!(max_y > 0);
}

fn modal_art_scene(open: bool, ui: &mut UiFrame<'_>) {
    ui.panel_fill(id("bg"), |ui| {
        ui.label("Background");
    });
    if open {
        ui.modal_with(
            id("art.dialog"),
            ochart_ui::ModalOptions::new("Art").width(368.0),
            |ui| {
                ui.label("Intro");
                ui.custom_with_id(id("m.art"), 30.0, 12.0, |p| {
                    p.fill_rect(0.0, 0.0, 30.0, 12.0, magenta());
                });
                ui.row(id("m.footer"), |ui| {
                    ui.spacer();
                    ui.button(id("m.cancel"), "Cancel");
                    ui.primary_button(id("m.ok"), "OK");
                });
            },
        );
    }
}

#[test]
fn custom_painter_follows_modal_centering_and_body_scroll() {
    // Modal geometry at 400x300: width 368 -> x = 16, content x = 16 + 20 = 36.
    // Content: label 16 + gap 8 + art 12 + gap 8 + row 28 = 72; body = 12 + 72 + 12 = 96;
    // dialog height = 52 + 96 = 148 -> centered y = (300 - 148) / 2 = 76;
    // art final y = 76 + 52 (header) + 12 (pad) + 16 (label) + 8 (gap) = 164.
    let mut open = false;
    let mut h = Harness::new(400.0, 300.0);
    let _ = h.frame(|ui| modal_art_scene(open, ui));
    open = true;
    let out = h.frame(|ui| modal_art_scene(open, ui));
    assert_eq!(out.active_modal, Some(id("art.dialog")));
    let dialog = out.find(id("art.dialog")).expect("dialog").bounds;
    assert_eq!((dialog.x, dialog.y, dialog.h), (16.0, 76.0, 148.0));
    let image = h.render_validated(&out);
    let px = pixels_of(&image, magenta());
    let (min_x, min_y, max_x, max_y) = bounds_of(&px).expect("modal custom art visible");
    assert_eq!(
        (min_x, min_y),
        (36, 164),
        "custom art sits at its final modal position"
    );
    assert_eq!((max_x, max_y), (65, 175));

    // Long content scrolls: custom art follows the body scroll (wheel over the dialog).
    fn long_modal(open: bool, ui: &mut UiFrame<'_>) {
        ui.panel_fill(id("bg"), |ui| {
            ui.label("Background");
        });
        if open {
            ui.modal_with(
                id("long.dialog"),
                ochart_ui::ModalOptions::new("Long").width(320.0),
                |ui| {
                    ui.label("Intro");
                    ui.custom_with_id(id("long.art"), 20.0, 10.0, |p| {
                        p.fill_rect(0.0, 0.0, 20.0, 10.0, magenta());
                    });
                    for i in 0..10 {
                        ui.button(id(&format!("long.b{i}")), "Button");
                    }
                },
            );
        }
    }
    let mut open = false;
    let mut h = Harness::new(400.0, 300.0);
    let _ = h.frame(|ui| long_modal(open, ui));
    open = true;
    let out = h.frame(|ui| long_modal(open, ui));
    let dialog = out.find(id("long.dialog")).expect("dialog").bounds;
    let image = h.render_validated(&out);
    let before = bounds_of(&pixels_of(&image, magenta()))
        .expect("art before scroll")
        .1 as f32;
    // The dialog is clamped to 85% of 300 = 255 and overflows: wheel scrolls the body by 20 DIP.
    assert_eq!(dialog.h, 255.0);
    h.wheel(dialog.x + 40.0, dialog.y + 100.0, -20.0);
    let out = h.frame(|ui| long_modal(open, ui));
    let image = h.render_validated(&out);
    let after = bounds_of(&pixels_of(&image, magenta()))
        .expect("art after scroll")
        .1 as f32;
    assert_eq!(after, before - 20.0, "custom art follows modal body scroll");
}

// ----- non-finite bounds ----------------------------------------------------------------

#[test]
fn non_finite_numeric_range_and_splitter_bounds_do_not_panic() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel(id("p"), |ui| {
            ui.numeric_input_with(
                id("nan.both"),
                5.0,
                NumericInputOptions::new().range(f64::NAN, f64::NAN),
            );
            ui.numeric_input_with(
                id("nan.max"),
                50.0,
                NumericInputOptions::new().range(f64::NAN, 10.0),
            );
            ui.numeric_input_with(
                id("nan.min"),
                50.0,
                NumericInputOptions::new().range(10.0, f64::NAN),
            );
            ui.numeric_input_with(
                id("reversed"),
                50.0,
                NumericInputOptions::new().range(100.0, 0.0),
            );
            ui.numeric_input_with(
                id("nan.value"),
                f64::NAN,
                NumericInputOptions::new().range(0.0, 100.0).decimals(1),
            );
            ui.numeric_input_with(
                id("inf.step"),
                1.0,
                NumericInputOptions::new()
                    .range(0.0, 10.0)
                    .step(f64::INFINITY),
            );
        });
    }
    let mut h = Harness::new(520.0, 260.0);
    let out = h.frame(scene);
    let _ = h.render_validated(&out);
    assert_eq!(
        out.find(id("nan.both")).expect("nan.both").value.as_deref(),
        Some("5.00")
    );
    assert_eq!(
        out.find(id("nan.max")).expect("nan.max").value.as_deref(),
        Some("10.00")
    );
    assert_eq!(
        out.find(id("nan.min")).expect("nan.min").value.as_deref(),
        Some("50.00")
    );
    assert_eq!(
        out.find(id("reversed")).expect("reversed").value.as_deref(),
        Some("50.00")
    );
    assert_eq!(
        out.find(id("nan.value"))
            .expect("nan.value")
            .value
            .as_deref(),
        Some("0.0")
    );
    assert_eq!(
        out.find(id("inf.step")).expect("inf.step").value.as_deref(),
        Some("1.00")
    );

    // The sanitised inputs keep working interactively (step buttons clamp to the fallback range).
    let nan_both = out.find(id("nan.both")).expect("nan.both").bounds;
    h.click_at(
        nan_both.x + nan_both.w - 12.0,
        nan_both.y + nan_both.h * 0.5,
    );
    let out = h.frame(scene);
    assert_eq!(
        out.actions,
        vec![UiAction::NumericChanged {
            id: id("nan.both"),
            value: 6.0
        }]
    );
    let nan_max = out.find(id("nan.max")).expect("nan.max").bounds;
    h.click_at(nan_max.x + nan_max.w - 12.0, nan_max.y + nan_max.h * 0.5);
    let out = h.frame(scene);
    assert!(
        out.actions.is_empty(),
        "stepping at the clamped max does nothing: {:?}",
        out.actions
    );

    // Non-finite splitter size/min/max must not propagate NaN geometry into the display list.
    fn split_scene(ui: &mut UiFrame<'_>) {
        ui.split_h(
            id("split.nan"),
            f32::NAN,
            f32::NAN,
            f32::NAN,
            |ui| {
                ui.panel_fill(id("left"), |ui| {
                    ui.label("Left");
                });
            },
            |ui| {
                ui.panel_fill(id("right"), |ui| {
                    ui.label("Right");
                });
            },
        );
        ui.split_v(
            id("split.inf"),
            f32::INFINITY,
            10.0,
            f32::INFINITY,
            |ui| {
                ui.panel(id("top"), |ui| {
                    ui.label("Top");
                });
            },
            |ui| {
                ui.panel(id("bottom"), |ui| {
                    ui.label("Bottom");
                });
            },
        );
    }
    let mut h = Harness::new(480.0, 320.0);
    let out = h.frame(split_scene);
    let size = h.ui.splitter_size(id("split.nan")).expect("splitter size");
    assert!(size.is_finite(), "splitter size must be finite: {size}");
    let size_inf = h.ui.splitter_size(id("split.inf")).expect("splitter size");
    assert!(
        size_inf.is_finite(),
        "splitter size must be finite: {size_inf}"
    );
    for item in &out.display_list.items {
        let text = format!("{item:?}");
        assert!(!text.contains("NaN"), "display list contains NaN: {text}");
        assert!(!text.contains("inf"), "display list contains inf: {text}");
    }
    let _ = h.render_validated(&out);
}

// ----- modal text editing ---------------------------------------------------------------

fn modal_form(open: bool, ui: &mut UiFrame<'_>) {
    ui.panel(id("app"), |ui| {
        ui.button(id("open"), "Open");
    });
    if open {
        ui.modal(id("form"), "Form", |ui| {
            ui.text_input(id("form.name"), "Name");
            ui.numeric_input_with(
                id("form.qty"),
                1.0,
                NumericInputOptions::new()
                    .range(0.0, 100.0)
                    .step(1.0)
                    .decimals(0),
            );
            ui.row(id("form.footer"), |ui| {
                ui.spacer();
                ui.button(id("form.cancel"), "Cancel");
                ui.primary_button(id("form.ok"), "OK");
            });
        });
    }
}

#[test]
fn modal_text_and_numeric_editing_with_escape_revert_then_close() {
    let mut h = Harness::new(720.0, 520.0);
    h.ui.set_text(id("form.name"), "init");
    let mut open = false;
    let _ = h.frame(|ui| modal_form(open, ui));
    open = true;
    let out = h.frame(|ui| modal_form(open, ui));
    assert_eq!(out.active_modal, Some(id("form")));
    assert_eq!(out.focused, Some(id("form.name")));
    let _ = out;

    // Typing and editing keys work inside the dialog.
    h.text("ab");
    let out = h.frame(|ui| modal_form(open, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("form.name"),
            text: String::from("initab")
        }]
    );
    h.key(Key::Backspace, Modifiers::NONE);
    let _ = h.frame(|ui| modal_form(open, ui));
    assert_eq!(h.ui.text_value(id("form.name")), Some("inita"));
    // Home, Right, Delete.
    h.key(Key::Home, Modifiers::NONE);
    let _ = h.frame(|ui| modal_form(open, ui));
    h.key(Key::Right, Modifiers::NONE);
    let _ = h.frame(|ui| modal_form(open, ui));
    h.key(Key::Delete, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    // "inita" with the caret after "i" -> Delete removes "n" -> "iita".
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("form.name"),
            text: String::from("iita")
        }]
    );

    // Ctrl+A, Ctrl+C, End, Ctrl+V, Ctrl+Z, Ctrl+Y.
    h.key(Key::Char('a'), ctrl());
    let _ = h.frame(|ui| modal_form(open, ui));
    h.key(Key::Char('c'), ctrl());
    let _ = h.frame(|ui| modal_form(open, ui));
    assert_eq!(h.clipboard.text.as_deref(), Some("iita"));
    h.key(Key::End, Modifiers::NONE);
    let _ = h.frame(|ui| modal_form(open, ui));
    h.key(Key::Char('v'), ctrl());
    let out = h.frame(|ui| modal_form(open, ui));
    assert_eq!(h.ui.text_value(id("form.name")), Some("iitaiita"));
    assert_eq!(
        out.actions,
        vec![UiAction::TextChanged {
            id: id("form.name"),
            text: String::from("iitaiita")
        }]
    );
    h.key(Key::Char('z'), ctrl());
    let _ = h.frame(|ui| modal_form(open, ui));
    assert_eq!(h.ui.text_value(id("form.name")), Some("iita"));
    h.key(Key::Char('y'), ctrl());
    let _ = h.frame(|ui| modal_form(open, ui));
    assert_eq!(h.ui.text_value(id("form.name")), Some("iitaiita"));
    // Enter submits without closing the dialog.
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::TextSubmitted {
            id: id("form.name"),
            text: String::from("iitaiita")
        }]
    );
    assert_eq!(out.active_modal, Some(id("form")));

    // Escape reverts the field first (value at focus time was "init") and keeps the dialog open.
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    assert!(
        out.actions.iter().any(|a| matches!(a, UiAction::TextCancelled { id: i, text } if *i == id("form.name") && text == "init")),
        "actions: {:?}",
        out.actions
    );
    assert_eq!(h.ui.text_value(id("form.name")), Some("init"));
    assert_eq!(out.active_modal, Some(id("form")));
    assert!(!out.actions.contains(&UiAction::ModalClosed(id("form"))));
    assert_eq!(out.focused, Some(id("form.name")));

    // A second Escape (nothing to revert) closes the dialog.
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    assert_eq!(out.actions, vec![UiAction::ModalClosed(id("form"))]);
    assert_eq!(out.active_modal, None);
    assert_eq!(out.focused, Some(id("open")));
    let _ = h.frame(|ui| modal_form(false, ui));

    // Numeric input inside a modal: typing, Enter commit, Up/Down stepping, Escape revert.
    open = true;
    let out = h.frame(|ui| modal_form(open, ui));
    assert_eq!(out.focused, Some(id("form.name")));
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    assert_eq!(out.focused, Some(id("form.qty")));
    h.key(Key::Char('a'), ctrl());
    let _ = h.frame(|ui| modal_form(open, ui));
    h.text("42");
    let _ = h.frame(|ui| modal_form(open, ui));
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    assert!(
        out.actions.contains(&UiAction::NumericChanged {
            id: id("form.qty"),
            value: 42.0
        }),
        "actions: {:?}",
        out.actions
    );
    assert!(out.actions.iter().any(
        |a| matches!(a, UiAction::TextSubmitted { id: i, text } if *i == id("form.qty") && text == "42")
    ));
    assert_eq!(h.ui.numeric_value(id("form.qty")), Some(42.0));
    h.key(Key::Up, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::NumericChanged {
            id: id("form.qty"),
            value: 43.0
        }]
    );
    // Edit the buffer without committing, then Escape: reverts to the committed 43.
    h.text("999");
    let _ = h.frame(|ui| modal_form(open, ui));
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    assert!(out.actions.iter().any(
        |a| matches!(a, UiAction::TextCancelled { id: i, text } if *i == id("form.qty") && text == "43")
    ), "actions: {:?}", out.actions);
    assert_eq!(out.active_modal, Some(id("form")));
    assert_eq!(h.ui.numeric_value(id("form.qty")), Some(43.0));
    // Tab leaves the numeric input and commits any uncommitted edit; Esc then closes.
    h.key(Key::Char('a'), ctrl());
    let _ = h.frame(|ui| modal_form(open, ui));
    h.text("7");
    let _ = h.frame(|ui| modal_form(open, ui));
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    assert!(out.actions.contains(&UiAction::NumericChanged {
        id: id("form.qty"),
        value: 7.0
    }));
    assert_eq!(out.focused, Some(id("form.cancel")));
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| modal_form(open, ui));
    assert_eq!(out.actions, vec![UiAction::ModalClosed(id("form"))]);
}

// ----- long dropdowns -------------------------------------------------------------------

fn long_dropdown_scene(selected: usize, ui: &mut UiFrame<'_>) {
    let options: Vec<String> = (0..40).map(|i| format!("Option {i:02}")).collect();
    ui.panel_fill(id("p"), |ui| {
        ui.label("Pick one");
        ui.dropdown_with(
            id("dd"),
            &options,
            selected,
            DropdownOptions::new().width(160.0).label("Options"),
        );
    });
}

#[test]
fn long_dropdown_keyboard_navigates_all_options_and_scrolls_window() {
    let mut h = Harness::new(480.0, 420.0);
    let mut selected = 0usize;
    // Click opens the dropdown; the window shows the first options.
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let dd = out.find(id("dd")).expect("dd").bounds;
    h.click_at(dd.x + 20.0, dd.y + dd.h * 0.5);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let list = out.find(id("dd").child("popup")).expect("popup list");
    let visible = list.children.len();
    assert!((10..40).contains(&visible), "windowed options: {visible}");
    assert_eq!(list.children[0].name, "Option 00");
    assert_eq!(
        list.children[visible - 1].name,
        format!("Option {:02}", visible - 1)
    );

    // End jumps to option 39 (not the last visible one) and scrolls the window to it.
    h.key(Key::End, Modifiers::NONE);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let list = out.find(id("dd").child("popup")).expect("popup list");
    assert_eq!(list.children.last().expect("last").name, "Option 39");
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("dd"),
            index: 39
        }]
    );
    selected = 39;
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    assert_eq!(
        out.find(id("dd")).expect("dd").value.as_deref(),
        Some("Option 39")
    );

    // Up from the first option wraps to the last option (39), not within the first window.
    selected = 0;
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let dd = out.find(id("dd")).expect("dd").bounds;
    h.click_at(dd.x + 20.0, dd.y + dd.h * 0.5);
    let _ = h.frame(|ui| long_dropdown_scene(selected, ui));
    h.key(Key::Up, Modifiers::NONE);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let list = out.find(id("dd").child("popup")).expect("popup list");
    assert_eq!(list.children.last().expect("last").name, "Option 39");
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("dd"),
            index: 39
        }]
    );

    // Stepping Down past the first window scrolls it: 16 downs from 0 -> option 16.
    selected = 0;
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let dd = out.find(id("dd")).expect("dd").bounds;
    h.click_at(dd.x + 20.0, dd.y + dd.h * 0.5);
    let _ = h.frame(|ui| long_dropdown_scene(selected, ui));
    for _ in 0..16 {
        h.key(Key::Down, Modifiers::NONE);
        let _ = h.frame(|ui| long_dropdown_scene(selected, ui));
    }
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let list = out.find(id("dd").child("popup")).expect("popup list");
    assert_eq!(list.children.len(), visible, "window size stays constant");
    assert_eq!(list.children.last().expect("last").name, "Option 16");
    assert!(
        list.children.first().expect("first").name != "Option 00",
        "window scrolled"
    );
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("dd"),
            index: 16
        }]
    );

    // Home returns to option 0; PageDown moves by one window.
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let dd = out.find(id("dd")).expect("dd").bounds;
    h.click_at(dd.x + 20.0, dd.y + dd.h * 0.5);
    let _ = h.frame(|ui| long_dropdown_scene(selected, ui));
    h.key(Key::End, Modifiers::NONE);
    let _ = h.frame(|ui| long_dropdown_scene(selected, ui));
    h.key(Key::Home, Modifiers::NONE);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let list = out.find(id("dd").child("popup")).expect("popup list");
    assert_eq!(list.children[0].name, "Option 00");
    h.key(Key::PageDown, Modifiers::NONE);
    let _ = h.frame(|ui| long_dropdown_scene(selected, ui));
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("dd"),
            index: visible
        }]
    );

    // Clicking an option after the window scrolled selects its real index.
    selected = 0;
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let dd = out.find(id("dd")).expect("dd").bounds;
    h.click_at(dd.x + 20.0, dd.y + dd.h * 0.5);
    let _ = h.frame(|ui| long_dropdown_scene(selected, ui));
    h.key(Key::End, Modifiers::NONE);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    let list = out.find(id("dd").child("popup")).expect("popup list");
    let last = list.children.last().expect("last").bounds;
    h.click_at(last.x + 10.0, last.y + last.h * 0.5);
    let out = h.frame(|ui| long_dropdown_scene(selected, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("dd"),
            index: 39
        }]
    );
}

// ----- popups inside modal dialogs ------------------------------------------------------

fn modal_controls_scene(open: bool, selected: usize, ui: &mut UiFrame<'_>) {
    ui.panel_fill(id("bg"), |ui| {
        ui.button(id("bg.button"), "Background");
    });
    if open {
        ui.modal(id("dialog"), "Alert", |ui| {
            ui.dropdown_with(
                id("dlg.dir"),
                &["Crosses above", "Crosses below", "Either direction"],
                selected,
                DropdownOptions::new().width(180.0),
            );
            ui.menu_button(id("dlg.menu"), "Options", |ui| {
                ui.menu_item(id("dlg.menu.copy"), "Copy alert", None);
                ui.menu_item(id("dlg.menu.delete"), "Delete alert", None);
            });
            ui.text_input(id("dlg.price"), "Price");
            ui.primary_button(id("dlg.ok"), "Save");
        });
    }
}

#[test]
fn dropdown_and_menu_inside_modal_open_select_and_paint_above_dialog() {
    let mut h = Harness::new(720.0, 560.0);
    let mut open = false;
    let mut selected = 0usize;
    let _ = h.frame(|ui| modal_controls_scene(open, selected, ui));
    open = true;
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(out.active_modal, Some(id("dialog")));
    assert_eq!(out.focused, Some(id("dlg.dir")));
    let _ = &out;

    // Open the dropdown inside the dialog with a click.
    let dd = out.find(id("dlg.dir")).expect("dropdown").bounds;
    h.click_at(dd.x + 20.0, dd.y + dd.h * 0.5);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(
        out.active_modal,
        Some(id("dialog")),
        "popup must not close the modal"
    );
    assert!(
        out.find(id("dlg.dir"))
            .expect("dropdown")
            .state
            .contains(StateFlags::EXPANDED)
    );
    let list = out.find(id("dlg.dir").child("popup")).expect("popup list");
    assert_eq!(list.role, Role::List);
    assert_eq!(list.children.len(), 3);
    // Semantics order: the dialog is published, then the popup list (above the dialog).
    let root = out.semantics_root().expect("root");
    let dialog_pos = root
        .children
        .iter()
        .position(|c| c.role == Role::Dialog)
        .expect("dialog node");
    let popup_pos = root
        .children
        .iter()
        .position(|c| c.role == Role::List)
        .expect("popup node");
    assert!(
        popup_pos > dialog_pos,
        "popup semantics must come after the dialog"
    );
    // Base layer stays hidden.
    assert!(out.find(id("bg.button")).is_none());

    // Click the second option: selection is emitted and focus stays in the dialog.
    let second = list.children[1].bounds;
    h.click_at(second.x + 10.0, second.y + second.h * 0.5);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("dlg.dir"),
            index: 1
        }],
        "clicking a modal popup option must not close the modal"
    );
    assert_eq!(out.active_modal, Some(id("dialog")));
    assert_eq!(out.focused, Some(id("dlg.dir")));
    selected = 1;
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(
        out.find(id("dlg.dir")).expect("dd").value.as_deref(),
        Some("Crosses below")
    );
    assert_eq!(out.active_modal, Some(id("dialog")));

    // Keyboard: Enter opens the popup, Down moves, Enter selects.
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert!(out.find(id("dlg.dir").child("popup")).is_some());
    h.key(Key::Down, Modifiers::NONE);
    let _ = h.frame(|ui| modal_controls_scene(open, selected, ui));
    h.key(Key::Enter, Modifiers::NONE);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(
        out.actions,
        vec![UiAction::DropdownSelected {
            id: id("dlg.dir"),
            index: 2
        }]
    );
    selected = 2;
    let _ = h.frame(|ui| modal_controls_scene(open, selected, ui));

    // Escape closes the popup first (MenuClosed), not the dialog; a second Escape closes the dialog.
    h.key(Key::Enter, Modifiers::NONE);
    let _ = h.frame(|ui| modal_controls_scene(open, selected, ui));
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(out.actions, vec![UiAction::MenuClosed(id("dlg.dir"))]);
    assert_eq!(out.active_modal, Some(id("dialog")));
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(out.actions, vec![UiAction::ModalClosed(id("dialog"))]);
    assert_eq!(out.active_modal, None);
    h.ui.close_popup();
    let _ = h.frame(|ui| modal_controls_scene(false, selected, ui));

    // Menu button inside the dialog: open, click an item, dialog stays open with focus on the
    // menu button.
    open = true;
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    let menu = out.find(id("dlg.menu")).expect("menu button").bounds;
    h.click_at(menu.x + 20.0, menu.y + menu.h * 0.5);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    let popup = out.find(id("dlg.menu").child("popup")).expect("menu popup");
    assert_eq!(popup.role, Role::Menu);
    assert_eq!(out.active_modal, Some(id("dialog")));
    let item = popup.children[1].bounds;
    h.click_at(item.x + 10.0, item.y + item.h * 0.5);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(out.actions, vec![UiAction::Clicked(id("dlg.menu.delete"))]);
    assert_eq!(out.active_modal, Some(id("dialog")));
    assert_eq!(out.focused, Some(id("dlg.menu")));

    // Clicking inside the dialog but outside the popup closes the popup only.
    h.key(Key::Space, Modifiers::NONE);
    let _ = h.frame(|ui| modal_controls_scene(open, selected, ui));
    let dialog = out.find(id("dialog")).expect("dialog").bounds;
    h.click_at(dialog.x + 6.0, dialog.y + dialog.h - 4.0);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(out.actions, vec![UiAction::MenuClosed(id("dlg.menu"))]);
    assert_eq!(out.active_modal, Some(id("dialog")));

    // Closing the dialog while its dropdown popup is open closes the popup silently with it.
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    let dd = out.find(id("dlg.dir")).expect("dd").bounds;
    h.click_at(dd.x + 20.0, dd.y + dd.h * 0.5);
    let _ = h.frame(|ui| modal_controls_scene(open, selected, ui));
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(out.actions, vec![UiAction::MenuClosed(id("dlg.dir"))]);
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert_eq!(out.actions, vec![UiAction::ModalClosed(id("dialog"))]);
    open = false;
    let out = h.frame(|ui| modal_controls_scene(open, selected, ui));
    assert!(
        out.find(id("bg.button")).is_some(),
        "base semantics return after the modal"
    );
}

// ----- semantics inertness / nested modal restore --------------------------------------

#[test]
fn semantics_inert_under_palette_and_nested_modals_restore_outer_focus() {
    fn base_scene(ui: &mut UiFrame<'_>) {
        ui.panel(id("p"), |ui| {
            ui.button(id("base.one"), "One");
            ui.button(id("base.two"), "Two");
        });
    }
    let mut h = Harness::new(640.0, 420.0);
    h.ui.register_command(CommandSpec::new("save", "Save snapshot"));
    let _ = h.frame(base_scene);
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(base_scene);
    assert!(out.find(id("base.one")).is_some());

    // Palette open: base controls are hidden from semantics; closing restores them and focus.
    h.key(Key::Char('k'), ctrl());
    let out = h.frame(base_scene);
    assert!(out.palette_open);
    assert!(out.find(id("base.one")).is_none());
    assert!(out.find(id("base.two")).is_none());
    assert!(out.find(id("ui.palette")).is_some());
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(base_scene);
    assert!(out.find(id("base.one")).is_some());
    assert_eq!(out.focused, Some(id("base.one")));

    // Nested modals: closing the inner dialog restores focus to the control in the outer dialog.
    fn nested_scene(outer: bool, inner: bool, ui: &mut UiFrame<'_>) {
        ui.panel(id("p"), |ui| {
            ui.button(id("base.one"), "One");
        });
        if outer {
            ui.modal(id("outer"), "Outer", |ui| {
                ui.button(id("outer.open"), "Open inner");
                ui.button(id("outer.other"), "Other");
            });
        }
        if inner {
            ui.modal(id("inner"), "Inner", |ui| {
                ui.button(id("inner.ok"), "Inner OK");
            });
        }
    }
    let _ = h.frame(|ui| nested_scene(false, false, ui));
    h.key(Key::Tab, Modifiers::NONE);
    let _ = h.frame(|ui| nested_scene(false, false, ui));
    let _ = h.frame(|ui| nested_scene(true, false, ui));
    let out = h.frame(|ui| nested_scene(true, false, ui));
    assert_eq!(out.focused, Some(id("outer.open")));
    let _ = h.frame(|ui| nested_scene(true, true, ui));
    let out = h.frame(|ui| nested_scene(true, true, ui));
    assert_eq!(out.focused, Some(id("inner.ok")));
    assert_eq!(out.active_modal, Some(id("inner")));
    // Inner dialog: only the inner dialog (and toasts) is in semantics; base and outer hidden.
    assert!(out.find(id("outer.open")).is_none());
    assert!(out.find(id("base.one")).is_none());
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| nested_scene(true, true, ui));
    assert!(out.actions.contains(&UiAction::ModalClosed(id("inner"))));
    assert_eq!(out.active_modal, Some(id("outer")));
    let out = h.frame(|ui| nested_scene(true, false, ui));
    assert_eq!(
        out.focused,
        Some(id("outer.open")),
        "focus returns into the outer modal"
    );
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(|ui| nested_scene(true, false, ui));
    assert!(out.actions.contains(&UiAction::ModalClosed(id("outer"))));
    let out = h.frame(|ui| nested_scene(false, false, ui));
    assert_eq!(out.focused, Some(id("base.one")));
}

// ----- routing edge cases ---------------------------------------------------------------

#[test]
fn tooltip_reappears_after_escape_without_pointer_movement() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.toolbar(id("bar"), |ui| {
            ui.tooltip("Settings", |ui| {
                ui.icon_button(id("gear"), ochart_ui::BuiltinIcon::Gear, "Settings");
            });
        });
    }
    let mut h = Harness::new(480.0, 240.0);
    h.time_ms = 0;
    let _ = h.frame(scene);
    h.key(Key::Tab, Modifiers::NONE);
    h.time_ms = 100;
    let _ = h.frame(scene);
    h.time_ms = 520;
    let out = h.frame(scene);
    let mut tips = Vec::new();
    out.semantics_root()
        .expect("root")
        .find_all(Role::ToolTip, &mut tips);
    assert_eq!(tips.len(), 1, "tooltip after keyboard focus dwell");
    // Escape hides it and restarts the dwell; it reappears after 400 ms without any mouse move.
    h.key(Key::Escape, Modifiers::NONE);
    let out = h.frame(scene);
    let mut tips = Vec::new();
    out.semantics_root()
        .expect("root")
        .find_all(Role::ToolTip, &mut tips);
    assert!(tips.is_empty());
    h.time_ms = 700;
    let out = h.frame(scene);
    let mut tips = Vec::new();
    out.semantics_root()
        .expect("root")
        .find_all(Role::ToolTip, &mut tips);
    assert!(tips.is_empty(), "dwell restarted after Escape");
    h.time_ms = 1130;
    let out = h.frame(scene);
    let mut tips = Vec::new();
    out.semantics_root()
        .expect("root")
        .find_all(Role::ToolTip, &mut tips);
    assert_eq!(
        tips.len(),
        1,
        "tooltip reappears after focus dwell without mouse movement"
    );
}

#[test]
fn batched_slider_and_splitter_keys_accumulate() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.column(id("col"), |ui| {
            ui.slider_with(
                id("s"),
                20.0,
                0.0,
                100.0,
                5.0,
                SliderOptions::new().label("Level").width(120.0),
            );
            ui.split_h(
                id("split"),
                200.0,
                120.0,
                320.0,
                |ui| {
                    ui.panel_fill(id("left"), |ui| {
                        ui.label("Left");
                    });
                },
                |ui| {
                    ui.panel_fill(id("right"), |ui| {
                        ui.label("Right");
                    });
                },
            );
        });
    }
    let mut h = Harness::new(700.0, 420.0);
    let out = h.frame(scene);
    // Tab focuses the slider; send two Right keys in the same frame: both must accumulate.
    let _ = out;
    let _ = h.frame(scene);
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(scene);
    assert_eq!(out.focused, Some(id("s")));
    h.key_down(Key::Right, Modifiers::NONE);
    h.key_down(Key::Right, Modifiers::NONE);
    let out = h.frame(scene);
    assert_eq!(
        out.actions,
        vec![
            UiAction::SliderChanged {
                id: id("s"),
                value: 25.0
            },
            UiAction::SliderChanged {
                id: id("s"),
                value: 30.0
            }
        ]
    );
    assert!((h.ui.slider_value(id("s")).expect("value") - 30.0).abs() < 1e-4);

    // Tab moves focus to the splitter handle; two Right keys in one frame accumulate.
    let _ = h.frame(scene);
    h.key(Key::Tab, Modifiers::NONE);
    let out = h.frame(scene);
    assert_eq!(out.focused, Some(id("split")));
    h.key_down(Key::Right, Modifiers::NONE);
    h.key_down(Key::Right, Modifiers::NONE);
    let out = h.frame(scene);
    assert_eq!(
        out.actions,
        vec![
            UiAction::SplitterChanged {
                id: id("split"),
                value: 208.0
            },
            UiAction::SplitterChanged {
                id: id("split"),
                value: 216.0
            }
        ]
    );
    assert_eq!(h.ui.splitter_size(id("split")), Some(216.0));
}

#[test]
fn numeric_caret_hit_test_accounts_for_horizontal_scroll() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel(id("p"), |ui| {
            ui.numeric_input_with(
                id("num"),
                0.0,
                NumericInputOptions::new()
                    .range(0.0, 999_999_999.0)
                    .decimals(0)
                    .width(118.0),
            );
        });
    }
    let mut h = Harness::new(360.0, 160.0);
    let out = h.frame(scene);
    let num = out.find(id("num")).expect("num").bounds;
    let text_y = num.y + num.h * 0.5;
    h.click_at(num.x + 20.0, text_y);
    let _ = h.frame(scene);
    h.key(Key::Char('a'), ctrl());
    let _ = h.frame(scene);
    h.text("123456789");
    let _ = h.frame(scene);
    assert_eq!(h.ui.text_value(id("num")), Some("123456789"));
    // The long value scrolled horizontally so the caret stays visible. Click at the far left
    // of the text area: the hit test must add scroll_x, so the caret lands mid-text (not at 0).
    h.click_at(num.x + 9.0, text_y);
    let _ = h.frame(scene);
    h.text("0");
    let _ = h.frame(scene);
    let text = h.ui.text_value(id("num")).unwrap_or("").to_owned();
    assert!(text.contains('0'), "typed char must be inserted: {text:?}");
    assert!(
        !text.starts_with('0') && !text.ends_with('0'),
        "caret must land mid-text after horizontal scroll, got {text:?}"
    );
    assert_eq!(text.chars().count(), 10);
}

#[test]
fn losing_focus_releases_scrollbar_thumb_capture() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel_fill(id("p"), |ui| {
            ui.scroll_area(id("scroll"), |ui| {
                for i in 0..30 {
                    ui.button(id(&format!("row{i}")), &format!("Row {i}"));
                }
            });
        });
    }
    let mut h = Harness::new(400.0, 240.0);
    let out = h.frame(scene);
    let area = out.find(id("scroll")).expect("scroll").bounds;
    h.ui.set_scroll_offset(id("scroll"), 60.0);
    let _ = h.frame(scene);
    let content_h = h.ui.scroll_offset(id("scroll")).expect("offset");
    let _ = content_h;
    // Locate the scrollbar thumb: compute it from the same geometry the toolkit uses.
    let track_top = area.y + 2.0;
    let track_h = area.h - 4.0;
    // Total content height: 30 buttons (28) + 29 gaps (8) + 8 gutter = 1080.
    let total = 30.0 * 28.0 + 29.0 * 8.0 + 8.0;
    let max_scroll = (total - area.h).max(0.0);
    let thumb_h = ((area.h / total) * track_h)
        .max(32.0_f32.min(track_h))
        .min(track_h);
    let thumb_top = track_top + (60.0 / max_scroll) * (track_h - thumb_h);
    let x = area.right() - 5.0;
    let y = thumb_top + thumb_h * 0.5;
    h.mouse_move(x, y);
    h.mouse_down(x, y);
    let _ = h.frame(scene);
    // Focus loss cancels the drag: a later MouseMove must not move the scroll offset.
    h.events.push(InputEvent::Focused(false));
    let _ = h.frame(scene);
    h.mouse_move(x, y + 80.0);
    let out = h.frame(scene);
    assert_eq!(h.ui.scroll_offset(id("scroll")), Some(60.0));
    assert!(
        !out.actions
            .iter()
            .any(|a| matches!(a, UiAction::Scroll { .. }))
    );
    h.mouse_up(x, y + 80.0);
    let _ = h.frame(scene);
    assert_eq!(h.ui.scroll_offset(id("scroll")), Some(60.0));
}

#[test]
fn toast_pause_preserves_remaining_time_reuse_and_press_release_action() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.panel_fill(id("p"), |ui| {
            ui.label("Body");
        });
        ui.toast(
            id("t.info"),
            ToastOptions::info("Hello", "World").action(id("t.action"), "Undo"),
        );
    }
    let mut h = Harness::new(480.0, 300.0);
    h.time_ms = 0;
    let out = h.frame(scene);
    let toast = out.find(id("t.info")).expect("toast").bounds;
    let cx = toast.x + 40.0;
    let cy = toast.y + 20.0;

    // Hover from t=0 while frames advance to t=4000: dwell pauses, remaining time stays 5000.
    h.mouse_move(cx, cy);
    h.time_ms = 0;
    let _ = h.frame(scene);
    h.time_ms = 1000;
    let _ = h.frame(scene);
    h.time_ms = 4000;
    let out = h.frame(scene);
    assert!(out.find(id("t.info")).is_some());

    // The toast has an action, so its dwell is 8000 ms. Active time before hover = 4000 ms
    // (advanced while hovered); leaving at t=4100 resumes with 4000 ms remaining, so it expires
    // at t=12000. A restarted timer would keep it alive until t=12100+.
    h.mouse_move(5.0, 5.0);
    h.time_ms = 4100;
    let _ = h.frame(scene);
    h.time_ms = 11_500;
    let out = h.frame(scene);
    assert!(
        out.find(id("t.info")).is_some(),
        "paused dwell resumes with remaining time"
    );
    h.time_ms = 12_050;
    let out = h.frame(scene);
    assert!(
        out.find(id("t.info")).is_none(),
        "toast must expire after its paused remaining dwell, not a restarted full dwell"
    );
    assert!(
        out.actions
            .contains(&UiAction::ToastDismissed(id("t.info")))
    );

    // Reusing the same toast id after it was gone (one frame without building it) shows it again.
    h.time_ms = 20_000;
    let _ = h.frame(|ui| {
        ui.panel_fill(id("p"), |ui| {
            ui.label("Body");
        });
    });
    h.time_ms = 21_000;
    let out = h.frame(scene);
    let toast = out
        .find(id("t.info"))
        .expect("reused toast id must show again")
        .bounds;
    assert!(out.actions.is_empty());

    // Action press-drag-off cancels; press and release inside emits ToastAction.
    let label_w = "Undo".len() as f32 * 12.0;
    let action_x = toast.right() - 12.0 - 8.0 - label_w + 4.0;
    let action_y = toast.y + 20.0;
    h.mouse_move(action_x, action_y);
    h.mouse_down(action_x, action_y);
    let _ = h.frame(scene);
    h.mouse_move(action_x - 120.0, action_y + 40.0);
    let _ = h.frame(scene);
    h.mouse_up(action_x - 120.0, action_y + 40.0);
    let out = h.frame(scene);
    assert!(
        !out.actions
            .iter()
            .any(|a| matches!(a, UiAction::ToastAction { .. })),
        "dragging off the action button cancels the click: {:?}",
        out.actions
    );
    // Now press and release inside the action button.
    let _ = toast;
    let out = h.frame(scene);
    let toast = out.find(id("t.info")).expect("toast still present").bounds;
    let action_x = toast.right() - 12.0 - 8.0 - label_w + 4.0;
    h.click_at(action_x, action_y);
    let out = h.frame(scene);
    assert_eq!(
        out.actions,
        vec![UiAction::ToastAction {
            toast: id("t.info"),
            action: id("t.action")
        }]
    );
}

#[test]
fn virtual_list_labels_use_list_scoped_auto_ids() {
    // Two virtual lists with unlabelled widgets must not share automatic ids. The tooltip
    // wrappers in the rows derive their automatic ids from the row scope (list id + row index);
    // a shared scope would make the second list's tooltip state collide with the first.
    fn scene(ui: &mut UiFrame<'_>) {
        let rows = |list: &'static str, ui: &mut UiFrame<'_>| {
            let cfg = VirtualListConfig::new(28.0, 3).height(84.0);
            ui.virtual_list(id(list), cfg, |ui, index| {
                ui.icon_button(
                    id(&format!("{list}.btn{index}")),
                    ochart_ui::BuiltinIcon::Gear,
                    "Gear",
                );
                ui.spacer();
                ui.label("Label");
            });
        };
        ui.panel(id("p"), |ui| {
            rows("list.a", ui);
            rows("list.b", ui);
        });
    }
    let mut h = Harness::new(420.0, 320.0);
    let _ = h.frame(scene);
    let out = h.frame(scene);
    let a = out.find(id("list.a")).expect("list a");
    let b = out.find(id("list.b")).expect("list b");
    let names = |list: &ochart_ui::SemanticsNode| -> Vec<String> {
        list.children.iter().map(|c| c.name.clone()).collect()
    };
    assert_eq!(names(a).len(), 3);
    assert_eq!(names(b).len(), 3);
    assert_ne!(a.id, b.id);
}

#[test]
fn page_layout_pins_footer_and_body_fills_between() {
    fn scene(ui: &mut UiFrame<'_>) {
        ui.page(
            id("app"),
            0.0,
            |ui| {
                ui.toolbar(id("top"), |ui| {
                    ui.label("Top");
                });
            },
            |ui| {
                ui.panel_fill(id("body"), |ui| {
                    ui.label("Body");
                    ui.button(id("body.btn"), "Action");
                });
            },
            |ui| {
                ui.status_bar(id("bottom"), |ui| {
                    ui.label("Bottom");
                });
            },
        );
    }
    let mut h = Harness::new(600.0, 360.0);
    let out = h.frame(scene);
    let top = out.find(id("top")).expect("top").bounds;
    let body = out.find(id("body")).expect("body").bounds;
    let bottom = out.find(id("bottom")).expect("bottom").bounds;
    assert_eq!((top.x, top.y, top.w, top.h), (0.0, 0.0, 600.0, 40.0));
    assert_eq!(
        (body.y, body.h),
        (40.0, 296.0),
        "body fills the space between header and footer"
    );
    assert_eq!(
        (bottom.y, bottom.h),
        (336.0, 24.0),
        "status bar pinned to the bottom"
    );
    assert_eq!(bottom.y + bottom.h, 360.0);
    let button = out.find(id("body.btn")).expect("body button").bounds;
    assert!(button.y > body.y && button.y + button.h < bottom.y);
    let _ = h.render_validated(&out);
}

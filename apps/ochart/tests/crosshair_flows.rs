//! Bar-centre crosshair flows: slot snapping (existing and extrapolated empty slots), axis
//! price/time tags, Ctrl OHLC snap with immediate release, and latest-bar readout reset on
//! leaving the chart, the window mouse leave event and focus loss.

mod common;

use common::{TestApp, TestRoot};
use ochart::ids;
use ochart_core::format::{decimals_for_range, format_price};
use ochart_engine::{Chart, snap_pixel};
use ochart_platform::{InputEvent, Modifiers};
use ochart_render::DisplayItem;
use ochart_ui::SemanticsNode;

const BARS: usize = 160;

fn ctrl() -> Modifiers {
    Modifiers::NONE.with_ctrl()
}

fn semantics_names(node: &SemanticsNode, out: &mut Vec<String>) {
    if !node.name.is_empty() {
        out.push(node.name.clone());
    }
    for child in &node.children {
        semantics_names(child, out);
    }
}

fn status_strip_text(t: &mut TestApp) -> String {
    let node = t.ensure_node(ids::status_bar());
    let mut names = Vec::new();
    semantics_names(&node, &mut names);
    names.join("\n")
}

fn pane_decimals_series(chart: &Chart) -> u32 {
    let bars = &chart.panes[0].series.bars;
    let start = bars.len().saturating_sub(120);
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for bar in &bars[start..] {
        low = low.min(bar.low());
        high = high.max(bar.high());
    }
    if low.is_finite() && high.is_finite() {
        decimals_for_range(low, high)
    } else {
        2
    }
}

fn expected_ohlc(open: f64, high: f64, low: f64, close: f64, decimals: u32) -> String {
    let delta = close - open;
    let factor = 10f64.powi(decimals as i32);
    let rounded = (delta * factor).round() / factor;
    let signed = if rounded >= 0.0 {
        format!("+{}", format_price(rounded, decimals))
    } else {
        format_price(rounded, decimals)
    };
    if open != 0.0 && open.is_finite() && delta.is_finite() {
        let value = delta / open * 100.0;
        let value = if value.abs() < 0.005 { 0.0 } else { value };
        let percent = if value >= 0.0 {
            format!("+{value:.2}%")
        } else {
            format!("{value:.2}%")
        };
        format!(
            "O {} H {} L {} C {} {} ({})",
            format_price(open, decimals),
            format_price(high, decimals),
            format_price(low, decimals),
            format_price(close, decimals),
            signed,
            percent
        )
    } else {
        format!(
            "O {} H {} L {} C {} {}",
            format_price(open, decimals),
            format_price(high, decimals),
            format_price(low, decimals),
            format_price(close, decimals),
            signed
        )
    }
}

fn bar_ohlc(bar: ochart_engine::BarData, decimals: u32) -> String {
    expected_ohlc(bar.open, bar.high, bar.low, bar.close, decimals)
}

/// OHLC prefix shared by the pane-header readout and the bottom status readout (the header
/// shows the percent while the status strip adds the absolute signed change in parentheses).
fn bar_ohlc_prefix(bar: ochart_engine::BarData, decimals: u32) -> String {
    format!(
        "O {} H {} L {} C {}",
        format_price(bar.open, decimals),
        format_price(bar.high, decimals),
        format_price(bar.low, decimals),
        format_price(bar.close, decimals)
    )
}

fn display_texts(t: &TestApp) -> Vec<String> {
    t.output()
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn crosshair_vertical_xs(t: &TestApp) -> Vec<f32> {
    let crosshair = t.app.pane_chart(0).unwrap().theme.crosshair;
    t.output()
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::Line {
                from, to, color, ..
            } if *color == crosshair
                && (from.x - to.x).abs() < 0.01
                && (to.y - from.y).abs() > 0.5 =>
            {
                Some(from.x)
            }
            _ => None,
        })
        .collect()
}

fn half_pixel(value: f32) -> f32 {
    value.floor() + 0.5
}

#[test]
fn crosshair_slot_snap_axis_tags_and_readout_over_existing_and_empty_slots() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.mouse_move(4.0, 4.0);
    t.frame();
    let (plot, tf, total, decimals, mid, latest_expected, mid_expected) = {
        let chart = t.app.pane_chart(0).unwrap();
        let plot = chart.layout().plots[0].main_plot;
        let tf = chart.transform(0).expect("transform");
        let total = chart.panes[0].series.total_slots();
        let decimals = pane_decimals_series(chart);
        let (first, last_visible) = chart.panes[0]
            .time_scale
            .data_range(plot.w, total)
            .expect("visible range");
        let mid = (first + last_visible) / 2;
        let mid_bar = chart.panes[0].series.sample_at(mid).expect("hovered bar");
        let latest = chart.panes[0].series.last_sample().expect("latest bar");
        (
            plot,
            tf,
            total,
            decimals,
            mid,
            bar_ohlc(latest, decimals),
            bar_ohlc(mid_bar, decimals),
        )
    };
    assert_ne!(mid_expected, latest_expected);
    let mid_bar = t.app.pane_chart(0).unwrap().panes[0]
        .series
        .sample_at(mid)
        .expect("mid bar");
    let mid_x = tf.index_to_x(mid as f32);
    let mid_pixel_x = mid_x + 1.5;
    let mid_pixel_y = tf.price_to_y(mid_bar.close) + 2.0;

    // Hover an existing bar off its slot centre: the vertical line and time tag sit on the bar
    // centre, the axis tags carry the cursor price/time, and the header + status readouts show
    // the hovered bar.
    t.mouse_move(mid_pixel_x, mid_pixel_y);
    t.frame();
    t.frame();
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair over bar");
    assert_eq!(info.bar_index, Some(mid));
    assert_eq!(info.time, Some(mid_bar.time));
    assert_eq!(info.bar, Some(mid_bar));
    assert!(!info.snapped_to_ohlc);
    let texts = display_texts(&t);
    assert!(
        texts.iter().any(|text| {
            *text
                == t.app
                    .pane_chart(0)
                    .unwrap()
                    .resolved_timezone()
                    .format(mid_bar.time, "%Y-%m-%d %H:%M")
        }),
        "time label for hovered slot missing: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| *text == format!("+{}", format_price(info.price, decimals))),
        "price label missing: {texts:?}"
    );
    let expected_mid_line = half_pixel(mid_x);
    let xs = crosshair_vertical_xs(&t);
    assert!(!xs.is_empty());
    assert!(
        xs.iter().all(|x| (*x - expected_mid_line).abs() < 1e-4),
        "vertical line must sit on the bar centre {expected_mid_line}: {xs:?}"
    );
    assert!(
        status_strip_text(&mut t).contains(&mid_expected),
        "status OHLC must follow the hovered bar"
    );
    let latest_bar = t.app.pane_chart(0).unwrap().panes[0]
        .series
        .last_sample()
        .expect("latest bar");
    let mid_prefix = bar_ohlc_prefix(mid_bar, decimals);
    let latest_prefix = bar_ohlc_prefix(latest_bar, decimals);
    let semantics = t.semantics_text();
    assert!(
        semantics.matches(&mid_prefix).count() >= 2,
        "header and status readouts must both show the hovered bar: {semantics}"
    );
    assert!(
        !semantics.contains(&latest_prefix),
        "header and status readouts must not show the latest bar while hovering an earlier bar"
    );
    assert!(
        !status_strip_text(&mut t).contains(&latest_expected),
        "status must not show the latest bar while hovering an earlier bar"
    );

    // Empty extrapolated slot to the right of the last candle: vertical line on the empty slot
    // centre, extrapolated slot time label, free price, and the header/status readouts return to
    // the latest bar.
    let empty_slot = total + 2;
    let empty_x = tf.index_to_x(empty_slot as f32);
    assert!(
        plot.contains(empty_x, plot.y + plot.h * 0.45),
        "empty slot centre {empty_x} must be inside {plot:?}"
    );
    let empty_time = tf.index_to_time(empty_slot as f32);
    t.mouse_move(empty_x + 1.0, plot.y + plot.h * 0.45);
    t.frame();
    t.frame();
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair over empty slot");
    assert_eq!(info.bar_index, Some(empty_slot));
    assert!(info.bar.is_none());
    assert_eq!(info.time, Some(empty_time));
    assert!(!info.snapped_to_ohlc);
    let free_price = tf.y_to_price(plot.y + plot.h * 0.45);
    assert!((info.price - free_price).abs() < 1e-6);
    let texts = display_texts(&t);
    assert!(
        texts.iter().any(|text| {
            *text
                == t.app
                    .pane_chart(0)
                    .unwrap()
                    .resolved_timezone()
                    .format(empty_time, "%Y-%m-%d %H:%M")
        }),
        "extrapolated slot time label missing: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| *text == format!("+{}", format_price(free_price, decimals))),
        "free price label missing: {texts:?}"
    );
    let expected_empty_line = half_pixel(empty_x);
    let xs = crosshair_vertical_xs(&t);
    assert!(
        xs.iter().all(|x| (*x - expected_empty_line).abs() < 1e-4),
        "vertical line must sit on the empty slot centre {expected_empty_line}: {xs:?}"
    );
    let status = status_strip_text(&mut t);
    assert!(
        status.contains(&latest_expected),
        "status OHLC must return to the latest bar over an empty slot: {status}"
    );
    assert!(
        !status.contains(&mid_expected),
        "status OHLC must not keep the previously hovered bar: {status}"
    );
    let semantics = t.semantics_text();
    assert!(
        semantics.matches(&latest_prefix).count() >= 2,
        "header and status readouts must show the latest bar over an empty slot: {semantics}"
    );
    assert!(
        !semantics.contains(&mid_prefix),
        "header and status readouts must not keep the previously hovered bar: {semantics}"
    );
}

#[test]
fn crosshair_left_of_data_clamps_to_slot_zero_centre() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, 25);
    let (plot, tf, decimals, bar0) = {
        let chart = t.app.pane_chart(0).unwrap();
        let plot = chart.layout().plots[0].main_plot;
        let tf = chart.transform(0).expect("transform");
        let decimals = pane_decimals_series(chart);
        let bar0 = chart.panes[0].series.sample_at(0).expect("bar 0");
        (plot, tf, decimals, bar0)
    };
    let slot0_x = tf.index_to_x(0.0);
    assert!(
        plot.contains(slot0_x, plot.y + plot.h * 0.5),
        "slot 0 centre {slot0_x} must be inside {plot:?}"
    );
    let left_x = plot.x + 2.0;
    let y = plot.y + plot.h * 0.45;
    assert!(
        tf.x_to_index(left_x).round() < 0.0,
        "cursor must map left of slot 0"
    );
    t.mouse_move(left_x, y);
    t.frame();
    t.frame();
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair left of data");
    assert_eq!(info.bar_index, Some(0));
    assert_eq!(info.time, Some(bar0.time));
    assert_eq!(info.bar, Some(bar0));
    assert!(!info.snapped_to_ohlc);
    assert!((info.price - tf.y_to_price(y)).abs() < 1e-6);
    let expected_line = half_pixel(slot0_x);
    let xs = crosshair_vertical_xs(&t);
    assert!(
        xs.iter().all(|x| (*x - expected_line).abs() < 1e-4),
        "left clamp must sit on slot 0 centre {expected_line}: {xs:?}"
    );
    let texts = display_texts(&t);
    assert!(
        texts.iter().any(|text| {
            *text
                == t.app
                    .pane_chart(0)
                    .unwrap()
                    .resolved_timezone()
                    .format(bar0.time, "%Y-%m-%d %H:%M")
        }),
        "time label for slot 0 missing: {texts:?}"
    );
    assert!(
        status_strip_text(&mut t).contains(&bar_ohlc(bar0, decimals)),
        "status must show bar 0 within its slot"
    );

    // Ctrl over the far-left strip: the raw cursor maps left of slot 0 (no candle under it), so
    // the price stays free even though the vertical line clamps to slot 0.
    t.modifiers_changed(ctrl());
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("crosshair left with Ctrl");
    assert_eq!(info.bar_index, Some(0));
    assert!(!info.snapped_to_ohlc);
    assert!((info.price - tf.y_to_price(y)).abs() < 1e-6);
    t.modifiers_changed(Modifiers::NONE);
}

#[test]
fn crosshair_ctrl_snap_price_tag_and_immediate_release_without_mouse_move() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    let (plot, tf, total, decimals, slot) = {
        let chart = t.app.pane_chart(0).unwrap();
        let plot = chart.layout().plots[0].main_plot;
        let tf = chart.transform(0).expect("transform");
        let total = chart.panes[0].series.total_slots();
        (plot, tf, total, pane_decimals_series(chart), total - 25)
    };
    let bar = t.app.pane_chart(0).unwrap().panes[0]
        .series
        .sample_at(slot)
        .expect("target bar");
    // Find a pixel inside the bar slot whose free formatted price differs visibly from the
    // snapped OHLC price.
    let mut chosen = None;
    for offset in [2.0f32, -2.0, 3.0, -3.0, 1.0, -1.0] {
        let point = (
            tf.index_to_x(slot as f32) + 1.0,
            tf.price_to_y(bar.close) + offset,
        );
        let chart = t.app.pane_chart(0).unwrap();
        let snapped = snap_pixel(
            &chart.panes[0].series,
            &tf,
            ochart_render::Point::new(point.0, point.1),
            true,
        );
        let free = snap_pixel(
            &chart.panes[0].series,
            &tf,
            ochart_render::Point::new(point.0, point.1),
            false,
        );
        if snapped.snapped_to_ohlc
            && format_price(snapped.anchor.price, decimals)
                != format_price(free.anchor.price, decimals)
        {
            chosen = Some((point, snapped.anchor.price, free.anchor.price));
            break;
        }
    }
    let ((x, y), snapped_price, free_price) = chosen.expect("a visibly snapping pixel");
    assert!(plot.contains(x, y));

    t.mouse_move(x, y);
    t.frame();
    t.frame();
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("free crosshair");
    assert!(!info.snapped_to_ohlc);
    assert!((info.price - free_price).abs() < 1e-6);
    let free_label = format!("+{}", format_price(free_price, decimals));
    let snapped_label = format_price(snapped_price, decimals);
    let texts = display_texts(&t);
    assert!(
        texts.contains(&free_label),
        "free price tag {free_label}: {texts:?}"
    );
    assert!(!texts.contains(&format_price(snapped_price, decimals)));

    // Ctrl held (modifier event only, no pointer move): price snaps to the OHLC and the price
    // tag shows the snapped price.
    t.modifiers_changed(ctrl());
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("snapped crosshair");
    assert!(info.snapped_to_ohlc);
    assert_eq!(info.price, snapped_price);
    assert_eq!(info.bar_index, Some(slot));
    let texts = display_texts(&t);
    assert!(
        texts.contains(&snapped_label),
        "snapped price tag {snapped_label}: {texts:?}"
    );
    assert!(!texts.contains(&format_price(free_price, decimals)));

    // Releasing Ctrl reverts the price and axis tag immediately at the same pixel.
    t.modifiers_changed(Modifiers::NONE);
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("released crosshair");
    assert!(!info.snapped_to_ohlc);
    assert!((info.price - free_price).abs() < 1e-6);
    let texts = display_texts(&t);
    assert!(texts.contains(&free_label));
    assert!(!texts.contains(&snapped_label));

    // Over an empty slot to the right Ctrl never snaps: no candle exists there.
    let empty_slot = total + 2;
    let empty_x = tf.index_to_x(empty_slot as f32) + 1.0;
    let empty_y = plot.y + plot.h * 0.5;
    t.modifiers_changed(ctrl());
    t.mouse_move(empty_x, empty_y);
    t.frame();
    t.frame();
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("empty slot crosshair");
    assert_eq!(info.bar_index, Some(empty_slot));
    assert!(info.bar.is_none());
    assert!(!info.snapped_to_ohlc);
    assert!((info.price - tf.y_to_price(empty_y)).abs() < 1e-6);
    t.modifiers_changed(Modifiers::NONE);
}

#[test]
fn mouse_leave_outside_move_and_focus_loss_clear_crosshair_and_restore_latest_readout() {
    let root = TestRoot::new();
    let mut t = TestApp::launch(&root, BARS);
    t.mouse_move(4.0, 4.0);
    t.frame();
    let (plot, tf, total, decimals, mid, latest_expected, mid_expected, mid_bar) = {
        let chart = t.app.pane_chart(0).unwrap();
        let plot = chart.layout().plots[0].main_plot;
        let tf = chart.transform(0).expect("transform");
        let total = chart.panes[0].series.total_slots();
        let decimals = pane_decimals_series(chart);
        let (first, last_visible) = chart.panes[0]
            .time_scale
            .data_range(plot.w, total)
            .expect("visible range");
        let mid = (first + last_visible) / 2;
        let mid_bar = chart.panes[0].series.sample_at(mid).expect("mid bar");
        let latest = chart.panes[0].series.last_sample().expect("latest bar");
        (
            plot,
            tf,
            total,
            decimals,
            mid,
            bar_ohlc(latest, decimals),
            bar_ohlc(mid_bar, decimals),
            mid_bar,
        )
    };
    let hover_x = tf.index_to_x(mid as f32);
    let hover_y = tf.price_to_y(mid_bar.close);
    let latest_bar = t.app.pane_chart(0).unwrap().panes[0]
        .series
        .last_sample()
        .expect("latest bar");
    let mid_prefix = bar_ohlc_prefix(mid_bar, decimals);
    let latest_prefix = bar_ohlc_prefix(latest_bar, decimals);
    let hover = |t: &mut TestApp| {
        t.mouse_move(hover_x, hover_y);
        t.frame();
        t.frame();
    };
    let assert_latest = |t: &mut TestApp, context: &str| {
        assert!(
            t.app.pane_chart(0).unwrap().crosshair_info().is_none(),
            "{context}: crosshair must be cleared"
        );
        let status = status_strip_text(t);
        assert!(
            status.contains(&latest_expected),
            "{context}: status must show the latest bar: {status}"
        );
        let semantics = t.semantics_text();
        assert!(
            semantics.matches(&latest_prefix).count() >= 2,
            "{context}: header and status must show the latest bar: {semantics}"
        );
        assert!(
            !semantics.contains(&mid_prefix),
            "{context}: readouts must not keep the previously hovered bar: {semantics}"
        );
        assert!(
            crosshair_vertical_xs(t).is_empty(),
            "{context}: no crosshair lines may remain"
        );
    };

    // Window mouse-leave event (WM_MOUSELEAVE -> InputEvent::MouseLeave).
    hover(&mut t);
    assert!(status_strip_text(&mut t).contains(&mid_expected));
    t.events.push(InputEvent::MouseLeave);
    t.frame();
    t.frame();
    assert_latest(&mut t, "MouseLeave");

    // Pointer moving outside the chart pane (no leave event, plain mouse move elsewhere).
    hover(&mut t);
    assert!(status_strip_text(&mut t).contains(&mid_expected));
    t.mouse_move(4.0, 4.0);
    t.frame();
    t.frame();
    assert_latest(&mut t, "MouseMove outside chart");

    // Window focus loss.
    hover(&mut t);
    assert!(status_strip_text(&mut t).contains(&mid_expected));
    t.events.push(InputEvent::Focused(false));
    t.frame();
    t.frame();
    assert_latest(&mut t, "Focused(false)");

    // Sanity: hovering an empty right-side slot also shows the latest readout (and the slot
    // centre time label).
    let empty_slot = total + 2;
    let empty_x = tf.index_to_x(empty_slot as f32) + 1.0;
    t.mouse_move(empty_x, plot.y + plot.h * 0.45);
    t.frame();
    t.frame();
    let info = t
        .app
        .pane_chart(0)
        .unwrap()
        .crosshair_info()
        .expect("empty slot crosshair");
    assert_eq!(info.bar_index, Some(empty_slot));
    assert_eq!(info.time, Some(tf.index_to_time(empty_slot as f32)));
    let status = status_strip_text(&mut t);
    assert!(status.contains(&latest_expected));
    assert!(!status.contains(&mid_expected));
    let texts = display_texts(&t);
    let expected_time_label = t
        .app
        .pane_chart(0)
        .unwrap()
        .resolved_timezone()
        .format(info.time.unwrap(), "%Y-%m-%d %H:%M");
    assert!(texts.contains(&expected_time_label), "{texts:?}");
    // Price tag is the free cursor price for an empty slot (with the free  prefix).
    let free_price = tf.y_to_price(plot.y + plot.h * 0.45);
    assert!(
        texts
            .iter()
            .any(|text| *text == format!("+{}", format_price(free_price, decimals)))
    );
}

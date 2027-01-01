//! Floating overlays rendered above the shell (toasts, chart context menu, tool flyouts and
//! the temporary Shift+click measure readout).

use super::*;
use ochart_engine::{DrawingTool, MagnetMode, PriceScaleMode, ToolCategory};
use ochart_ui::MenuItemOptions;

/// Declares the chart right-click context menu. The toolkit shows it only while
/// `Ui::open_context_menu` targets it; item enabled states follow the live context state.
pub(super) fn drawing_context_menu(ui: &mut UiFrame<'_>, data: &AppData) {
    let menu = data.context_menu;
    let pane = menu.and_then(|menu| data.panes.get(menu.pane));
    let target_drawing = menu.and_then(|menu| {
        menu.target
            .and_then(|id| pane.and_then(|pane| pane.chart.drawing(id)))
    });
    let can_delete = target_drawing.is_some();
    let locked = target_drawing.is_some_and(|drawing| drawing.locked);
    let visible = target_drawing.is_some_and(|drawing| drawing.visible);
    let has_drawings = pane.is_some_and(|pane| !pane.chart.drawings.is_empty());
    ui.context_menu(ids::chart_context_menu(), |ui| {
        ui.menu_item_with(
            ids::ctx_drawing_properties(),
            MenuItemOptions::new("Properties...")
                .shortcut("F3")
                .enabled(can_delete),
        );
        ui.menu_item_with(
            ids::ctx_toggle_lock_drawing(),
            MenuItemOptions::new(if locked {
                "Unlock drawing"
            } else {
                "Lock drawing"
            })
            .enabled(can_delete),
        );
        ui.menu_item_with(
            ids::ctx_hide_drawing(),
            MenuItemOptions::new("Hide drawing").enabled(visible),
        );
        ui.menu_separator();
        ui.menu_item_with(
            ids::ctx_delete_drawing(),
            MenuItemOptions::new("Delete drawing")
                .shortcut("Del")
                .danger()
                .enabled(can_delete),
        );
        ui.menu_separator();
        ui.menu_item_with(
            ids::ctx_remove_all_drawings(),
            MenuItemOptions::new("Remove all drawings").enabled(has_drawings),
        );
    });
}

/// Declares every category flyout from `ToolCategory::ALL`, listing every tool from
/// `DrawingTool::CATALOGUE` and the cursor modes with bound shortcut hints.
pub(super) fn category_flyouts(ui: &mut UiFrame<'_>, data: &AppData) {
    let active_tool = data.panes[data.active_index()].chart.drawing_tool;
    for category in ToolCategory::ALL {
        let label = category.label();
        ui.context_menu(ids::category_flyout_menu(category), |ui| {
            ui.menu_item_with(
                ids::category_flyout_header(category),
                MenuItemOptions::new(label).enabled(false),
            );
            ui.menu_separator();
            for tool in category.tools() {
                let spec = tool.spec();
                ui.menu_item_with(
                    ids::category_flyout_tool(category, *tool),
                    MenuItemOptions::new(spec.name)
                        .shortcut(spec.shortcut.unwrap_or(""))
                        .checked(active_tool == *tool),
                );
            }
        });
    }
}

/// Declares the Magnets, Keep drawing, Lock, Hide and Remove objects flyouts (P2-20, P2-23..25).
pub(super) fn utility_flyouts(ui: &mut UiFrame<'_>, data: &AppData) {
    let active = data.active_index();
    let chart = &data.panes[active].chart;
    let drawing_count = chart.drawings.len();
    let locked_count = chart.drawings.iter().filter(|d| d.locked).count();
    let hidden_count = chart.drawings.iter().filter(|d| !d.visible).count();
    let study_count = data.panes[active].studies.len();
    let position_count = chart
        .drawings
        .iter()
        .filter(|d| d.tool.is_position())
        .count();
    let all_locked = drawing_count > 0 && locked_count == drawing_count;
    let all_hidden = drawing_count > 0 && hidden_count == drawing_count;
    let mode = data.settings.magnet_mode;

    ui.context_menu(ids::magnets_menu(), |ui| {
        ui.menu_item_with(
            ids::magnet_mode(MagnetMode::Off),
            MenuItemOptions::new("Off (free)").checked(mode == MagnetMode::Off),
        );
        ui.menu_item_with(
            ids::magnet_mode(MagnetMode::Weak),
            MenuItemOptions::new("Weak magnet")
                .shortcut("Ctrl")
                .checked(mode == MagnetMode::Weak),
        );
        ui.menu_item_with(
            ids::magnet_mode(MagnetMode::Strong),
            MenuItemOptions::new("Strong magnet")
                .shortcut("Ctrl")
                .checked(mode == MagnetMode::Strong),
        );
        ui.menu_separator();
        ui.menu_item_with(
            ids::magnet_snap_indicators(),
            MenuItemOptions::new("Snap to indicators")
                .checked(data.settings.snap_to_indicators)
                .enabled(false),
        );
        ui.menu_item_with(
            ids::magnets_indicators_note(),
            MenuItemOptions::new("Indicator line snapping is not available in v1").enabled(false),
        );
    });

    ui.context_menu(ids::lock_menu(), |ui| {
        ui.menu_item_with(
            ids::lock_drawings(),
            MenuItemOptions::new(&format!(
                "{} drawings ({drawing_count})",
                if all_locked { "Unlock" } else { "Lock" }
            ))
            .enabled(drawing_count > 0),
        );
        ui.menu_item_with(
            ids::lock_indicators(),
            MenuItemOptions::new(&format!("Lock indicators ({study_count})")).enabled(false),
        );
        ui.menu_item_with(
            ids::lock_indicators_note(),
            MenuItemOptions::new("Indicator locking is not available in v1").enabled(false),
        );
        ui.menu_separator();
        ui.menu_item_with(
            ids::lock_all(),
            MenuItemOptions::new("Lock all").enabled(drawing_count + study_count > 0),
        );
    });

    ui.context_menu(ids::hide_menu(), |ui| {
        ui.menu_item_with(
            ids::hide_drawings_item(),
            MenuItemOptions::new(&format!(
                "{} drawings ({drawing_count})",
                if all_hidden { "Show" } else { "Hide" }
            ))
            .shortcut("Ctrl+Alt+H")
            .enabled(drawing_count > 0),
        );
        ui.menu_item_with(
            ids::hide_indicators(),
            MenuItemOptions::new(&format!(
                "{} indicators ({study_count})",
                if data.hide_indicators { "Show" } else { "Hide" }
            ))
            .enabled(study_count > 0),
        );
        ui.menu_item_with(
            ids::hide_positions_and_orders(),
            MenuItemOptions::new(&format!(
                "{} positions and orders ({position_count})",
                if data.hide_positions_and_orders {
                    "Show"
                } else {
                    "Hide"
                }
            ))
            .enabled(position_count > 0),
        );
        ui.menu_item_with(
            ids::orders_note(),
            MenuItemOptions::new("Orders are not available in v1").enabled(false),
        );
        ui.menu_separator();
        ui.menu_item_with(
            ids::hide_all(),
            MenuItemOptions::new("Hide all")
                .enabled(drawing_count + study_count + position_count > 0),
        );
        ui.menu_item_with(
            ids::sync_drawings(),
            MenuItemOptions::new("Sync drawings on all layouts").enabled(false),
        );
        ui.menu_item_with(
            ids::sync_drawings_note(),
            MenuItemOptions::new("Cross-layout drawing sync is not available in v1").enabled(false),
        );
    });

    ui.context_menu(ids::remove_menu(), |ui| {
        ui.menu_item_with(
            ids::remove_drawings(),
            MenuItemOptions::new(&format!("Remove drawings ({drawing_count})"))
                .danger()
                .enabled(drawing_count > 0),
        );
        ui.menu_item_with(
            ids::remove_indicators(),
            MenuItemOptions::new(&format!("Remove indicators ({study_count})"))
                .danger()
                .enabled(study_count > 0),
        );
        ui.menu_item_with(
            ids::remove_both(),
            MenuItemOptions::new("Remove both")
                .danger()
                .enabled(drawing_count + study_count > 0),
        );
        ui.menu_separator();
        ui.menu_item_with(
            ids::remove_locked_checkbox(),
            MenuItemOptions::new("Always remove locked drawings")
                .checked(data.settings.always_remove_locked)
                .keep_open(),
        );
    });
}

/// Temporary two-point Measure readout rendered near the second Shift+click (P2-28).
pub(super) fn temporary_measure_overlay(ui: &mut UiFrame<'_>, data: &AppData) {
    let Some(measure) = &data.temporary_measure else {
        return;
    };
    let theme = ui.theme().clone();
    let dpi = data.viewport.dpi_scale.max(0.5);
    let x = (measure.anchor_pixel.x / dpi + 12.0).clamp(80.0, 1400.0);
    let y = (measure.anchor_pixel.y / dpi + 12.0).clamp(80.0, 800.0);
    let label = format!(
        "Measure  {:+.2} ({})  {} bars  {:.1}h",
        measure.price_delta,
        crate::ui_shell::format_percent(measure.percent),
        measure.bars,
        measure.duration_ms as f64 / 3_600_000.0
    );
    ui.floating_row(
        ids::temporary_measure_overlay(),
        FrameStyle::new()
            .fill(theme.surfaces.panel)
            .border(theme.strokes.hairline, theme.borders.strong)
            .radius(theme.radii.sm)
            .padding(Insets::symmetric(6.0, 8.0))
            .gap(4.0),
        x,
        y,
        280.0,
        30.0,
        |ui| {
            ui.label_strong(&label);
        },
    );
}

/// Declares the price-axis right-click context menu (matching the chart's price-scale modes).
pub(super) fn price_scale_context_menu(ui: &mut UiFrame<'_>, data: &AppData) {
    let Some(menu) = data.price_scale_menu else {
        return;
    };
    let Some(pane) = data.panes.get(menu.pane) else {
        return;
    };
    let scale = pane.chart.panes.first().map(|p| &p.price_scale);
    let inverted = scale.is_some_and(|scale| scale.invert);
    let mode = scale.map(|scale| scale.mode);
    let locked_ratio = pane.chart.price_bar_ratio_lock;
    let on_left = pane.chart.price_scale_on_left;
    ui.context_menu(ids::price_scale_context_menu(), |ui| {
        ui.menu_item_with(ids::ctx_price_auto(), MenuItemOptions::new("Auto"));
        ui.menu_item_with(
            ids::ctx_price_lock_bar_ratio(),
            MenuItemOptions::new("Lock price to bar ratio").checked(locked_ratio),
        );
        ui.menu_item_with(
            ids::ctx_price_invert(),
            MenuItemOptions::new("Invert scale")
                .shortcut("Alt+I")
                .checked(inverted),
        );
        ui.menu_separator();
        ui.menu_item_with(
            ids::ctx_price_regular(),
            MenuItemOptions::new("Regular").checked(mode == Some(PriceScaleMode::Regular)),
        );
        ui.menu_item_with(
            ids::ctx_price_percent(),
            MenuItemOptions::new("Percent")
                .shortcut("Alt+P")
                .checked(mode == Some(PriceScaleMode::Percent)),
        );
        ui.menu_item_with(
            ids::ctx_price_indexed(),
            MenuItemOptions::new("Indexed to 100")
                .checked(mode == Some(PriceScaleMode::IndexedTo100)),
        );
        ui.menu_item_with(
            ids::ctx_price_log(),
            MenuItemOptions::new("Logarithmic")
                .shortcut("Alt+L")
                .checked(mode == Some(PriceScaleMode::Logarithmic)),
        );
        ui.menu_item_with(
            ids::ctx_price_move_left(),
            MenuItemOptions::new(if on_left {
                "Move scale to right"
            } else {
                "Move scale to left"
            })
            .checked(on_left),
        );
        ui.menu_separator();
        ui.menu_item_with(
            ids::ctx_price_labels_lines(),
            MenuItemOptions::new("Labels and lines settings..."),
        );
    });
}

pub(super) fn toasts(ui: &mut UiFrame<'_>, data: &AppData) {
    let start = data.toasts.len().saturating_sub(3);
    for item in &data.toasts[start..] {
        let mut options = match item.kind {
            StatusKind::Info => ToastOptions::info(&item.title, &item.message),
            StatusKind::Success => ToastOptions::success(&item.title, &item.message),
            StatusKind::Warning => ToastOptions::warning(&item.title, &item.message),
            StatusKind::Error => ToastOptions::error(&item.title, &item.message),
        };
        if let Some((action_id, label)) = &item.action {
            options = options.action(*action_id, label);
        }
        ui.toast(item.id, options);
    }
}
/// Native vector cursor for non-persisted cursor modes (P2-01) and Zoom-in rectangle preview
/// (P2-20), painted above the chart without intercepting drawing input.
pub(super) fn drawing_cursor_overlay(ui: &mut UiFrame<'_>, data: &AppData) {
    let tool = data.panes[data.active_index()].chart.drawing_tool;
    let dpi = data.viewport.dpi_scale.max(0.5);
    if let Some(press) = data.zoom_rect_press {
        let current = data.zoom_rect_current.unwrap_or(press);
        let x = press.x.min(current.x) / dpi;
        let y = press.y.min(current.y) / dpi;
        let w = (press.x - current.x).abs() / dpi;
        let h = (press.y - current.y).abs() / dpi;
        let theme = ui.theme().clone();
        ui.floating_row(
            ids::zoom_rect_preview(),
            FrameStyle::new()
                .fill(Color::rgba(59, 130, 246, 32))
                .border(1.5, theme.borders.strong)
                .padding(Insets::ZERO)
                .gap(0.0),
            x,
            y,
            w.max(1.0),
            h.max(1.0),
            |_| {},
        );
    }
    let icon = match tool {
        DrawingTool::CrossCursor => Some(BuiltinIcon::Crosshair),
        DrawingTool::HorizontalCursor => Some(BuiltinIcon::Minus),
        DrawingTool::VerticalCursor => Some(BuiltinIcon::Dots),
        DrawingTool::DotCursor => Some(BuiltinIcon::Circle),
        DrawingTool::ArrowCursor | DrawingTool::Demonstration | DrawingTool::Magic => {
            Some(BuiltinIcon::Arrow)
        }
        DrawingTool::Eraser => Some(BuiltinIcon::Eraser),
        _ => None,
    };
    if let (Some(icon), Some(pixel)) = (icon, data.cursor_mode_pixel) {
        let theme = ui.theme().clone();
        let x = pixel.x / dpi;
        let y = pixel.y / dpi;
        ui.floating_row(
            ids::cursor_mode_overlay(),
            FrameStyle::new().padding(Insets::ZERO).gap(0.0),
            x,
            y,
            20.0,
            20.0,
            |ui| {
                ui.custom(20.0, 20.0, |painter| {
                    ochart_ui::painter::paint_icon(
                        painter,
                        icon,
                        2.0,
                        2.0,
                        16.0,
                        theme.accent.text,
                    );
                });
            },
        );
    }
}

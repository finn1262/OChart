//! Floating overlays rendered above the shell (toasts, chart context menu).

use super::*;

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

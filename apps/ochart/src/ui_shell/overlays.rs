//! Floating overlays rendered above the shell (toasts, chart context menu).

use super::*;

/// Declares the chart right-click context menu. The toolkit shows it only while
/// `Ui::open_context_menu` targets it; item enabled states follow the live context state.
pub(super) fn drawing_context_menu(ui: &mut UiFrame<'_>, data: &AppData) {
    let menu = data.context_menu;
    let pane = menu.and_then(|menu| data.panes.get(menu.pane));
    let can_delete = menu.is_some_and(|menu| {
        menu.target
            .is_some_and(|id| pane.is_some_and(|pane| pane.chart.drawing(id).is_some()))
    });
    let has_drawings = pane.is_some_and(|pane| !pane.chart.drawings.is_empty());
    ui.context_menu(ids::chart_context_menu(), |ui| {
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

//! Floating overlays rendered above the shell (toasts).

use super::*;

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

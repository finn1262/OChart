//! About dialog: version, licence, registered data adapters and renderer details.

use super::*;

pub(super) fn about_dialog(ui: &mut UiFrame<'_>, data: &AppData) {
    let theme = ui.theme().clone();
    ui.modal_with(
        ids::dlg_about(),
        ModalOptions::new("About OChart").width(760.0),
        |ui| {
            ui.subheading(&format!("{APP_NAME} {APP_VERSION}"));
            ui.label_secondary("Native charting workstation for Windows");
            ui.label(
                "License: GNU AGPL-3.0-only for the application and non-reusable crates; Apache-2.0 for reusable crates.",
            );
            ui.space(0.0, 2.0);
            ui.label_strong("Data and providers");
            ui.caption(KEYLESS_LOCAL_USE_NOTICE);
            ui.label_secondary("Registered adapters (wave 1, keyless public data):");
            let adapters = wave1_adapters();
            if adapters.is_empty() {
                ui.caption("No venue adapters registered.");
            }
            for adapter in adapters {
                let descriptor = adapter.descriptor();
                let catalog = data
                    .venue_catalog
                    .iter()
                    .find(|info| info.code == descriptor.venue_code());
                let line = format!(
                    "{} {} - {} | terms snapshot {} | {}",
                    descriptor.venue_code(),
                    descriptor.display_name(),
                    descriptor.terms_class(),
                    descriptor.terms_snapshot_date(),
                    catalog.map(|info| info.rate_limit.as_str()).unwrap_or("rate-limit metadata unavailable")
                );
                let _ = ui.label_ellipsis(&line);
                let _ = ui.label_ellipsis(descriptor.attribution_text());
            }
            ui.space(0.0, 4.0);
            ui.caption(&format!(
                "Renderer: {}. Theme: {}. Crash logs stay local in the app data logs folder.",
                data.backend_name,
                data.settings.theme.label()
            ));
            ui.row_centered(id("about.footer"), 8.0, |ui| {
                ui.button(ids::about_copy(), "Copy diagnostics");
                ui.spacer();
                ui.primary_button(ids::about_close(), "Close");
            });
            let _ = theme;
        },
    );
}

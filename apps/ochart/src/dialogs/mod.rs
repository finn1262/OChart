//! Modal dialogs: Settings, About, Import, Alerts, Chart settings with its colour picker,
//! recovery details, Studies panel, study settings editor, compute diagnostics, Export/Import
//! and drawing text editor.

use ochart_adapters::{KEYLESS_LOCAL_USE_NOTICE, wave1_adapters};
use ochart_alerts::AlertEngine;
use ochart_core::civil::TimeZone;
use ochart_core::format::format_price;
use ochart_sdk::{InputSpec, InputValue, PlotPlacement};
use ochart_ui::painter::paint_icon;
use ochart_ui::{
    BuiltinIcon, DropdownOptions, EmptyStateOptions, FrameStyle, Insets, ModalOptions,
    NumericInputOptions, SliderOptions, TextInputOptions, TypeToken, UiFrame, id,
};

use crate::chart_settings::{BackgroundMode, ChartDialogState, ChartSettingsTab};

use crate::alerts_ui::{
    ALERT_TABS, TAB_HISTORY, TAB_NOTIFICATIONS, delivery_summary, direction_label, format_log_time,
    log_outcome_label, missed_label, mode_label, series_label,
};
use crate::ids;
use crate::replay_ui::{ReplayController, ReplayStartMode};
use crate::state::{
    APP_NAME, APP_VERSION, AppData, AppThemeKind, BUILTIN_STUDIES, COLUMN_MAP_FIELDS, Dialog,
    DuplicatePolicyChoice, ImportFormatChoice, ImportPhase, ImportPreview, ImportPreviewState,
    ImportSummary, SwarmCompareState, TimestampUnitChoice,
};
mod about;
mod alerts;
mod chart_settings;
mod color_picker;
mod export;
mod import;
mod misc;
mod replay;
mod settings;
mod studies;
mod symbol_search;

use about::about_dialog;
use alerts::{alert_editor_dialog, alerts_dialog};
use chart_settings::chart_settings_dialog;
use export::export_dialog;
use import::import_dialog;
use misc::{
    drawing_properties_dialog, drawing_text_dialog, recovery_dialog, tick_count_dialog,
    workspace_import_confirm_dialog,
};
use replay::replay_start_dialog;
use settings::settings_dialog;
use studies::{diagnostics_dialog, studies_dialog, study_settings_dialog};

/// Renders the open dialog, when any.
pub(crate) fn build(
    ui: &mut UiFrame<'_>,
    data: &AppData,
    alerts: &AlertEngine,
    replay: &ReplayController,
) {
    match data.dialog {
        Some(Dialog::Settings) => settings_dialog(ui, data),
        Some(Dialog::ChartSettings) => chart_settings_dialog(ui, data),
        Some(Dialog::About) => about_dialog(ui, data),
        Some(Dialog::Import) => import_dialog(ui, data),
        Some(Dialog::Alerts) => alerts_dialog(ui, data, alerts, replay),
        Some(Dialog::AlertEditor) => alert_editor_dialog(ui, data),
        Some(Dialog::ReplayStart) => replay_start_dialog(ui, data),
        Some(Dialog::Recovery) => recovery_dialog(ui, data),
        Some(Dialog::Studies) => studies_dialog(ui, data),
        Some(Dialog::StudySettings) => study_settings_dialog(ui, data),
        Some(Dialog::Diagnostics) => diagnostics_dialog(ui, data),
        Some(Dialog::Export) => export_dialog(ui, data),
        Some(Dialog::DrawingText) => drawing_text_dialog(ui, data),
        Some(Dialog::DrawingProperties) => drawing_properties_dialog(ui, data),
        Some(Dialog::WorkspaceImportConfirm) => workspace_import_confirm_dialog(ui, data),
        Some(Dialog::TickCount) => tick_count_dialog(ui, data),
        None => {}
    }
    // The symbol search popup is a modal overlay owned by its own state (not the settings /
    // alert dialog slot); it is only open while `data.dialog` is none.
    if data.symbol_search.open && data.dialog.is_none() {
        symbol_search::symbol_search_dialog(ui, data);
    }
}

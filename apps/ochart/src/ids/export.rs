//! Export and import dialog ids.

use super::*;

/// Export and import modal id.
pub fn dlg_export() -> Id {
    ochart_ui::id("dlg.export")
}

/// Export modal Close button.
pub fn export_close() -> Id {
    ochart_ui::id("export.close")
}

/// Export PNG path input.
pub fn export_png_path() -> Id {
    ochart_ui::id("export.png.path")
}

/// Export PNG browse button.
pub fn export_png_browse() -> Id {
    ochart_ui::id("export.png.browse")
}

/// Export PNG 2x scale toggle.
pub fn export_png_scale2x() -> Id {
    ochart_ui::id("export.png.scale2x")
}

/// Export PNG include-drawings toggle.
pub fn export_png_drawings() -> Id {
    ochart_ui::id("export.png.drawings")
}

/// Export PNG run button.
pub fn export_png_run() -> Id {
    ochart_ui::id("export.png.run")
}

/// Export CSV path input.
pub fn export_csv_path() -> Id {
    ochart_ui::id("export.csv.path")
}

/// Export CSV browse button.
pub fn export_csv_browse() -> Id {
    ochart_ui::id("export.csv.browse")
}

/// Export CSV run button.
pub fn export_csv_run() -> Id {
    ochart_ui::id("export.csv.run")
}

/// Export workspace path input.
pub fn export_ws_path() -> Id {
    ochart_ui::id("export.ws.path")
}

/// Export workspace browse button.
pub fn export_ws_browse() -> Id {
    ochart_ui::id("export.ws.browse")
}

/// Export workspace run button.
pub fn export_ws_run() -> Id {
    ochart_ui::id("export.ws.run")
}

/// Import workspace path input.
pub fn export_import_path() -> Id {
    ochart_ui::id("export.import.path")
}

/// Import workspace browse button.
pub fn export_import_browse() -> Id {
    ochart_ui::id("export.import.browse")
}

/// Import workspace mode dropdown.
pub fn export_import_mode() -> Id {
    ochart_ui::id("export.import.mode")
}

/// Import workspace run/parse button.
pub fn export_import_run() -> Id {
    ochart_ui::id("export.import.run")
}

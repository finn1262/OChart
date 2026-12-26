//! Exports and workspace transfer UI state: PNG of the active pane via the platform
//! [`ImageCodec`](ochart_platform::ImageCodec) (WIC), CSV of bars plus study values, workspace
//! JSON export/import state and the background export worker (rendering/encoding/file writes).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use ochart_engine::Chart;
use ochart_indicators::BuiltinCatalog;
use ochart_platform::{ImageCodec, ImageData};
use ochart_platform_windows::WicCodec;
use ochart_render::{Color, DisplayList, Rect, Renderer, RgbaImage};
use ochart_storage::{ImportMode, WorkspaceDocument};
use ochart_text::BitmapTextRasterizer;
use ochart_ui::text_bridge::{BorrowedTextRasterizer, RenderTextBridge};

use crate::probe::{WorkHook, WorkKind};
use crate::state::{AppSettings, PaneRuntime};

/// Selected mode of the workspace import confirmation modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceImportMode {
    /// Replace the whole workspace with the imported document.
    Replace,
    /// Keep the existing workspace and add imported content under fresh ids on conflicts.
    Merge,
}

impl WorkspaceImportMode {
    /// Both modes in dropdown order.
    pub const ALL: [Self; 2] = [Self::Replace, Self::Merge];

    /// Human label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Replace => "Replace",
            Self::Merge => "Merge",
        }
    }

    /// Maps to the storage transfer import mode.
    pub const fn to_storage(self) -> ImportMode {
        match self {
            Self::Replace => ImportMode::Replace,
            Self::Merge => ImportMode::Merge,
        }
    }
}

/// Parsed workspace import waiting for the user to confirm Replace or Merge.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingWorkspaceImport {
    /// Imported, validated document.
    pub document: WorkspaceDocument,
    /// Source path typed in the Export / Import dialog.
    pub path: String,
    /// Mode selected before parsing.
    pub mode: WorkspaceImportMode,
}

/// Status of one background export/transfer operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportJobState {
    /// Nothing started yet.
    Idle,
    /// Worker is processing the request.
    Running {
        /// Request identifier.
        job_id: u64,
    },
    /// Finished successfully with a human-readable summary.
    Done(String),
    /// Failed with a plain-language message.
    Failed(String),
}

impl ExportJobState {
    /// Short label rendered in the export dialog.
    pub fn label(&self) -> String {
        match self {
            Self::Idle => String::from("Not exported yet"),
            Self::Running { job_id } => format!("Working (job #{job_id})..."),
            Self::Done(message) => message.clone(),
            Self::Failed(message) => format!("Failed: {message}"),
        }
    }

    /// True while a job for this entry is running.
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

/// State of the Export / Import modal and background transfers.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportDialogState {
    /// PNG output path typed in the dialog.
    pub png_path: String,
    /// CSV output path typed in the dialog.
    pub csv_path: String,
    /// Workspace export output path typed in the dialog.
    pub workspace_path: String,
    /// Workspace import source path typed in the dialog.
    pub import_path: String,
    /// Selected workspace import mode.
    pub import_mode: WorkspaceImportMode,
    /// PNG export status.
    pub png: ExportJobState,
    /// CSV export status.
    pub csv: ExportJobState,
    /// Workspace export status.
    pub workspace_export: ExportJobState,
    /// Workspace import parse/apply status.
    pub workspace_import: ExportJobState,
    /// Parsed document waiting for confirmation.
    pub pending_workspace: Option<PendingWorkspaceImport>,
    /// Next request id handed to the export/persist workers.
    pub next_job_id: u64,
}

impl Default for ExportDialogState {
    fn default() -> Self {
        Self {
            png_path: String::new(),
            csv_path: String::new(),
            workspace_path: String::new(),
            import_path: String::new(),
            import_mode: WorkspaceImportMode::Merge,
            png: ExportJobState::Idle,
            csv: ExportJobState::Idle,
            workspace_export: ExportJobState::Idle,
            workspace_import: ExportJobState::Idle,
            pending_workspace: None,
            next_job_id: 1,
        }
    }
}

impl ExportDialogState {
    /// Allocates the next transfer/export request id.
    pub fn next_id(&mut self) -> u64 {
        let id = self.next_job_id.max(1);
        self.next_job_id = id.wrapping_add(1);
        id
    }

    /// True when any export/transfer job is running.
    pub fn any_running(&self) -> bool {
        self.png.is_running()
            || self.csv.is_running()
            || self.workspace_export.is_running()
            || self.workspace_import.is_running()
    }
}

/// Builds the 1x/2x PNG export display list for a pane.
///
/// The chart is cloned and re-laid out at `scale` times the pane's physical size so vectors and
/// text stay crisp at 2x. Selection outlines, handles, pending previews and the crosshair are
/// removed; drawings are removed when `include_drawings` is false.
#[allow(clippy::too_many_arguments)]
pub fn build_pane_png_display(
    chart: &Chart,
    pane_rect: Rect,
    dpi: f32,
    settings: &AppSettings,
    scale: u32,
    include_drawings: bool,
) -> Result<(u32, u32, Color, DisplayList), String> {
    if !pane_rect.w.is_finite()
        || !pane_rect.h.is_finite()
        || pane_rect.w < 8.0
        || pane_rect.h < 8.0
    {
        return Err(String::from(
            "the active pane has no visible chart area yet",
        ));
    }
    let scale = scale.clamp(1, 2);
    let factor = scale as f32;
    let width = (pane_rect.w * factor).round() as u32;
    let height = (pane_rect.h * factor).round() as u32;
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return Err(String::from("pane size is outside the PNG export limits"));
    }
    if u64::from(width) * u64::from(height) > 16_777_216 {
        return Err(String::from("pane is too large for PNG export"));
    }
    let mut export = chart.clone();
    export.set_area(Rect::new(0.0, 0.0, width as f32, height as f32));
    let export_dpi = dpi * factor;
    let base_theme = crate::app::chart_theme(settings.theme.chart_kind(), export_dpi, true);
    export.set_theme(crate::app::resolved_chart_theme(settings, export_dpi, true));
    export.watermark = crate::app::chart_watermark(&settings.chart, &base_theme);
    for pane in &mut export.panes {
        pane.time_scale.bar_width *= factor;
        pane.time_scale.right_offset *= factor;
    }
    let _ = export.set_timezone(&settings.timezone);
    export.magnet = settings.magnet;
    export.pointer_leave();
    export.cancel_pending();
    export.cancel_interaction();
    if include_drawings {
        export.selection = None;
    } else {
        export.restore_drawings(Vec::new());
    }
    export.refresh_scales();
    let list = export.build_display_list();
    let clear = export.theme.background;
    Ok((width, height, clear, list))
}

/// Builds CSV text for the active pane: displayed bars and every study plot column.
///
/// Header: `time,open,high,low,close,volume,<instance>.<plot>...`. Values that are not ready or
/// are NaN warmup are written as empty cells (never stale numbers).
pub fn build_pane_csv(pane: &PaneRuntime, catalog: &BuiltinCatalog) -> String {
    let mut header = String::from("time,open,high,low,close,volume");
    let mut columns: Vec<(String, Option<&[f64]>)> = Vec::new();
    for instance in &pane.studies {
        if let Some(descriptor) = catalog
            .get(&instance.indicator_id)
            .map(|def| def.descriptor())
        {
            for spec in descriptor.plots() {
                let column = format!("{}.{}", instance.id, spec.id());
                let values = instance.plot_values(spec.id());
                header.push(',');
                header.push_str(&column);
                columns.push((column, values));
            }
        }
    }
    let mut out = String::with_capacity(header.len() + pane.bars.len() * 64);
    out.push_str(&header);
    out.push('\n');
    for (index, bar) in pane.bars.iter().enumerate() {
        out.push_str(&format!(
            "{},{},{},{},{},{}",
            bar.time(),
            format_number(bar.open()),
            format_number(bar.high()),
            format_number(bar.low()),
            format_number(bar.close()),
            format_number(bar.volume())
        ));
        for (_, values) in &columns {
            out.push(',');
            if let Some(value) = values.and_then(|values| values.get(index)).copied()
                && value.is_finite()
            {
                out.push_str(&format_number(value));
            }
        }
        out.push('\n');
    }
    out
}

fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return String::new();
    }
    format!("{value:.8}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

/// One background export job sent to the export worker.
pub enum ExportRequest {
    /// Render, PNG-encode via WIC and write a pane image.
    Png {
        /// Request identifier.
        job_id: u64,
        /// Destination PNG path.
        path: PathBuf,
        /// Pixel width.
        width: u32,
        /// Pixel height.
        height: u32,
        /// Clear color.
        clear: Color,
        /// Display list to render.
        list: DisplayList,
    },
    /// Write prepared text bytes (CSV) to `path`.
    WriteBytes {
        /// Request identifier.
        job_id: u64,
        /// Destination path.
        path: PathBuf,
        /// File bytes.
        bytes: Vec<u8>,
    },
    /// Stop the worker thread.
    Shutdown,
}

/// Successful export summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportSuccess {
    /// Destination path written.
    pub path: PathBuf,
    /// Bytes written.
    pub bytes: usize,
    /// Rendered width in pixels (0 for non-image exports).
    pub width: u32,
    /// Rendered height in pixels (0 for non-image exports).
    pub height: u32,
}

/// Result message from the export worker.
pub enum ExportMessage {
    /// One export job finished.
    Done {
        /// Matching request identifier.
        job_id: u64,
        /// Success details or an error message.
        result: Result<ExportSuccess, String>,
    },
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create export folder: {error}"))?;
    }
    fs::write(path, bytes).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

fn render_png(
    path: &Path,
    width: u32,
    height: u32,
    clear: Color,
    list: &DisplayList,
) -> Result<ExportSuccess, String> {
    let mut renderer = Renderer::new();
    let mut text = BitmapTextRasterizer::new();
    let frame = {
        let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut text));
        renderer.build_frame(list, width, height, clear, &mut bridge)
    };
    let image: RgbaImage = ochart_render::rasterize(&frame, width, height);
    let image_data = ImageData::new(width, height, image.pixels)
        .map_err(|error| format!("invalid export image: {error}"))?;
    let mut codec = WicCodec::new();
    let png = codec
        .encode_png(&image_data)
        .map_err(|error| format!("PNG encoding failed: {error}"))?;
    write_file(path, &png)?;
    Ok(ExportSuccess {
        path: path.to_path_buf(),
        bytes: png.len(),
        width,
        height,
    })
}

fn worker_loop(
    receiver: Receiver<ExportRequest>,
    sender: Sender<ExportMessage>,
    hook: Arc<dyn WorkHook>,
) {
    while let Ok(request) = receiver.recv() {
        match request {
            ExportRequest::Shutdown => break,
            ExportRequest::Png {
                job_id,
                path,
                width,
                height,
                clear,
                list,
            } => {
                hook.on_work(WorkKind::Export);
                let result = render_png(&path, width, height, clear, &list);
                if sender.send(ExportMessage::Done { job_id, result }).is_err() {
                    break;
                }
            }
            ExportRequest::WriteBytes {
                job_id,
                path,
                bytes,
            } => {
                hook.on_work(WorkKind::Export);
                let result = write_file(&path, &bytes).map(|()| ExportSuccess {
                    path: path.clone(),
                    bytes: bytes.len(),
                    width: 0,
                    height: 0,
                });
                if sender.send(ExportMessage::Done { job_id, result }).is_err() {
                    break;
                }
            }
        }
    }
}

/// Owns the named `ochart-export` worker thread and its channels.
pub struct ExportManager {
    sender: Sender<ExportRequest>,
    receiver: Receiver<ExportMessage>,
    handle: Option<JoinHandle<()>>,
}

impl ExportManager {
    /// Spawns the export worker thread.
    pub fn spawn(hook: Arc<dyn WorkHook>) -> Result<Self, String> {
        let (request_tx, request_rx) = mpsc::channel::<ExportRequest>();
        let (result_tx, result_rx) = mpsc::channel::<ExportMessage>();
        let handle = thread::Builder::new()
            .name(String::from("ochart-export"))
            .spawn(move || worker_loop(request_rx, result_tx, hook))
            .map_err(|error| format!("failed to spawn export worker thread: {error}"))?;
        Ok(Self {
            sender: request_tx,
            receiver: result_rx,
            handle: Some(handle),
        })
    }

    /// Enqueues an export request; returns false when the worker has stopped.
    pub fn submit(&self, request: ExportRequest) -> bool {
        self.sender.send(request).is_ok()
    }

    /// Drains finished export messages without blocking.
    pub fn poll(&self) -> Vec<ExportMessage> {
        self.receiver.try_iter().collect()
    }

    /// Sends shutdown and waits for an in-flight export job (bounded by the queued jobs) so a
    /// PNG/CSV write is never cut off when the window closes.
    pub fn shutdown_and_join(&mut self) {
        let _ = self.sender.send(ExportRequest::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ExportManager {
    fn drop(&mut self) {
        self.shutdown_and_join();
    }
}

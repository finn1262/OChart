//! Real window loop for the native OChart app: WindowsWindow + Direct3D 11 backend +
//! `ochart-render` display-list interpreter + DirectWrite rasterizer (bitmap fallback).
//!
//! Also implements the `--smoke` mode that opens the real window, waits for deterministic demo
//! data, renders N frames, optionally saves the last frame as PNG and exits with a marker line.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ochart_gfx_d3d11::D3d11Backend;
use ochart_platform::{Clock, FileDialogOptions, InputEvent};
use ochart_platform_windows::{
    SystemClock, WindowsClipboard, WindowsWindow, app_data_dir, ensure_app_data_dir,
    open_file_dialog, save_file_dialog,
};
use ochart_render::{Renderer, RgbaImage, encode_png};
use ochart_text::{
    BitmapTextRasterizer, RasterizedText, TextError, TextMetrics, TextRasterizer, TextStyle,
};
use ochart_text_directwrite::DirectWriteRasterizer;
use ochart_ui::text_bridge::{BorrowedTextRasterizer, RenderTextBridge};

use crate::app::{App, AppError};
use crate::state::{AppOptions, AppThemeKind, PlatformHooks, SaveFileKind};

/// Text rasterizer used by the windowed app: DirectWrite when available, deterministic bitmap
/// fallback otherwise.
pub enum AppTextRasterizer {
    /// DirectWrite backend (Segoe UI / Consolas shaping).
    Direct(DirectWriteRasterizer),
    /// Built-in bitmap font fallback.
    Bitmap(BitmapTextRasterizer),
}

impl AppTextRasterizer {
    /// Opens DirectWrite, falling back to the bitmap rasterizer if initialization fails.
    pub fn new() -> Self {
        match DirectWriteRasterizer::new() {
            Ok(rasterizer) => Self::Direct(rasterizer),
            Err(_) => Self::Bitmap(BitmapTextRasterizer::new()),
        }
    }

    /// Name of the active text backend.
    pub const fn backend_name(&self) -> &'static str {
        match self {
            Self::Direct(_) => "DirectWrite",
            Self::Bitmap(_) => "Bitmap fallback",
        }
    }
}

impl Default for AppTextRasterizer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextRasterizer for AppTextRasterizer {
    fn measure_line(&mut self, text: &str, style: &TextStyle) -> TextMetrics {
        match self {
            Self::Direct(rasterizer) => rasterizer.measure_line(text, style),
            Self::Bitmap(rasterizer) => rasterizer.measure_line(text, style),
        }
    }

    fn rasterize_line(
        &mut self,
        text: &str,
        style: &TextStyle,
    ) -> Result<RasterizedText, TextError> {
        match self {
            Self::Direct(rasterizer) => rasterizer.rasterize_line(text, style),
            Self::Bitmap(rasterizer) => rasterizer.rasterize_line(text, style),
        }
    }
}

struct WindowsPlatformHooks {
    owner: isize,
}

impl PlatformHooks for WindowsPlatformHooks {
    fn pick_import_file(&mut self) -> Option<String> {
        let options = FileDialogOptions::new("Import OHLCV data")
            .with_filter("CSV or JSON", &["*.csv", "*.json", "*.txt"])
            .with_filter("All files", &["*.*"]);
        open_file_dialog(Some(self.owner), &options).map(|path| path.to_string_lossy().into_owned())
    }

    fn pick_workspace_file(&mut self) -> Option<String> {
        let options = FileDialogOptions::new("Import OChart workspace")
            .with_filter("Workspace JSON", &["*.json"])
            .with_filter("All files", &["*.*"]);
        open_file_dialog(Some(self.owner), &options).map(|path| path.to_string_lossy().into_owned())
    }

    fn pick_save_file(&mut self, kind: SaveFileKind, default_name: &str) -> Option<String> {
        let options = match kind {
            SaveFileKind::Png => FileDialogOptions {
                title: String::from("Export PNG image"),
                default_name: Some(default_name.to_owned()),
                default_extension: Some(String::from("png")),
                ..FileDialogOptions::new("Export PNG image").with_filter("PNG image", &["*.png"])
            },
            SaveFileKind::Csv => FileDialogOptions {
                title: String::from("Export CSV data"),
                default_name: Some(default_name.to_owned()),
                default_extension: Some(String::from("csv")),
                ..FileDialogOptions::new("Export CSV data").with_filter("CSV data", &["*.csv"])
            },
            SaveFileKind::Workspace => FileDialogOptions {
                title: String::from("Export OChart workspace"),
                default_name: Some(default_name.to_owned()),
                default_extension: Some(String::from("json")),
                ..FileDialogOptions::new("Export OChart workspace")
                    .with_filter("Workspace JSON", &["*.json"])
            },
        };
        save_file_dialog(Some(self.owner), &options).map(|path| path.to_string_lossy().into_owned())
    }
}

pub(crate) fn open_app(
    workspace_dir: PathBuf,
    datasets_dir: PathBuf,
    clipboard: bool,
    demo_bars: usize,
) -> Result<App, String> {
    let app_root = workspace_dir
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| workspace_dir.clone());
    let mut options = AppOptions::headless(app_root);
    options.dirs = crate::state::AppDirs {
        workspace_dir,
        datasets_dir,
    };
    options.demo_bars = demo_bars.max(1);
    options.end_time_ms = crate::state::DEMO_END_TIME_MS;
    if clipboard {
        options = options.with_clipboard(Box::new(WindowsClipboard::new()));
    }
    App::open(options).map_err(|error: AppError| error.to_string())
}

fn recover_backend(backend: D3d11Backend, width: u32, height: u32) -> Result<D3d11Backend, String> {
    let mut recovered = backend
        .recover()
        .map_err(|error| format!("Direct3D device recovery failed: {error}"))?;
    recovered
        .resize(width.max(1), height.max(1))
        .map_err(|error| format!("Direct3D resize after recovery failed: {error}"))?;
    Ok(recovered)
}

fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create screenshot directory: {error}"))?;
    }
    let png = encode_png(width, height, rgba);
    std::fs::write(path, png).map_err(|error| format!("cannot write screenshot: {error}"))
}

fn capture_backbuffer(
    backend: &D3d11Backend,
    draw: &ochart_gfx::DrawFrame,
    path: &Path,
) -> Result<(), String> {
    match backend.read_back_buffer_rgba() {
        Ok((width, height, rgba)) => save_rgba_png(path, width, height, &rgba),
        Err(_) => {
            let image: RgbaImage = ochart_render::rasterize(draw, draw.width, draw.height);
            save_rgba_png(path, image.width, image.height, &image.pixels)
        }
    }
}

/// Runs the interactive desktop app until the window is closed.
pub fn run_gui() -> Result<(), String> {
    let root = ensure_app_data_dir().map_err(|error| format!("app data directory: {error}"))?;
    let workspace_dir = root.join("workspace");
    let datasets_dir = root.join("datasets");
    let mut app = open_app(
        workspace_dir,
        datasets_dir,
        true,
        crate::state::DEFAULT_DEMO_BARS,
    )?;
    let options =
        ochart_platform::WindowOptions::overlapped("OChart", 1440, 900).with_min_size(1024, 640);
    let mut window = WindowsWindow::create(&options)
        .map_err(|error| format!("window creation failed: {error}"))?;
    app.set_platform(Box::new(WindowsPlatformHooks {
        owner: window.raw_handle(),
    }));
    app.set_backend_name("Direct3D 11");
    let (mut width, mut height) = window.client_size();
    let mut dpi = window.dpi_scale();
    let mut backend = D3d11Backend::new(window.raw_handle(), width.max(1), height.max(1), true)
        .map_err(|error| format!("Direct3D 11 initialization failed: {error}"))?;
    // UI Automation provider bridge: declared after `window` so it is dropped before the window
    // (docs/uia.md section 5 lifetime order).
    let uia_bridge = match ochart_platform_windows::UiaBridge::attach(window.raw_handle()) {
        Ok(bridge) => Some(bridge),
        Err(error) => {
            crate::crashlog::record_error_default("uia", &format!("attach failed: {error}"));
            None
        }
    };
    let mut text = AppTextRasterizer::new();
    let mut renderer = Renderer::new();
    app.set_viewport(width.max(1), height.max(1), dpi);
    let clock = SystemClock::new();
    let mut last_dpi = dpi;
    let result = loop {
        let events: Vec<InputEvent> = window.pump_events();
        if let Some(bridge) = &uia_bridge {
            for request in bridge.poll_actions() {
                app.dispatch_uia_request(request);
            }
        }
        let quit = events
            .iter()
            .any(|event| matches!(event, InputEvent::CloseRequested));
        let (cw, ch) = window.client_size();
        dpi = window.dpi_scale();
        if cw == 0 || ch == 0 {
            if quit {
                break Ok(());
            }
            std::thread::sleep(Duration::from_millis(8));
            continue;
        }
        if cw != width || ch != height || dpi != last_dpi {
            width = cw;
            height = ch;
            last_dpi = dpi;
            app.set_viewport(width, height, dpi);
            if let Err(error) = backend.resize(width, height) {
                if error.is_device_lost() {
                    match recover_backend(backend, width, height) {
                        Ok(recovered) => backend = recovered,
                        Err(message) => break Err(message),
                    }
                } else {
                    break Err(format!("Direct3D resize failed: {error}"));
                }
            }
            renderer.clear_text_cache();
        }
        let now = clock.now_ms();
        let output = app.frame(&events, now, &mut text);
        if let Some(tree) = app.take_uia_update()
            && let Some(bridge) = &uia_bridge
        {
            let _ = bridge.update_tree(tree);
        }
        let draw = {
            let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut text));
            renderer.build_frame(
                &output.display_list,
                output.size.0.max(1),
                output.size.1.max(1),
                output.clear,
                &mut bridge,
            )
        };
        if let Err(error) = backend.render(&draw) {
            if error.is_device_lost() {
                match recover_backend(backend, width, height) {
                    Ok(recovered) => {
                        backend = recovered;
                        renderer.clear_text_cache();
                        if let Err(error) = backend.render(&draw) {
                            break Err(format!("Direct3D render after recovery failed: {error}"));
                        }
                    }
                    Err(message) => break Err(message),
                }
            } else {
                break Err(format!("Direct3D render failed: {error}"));
            }
        }
        if let Err(error) = backend.present() {
            if error.is_device_lost() {
                match recover_backend(backend, width, height) {
                    Ok(recovered) => backend = recovered,
                    Err(message) => break Err(message),
                }
            } else {
                break Err(format!("Direct3D present failed: {error}"));
            }
        }
        if quit {
            break Ok(());
        }
    };
    app.shutdown();
    result
}

/// Options for the `ochart --smoke` command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmokeOptions {
    /// Number of rendered frames after demo data is loaded.
    pub frames: usize,
    /// Optional PNG output path for the last rendered frame.
    pub screenshot: Option<PathBuf>,
    /// Window client size in physical pixels.
    pub size: (u32, u32),
}

impl Default for SmokeOptions {
    fn default() -> Self {
        Self {
            frames: 30,
            screenshot: None,
            size: (1440, 900),
        }
    }
}

/// Successful smoke run summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmokeReport {
    /// Frames rendered after data was ready.
    pub frames: usize,
    /// Rendered client width.
    pub width: u32,
    /// Rendered client height.
    pub height: u32,
    /// Bars loaded in the first pane.
    pub bars: usize,
    /// Text rasterizer backend name.
    pub text_backend: &'static str,
    /// Screenshot path when one was written.
    pub screenshot: Option<PathBuf>,
    /// Total elapsed wall time in milliseconds.
    pub elapsed_ms: u128,
}

impl SmokeReport {
    /// Formats the required marker line printed by `ochart --smoke`.
    ///
    /// Starts with `OCHART_SMOKE_OK` so packaging smoke tests and scripts can match the exact
    /// marker string.
    pub fn marker_line(&self) -> String {
        let mut line = format!(
            "OCHART_SMOKE_OK frames={} size={}x{} bars={} text={} elapsed_ms={}",
            self.frames, self.width, self.height, self.bars, self.text_backend, self.elapsed_ms
        );
        if let Some(path) = &self.screenshot {
            line.push_str(&format!(" screenshot={}", path.display()));
        }
        line
    }
}

/// Opens the real OChart window with Direct3D 11, waits for demo data, renders `frames` frames,
/// optionally saves the last frame as PNG, and exits.
pub fn run_smoke(options: &SmokeOptions) -> Result<SmokeReport, String> {
    let root = std::env::temp_dir().join(format!("ochart-smoke-{}", std::process::id()));
    let workspace_dir = root.join("workspace");
    let datasets_dir = root.join("datasets");
    let result = run_smoke_inner(options, workspace_dir, datasets_dir);
    let _ = std::fs::remove_dir_all(&root);
    result
}

fn run_smoke_inner(
    options: &SmokeOptions,
    workspace_dir: PathBuf,
    datasets_dir: PathBuf,
) -> Result<SmokeReport, String> {
    let started = Instant::now();
    let mut app = open_app(
        workspace_dir,
        datasets_dir,
        false,
        crate::state::DEFAULT_DEMO_BARS,
    )?;
    app.set_theme(AppThemeKind::Dark);
    let (width, height) = options.size;
    let window_options =
        ochart_platform::WindowOptions::overlapped("OChart smoke", width.max(320), height.max(240));
    let mut window = WindowsWindow::create(&window_options)
        .map_err(|error| format!("window creation failed: {error}"))?;
    app.set_backend_name("Direct3D 11");
    let (mut actual_w, mut actual_h) = window.client_size();
    let mut backend =
        D3d11Backend::new(window.raw_handle(), actual_w.max(1), actual_h.max(1), true)
            .map_err(|error| format!("Direct3D 11 initialization failed: {error}"))?;
    // Attached for the window lifetime; dropped before `window` (reverse declaration order).
    let uia_bridge = ochart_platform_windows::UiaBridge::attach(window.raw_handle()).ok();
    let mut text = AppTextRasterizer::new();
    let mut renderer = Renderer::new();
    app.set_viewport(actual_w.max(1), actual_h.max(1), window.dpi_scale());
    let clock = SystemClock::new();
    let target = options.frames.max(1);
    let mut loaded_frames = 0usize;
    loop {
        let events = window.pump_events();
        if let Some(bridge) = &uia_bridge {
            for request in bridge.poll_actions() {
                app.dispatch_uia_request(request);
            }
        }
        if events
            .iter()
            .any(|event| matches!(event, InputEvent::CloseRequested))
        {
            return Err(String::from(
                "window was closed before smoke frames completed",
            ));
        }
        let (cw, ch) = window.client_size();
        let dpi = window.dpi_scale();
        if cw == 0 || ch == 0 {
            std::thread::sleep(Duration::from_millis(4));
            if started.elapsed() > Duration::from_secs(30) {
                return Err(String::from("timed out with a minimized smoke window"));
            }
            continue;
        }
        if cw != actual_w || ch != actual_h {
            actual_w = cw;
            actual_h = ch;
            app.set_viewport(actual_w, actual_h, dpi);
            if let Err(error) = backend.resize(actual_w, actual_h) {
                if error.is_device_lost() {
                    backend = recover_backend(backend, actual_w, actual_h)?;
                } else {
                    return Err(format!("Direct3D resize failed: {error}"));
                }
            }
            renderer.clear_text_cache();
        }
        let now = clock.now_ms();
        let output = app.frame(&events, now, &mut text);
        if let Some(tree) = app.take_uia_update()
            && let Some(bridge) = &uia_bridge
        {
            let _ = bridge.update_tree(tree);
        }
        let frame_w = output.size.0.max(1);
        let frame_h = output.size.1.max(1);
        let draw = {
            let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut text));
            renderer.build_frame(
                &output.display_list,
                frame_w,
                frame_h,
                output.clear,
                &mut bridge,
            )
        };
        if let Err(error) = backend.render(&draw) {
            if error.is_device_lost() {
                backend = recover_backend(backend, frame_w, frame_h)?;
                renderer.clear_text_cache();
                backend
                    .render(&draw)
                    .map_err(|error| format!("Direct3D render after recovery failed: {error}"))?;
            } else {
                return Err(format!("Direct3D render failed: {error}"));
            }
        }
        if app.is_ready() {
            loaded_frames += 1;
        }
        let last = loaded_frames >= target;
        if last && let Some(path) = &options.screenshot {
            capture_backbuffer(&backend, &draw, path)?;
        }
        if let Err(error) = backend.present() {
            if error.is_device_lost() {
                backend = recover_backend(backend, frame_w, frame_h)?;
                renderer.clear_text_cache();
            } else {
                return Err(format!("Direct3D present failed: {error}"));
            }
        }
        if last {
            break;
        }
        if started.elapsed() > Duration::from_secs(30) {
            return Err(format!(
                "timed out waiting for demo data (loaded {loaded_frames}/{target} frames, {} bars)",
                app.pane_bar_count(0)
            ));
        }
        if !app.is_ready() {
            std::thread::sleep(Duration::from_millis(3));
        }
    }
    drop(uia_bridge);
    app.shutdown();
    Ok(SmokeReport {
        frames: target,
        width: actual_w.max(1),
        height: actual_h.max(1),
        bars: app.pane_bar_count(0),
        text_backend: text.backend_name(),
        screenshot: options.screenshot.clone(),
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// Convenience helper for tests/tools that want the app data directory without the window.
pub fn app_data_paths() -> Result<(PathBuf, PathBuf), String> {
    let root = app_data_dir().map_err(|error| error.to_string())?;
    Ok((root.join("workspace"), root.join("datasets")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_marker_line_starts_with_required_marker() {
        let report = SmokeReport {
            frames: 30,
            width: 1440,
            height: 900,
            bars: 20_000,
            text_backend: "DirectWrite",
            screenshot: Some(PathBuf::from("shot.png")),
            elapsed_ms: 1234,
        };
        let line = report.marker_line();
        assert!(line.starts_with("OCHART_SMOKE_OK frames=30 size=1440x900"));
        assert!(line.contains("bars=20000"));
        assert!(line.contains("text=DirectWrite"));
        assert!(line.contains("screenshot=shot.png"));
    }
}

//! App-level release benchmark (`ochart --bench-app`): real Win32 window, Direct3D 11 backend
//! and the full `App` composition root with deterministic demo data and overlay studies,
//! driven through a deterministic pan/zoom input sequence while recording per-frame timings.
//!
//! What is measured and what is not:
//!
//! * `frame_app`: `App::frame` (tick, UI toolkit layout/paint, actions, chart input, chart
//!   display-list build with study legends, UI Automation projection).
//! * `frame_render`: `Renderer::build_frame` (display-list interpretation, tessellation, text
//!   layout/rasterization through DirectWrite and glyph texture upload lists).
//! * `frame_gpu_submit`: `D3d11Backend::render` + `present` call duration on the CPU. The
//!   backend has no per-frame GPU timestamp queries or fences, so this is command submission and
//!   Present return time, not isolated GPU execution time. A final `read_back_buffer_rgba`
//!   staging copy forces completion of the last frame.
//! * `frame_total` = app + render + gpu_submit; `frame_gap` = start-to-start interval between
//!   consecutive benchmark frames.
//! * p50/p95/p99 use nearest rank (`ceil(p * n) - 1` on the sorted samples).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ochart_gfx::DrawFrame;
use ochart_gfx_d3d11::D3d11Backend;
use ochart_platform::{Clock, InputEvent, Modifiers, MouseButton, WindowOptions};
use ochart_platform_windows::{SystemClock, WindowsWindow, process_memory_counters};
use ochart_render::Renderer;
use ochart_ui::text_bridge::{BorrowedTextRasterizer, RenderTextBridge};

use crate::app::App;
use crate::cli::BenchAppArgs;
use crate::gfx_loop::{AppTextRasterizer, open_app};
use crate::state::{AppThemeKind, LayoutMode};
use crate::studies::StudyStatus;

/// Without a measured warm-up the first frames include glyph atlas/DirectWrite caches and
/// pipeline warm-up; the recorded numbers are steady-state frames after this many warm-up frames.
pub const BENCH_WARMUP_FRAMES: usize = 30;

/// Overlay studies added to the single-pane benchmark chart (100k bars + 3 overlays budget).
pub const BENCH_OVERLAY_STUDIES: [&str; 3] = ["sma", "ema", "bollinger"];

static PROCESS_START: OnceLock<Instant> = OnceLock::new();

/// Records the process entry instant used to measure cold start (called first in `main`).
pub fn mark_process_start() {
    let _ = PROCESS_START.set(Instant::now());
}

fn process_start() -> Instant {
    *PROCESS_START.get_or_init(Instant::now)
}

/// Timing summary of one measured sample series in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimingStats {
    /// Median (50th percentile).
    pub p50: f64,
    /// 95th percentile.
    pub p95: f64,
    /// 99th percentile.
    pub p99: f64,
    /// Largest sample.
    pub max: f64,
    /// Smallest sample.
    pub min: f64,
    /// Arithmetic mean.
    pub mean: f64,
}

impl TimingStats {
    /// Computes nearest-rank percentiles and min/max/mean from `samples`.
    pub fn from_samples(samples: &[f64]) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        let mut sorted: Vec<f64> = samples.iter().copied().filter(|v| v.is_finite()).collect();
        if sorted.is_empty() {
            return Self::default();
        }
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let last = sorted.len() - 1;
        // Nearest rank: index = ceil(p * n) - 1 on the sorted samples.
        let pick = |p: f64| -> f64 {
            let rank = (p * sorted.len() as f64).ceil();
            let index = if rank <= 1.0 {
                0
            } else {
                (rank as usize - 1).min(last)
            };
            sorted.get(index).copied().unwrap_or(0.0)
        };
        let sum: f64 = sorted.iter().sum();
        Self {
            p50: pick(0.50),
            p95: pick(0.95),
            p99: pick(0.99),
            max: sorted.get(last).copied().unwrap_or(0.0),
            min: sorted.first().copied().unwrap_or(0.0),
            mean: sum / sorted.len() as f64,
        }
    }

    /// Formats the stats as a `label_ms p50=.. p95=.. p99=.. max=.. min=.. mean=..` line.
    pub fn line(&self, label: &str) -> String {
        format!(
            "{label}_ms p50={:.3} p95={:.3} p99={:.3} max={:.3} min={:.3} mean={:.3}",
            self.p50, self.p95, self.p99, self.max, self.min, self.mean
        )
    }
}

/// Complete app-level benchmark report.
#[derive(Clone, Debug, PartialEq)]
pub struct BenchReport {
    /// Visible panes (1 or 4).
    pub panes: usize,
    /// Closed demo bars loaded in each visible pane.
    pub bars_per_pane: usize,
    /// Total closed demo bars across visible panes.
    pub total_bars: usize,
    /// Overlay studies attached to the single-pane chart.
    pub studies: usize,
    /// Measured frames.
    pub frames: usize,
    /// Warm-up frames executed before measurement.
    pub warmup_frames: usize,
    /// Client width in physical pixels.
    pub width: u32,
    /// Client height in physical pixels.
    pub height: u32,
    /// Window DPI scale.
    pub dpi: f32,
    /// Whether Present used sync interval 1.
    pub vsync: bool,
    /// Text rasterizer backend name.
    pub text_backend: String,
    /// Direct3D adapter description.
    pub adapter: String,
    /// Direct3D feature level.
    pub feature_level: String,
    /// Milliseconds from process entry to the first frame presented with demo data and studies ready.
    pub cold_start_ms: f64,
    /// Milliseconds from benchmark start to demo data ready.
    pub data_ready_ms: f64,
    /// Milliseconds from benchmark start to studies computed.
    pub studies_ready_ms: f64,
    /// Total benchmark wall time to the end of the measured frames.
    pub total_run_ms: f64,
    /// App frame build (UI + chart display list) timings.
    pub frame_app: TimingStats,
    /// Display-list interpreter (`Renderer::build_frame`) timings.
    pub frame_render: TimingStats,
    /// D3D11 render + Present submission timings.
    pub frame_gpu_submit: TimingStats,
    /// End-to-end frame timings (app + render + gpu submit).
    pub frame_total: TimingStats,
    /// Start-to-start gap between consecutive measured frame starts.
    pub frame_gap: TimingStats,
    /// Working set after the measured frames, in MiB.
    pub working_set_mb: f64,
    /// Peak working set of the process, in MiB.
    pub peak_working_set_mb: f64,
    /// Committed private bytes after the measured frames, in MiB.
    pub pagefile_mb: f64,
    /// Display-list item count of the final rendered frame.
    pub final_items: usize,
    /// Draw batches of the final rendered frame.
    pub final_batches: usize,
    /// Vertices of the final rendered frame.
    pub final_vertices: usize,
    /// Cached glyph/alpha textures listed by the final rendered frame.
    pub final_textures: usize,
    /// Final readback duration in milliseconds.
    pub readback_ms: f64,
    /// Whether the final GPU-completion readback succeeded.
    pub readback_ok: bool,
    /// Number of non-black pixels in the readback frame (sanity check the frame rendered).
    pub readback_lit_pixels: usize,
    /// Optional screenshot saved from the readback frame.
    pub screenshot: Option<PathBuf>,
}

impl BenchReport {
    /// Single-line machine-readable summary starting with `OCHART_BENCH_APP_OK`.
    pub fn marker_line(&self) -> String {
        format!(
            "OCHART_BENCH_APP_OK panes={} bars_per_pane={} total_bars={} studies={} frames={} warmup={} size={}x{} dpi={:.2} vsync={} text=\"{}\" adapter=\"{}\" feature_level=\"{}\" cold_start_ms={:.1} working_set_mb={:.1} peak_working_set_mb={:.1}",
            self.panes,
            self.bars_per_pane,
            self.total_bars,
            self.studies,
            self.frames,
            self.warmup_frames,
            self.width,
            self.height,
            self.dpi,
            self.vsync,
            self.text_backend,
            self.adapter,
            self.feature_level,
            self.cold_start_ms,
            self.working_set_mb,
            self.peak_working_set_mb
        )
    }

    /// Full human-readable report lines.
    pub fn lines(&self) -> Vec<String> {
        vec![
            self.marker_line(),
            self.frame_total.line("frame_total"),
            self.frame_app.line("frame_app"),
            self.frame_render.line("frame_render"),
            self.frame_gpu_submit.line("frame_gpu_submit"),
            self.frame_gap.line("frame_gap"),
            format!(
                "startup cold_start_ms={:.1} data_ready_ms={:.1} studies_ready_ms={:.1} total_run_ms={:.1}",
                self.cold_start_ms, self.data_ready_ms, self.studies_ready_ms, self.total_run_ms
            ),
            format!(
                "memory working_set_mb={:.1} peak_working_set_mb={:.1} pagefile_mb={:.1}",
                self.working_set_mb, self.peak_working_set_mb, self.pagefile_mb
            ),
            format!(
                "final_frame items={} batches={} vertices={} textures={} gpu_readback_ok={} readback_ms={:.1} lit_pixels={} screenshot={}",
                self.final_items,
                self.final_batches,
                self.final_vertices,
                self.final_textures,
                self.readback_ok,
                self.readback_ms,
                self.readback_lit_pixels,
                self.screenshot
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| String::from("none"))
            ),
        ]
    }
}

/// Deterministic pan/zoom input for frame `index` around the pane centre `(cx, cy)`.
///
/// Every frame sends a wheel zoom anchored at the centre (in for 20 frames, out for 20 frames,
/// repeating) plus a left-button drag pan of 8 physical pixels that alternates direction every
/// 10 frames. The sequence exercises zoom-at-anchor, pointer pan, crosshair hit-testing and
/// study/chart display-list rebuilds on every frame.
fn pan_zoom_events(index: usize, cx: f32, cy: f32) -> Vec<InputEvent> {
    let phase = index % 40;
    let delta_y = if phase < 20 { 45.0 } else { -45.0 };
    let dx = if (index / 10).is_multiple_of(2) {
        8.0
    } else {
        -8.0
    };
    vec![
        InputEvent::MouseMove { x: cx, y: cy },
        InputEvent::Wheel {
            x: cx,
            y: cy,
            delta_x: 0.0,
            delta_y,
            modifiers: Modifiers::NONE,
        },
        InputEvent::MouseDown {
            button: MouseButton::Left,
            x: cx,
            y: cy,
            modifiers: Modifiers::NONE,
        },
        InputEvent::MouseMove { x: cx + dx, y: cy },
        InputEvent::MouseUp {
            button: MouseButton::Left,
            x: cx + dx,
            y: cy,
            modifiers: Modifiers::NONE,
        },
    ]
}

struct FrameEnv {
    window: WindowsWindow,
    app: App,
    backend: D3d11Backend,
    renderer: Renderer,
    text: AppTextRasterizer,
    clock: SystemClock,
    size: (u32, u32),
    dpi: f32,
}

impl FrameEnv {
    /// Pumps window events, handles close/minimize/resize and returns `false` while minimized.
    fn sync_window(&mut self) -> Result<bool, String> {
        let events = self.window.pump_events();
        if events
            .iter()
            .any(|event| matches!(event, InputEvent::CloseRequested))
        {
            return Err(String::from(
                "benchmark window was closed before frames completed",
            ));
        }
        let (cw, ch) = self.window.client_size();
        let dpi = self.window.dpi_scale();
        if cw == 0 || ch == 0 {
            return Ok(false);
        }
        if (cw, ch) != self.size || dpi != self.dpi {
            self.size = (cw, ch);
            self.dpi = dpi;
            self.app.set_viewport(cw, ch, dpi);
            if let Err(error) = self.backend.resize(cw, ch) {
                return Err(format!("Direct3D resize failed: {error}"));
            }
            self.renderer.clear_text_cache();
        }
        Ok(true)
    }

    /// Builds and presents one untimed frame with `events`.
    fn present_untimed(&mut self, events: &[InputEvent]) -> Result<(), String> {
        let now = self.clock.now_ms();
        let output = self.app.frame(events, now, &mut self.text);
        let draw = {
            let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut self.text));
            self.renderer.build_frame(
                &output.display_list,
                output.size.0.max(1),
                output.size.1.max(1),
                output.clear,
                &mut bridge,
            )
        };
        self.backend
            .render(&draw)
            .map_err(|error| format!("Direct3D render failed: {error}"))?;
        self.backend
            .present()
            .map_err(|error| format!("Direct3D present failed: {error}"))?;
        Ok(())
    }

    fn pane_centre(&self) -> (f32, f32) {
        match self.app.pane_chart_rect(0) {
            Some(rect) if rect.w > 10.0 && rect.h > 10.0 => {
                (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
            }
            _ => (self.size.0 as f32 * 0.5, self.size.1 as f32 * 0.5),
        }
    }

    fn studies_ready(&self) -> Result<bool, String> {
        if self.app.visible_pane_count() == 0 {
            return Ok(true);
        }
        let studies = self.app.pane_studies(0);
        for study in studies {
            if let StudyStatus::Error(message) = &study.status {
                return Err(format!("study '{}' failed: {message}", study.name));
            }
        }
        Ok(studies
            .iter()
            .all(|study| study.status == StudyStatus::Ready))
    }
}

/// Runs the app-level benchmark on a real window + Direct3D 11 backend and returns the report.
///
/// # Errors
///
/// Returns a plain-language error when the window/device cannot be created, a worker never
/// finishes within the timeout, a study compute fails or the window is closed early.
pub fn run_bench_app(args: &BenchAppArgs) -> Result<BenchReport, String> {
    let started = Instant::now();
    let root = std::env::temp_dir().join(format!("ochart-bench-{}", std::process::id()));
    let workspace_dir = root.join("workspace");
    let datasets_dir = root.join("datasets");
    let result = run_bench_inner(args, &root, workspace_dir, datasets_dir, started);
    let _ = std::fs::remove_dir_all(&root);
    result
}

fn run_bench_inner(
    args: &BenchAppArgs,
    root: &std::path::Path,
    workspace_dir: PathBuf,
    datasets_dir: PathBuf,
    started: Instant,
) -> Result<BenchReport, String> {
    let _ = root;
    let bars_per_pane = args.bars();
    let panes = args.panes();
    let mut app = open_app(workspace_dir, datasets_dir, false, bars_per_pane)?;
    app.set_theme(AppThemeKind::Dark);
    if panes == 4 {
        app.set_layout_mode(LayoutMode::FourGrid);
    }
    let window_options =
        WindowOptions::overlapped("OChart app benchmark", args.width(), args.height());
    let window = WindowsWindow::create(&window_options)
        .map_err(|error| format!("window creation failed: {error}"))?;
    app.set_backend_name("Direct3D 11");
    let (client_w, client_h) = window.client_size();
    let dpi = window.dpi_scale();
    let backend = D3d11Backend::new(
        window.raw_handle(),
        client_w.max(1),
        client_h.max(1),
        args.vsync(),
    )
    .map_err(|error| format!("Direct3D 11 initialization failed: {error}"))?;
    let mut env = FrameEnv {
        window,
        app,
        backend,
        renderer: Renderer::new(),
        text: AppTextRasterizer::new(),
        clock: SystemClock::new(),
        size: (client_w.max(1), client_h.max(1)),
        dpi,
    };
    env.app.set_viewport(env.size.0, env.size.1, env.dpi);

    // Phase A: wait for demo data on every visible pane (rendering frames pumps the workers).
    let data_deadline = Instant::now() + Duration::from_secs(180);
    let empty: [InputEvent; 0] = [];
    let data_ready_ms;
    loop {
        let ready_now = env.sync_window()?;
        if ready_now {
            env.present_untimed(&empty)?;
        }
        if env.app.is_ready() {
            data_ready_ms = started.elapsed().as_secs_f64() * 1000.0;
            break;
        }
        if Instant::now() > data_deadline {
            return Err(format!(
                "timed out waiting for demo data (pending jobs {}, pane0 {:?})",
                env.app.pending_jobs(),
                env.app.pane_load_state(0)
            ));
        }
        std::thread::sleep(Duration::from_millis(2));
    }

    // Single-pane mode loads the three overlay studies through the app's StudyManager API and
    // waits for the study worker to finish computing them over all bars before measuring.
    let overlay_studies = if panes == 1 {
        for indicator_id in BENCH_OVERLAY_STUDIES {
            env.app.add_study_to_active(indicator_id);
        }
        BENCH_OVERLAY_STUDIES.len()
    } else {
        0
    };
    let studies_deadline = Instant::now() + Duration::from_secs(180);
    let studies_ready_ms;
    loop {
        let ready_now = env.sync_window()?;
        if ready_now {
            env.present_untimed(&empty)?;
        }
        if env.studies_ready()? {
            studies_ready_ms = started.elapsed().as_secs_f64() * 1000.0;
            break;
        }
        if Instant::now() > studies_deadline {
            return Err(String::from("timed out waiting for study computation"));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    // One presented frame with the complete chart marks the end of cold start
    // (process entry -> first frame presented with data and studies ready).
    let ready_now = env.sync_window()?;
    if ready_now {
        env.present_untimed(&empty)?;
    }
    let cold_start_ms = process_start().elapsed().as_secs_f64() * 1000.0;

    // Warm-up frames exercise the same pan/zoom path so glyph/pipeline caches are warm.
    for index in 0..BENCH_WARMUP_FRAMES {
        let ready_now = env.sync_window()?;
        if ready_now {
            let (cx, cy) = env.pane_centre();
            let events = pan_zoom_events(index, cx, cy);
            env.present_untimed(&events)?;
        }
        std::thread::sleep(Duration::from_millis(1));
    }

    // Measured frames.
    let frame_count = args.frames().max(1);
    let mut app_ms = Vec::with_capacity(frame_count);
    let mut render_ms = Vec::with_capacity(frame_count);
    let mut gpu_ms = Vec::with_capacity(frame_count);
    let mut total_ms = Vec::with_capacity(frame_count);
    let mut gap_ms = Vec::with_capacity(frame_count);
    let mut last_start: Option<Instant> = None;
    for index in 0..frame_count {
        let ready_now = env.sync_window()?;
        if !ready_now {
            return Err(String::from(
                "benchmark window was minimized during measurement",
            ));
        }
        let (cx, cy) = env.pane_centre();
        let events = pan_zoom_events(index, cx, cy);
        let now_ms = env.clock.now_ms();
        let frame_start = Instant::now();
        if let Some(previous) = last_start {
            gap_ms.push(frame_start.duration_since(previous).as_secs_f64() * 1000.0);
        }
        last_start = Some(frame_start);
        let output = env.app.frame(&events, now_ms, &mut env.text);
        let after_app = Instant::now();
        let draw = {
            let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut env.text));
            env.renderer.build_frame(
                &output.display_list,
                output.size.0.max(1),
                output.size.1.max(1),
                output.clear,
                &mut bridge,
            )
        };
        let after_render = Instant::now();
        env.backend
            .render(&draw)
            .map_err(|error| format!("Direct3D render failed: {error}"))?;
        env.backend
            .present()
            .map_err(|error| format!("Direct3D present failed: {error}"))?;
        let after_present = Instant::now();
        app_ms.push(after_app.duration_since(frame_start).as_secs_f64() * 1000.0);
        render_ms.push(after_render.duration_since(after_app).as_secs_f64() * 1000.0);
        gpu_ms.push(after_present.duration_since(after_render).as_secs_f64() * 1000.0);
        total_ms.push(after_present.duration_since(frame_start).as_secs_f64() * 1000.0);
    }
    let total_run_ms = started.elapsed().as_secs_f64() * 1000.0;

    // Working set is sampled right after the measured frames.
    let memory = process_memory_counters();
    let mib = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    let working_set_mb = memory.map_or(0.0, |m| mib(m.working_set_bytes));
    let peak_working_set_mb = memory.map_or(0.0, |m| mib(m.peak_working_set_bytes));
    let pagefile_mb = memory.map_or(0.0, |m| mib(m.pagefile_bytes));

    // Final frame: render, force GPU completion with a staging readback, optionally save PNG.
    let ready_now = env.sync_window()?;
    if !ready_now {
        return Err(String::from(
            "benchmark window was minimized before the final frame",
        ));
    }
    let (cx, cy) = env.pane_centre();
    let final_events = pan_zoom_events(frame_count, cx, cy);
    let now_ms = env.clock.now_ms();
    let output = env.app.frame(&final_events, now_ms, &mut env.text);
    let final_items = output.display_list.items.len();
    let draw: DrawFrame = {
        let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut env.text));
        env.renderer.build_frame(
            &output.display_list,
            output.size.0.max(1),
            output.size.1.max(1),
            output.clear,
            &mut bridge,
        )
    };
    let final_batches = draw.batches.len();
    let final_vertices: usize = draw.batches.iter().map(|batch| batch.vertices.len()).sum();
    let final_textures = draw.textures.len();
    env.backend
        .render(&draw)
        .map_err(|error| format!("Direct3D render failed: {error}"))?;
    let readback_started = Instant::now();
    let mut screenshot: Option<PathBuf> = None;
    let (readback_ok, readback_lit_pixels) = match env.backend.read_back_buffer_rgba() {
        Ok((width, height, rgba)) => {
            let lit = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0)
                .count();
            if let Some(path_text) = args.screenshot() {
                let path = PathBuf::from(path_text);
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    std::fs::create_dir_all(parent)
                        .map_err(|error| format!("cannot create screenshot directory: {error}"))?;
                }
                let png = ochart_render::encode_png(width, height, &rgba);
                std::fs::write(&path, png)
                    .map_err(|error| format!("cannot write screenshot: {error}"))?;
                screenshot = Some(path);
            }
            (true, lit)
        }
        Err(_) => (false, 0),
    };
    let readback_ms = readback_started.elapsed().as_secs_f64() * 1000.0;
    env.backend
        .present()
        .map_err(|error| format!("Direct3D present failed: {error}"))?;

    let report = BenchReport {
        panes,
        bars_per_pane,
        total_bars: bars_per_pane.saturating_mul(panes),
        studies: overlay_studies,
        frames: frame_count,
        warmup_frames: BENCH_WARMUP_FRAMES,
        width: env.size.0,
        height: env.size.1,
        dpi: env.dpi,
        vsync: args.vsync(),
        text_backend: env.text.backend_name().to_owned(),
        adapter: env.backend.backend_info().adapter.clone(),
        feature_level: env.backend.backend_info().feature_level.to_owned(),
        cold_start_ms,
        data_ready_ms,
        studies_ready_ms,
        total_run_ms,
        frame_app: TimingStats::from_samples(&app_ms),
        frame_render: TimingStats::from_samples(&render_ms),
        frame_gpu_submit: TimingStats::from_samples(&gpu_ms),
        frame_total: TimingStats::from_samples(&total_ms),
        frame_gap: TimingStats::from_samples(&gap_ms),
        working_set_mb,
        peak_working_set_mb,
        pagefile_mb,
        final_items,
        final_batches,
        final_vertices,
        final_textures,
        readback_ms,
        readback_ok,
        readback_lit_pixels,
        screenshot,
    };
    env.app.shutdown();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_stats_use_nearest_rank_percentiles() {
        let samples: Vec<f64> = (1..=100).map(|value| value as f64).collect();
        let stats = TimingStats::from_samples(&samples);
        assert!((stats.p50 - 50.0).abs() < 1e-9);
        assert!((stats.p95 - 95.0).abs() < 1e-9);
        assert!((stats.p99 - 99.0).abs() < 1e-9);
        assert!((stats.max - 100.0).abs() < 1e-9);
        assert!((stats.min - 1.0).abs() < 1e-9);
        assert!((stats.mean - 50.5).abs() < 1e-9);
        assert!(stats.line("x").starts_with("x_ms p50="));
        let empty = TimingStats::from_samples(&[]);
        assert_eq!(empty, TimingStats::default());
    }

    #[test]
    fn pan_zoom_events_are_deterministic_and_alternate() {
        let first = pan_zoom_events(0, 100.0, 100.0);
        assert_eq!(first.len(), 5);
        assert!(matches!(
            first[1],
            InputEvent::Wheel { delta_y, .. } if (delta_y - 45.0).abs() < 1e-6
        ));
        let late = pan_zoom_events(25, 100.0, 100.0);
        assert!(matches!(
            late[1],
            InputEvent::Wheel { delta_y, .. } if (delta_y + 45.0).abs() < 1e-6
        ));
        assert_eq!(pan_zoom_events(7, 1.0, 2.0), pan_zoom_events(7, 1.0, 2.0));
        let mut seen = std::collections::BTreeSet::new();
        for index in 0..40 {
            if let InputEvent::MouseMove { x, .. } = &pan_zoom_events(index, 50.0, 50.0)[3] {
                let dx = (*x - 50.0).round() as i32;
                seen.insert(dx);
            }
        }
        assert_eq!(seen.len(), 2, "drag pan alternates direction");
    }
}

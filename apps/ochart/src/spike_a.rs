//! M0 spike A: 100,000-candle Direct3D 11 renderer with pan, zoom, labels and benchmarks.

use std::fmt;
use std::time::{Duration, Instant};

use ochart_gfx_d3d11::{
    AxisTextures, CandleInstance, FrameRequest, GfxError, PixelRect, Renderer, TextureUpload,
};
use ochart_platform_windows::{NativeWindow, WindowEvent, WindowOptions};
use ochart_text_directwrite::{LabelRenderer, TextAlign, TextCanvas, TextError, TextLabel};

use crate::cli::SpikeAArgs;

/// Number of synthetic candles drawn by spike A.
pub const SPIKE_CANDLE_COUNT: usize = 100_000;
/// Fixed seed for the deterministic synthetic candle series.
pub const SPIKE_SEED: u64 = 0x0C4A_2026_0000_0001;

const FONT_SIZE_DIP: f32 = 13.0;
// 0x00RRGGBB values shared with the renderer clear color and DirectWrite strip background.
const BACKGROUND_RGB: u32 = 0x0012_1820;
const TEXT_RGB: u32 = 0x00d1_d4dc;
const AXIS_WIDTH_DIP: f32 = 76.0;
const TIME_STRIP_HEIGHT_DIP: f32 = 28.0;
const MIN_VISIBLE_CANDLES: f32 = 8.0;
const WHEEL_ZOOM_BASE: f32 = 0.86;
const VK_ESCAPE: u16 = 0x1b;

/// Errors raised while running the spike A renderer.
#[derive(Debug)]
pub enum SpikeError {
    /// The native window could not be created or pumped.
    Window(String),
    /// DirectWrite label rendering failed.
    Text(TextError),
    /// Direct3D 11 rendering or device recovery failed.
    Graphics(GfxError),
    /// A spike-level invariant failed.
    Message(String),
}

impl fmt::Display for SpikeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Window(message) => write!(formatter, "window error: {message}"),
            Self::Text(error) => write!(formatter, "label error: {error}"),
            Self::Graphics(error) => write!(formatter, "graphics error: {error}"),
            Self::Message(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for SpikeError {}

impl From<TextError> for SpikeError {
    fn from(error: TextError) -> Self {
        Self::Text(error)
    }
}

impl From<GfxError> for SpikeError {
    fn from(error: GfxError) -> Self {
        Self::Graphics(error)
    }
}

/// Runs the interactive or benchmark spike A window until exit.
pub fn run_spike_a(args: &SpikeAArgs) -> Result<(), SpikeError> {
    let candles = synthetic_candles(SPIKE_CANDLE_COUNT, SPIKE_SEED);
    let options = if args.benchmark() {
        WindowOptions::popup(
            "OChart M0 spike A benchmark - 100,000 synthetic candles",
            args.width(),
            args.height(),
        )
    } else {
        WindowOptions::overlapped(
            "OChart M0 spike A - 100,000 synthetic candles | wheel zoom, drag pan, Esc quit",
            args.width(),
            args.height(),
        )
    };
    let mut window =
        NativeWindow::create(&options).map_err(|error| SpikeError::Window(error.to_string()))?;
    let dpi_scale = window.dpi_scale();
    let (mut width, mut height) = window.client_size();
    let mut renderer = Renderer::new(window.raw_handle(), width.max(1), height.max(1))?;
    renderer.set_candles(&candles)?;
    let mut label_renderer = LabelRenderer::new("Segoe UI", dpi_scale)?;

    let mut camera = Camera::fit_all(candles.len());
    camera.auto_scale(&candles);
    let mut price_canvas: Option<TextCanvas> = None;
    let mut time_canvas: Option<TextCanvas> = None;
    let mut horizontal_grid: Vec<f32> = Vec::with_capacity(16);
    let mut vertical_grid: Vec<f32> = Vec::with_capacity(16);
    let mut drag_anchor: Option<(i32, i32)> = None;
    let mut frame_index = 0usize;
    let mut recorder = TimingRecorder::new();
    let mut recovered_frames = 0usize;
    let mut previous_start: Option<Instant> = None;
    let target_frames = args.frames();
    let max_frames = args.benchmark().then_some(target_frames);
    let sync_interval = if args.benchmark() {
        u32::from(args.vsync())
    } else {
        1
    };

    loop {
        let frame_start = Instant::now();
        let event_layout = layout_for(width, height, dpi_scale);
        let mut quit = false;
        for event in window.pump_events() {
            match event {
                WindowEvent::Resize { .. } => {
                    // The current client size is re-queried after event processing below.
                }
                WindowEvent::CloseRequested => quit = true,
                WindowEvent::KeyDown { key } if key == VK_ESCAPE => quit = true,
                WindowEvent::Wheel { delta, x, y } => {
                    if let Some(layout) = event_layout
                        && point_in_rect(x, y, layout.plot)
                    {
                        camera.zoom_at(x as f32, layout.plot, delta as f32);
                        camera.auto_scale(&candles);
                    }
                }
                WindowEvent::PointerDown { x, y } => {
                    if let Some(layout) = event_layout
                        && point_in_rect(x, y, layout.plot)
                    {
                        drag_anchor = Some((x, y));
                    }
                }
                WindowEvent::PointerMove { x, y, left_button } => {
                    if left_button {
                        if let (Some((last_x, _)), Some(layout)) = (drag_anchor, event_layout) {
                            camera.pan_by_pixels((x - last_x) as f32, layout.plot);
                            camera.auto_scale(&candles);
                            drag_anchor = Some((x, y));
                        }
                    } else {
                        drag_anchor = None;
                    }
                }
                WindowEvent::PointerUp { .. } => drag_anchor = None,
                _ => {}
            }
        }
        if quit {
            break;
        }

        let (actual_width, actual_height) = window.client_size();
        width = actual_width;
        height = actual_height;
        if width == 0 || height == 0 {
            // Minimized windows stop receiving a client area; avoid spinning at full CPU.
            std::thread::sleep(Duration::from_millis(8));
            continue;
        }
        if renderer.size() != (width, height) {
            match renderer.resize(width, height) {
                Ok(()) => {}
                Err(error) if error.is_device_lost() => {
                    eprintln!("spike-a: device lost during resize ({error}); rebuilding renderer");
                    let mut rebuilt = renderer.recover()?;
                    rebuilt.resize(width, height)?;
                    renderer = rebuilt;
                    recovered_frames += 1;
                    previous_start = None;
                }
                Err(error) => return Err(error.into()),
            }
        }
        let Some(layout) = layout_for(width, height, dpi_scale) else {
            if args.benchmark() {
                return Err(SpikeError::Message(format!(
                    "benchmark window {width}x{height} is too small for plot and axis strips"
                )));
            }
            std::thread::sleep(Duration::from_millis(8));
            continue;
        };

        if args.benchmark() {
            animate_camera(
                &mut camera,
                frame_index,
                target_frames.max(1),
                layout.plot,
                &candles,
            );
        }

        if price_canvas.as_ref().is_none_or(|canvas| {
            canvas.width() != layout.price_strip.width
                || canvas.height() != layout.price_strip.height
        }) {
            price_canvas = Some(TextCanvas::new(
                layout.price_strip.width,
                layout.price_strip.height,
            ));
        }
        if time_canvas.as_ref().is_none_or(|canvas| {
            canvas.width() != layout.time_strip.width || canvas.height() != layout.time_strip.height
        }) {
            time_canvas = Some(TextCanvas::new(
                layout.time_strip.width,
                layout.time_strip.height,
            ));
        }
        let (Some(price_canvas), Some(time_canvas)) = (price_canvas.as_mut(), time_canvas.as_mut())
        else {
            return Err(SpikeError::Message(
                "axis canvases were not initialized".to_owned(),
            ));
        };

        let axes_start = Instant::now();
        prepare_axes(
            &camera,
            &layout,
            &mut label_renderer,
            price_canvas,
            time_canvas,
            &mut horizontal_grid,
            &mut vertical_grid,
        )?;
        let axes_ms = axes_start.elapsed().as_secs_f64() * 1000.0;
        let upload_start = Instant::now();
        renderer.update_axis_textures(&AxisTextures {
            price: TextureUpload {
                pixels: price_canvas.pixels(),
                width: price_canvas.width(),
                height: price_canvas.height(),
            },
            time: TextureUpload {
                pixels: time_canvas.pixels(),
                width: time_canvas.width(),
                height: time_canvas.height(),
            },
        })?;
        let upload_ms = upload_start.elapsed().as_secs_f64() * 1000.0;

        let request = FrameRequest {
            plot: layout.plot,
            price_strip: layout.price_strip,
            time_strip: layout.time_strip,
            x_range: camera.x_range(),
            y_range: camera.y_range(),
            vertical_grid_pixels: &vertical_grid,
            horizontal_grid_pixels: &horizontal_grid,
            sync_interval,
        };
        let mut recovery_frame = false;
        let render_start = Instant::now();
        match renderer.render(&request) {
            Ok(()) => {}
            Err(error) if error.is_device_lost() => {
                eprintln!("spike-a: device lost ({error}); rebuilding renderer");
                renderer = renderer.recover()?;
                recovered_frames += 1;
                recovery_frame = true;
            }
            Err(error) => return Err(error.into()),
        }
        let render_ms = render_start.elapsed().as_secs_f64() * 1000.0;
        if !recovery_frame && args.simulate_device_loss_at() == Some(frame_index) {
            renderer = renderer.recover().map_err(|error| {
                SpikeError::Message(format!(
                    "recovery after simulated device loss failed: {error}"
                ))
            })?;
            recovered_frames += 1;
            recovery_frame = true;
            eprintln!(
                "spike-a: simulated device loss at frame {frame_index}; renderer rebuilt and recovered"
            );
        }

        if recovery_frame {
            // A recovery boundary is excluded from steady-state frame and gap timings.
            previous_start = None;
        } else {
            let elapsed_ms = frame_start.elapsed().as_secs_f64() * 1000.0;
            recorder.record_frame(elapsed_ms);
            recorder.record_phases(axes_ms, upload_ms, render_ms);
            if let Some(previous) = previous_start {
                recorder.record_gap(frame_start.duration_since(previous).as_secs_f64() * 1000.0);
            }
            previous_start = Some(frame_start);
        }
        frame_index += 1;
        if let Some(max_frames) = max_frames
            && frame_index >= max_frames
        {
            break;
        }
    }

    if args.benchmark() {
        let summary = recorder.summary();
        if summary.frames == 0 {
            return Err(SpikeError::Message(
                "benchmark measured fewer than one frame; increase --frames".to_owned(),
            ));
        }
        print_benchmark_report(
            args,
            &renderer,
            &recorder.summary(),
            sync_interval,
            dpi_scale,
            recovered_frames,
        );
    }
    Ok(())
}

fn point_in_rect(x: i32, y: i32, rect: PixelRect) -> bool {
    x >= rect.x as i32 && y >= rect.y as i32 && x < rect.right() as i32 && y < rect.bottom() as i32
}

fn print_benchmark_report(
    args: &SpikeAArgs,
    renderer: &Renderer,
    summary: &TimingSummary,
    sync_interval: u32,
    dpi_scale: f32,
    recovered_frames: usize,
) {
    let info = renderer.backend_info();
    let (width, height) = renderer.size();
    let frame_budget_ok = summary.frame_p95_ms <= 16.7;
    let gap_budget_ok = summary.gap_p95_ms <= 50.0;
    println!("OChart M0 spike A benchmark");
    println!("adapter: {}", info.adapter);
    println!("feature_level: {}", info.feature_level);
    println!(
        "shaders: embedded HLSL compiled at runtime via d3dcompiler_47.dll (strict + opt3 + warnings-as-errors), {} bytecode bytes",
        info.shader_bytes
    );
    println!(
        "candles: {SPIKE_CANDLE_COUNT} instanced (12 vertices/candle, one DrawInstanced call, every instance submitted every frame)"
    );
    println!("resolution: {width}x{height}");
    println!("dpi_scale: {dpi_scale:.2}");
    println!(
        "present_mode: {}",
        if sync_interval == 0 {
            "uncapped (sync interval 0, GPU event synced per frame)"
        } else {
            "vsync (sync interval 1)"
        }
    );
    println!("frames_requested: {}", args.frames());
    println!("frames_measured: {}", summary.frames);
    println!(
        "frame_ms: p50={:.3} p95={:.3} p99={:.3} max={:.3}",
        summary.frame_p50_ms, summary.frame_p95_ms, summary.frame_p99_ms, summary.frame_max_ms
    );
    println!(
        "gap_ms: p50={:.3} p95={:.3} p99={:.3} max={:.3}",
        summary.gap_p50_ms, summary.gap_p95_ms, summary.gap_p99_ms, summary.gap_max_ms
    );
    println!(
        "phases_ms: labels p50={:.3} p95={:.3}; upload p50={:.3} p95={:.3}; gpu_present p50={:.3} p95={:.3}",
        summary.axes_p50_ms,
        summary.axes_p95_ms,
        summary.upload_p50_ms,
        summary.upload_p95_ms,
        summary.render_p50_ms,
        summary.render_p95_ms
    );
    println!("budget: frame_p95<=16.7ms={frame_budget_ok}, gap_p95<=50ms={gap_budget_ok}");
    println!("device_losses_recovered: {recovered_frames}");
    match args.simulate_device_loss_at() {
        Some(frame) => println!("simulated_device_loss_at: {frame}"),
        None => println!("simulated_device_loss_at: none"),
    }
}

/// Deterministic splitmix64 generator used only for synthetic spike data.
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn next_unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }
}

/// Generates a bounded, mean-reverting synthetic OHLC series with deterministic noise.
fn synthetic_candles(count: usize, seed: u64) -> Vec<CandleInstance> {
    let mut random = SplitMix64::new(seed);
    let mut candles = Vec::with_capacity(count);
    let mut previous_close = 1_000.0_f64;
    let denominator = count.max(1) as f64;
    let tau = std::f64::consts::TAU;
    for index in 0..count {
        let t = index as f64 / denominator;
        let fair = 1_000.0
            + 260.0 * (t * tau * 1.35).sin()
            + 140.0 * (t * tau * 3.1 + 0.7).sin()
            + 520.0 * t
            + 60.0 * (t * tau * 11.0).sin();
        let noise = (random.next_unit() - 0.5) * 2.0 * 3.2;
        let pull = (fair - previous_close) * 0.012;
        let open = previous_close;
        let close = (open + pull + noise).max(5.0);
        let body_high = open.max(close);
        let body_low = open.min(close);
        let body_range = (close - open).abs().max(open * 0.0015);
        let upper = body_high + random.next_unit() * body_range * 1.4 + open * 0.0004;
        let lower = (body_low - random.next_unit() * body_range * 1.4 - open * 0.0004).max(0.5);

        let open_f = open as f32;
        let close_f = close as f32;
        let high_f = (upper as f32).max(open_f).max(close_f);
        let low_f = (lower as f32).min(open_f).min(close_f);
        candles.push(CandleInstance {
            index: index as f32,
            open: open_f,
            high: high_f,
            low: low_f,
            close: close_f,
        });
        previous_close = close;
    }
    candles
}

/// Camera and auto-scaled price range for the spike chart.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Camera {
    x_min: f32,
    x_max: f32,
    y_min: f32,
    y_max: f32,
    count: usize,
}

impl Camera {
    fn fit_all(count: usize) -> Self {
        let count = count.max(1);
        Self {
            x_min: 0.0,
            x_max: count as f32,
            y_min: 0.0,
            y_max: 1.0,
            count,
        }
    }

    fn span(&self) -> f32 {
        self.x_max - self.x_min
    }

    fn x_range(&self) -> [f32; 2] {
        [self.x_min, self.x_max]
    }

    fn y_range(&self) -> [f32; 2] {
        [self.y_min, self.y_max]
    }

    fn zoom_at(&mut self, pixel_x: f32, plot: PixelRect, wheel_delta: f32) {
        if plot.width == 0 || !pixel_x.is_finite() || !wheel_delta.is_finite() || wheel_delta == 0.0
        {
            return;
        }
        let steps = (wheel_delta / 120.0).clamp(-12.0, 12.0);
        let factor = WHEEL_ZOOM_BASE.powf(steps);
        let ratio = ((pixel_x - plot.x as f32) / plot.width as f32).clamp(0.0, 1.0);
        let anchor = self.x_min + ratio * self.span();
        let count_f = self.count as f32;
        let min_span = MIN_VISIBLE_CANDLES.min(count_f).max(1.0);
        let new_span = (self.span() * factor).clamp(min_span, count_f);
        let new_min = (anchor - ratio * new_span).clamp(0.0, (count_f - new_span).max(0.0));
        self.x_min = new_min;
        self.x_max = new_min + new_span;
    }

    fn pan_by_pixels(&mut self, dx: f32, plot: PixelRect) {
        if plot.width == 0 || !dx.is_finite() {
            return;
        }
        let span = self.span();
        let shift = -dx / plot.width as f32 * span;
        let max_min = (self.count as f32 - span).max(0.0);
        self.x_min = (self.x_min + shift).clamp(0.0, max_min);
        self.x_max = self.x_min + span;
    }

    fn auto_scale(&mut self, candles: &[CandleInstance]) {
        if candles.is_empty() {
            self.y_min = 0.0;
            self.y_max = 1.0;
            return;
        }
        let last_index = (candles.len() - 1) as isize;
        let start = (self.x_min.floor() as isize).clamp(0, last_index) as usize;
        let end_exclusive = (self.x_max.ceil() as isize).clamp(0, candles.len() as isize) as usize;
        let end_exclusive = end_exclusive.max(start + 1).min(candles.len());
        let mut low = f32::INFINITY;
        let mut high = f32::NEG_INFINITY;
        for candle in &candles[start..end_exclusive] {
            low = low.min(candle.low);
            high = high.max(candle.high);
        }
        if !low.is_finite() || !high.is_finite() {
            self.y_min = 0.0;
            self.y_max = 1.0;
            return;
        }
        let mut span = high - low;
        if span <= 1e-4 {
            span = high.abs().max(1.0) * 0.01;
        }
        let padding = span * 0.06;
        self.y_min = low - padding;
        self.y_max = high + padding;
    }

    fn price_to_y(&self, price: f32, plot: PixelRect) -> f32 {
        let span = (self.y_max - self.y_min).max(1e-9);
        plot.y as f32 + (self.y_max - price) / span * plot.height as f32
    }

    fn x_to_pixel(&self, logical_x: f32, plot: PixelRect) -> f32 {
        let span = self.span().max(1e-9);
        plot.x as f32 + (logical_x - self.x_min) / span * plot.width as f32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    plot: PixelRect,
    price_strip: PixelRect,
    time_strip: PixelRect,
}

fn layout_for(width: u32, height: u32, dpi_scale: f32) -> Option<Layout> {
    let scale = if dpi_scale.is_finite() && dpi_scale > 0.0 {
        dpi_scale
    } else {
        1.0
    };
    let axis_width = (AXIS_WIDTH_DIP * scale).round().max(48.0) as u32;
    let time_height = (TIME_STRIP_HEIGHT_DIP * scale).round().max(22.0) as u32;
    if width <= axis_width.saturating_add(32) || height <= time_height.saturating_add(32) {
        return None;
    }
    let plot_width = width - axis_width;
    let plot_height = height - time_height;
    Some(Layout {
        plot: PixelRect {
            x: 0,
            y: 0,
            width: plot_width,
            height: plot_height,
        },
        price_strip: PixelRect {
            x: plot_width,
            y: 0,
            width: axis_width,
            height: plot_height,
        },
        time_strip: PixelRect {
            x: 0,
            y: plot_height,
            width: plot_width,
            height: time_height,
        },
    })
}

fn nice_step(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    let exponent = raw.log10().floor();
    let base = 10.0_f64.powf(exponent);
    let fraction = raw / base;
    let nice = if fraction <= 1.0 {
        1.0
    } else if fraction <= 2.0 {
        2.0
    } else if fraction <= 2.5 {
        2.5
    } else if fraction <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * base
}

fn nice_integer_step(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 1.0 {
        return 1.0;
    }
    let exponent = raw.log10().floor();
    let base = 10.0_f64.powf(exponent);
    let fraction = raw / base;
    let nice = if fraction <= 1.0 {
        1.0
    } else if fraction <= 2.0 {
        2.0
    } else if fraction <= 5.0 {
        5.0
    } else {
        10.0
    };
    (nice * base).max(1.0).round()
}

fn price_tick_values(y_min: f32, y_max: f32, plot_height: u32) -> Vec<f64> {
    let range = f64::from(y_max) - f64::from(y_min);
    if !range.is_finite() || range <= 0.0 {
        return Vec::new();
    }
    let target = (f64::from(plot_height) / 80.0).round().clamp(2.0, 8.0);
    let step = nice_step(range / target);
    let first_multiple = (f64::from(y_min) / step).ceil();
    if !first_multiple.is_finite() {
        return Vec::new();
    }
    let mut ticks = Vec::new();
    for index in 0..64 {
        let value = (first_multiple + f64::from(index)) * step;
        if value > f64::from(y_max) + step * 1e-9 {
            break;
        }
        if value >= f64::from(y_min) - step * 1e-9 {
            ticks.push(value);
        }
    }
    ticks
}

fn time_tick_values(x_min: f32, x_max: f32, plot_width: u32) -> (Vec<f64>, f64) {
    let range = f64::from(x_max) - f64::from(x_min);
    if !range.is_finite() || range <= 0.0 {
        return (Vec::new(), 1.0);
    }
    let target = (f64::from(plot_width) / 110.0).round().clamp(2.0, 12.0);
    let step = nice_integer_step(range / target);
    let first_multiple = (f64::from(x_min) / step).ceil().max(0.0);
    let mut ticks = Vec::new();
    for index in 0..64 {
        let value = (first_multiple + f64::from(index)) * step;
        if value > f64::from(x_max) + step * 1e-9 {
            break;
        }
        if value >= f64::from(x_min) - step * 1e-9 {
            ticks.push(value);
        }
    }
    (ticks, step)
}

fn month_day(day_index: u64) -> (u32, u32) {
    const MONTH_LENGTHS: [u64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let days_in_year: u64 = 365;
    let mut remaining = day_index % days_in_year;
    for (month, length) in (1u32..).zip(MONTH_LENGTHS) {
        if remaining < length {
            return (month, remaining as u32 + 1);
        }
        remaining -= length;
    }
    (12, 31)
}

fn format_bar_time(bar_index: f64, daily: bool) -> String {
    let minutes = bar_index.max(0.0).round() as u64;
    let day = minutes / 1_440;
    let minute_of_day = minutes % 1_440;
    if daily {
        let (month, day_of_month) = month_day(day);
        format!("{month:02}-{day_of_month:02}")
    } else {
        format!("{:02}:{:02}", minute_of_day / 60, minute_of_day % 60)
    }
}

fn prepare_axes(
    camera: &Camera,
    layout: &Layout,
    label_renderer: &mut LabelRenderer,
    price_canvas: &mut TextCanvas,
    time_canvas: &mut TextCanvas,
    horizontal_grid: &mut Vec<f32>,
    vertical_grid: &mut Vec<f32>,
) -> Result<(), TextError> {
    horizontal_grid.clear();
    vertical_grid.clear();
    let scale = label_renderer.pixels_per_dip();

    let price_entries: Vec<(String, f32)> =
        price_tick_values(camera.y_min, camera.y_max, layout.plot.height)
            .into_iter()
            .filter_map(|tick| {
                let y = camera.price_to_y(tick as f32, layout.plot);
                let in_plot = y >= layout.plot.y as f32 && y <= layout.plot.bottom() as f32;
                if !in_plot {
                    return None;
                }
                horizontal_grid.push(y);
                let min_y = 10.0 * scale;
                let max_y = (layout.price_strip.height as f32 - 10.0 * scale).max(min_y);
                let label_y = (y - layout.price_strip.y as f32).clamp(min_y, max_y);
                Some((format!("{tick:.2}"), label_y))
            })
            .collect();
    let labels: Vec<TextLabel<'_>> = price_entries
        .iter()
        .map(|(text, anchor_y)| TextLabel {
            text: text.as_str(),
            anchor_x: 8.0 * scale,
            anchor_y: *anchor_y,
            color: TEXT_RGB,
            align: TextAlign::Left,
        })
        .collect();
    label_renderer.render_labels(price_canvas, BACKGROUND_RGB, FONT_SIZE_DIP, &labels)?;
    drop(labels);

    let (time_ticks, step) = time_tick_values(camera.x_min, camera.x_max, layout.plot.width);
    let daily = step >= 1_440.0;
    let edge_margin = 36.0 * scale;
    let time_entries: Vec<(String, f32)> = time_ticks
        .into_iter()
        .filter_map(|tick| {
            let x = camera.x_to_pixel(tick as f32, layout.plot);
            let in_label_band = x >= layout.plot.x as f32 + edge_margin
                && x <= layout.plot.right() as f32 - edge_margin;
            if !in_label_band {
                return None;
            }
            vertical_grid.push(x);
            Some((format_bar_time(tick, daily), x - layout.time_strip.x as f32))
        })
        .collect();
    let labels: Vec<TextLabel<'_>> = time_entries
        .iter()
        .map(|(text, anchor_x)| TextLabel {
            text: text.as_str(),
            anchor_x: *anchor_x,
            anchor_y: layout.time_strip.height as f32 * 0.5,
            color: TEXT_RGB,
            align: TextAlign::Center,
        })
        .collect();
    label_renderer.render_labels(time_canvas, BACKGROUND_RGB, FONT_SIZE_DIP, &labels)?;
    Ok(())
}

fn animate_camera(
    camera: &mut Camera,
    frame: usize,
    frames: usize,
    plot: PixelRect,
    candles: &[CandleInstance],
) {
    if frames > 2 {
        let half = frames / 2;
        let wheel = if frame < half {
            24.0
        } else if frame > half + 2 {
            -24.0
        } else {
            0.0
        };
        if wheel != 0.0 {
            let phase = frame as f32 / frames as f32;
            let cursor = plot.x as f32
                + plot.width as f32 * (0.5 + 0.35 * (phase * std::f32::consts::TAU * 1.5).sin());
            camera.zoom_at(cursor, plot, wheel);
        }
        let pan_pixels = (frame as f32 * 0.37).sin() * 2.5;
        camera.pan_by_pixels(pan_pixels, plot);
    }
    camera.auto_scale(candles);
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct TimingSummary {
    frames: usize,
    frame_p50_ms: f64,
    frame_p95_ms: f64,
    frame_p99_ms: f64,
    frame_max_ms: f64,
    gap_p50_ms: f64,
    gap_p95_ms: f64,
    gap_p99_ms: f64,
    gap_max_ms: f64,
    axes_p50_ms: f64,
    axes_p95_ms: f64,
    upload_p50_ms: f64,
    upload_p95_ms: f64,
    render_p50_ms: f64,
    render_p95_ms: f64,
}

#[derive(Debug, Default)]
struct TimingRecorder {
    frame_ms: Vec<f64>,
    gap_ms: Vec<f64>,
    axes_ms: Vec<f64>,
    upload_ms: Vec<f64>,
    render_ms: Vec<f64>,
}

impl TimingRecorder {
    fn new() -> Self {
        Self::default()
    }

    fn record_frame(&mut self, milliseconds: f64) {
        if milliseconds.is_finite() && milliseconds >= 0.0 {
            self.frame_ms.push(milliseconds);
        }
    }

    fn record_gap(&mut self, milliseconds: f64) {
        if milliseconds.is_finite() && milliseconds >= 0.0 {
            self.gap_ms.push(milliseconds);
        }
    }

    fn record_phases(&mut self, axes_ms: f64, upload_ms: f64, render_ms: f64) {
        for (values, value) in [
            (&mut self.axes_ms, axes_ms),
            (&mut self.upload_ms, upload_ms),
            (&mut self.render_ms, render_ms),
        ] {
            if value.is_finite() && value >= 0.0 {
                values.push(value);
            }
        }
    }

    fn summary(&self) -> TimingSummary {
        let frames = sorted(&self.frame_ms);
        let gaps = sorted(&self.gap_ms);
        let axes = sorted(&self.axes_ms);
        let upload = sorted(&self.upload_ms);
        let render = sorted(&self.render_ms);
        TimingSummary {
            frames: frames.len(),
            frame_p50_ms: percentile(&frames, 50.0),
            frame_p95_ms: percentile(&frames, 95.0),
            frame_p99_ms: percentile(&frames, 99.0),
            frame_max_ms: frames.last().copied().unwrap_or(0.0),
            gap_p50_ms: percentile(&gaps, 50.0),
            gap_p95_ms: percentile(&gaps, 95.0),
            gap_p99_ms: percentile(&gaps, 99.0),
            gap_max_ms: gaps.last().copied().unwrap_or(0.0),
            axes_p50_ms: percentile(&axes, 50.0),
            axes_p95_ms: percentile(&axes, 95.0),
            upload_p50_ms: percentile(&upload, 50.0),
            upload_p95_ms: percentile(&upload, 95.0),
            render_p50_ms: percentile(&render, 50.0),
            render_p95_ms: percentile(&render, 95.0),
        }
    }
}

fn sorted(values: &[f64]) -> Vec<f64> {
    let mut copy = values.to_vec();
    copy.sort_by(f64::total_cmp);
    copy
}

fn percentile(sorted_values: &[f64], percentile: f64) -> f64 {
    if sorted_values.is_empty() {
        return 0.0;
    }
    let count = sorted_values.len();
    let rank = ((percentile.clamp(0.0, 100.0) / 100.0) * count as f64).ceil() as usize;
    let index = rank.saturating_sub(1).min(count - 1);
    sorted_values[index]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot() -> PixelRect {
        PixelRect {
            x: 0,
            y: 0,
            width: 1_000,
            height: 500,
        }
    }

    fn approx(left: f32, right: f32) {
        assert!(
            (left - right).abs() < 1e-2,
            "expected {left} to be approximately {right}"
        );
    }

    #[test]
    fn synthetic_series_is_deterministic_and_well_formed() {
        let first = synthetic_candles(SPIKE_CANDLE_COUNT, SPIKE_SEED);
        let second = synthetic_candles(SPIKE_CANDLE_COUNT, SPIKE_SEED);
        assert_eq!(first.len(), 100_000);
        assert_eq!(first.first(), second.first());
        assert_eq!(first.last(), second.last());
        for (index, candle) in first.iter().enumerate() {
            assert_eq!(candle.index, index as f32);
            assert!(candle.open.is_finite());
            assert!(candle.high.is_finite());
            assert!(candle.low.is_finite());
            assert!(candle.close.is_finite());
            assert!(candle.low > 0.0);
            assert!(candle.high >= candle.open.max(candle.close));
            assert!(candle.low <= candle.open.min(candle.close));
        }
        let different = synthetic_candles(16, SPIKE_SEED + 1);
        let baseline = synthetic_candles(16, SPIKE_SEED);
        assert_ne!(different, baseline);
    }

    #[test]
    fn zoom_keeps_the_cursor_anchor_and_clamps_at_bounds() {
        let candles = synthetic_candles(2_000, SPIKE_SEED);
        let mut camera = Camera::fit_all(candles.len());
        camera.auto_scale(&candles);
        let plot = plot();
        let cursor = 250.0_f32;
        let ratio = cursor / plot.width as f32;
        let before = camera.x_min + ratio * camera.span();
        camera.zoom_at(cursor, plot, 120.0);
        let after = camera.x_min + ratio * camera.span();
        approx(before, after);
        assert!(camera.span() < 2_000.0);
        assert!(camera.x_min >= 0.0);
        assert!(camera.x_max <= 2_000.0);

        for _ in 0..200 {
            camera.zoom_at(cursor, plot, 120.0);
        }
        approx(camera.span(), MIN_VISIBLE_CANDLES);
        for _ in 0..400 {
            camera.zoom_at(cursor, plot, -120.0);
        }
        approx(camera.x_min, 0.0);
        approx(camera.x_max, 2_000.0);
    }

    #[test]
    fn pan_moves_with_the_drag_and_clamps() {
        let candles = synthetic_candles(2_000, SPIKE_SEED);
        let mut camera = Camera::fit_all(candles.len());
        let plot = plot();
        camera.zoom_at(500.0, plot, 960.0);
        camera.x_min = 400.0;
        camera.x_max = 900.0;
        camera.pan_by_pixels(100.0, plot);
        approx(camera.x_min, 350.0);
        approx(camera.x_max, 850.0);
        camera.pan_by_pixels(-10_000.0, plot);
        approx(camera.x_min, 1_500.0);
        approx(camera.x_max, 2_000.0);
        camera.pan_by_pixels(10_000.0, plot);
        approx(camera.x_min, 0.0);
        approx(camera.x_max, 500.0);
    }

    #[test]
    fn auto_scale_covers_visible_candles_and_handles_flat_windows() {
        let candles = synthetic_candles(1_000, SPIKE_SEED);
        let mut camera = Camera::fit_all(candles.len());
        camera.auto_scale(&candles);
        let all_low = candles.iter().map(|c| c.low).fold(f32::INFINITY, f32::min);
        let all_high = candles
            .iter()
            .map(|c| c.high)
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(camera.y_min < all_low);
        assert!(camera.y_max > all_high);
        assert!(camera.y_max > camera.y_min);

        camera.x_min = 10.0;
        camera.x_max = 12.0;
        camera.auto_scale(&candles[10..12]);
        let flat = vec![
            CandleInstance {
                index: 0.0,
                open: 50.0,
                high: 50.0,
                low: 50.0,
                close: 50.0,
            };
            4
        ];
        camera.x_min = 0.0;
        camera.x_max = 4.0;
        camera.auto_scale(&flat);
        assert!(camera.y_min < 50.0 && camera.y_max > 50.0);
    }

    #[test]
    fn ticks_stay_inside_ranges_and_format_times() {
        let prices = price_tick_values(90.0, 110.0, 500);
        assert!(prices.len() >= 2);
        assert!(prices.windows(2).all(|pair| pair[1] > pair[0]));
        assert!(prices.iter().all(|value| (90.0..=110.0).contains(value)));

        let (ticks, step) = time_tick_values(0.0, 10_000.0, 900);
        assert!(step >= 1.0);
        assert_eq!(step.fract(), 0.0);
        assert!(!ticks.is_empty());
        assert!(ticks.iter().all(|value| (0.0..=10_000.0).contains(value)));

        assert_eq!(format_bar_time(0.0, false), "00:00");
        assert_eq!(format_bar_time(1_439.0, false), "23:59");
        assert_eq!(format_bar_time(0.0, true), "01-01");
        assert_eq!(format_bar_time(1_440.0, true), "01-02");
        assert_eq!(format_bar_time(31.0 * 1_440.0 + 5.0, true), "02-01");
    }

    #[test]
    fn layout_reserves_axis_strips_and_scales_with_dpi() {
        let layout = layout_for(1_000, 600, 1.0).expect("layout fits");
        assert_eq!(
            layout.plot,
            PixelRect {
                x: 0,
                y: 0,
                width: 924,
                height: 572
            }
        );
        assert_eq!(
            layout.price_strip,
            PixelRect {
                x: 924,
                y: 0,
                width: 76,
                height: 572
            }
        );
        assert_eq!(
            layout.time_strip,
            PixelRect {
                x: 0,
                y: 572,
                width: 924,
                height: 28
            }
        );
        assert!(layout_for(100, 100, 1.0).is_none());

        let scaled = layout_for(1_920, 1_080, 1.5).expect("scaled layout fits");
        assert_eq!(scaled.price_strip.width, 114);
        assert_eq!(scaled.time_strip.height, 42);
        assert_eq!(scaled.plot.width, 1_806);
        assert_eq!(scaled.plot.height, 1_038);
    }

    #[test]
    fn timing_summary_uses_nearest_rank_percentiles() {
        let mut recorder = TimingRecorder::new();
        for value in 1..=100 {
            recorder.record_frame(f64::from(value));
            recorder.record_gap(f64::from(value + 1));
            recorder.record_phases(f64::from(value), 0.5, 0.25);
        }
        recorder.record_frame(f64::NAN);
        recorder.record_gap(-1.0);
        let summary = recorder.summary();
        assert_eq!(summary.frames, 100);
        assert_eq!(summary.frame_p50_ms, 50.0);
        assert_eq!(summary.frame_p95_ms, 95.0);
        assert_eq!(summary.frame_p99_ms, 99.0);
        assert_eq!(summary.frame_max_ms, 100.0);
        assert_eq!(summary.gap_p50_ms, 51.0);
        assert_eq!(summary.gap_p95_ms, 96.0);
        assert_eq!(summary.gap_max_ms, 101.0);
        assert_eq!(summary.axes_p50_ms, 50.0);
        assert_eq!(summary.axes_p95_ms, 95.0);
        assert_eq!(summary.upload_p95_ms, 0.5);
        assert_eq!(summary.render_p95_ms, 0.25);
        assert_eq!(TimingRecorder::new().summary(), TimingSummary::default());
    }
}

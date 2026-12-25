//! Opt-in GPU smoke and submission-timing test for [`ochart_gfx_d3d11::D3d11Backend`].
//!
//! The test creates a hidden Win32 popup, a flip-discard swap chain, exercises solid, textured and
//! scissored batches, texture updates, resize, device-loss recovery and a short 1280x720
//! submission benchmark. It needs a real Direct3D 11 GPU and desktop session, so it is ignored by
//! default:
//!
//! ```text
//! cargo test -p ochart-gfx-d3d11 --release --test gpu_smoke --locked -- --ignored --nocapture
//! ```

use std::mem::size_of;
use std::ptr::null_mut;
use std::time::Instant;

use ochart_gfx::{Batch, DrawFrame, GfxBackend, Scissor, TextureUpload, Vertex};
use ochart_gfx_d3d11::D3d11Backend;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HCURSOR, HICON, RegisterClassExW,
    UnregisterClassW, WINDOW_EX_STYLE, WNDCLASS_STYLES, WNDCLASSEXW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

unsafe extern "system" fn smoke_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: Delegating every message to the system default procedure is always valid.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

struct TestWindow {
    hwnd: HWND,
    instance: HINSTANCE,
    class_name: PCWSTR,
}

impl TestWindow {
    fn create() -> Self {
        // SAFETY: GetModuleHandleW(None) returns the module handle of the test executable; the
        // returned handle is not owned by the caller.
        let module = unsafe { GetModuleHandleW(None) }.expect("module handle");
        let instance = HINSTANCE(module.0);
        let class_name = w!("OChartGfxGpuSmokeWindow");
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(smoke_window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: HICON(null_mut()),
            hCursor: HCURSOR(null_mut()),
            hbrBackground: HBRUSH(null_mut()),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: class_name,
            hIconSm: HICON(null_mut()),
        };
        // SAFETY: The WNDCLASSEXW is fully initialized and its class name string is a static
        // NUL-terminated UTF-16 literal alive for the duration of the call.
        let atom = unsafe { RegisterClassExW(&class) };
        assert_ne!(atom, 0, "RegisterClassExW failed");
        // SAFETY: The class was just registered on this module instance; the window is created
        // hidden (no ShowWindow) with a static title and no parent/menu.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("OChart GPU smoke"),
                WS_POPUP,
                0,
                0,
                640,
                360,
                None,
                None,
                Some(instance),
                None,
            )
        }
        .expect("CreateWindowExW failed");
        Self {
            hwnd,
            instance,
            class_name,
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: The window and class belong to this test; failures while tearing down a test
        // window are ignored.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = UnregisterClassW(self.class_name, Some(self.instance));
        }
    }
}

fn vertex(x: f32, y: f32, u: f32, v: f32, color: [f32; 4]) -> Vertex {
    Vertex { x, y, u, v, color }
}

fn solid_quad(left: f32, top: f32, right: f32, bottom: f32, color: [f32; 4]) -> Vec<Vertex> {
    vec![
        vertex(left, top, 0.0, 0.0, color),
        vertex(right, top, 0.0, 0.0, color),
        vertex(left, bottom, 0.0, 0.0, color),
        vertex(right, top, 0.0, 0.0, color),
        vertex(right, bottom, 0.0, 0.0, color),
        vertex(left, bottom, 0.0, 0.0, color),
    ]
}

fn textured_quad(left: f32, top: f32, right: f32, bottom: f32, color: [f32; 4]) -> Vec<Vertex> {
    vec![
        vertex(left, top, 0.0, 0.0, color),
        vertex(right, top, 1.0, 0.0, color),
        vertex(left, bottom, 0.0, 1.0, color),
        vertex(right, top, 1.0, 0.0, color),
        vertex(right, bottom, 1.0, 1.0, color),
        vertex(left, bottom, 0.0, 1.0, color),
    ]
}

fn smoke_frame(width: u32, height: u32) -> DrawFrame {
    let w = width as f32;
    let h = height as f32;
    // Two solid quads: opaque red top-left and translucent blue bottom-center. The blue quad
    // sits below the textured quad so scissor probes over the textured area see the clear color.
    let mut solid = solid_quad(0.08 * w, 0.1 * h, 0.5 * w, 0.35 * h, [0.9, 0.3, 0.25, 1.0]);
    solid.extend(solid_quad(
        0.3 * w,
        0.55 * h,
        0.8 * w,
        0.85 * h,
        [0.2, 0.55, 0.9, 0.75],
    ));
    // Textured quad: 120x120 px at (0.55w, 0.2h). At 640x360 this is x 352..472, y 72..192.
    let textured = textured_quad(
        0.55 * w,
        0.2 * h,
        0.55 * w + 120.0,
        0.2 * h + 120.0,
        [1.0, 0.8, 0.6, 1.0],
    );
    DrawFrame {
        width,
        height,
        clear: [0.07, 0.09, 0.12, 1.0],
        textures: vec![TextureUpload {
            id: 7,
            width: 2,
            height: 2,
            // Texel (0, 0) is transparent; column 1 (alpha 255, 255 in both rows) is opaque, so
            // any sample with u >= 0.75 is fully opaque regardless of v.
            alpha: vec![0, 255, 255, 255],
        }],
        batches: vec![
            Batch {
                texture: None,
                scissor: None,
                vertices: solid,
            },
            Batch {
                texture: Some(7),
                // Scissor 70x70 at (0.6w, 0.25h): at 640x360 x 384..454, y 90..160. The textured
                // quad (352..472, 72..192) straddles all four scissor edges.
                scissor: Some(Scissor::new((0.6 * w) as i32, (0.25 * h) as i32, 70, 70)),
                vertices: textured,
            },
        ],
    }
}

fn read_pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [
        pixels[index],
        pixels[index + 1],
        pixels[index + 2],
        pixels[index + 3],
    ]
}

fn bench_frame(width: u32, height: u32) -> DrawFrame {
    let mut solid = Vec::new();
    let columns = 40;
    let rows = 18;
    let cell_w = width as f32 / columns as f32;
    let cell_h = height as f32 / rows as f32;
    for row in 0..rows {
        for column in 0..columns {
            let t = (row * columns + column) as f32 / (rows * columns) as f32;
            let color = [0.1 + 0.8 * t, 0.25 + 0.5 * (1.0 - t), 0.7, 0.85];
            let x = column as f32 * cell_w + 1.0;
            let y = row as f32 * cell_h + 1.0;
            solid.extend(solid_quad(x, y, x + cell_w - 2.0, y + cell_h - 2.0, color));
        }
    }
    let mut alpha = vec![0u8; 32 * 32];
    for y in 0..32 {
        for x in 0..32 {
            let dx = x as i32 - 16;
            let dy = y as i32 - 16;
            let distance = dx * dx + dy * dy;
            alpha[y * 32 + x] = if distance <= 225 { 255 } else { 0 };
        }
    }
    let mut textured = Vec::new();
    for index in 0..120 {
        let column = index % 20;
        let row = index / 20;
        let x = 40.0 + column as f32 * 58.0;
        let y = 30.0 + row as f32 * 110.0;
        textured.extend(textured_quad(
            x,
            y,
            x + 48.0,
            y + 48.0,
            [1.0, 1.0, 1.0, 0.9],
        ));
    }
    DrawFrame {
        width,
        height,
        clear: [0.06, 0.08, 0.11, 1.0],
        textures: vec![TextureUpload {
            id: 1,
            width: 32,
            height: 32,
            alpha,
        }],
        batches: vec![
            Batch {
                texture: None,
                scissor: None,
                vertices: solid,
            },
            Batch {
                texture: Some(1),
                scissor: Some(Scissor::new(20, 20, width as i32 - 40, height as i32 - 40)),
                vertices: textured,
            },
        ],
    }
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

#[test]
#[ignore = "requires a Direct3D 11 GPU and desktop session; run with --ignored"]
fn gpu_smoke_renders_presents_resizes_and_recovers() {
    let window = TestWindow::create();
    let width = 640u32;
    let height = 360u32;
    let mut backend =
        D3d11Backend::new(window.hwnd.0 as isize, width, height, false).expect("create backend");
    let info = backend.backend_info().clone();
    assert_eq!(backend.size(), (width, height));
    println!(
        "adapter: {} | feature_level: {} | sprite_shader_bytes: {}",
        info.adapter, info.feature_level, info.shader_bytes
    );
    assert!(!info.adapter.is_empty());
    assert!(info.shader_bytes > 400, "sprite shaders compiled");
    assert!(info.feature_level == "11.1" || info.feature_level == "11.0");

    let frame = smoke_frame(width, height);
    frame.validate().expect("smoke frame is valid");
    {
        let backend_trait: &mut dyn GfxBackend = &mut backend;
        backend_trait.render(&frame).expect("initial render");
    }
    // Read back the rendered back buffer before presenting and verify GPU output pixels.
    let (read_width, read_height, pixels) = backend.read_back_buffer_rgba().expect("readback");
    assert_eq!((read_width, read_height), (width, height));
    assert_eq!(pixels.len(), (width * height * 4) as usize);
    let pixel = |x: u32, y: u32| read_pixel(&pixels, width, x, y);
    let close = |actual: u8, expected: i32| (i32::from(actual) - expected).abs() <= 2;
    let clear_rgb =
        |pixel: [u8; 4]| close(pixel[0], 18) && close(pixel[1], 23) && close(pixel[2], 31);
    // Clear color [0.07, 0.09, 0.12, 1.0] -> roughly (18, 23, 31, 255).
    let clear = pixel(2, 2);
    assert!(clear_rgb(clear) && clear[3] == 255, "clear pixel {clear:?}");
    // First solid quad [0.9, 0.3, 0.25, 1.0] at (0.12w, 0.15h) -> roughly (230, 77, 64, 255).
    let solid = pixel((0.12 * width as f32) as u32, (0.15 * height as f32) as u32);
    assert!(
        close(solid[0], 230) && close(solid[1], 77) && close(solid[2], 64) && solid[3] == 255,
        "solid pixel {solid:?}"
    );
    // Inside the scissor, (448, 100) is inside the textured quad at u = 0.8 (texel column 1 in
    // both bilinear taps -> full coverage), so it must read the vertex color (255, 204, 153).
    let textured_inside = pixel(448, 100);
    assert!(
        close(textured_inside[0], 255)
            && close(textured_inside[1], 204)
            && close(textured_inside[2], 153)
            && textured_inside[3] == 255,
        "inside-scissor textured pixel {textured_inside:?}"
    );
    // Two probes inside the textured quad but outside the scissor (x 384..454, y 90..160) both
    // sample opaque texel column 1 (u = 0.95 at x = 466, u = 0.8 at x = 448) and no solid quad
    // covers them. Without scissor clipping they would read the textured color; with clipping
    // they must keep the clear color.
    let clipped_right = pixel(466, 100);
    let clipped_bottom = pixel(448, 176);
    for (label, probe) in [("right", clipped_right), ("bottom", clipped_bottom)] {
        assert!(
            clear_rgb(probe) && probe[3] == 255,
            "{label} outside-scissor pixel {probe:?} must be the clear color (scissor clipping)"
        );
    }
    println!(
        "readback pixels: clear={clear:?} solid={solid:?} textured_inside={textured_inside:?} clipped_right={clipped_right:?} clipped_bottom={clipped_bottom:?}"
    );
    backend.present().expect("initial present");
    assert_eq!(backend.texture_count(), 1);

    // Same texture id with changed content takes the in-place UpdateSubresource path. Raising
    // texel (0, 0) from 0 to 220 must brighten (390, 95), which bilinearly blends texel columns 0
    // and 1 at tx = 0.14167: initial coverage 0.14167 -> roughly (52, 49, 48); updated coverage
    // 0.88219 -> roughly (227, 183, 139) over the clear color.
    let mut updated = frame.clone();
    updated.textures[0].alpha[0] = 220;
    backend.render(&updated).expect("render updated texture");
    let (_, _, updated_pixels) = backend.read_back_buffer_rgba().expect("updated readback");
    assert_eq!(updated_pixels.len(), pixels.len());
    let updated_probe = read_pixel(&updated_pixels, width, 390, 95);
    let texture_update_ok = (i32::from(updated_probe[0]) - 227).abs() <= 5
        && (i32::from(updated_probe[1]) - 183).abs() <= 5
        && (i32::from(updated_probe[2]) - 139).abs() <= 5
        && updated_probe[3] == 255;
    assert!(
        texture_update_ok,
        "in-place texture update probe {updated_probe:?} (expected roughly [227, 183, 139, 255])"
    );
    println!("texture update probe: {updated_probe:?}");
    backend.present().expect("present updated texture");

    // Resize recreates the render target view; zero-sized resize is a no-op.
    backend.resize(800, 450).expect("resize to 800x450");
    assert_eq!(backend.size(), (800, 450));
    backend.resize(0, 0).expect("zero resize is a no-op");
    assert_eq!(backend.size(), (800, 450));
    let resized = smoke_frame(800, 450);
    backend.render(&resized).expect("render after resize");
    backend.present().expect("present after resize");

    // Device-loss recovery consumes the backend, rebuilds device + swap chain and re-uploads
    // textures from the next frame.
    let mut recovered = backend.recover().expect("recover backend");
    assert_eq!(recovered.size(), (800, 450));
    assert_eq!(recovered.texture_count(), 0);
    recovered.render(&resized).expect("render after recover");
    recovered.present().expect("present after recover");
    assert_eq!(recovered.texture_count(), 1);
    drop(recovered);

    // Submission timing on a 1280x720 frame: 720 solid quads (4320 vertices) and 120 textured
    // quads (720 vertices) submitted as two batches per frame.
    let bench_width = 1280u32;
    let bench_height = 720u32;
    let mut bench = D3d11Backend::new(window.hwnd.0 as isize, bench_width, bench_height, false)
        .expect("create benchmark backend");
    let bench_draw = bench_frame(bench_width, bench_height);
    bench_draw.validate().expect("benchmark frame is valid");
    for _ in 0..5 {
        bench.render(&bench_draw).expect("warmup render");
        bench.present().expect("warmup present");
    }
    let frames = 120usize;
    let mut samples: Vec<f64> = Vec::with_capacity(frames);
    for _ in 0..frames {
        let start = Instant::now();
        bench.render(&bench_draw).expect("bench render");
        bench.present().expect("bench present");
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    println!(
        "bench 1280x720 frames={frames} submit_ms: p50={:.3} p95={:.3} max={:.3}",
        percentile(&samples, 0.5),
        percentile(&samples, 0.95),
        percentile(&samples, 1.0)
    );
    assert!(
        percentile(&samples, 0.95) < 16.7,
        "submission p95 must fit a 60 Hz frame"
    );
}

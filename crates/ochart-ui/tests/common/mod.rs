//! Shared headless test harness for ochart-ui integration tests: synthetic input driving, a
//! test clipboard, CPU rendering through Renderer + RenderTextBridge + BitmapTextRasterizer and
//! stored-deflate PNG decoding for golden comparison.

#![allow(dead_code)]

use std::path::PathBuf;

use ochart_platform::{Clipboard, InputEvent, Key, Modifiers, MouseButton};
use ochart_render::{Rect, Renderer, RgbaImage};
use ochart_text::BitmapTextRasterizer;
use ochart_ui::text_bridge::RenderTextBridge;
use ochart_ui::{FrameInput, Theme, Ui, UiFrame, UiOutput};

/// Deterministic in-memory clipboard for tests.
#[derive(Default)]
pub struct TestClipboard {
    pub text: Option<String>,
    pub gets: usize,
    pub sets: usize,
}

impl Clipboard for TestClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.gets += 1;
        self.text.clone()
    }

    fn set_text(&mut self, text: &str) {
        self.sets += 1;
        self.text = Some(text.to_owned());
    }
}

/// Headless UI harness: accumulates queued input events and drives frames.
pub struct Harness {
    pub ui: Ui,
    pub clipboard: TestClipboard,
    pub time_ms: i64,
    pub width_px: f32,
    pub height_px: f32,
    pub dpi: f32,
    pub events: Vec<InputEvent>,
}

impl Harness {
    /// Harness with the dark theme at 100% DPI.
    pub fn new(width_px: f32, height_px: f32) -> Self {
        Self::with_theme(Theme::dark(), width_px, height_px)
    }

    /// Harness with an explicit theme at 100% DPI.
    pub fn with_theme(theme: Theme, width_px: f32, height_px: f32) -> Self {
        Self {
            ui: Ui::with_theme(theme),
            clipboard: TestClipboard::default(),
            time_ms: 0,
            width_px,
            height_px,
            dpi: 1.0,
            events: Vec::new(),
        }
    }

    /// Logical window size.
    pub fn logical_size(&self) -> (f32, f32) {
        (self.width_px / self.dpi, self.height_px / self.dpi)
    }

    fn to_physical(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.dpi, y * self.dpi)
    }

    /// Runs one frame with all queued events and returns the output.
    pub fn frame(&mut self, build: impl FnOnce(&mut UiFrame<'_>)) -> UiOutput {
        let bounds = Rect::new(0.0, 0.0, self.width_px, self.height_px);
        let events = std::mem::take(&mut self.events);
        let mut rasterizer = BitmapTextRasterizer::new();
        self.ui.frame(
            FrameInput {
                bounds,
                events: &events,
                clipboard: &mut self.clipboard,
                time_ms: self.time_ms,
                dpi_scale: self.dpi,
                text: &mut rasterizer,
            },
            build,
        )
    }

    /// Queues a pointer move to logical `(x, y)`.
    pub fn mouse_move(&mut self, x: f32, y: f32) {
        let (px, py) = self.to_physical(x, y);
        self.events.push(InputEvent::MouseMove { x: px, y: py });
    }

    /// Queues a left-button press at logical `(x, y)`.
    pub fn mouse_down(&mut self, x: f32, y: f32) {
        let (px, py) = self.to_physical(x, y);
        self.events.push(InputEvent::MouseDown {
            button: MouseButton::Left,
            x: px,
            y: py,
            modifiers: Modifiers::NONE,
        });
    }

    /// Queues a left-button release at logical `(x, y)`.
    pub fn mouse_up(&mut self, x: f32, y: f32) {
        let (px, py) = self.to_physical(x, y);
        self.events.push(InputEvent::MouseUp {
            button: MouseButton::Left,
            x: px,
            y: py,
            modifiers: Modifiers::NONE,
        });
    }

    /// Queues a full left click (move, down, up) at logical `(x, y)`.
    pub fn click_at(&mut self, x: f32, y: f32) {
        self.mouse_move(x, y);
        self.mouse_down(x, y);
        self.mouse_up(x, y);
    }

    /// Queues a right-button press and release at logical `(x, y)`.
    pub fn right_click_at(&mut self, x: f32, y: f32) {
        let (px, py) = self.to_physical(x, y);
        self.events.push(InputEvent::MouseDown {
            button: MouseButton::Right,
            x: px,
            y: py,
            modifiers: Modifiers::NONE,
        });
        self.events.push(InputEvent::MouseUp {
            button: MouseButton::Right,
            x: px,
            y: py,
            modifiers: Modifiers::NONE,
        });
    }

    /// Queues a key press and release.
    pub fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.key_down(key, modifiers);
        self.events.push(InputEvent::KeyUp { key, modifiers });
    }

    /// Queues a key press with the given modifiers (`repeat = false`).
    pub fn key_down(&mut self, key: Key, modifiers: Modifiers) {
        self.events.push(InputEvent::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
    }

    /// Queues committed text input.
    pub fn text(&mut self, text: &str) {
        self.events.push(InputEvent::TextInput(text.to_owned()));
    }

    /// Queues a mouse wheel event at logical `(x, y)`.
    pub fn wheel(&mut self, x: f32, y: f32, delta_y: f32) {
        let (px, py) = self.to_physical(x, y);
        self.events.push(InputEvent::Wheel {
            x: px,
            y: py,
            delta_x: 0.0,
            delta_y,
            modifiers: Modifiers::NONE,
        });
    }

    /// Renders the output with the CPU reference rasterizer and the bitmap text rasterizer.
    pub fn render(&self, output: &UiOutput) -> RgbaImage {
        let mut renderer = Renderer::new();
        let mut text = RenderTextBridge::new(BitmapTextRasterizer::new());
        Ui::render_golden(output, &mut renderer, &mut text)
    }

    /// Renders the output, validating the intermediate `DrawFrame`.
    pub fn render_validated(&self, output: &UiOutput) -> RgbaImage {
        let mut renderer = Renderer::new();
        let mut text = RenderTextBridge::new(BitmapTextRasterizer::new());
        let frame = renderer.build_frame(
            &output.display_list,
            output.size.0,
            output.size.1,
            output.clear,
            &mut text,
        );
        frame.validate().expect("valid draw frame");
        ochart_render::rasterize(&frame, output.size.0, output.size.1)
    }
}

pub fn ctrl() -> Modifiers {
    Modifiers::NONE.with_ctrl()
}

pub fn shift() -> Modifiers {
    Modifiers::NONE.with_shift()
}

pub fn ctrl_shift() -> Modifiers {
    Modifiers::NONE.with_ctrl().with_shift()
}

pub fn modal_click_at(
    h: &mut Harness,
    build: impl Fn(&mut UiFrame<'_>),
    x: f32,
    y: f32,
) -> UiOutput {
    h.click_at(x, y);

    h.frame(build)
}

/// Golden directory.
pub fn golden_dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens"))
}

/// Compares `image` against `tests/goldens/<name>.png` pixel-by-pixel and byte-for-byte.
/// Set `OCHART_BLESS_GOLDENS=1` to (re)write the golden intentionally.
pub fn check_golden(name: &str, image: &RgbaImage) {
    let encoded = image.encode_png();
    let directory = golden_dir();
    let path = directory.join(format!("{name}.png"));
    if std::env::var_os("OCHART_BLESS_GOLDENS").is_some() {
        std::fs::create_dir_all(&directory).expect("create golden directory");
        std::fs::write(&path, &encoded).expect("write golden");
        return;
    }
    let golden = std::fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "missing golden {} ({error}); regenerate with OCHART_BLESS_GOLDENS=1 and inspect the image",
            path.display()
        )
    });
    let (gw, gh, gpixels) = decode_stored_png(&golden);
    assert_eq!(
        (gw, gh),
        (image.width, image.height),
        "golden {name} dimensions"
    );
    assert_eq!(
        gpixels.len(),
        image.pixels.len(),
        "golden {name} pixel count"
    );
    for (index, (expected, actual)) in gpixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(image.pixels.as_chunks::<4>().0.iter())
        .enumerate()
    {
        if expected != actual {
            let x = index as u32 % gw;
            let y = index as u32 / gw;
            panic!(
                "golden {name} differs at ({x}, {y}): golden {expected:?}, actual {actual:?}; inspect and regenerate with OCHART_BLESS_GOLDENS=1 if intended"
            );
        }
    }
    assert_eq!(
        golden, encoded,
        "golden {name} PNG encoding must be deterministic"
    );
}

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

fn read_u32_be(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// Decodes the stored-deflate RGBA PNG subset produced by `ochart_render::encode_png`.
pub fn decode_stored_png(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    assert_eq!(&bytes[..8], &PNG_SIGNATURE, "PNG signature");
    let mut offset = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut idat = Vec::new();
    let mut saw_iend = false;
    while offset < bytes.len() {
        let length = read_u32_be(&bytes[offset..offset + 4]) as usize;
        let kind = &bytes[offset + 4..offset + 8];
        let data = &bytes[offset + 8..offset + 8 + length];
        let stored_crc = read_u32_be(&bytes[offset + 8 + length..offset + 12 + length]);
        assert_eq!(
            stored_crc,
            crc32(&bytes[offset + 4..offset + 8 + length]),
            "chunk CRC"
        );
        match kind {
            b"IHDR" => {
                width = read_u32_be(&data[..4]);
                height = read_u32_be(&data[4..8]);
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => saw_iend = true,
            _ => {}
        }
        offset += 12 + length;
    }
    assert!(saw_iend);
    let mut pos = 2usize;
    let mut filtered = Vec::new();
    loop {
        let header = idat[pos];
        let len = u16::from_le_bytes([idat[pos + 1], idat[pos + 2]]) as usize;
        filtered.extend_from_slice(&idat[pos + 5..pos + 5 + len]);
        pos += 5 + len;
        if header == 1 {
            break;
        }
    }
    let checksum = read_u32_be(&idat[pos..pos + 4]);
    assert_eq!(checksum, adler32(&filtered));
    let row_bytes = width as usize * 4;
    let mut rgba = Vec::with_capacity(row_bytes * height as usize);
    for row in 0..height as usize {
        let start = row * (row_bytes + 1);
        rgba.extend_from_slice(&filtered[start + 1..start + 1 + row_bytes]);
    }
    (width, height, rgba)
}

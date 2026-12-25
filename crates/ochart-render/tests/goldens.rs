//! CPU reference goldens for ochart-render scenes.
//!
//! Each scene is rasterized with the CPU reference rasterizer, encoded as PNG and compared
//! pixel-for-pixel (and byte-for-byte) against a committed golden under `tests/goldens/`.
//! Regenerate intentionally with `OCHART_BLESS_GOLDENS=1 cargo test -p ochart-render --test
//! goldens --locked` and inspect every changed image before committing.

mod common;

use std::path::PathBuf;

use common::{TestBitmapRasterizer, decode_stored_png};
use ochart_render::{
    Border, Color, DisplayList, Point, Rect, Renderer, Stroke, TextAlign, TextStyle, encode_png,
    rasterize,
};

const GOLDEN_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens");

fn label_style() -> TextStyle {
    TextStyle::new("Test Bitmap", 14.0, 700, false)
}

fn body_style() -> TextStyle {
    TextStyle::new("Test Bitmap", 10.0, 400, false)
}

fn rects_scene() -> DisplayList {
    let mut list = DisplayList::new();
    let clear = Color::rgb(18, 24, 34);
    let _ = clear;
    list.text(12.0, 8.0, "RECTS", label_style(), Color::rgb(220, 226, 236));
    list.fill_rect(Rect::new(12.0, 34.0, 36.0, 28.0), Color::rgb(64, 148, 220));
    list.rounded_rect(
        Rect::new(58.0, 34.0, 44.0, 28.0),
        10.0,
        Some(Color::rgb(56, 178, 140)),
        None,
    );
    list.rounded_rect(
        Rect::new(112.0, 34.0, 36.0, 28.0),
        8.0,
        Some(Color::rgb(232, 178, 64)),
        Some(Border::new(3.0, Color::rgb(250, 240, 210))),
    );
    list.rect(
        Rect::new(12.0, 72.0, 60.0, 20.0),
        Some(Color::rgb(150, 100, 200)),
        Some(Border::new(2.0, Color::rgb(240, 240, 250))),
    );
    list.rect(
        Rect::new(82.0, 72.0, 66.0, 30.0),
        None,
        Some(Border::new(4.0, Color::rgb(200, 90, 90))),
    );
    list.fill_rect(
        Rect::new(30.0, 82.0, 40.0, 24.0),
        Color::rgba(255, 120, 40, 140),
    );
    list.fill_rect(
        Rect::new(55.0, 76.0, 30.0, 36.0),
        Color::rgba(60, 140, 255, 140),
    );
    list
}

fn vectors_scene() -> DisplayList {
    let mut list = DisplayList::new();
    list.text(12.0, 8.0, "VECTORS", label_style(), Color::rgb(30, 40, 55));
    list.line(
        Point::new(12.0, 34.0),
        Point::new(148.0, 34.0),
        Color::rgb(40, 52, 68),
        2.0,
    );
    list.line(
        Point::new(12.0, 40.0),
        Point::new(70.0, 70.0),
        Color::rgb(40, 118, 210),
        3.0,
    );
    list.line(
        Point::new(90.0, 36.0),
        Point::new(148.0, 72.0),
        Color::rgb(206, 66, 62),
        1.0,
    );
    list.polyline(
        vec![
            Point::new(12.0, 86.0),
            Point::new(34.0, 72.0),
            Point::new(56.0, 92.0),
            Point::new(78.0, 76.0),
            Point::new(100.0, 94.0),
        ],
        Color::rgb(42, 150, 96),
        2.0,
        false,
    );
    list.polyline(
        vec![
            Point::new(106.0, 84.0),
            Point::new(144.0, 74.0),
            Point::new(144.0, 100.0),
            Point::new(106.0, 94.0),
        ],
        Color::rgb(132, 78, 190),
        2.0,
        true,
    );
    list.polygon(
        vec![
            Point::new(18.0, 104.0),
            Point::new(40.0, 104.0),
            Point::new(29.0, 116.0),
        ],
        Some(Color::rgb(236, 150, 46)),
        Some(Stroke::new(1.0, Color::rgb(70, 48, 20))),
    );
    list.polygon(
        vec![
            Point::new(64.0, 98.0),
            Point::new(100.0, 98.0),
            Point::new(88.0, 106.0),
            Point::new(104.0, 113.0),
            Point::new(72.0, 117.0),
            Point::new(68.0, 108.0),
        ],
        Some(Color::rgba(30, 160, 150, 210)),
        Some(Stroke::new(1.5, Color::rgb(18, 70, 74))),
    );
    list
}

fn text_scene() -> DisplayList {
    let mut list = DisplayList::new();
    let title = TextStyle::new("Test Bitmap", 14.0, 700, false);
    let body = body_style();
    list.text(12.0, 8.0, "TEXT LAYOUT", title, Color::rgb(230, 235, 245));
    list.text(12.0, 30.0, "LEFT", body.clone(), Color::rgb(110, 200, 255));
    list.text_with(
        40.0,
        30.0,
        Some(80.0),
        "CENTER",
        body.clone(),
        Color::rgb(255, 180, 90),
        TextAlign::Center,
        false,
        false,
    );
    list.text_with(
        40.0,
        46.0,
        Some(80.0),
        "RIGHT",
        body.clone(),
        Color::rgb(180, 240, 160),
        TextAlign::Right,
        false,
        false,
    );
    list.text_with(
        112.0,
        30.0,
        Some(78.0),
        "LONG LABEL TRUNCATED",
        body.clone(),
        Color::rgb(240, 140, 160),
        TextAlign::Left,
        false,
        true,
    );
    list.text_with(
        12.0,
        64.0,
        Some(88.0),
        "QUICK BROWN FOX JUMPS OVER THE LAZY DOG",
        body.clone(),
        Color::rgb(200, 220, 190),
        TextAlign::Left,
        true,
        true,
    );
    list.text(
        112.0,
        64.0,
        "LINE ONE\nLINE TWO\nLINE THREE",
        body,
        Color::rgb(190, 170, 240),
    );
    list
}

fn clips_scene() -> DisplayList {
    let mut list = DisplayList::new();
    list.text(12.0, 8.0, "CLIPS", label_style(), Color::rgb(220, 226, 236));
    list.push_clip(Rect::new(20.0, 30.0, 60.0, 40.0));
    list.fill_rect(Rect::new(10.0, 20.0, 100.0, 80.0), Color::rgb(232, 150, 60));
    list.text(24.0, 36.0, "CLIP", body_style(), Color::rgb(40, 26, 12));
    list.pop_clip();
    list.push_clip(Rect::new(50.0, 50.0, 80.0, 50.0));
    list.fill_rect(Rect::new(20.0, 30.0, 60.0, 40.0), Color::rgb(64, 136, 220));
    list.fill_rect(Rect::new(60.0, 60.0, 60.0, 30.0), Color::rgb(54, 170, 120));
    list.text(54.0, 54.0, "IN", body_style(), Color::rgb(240, 244, 250));
    list.push_clip(Rect::new(75.0, 40.0, 20.0, 20.0));
    list.fill_rect(Rect::new(50.0, 40.0, 90.0, 40.0), Color::rgb(230, 90, 140));
    list.pop_clip();
    list.fill_rect(Rect::new(110.0, 80.0, 20.0, 20.0), Color::rgb(240, 210, 70));
    list.pop_clip();
    list.rect(
        Rect::new(20.0, 30.0, 60.0, 40.0),
        None,
        Some(Border::new(1.0, Color::rgb(240, 240, 250))),
    );
    list.rect(
        Rect::new(50.0, 50.0, 80.0, 50.0),
        None,
        Some(Border::new(1.0, Color::rgb(240, 240, 250))),
    );
    list
}

fn blending_scene() -> DisplayList {
    let mut list = DisplayList::new();
    list.text(14.0, 8.0, "BLEND", label_style(), Color::rgb(240, 244, 250));
    list.fill_rect(
        Rect::new(14.0, 30.0, 60.0, 50.0),
        Color::rgba(230, 80, 70, 128),
    );
    list.fill_rect(
        Rect::new(44.0, 42.0, 60.0, 50.0),
        Color::rgba(70, 150, 230, 128),
    );
    list.rounded_rect(
        Rect::new(92.0, 30.0, 54.0, 44.0),
        12.0,
        Some(Color::rgba(250, 200, 60, 140)),
        Some(Border::new(3.0, Color::rgba(255, 255, 255, 200))),
    );
    list.polygon(
        vec![
            Point::new(26.0, 94.0),
            Point::new(148.0, 86.0),
            Point::new(88.0, 114.0),
        ],
        Some(Color::rgba(80, 210, 150, 120)),
        Some(Stroke::new(2.0, Color::rgba(240, 240, 255, 180))),
    );
    list.line(
        Point::new(12.0, 24.0),
        Point::new(148.0, 24.0),
        Color::rgba(255, 255, 255, 160),
        3.0,
    );
    list
}

fn check_golden(name: &str, width: u32, height: u32, clear: Color, list: &DisplayList) {
    let mut renderer = Renderer::new();
    let mut rasterizer = TestBitmapRasterizer::new(2);
    let frame = renderer.build_frame(list, width, height, clear, &mut rasterizer);
    frame.validate().expect("scene frame is valid");
    assert!(
        renderer.cached_text_blocks() > 0
            || list
                .items
                .iter()
                .all(|item| !matches!(item, ochart_render::DisplayItem::Text { .. })),
        "text scenes must populate the text cache"
    );
    let image = rasterize(&frame, width, height);
    assert_eq!((image.width, image.height), (width, height));
    assert_eq!(image.pixels.len(), (width as usize) * (height as usize) * 4);
    let encoded = encode_png(width, height, &image.pixels);
    assert_eq!(encoded, image.encode_png());

    let directory = PathBuf::from(GOLDEN_DIR);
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
    let (golden_width, golden_height, golden_pixels) = decode_stored_png(&golden);
    assert_eq!(
        (golden_width, golden_height),
        (width, height),
        "golden {name} dimensions"
    );
    assert_eq!(
        golden_pixels.len(),
        image.pixels.len(),
        "golden {name} pixel count"
    );
    for (index, (expected, actual)) in golden_pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(image.pixels.as_chunks::<4>().0.iter())
        .enumerate()
    {
        if expected != actual {
            let x = index as u32 % width;
            let y = index as u32 / width;
            panic!(
                "golden {name} differs at ({x}, {y}): golden {expected:?}, actual {actual:?};                  inspect the scene change and regenerate with OCHART_BLESS_GOLDENS=1 if intended"
            );
        }
    }
    assert_eq!(
        golden, encoded,
        "golden {name} PNG encoding must be deterministic"
    );
}

#[test]
fn golden_rects() {
    check_golden("rects", 160, 120, Color::rgb(18, 24, 34), &rects_scene());
}

#[test]
fn golden_vectors() {
    check_golden(
        "vectors",
        160,
        120,
        Color::rgb(244, 246, 250),
        &vectors_scene(),
    );
}

#[test]
fn golden_text() {
    check_golden("text", 200, 140, Color::rgb(16, 20, 28), &text_scene());
}

#[test]
fn golden_clips() {
    check_golden("clips", 160, 120, Color::rgb(22, 28, 40), &clips_scene());
}

#[test]
fn golden_blending() {
    check_golden(
        "blending",
        160,
        120,
        Color::rgb(70, 78, 92),
        &blending_scene(),
    );
}

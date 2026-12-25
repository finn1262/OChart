use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::{
    BitmapTextRasterizer, RasterizedText, TextAlign, TextError, TextMetrics, TextRasterizer,
    TextStyle, layout_text, layout_text_ellipsized,
};

fn style8() -> TextStyle {
    TextStyle::ui(8.0)
}

fn hash_of(style: &TextStyle) -> u64 {
    let mut hasher = DefaultHasher::new();
    style.hash(&mut hasher);
    hasher.finish()
}

fn pixels(alpha: &[u8], width: u32) -> Vec<(u32, u32)> {
    alpha
        .iter()
        .enumerate()
        .filter(|(_, value)| **value > 0)
        .map(|(index, _)| {
            let index = index as u32;
            (index % width, index / width)
        })
        .collect()
}

#[test]
fn style_helpers_defaults_and_hash() {
    let default = TextStyle::default();
    assert_eq!(default, TextStyle::ui(13.0));
    assert_eq!(default.family, "Segoe UI");
    assert_eq!(default.weight, 400);
    assert!(!default.italic);
    assert_eq!(default.size_px, 13.0);

    let mono = TextStyle::mono(12.0);
    assert_eq!(mono.family, "Consolas");
    assert_eq!(mono.size_px, 12.0);

    let bold_italic = TextStyle::ui(16.0).with_weight(700).with_italic(true);
    assert_eq!(bold_italic.weight, 700);
    assert!(bold_italic.italic);
    assert_ne!(bold_italic, TextStyle::ui(16.0));

    assert_eq!(hash_of(&TextStyle::ui(13.0)), hash_of(&TextStyle::ui(13.0)));
    assert_ne!(hash_of(&TextStyle::ui(13.0)), hash_of(&TextStyle::ui(14.0)));

    let mut positive_zero = TextStyle::ui(0.0);
    let mut negative_zero = TextStyle::ui(-0.0);
    assert_eq!(positive_zero, negative_zero);
    assert_eq!(hash_of(&positive_zero), hash_of(&negative_zero));
    positive_zero.size_px = 1.0;
    negative_zero.size_px = 1.0;
    assert_eq!(positive_zero, negative_zero);

    assert_eq!(TextAlign::default(), TextAlign::Left);
    assert_eq!(TextAlign::Left.factor(), 0.0);
    assert_eq!(TextAlign::Center.factor(), 0.5);
    assert_eq!(TextAlign::Right.factor(), 1.0);
}

#[test]
fn bitmap_metrics_scale_with_size() {
    let mut rasterizer = BitmapTextRasterizer::new();
    let metrics = rasterizer.measure_line("AB", &style8());
    assert_eq!(
        metrics,
        TextMetrics {
            width: 12.0,
            height: 8.0,
            ascent: 7.0,
            descent: 1.0,
            line_height: 8.0,
        }
    );

    let double = rasterizer.measure_line("AB", &TextStyle::ui(16.0));
    assert_eq!(double.width, 24.0);
    assert_eq!(double.height, 16.0);
    assert_eq!(double.ascent, 14.0);
    assert_eq!(double.descent, 2.0);

    // 13px rounds 1.625 -> scale 2; 11px rounds 1.375 -> scale 1.
    assert_eq!(BitmapTextRasterizer::scale_for_size(13.0), 2);
    assert_eq!(BitmapTextRasterizer::scale_for_size(11.0), 1);
    assert_eq!(BitmapTextRasterizer::scale_for_size(12.0), 2);
    assert_eq!(BitmapTextRasterizer::scale_for_size(1.0), 1);
    assert_eq!(BitmapTextRasterizer::scale_for_size(0.0), 1);
    assert_eq!(BitmapTextRasterizer::scale_for_size(-5.0), 1);
    assert_eq!(BitmapTextRasterizer::scale_for_size(f32::NAN), 1);
    assert_eq!(BitmapTextRasterizer::scale_for_size(f32::INFINITY), 1);
    assert_eq!(BitmapTextRasterizer::scale_for_size(100_000.0), 64);

    let empty = rasterizer.measure_line("", &style8());
    assert_eq!(empty.width, 0.0);
    assert_eq!(empty.height, 8.0);
    assert_eq!(empty.ascent, 7.0);
    assert_eq!(empty.descent, 1.0);
}

#[test]
fn bitmap_rasterizer_draws_scaled_font() {
    let mut rasterizer = BitmapTextRasterizer::new();

    let single = rasterizer
        .rasterize_line("A", &style8())
        .expect("bitmap rasterization cannot fail for small text");
    assert_eq!((single.width, single.height), (6, 8));
    assert_eq!(single.alpha.len(), 6 * 8);
    assert_eq!((single.offset_x, single.offset_y), (0, 0));
    assert_eq!(single.baseline_y, 7.0);
    // 'A' column 0 is 0x7E (rows 1..=6), so (0, 0) is clear and (0, 1) is covered.
    assert_eq!(single.alpha[0], 0);
    assert_eq!(single.alpha[6], 255);
    let lit = pixels(&single.alpha, single.width);
    assert!(lit.len() > 10);
    assert!(lit.iter().all(|(x, y)| *x < 5 && *y < 7));

    let again = rasterizer
        .rasterize_line("A", &style8())
        .expect("second run");
    assert_eq!(single, again);

    let double = rasterizer
        .rasterize_line("A", &TextStyle::ui(16.0))
        .expect("scaled");
    assert_eq!((double.width, double.height), (12, 16));
    assert_eq!(double.alpha.len(), 12 * 16);
    assert_eq!(double.baseline_y, 14.0);
    // Each font pixel becomes a 2x2 block.
    assert_eq!(double.alpha[2 * 12], 255);
    assert_eq!(double.alpha[2 * 12 + 1], 255);
    assert_eq!(double.alpha[3 * 12], 255);
    assert_eq!(double.alpha[3 * 12 + 1], 255);

    let space = rasterizer.rasterize_line(" ", &style8()).expect("space");
    assert_eq!((space.width, space.height), (6, 8));
    assert!(space.alpha.iter().all(|value| *value == 0));

    let fallback = rasterizer
        .rasterize_line("\u{2603}", &style8())
        .expect("fallback");
    // Fallback box columns [0x7F, 0x41, 0x41, 0x41, 0x7F]: hollow outline.
    assert_eq!(fallback.alpha[0], 255);
    assert_eq!(fallback.alpha[1], 255);
    assert_eq!(fallback.alpha[6 + 1], 0);
    assert_eq!(fallback.alpha[6], 255);
    assert_eq!(fallback.alpha[6 * 6], 255);

    let ellipsis = rasterizer
        .rasterize_line("\u{2026}", &style8())
        .expect("ellipsis");
    let lit: Vec<(u32, u32)> = pixels(&ellipsis.alpha, ellipsis.width);
    assert_eq!(lit, vec![(0, 6), (2, 6), (4, 6)]);

    let empty = rasterizer
        .rasterize_line("", &style8())
        .expect("empty line");
    assert!(empty.is_empty());
    assert_eq!(empty.alpha.len(), 0);
    assert_eq!(empty.baseline_y, 7.0);
    assert!(RasterizedText::default().is_empty());
}

#[test]
fn bitmap_rasterizer_rejects_oversized_lines() {
    let mut rasterizer = BitmapTextRasterizer::new();
    let long = "a".repeat(400);
    let huge_style = TextStyle::ui(512.0);
    let result = rasterizer.rasterize_line(&long, &huge_style);
    assert!(matches!(result, Err(TextError::InvalidArgument(_))));
    let _ = rasterizer
        .rasterize_line("a", &TextStyle::ui(512.0))
        .expect("single glyph fits");
}

#[test]
fn layout_handles_empty_text_and_newlines() {
    let mut rasterizer = BitmapTextRasterizer::new();
    let style = style8();

    let single = layout_text(&mut rasterizer, "abc", &style, None, false, TextAlign::Left);
    assert_eq!(single.lines.len(), 1);
    assert_eq!(single.lines[0].text, "abc");
    assert_eq!(single.lines[0].x, 0.0);
    assert_eq!(single.lines[0].y, 0.0);
    assert_eq!(single.lines[0].width, 18.0);
    assert_eq!(single.lines[0].height, 8.0);
    assert_eq!(single.width, 18.0);
    assert_eq!(single.height, 8.0);
    assert_eq!(single.line_height, 8.0);
    assert_eq!(single.metrics.width, 18.0);
    assert_eq!(single.metrics.height, 8.0);
    assert_eq!(single.metrics.ascent, 7.0);
    assert_eq!(single.metrics.descent, 1.0);
    assert_eq!(single.metrics.line_height, 8.0);

    let empty = layout_text(&mut rasterizer, "", &style, None, false, TextAlign::Left);
    assert_eq!(empty.lines.len(), 1);
    assert_eq!(empty.lines[0].text, "");
    assert_eq!(empty.lines[0].width, 0.0);
    assert_eq!(empty.height, 8.0);
    assert_eq!(empty.width, 0.0);

    let multi = layout_text(
        &mut rasterizer,
        "ab\ncd\nef",
        &style,
        None,
        false,
        TextAlign::Left,
    );
    assert_eq!(multi.lines.len(), 3);
    assert_eq!(
        multi
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        vec!["ab", "cd", "ef"]
    );
    assert_eq!(
        multi.lines.iter().map(|line| line.y).collect::<Vec<_>>(),
        vec![0.0, 8.0, 16.0]
    );
    assert_eq!(multi.width, 12.0);
    assert_eq!(multi.height, 24.0);

    let trailing = layout_text(&mut rasterizer, "a\n", &style, None, false, TextAlign::Left);
    assert_eq!(trailing.lines.len(), 2);
    assert_eq!(trailing.lines[0].text, "a");
    assert_eq!(trailing.lines[1].text, "");
    assert_eq!(trailing.height, 16.0);

    let blanks = layout_text(
        &mut rasterizer,
        "\n\n",
        &style,
        None,
        false,
        TextAlign::Left,
    );
    assert_eq!(blanks.lines.len(), 3);
    assert!(blanks.lines.iter().all(|line| line.text.is_empty()));
    assert_eq!(blanks.height, 24.0);
}

#[test]
fn layout_aligns_lines_within_extent() {
    let mut rasterizer = BitmapTextRasterizer::new();
    let style = style8();
    let text = "ab\nabcd";

    let left = layout_text(&mut rasterizer, text, &style, None, false, TextAlign::Left);
    assert_eq!(left.lines[0].x, 0.0);
    assert_eq!(left.lines[1].x, 0.0);
    assert_eq!(left.width, 24.0);

    let center = layout_text(
        &mut rasterizer,
        text,
        &style,
        None,
        false,
        TextAlign::Center,
    );
    assert_eq!(center.lines[0].x, 6.0);
    assert_eq!(center.lines[1].x, 0.0);
    assert_eq!(center.width, 24.0);

    let right = layout_text(&mut rasterizer, text, &style, None, false, TextAlign::Right);
    assert_eq!(right.lines[0].x, 12.0);
    assert_eq!(right.lines[1].x, 0.0);
    assert_eq!(right.width, 24.0);

    let left_box = layout_text(
        &mut rasterizer,
        text,
        &style,
        Some(60.0),
        false,
        TextAlign::Left,
    );
    assert_eq!(left_box.lines[0].x, 0.0);
    assert_eq!(left_box.lines[1].x, 0.0);
    assert_eq!(left_box.width, 24.0);

    let center_box = layout_text(
        &mut rasterizer,
        text,
        &style,
        Some(60.0),
        false,
        TextAlign::Center,
    );
    assert_eq!(center_box.lines[0].x, 24.0);
    assert_eq!(center_box.lines[1].x, 18.0);
    assert_eq!(center_box.width, 42.0);

    let right_box = layout_text(
        &mut rasterizer,
        text,
        &style,
        Some(60.0),
        false,
        TextAlign::Right,
    );
    assert_eq!(right_box.lines[0].x, 48.0);
    assert_eq!(right_box.lines[1].x, 36.0);
    assert_eq!(right_box.width, 60.0);
    assert_eq!(right_box.lines[0].y, 0.0);
    assert_eq!(right_box.lines[1].y, 8.0);

    // Non-positive and non-finite widths are ignored.
    let ignored = layout_text(
        &mut rasterizer,
        "ab",
        &style,
        Some(f32::NAN),
        true,
        TextAlign::Right,
    );
    assert_eq!(ignored.lines[0].x, 0.0);
    assert_eq!(ignored.width, 12.0);
}

#[test]
fn layout_wraps_greedily_at_spaces_and_hard_breaks_long_words() {
    let mut rasterizer = BitmapTextRasterizer::new();
    let style = style8();

    let wrapped = layout_text(
        &mut rasterizer,
        "hello world",
        &style,
        Some(40.0),
        true,
        TextAlign::Left,
    );
    assert_eq!(wrapped.lines.len(), 2);
    assert_eq!(wrapped.lines[0].text, "hello ");
    assert_eq!(wrapped.lines[0].width, 36.0);
    assert_eq!(wrapped.lines[0].y, 0.0);
    assert_eq!(wrapped.lines[1].text, "world");
    assert_eq!(wrapped.lines[1].width, 30.0);
    assert_eq!(wrapped.lines[1].y, 8.0);
    assert_eq!(wrapped.height, 16.0);
    assert_eq!(wrapped.width, 36.0);

    let unwrapped = layout_text(
        &mut rasterizer,
        "hello world",
        &style,
        Some(40.0),
        false,
        TextAlign::Left,
    );
    assert_eq!(unwrapped.lines.len(), 1);
    assert_eq!(unwrapped.lines[0].text, "hello world");
    assert_eq!(unwrapped.lines[0].width, 66.0);

    let long_word = layout_text(
        &mut rasterizer,
        "abcdefghij",
        &style,
        Some(24.0),
        true,
        TextAlign::Left,
    );
    assert_eq!(
        long_word
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        vec!["abcd", "efgh", "ij"]
    );

    let exact = layout_text(
        &mut rasterizer,
        "abcdefghij",
        &style,
        Some(30.0),
        true,
        TextAlign::Left,
    );
    assert_eq!(
        exact
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        vec!["abcde", "fghij"]
    );

    let spaces = layout_text(
        &mut rasterizer,
        "a  b",
        &style,
        Some(12.0),
        true,
        TextAlign::Left,
    );
    assert_eq!(
        spaces
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        vec!["a ", " b"]
    );

    let tiny = layout_text(
        &mut rasterizer,
        "abc",
        &style,
        Some(3.0),
        true,
        TextAlign::Left,
    );
    assert_eq!(
        tiny.lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        vec!["a", "b", "c"]
    );

    let paragraphs = layout_text(
        &mut rasterizer,
        "hello world\nfoo",
        &style,
        Some(40.0),
        true,
        TextAlign::Right,
    );
    assert_eq!(
        paragraphs
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        vec!["hello ", "world", "foo"]
    );
    assert_eq!(paragraphs.lines[0].x, 4.0);
    assert_eq!(paragraphs.lines[1].x, 10.0);
    assert_eq!(paragraphs.lines[2].x, 22.0);
    assert_eq!(paragraphs.lines[2].y, 16.0);

    let empty_wrapped = layout_text(
        &mut rasterizer,
        "",
        &style,
        Some(40.0),
        true,
        TextAlign::Left,
    );
    assert_eq!(empty_wrapped.lines.len(), 1);
    assert_eq!(empty_wrapped.lines[0].text, "");
}

#[test]
fn layout_ellipsis_trims_overflowing_lines() {
    let mut rasterizer = BitmapTextRasterizer::new();
    let style = style8();

    let trimmed = layout_text_ellipsized(
        &mut rasterizer,
        "hello world",
        &style,
        Some(42.0),
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(trimmed.lines.len(), 1);
    assert_eq!(trimmed.lines[0].text, "hello \u{2026}");
    assert_eq!(trimmed.lines[0].width, 42.0);
    assert_eq!(trimmed.width, 42.0);

    let short_trim = layout_text_ellipsized(
        &mut rasterizer,
        "hello world",
        &style,
        Some(18.0),
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(short_trim.lines[0].text, "he\u{2026}");
    assert_eq!(short_trim.lines[0].width, 18.0);

    let tiny = layout_text_ellipsized(
        &mut rasterizer,
        "hello",
        &style,
        Some(3.0),
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(tiny.lines[0].text, "\u{2026}");
    assert_eq!(tiny.lines[0].width, 6.0);

    let fits = layout_text_ellipsized(
        &mut rasterizer,
        "short",
        &style,
        Some(100.0),
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(fits.lines[0].text, "short");

    let disabled = layout_text_ellipsized(
        &mut rasterizer,
        "hello world",
        &style,
        Some(42.0),
        false,
        TextAlign::Left,
        false,
    );
    assert_eq!(disabled.lines[0].text, "hello world");
    assert_eq!(disabled.lines[0].width, 66.0);

    let multiline = layout_text_ellipsized(
        &mut rasterizer,
        "hello world\nok",
        &style,
        Some(42.0),
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(multiline.lines[0].text, "hello \u{2026}");
    assert_eq!(multiline.lines[1].text, "ok");

    // Wrapped lines already fit; ellipsis leaves them untouched.
    let wrapped = layout_text_ellipsized(
        &mut rasterizer,
        "abcdef",
        &style,
        Some(12.0),
        true,
        TextAlign::Left,
        true,
    );
    assert_eq!(
        wrapped
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        vec!["ab", "cd", "ef"]
    );

    // Without a finite positive constraint the flag has no effect.
    let no_constraint = layout_text_ellipsized(
        &mut rasterizer,
        "hello world",
        &style,
        None,
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(no_constraint.lines[0].text, "hello world");
}

#[test]
fn caret_x_maps_source_byte_offsets() {
    let mut rasterizer = BitmapTextRasterizer::new();
    let style = style8();

    let layout = layout_text(
        &mut rasterizer,
        "abc\ndef",
        &style,
        None,
        false,
        TextAlign::Left,
    );
    let expected = [
        (0usize, 0.0f32),
        (1, 6.0),
        (2, 12.0),
        (3, 18.0),
        (4, 0.0),
        (5, 6.0),
        (6, 12.0),
        (7, 18.0),
        (99, 18.0),
    ];
    for (byte, x) in expected {
        assert_eq!(layout.caret_x(byte), x, "byte {byte}");
    }
    assert_eq!(layout.caret_position(5), (6.0, 8.0));
    assert_eq!(layout.caret_position(3), (18.0, 0.0));

    // Caret offsets at the newline and at the end of the text sit at the end of the preceding line.
    let trailing = layout_text(
        &mut rasterizer,
        "ab\n",
        &style,
        None,
        false,
        TextAlign::Left,
    );
    assert_eq!(trailing.caret_x(2), 12.0);
    assert_eq!(trailing.caret_position(2), (12.0, 0.0));
    assert_eq!(trailing.caret_position(3), (0.0, 8.0));

    // Multi-byte characters: indices inside a character snap to its start.
    let unicode = layout_text(
        &mut rasterizer,
        "\u{e9}a",
        &style,
        None,
        false,
        TextAlign::Left,
    );
    assert_eq!(unicode.caret_x(0), 0.0);
    assert_eq!(unicode.caret_x(1), 0.0);
    assert_eq!(unicode.caret_x(2), 6.0);
    assert_eq!(unicode.caret_x(3), 12.0);

    // Right-aligned text shifts carets by the line x offset.
    let right = layout_text(
        &mut rasterizer,
        "abc",
        &style,
        Some(60.0),
        false,
        TextAlign::Right,
    );
    assert_eq!(right.caret_x(0), 42.0);
    assert_eq!(right.caret_x(3), 60.0);

    // Soft-wrapped lines: the break offset starts the next line.
    let wrapped = layout_text(
        &mut rasterizer,
        "hello world",
        &style,
        Some(40.0),
        true,
        TextAlign::Left,
    );
    assert_eq!(wrapped.caret_x(5), 30.0);
    assert_eq!(wrapped.caret_position(6), (0.0, 8.0));
    assert_eq!(wrapped.caret_x(11), 30.0);

    // Ellipsized lines clamp offsets past the visible prefix to the prefix end.
    let trimmed = layout_text_ellipsized(
        &mut rasterizer,
        "hello world",
        &style,
        Some(42.0),
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(trimmed.caret_x(4), 24.0);
    assert_eq!(trimmed.caret_x(6), 36.0);
    assert_eq!(trimmed.caret_x(9), 36.0);
    assert_eq!(trimmed.caret_x(11), 36.0);
}

#[test]
fn hit_test_picks_nearest_boundary() {
    let mut rasterizer = BitmapTextRasterizer::new();
    let style = style8();

    let layout = layout_text(
        &mut rasterizer,
        "abc\ndef",
        &style,
        None,
        false,
        TextAlign::Left,
    );
    assert_eq!(layout.hit_test(0.0, 0.0), 0);
    assert_eq!(layout.hit_test(3.0, 0.0), 0); // tie -> earlier boundary
    assert_eq!(layout.hit_test(4.0, 0.0), 1);
    assert_eq!(layout.hit_test(7.0, 0.0), 1);
    assert_eq!(layout.hit_test(13.0, 0.0), 2);
    assert_eq!(layout.hit_test(100.0, 0.0), 3);
    assert_eq!(layout.hit_test(-50.0, -50.0), 0);
    assert_eq!(layout.hit_test(100.0, 1000.0), 7);
    assert_eq!(layout.hit_test(0.0, 12.0), 4);
    assert_eq!(layout.hit_test(f32::NAN, f32::NAN), 0);

    for (byte, line_y) in [
        (0usize, 0.0f32),
        (1, 0.0),
        (2, 0.0),
        (3, 0.0),
        (4, 8.0),
        (5, 8.0),
        (6, 8.0),
        (7, 8.0),
    ] {
        let x = layout.caret_x(byte);
        assert_eq!(layout.hit_test(x, line_y + 3.0), byte, "byte {byte}");
    }

    let right = layout_text(
        &mut rasterizer,
        "abc",
        &style,
        Some(60.0),
        false,
        TextAlign::Right,
    );
    assert_eq!(right.hit_test(41.0, 0.0), 0);
    assert_eq!(right.hit_test(46.0, 0.0), 1);

    let wrapped = layout_text(
        &mut rasterizer,
        "hello world",
        &style,
        Some(40.0),
        true,
        TextAlign::Left,
    );
    assert_eq!(wrapped.hit_test(1.0, 8.0), 6);
    assert_eq!(wrapped.hit_test(100.0, 8.0), 11);

    let trimmed = layout_text_ellipsized(
        &mut rasterizer,
        "hello world",
        &style,
        Some(42.0),
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(trimmed.hit_test(100.0, 0.0), 6);
}

#[test]
fn selection_rects_cover_lines_and_skip_newlines() {
    let mut rasterizer = BitmapTextRasterizer::new();
    let style = style8();
    let layout = layout_text(
        &mut rasterizer,
        "abc\ndef",
        &style,
        None,
        false,
        TextAlign::Left,
    );

    assert_eq!(layout.selection_rects(0, 3), vec![(0.0, 0.0, 18.0, 8.0)]);
    // Selecting the newline too adds no extra rectangle.
    assert_eq!(layout.selection_rects(0, 4), vec![(0.0, 0.0, 18.0, 8.0)]);
    assert!(layout.selection_rects(3, 4).is_empty());
    assert!(layout.selection_rects(2, 2).is_empty());
    assert_eq!(
        layout.selection_rects(0, 7),
        vec![(0.0, 0.0, 18.0, 8.0), (0.0, 8.0, 18.0, 8.0)]
    );
    assert_eq!(
        layout.selection_rects(1, 5),
        vec![(6.0, 0.0, 12.0, 8.0), (0.0, 8.0, 6.0, 8.0)]
    );
    assert_eq!(layout.selection_rects(5, 1), layout.selection_rects(1, 5));
    assert_eq!(
        layout.selection_rects(0, 100),
        vec![(0.0, 0.0, 18.0, 8.0), (0.0, 8.0, 18.0, 8.0)]
    );
    assert!(layout.selection_rects(100, 200).is_empty());

    // Mid-character offsets snap down to the preceding character boundary.
    let unicode = layout_text(
        &mut rasterizer,
        "\u{e9}a",
        &style,
        None,
        false,
        TextAlign::Left,
    );
    assert_eq!(unicode.selection_rects(0, 2), vec![(0.0, 0.0, 6.0, 8.0)]);
    assert!(unicode.selection_rects(0, 1).is_empty());
    assert_eq!(unicode.selection_rects(0, 3), vec![(0.0, 0.0, 12.0, 8.0)]);

    // Right-aligned lines shift selection rectangles with the line.
    let right = layout_text(
        &mut rasterizer,
        "abc",
        &style,
        Some(60.0),
        false,
        TextAlign::Right,
    );
    assert_eq!(right.selection_rects(1, 3), vec![(48.0, 0.0, 12.0, 8.0)]);

    // Wrapped selections split across visual lines.
    let wrapped = layout_text(
        &mut rasterizer,
        "hello world",
        &style,
        Some(40.0),
        true,
        TextAlign::Left,
    );
    assert_eq!(
        wrapped.selection_rects(3, 9),
        vec![(18.0, 0.0, 18.0, 8.0), (0.0, 8.0, 18.0, 8.0)]
    );

    // Ellipsized lines only highlight the visible prefix.
    let trimmed = layout_text_ellipsized(
        &mut rasterizer,
        "hello world",
        &style,
        Some(42.0),
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(trimmed.selection_rects(0, 11), vec![(0.0, 0.0, 36.0, 8.0)]);
    assert!(trimmed.selection_rects(6, 11).is_empty());
}

struct DegenerateRasterizer;

impl TextRasterizer for DegenerateRasterizer {
    fn measure_line(&mut self, _text: &str, _style: &TextStyle) -> TextMetrics {
        TextMetrics {
            width: f32::NAN,
            height: 0.0,
            ascent: f32::INFINITY,
            descent: f32::NAN,
            line_height: 0.0,
        }
    }

    fn rasterize_line(
        &mut self,
        _text: &str,
        _style: &TextStyle,
    ) -> Result<RasterizedText, TextError> {
        Err(TextError::Backend("unused".to_owned()))
    }
}

#[test]
fn degenerate_metrics_never_produce_nan_layout() {
    let mut rasterizer = DegenerateRasterizer;
    let style = style8();
    let layout = layout_text(
        &mut rasterizer,
        "ab\ncd",
        &style,
        Some(100.0),
        true,
        TextAlign::Center,
    );
    assert_eq!(layout.lines.len(), 2);
    assert_eq!(layout.line_height, 1.0);
    assert_eq!(layout.height, 2.0);
    // Zero-width lines centred inside the 100px constraint sit at x = 50.
    assert_eq!(layout.width, 50.0);
    assert!(
        layout
            .lines
            .iter()
            .all(|line| line.x == 50.0 && line.width == 0.0)
    );
    assert!(layout.lines.iter().all(|line| line.y.is_finite()));
    assert!(layout.metrics.ascent.is_finite());
    assert!(layout.metrics.descent.is_finite());
    assert_eq!(layout.hit_test(10.0, 10.0), 3);
    assert!(layout.selection_rects(0, 5).is_empty());
}

struct CountingRasterizer {
    inner: BitmapTextRasterizer,
    measure_calls: usize,
}

impl TextRasterizer for CountingRasterizer {
    fn measure_line(&mut self, text: &str, style: &TextStyle) -> TextMetrics {
        self.measure_calls += 1;
        self.inner.measure_line(text, style)
    }

    fn rasterize_line(
        &mut self,
        text: &str,
        style: &TextStyle,
    ) -> Result<RasterizedText, TextError> {
        self.inner.rasterize_line(text, style)
    }
}

#[test]
fn layout_measures_each_character_a_linear_number_of_times() {
    let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau";
    let characters = text.chars().count();
    let style = TextStyle::ui(8.0);

    // Wrapped: one call per character plus the empty-string baseline measure. The previous
    // cumulative-prefix implementation called measure_line O(n^2) times (~characters * characters / 2).
    let mut wrapped = CountingRasterizer {
        inner: BitmapTextRasterizer::new(),
        measure_calls: 0,
    };
    let layout = layout_text(
        &mut wrapped,
        text,
        &style,
        Some(60.0),
        true,
        TextAlign::Left,
    );
    assert!(layout.lines.len() > 3);
    assert_eq!(
        wrapped.measure_calls,
        characters + 1,
        "wrapped layout must measure each character once"
    );
    assert!(wrapped.measure_calls < characters * 2);

    // Ellipsized: one extra measurement for the ellipsis glyph; the binary search over prefix sums
    // does not call measure_line again.
    let mut ellipsized = CountingRasterizer {
        inner: BitmapTextRasterizer::new(),
        measure_calls: 0,
    };
    let trimmed = layout_text_ellipsized(
        &mut ellipsized,
        text,
        &style,
        Some(60.0),
        false,
        TextAlign::Left,
        true,
    );
    assert_eq!(trimmed.lines.len(), 1);
    assert!(trimmed.lines[0].text.ends_with('\u{2026}'));
    assert_eq!(
        ellipsized.measure_calls,
        characters + 2,
        "ellipsized layout adds exactly one ellipsis measurement"
    );

    // Multi-paragraph text: baseline measure plus one call per character across all paragraphs
    // (the trailing empty paragraph has no characters to measure).
    let mut paragraphs = CountingRasterizer {
        inner: BitmapTextRasterizer::new(),
        measure_calls: 0,
    };
    let multi = layout_text(
        &mut paragraphs,
        "abc\ndefgh\n",
        &style,
        None,
        false,
        TextAlign::Left,
    );
    assert_eq!(multi.lines.len(), 3);
    assert_eq!(paragraphs.measure_calls, 8 + 1);
}

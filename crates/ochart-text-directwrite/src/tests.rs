use ochart_text::{
    TextAlign, TextError, TextMetrics, TextRasterizer, TextStyle, layout_text,
    layout_text_ellipsized,
};

use crate::DirectWriteRasterizer;

fn lit_count(alpha: &[u8]) -> usize {
    alpha.iter().filter(|value| **value > 0).count()
}

fn soft_count(alpha: &[u8]) -> usize {
    alpha
        .iter()
        .filter(|value| **value > 0 && **value < 255)
        .count()
}

#[test]
fn measures_and_rasterizes_lines_at_physical_pixel_sizes() {
    let mut rasterizer = DirectWriteRasterizer::new().expect("DirectWrite initialises");
    assert_eq!(rasterizer.pixels_per_dip(), 1.0);
    let style = TextStyle::ui(13.0);

    let metrics = rasterizer.measure_line("OChart 123.45", &style);
    assert!(
        metrics.width > 50.0 && metrics.width < 200.0,
        "unexpected width {}",
        metrics.width
    );
    assert!(metrics.ascent > 6.0 && metrics.ascent < 18.0);
    assert!(metrics.descent > 0.0 && metrics.descent < 8.0);
    assert!(metrics.line_height >= metrics.ascent + metrics.descent);
    assert_eq!(metrics.height, metrics.line_height);

    let raster = rasterizer
        .rasterize_line("OChart 123.45", &style)
        .expect("line rasterizes");
    assert_eq!(
        raster.alpha.len(),
        (raster.width as usize) * (raster.height as usize)
    );
    assert!(metrics.width.ceil() as u32 <= raster.width);
    assert!(raster.offset_x < 0 && raster.offset_y < 0);
    assert!(raster.baseline_y > 0.0);
    let lit = lit_count(&raster.alpha);
    let soft = soft_count(&raster.alpha);
    assert!(lit > 100, "expected visible glyph pixels, got {lit}");
    assert!(soft > 20, "expected antialiased coverage, got {soft}");

    let again = rasterizer
        .rasterize_line("OChart 123.45", &style)
        .expect("second run");
    assert_eq!(raster, again, "rasterization must be deterministic");
}

#[test]
fn size_scales_metrics_and_coverage_for_dpi() {
    let mut rasterizer = DirectWriteRasterizer::new().expect("DirectWrite initialises");
    let base = TextStyle::ui(13.0);
    let scaled = TextStyle::ui(19.5); // 13px at 150% DPI

    let base_metrics = rasterizer.measure_line("MMM 888", &base);
    let scaled_metrics = rasterizer.measure_line("MMM 888", &scaled);
    let width_ratio = scaled_metrics.width / base_metrics.width;
    let height_ratio = scaled_metrics.line_height / base_metrics.line_height;
    assert!(
        (1.35..=1.65).contains(&width_ratio),
        "width ratio {width_ratio}"
    );
    assert!(
        (1.35..=1.65).contains(&height_ratio),
        "height ratio {height_ratio}"
    );
    assert!(scaled_metrics.ascent > base_metrics.ascent);

    let base_raster = rasterizer.rasterize_line("MMM 888", &base).expect("base");
    let scaled_raster = rasterizer
        .rasterize_line("MMM 888", &scaled)
        .expect("scaled");
    assert!(lit_count(&base_raster.alpha) > 100);
    assert!(lit_count(&scaled_raster.alpha) > 200);
    assert!(soft_count(&scaled_raster.alpha) > 20);
    assert!(scaled_raster.width > base_raster.width);
    assert!(scaled_raster.height > base_raster.height);

    let doubled = TextStyle::ui(26.0);
    let doubled_metrics = rasterizer.measure_line("MMM 888", &doubled);
    let double_ratio = doubled_metrics.line_height / base_metrics.line_height;
    assert!((1.8..=2.2).contains(&double_ratio), "ratio {double_ratio}");
}

#[test]
fn weight_italic_and_family_select_distinct_faces() {
    let mut rasterizer = DirectWriteRasterizer::new().expect("DirectWrite initialises");
    let regular = TextStyle::ui(16.0);
    let bold = TextStyle::ui(16.0).with_weight(700);
    let italic = TextStyle::ui(16.0).with_italic(true);
    let mono = TextStyle::mono(16.0);

    let regular_width = rasterizer.measure_line("MMMM", &regular).width;
    let bold_width = rasterizer.measure_line("MMMM", &bold).width;
    assert!(
        bold_width > regular_width,
        "bold {bold_width} should be wider than regular {regular_width}"
    );
    let regular_raster = rasterizer
        .rasterize_line("Hamburgefonstiv", &regular)
        .expect("regular");
    let bold_raster = rasterizer
        .rasterize_line("Hamburgefonstiv", &bold)
        .expect("bold");
    assert_ne!(regular_raster.alpha, bold_raster.alpha);

    let italic_raster = rasterizer
        .rasterize_line("Hamburgefonstiv", &italic)
        .expect("italic");
    assert!(lit_count(&italic_raster.alpha) > 100);
    assert_ne!(regular_raster.alpha, italic_raster.alpha);

    // Consolas is monospace: four narrow and four wide letters advance equally.
    let narrow = rasterizer.measure_line("iiii", &mono).width;
    let wide = rasterizer.measure_line("WWWW", &mono).width;
    assert!((narrow - wide).abs() < 0.5, "narrow {narrow} wide {wide}");
}

#[test]
fn handles_empty_invalid_and_missing_fonts() {
    let mut rasterizer = DirectWriteRasterizer::new().expect("DirectWrite initialises");
    let style = TextStyle::ui(13.0);

    let empty_metrics = rasterizer.measure_line("", &style);
    assert_eq!(empty_metrics.width, 0.0);
    assert!(empty_metrics.line_height > 0.0);
    let empty = rasterizer.rasterize_line("", &style).expect("empty line");
    assert!(empty.is_empty());
    assert!(empty.alpha.is_empty());
    assert!(empty.baseline_y > 0.0);

    for bad_size in [0.0, -4.0, f32::NAN, f32::INFINITY] {
        let bad = TextStyle::ui(bad_size);
        assert_eq!(rasterizer.measure_line("abc", &bad), TextMetrics::default());
        assert!(matches!(
            rasterizer.rasterize_line("abc", &bad),
            Err(TextError::InvalidArgument(_))
        ));
    }

    let missing = TextStyle {
        family: "Definitely Missing Font Family 999".to_owned(),
        ..TextStyle::ui(13.0)
    };
    assert_eq!(
        rasterizer.measure_line("abc", &missing),
        TextMetrics::default()
    );
    assert!(matches!(
        rasterizer.rasterize_line("abc", &missing),
        Err(TextError::FontNotFound(_))
    ));

    let empty_family = TextStyle {
        family: "   ".to_owned(),
        ..TextStyle::ui(13.0)
    };
    assert!(matches!(
        rasterizer.rasterize_line("abc", &empty_family),
        Err(TextError::InvalidArgument(_))
    ));

    // Characters without a glyph fall back to the font's missing-glyph box.
    let fallback = rasterizer
        .rasterize_line("\u{2603}", &style)
        .expect("fallback glyph");
    assert!(!fallback.is_empty());
}

#[test]
fn integrates_with_layout_caret_and_ellipsis() {
    let mut rasterizer = DirectWriteRasterizer::new().expect("DirectWrite initialises");
    let style = TextStyle::ui(13.0);
    let space_width = rasterizer.measure_line("hello ", &style).width;
    let max_width = space_width + 1.0;

    let layout = layout_text(
        &mut rasterizer,
        "hello world",
        &style,
        Some(max_width),
        true,
        TextAlign::Left,
    );
    assert_eq!(layout.lines.len(), 2);
    assert_eq!(layout.lines[0].text, "hello ");
    assert_eq!(layout.lines[1].text, "world");
    assert!(layout.lines[0].width <= max_width);
    assert!(layout.lines[1].width <= max_width);
    assert!((layout.line_height - rasterizer.measure_line("", &style).line_height).abs() < 1e-4);

    for byte in [0usize, 1, 3, 5, 6, 8, 11] {
        let (x, top) = layout.caret_position(byte);
        let y = top + layout.line_height * 0.5;
        assert_eq!(layout.hit_test(x, y), byte, "byte {byte}");
    }
    // Clicking far right on the second line lands at the end of the text.
    assert_eq!(layout.hit_test(10_000.0, layout.line_height * 1.5), 11);

    let trimmed = layout_text_ellipsized(
        &mut rasterizer,
        "hello world",
        &style,
        Some(max_width),
        false,
        TextAlign::Right,
        true,
    );
    assert_eq!(trimmed.lines.len(), 1);
    assert!(trimmed.lines[0].text.ends_with('\u{2026}'));
    assert!(trimmed.lines[0].width <= max_width + 0.001);
    let visible_prefix = trimmed.lines[0].text.trim_end_matches('\u{2026}');
    assert!(!visible_prefix.is_empty());
    assert_eq!(trimmed.hit_test(10_000.0, 0.0), visible_prefix.len());
    let selection = trimmed.selection_rects(0, 11);
    assert_eq!(selection.len(), 1);
    assert!(selection[0].2 > 0.0 && selection[0].2 <= max_width);
}

#[test]
fn rejects_oversized_finite_font_sizes_without_panicking() {
    let mut rasterizer = DirectWriteRasterizer::new().expect("DirectWrite initialises");

    // Regression: finite sizes above ~1.8e19 used to saturate `ceil() as u64` to `u64::MAX`,
    // overflowing on `+ 2 * padding` in debug (panic) and wrapping in release. Every one of these
    // must return `InvalidArgument` in both profiles.
    for size in [1e15_f32, 1e19, 1e20, 1e25, 1e30, 1e35, f32::MAX] {
        let style = TextStyle::ui(size);
        let result = rasterizer.rasterize_line("abc", &style);
        let rejected = matches!(&result, Err(TextError::InvalidArgument(_)));
        assert!(
            rejected,
            "size {size:e}: expected InvalidArgument, got {}",
            match &result {
                Ok(raster) => format!("Ok({}x{})", raster.width, raster.height),
                Err(error) => format!("{error:?}"),
            }
        );
    }

    // Measuring never panics for huge finite sizes either; metrics may be very large or infinite.
    for size in [1e20_f32, 1e30, f32::MAX] {
        let metrics = rasterizer.measure_line("abc", &TextStyle::ui(size));
        assert!(
            metrics.width.is_nan() || metrics.width > 0.0,
            "size {size:e}: unexpected metrics {metrics:?}"
        );
    }

    // Normal sizes still work after the rejected calls.
    let normal = rasterizer
        .rasterize_line("abc", &TextStyle::ui(13.0))
        .expect("normal size rasterizes");
    assert!(!normal.is_empty());
}

//! Shared helpers for ochart-engine integration tests: deterministic test data, a bitmap text
//! rasterizer and a decoder for the stored-deflate PNGs written by ochart-render.

#![allow(dead_code)]

use ochart_core::ClosedBar;
use ochart_engine::{Chart, ChartTheme, SeriesData, SeriesKind, StudyPlot, TimeScale};
use ochart_render::{RasterizedText, RgbaImage, TextError, TextMetrics, TextRasterizer, TextStyle};

/// 3x5 pixel font drawn with `scale` x `scale` blocks and a 1-pixel gap column (advance 4*scale).
/// Glyph height is 7*scale. Deterministic and independent of installed fonts.
pub struct MockTextRasterizer {
    scale: u32,
}

impl MockTextRasterizer {
    /// Creates a rasterizer using `scale` x `scale` pixel blocks per font pixel.
    pub fn new(scale: u32) -> Self {
        Self {
            scale: scale.max(1),
        }
    }

    fn advance(&self) -> u32 {
        4 * self.scale
    }

    fn glyph(character: char) -> [&'static str; 5] {
        match character.to_ascii_uppercase() {
            'A' => [".#.", "#.#", "###", "#.#", "#.#"],
            'B' => ["##.", "#.#", "##.", "#.#", "##."],
            'C' => [".##", "#..", "#..", "#..", ".##"],
            'D' => ["##.", "#.#", "#.#", "#.#", "##."],
            'E' => ["###", "#..", "##.", "#..", "###"],
            'F' => ["###", "#..", "##.", "#..", "#.."],
            'G' => [".##", "#..", "#.#", "#.#", ".##"],
            'H' => ["#.#", "#.#", "###", "#.#", "#.#"],
            'I' => ["###", ".#.", ".#.", ".#.", "###"],
            'J' => ["..#", "..#", "..#", "#.#", ".#."],
            'K' => ["#.#", "#.#", "##.", "#.#", "#.#"],
            'L' => ["#..", "#..", "#..", "#..", "###"],
            'M' => ["#.#", "###", "###", "#.#", "#.#"],
            'N' => ["#.#", "###", "###", "###", "#.#"],
            'O' => [".#.", "#.#", "#.#", "#.#", ".#."],
            'P' => ["##.", "#.#", "##.", "#..", "#.."],
            'Q' => [".#.", "#.#", "#.#", "###", ".##"],
            'R' => ["##.", "#.#", "##.", "#.#", "#.#"],
            'S' => [".##", "#..", ".#.", "..#", "##."],
            'T' => ["###", ".#.", ".#.", ".#.", ".#."],
            'U' => ["#.#", "#.#", "#.#", "#.#", "###"],
            'V' => ["#.#", "#.#", "#.#", "#.#", ".#."],
            'W' => ["#.#", "#.#", "###", "###", "#.#"],
            'X' => ["#.#", "#.#", ".#.", "#.#", "#.#"],
            'Y' => ["#.#", "#.#", ".#.", ".#.", ".#."],
            'Z' => ["###", "..#", ".#.", "#..", "###"],
            '0' => ["###", "#.#", "#.#", "#.#", "###"],
            '1' => [".#.", "##.", ".#.", ".#.", "###"],
            '2' => ["##.", "..#", ".#.", "#..", "###"],
            '3' => ["##.", "..#", ".#.", "..#", "##."],
            '4' => ["#.#", "#.#", "###", "..#", "..#"],
            '5' => ["###", "#..", "##.", "..#", "##."],
            '6' => [".##", "#..", "###", "#.#", "###"],
            '7' => ["###", "..#", ".#.", ".#.", ".#."],
            '8' => ["###", "#.#", "###", "#.#", "###"],
            '9' => ["###", "#.#", "###", "..#", "##."],
            '.' => ["...", "...", "...", "...", ".#."],
            ',' => ["...", "...", "...", ".#.", "#.."],
            '-' => ["...", "...", "###", "...", "..."],
            '+' => ["...", ".#.", "###", ".#.", "..."],
            '%' => ["#.#", "..#", ".#.", "#..", "#.#"],
            ':' => ["...", ".#.", "...", ".#.", "..."],
            '/' => ["..#", "..#", ".#.", "#..", "#.."],
            '?' => ["##.", "..#", ".#.", "...", ".#."],
            '!' => [".#.", ".#.", ".#.", "...", ".#."],
            '_' => ["...", "...", "...", "...", "###"],
            '(' => [".#.", "#..", "#..", "#..", ".#."],
            ')' => [".#.", "..#", "..#", "..#", ".#."],
            '[' => ["###", "#..", "#..", "#..", "###"],
            ']' => ["###", "..#", "..#", "..#", "###"],
            '|' => [".#.", ".#.", ".#.", ".#.", ".#."],
            '\u{00b7}' => ["...", "...", ".#.", "...", "..."],
            '\u{2026}' => ["...", "...", "...", "...", "#.#"],
            ' ' => ["...", "...", "...", "...", "..."],
            _ => ["###", "#.#", "#.#", "#.#", "###"],
        }
    }
}

impl TextRasterizer for MockTextRasterizer {
    fn measure_line(&mut self, text: &str, _style: &TextStyle) -> TextMetrics {
        let scale = self.scale as f32;
        TextMetrics {
            width: text.chars().count() as f32 * self.advance() as f32,
            height: 7.0 * scale,
            ascent: 6.0 * scale,
            descent: scale,
            line_height: 9.0 * scale,
        }
    }

    fn rasterize_line(
        &mut self,
        text: &str,
        _style: &TextStyle,
    ) -> Result<RasterizedText, TextError> {
        let width = text.chars().count() as u32 * self.advance();
        let height = 7 * self.scale;
        let mut alpha = vec![0u8; (width as usize) * (height as usize)];
        let scale = self.scale as usize;
        let advance = self.advance() as usize;
        for (index, character) in text.chars().enumerate() {
            let glyph = Self::glyph(character);
            let origin_x = index * advance;
            for (row, line) in glyph.iter().enumerate() {
                for (column, cell) in line.bytes().enumerate() {
                    if cell != b'#' {
                        continue;
                    }
                    let base_x = origin_x + column * scale;
                    let base_y = (1 + row) * scale;
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let x = base_x + dx;
                            let y = base_y + dy;
                            if x < width as usize && y < height as usize {
                                alpha[y * width as usize + x] = 255;
                            }
                        }
                    }
                }
            }
        }
        Ok(RasterizedText {
            width,
            height,
            offset_x: 0,
            offset_y: 0,
            baseline_y: 6.0 * self.scale as f32,
            alpha,
        })
    }
}

/// Deterministic synthetic OHLCV bars for snapshots and tests (never real market data).
///
/// Prices start near `base` and drift by `drift` per bar with two sine waves so candles, lines
/// and studies have varied shapes. Volume varies deterministically per bar.
pub fn synthetic_bars(
    count: usize,
    start_ms: i64,
    step_ms: i64,
    base: f64,
    drift: f64,
) -> Vec<ClosedBar> {
    let mut bars = Vec::with_capacity(count);
    let mut previous_close = base;
    for index in 0..count {
        let i = index as f64;
        let wave = (i * 0.37).sin() * 2.2 + (i * 0.13).cos() * 1.1;
        let close = round2(base + drift * i + wave);
        let open = round2(previous_close);
        let high = round2(open.max(close) + 0.45 + 0.3 * ((index * 7) % 5) as f64 / 5.0);
        let low = round2(open.min(close) - 0.4 - 0.25 * ((index * 3) % 4) as f64 / 4.0);
        let volume = 120.0 + ((index * 17) % 50) as f64 * 3.0;
        bars.push(
            ClosedBar::new(
                start_ms + index as i64 * step_ms,
                open,
                high,
                low,
                close,
                volume,
            )
            .expect("valid synthetic bar"),
        );
        previous_close = close;
    }
    bars
}

/// Rounds to two decimals for clean, reproducible fixture values.
pub fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Start of the golden datasets: 2026-03-02T14:30:00Z.
pub fn golden_start_ms() -> i64 {
    ochart_core::civil::days_from_civil(2026, 3, 2) * 86_400_000 + (14 * 60 + 30) * 60_000
}

/// Builds the standard 80-bar 1m candle dataset used by golden snapshots.
pub fn golden_series() -> Vec<ClosedBar> {
    synthetic_bars(80, golden_start_ms(), 60_000, 100.0, 0.15)
}

/// Renders a chart to an RGBA image through the interpreter and CPU reference rasterizer,
/// returning the display-list item count and the image.
pub fn render_chart(chart: &Chart, width: u32, height: u32) -> (usize, RgbaImage) {
    let list = chart.build_display_list();
    let mut renderer = ochart_render::Renderer::new();
    let mut text = MockTextRasterizer::new(2);
    let frame = renderer.build_frame(&list, width, height, chart.theme.background, &mut text);
    let image = ochart_render::rasterize(&frame, width, height);
    (list.items.len(), image)
}

/// Simple moving average of closes; warmup entries are NaN so renderers skip them.
pub fn sma(values: &[f64], period: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if period == 0 {
        return out;
    }
    let mut sum = 0.0;
    for (index, value) in values.iter().enumerate() {
        sum += value;
        if index >= period {
            sum -= values[index - period];
        }
        if index + 1 >= period {
            out[index] = sum / period as f64;
        }
    }
    out
}

/// Exponential-style oscillator bounded roughly to 20..80 from closes.
pub fn oscillator(closes: &[f64]) -> Vec<f64> {
    closes
        .iter()
        .enumerate()
        .map(|(index, close)| {
            let i = index as f64;
            50.0 + (i * 0.31).sin() * 18.0 + (close.fract() - 0.5) * 10.0
        })
        .collect()
}

/// Small zero-centred momentum histogram.
pub fn momentum(closes: &[f64]) -> Vec<f64> {
    closes
        .iter()
        .enumerate()
        .map(|(index, close)| {
            let previous = if index == 0 {
                *close
            } else {
                closes[index - 1]
            };
            (close - previous) * 1.6
        })
        .collect()
}

/// Builds a standard 600x380 single-pane candle chart with the given theme, bar width and
/// optional overlay SMA study.
pub fn golden_candle_chart(theme: ChartTheme, bar_width: f32, with_sma: bool) -> Chart {
    let bars = golden_series();
    let closes: Vec<f64> = bars.iter().map(ClosedBar::close).collect();
    let mut series = SeriesData::new("DEMO:BTCUSD", SeriesKind::Candles, bars);
    series.key = String::from("DEMO:BTCUSD");
    let mut chart =
        Chart::new(ochart_render::Rect::new(0.0, 0.0, 600.0, 380.0), series).with_theme(theme);
    chart.panes[0].time_scale = TimeScale::with_bar_width(bar_width);
    if with_sma {
        chart.panes[0].add_study(StudyPlot::overlay(
            "sma",
            "sma5",
            "SMA 5",
            ochart_engine::PlotKind::Line,
            chart.theme.series[1],
            sma(&closes, 5),
        ));
    }
    chart.refresh_scales();
    chart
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
    assert!(bytes.len() > 8, "PNG too short");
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
                assert_eq!(&data[8..], &[8, 6, 0, 0, 0]);
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => saw_iend = true,
            _ => panic!("unexpected PNG chunk"),
        }
        offset += 12 + length;
    }
    assert!(saw_iend);
    assert_eq!(&idat[..2], &[0x78, 0x01]);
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
        assert_eq!(header, 0);
    }
    let checksum = read_u32_be(&idat[pos..pos + 4]);
    assert_eq!(checksum, adler32(&filtered));
    let row_bytes = width as usize * 4;
    let mut rgba = Vec::with_capacity(row_bytes * height as usize);
    for row in 0..height as usize {
        let start = row * (row_bytes + 1);
        assert_eq!(filtered[start], 0);
        rgba.extend_from_slice(&filtered[start + 1..start + 1 + row_bytes]);
    }
    (width, height, rgba)
}

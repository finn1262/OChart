//! Shared helpers for ochart-render integration tests: a deterministic bitmap rasterizer and a
//! minimal decoder for the stored-deflate PNGs produced by the crate.

use ochart_render::{RasterizedText, TextError, TextMetrics, TextRasterizer, TextStyle};

/// 3x5 pixel font drawn with `scale` x `scale` blocks and a 1-pixel gap column.
pub struct TestBitmapRasterizer {
    scale: u32,
}

impl TestBitmapRasterizer {
    /// Creates a rasterizer using `scale` x `scale` pixel blocks per font pixel.
    pub fn new(scale: u32) -> Self {
        Self {
            scale: scale.max(1),
        }
    }

    fn advance(&self) -> u32 {
        4 * self.scale
    }

    fn bitmap_height(&self) -> u32 {
        7 * self.scale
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
            '-' => ["...", "...", "###", "...", "..."],
            '+' => ["...", ".#.", "###", ".#.", "..."],
            '%' => ["#.#", "..#", ".#.", "#..", "#.#"],
            ':' => ["...", ".#.", "...", ".#.", "..."],
            '/' => ["..#", "..#", ".#.", "#..", "#.."],
            '?' => ["##.", "..#", ".#.", "...", ".#."],
            '!' => [".#.", ".#.", ".#.", "...", ".#."],
            ',' => ["...", "...", "...", ".#.", "#.."],
            '_' => ["...", "...", "...", "...", "###"],
            '\u{2026}' => ["...", "...", "...", "...", "#.#"],
            ' ' => ["...", "...", "...", "...", "..."],
            _ => ["###", "#.#", "#.#", "#.#", "###"],
        }
    }
}

impl TextRasterizer for TestBitmapRasterizer {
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
        let height = self.bitmap_height();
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

/// Decodes the stored-deflate RGBA PNG subset produced by `ochart_render::encode_png`,
/// verifying chunk CRCs and the zlib Adler32 checksum.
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
                assert_eq!(data.len(), 13);
                width = read_u32_be(&data[..4]);
                height = read_u32_be(&data[4..8]);
                assert_eq!(&data[8..], &[8, 6, 0, 0, 0]);
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => {
                assert!(data.is_empty());
                saw_iend = true;
            }
            other => panic!("unexpected chunk {other:?}"),
        }
        offset += 12 + length;
    }
    assert!(saw_iend);
    assert_eq!(offset, bytes.len());
    assert_eq!(&idat[..2], &[0x78, 0x01]);
    let mut pos = 2usize;
    let mut filtered = Vec::new();
    loop {
        let header = idat[pos];
        let len = u16::from_le_bytes([idat[pos + 1], idat[pos + 2]]) as usize;
        let nlen = u16::from_le_bytes([idat[pos + 3], idat[pos + 4]]);
        assert_eq!(nlen, !(len as u16));
        filtered.extend_from_slice(&idat[pos + 5..pos + 5 + len]);
        pos += 5 + len;
        if header == 1 {
            break;
        }
        assert_eq!(header, 0);
    }
    let checksum = read_u32_be(&idat[pos..pos + 4]);
    assert_eq!(checksum, adler32(&filtered));
    assert_eq!(pos + 4, idat.len());

    let row_bytes = width as usize * 4;
    let mut rgba = Vec::with_capacity(row_bytes * height as usize);
    for row in 0..height as usize {
        let start = row * (row_bytes + 1);
        assert_eq!(filtered[start], 0, "filter byte");
        rgba.extend_from_slice(&filtered[start + 1..start + 1 + row_bytes]);
    }
    (width, height, rgba)
}

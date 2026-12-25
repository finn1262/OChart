//! Minimal std-only PNG encoder for CPU-rasterized reference images.
//!
//! The encoder writes an 8-bit RGBA (color type 6) PNG whose `IDAT` payload is a zlib stream of
//! stored deflate blocks (filter type 0 on every scanline). Stored blocks keep the encoder tiny
//! and dependency-free; every chunk carries a CRC32 and the zlib stream carries an Adler32.

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
const MAX_STORED_BLOCK: usize = 65_535;
const ADLER_MODULUS: u32 = 65_521;

const fn make_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut index = 0usize;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 != 0 {
                0xEDB8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
}

const CRC32_TABLE: [u32; 256] = make_crc32_table();

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        let index = ((crc ^ u32::from(byte)) & 0xFF) as usize;
        crc = CRC32_TABLE[index] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

fn adler32(bytes: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in bytes {
        a = (a + u32::from(byte)) % ADLER_MODULUS;
        b = (b + a) % ADLER_MODULUS;
    }
    (b << 16) | a
}

/// Encodes `width` x `height` straight-alpha RGBA pixels as a PNG file.
///
/// `rgba` is read row-major, four bytes per pixel. Missing bytes are encoded as zero and extra
/// bytes are ignored, so malformed input never panics. A zero width or height, or dimensions
/// whose byte size overflows, produce an empty vector.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    encode_png_inner(width, height, rgba).unwrap_or_default()
}

fn encode_png_inner(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }
    let row_bytes = usize::try_from(width).ok()?.checked_mul(4)?;
    let rows = usize::try_from(height).ok()?;
    let filtered_len = row_bytes.checked_add(1)?.checked_mul(rows)?;
    let mut filtered = Vec::new();
    filtered.try_reserve_exact(filtered_len).ok()?;
    for row in 0..rows {
        filtered.push(0);
        let row_start = row.checked_mul(row_bytes)?;
        for offset in 0..row_bytes {
            filtered.push(
                rgba.get(row_start.checked_add(offset)?)
                    .copied()
                    .unwrap_or(0),
            );
        }
    }

    let mut zlib = Vec::new();
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut chunks = filtered.chunks(MAX_STORED_BLOCK);
    let mut wrote_block = false;
    while let Some(chunk) = chunks.next() {
        wrote_block = true;
        let is_final = chunks.len() == 0;
        let length = u16::try_from(chunk.len()).ok()?;
        zlib.push(if is_final { 0x01 } else { 0x00 });
        zlib.extend_from_slice(&length.to_le_bytes());
        zlib.extend_from_slice(&(!length).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    if !wrote_block {
        // Unreachable for positive dimensions, kept for completeness.
        zlib.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    }
    zlib.extend_from_slice(&adler32(&filtered).to_be_bytes());

    let mut header = [0u8; 13];
    header[..4].copy_from_slice(&width.to_be_bytes());
    header[4..8].copy_from_slice(&height.to_be_bytes());
    header[8] = 8; // bit depth
    header[9] = 6; // color type: truecolor with alpha
    header[10] = 0; // compression: deflate
    header[11] = 0; // filter method: adaptive
    header[12] = 0; // interlace: none

    let mut out = Vec::new();
    out.extend_from_slice(&PNG_SIGNATURE);
    write_chunk(&mut out, b"IHDR", &header)?;
    write_chunk(&mut out, b"IDAT", &zlib)?;
    write_chunk(&mut out, b"IEND", &[])?;
    Some(out)
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) -> Option<()> {
    let length = u32::try_from(data.len()).ok()?;
    out.extend_from_slice(&length.to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_u32_be(bytes: &[u8]) -> u32 {
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    /// Independent decoder for the stored-deflate PNG subset produced by this encoder.
    pub(crate) fn decode_stored_png(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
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

    #[test]
    fn checksum_reference_vectors() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(adler32(b""), 1);
    }

    #[test]
    fn encodes_and_roundtrips_pixels() {
        let mut rgba = Vec::new();
        for index in 0..(7u32 * 5u32) {
            rgba.extend_from_slice(&[
                (index * 7) as u8,
                (index * 13) as u8,
                (255 - index * 3) as u8,
                if index % 2 == 0 { 255 } else { 64 },
            ]);
        }
        let png = encode_png(7, 5, &rgba);
        assert_eq!(&png[..8], &PNG_SIGNATURE);
        let (width, height, decoded) = decode_stored_png(&png);
        assert_eq!((width, height), (7, 5));
        assert_eq!(decoded, rgba);
        // Encoding is deterministic.
        assert_eq!(png, encode_png(7, 5, &rgba));
    }

    #[test]
    fn multiple_scanlines_roundtrip_with_filter_bytes() {
        let rgba: Vec<u8> = (0..(3u32 * 4u32 * 4u32))
            .map(|value| (value * 5) as u8)
            .collect();
        let png = encode_png(4, 3, &rgba);
        let (width, height, decoded) = decode_stored_png(&png);
        assert_eq!((width, height), (4, 3));
        assert_eq!(decoded, rgba);
    }

    #[test]
    fn short_pixel_input_is_zero_padded_and_extra_ignored() {
        let png = encode_png(2, 1, &[1, 2, 3]);
        let (width, height, decoded) = decode_stored_png(&png);
        assert_eq!((width, height), (2, 1));
        assert_eq!(decoded, vec![1, 2, 3, 0, 0, 0, 0, 0]);

        let extra = encode_png(1, 1, &[9, 8, 7, 6, 5, 4, 3, 2]);
        let (_, _, decoded) = decode_stored_png(&extra);
        assert_eq!(decoded, vec![9, 8, 7, 6]);
    }

    #[test]
    fn zero_dimensions_or_overflow_return_empty() {
        assert!(encode_png(0, 4, &[]).is_empty());
        assert!(encode_png(4, 0, &[]).is_empty());
        assert!(encode_png(0, 0, &[]).is_empty());
        // 2^32 * 2^32 bytes overflows usize arithmetic on 64-bit targets.
        assert!(encode_png(u32::MAX, u32::MAX, &[]).is_empty());
    }

    #[test]
    fn multi_block_stored_deflate_roundtrip() {
        // 64x64 RGBA = 16384 bytes per row block + 1 filter byte; 300 rows exceed 65535 bytes,
        // forcing more than one stored deflate block.
        let width = 16u32;
        let height = 1200u32;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for index in 0..(width * height * 4) {
            rgba.push((index % 251) as u8);
        }
        let png = encode_png(width, height, &rgba);
        let (decoded_width, decoded_height, decoded) = decode_stored_png(&png);
        assert_eq!((decoded_width, decoded_height), (width, height));
        assert_eq!(decoded, rgba);
    }
}

//! Windows Imaging Component (WIC) image codec for PNG and BMP.
//!
//! `WicCodec` implements [`ImageCodec`] (PNG) plus inherent BMP encode/decode helpers. Each call
//! initialises COM for its thread, creates a WIC imaging factory, and releases every object
//! before returning. Images are validated against size limits before any allocation, and
//! decoded pixels are converted to straight-alpha RGBA8.

use std::ffi::c_void;

use ochart_platform::{ImageCodec, ImageData, PlatformError};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatBmp, GUID_ContainerFormatPng,
    GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppRGBA,
    IWICBitmapEncoder, IWICBitmapFrameEncode, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapEncoderNoCache, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, IPropertyBag2};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    IStream, STREAM_SEEK_SET,
};
use windows::core::{GUID, Interface};

/// Largest image side accepted for encode or decode.
const MAX_DIMENSION: u32 = 16_384;
/// Largest pixel count accepted for encode or decode (32 mepixels: 128 MiB RGBA, about 256 MiB
/// peak while decoding converts BGRA and swizzles to RGBA).
const MAX_PIXELS: u64 = 33_554_432;
/// Largest encoded payload accepted by the decoder (256 MiB).
const MAX_ENCODED_BYTES: usize = 256 * 1024 * 1024;

/// Balances `CoInitializeEx` for the duration of one codec call.
struct ComGuard {
    uninitialize: bool,
}

impl ComGuard {
    fn new() -> Self {
        // SAFETY: CoInitializeEx initialises COM on the calling thread. S_OK and S_FALSE both
        // require a matching CoUninitialize; RPC_E_CHANGED_MODE means the host already chose a
        // mode, in which case we must not uninitialise.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            uninitialize: result.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            // SAFETY: paired with the successful CoInitializeEx in ComGuard::new on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn create_factory() -> Result<IWICImagingFactory, PlatformError> {
    // SAFETY: COM is initialised by ComGuard; CLSID_WICImagingFactory is the registered WIC
    // imaging factory class and an in-process server.
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|error| PlatformError::windows(&error))?;
    Ok(factory)
}

fn validate_dimensions(width: u32, height: u32) -> Result<(), PlatformError> {
    if width == 0 || height == 0 {
        return Err(PlatformError::invalid_argument(
            "image dimensions must be non-zero",
        ));
    }
    if width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(PlatformError::invalid_argument(format!(
            "image dimensions {width}x{height} exceed the {MAX_DIMENSION} pixel limit"
        )));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(PlatformError::invalid_argument(format!(
            "image with {pixels} pixels exceeds the {MAX_PIXELS} pixel limit"
        )));
    }
    Ok(())
}

fn validate_image(image: &ImageData) -> Result<(), PlatformError> {
    validate_dimensions(image.width, image.height)?;
    let expected = (image.width as usize)
        .checked_mul(image.height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| PlatformError::invalid_argument("image dimensions overflow"))?;
    if image.rgba.len() != expected {
        return Err(PlatformError::invalid_argument(format!(
            "image buffer has {} bytes but {}x{} RGBA needs {expected}",
            image.rgba.len(),
            image.width,
            image.height
        )));
    }
    Ok(())
}

/// Encodes `image` with WIC using `container` (PNG or BMP) and returns the file bytes.
fn encode_image(image: &ImageData, container: &GUID) -> Result<Vec<u8>, PlatformError> {
    validate_image(image)?;
    let _com = ComGuard::new();
    let factory = create_factory()?;

    // SAFETY: COM is initialised; a null HGLOBAL asks COM to allocate a growable memory stream
    // that is freed when the last reference is released (`fdeleteonrelease = true`).
    let stream: IStream = unsafe { CreateStreamOnHGlobal(HGLOBAL(std::ptr::null_mut()), true) }
        .map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: factory and container GUID are valid for the call; no vendor preference.
    let encoder: IWICBitmapEncoder = unsafe { factory.CreateEncoder(container, std::ptr::null()) }
        .map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: encoder and stream are live; no-cache writes straight to the stream.
    unsafe { encoder.Initialize(&stream, WICBitmapEncoderNoCache) }
        .map_err(|error| PlatformError::windows(&error))?;
    let mut frame: Option<IWICBitmapFrameEncode> = None;
    let mut options: Option<IPropertyBag2> = None;
    // SAFETY: both out pointers are valid for CreateNewFrame.
    unsafe { encoder.CreateNewFrame(&mut frame, &mut options) }
        .map_err(|error| PlatformError::windows(&error))?;
    let frame = frame.ok_or_else(|| PlatformError::windows(&"WIC returned no frame encoder"))?;
    // SAFETY: a null property bag selects encoder defaults.
    unsafe { frame.Initialize(None::<&IPropertyBag2>) }
        .map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: frame is live; dimensions were validated.
    unsafe { frame.SetSize(image.width, image.height) }
        .map_err(|error| PlatformError::windows(&error))?;

    let mut pixel_format = GUID_WICPixelFormat32bppBGRA;
    // SAFETY: frame is live; pixel_format points to a GUID the encoder may overwrite with its
    // nearest supported format.
    unsafe { frame.SetPixelFormat(&mut pixel_format) }
        .map_err(|error| PlatformError::windows(&error))?;

    let (buffer, stride) = if pixel_format == GUID_WICPixelFormat32bppBGRA {
        (swizzle_rgba_to_bgra(&image.rgba), image.width * 4)
    } else if pixel_format == GUID_WICPixelFormat32bppRGBA {
        (image.rgba.clone(), image.width * 4)
    } else if pixel_format == GUID_WICPixelFormat24bppBGR {
        (
            pack_rgb24(&image.rgba, image.width, image.height),
            padded_24_stride(image.width),
        )
    } else {
        return Err(PlatformError::unsupported(format!(
            "WIC negotiated an unsupported pixel format {pixel_format:?}"
        )));
    };
    // SAFETY: buffer holds `height` rows of `stride` bytes for the negotiated format.
    unsafe { frame.WritePixels(image.height, stride, &buffer) }
        .map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: frame is live and fully written.
    unsafe { frame.Commit() }.map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: encoder is live and every frame is committed.
    unsafe { encoder.Commit() }.map_err(|error| PlatformError::windows(&error))?;

    // SAFETY: rewind the memory stream to its start before reading the encoded bytes.
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None) }
        .map_err(|error| PlatformError::windows(&error))?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let mut read = 0u32;
        // SAFETY: chunk is writable for chunk.len() bytes and `read` is a valid out pointer.
        let status = unsafe {
            stream.Read(
                chunk.as_mut_ptr().cast::<c_void>(),
                chunk.len() as u32,
                Some(&mut read),
            )
        };
        if status.is_err() {
            return Err(PlatformError::windows(&status));
        }
        if read == 0 {
            break;
        }
        let read = read as usize;
        if bytes.len() + read > MAX_ENCODED_BYTES {
            return Err(PlatformError::invalid_argument(
                "encoded image exceeds the size limit",
            ));
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    if bytes.is_empty() {
        return Err(PlatformError::new(
            ochart_platform::PlatformErrorKind::Windows,
            "WIC encoder produced no bytes",
        ));
    }
    Ok(bytes)
}

/// Decodes a WIC-supported container (PNG or BMP) into straight-alpha RGBA8.
fn decode_image(bytes: &[u8]) -> Result<ImageData, PlatformError> {
    if bytes.is_empty() {
        return Err(PlatformError::invalid_argument("image bytes are empty"));
    }
    if bytes.len() > MAX_ENCODED_BYTES {
        return Err(PlatformError::invalid_argument(
            "encoded image exceeds the size limit",
        ));
    }
    let _com = ComGuard::new();
    let factory = create_factory()?;
    // SAFETY: factory is live; CreateStream returns an empty WIC stream object.
    let wic_stream =
        unsafe { factory.CreateStream() }.map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: `bytes` stays alive and immutable for the whole decode; WIC only reads from it.
    unsafe { wic_stream.InitializeFromMemory(bytes) }
        .map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: IWICStream derives from IStream; casting returns the same live COM object.
    let stream: IStream = wic_stream
        .cast()
        .map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: stream is live; a null vendor GUID accepts any decoder and metadata is cached on load.
    let decoder = unsafe {
        factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
    }
    .map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: decoder is live; the first frame (index 0) is requested.
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|error| PlatformError::windows(&error))?;
    let mut width = 0u32;
    let mut height = 0u32;
    // SAFETY: both out pointers are valid.
    unsafe { frame.GetSize(&mut width, &mut height) }
        .map_err(|error| PlatformError::windows(&error))?;
    validate_dimensions(width, height)?;
    // SAFETY: frame is live and converts to the base bitmap source interface.
    let source: IWICBitmapSource = frame
        .cast()
        .map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: factory is live; CreateFormatConverter returns a new converter object.
    let converter = unsafe { factory.CreateFormatConverter() }
        .map_err(|error| PlatformError::windows(&error))?;
    // SAFETY: source is a live bitmap source; converting to 32bppBGRA uses no palette and no
    // dithering, which WIC supports for every PNG/BMP source format.
    unsafe {
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .map_err(|error| PlatformError::windows(&error))?;
    let stride = width
        .checked_mul(4)
        .ok_or_else(|| PlatformError::invalid_argument("image row stride overflow"))?;
    let byte_len = (stride as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| PlatformError::invalid_argument("image buffer size overflow"))?;
    let mut bgra = vec![0u8; byte_len];
    // SAFETY: the whole image is requested (null rect) and `bgra` holds height rows of `stride`
    // bytes for the converter's 32bppBGRA output.
    unsafe { converter.CopyPixels(std::ptr::null(), stride, &mut bgra) }
        .map_err(|error| PlatformError::windows(&error))?;
    let rgba = swizzle_bgra_to_rgba(&bgra);
    ImageData::new(width, height, rgba)
}

fn swizzle_rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut bgra = vec![0u8; rgba.len()];
    for (destination, source) in bgra
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(rgba.as_chunks::<4>().0.iter())
    {
        destination[0] = source[2];
        destination[1] = source[1];
        destination[2] = source[0];
        destination[3] = source[3];
    }
    bgra
}

fn swizzle_bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut rgba = vec![0u8; bgra.len()];
    for (destination, source) in rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(bgra.as_chunks::<4>().0.iter())
    {
        destination[0] = source[2];
        destination[1] = source[1];
        destination[2] = source[0];
        destination[3] = source[3];
    }
    rgba
}

fn padded_24_stride(width: u32) -> u32 {
    let row_bytes = width * 3;
    (row_bytes + 3) & !3
}

/// Packs RGBA8 pixels into top-down 24bpp BGR rows with 4-byte alignment.
fn pack_rgb24(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let stride = padded_24_stride(width) as usize;
    let row_pixels = width as usize;
    let mut packed = vec![0u8; stride * height as usize];
    if row_pixels == 0 {
        return packed;
    }
    for (row, source_row) in rgba.as_chunks::<4>().0.chunks(row_pixels).enumerate() {
        let destination_row = &mut packed[row * stride..row * stride + row_pixels * 3];
        for (destination, source) in destination_row
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(source_row.iter())
        {
            destination[0] = source[2];
            destination[1] = source[1];
            destination[2] = source[0];
        }
    }
    packed
}

/// WIC-backed image codec (PNG through [`ImageCodec`], BMP through inherent methods).
///
/// The codec is stateless; each call opens its own COM apartment reference and WIC factory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WicCodec;

impl WicCodec {
    /// Creates a WIC codec.
    pub const fn new() -> Self {
        Self
    }

    /// Encodes `image` as a BMP file.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the image is invalid or encoding fails.
    pub fn encode_bmp(&mut self, image: &ImageData) -> Result<Vec<u8>, PlatformError> {
        encode_image(image, &GUID_ContainerFormatBmp)
    }

    /// Decodes a BMP file into straight-alpha RGBA8 pixels.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError`] when the bytes are not a valid BMP image or exceed size limits.
    pub fn decode_bmp(&mut self, bytes: &[u8]) -> Result<ImageData, PlatformError> {
        decode_image(bytes)
    }
}

impl ImageCodec for WicCodec {
    fn encode_png(&mut self, image: &ImageData) -> Result<Vec<u8>, PlatformError> {
        encode_image(image, &GUID_ContainerFormatPng)
    }

    fn decode_png(&mut self, bytes: &[u8]) -> Result<ImageData, PlatformError> {
        decode_image(bytes)
    }
}

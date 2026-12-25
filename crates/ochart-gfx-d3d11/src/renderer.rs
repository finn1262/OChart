//! Direct3D 11 spike renderer: instanced candles, grid, textured axis strips and recovery.

use std::ffi::c_void;
use std::fmt;
use std::mem::size_of;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1, D3D11_PRIMITIVE_TOPOLOGY_LINELIST,
    D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BUFFER_DESC, D3D11_COMPARISON_ALWAYS, D3D11_CPU_ACCESS_WRITE,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CULL_NONE, D3D11_FILL_SOLID,
    D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_INSTANCE_DATA,
    D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE,
    D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11_RASTERIZER_DESC, D3D11_SAMPLER_DESC,
    D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT,
    D3D11CreateDeviceAndSwapChain, ID3D11Buffer, ID3D11DepthStencilView, ID3D11Device,
    ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11Query, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32G32_FLOAT,
    DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_UNKNOWN, DXGI_MODE_DESC,
    DXGI_MODE_SCALING_UNSPECIFIED, DXGI_MODE_SCANLINE_ORDER_UNSPECIFIED, DXGI_RATIONAL,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
    IDXGIDevice, IDXGISwapChain,
};
use windows::core::{BOOL, HRESULT, Interface, PCSTR};

use crate::shader::{ShaderError, ShaderSet, compile_all};

const BACKGROUND_COLOR: [f32; 4] = [0.070_588_24, 0.094_117_65, 0.125_490_2, 1.0];
const GRID_COLOR: [f32; 4] = [0.125, 0.157, 0.196, 1.0];
const UP_COLOR: [f32; 4] = [0.149, 0.651, 0.604, 1.0];
const DOWN_COLOR: [f32; 4] = [0.937, 0.325, 0.314, 1.0];

const CANDLE_VERTICES_PER_INSTANCE: u32 = 12;
const CANDLE_STRIDE: u32 = size_of::<CandleInstance>() as u32;
const GRID_VERTEX_BYTES: u32 = size_of::<GridVertex>() as u32;
const TEXT_VERTEX_BYTES: u32 = size_of::<TextView>() as u32;
const MAX_GRID_LINES: usize = 128;
const GRID_BUFFER_BYTES: u32 = (MAX_GRID_LINES * 2 * size_of::<GridVertex>()) as u32;
const TEXT_BUFFER_BYTES: u32 = (12 * size_of::<TextView>()) as u32;
const CANDLE_CONSTANT_BYTES: u32 = 96;
const MAX_CANDLES: usize = 2_000_000;

/// Errors produced by the Direct3D 11 spike renderer.
#[derive(Debug)]
pub enum GfxError {
    /// A Win32, DXGI or Direct3D call failed.
    Windows(windows::core::Error),
    /// The embedded HLSL failed to compile.
    Shader(ShaderError),
    /// A required COM object was not produced.
    MissingObject(&'static str),
    /// An argument or frame description was invalid.
    InvalidArgument(&'static str),
    /// The device was removed or reset; the caller should rebuild the renderer.
    DeviceLost {
        /// HRESULT returned by the failing operation.
        operation_hresult: u32,
        /// Device removed reason, or zero when unavailable.
        removed_reason: i32,
    },
}

impl GfxError {
    /// True when the device was removed or reset and recovery is required.
    pub fn is_device_lost(&self) -> bool {
        matches!(self, Self::DeviceLost { .. })
    }
}

impl fmt::Display for GfxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Windows(error) => write!(formatter, "Direct3D/DXGI error: {error}"),
            Self::Shader(error) => write!(formatter, "shader compilation failed: {error}"),
            Self::MissingObject(what) => write!(formatter, "Direct3D did not return {what}"),
            Self::InvalidArgument(message) => formatter.write_str(message),
            Self::DeviceLost {
                operation_hresult,
                removed_reason,
            } => write!(
                formatter,
                "Direct3D device lost (operation 0x{operation_hresult:08x}, reason 0x{removed_reason:08x})"
            ),
        }
    }
}

impl std::error::Error for GfxError {}

impl From<windows::core::Error> for GfxError {
    fn from(error: windows::core::Error) -> Self {
        Self::Windows(error)
    }
}

impl From<ShaderError> for GfxError {
    fn from(error: ShaderError) -> Self {
        Self::Shader(error)
    }
}

/// One synthetic or real candle uploaded to the GPU instance buffer.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CandleInstance {
    /// Logical slot index in candle units (0.0 for the first bar).
    pub index: f32,
    /// Open price.
    pub open: f32,
    /// High price.
    pub high: f32,
    /// Low price.
    pub low: f32,
    /// Close price.
    pub close: f32,
}

/// Pixel rectangle in window client coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl PixelRect {
    /// Right edge in pixels.
    pub fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }

    /// Bottom edge in pixels.
    pub fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }

    fn fits(self, viewport_width: u32, viewport_height: u32) -> bool {
        let Some(right) = self.x.checked_add(self.width) else {
            return false;
        };
        let Some(bottom) = self.y.checked_add(self.height) else {
            return false;
        };
        self.width > 0 && self.height > 0 && right <= viewport_width && bottom <= viewport_height
    }
}

/// BGRA pixel upload for one axis strip texture.
#[derive(Debug, Clone, Copy)]
pub struct TextureUpload<'a> {
    /// Opaque BGRA pixels, four bytes per pixel, row-major.
    pub pixels: &'a [u8],
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
}

/// Axis-strip textures uploaded before a frame is rendered.
#[derive(Debug, Clone, Copy)]
pub struct AxisTextures<'a> {
    /// Price-axis strip at the right edge of the plot.
    pub price: TextureUpload<'a>,
    /// Time-axis strip below the plot.
    pub time: TextureUpload<'a>,
}

/// Per-frame camera and layout description.
#[derive(Debug, Clone, Copy)]
pub struct FrameRequest<'a> {
    /// Plot rectangle that receives the grid and candles.
    pub plot: PixelRect,
    /// Destination rectangle for the price-axis texture.
    pub price_strip: PixelRect,
    /// Destination rectangle for the time-axis texture.
    pub time_strip: PixelRect,
    /// Visible logical x range in candle slots: [x_min, x_max].
    pub x_range: [f32; 2],
    /// Visible price range: [y_min, y_max].
    pub y_range: [f32; 2],
    /// Vertical grid line positions in client pixels.
    pub vertical_grid_pixels: &'a [f32],
    /// Horizontal grid line positions in client pixels.
    pub horizontal_grid_pixels: &'a [f32],
    /// Present sync interval: 0 for uncapped, 1 for vsync.
    pub sync_interval: u32,
}

/// Adapter and shader facts reported by the renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendInfo {
    /// DXGI adapter description.
    pub adapter: String,
    /// Direct3D feature level string.
    pub feature_level: &'static str,
    /// Total bytecode bytes produced by the six embedded HLSL shaders.
    pub shader_bytes: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct GridVertex {
    x: f32,
    y: f32,
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct TextView {
    x: f32,
    y: f32,
    u: f32,
    v: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CandleConstants {
    viewport: [f32; 4],
    plot: [f32; 4],
    x_range: [f32; 4],
    y_range: [f32; 4],
    up_color: [f32; 4],
    down_color: [f32; 4],
}

struct CandlePipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    constants: ID3D11Buffer,
}

struct GridPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    vertices: ID3D11Buffer,
}

struct TextPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    vertices: ID3D11Buffer,
}

struct AxisTexture {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
}

/// Direct3D 11 renderer for the M0 spike scene.
pub struct Renderer {
    hwnd: isize,
    width: u32,
    height: u32,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain,
    render_target: Option<ID3D11RenderTargetView>,
    rasterizer: ID3D11RasterizerState,
    sampler: ID3D11SamplerState,
    frame_query: ID3D11Query,
    candle_pipeline: CandlePipeline,
    grid_pipeline: GridPipeline,
    text_pipeline: TextPipeline,
    candle_buffer: Option<ID3D11Buffer>,
    candle_count: u32,
    candles: Vec<CandleInstance>,
    axis_textures: [Option<AxisTexture>; 2],
    backend: BackendInfo,
}

impl Renderer {
    /// Creates the device, flip-model swap chain, pipelines and buffers for a window handle.
    pub fn new(hwnd: isize, width: u32, height: u32) -> Result<Self, GfxError> {
        Self::build(hwnd, width, height, Vec::new())
    }

    fn build(
        hwnd: isize,
        width: u32,
        height: u32,
        candles: Vec<CandleInstance>,
    ) -> Result<Self, GfxError> {
        if hwnd == 0 {
            return Err(GfxError::InvalidArgument("window handle must be non-zero"));
        }
        if width == 0 || height == 0 {
            return Err(GfxError::InvalidArgument(
                "swap-chain dimensions must be non-zero",
            ));
        }
        validate_candles(&candles)?;

        let (device, context, swap_chain, feature_level) =
            create_device_and_swapchain(hwnd, width, height)?;
        let render_target = Some(create_render_target(&device, &swap_chain)?);
        let rasterizer = create_rasterizer(&device)?;
        let sampler = create_sampler(&device)?;
        let frame_query = create_event_query(&device)?;

        let shaders = compile_all()?;
        let backend = BackendInfo {
            adapter: query_adapter_name(&device).unwrap_or_else(|_| "unknown adapter".to_owned()),
            feature_level: feature_level_name(feature_level),
            shader_bytes: shaders.total_bytes(),
        };
        let candle_pipeline = create_candle_pipeline(&device, &shaders)?;
        let grid_pipeline = create_grid_pipeline(&device, &shaders)?;
        let text_pipeline = create_text_pipeline(&device, &shaders)?;

        let mut renderer = Self {
            hwnd,
            width,
            height,
            device,
            context,
            swap_chain,
            render_target,
            rasterizer,
            sampler,
            frame_query,
            candle_pipeline,
            grid_pipeline,
            text_pipeline,
            candle_buffer: None,
            candle_count: 0,
            candles: Vec::new(),
            axis_textures: [None, None],
            backend,
        };
        renderer.set_candles(&candles)?;
        Ok(renderer)
    }

    /// Adapter and shader facts for benchmark output.
    pub fn backend_info(&self) -> &BackendInfo {
        &self.backend
    }

    /// Current swap-chain size in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Uploads the complete candle set as one immutable instanced vertex buffer.
    pub fn set_candles(&mut self, candles: &[CandleInstance]) -> Result<(), GfxError> {
        validate_candles(candles)?;
        let byte_len = candles
            .len()
            .checked_mul(size_of::<CandleInstance>())
            .ok_or(GfxError::InvalidArgument("candle buffer size overflow"))?;
        let byte_len_u32 = u32::try_from(byte_len)
            .map_err(|_| GfxError::InvalidArgument("candle buffer exceeds 4 GiB"))?;

        let buffer = if candles.is_empty() {
            None
        } else {
            // SAFETY: The candle slice is a contiguous C-layout array; bytes remain valid for the
            // duration of CreateBuffer, which copies the initial data synchronously.
            let bytes =
                unsafe { std::slice::from_raw_parts(candles.as_ptr().cast::<u8>(), byte_len) };
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: byte_len_u32,
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            Some(create_buffer(&self.device, &desc, Some(bytes))?)
        };
        self.candle_buffer = buffer;
        self.candle_count = u32::try_from(candles.len())
            .map_err(|_| GfxError::InvalidArgument("candle count exceeds u32"))?;
        self.candles = candles.to_vec();
        Ok(())
    }

    /// Uploads the two axis-strip textures, recreating them when their dimensions change.
    pub fn update_axis_textures(&mut self, textures: &AxisTextures<'_>) -> Result<(), GfxError> {
        self.update_axis_texture(0, &textures.price)?;
        self.update_axis_texture(1, &textures.time)?;
        Ok(())
    }

    fn update_axis_texture(
        &mut self,
        slot: usize,
        upload: &TextureUpload<'_>,
    ) -> Result<(), GfxError> {
        if upload.width == 0 || upload.height == 0 {
            return Err(GfxError::InvalidArgument(
                "axis texture dimensions must be non-zero",
            ));
        }
        let expected = (upload.width as usize)
            .checked_mul(upload.height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(GfxError::InvalidArgument("axis texture size overflow"))?;
        if upload.pixels.len() != expected {
            return Err(GfxError::InvalidArgument(
                "axis texture pixel length does not match its dimensions",
            ));
        }
        let pitch = upload
            .width
            .checked_mul(4)
            .ok_or(GfxError::InvalidArgument("axis texture pitch overflow"))?;

        if let Some(existing) = self.axis_textures[slot].as_ref()
            && existing.width == upload.width
            && existing.height == upload.height
        {
            // SAFETY: The texture is not bound as a shader resource while this update runs
            // (the text pass unbinds it before returning), and the source buffer is valid.
            unsafe {
                self.context.UpdateSubresource(
                    &existing.texture,
                    0,
                    None,
                    upload.pixels.as_ptr().cast(),
                    pitch,
                    0,
                );
            }
            return Ok(());
        }

        let texture = create_axis_texture(&self.device, upload, pitch)?;
        self.axis_textures[slot] = Some(texture);
        Ok(())
    }

    /// Resizes the swap chain and recreates its render target.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), GfxError> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        if width == self.width && height == self.height {
            return Ok(());
        }
        let no_targets: Option<&[Option<ID3D11RenderTargetView>]> = None;
        let no_depth: Option<&ID3D11DepthStencilView> = None;
        // SAFETY: Unbinding the render target and dropping the view before ResizeBuffers is the
        // required DXGI sequence; both references are valid.
        unsafe {
            self.context.OMSetRenderTargets(no_targets, no_depth);
        }
        self.render_target = None;

        // SAFETY: The swap chain is valid and all direct/indirect back-buffer references are
        // released above; ResizeBuffers reallocates the two flip-model buffers.
        let result = unsafe {
            self.swap_chain.ResizeBuffers(
                2,
                width,
                height,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        };
        if let Err(error) = result {
            return Err(self.map_dxgi_error(error));
        }
        let render_target = create_render_target(&self.device, &self.swap_chain)?;
        self.render_target = Some(render_target);
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// Consumes this renderer and rebuilds the device, swap chain and pipelines.
    ///
    /// All DXGI objects are dropped before the replacement is created: a flip-model swap chain
    /// holds exclusive use of the window until it is released, so the old renderer must not stay
    /// alive while the new one is built.
    pub fn recover(self) -> Result<Self, GfxError> {
        let hwnd = self.hwnd;
        let width = self.width;
        let height = self.height;
        let candles = self.candles.clone();
        drop(self);
        Self::build(hwnd, width, height, candles)
    }

    /// Renders one frame and presents it.
    pub fn render(&mut self, frame: &FrameRequest<'_>) -> Result<(), GfxError> {
        validate_ranges(frame)?;
        if !frame.plot.fits(self.width, self.height) {
            return Err(GfxError::InvalidArgument(
                "plot rectangle must be non-empty and inside the viewport",
            ));
        }
        if !frame.price_strip.fits(self.width, self.height)
            || !frame.time_strip.fits(self.width, self.height)
        {
            return Err(GfxError::InvalidArgument(
                "axis strip rectangles must be non-empty and inside the viewport",
            ));
        }

        let constants = CandleConstants {
            viewport: [self.width as f32, self.height as f32, 0.0, 0.0],
            plot: [
                frame.plot.x as f32,
                frame.plot.y as f32,
                frame.plot.width as f32,
                frame.plot.height as f32,
            ],
            x_range: [
                frame.x_range[0],
                frame.x_range[1],
                self.candle_count as f32,
                0.0,
            ],
            y_range: [frame.y_range[0], frame.y_range[1], 0.0, 0.0],
            up_color: UP_COLOR,
            down_color: DOWN_COLOR,
        };
        write_dynamic(
            &self.context,
            &self.candle_pipeline.constants,
            &[constants],
            CANDLE_CONSTANT_BYTES,
        )?;

        let grid_vertices = build_grid_vertices(
            self.width,
            self.height,
            frame.vertical_grid_pixels,
            frame.horizontal_grid_pixels,
        );
        if !grid_vertices.is_empty() {
            write_dynamic(
                &self.context,
                &self.grid_pipeline.vertices,
                &grid_vertices,
                GRID_BUFFER_BYTES,
            )?;
        }

        let target = self
            .render_target
            .as_ref()
            .ok_or(GfxError::MissingObject("render target view"))?;
        let targets = [Some(target.clone())];
        let no_depth: Option<&ID3D11DepthStencilView> = None;
        // SAFETY: All COM objects are valid and owned by this renderer; none are null.
        unsafe {
            self.context.OMSetRenderTargets(Some(&targets), no_depth);
            self.context
                .ClearRenderTargetView(target, &BACKGROUND_COLOR);
            self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: self.width as f32,
                Height: self.height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
        }

        let plot_scissor = RECT {
            left: frame.plot.x as i32,
            top: frame.plot.y as i32,
            right: frame.plot.right() as i32,
            bottom: frame.plot.bottom() as i32,
        };
        let full_scissor = RECT {
            left: 0,
            top: 0,
            right: self.width as i32,
            bottom: self.height as i32,
        };

        // SAFETY: Scissor state and the rasterizer state (scissor enabled, cull none) are valid.
        unsafe {
            self.context.RSSetState(&self.rasterizer);
            self.context.RSSetScissorRects(Some(&[plot_scissor]));
        }

        if !grid_vertices.is_empty() {
            draw_grid(
                &self.context,
                &self.grid_pipeline,
                grid_vertices.len() as u32,
            );
        }
        if self.candle_count > 0
            && let Some(buffer) = self.candle_buffer.as_ref()
        {
            draw_candles(
                &self.context,
                &self.candle_pipeline,
                buffer,
                self.candle_count,
            );
        }

        // SAFETY: Full-viewport scissor and the text pipeline state are valid.
        unsafe {
            self.context.RSSetScissorRects(Some(&[full_scissor]));
            self.context.IASetInputLayout(&self.text_pipeline.layout);
            self.context
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.VSSetShader(&self.text_pipeline.vs, None);
            self.context.PSSetShader(&self.text_pipeline.ps, None);
            let samplers = [Some(self.sampler.clone())];
            self.context.PSSetSamplers(0, Some(&samplers));
        }
        if let Some(texture) = self.axis_textures[0].as_ref() {
            draw_axis_texture(
                &self.context,
                &self.text_pipeline,
                texture,
                frame.price_strip,
                self.width,
                self.height,
            )?;
        }
        if let Some(texture) = self.axis_textures[1].as_ref() {
            draw_axis_texture(
                &self.context,
                &self.text_pipeline,
                texture,
                frame.time_strip,
                self.width,
                self.height,
            )?;
        }
        let unbound: [Option<ID3D11ShaderResourceView>; 1] = [None];
        // SAFETY: Clearing the pixel-shader resource slot avoids holding a bound SRV between
        // frames, which keeps UpdateSubresource on the next frame free of binding hazards.
        unsafe {
            self.context.PSSetShaderResources(0, Some(&unbound));
        }

        // SAFETY: Present is called on the valid swap chain with a valid sync interval.
        let present = unsafe {
            self.swap_chain
                .Present(frame.sync_interval, DXGI_PRESENT(0))
        };
        if present == DXGI_ERROR_DEVICE_REMOVED || present == DXGI_ERROR_DEVICE_RESET {
            return Err(self.device_lost_error(present));
        }
        if let Err(error) = present.ok() {
            return Err(self.map_dxgi_error(error));
        }
        if frame.sync_interval == 0 {
            self.wait_for_gpu()?;
        }
        Ok(())
    }

    fn wait_for_gpu(&self) -> Result<(), GfxError> {
        // SAFETY: The event query belongs to this device and the context is immediate; End marks
        // the query after the submitted frame. GetData with flag 0 waits for completion.
        let end_result = unsafe {
            self.context.End(&self.frame_query);
            let mut done = BOOL::default();
            self.context.GetData(
                &self.frame_query,
                Some((&mut done as *mut BOOL).cast()),
                size_of::<BOOL>() as u32,
                0,
            )
        };
        end_result.map_err(|error| self.map_dxgi_error(error))
    }

    fn map_dxgi_error(&self, error: windows::core::Error) -> GfxError {
        let code = error.code();
        if code == DXGI_ERROR_DEVICE_REMOVED || code == DXGI_ERROR_DEVICE_RESET {
            self.device_lost_error(code)
        } else {
            GfxError::Windows(error)
        }
    }

    fn device_lost_error(&self, operation: HRESULT) -> GfxError {
        // SAFETY: GetDeviceRemovedReason is valid on any live device object and returns the
        // reason HRESULT when the device has been removed.
        let removed_reason = unsafe { self.device.GetDeviceRemovedReason() }
            .err()
            .map(|error| error.code().0)
            .unwrap_or(0);
        GfxError::DeviceLost {
            operation_hresult: operation.0 as u32,
            removed_reason,
        }
    }
}

fn validate_candles(candles: &[CandleInstance]) -> Result<(), GfxError> {
    if candles.len() > MAX_CANDLES {
        return Err(GfxError::InvalidArgument(
            "candle count exceeds the 2,000,000 instance limit",
        ));
    }
    for candle in candles {
        let finite = candle.index.is_finite()
            && candle.open.is_finite()
            && candle.high.is_finite()
            && candle.low.is_finite()
            && candle.close.is_finite();
        if !finite {
            return Err(GfxError::InvalidArgument("candle fields must be finite"));
        }
    }
    Ok(())
}

fn validate_ranges(frame: &FrameRequest<'_>) -> Result<(), GfxError> {
    let ranges = [frame.x_range, frame.y_range];
    for range in ranges {
        if !range[0].is_finite() || !range[1].is_finite() || range[1] <= range[0] {
            return Err(GfxError::InvalidArgument(
                "camera ranges must be finite with max greater than min",
            ));
        }
    }
    if frame
        .vertical_grid_pixels
        .iter()
        .chain(frame.horizontal_grid_pixels.iter())
        .any(|value| !value.is_finite())
    {
        return Err(GfxError::InvalidArgument(
            "grid pixel positions must be finite",
        ));
    }
    Ok(())
}

fn create_device_and_swapchain(
    hwnd: isize,
    width: u32,
    height: u32,
) -> Result<
    (
        ID3D11Device,
        ID3D11DeviceContext,
        IDXGISwapChain,
        D3D_FEATURE_LEVEL,
    ),
    GfxError,
> {
    let swap_desc = DXGI_SWAP_CHAIN_DESC {
        BufferDesc: DXGI_MODE_DESC {
            Width: width,
            Height: height,
            RefreshRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            ScanlineOrdering: DXGI_MODE_SCANLINE_ORDER_UNSPECIFIED,
            Scaling: DXGI_MODE_SCALING_UNSPECIFIED,
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        OutputWindow: HWND(hwnd as *mut c_void),
        Windowed: true.into(),
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        Flags: 0,
    };
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut swap_chain: Option<IDXGISwapChain> = None;
    let mut feature_level = D3D_FEATURE_LEVEL::default();

    // SAFETY: The swap-chain description references the valid window handle; all out-pointers
    // reference stack Options/D3D_FEATURE_LEVEL that are written synchronously on success.
    unsafe {
        D3D11CreateDeviceAndSwapChain(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&swap_desc),
            Some(&mut swap_chain),
            Some(&mut device),
            Some(&mut feature_level),
            Some(&mut context),
        )
    }?;

    Ok((
        device.ok_or(GfxError::MissingObject("D3D11 device"))?,
        context.ok_or(GfxError::MissingObject("D3D11 immediate context"))?,
        swap_chain.ok_or(GfxError::MissingObject("DXGI swap chain"))?,
        feature_level,
    ))
}

fn create_render_target(
    device: &ID3D11Device,
    swap_chain: &IDXGISwapChain,
) -> Result<ID3D11RenderTargetView, GfxError> {
    // SAFETY: Buffer 0 of a render-target swap chain is a valid ID3D11Texture2D.
    let back_buffer: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0) }?;
    let mut view: Option<ID3D11RenderTargetView> = None;
    // SAFETY: The back buffer is valid for the device and the out-pointer references a stack Option.
    unsafe { device.CreateRenderTargetView(&back_buffer, None, Some(&mut view)) }?;
    view.ok_or(GfxError::MissingObject("render target view"))
}

fn create_rasterizer(device: &ID3D11Device) -> Result<ID3D11RasterizerState, GfxError> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        FrontCounterClockwise: BOOL::default(),
        DepthBias: 0,
        DepthBiasClamp: 0.0,
        SlopeScaledDepthBias: 0.0,
        DepthClipEnable: true.into(),
        ScissorEnable: true.into(),
        MultisampleEnable: false.into(),
        AntialiasedLineEnable: false.into(),
    };
    let mut state: Option<ID3D11RasterizerState> = None;
    // SAFETY: desc is a fully initialized descriptor and the out-pointer is valid.
    unsafe { device.CreateRasterizerState(&desc, Some(&mut state)) }?;
    state.ok_or(GfxError::MissingObject("rasterizer state"))
}

fn create_sampler(device: &ID3D11Device) -> Result<ID3D11SamplerState, GfxError> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: 0.0,
    };
    let mut sampler: Option<ID3D11SamplerState> = None;
    // SAFETY: desc is a fully initialized descriptor and the out-pointer is valid.
    unsafe { device.CreateSamplerState(&desc, Some(&mut sampler)) }?;
    sampler.ok_or(GfxError::MissingObject("sampler state"))
}

fn create_event_query(device: &ID3D11Device) -> Result<ID3D11Query, GfxError> {
    let desc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_EVENT,
        MiscFlags: 0,
    };
    let mut query: Option<ID3D11Query> = None;
    // SAFETY: desc is fully initialized and the out-pointer references a stack Option.
    unsafe { device.CreateQuery(&desc, Some(&mut query)) }?;
    query.ok_or(GfxError::MissingObject("event query"))
}

fn create_candle_pipeline(
    device: &ID3D11Device,
    shaders: &ShaderSet,
) -> Result<CandlePipeline, GfxError> {
    let vs = create_vertex_shader(device, &shaders.candle_vs)?;
    let ps = create_pixel_shader(device, &shaders.candle_ps)?;
    let elements = [
        instance_element(0, 0),
        instance_element(1, 4),
        instance_element(2, 8),
        instance_element(3, 12),
        instance_element(4, 16),
    ];
    let layout = create_input_layout(device, &elements, &shaders.candle_vs)?;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: CANDLE_CONSTANT_BYTES,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let constants = create_buffer(device, &desc, None)?;
    Ok(CandlePipeline {
        vs,
        ps,
        layout,
        constants,
    })
}

fn create_grid_pipeline(
    device: &ID3D11Device,
    shaders: &ShaderSet,
) -> Result<GridPipeline, GfxError> {
    let vs = create_vertex_shader(device, &shaders.grid_vs)?;
    let ps = create_pixel_shader(device, &shaders.grid_ps)?;
    let elements = [
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(c"POSITION".as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(c"COLOR".as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 8,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
    ];
    let layout = create_input_layout(device, &elements, &shaders.grid_vs)?;
    let vertices = create_dynamic_buffer(device, GRID_BUFFER_BYTES, D3D11_BIND_VERTEX_BUFFER)?;
    Ok(GridPipeline {
        vs,
        ps,
        layout,
        vertices,
    })
}

fn create_text_pipeline(
    device: &ID3D11Device,
    shaders: &ShaderSet,
) -> Result<TextPipeline, GfxError> {
    let vs = create_vertex_shader(device, &shaders.text_vs)?;
    let ps = create_pixel_shader(device, &shaders.text_ps)?;
    let elements = [
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(c"POSITION".as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(c"TEXCOORD".as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 8,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
    ];
    let layout = create_input_layout(device, &elements, &shaders.text_vs)?;
    let vertices = create_dynamic_buffer(device, TEXT_BUFFER_BYTES, D3D11_BIND_VERTEX_BUFFER)?;
    Ok(TextPipeline {
        vs,
        ps,
        layout,
        vertices,
    })
}

fn instance_element(index: u32, offset: u32) -> D3D11_INPUT_ELEMENT_DESC {
    D3D11_INPUT_ELEMENT_DESC {
        SemanticName: PCSTR(c"TEXCOORD".as_ptr().cast()),
        SemanticIndex: index,
        Format: DXGI_FORMAT_R32_FLOAT,
        InputSlot: 0,
        AlignedByteOffset: offset,
        InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
        InstanceDataStepRate: 1,
    }
}

fn create_vertex_shader(
    device: &ID3D11Device,
    bytecode: &[u8],
) -> Result<ID3D11VertexShader, GfxError> {
    let mut shader: Option<ID3D11VertexShader> = None;
    // SAFETY: bytecode is a valid compiled shader blob; the out-pointer is a stack Option.
    unsafe { device.CreateVertexShader(bytecode, None, Some(&mut shader)) }?;
    shader.ok_or(GfxError::MissingObject("vertex shader"))
}

fn create_pixel_shader(
    device: &ID3D11Device,
    bytecode: &[u8],
) -> Result<ID3D11PixelShader, GfxError> {
    let mut shader: Option<ID3D11PixelShader> = None;
    // SAFETY: bytecode is a valid compiled shader blob; the out-pointer is a stack Option.
    unsafe { device.CreatePixelShader(bytecode, None, Some(&mut shader)) }?;
    shader.ok_or(GfxError::MissingObject("pixel shader"))
}

fn create_input_layout(
    device: &ID3D11Device,
    elements: &[D3D11_INPUT_ELEMENT_DESC],
    vertex_bytecode: &[u8],
) -> Result<ID3D11InputLayout, GfxError> {
    let mut layout: Option<ID3D11InputLayout> = None;
    // SAFETY: element descriptions reference static semantic strings and the bytecode is the
    // matching compiled vertex shader; the out-pointer is a stack Option.
    unsafe { device.CreateInputLayout(elements, vertex_bytecode, Some(&mut layout)) }?;
    layout.ok_or(GfxError::MissingObject("input layout"))
}

fn create_dynamic_buffer(
    device: &ID3D11Device,
    byte_width: u32,
    bind_flag: windows::Win32::Graphics::Direct3D11::D3D11_BIND_FLAG,
) -> Result<ID3D11Buffer, GfxError> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: byte_width,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: bind_flag.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    create_buffer(device, &desc, None)
}

fn create_buffer(
    device: &ID3D11Device,
    desc: &D3D11_BUFFER_DESC,
    initial: Option<&[u8]>,
) -> Result<ID3D11Buffer, GfxError> {
    let initial_data = initial.map(|bytes| D3D11_SUBRESOURCE_DATA {
        pSysMem: bytes.as_ptr().cast(),
        SysMemPitch: 0,
        SysMemSlicePitch: 0,
    });
    let initial_pointer = initial_data
        .as_ref()
        .map(|data| data as *const D3D11_SUBRESOURCE_DATA);
    let mut buffer: Option<ID3D11Buffer> = None;
    // SAFETY: desc and the optional initial-data descriptor are valid for the call; the bytes
    // referenced by pSysMem outlive the synchronous CreateBuffer call.
    unsafe { device.CreateBuffer(desc, initial_pointer, Some(&mut buffer)) }?;
    buffer.ok_or(GfxError::MissingObject("buffer"))
}

fn create_axis_texture(
    device: &ID3D11Device,
    upload: &TextureUpload<'_>,
    pitch: u32,
) -> Result<AxisTexture, GfxError> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: upload.width,
        Height: upload.height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: upload.pixels.as_ptr().cast(),
        SysMemPitch: pitch,
        SysMemSlicePitch: pitch.saturating_mul(upload.height),
    };
    let mut texture: Option<ID3D11Texture2D> = None;
    // SAFETY: desc and initial describe the caller's pixel slice; CreateTexture2D copies the
    // initial data synchronously. The out-pointer references a stack Option.
    unsafe { device.CreateTexture2D(&desc, Some(&initial), Some(&mut texture)) }?;
    let texture = texture.ok_or(GfxError::MissingObject("axis texture"))?;
    let mut view: Option<ID3D11ShaderResourceView> = None;
    // SAFETY: texture is a valid shader-resource texture and the out-pointer is a stack Option.
    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view)) }?;
    let view = view.ok_or(GfxError::MissingObject("axis texture view"))?;
    Ok(AxisTexture {
        texture,
        view,
        width: upload.width,
        height: upload.height,
    })
}

fn write_dynamic<T>(
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    data: &[T],
    capacity_bytes: u32,
) -> Result<(), GfxError> {
    let byte_len = size_of::<T>()
        .checked_mul(data.len())
        .ok_or(GfxError::InvalidArgument("dynamic buffer size overflow"))?;
    if byte_len > capacity_bytes as usize {
        return Err(GfxError::InvalidArgument(
            "dynamic buffer write exceeds its capacity",
        ));
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: buffer is a dynamic buffer created with CPU write access; Map returns a writable
    // pointer for the buffer, which is released by the paired Unmap below.
    unsafe { context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)) }?;
    if byte_len > 0 {
        if mapped.pData.is_null() {
            // SAFETY: The buffer is still mapped; Unmap must pair with the successful Map.
            unsafe { context.Unmap(buffer, 0) };
            return Err(GfxError::MissingObject("mapped dynamic buffer pointer"));
        }
        // SAFETY: mapped.pData points to at least capacity_bytes >= byte_len writable bytes and
        // the source slice is valid for byte_len bytes; regions do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr().cast::<u8>(),
                mapped.pData.cast::<u8>(),
                byte_len,
            );
            context.Unmap(buffer, 0);
        }
    } else {
        // SAFETY: Pair the successful Map even when there is nothing to copy.
        unsafe { context.Unmap(buffer, 0) };
    }
    Ok(())
}

fn build_grid_vertices(
    width: u32,
    height: u32,
    vertical_grid_pixels: &[f32],
    horizontal_grid_pixels: &[f32],
) -> Vec<GridVertex> {
    let mut vertices =
        Vec::with_capacity((vertical_grid_pixels.len() + horizontal_grid_pixels.len()) * 2);
    let width_f = width as f32;
    let height_f = height as f32;
    let mut added_lines = 0usize;
    for &pixel_x in vertical_grid_pixels {
        if added_lines >= MAX_GRID_LINES {
            break;
        }
        let x = pixel_x / width_f * 2.0 - 1.0;
        vertices.push(GridVertex {
            x,
            y: -1.0,
            color: GRID_COLOR,
        });
        vertices.push(GridVertex {
            x,
            y: 1.0,
            color: GRID_COLOR,
        });
        added_lines += 1;
    }
    for &pixel_y in horizontal_grid_pixels {
        if added_lines >= MAX_GRID_LINES {
            break;
        }
        let y = 1.0 - pixel_y / height_f * 2.0;
        vertices.push(GridVertex {
            x: -1.0,
            y,
            color: GRID_COLOR,
        });
        vertices.push(GridVertex {
            x: 1.0,
            y,
            color: GRID_COLOR,
        });
        added_lines += 1;
    }
    vertices
}

fn draw_grid(context: &ID3D11DeviceContext, pipeline: &GridPipeline, vertex_count: u32) {
    let buffers = [Some(pipeline.vertices.clone())];
    let stride = GRID_VERTEX_BYTES;
    let offset = 0u32;
    // SAFETY: The grid pipeline objects and dynamic vertex buffer are valid; the buffer was
    // written earlier this frame and holds at least vertex_count vertices.
    unsafe {
        context.IASetInputLayout(&pipeline.layout);
        context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_LINELIST);
        context.IASetVertexBuffers(0, 1, Some(buffers.as_ptr()), Some(&stride), Some(&offset));
        context.VSSetShader(&pipeline.vs, None);
        context.PSSetShader(&pipeline.ps, None);
        context.Draw(vertex_count, 0);
    }
}

fn draw_candles(
    context: &ID3D11DeviceContext,
    pipeline: &CandlePipeline,
    candle_buffer: &ID3D11Buffer,
    candle_count: u32,
) {
    let constant_buffers = [Some(pipeline.constants.clone())];
    let vertex_buffers = [Some(candle_buffer.clone())];
    let stride = CANDLE_STRIDE;
    let offset = 0u32;
    // SAFETY: The pipeline objects, constant buffer and immutable instance buffer are valid; the
    // constant buffer was written earlier this frame and the instance buffer holds candle_count
    // instances.
    unsafe {
        context.IASetInputLayout(&pipeline.layout);
        context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context.IASetVertexBuffers(
            0,
            1,
            Some(vertex_buffers.as_ptr()),
            Some(&stride),
            Some(&offset),
        );
        context.VSSetConstantBuffers(0, Some(&constant_buffers));
        context.VSSetShader(&pipeline.vs, None);
        context.PSSetShader(&pipeline.ps, None);
        context.DrawInstanced(CANDLE_VERTICES_PER_INSTANCE, candle_count, 0, 0);
    }
}

fn draw_axis_texture(
    context: &ID3D11DeviceContext,
    pipeline: &TextPipeline,
    texture: &AxisTexture,
    rect: PixelRect,
    viewport_width: u32,
    viewport_height: u32,
) -> Result<(), GfxError> {
    let x0 = rect.x as f32 / viewport_width as f32 * 2.0 - 1.0;
    let x1 = rect.right() as f32 / viewport_width as f32 * 2.0 - 1.0;
    let y0 = 1.0 - rect.y as f32 / viewport_height as f32 * 2.0;
    let y1 = 1.0 - rect.bottom() as f32 / viewport_height as f32 * 2.0;
    let vertices = [
        TextView {
            x: x0,
            y: y0,
            u: 0.0,
            v: 0.0,
        },
        TextView {
            x: x1,
            y: y0,
            u: 1.0,
            v: 0.0,
        },
        TextView {
            x: x0,
            y: y1,
            u: 0.0,
            v: 1.0,
        },
        TextView {
            x: x1,
            y: y0,
            u: 1.0,
            v: 0.0,
        },
        TextView {
            x: x1,
            y: y1,
            u: 1.0,
            v: 1.0,
        },
        TextView {
            x: x0,
            y: y1,
            u: 0.0,
            v: 1.0,
        },
    ];
    write_dynamic(context, &pipeline.vertices, &vertices, TEXT_BUFFER_BYTES)?;
    let buffers = [Some(pipeline.vertices.clone())];
    let resources = [Some(texture.view.clone())];
    let stride = TEXT_VERTEX_BYTES;
    let offset = 0u32;
    // SAFETY: The text pipeline state was bound by the caller; the vertex buffer contains six
    // vertices and the shader resource view is a valid BGRA strip texture.
    unsafe {
        context.IASetVertexBuffers(0, 1, Some(buffers.as_ptr()), Some(&stride), Some(&offset));
        context.PSSetShaderResources(0, Some(&resources));
        context.Draw(6, 0);
    }
    Ok(())
}

fn query_adapter_name(device: &ID3D11Device) -> Result<String, windows::core::Error> {
    // SAFETY: Casting the device to its DXGI interface and querying the adapter is valid on a
    // live D3D11 device; all returned COM objects are owned by this function.
    unsafe {
        let dxgi: IDXGIDevice = device.cast()?;
        let adapter = dxgi.GetAdapter()?;
        let desc = adapter.GetDesc()?;
        let end = desc
            .Description
            .iter()
            .position(|&code| code == 0)
            .unwrap_or(desc.Description.len());
        Ok(String::from_utf16_lossy(&desc.Description[..end]))
    }
}

fn feature_level_name(feature_level: D3D_FEATURE_LEVEL) -> &'static str {
    if feature_level == D3D_FEATURE_LEVEL_11_1 {
        "11.1"
    } else if feature_level == D3D_FEATURE_LEVEL_11_0 {
        "11.0"
    } else if feature_level == D3D_FEATURE_LEVEL_10_1 {
        "10.1"
    } else if feature_level == D3D_FEATURE_LEVEL_10_0 {
        "10.0"
    } else {
        "unknown"
    }
}

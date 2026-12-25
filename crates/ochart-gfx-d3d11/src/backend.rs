//! Generic Direct3D 11 2D backend implementing [`ochart_gfx::GfxBackend`].
//!
//! Every batch is drawn as one `Draw` call of a pixel-space triangle list. Solid batches bind a
//! 1x1 opaque white alpha-mask texture; textured batches bind an `R8_UNORM` alpha-mask texture
//! created or refreshed from [`DrawFrame::textures`]. The pixel shader multiplies vertex alpha by
//! the sampled coverage and outputs straight alpha, blended with `SRC_ALPHA / INV_SRC_ALPHA` for
//! color and `ONE / INV_SRC_ALPHA` for alpha. Scissor rectangles come from each batch, the vertex
//! buffer grows geometrically as needed and the swap chain is BGRA8 flip-discard. Failed device
//! calls are classified from their HRESULT (`DXGI_ERROR_DEVICE_REMOVED`, `DXGI_ERROR_DEVICE_RESET`,
//! `DXGI_ERROR_DRIVER_INTERNAL_ERROR`) and the D3D11 removed reason (`GetDeviceRemovedReason`)
//! as [`GfxErrorKind::DeviceLost`]; device-creation failures are classified from the creation
//! HRESULT.

use std::collections::{HashMap, HashSet};
use std::mem::size_of;

use ochart_gfx::{
    Batch, DrawFrame, GfxBackend, GfxError, GfxErrorKind, Scissor, TextureId, TextureUpload, Vertex,
};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER,
    D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
    D3D11_BLEND_SRC_ALPHA, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_CPU_ACCESS_READ,
    D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAP_READ, D3D11_MAP_WRITE_DISCARD,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R32G32_FLOAT,
    DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, DXGI_SWAP_CHAIN_FLAG, IDXGISwapChain};
use windows::core::{BOOL, HRESULT, PCSTR};

use crate::device::{self, DeviceError};
use crate::renderer::BackendInfo;
use crate::shader::{self, SpriteShaders};

/// Initial dynamic vertex buffer capacity in bytes; grows by powers of two on demand.
const INITIAL_VERTEX_BUFFER_BYTES: usize = 64 * 1024;
/// Stride of [`Vertex`] in the GPU input layout.
const VERTEX_BYTES: u32 = size_of::<Vertex>() as u32;
/// Size of the `float4 viewport` constant buffer.
const VIEWPORT_CONSTANT_BYTES: u32 = 16;
/// Stand-in HRESULT used when a Direct3D call succeeds but yields no COM object.
const E_FAIL: HRESULT = HRESULT(0x8000_4005u32 as i32);

fn other(message: impl Into<String>) -> GfxError {
    GfxError::new(GfxErrorKind::Other, message)
}

/// Maps a device/swap-chain creation failure, classifying device-lost HRESULTs.
///
/// Creation can fail before a device exists to query `GetDeviceRemovedReason`, so the operation
/// HRESULT itself is classified (`REMOVED`, `RESET`, `DRIVER_INTERNAL_ERROR` -> `DeviceLost`).
fn map_device_creation_error(error: DeviceError) -> GfxError {
    match error {
        DeviceError::Windows(error) => {
            let code = error.code();
            if device::is_device_lost_hresult(code) {
                GfxError::new(
                    GfxErrorKind::DeviceLost,
                    format!(
                        "Direct3D device creation failed with device-lost HRESULT 0x{:08x}: {error}",
                        code.0 as u32
                    ),
                )
            } else {
                other(format!("Direct3D device creation failed: {error}"))
            }
        }
        DeviceError::Missing(what) => other(format!("Direct3D did not return {what}")),
    }
}

fn device_lost_error(device: &ID3D11Device, operation: HRESULT) -> GfxError {
    GfxError::new(
        GfxErrorKind::DeviceLost,
        format!(
            "Direct3D device lost (operation 0x{:08x}, removed reason 0x{:08x})",
            operation.0 as u32,
            device::device_removed_reason(device) as u32
        ),
    )
}

/// Maps a failed Direct3D call, consulting both its HRESULT and the D3D11 removed reason.
fn map_windows_error(device: &ID3D11Device, error: windows::core::Error) -> GfxError {
    let code = error.code();
    let reason = device::device_removed_reason(device);
    if device::is_device_lost(code, reason) {
        device_lost_error(device, code)
    } else {
        other(format!("Direct3D call failed: {error}"))
    }
}

struct SpritePipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    constants: ID3D11Buffer,
}

struct GpuTexture {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
    alpha_hash: u64,
}

/// Direct3D 11 generic 2D renderer behind the [`GfxBackend`] contract.
///
/// Construct with a window handle through [`D3d11Backend::new`], feed frames built by
/// `ochart-render`, and call [`D3d11Backend::present`] after each render. When any call returns
/// an error with [`GfxError::is_device_lost`], consume the backend with [`D3d11Backend::recover`]
/// and re-render (textures are re-uploaded from the next [`DrawFrame`]).
pub struct D3d11Backend {
    hwnd: isize,
    width: u32,
    height: u32,
    vsync: bool,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain,
    render_target: Option<ID3D11RenderTargetView>,
    rasterizer: ID3D11RasterizerState,
    blend: ID3D11BlendState,
    sampler: ID3D11SamplerState,
    pipeline: SpritePipeline,
    white_view: ID3D11ShaderResourceView,
    textures: HashMap<TextureId, GpuTexture>,
    vertex_buffer: Option<ID3D11Buffer>,
    vertex_capacity: usize,
    backend: BackendInfo,
}

impl D3d11Backend {
    /// Creates the device, flip-discard swap chain, 2D pipeline, states and white fallback texture.
    ///
    /// `hwnd` is the raw Win32 window handle, `width`/`height` are physical pixels and `vsync`
    /// selects a sync interval of 1 when presenting (0 means uncapped). A creation failure whose
    /// HRESULT is `DXGI_ERROR_DEVICE_REMOVED`, `DXGI_ERROR_DEVICE_RESET` or
    /// `DXGI_ERROR_DRIVER_INTERNAL_ERROR` is returned as `GfxErrorKind::DeviceLost`.
    pub fn new(hwnd: isize, width: u32, height: u32, vsync: bool) -> Result<Self, GfxError> {
        if hwnd == 0 {
            return Err(other("window handle must be non-zero"));
        }
        if width == 0 || height == 0 {
            return Err(other("swap-chain dimensions must be non-zero"));
        }
        let bundle = device::create_device_and_swapchain(hwnd, width, height)
            .map_err(map_device_creation_error)?;
        let device = bundle.device;
        let context = bundle.context;
        let swap_chain = bundle.swap_chain;
        let render_target = device::create_render_target(&device, &swap_chain)
            .map_err(|error| map_windows_error(&device, error))?;
        let shaders = shader::compile_sprite()
            .map_err(|error| other(format!("sprite shader compilation failed: {error}")))?;
        let pipeline = create_pipeline(&device, &shaders)
            .map_err(|error| map_windows_error(&device, error))?;
        let rasterizer =
            create_rasterizer(&device).map_err(|error| map_windows_error(&device, error))?;
        let blend =
            create_blend_state(&device).map_err(|error| map_windows_error(&device, error))?;
        let sampler = create_sampler(&device).map_err(|error| map_windows_error(&device, error))?;
        let (white_texture, white_view) = create_alpha_texture(&device, &[255u8], 1, 1)
            .map_err(|error| map_windows_error(&device, error))?;
        drop(white_texture);
        let backend = BackendInfo {
            adapter: device::query_adapter_name(&device)
                .unwrap_or_else(|_| "unknown adapter".to_owned()),
            feature_level: device::feature_level_name(bundle.feature_level),
            shader_bytes: shaders.total_bytes(),
        };
        Ok(Self {
            hwnd,
            width,
            height,
            vsync,
            device,
            context,
            swap_chain,
            render_target: Some(render_target),
            rasterizer,
            blend,
            sampler,
            pipeline,
            white_view,
            textures: HashMap::new(),
            vertex_buffer: None,
            vertex_capacity: 0,
            backend,
        })
    }

    /// Adapter, feature level and compiled sprite bytecode facts.
    pub fn backend_info(&self) -> &BackendInfo {
        &self.backend
    }

    /// Current swap-chain size in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Whether presentation uses a sync interval of 1.
    pub fn vsync(&self) -> bool {
        self.vsync
    }

    /// Number of alpha-mask textures currently cached on the GPU.
    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }

    /// Resizes the swap chain and recreates its render target view.
    ///
    /// A zero width or height is a no-op (minimized window). On failure the render target is
    /// released; a device-lost failure must be followed by [`D3d11Backend::recover`].
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), GfxError> {
        if width == 0 || height == 0 || (width == self.width && height == self.height) {
            return Ok(());
        }
        let unbound: [Option<ID3D11ShaderResourceView>; 1] = [None];
        let no_targets: Option<&[Option<ID3D11RenderTargetView>]> = None;
        let no_depth: Option<&ID3D11DepthStencilView> = None;
        // SAFETY: Unbinding the pixel-shader resource slot and render target before releasing
        // the view is the required DXGI resize sequence; all references are valid.
        unsafe {
            self.context.PSSetShaderResources(0, Some(&unbound));
            self.context.OMSetRenderTargets(no_targets, no_depth);
        }
        self.render_target = None;
        // SAFETY: The swap chain is valid and all references to its back buffers were released
        // above; ResizeBuffers reallocates the two flip-model buffers.
        let result = unsafe {
            self.swap_chain.ResizeBuffers(
                device::SWAP_CHAIN_BUFFER_COUNT,
                width,
                height,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        };
        if let Err(error) = result {
            return Err(map_windows_error(&self.device, error));
        }
        let render_target = device::create_render_target(&self.device, &self.swap_chain)
            .map_err(|error| map_windows_error(&self.device, error))?;
        self.render_target = Some(render_target);
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// Validates `frame`, uploads textures and records every batch into the back buffer.
    ///
    /// The frame size must equal the current swap-chain size. Textures referenced by
    /// [`DrawFrame::textures`] are created, updated in place when their content hash changes, or
    /// evicted when no longer listed. Call [`D3d11Backend::present`] after rendering.
    pub fn render(&mut self, frame: &DrawFrame) -> Result<(), GfxError> {
        frame.validate()?;
        if frame.width != self.width || frame.height != self.height {
            return Err(other(format!(
                "frame size {}x{} does not match swap-chain size {}x{}; call resize first",
                frame.width, frame.height, self.width, self.height
            )));
        }
        let unbound: [Option<ID3D11ShaderResourceView>; 1] = [None];
        // SAFETY: Unbinding pixel-shader resource slot 0 releases any texture left bound by the
        // previous frame so textures can be updated or evicted safely.
        unsafe {
            self.context.PSSetShaderResources(0, Some(&unbound));
        }
        self.sync_textures(&frame.textures)?;
        self.write_viewport_constants()?;

        let target = self
            .render_target
            .as_ref()
            .ok_or_else(|| other("render target is unavailable after a failed resize"))?
            .clone();
        let targets = [Some(target.clone())];
        let no_depth: Option<&ID3D11DepthStencilView> = None;
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.width as f32,
            Height: self.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let samplers = [Some(self.sampler.clone())];
        let constants = [Some(self.pipeline.constants.clone())];
        // SAFETY: All COM objects belong to this backend and remain alive for the calls; the
        // render target view matches the current swap-chain size and every pipeline slot takes
        // its expected shader, layout, sampler, blend and rasterizer objects.
        unsafe {
            self.context.OMSetRenderTargets(Some(&targets), no_depth);
            self.context.ClearRenderTargetView(&target, &frame.clear);
            self.context.RSSetViewports(Some(&[viewport]));
            self.context.RSSetState(&self.rasterizer);
            self.context.OMSetBlendState(&self.blend, None, 0xFFFF_FFFF);
            self.context.IASetInputLayout(&self.pipeline.layout);
            self.context
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.VSSetShader(&self.pipeline.vs, None);
            self.context.PSSetShader(&self.pipeline.ps, None);
            self.context.PSSetSamplers(0, Some(&samplers));
            self.context.VSSetConstantBuffers(0, Some(&constants));
        }

        for batch in &frame.batches {
            if batch.vertices.is_empty() {
                continue;
            }
            self.draw_batch(batch)?;
        }

        // SAFETY: Clearing the pixel-shader resource slot releases the texture bound by the last
        // batch before the frame is presented.
        unsafe {
            self.context.PSSetShaderResources(0, Some(&unbound));
        }
        Ok(())
    }

    /// Presents the rendered back buffer using the configured sync interval.
    ///
    /// Positive success codes such as `DXGI_STATUS_OCCLUDED` are treated as success; a failed
    /// Present is classified as device-lost from its HRESULT or the D3D11 removed reason.
    pub fn present(&mut self) -> Result<(), GfxError> {
        let sync_interval = u32::from(self.vsync);
        // SAFETY: Present is called on the valid swap chain with sync interval 0 or 1.
        let result = unsafe { self.swap_chain.Present(sync_interval, DXGI_PRESENT(0)) };
        if result.0 >= 0 {
            return Ok(());
        }
        let reason = device::device_removed_reason(&self.device);
        if device::is_device_lost(result, reason) {
            return Err(device_lost_error(&self.device, result));
        }
        Err(other(format!(
            "Direct3D Present failed (0x{:08x}): {}",
            result.0 as u32,
            windows::core::Error::from_hresult(result)
        )))
    }

    /// Consumes this backend and rebuilds the device, swap chain, pipeline and caches.
    ///
    /// Every DXGI object is dropped before the replacement is created so the flip-model swap
    /// chain releases the window first. The replacement starts with an empty texture cache.
    pub fn recover(self) -> Result<Self, GfxError> {
        let hwnd = self.hwnd;
        let width = self.width;
        let height = self.height;
        let vsync = self.vsync;
        drop(self);
        Self::new(hwnd, width, height, vsync)
    }

    /// Reads the current back buffer back to CPU memory as straight-alpha RGBA8 pixels.
    ///
    /// Intended for GPU snapshot tests and manual verification; call after [`Self::render`] and
    /// before [`Self::present`], because flip-discard presentation discards the back-buffer
    /// contents. Returns `(width, height, rgba)` with `width * height * 4` bytes.
    pub fn read_back_buffer_rgba(&self) -> Result<(u32, u32, Vec<u8>), GfxError> {
        // SAFETY: Buffer 0 of the flip-model swap chain is a valid BGRA8 texture with the
        // current swap-chain dimensions.
        let back_buffer: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(0) }
            .map_err(|error| map_windows_error(&self.device, error))?;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: self.width,
            Height: self.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        // SAFETY: desc describes a CPU-readable staging texture; the out-pointer is a stack Option.
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut staging)) }
            .map_err(|error| map_windows_error(&self.device, error))?;
        let staging = staging.ok_or_else(|| other("Direct3D did not return a staging texture"))?;
        // SAFETY: Both textures are valid, share dimensions and BGRA8 format, and the staging
        // texture is not bound to any pipeline stage.
        unsafe {
            self.context.CopyResource(&staging, &back_buffer);
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: The staging texture was created with CPU read access; Map returns a readable
        // pointer for one subresource released by the paired Unmap below.
        let map_result = unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        };
        if let Err(error) = map_result {
            return Err(map_windows_error(&self.device, error));
        }
        if mapped.pData.is_null() {
            // SAFETY: Unmap pairs with the successful Map above.
            unsafe {
                self.context.Unmap(&staging, 0);
            }
            return Err(other("mapped staging texture pointer was null"));
        }
        let width = self.width as usize;
        let height = self.height as usize;
        let Some(len) = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4))
        else {
            // SAFETY: Unmap pairs with the successful Map above.
            unsafe {
                self.context.Unmap(&staging, 0);
            }
            return Err(other("back-buffer readback size overflow"));
        };
        let row_pitch = mapped.RowPitch as usize;
        let mut rgba = vec![0u8; len];
        // SAFETY: The staging texture is mapped for reading with at least RowPitch bytes per
        // row for Height rows; each row contains width BGRA8 pixels.
        unsafe {
            let base = mapped.pData.cast::<u8>();
            for y in 0..height {
                let row = std::slice::from_raw_parts(base.add(y * row_pitch), width * 4);
                let target = &mut rgba[y * width * 4..(y + 1) * width * 4];
                for x in 0..width {
                    let source = &row[x * 4..x * 4 + 4];
                    target[x * 4] = source[2];
                    target[x * 4 + 1] = source[1];
                    target[x * 4 + 2] = source[0];
                    target[x * 4 + 3] = source[3];
                }
            }
            self.context.Unmap(&staging, 0);
        }
        Ok((self.width, self.height, rgba))
    }

    fn sync_textures(&mut self, uploads: &[TextureUpload]) -> Result<(), GfxError> {
        let live: HashSet<TextureId> = uploads.iter().map(|upload| upload.id).collect();
        self.textures.retain(|id, _| live.contains(id));
        for upload in uploads {
            let hash = fnv1a64(&upload.alpha);
            if let Some(existing) = self.textures.get_mut(&upload.id)
                && existing.width == upload.width
                && existing.height == upload.height
            {
                if existing.alpha_hash != hash {
                    // SAFETY: No pipeline stage references the texture (all resource slots were
                    // unbound), its dimensions match the upload, and `alpha` holds
                    // width * height bytes as checked by `DrawFrame::validate`.
                    unsafe {
                        self.context.UpdateSubresource(
                            &existing.texture,
                            0,
                            None,
                            upload.alpha.as_ptr().cast(),
                            upload.width,
                            0,
                        );
                    }
                    existing.alpha_hash = hash;
                }
                continue;
            }
            let (texture, view) =
                create_alpha_texture(&self.device, &upload.alpha, upload.width, upload.height)
                    .map_err(|error| map_windows_error(&self.device, error))?;
            self.textures.insert(
                upload.id,
                GpuTexture {
                    texture,
                    view,
                    width: upload.width,
                    height: upload.height,
                    alpha_hash: hash,
                },
            );
        }
        Ok(())
    }

    fn write_viewport_constants(&mut self) -> Result<(), GfxError> {
        let data: [f32; 4] = [self.width as f32, self.height as f32, 0.0, 0.0];
        let buffer = self.pipeline.constants.clone();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: The constant buffer is a dynamic buffer with CPU write access owned by this
        // backend; Map returns a writable pointer released by the paired Unmap below.
        let map_result = unsafe {
            self.context
                .Map(&buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
        };
        if let Err(error) = map_result {
            return Err(map_windows_error(&self.device, error));
        }
        if mapped.pData.is_null() {
            // SAFETY: Unmap pairs with the successful Map above.
            unsafe {
                self.context.Unmap(&buffer, 0);
            }
            return Err(other("mapped constant buffer pointer was null"));
        }
        let bytes = size_of::<[f32; 4]>();
        debug_assert_eq!(bytes, VIEWPORT_CONSTANT_BYTES as usize);
        // SAFETY: pData is writable for the constant buffer (>= 16 bytes) and `data` is a valid
        // 16-byte source that does not overlap it.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr().cast::<u8>(),
                mapped.pData.cast::<u8>(),
                bytes,
            );
            self.context.Unmap(&buffer, 0);
        }
        Ok(())
    }

    fn ensure_vertex_capacity(&mut self, required_bytes: usize) -> Result<(), GfxError> {
        if self.vertex_capacity >= required_bytes {
            return Ok(());
        }
        let capacity = INITIAL_VERTEX_BUFFER_BYTES
            .max(required_bytes)
            .checked_next_power_of_two()
            .ok_or_else(|| other("vertex buffer capacity overflow"))?;
        let byte_width =
            u32::try_from(capacity).map_err(|_| other("vertex buffer exceeds 4 GiB"))?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: byte_width,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let buffer = create_buffer(&self.device, &desc, None)
            .map_err(|error| map_windows_error(&self.device, error))?;
        self.vertex_buffer = Some(buffer);
        self.vertex_capacity = capacity;
        Ok(())
    }

    fn upload_vertices(
        &mut self,
        buffer: &ID3D11Buffer,
        vertices: &[Vertex],
        byte_len: usize,
    ) -> Result<(), GfxError> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: The vertex buffer is a dynamic buffer with CPU write access owned by this
        // backend; Map returns a writable pointer released by the paired Unmap below.
        let map_result = unsafe {
            self.context
                .Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
        };
        if let Err(error) = map_result {
            return Err(map_windows_error(&self.device, error));
        }
        if mapped.pData.is_null() {
            // SAFETY: Unmap pairs with the successful Map above.
            unsafe {
                self.context.Unmap(buffer, 0);
            }
            return Err(other("mapped vertex buffer pointer was null"));
        }
        // SAFETY: pData is writable for the buffer's capacity (>= byte_len) and `vertices`
        // spans byte_len valid bytes; the regions do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(
                vertices.as_ptr().cast::<u8>(),
                mapped.pData.cast::<u8>(),
                byte_len,
            );
            self.context.Unmap(buffer, 0);
        }
        Ok(())
    }

    fn draw_batch(&mut self, batch: &Batch) -> Result<(), GfxError> {
        let Some(scissor) = scissor_rect(batch.scissor, self.width, self.height) else {
            return Ok(());
        };
        let vertex_count = u32::try_from(batch.vertices.len())
            .map_err(|_| other("batch vertex count exceeds u32"))?;
        let byte_len = batch
            .vertices
            .len()
            .checked_mul(size_of::<Vertex>())
            .ok_or_else(|| other("vertex batch byte size overflow"))?;
        self.ensure_vertex_capacity(byte_len)?;
        let buffer = self
            .vertex_buffer
            .clone()
            .ok_or_else(|| other("vertex buffer was not allocated"))?;
        self.upload_vertices(&buffer, &batch.vertices, byte_len)?;

        let view = match batch.texture {
            Some(id) => self
                .textures
                .get(&id)
                .map_or_else(|| self.white_view.clone(), |texture| texture.view.clone()),
            None => self.white_view.clone(),
        };
        let vertex_buffers = [Some(buffer)];
        let stride = VERTEX_BYTES;
        let offset = 0u32;
        let resources = [Some(view)];
        // SAFETY: The vertex buffer holds vertex_count vertices in the shared 32-byte input
        // layout, the SRV is alive for the call, and the scissor rect is clamped to the viewport.
        unsafe {
            self.context.RSSetScissorRects(Some(&[scissor]));
            self.context.IASetVertexBuffers(
                0,
                1,
                Some(vertex_buffers.as_ptr()),
                Some(&stride),
                Some(&offset),
            );
            self.context.PSSetShaderResources(0, Some(&resources));
            self.context.Draw(vertex_count, 0);
        }
        Ok(())
    }
}

impl GfxBackend for D3d11Backend {
    fn resize(&mut self, width: u32, height: u32) -> Result<(), GfxError> {
        D3d11Backend::resize(self, width, height)
    }

    fn render(&mut self, frame: &DrawFrame) -> Result<(), GfxError> {
        D3d11Backend::render(self, frame)
    }

    fn present(&mut self) -> Result<(), GfxError> {
        D3d11Backend::present(self)
    }
}

/// FNV-1a 64-bit hash used to detect changed alpha content without keeping CPU copies.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Converts an optional [`Scissor`] into a D3D11 scissor rectangle clamped to the viewport.
///
/// Returns `None` when the rectangle is empty or lies completely outside the viewport.
fn scissor_rect(scissor: Option<Scissor>, width: u32, height: u32) -> Option<RECT> {
    let max_width = i64::from(width.min(i32::MAX as u32));
    let max_height = i64::from(height.min(i32::MAX as u32));
    let mut left = 0i64;
    let mut top = 0i64;
    let mut right = max_width;
    let mut bottom = max_height;
    if let Some(scissor) = scissor {
        if scissor.width <= 0 || scissor.height <= 0 {
            return None;
        }
        let scissor_left = i64::from(scissor.x);
        let scissor_top = i64::from(scissor.y);
        left = left.max(scissor_left);
        top = top.max(scissor_top);
        right = right.min(scissor_left + i64::from(scissor.width));
        bottom = bottom.min(scissor_top + i64::from(scissor.height));
    }
    if right <= left || bottom <= top {
        return None;
    }
    Some(RECT {
        left: left as i32,
        top: top as i32,
        right: right as i32,
        bottom: bottom as i32,
    })
}

fn create_pipeline(
    device: &ID3D11Device,
    shaders: &SpriteShaders,
) -> windows::core::Result<SpritePipeline> {
    let vs = create_vertex_shader(device, &shaders.vs)?;
    let ps = create_pixel_shader(device, &shaders.ps)?;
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
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(c"COLOR".as_ptr().cast()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 16,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
    ];
    let layout = create_input_layout(device, &elements, &shaders.vs)?;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: VIEWPORT_CONSTANT_BYTES,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let constants = create_buffer(device, &desc, None)?;
    Ok(SpritePipeline {
        vs,
        ps,
        layout,
        constants,
    })
}

fn create_rasterizer(device: &ID3D11Device) -> windows::core::Result<ID3D11RasterizerState> {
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
    // SAFETY: desc is fully initialized and the out-pointer references a stack Option.
    unsafe { device.CreateRasterizerState(&desc, Some(&mut state)) }?;
    state.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))
}

fn create_blend_state(device: &ID3D11Device) -> windows::core::Result<ID3D11BlendState> {
    let target = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(),
        SrcBlend: D3D11_BLEND_SRC_ALPHA,
        DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let desc = D3D11_BLEND_DESC {
        AlphaToCoverageEnable: false.into(),
        IndependentBlendEnable: false.into(),
        RenderTarget: [target; 8],
    };
    let mut state: Option<ID3D11BlendState> = None;
    // SAFETY: desc is fully initialized and the out-pointer references a stack Option.
    unsafe { device.CreateBlendState(&desc, Some(&mut state)) }?;
    state.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))
}

fn create_sampler(device: &ID3D11Device) -> windows::core::Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: windows::Win32::Graphics::Direct3D11::D3D11_COMPARISON_ALWAYS,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: 0.0,
    };
    let mut sampler: Option<ID3D11SamplerState> = None;
    // SAFETY: desc is fully initialized and the out-pointer references a stack Option.
    unsafe { device.CreateSamplerState(&desc, Some(&mut sampler)) }?;
    sampler.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))
}

fn create_vertex_shader(
    device: &ID3D11Device,
    bytecode: &[u8],
) -> windows::core::Result<ID3D11VertexShader> {
    let mut shader: Option<ID3D11VertexShader> = None;
    // SAFETY: bytecode is a valid compiled shader blob; the out-pointer is a stack Option.
    unsafe { device.CreateVertexShader(bytecode, None, Some(&mut shader)) }?;
    shader.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))
}

fn create_pixel_shader(
    device: &ID3D11Device,
    bytecode: &[u8],
) -> windows::core::Result<ID3D11PixelShader> {
    let mut shader: Option<ID3D11PixelShader> = None;
    // SAFETY: bytecode is a valid compiled shader blob; the out-pointer is a stack Option.
    unsafe { device.CreatePixelShader(bytecode, None, Some(&mut shader)) }?;
    shader.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))
}

fn create_input_layout(
    device: &ID3D11Device,
    elements: &[D3D11_INPUT_ELEMENT_DESC],
    vertex_bytecode: &[u8],
) -> windows::core::Result<ID3D11InputLayout> {
    let mut layout: Option<ID3D11InputLayout> = None;
    // SAFETY: element descriptions reference static semantic strings and the bytecode is the
    // matching compiled vertex shader; the out-pointer is a stack Option.
    unsafe { device.CreateInputLayout(elements, vertex_bytecode, Some(&mut layout)) }?;
    layout.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))
}

fn create_buffer(
    device: &ID3D11Device,
    desc: &D3D11_BUFFER_DESC,
    initial: Option<&[u8]>,
) -> windows::core::Result<ID3D11Buffer> {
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
    buffer.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))
}

fn create_alpha_texture(
    device: &ID3D11Device,
    alpha: &[u8],
    width: u32,
    height: u32,
) -> windows::core::Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8_UNORM,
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
        pSysMem: alpha.as_ptr().cast(),
        SysMemPitch: width,
        SysMemSlicePitch: width.saturating_mul(height),
    };
    let mut texture: Option<ID3D11Texture2D> = None;
    // SAFETY: desc and initial describe the caller's alpha slice (width * height bytes);
    // CreateTexture2D copies the data synchronously. The out-pointer is a stack Option.
    unsafe { device.CreateTexture2D(&desc, Some(&initial), Some(&mut texture)) }?;
    let texture = texture.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))?;
    let mut view: Option<ID3D11ShaderResourceView> = None;
    // SAFETY: texture is a valid shader-resource texture and the out-pointer is a stack Option.
    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view)) }?;
    let view = view.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))?;
    Ok((texture, view))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a64_matches_reference_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
        assert_ne!(fnv1a64(&[0, 1]), fnv1a64(&[1, 0]));
    }

    #[test]
    fn scissor_rect_is_clamped_to_the_viewport() {
        let full = scissor_rect(None, 100, 80).expect("full viewport");
        assert_eq!(
            (full.left, full.top, full.right, full.bottom),
            (0, 0, 100, 80)
        );

        let inner = scissor_rect(Some(Scissor::new(10, 20, 30, 40)), 100, 80).expect("inner");
        assert_eq!(
            (inner.left, inner.top, inner.right, inner.bottom),
            (10, 20, 40, 60)
        );

        let clamped = scissor_rect(Some(Scissor::new(-5, -5, 200, 200)), 100, 80).expect("clamped");
        assert_eq!(
            (clamped.left, clamped.top, clamped.right, clamped.bottom),
            (0, 0, 100, 80)
        );

        let partial = scissor_rect(Some(Scissor::new(80, 60, 50, 50)), 100, 80).expect("partial");
        assert_eq!(
            (partial.left, partial.top, partial.right, partial.bottom),
            (80, 60, 100, 80)
        );
    }

    #[test]
    fn empty_or_outside_scissors_return_none() {
        assert!(scissor_rect(Some(Scissor::new(0, 0, 0, 10)), 100, 80).is_none());
        assert!(scissor_rect(Some(Scissor::new(0, 0, 10, -1)), 100, 80).is_none());
        assert!(scissor_rect(Some(Scissor::new(100, 0, 10, 10)), 100, 80).is_none());
        assert!(scissor_rect(Some(Scissor::new(0, 80, 10, 10)), 100, 80).is_none());
        assert!(scissor_rect(Some(Scissor::new(-10, -10, 5, 5)), 100, 80).is_none());
        assert!(scissor_rect(None, 0, 0).is_none());
        assert!(scissor_rect(Some(Scissor::new(i32::MIN, i32::MIN, 5, 5)), 100, 80).is_none());
        assert!(scissor_rect(Some(Scissor::new(i32::MAX, i32::MAX, 5, 5)), 100, 80).is_none());
    }

    #[test]
    fn device_creation_errors_classify_device_lost_hresults() {
        use windows::Win32::Graphics::Dxgi::{
            DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DRIVER_INTERNAL_ERROR,
        };
        for code in [
            DXGI_ERROR_DEVICE_REMOVED,
            DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DRIVER_INTERNAL_ERROR,
        ] {
            let mapped = map_device_creation_error(DeviceError::Windows(
                windows::core::Error::from_hresult(code),
            ));
            assert_eq!(
                mapped.kind(),
                GfxErrorKind::DeviceLost,
                "code 0x{:08x}",
                code.0 as u32
            );
            assert!(mapped.is_device_lost());
        }
        let other_hresult = map_device_creation_error(DeviceError::Windows(
            windows::core::Error::from_hresult(HRESULT(0x8000_4005u32 as i32)),
        ));
        assert_eq!(other_hresult.kind(), GfxErrorKind::Other);
        assert!(!other_hresult.is_device_lost());
        let missing = map_device_creation_error(DeviceError::Missing("D3D11 device"));
        assert_eq!(missing.kind(), GfxErrorKind::Other);
        assert!(missing.message().contains("D3D11 device"));
    }

    #[test]
    fn vertex_layout_constants_match_the_gfx_contract() {
        assert_eq!(size_of::<Vertex>(), 32);
        assert_eq!(VERTEX_BYTES, 32);
        assert_eq!(
            usize::try_from(VIEWPORT_CONSTANT_BYTES).expect("fits"),
            size_of::<[f32; 4]>()
        );
        assert_eq!(INITIAL_VERTEX_BUFFER_BYTES % 16, 0);
    }
}

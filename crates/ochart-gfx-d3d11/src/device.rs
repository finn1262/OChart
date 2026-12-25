//! Shared Direct3D 11 device, flip-model swap-chain and error helpers.
//!
//! Both the legacy M0 spike renderer and the generic 2D backend create the same hardware device,
//! BGRA8 `DXGI_SWAP_EFFECT_FLIP_DISCARD` swap chain and render target view, and both classify
//! device-removed/reset results identically.

use std::ffi::c_void;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDeviceAndSwapChain,
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_DESC, DXGI_MODE_SCALING_UNSPECIFIED,
    DXGI_MODE_SCANLINE_ORDER_UNSPECIFIED, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    DXGI_ERROR_DRIVER_INTERNAL_ERROR, DXGI_SWAP_CHAIN_DESC, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGISwapChain,
};
use windows::core::{HRESULT, Interface};

/// Buffer count of the flip-model swap chain (double buffering).
pub(crate) const SWAP_CHAIN_BUFFER_COUNT: u32 = 2;
/// Stand-in HRESULT used when a Direct3D call succeeds but yields no COM object.
const E_FAIL: HRESULT = HRESULT(0x8000_4005u32 as i32);

/// Failure while creating or resizing shared device objects.
#[derive(Debug)]
pub(crate) enum DeviceError {
    /// A Win32, DXGI or Direct3D call failed.
    Windows(windows::core::Error),
    /// A required COM object was not produced even though the call succeeded.
    Missing(&'static str),
}

impl From<windows::core::Error> for DeviceError {
    fn from(error: windows::core::Error) -> Self {
        Self::Windows(error)
    }
}

/// Owned device, immediate context, swap chain and negotiated feature level.
pub(crate) struct DeviceBundle {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub swap_chain: IDXGISwapChain,
    pub feature_level: D3D_FEATURE_LEVEL,
}

/// Creates a hardware Direct3D 11 device with feature level 11.1 or 11.0 and a two-buffer
/// BGRA8 flip-discard swap chain targeting `hwnd`.
pub(crate) fn create_device_and_swapchain(
    hwnd: isize,
    width: u32,
    height: u32,
) -> Result<DeviceBundle, DeviceError> {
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
        BufferCount: SWAP_CHAIN_BUFFER_COUNT,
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

    Ok(DeviceBundle {
        device: device.ok_or(DeviceError::Missing("D3D11 device"))?,
        context: context.ok_or(DeviceError::Missing("D3D11 immediate context"))?,
        swap_chain: swap_chain.ok_or(DeviceError::Missing("DXGI swap chain"))?,
        feature_level,
    })
}

/// Creates a render target view for back-buffer 0 of the swap chain.
///
/// Returns the raw DXGI/Direct3D error so callers can classify it with the device in hand (for
/// example `map_windows_error`, which also consults the device-removed reason).
pub(crate) fn create_render_target(
    device: &ID3D11Device,
    swap_chain: &IDXGISwapChain,
) -> windows::core::Result<ID3D11RenderTargetView> {
    // SAFETY: Buffer 0 of a render-target swap chain is a valid ID3D11Texture2D.
    let back_buffer: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0) }?;
    let mut view: Option<ID3D11RenderTargetView> = None;
    // SAFETY: The back buffer is valid for the device and the out-pointer references a stack Option.
    unsafe { device.CreateRenderTargetView(&back_buffer, None, Some(&mut view)) }?;
    view.ok_or_else(|| windows::core::Error::from_hresult(E_FAIL))
}

/// True when an HRESULT directly means the GPU device must be rebuilt.
///
/// Covers `DXGI_ERROR_DEVICE_REMOVED`, `DXGI_ERROR_DEVICE_RESET` and
/// `DXGI_ERROR_DRIVER_INTERNAL_ERROR`. `DXGI_ERROR_DEVICE_HUNG` is normally reported as the
/// device-removed reason rather than as an operation result and is handled by [`is_device_lost`].
pub(crate) fn is_device_lost_hresult(code: HRESULT) -> bool {
    code == DXGI_ERROR_DEVICE_REMOVED
        || code == DXGI_ERROR_DEVICE_RESET
        || code == DXGI_ERROR_DRIVER_INTERNAL_ERROR
}

/// True when a failed operation or the D3D11 device-removed reason means the device is lost.
///
/// `removed_reason` is the value reported by `ID3D11Device::GetDeviceRemovedReason` (`0` /
/// `S_OK` while the device is healthy). A device can fail an operation with a generic HRESULT
/// after removal while the removed reason still names `DEVICE_REMOVED`, `DEVICE_RESET`,
/// `DEVICE_HUNG` or `DRIVER_INTERNAL_ERROR`, so both inputs are classified.
pub(crate) fn is_device_lost(code: HRESULT, removed_reason: i32) -> bool {
    let reason = HRESULT(removed_reason);
    is_device_lost_hresult(code)
        || is_device_lost_hresult(reason)
        || reason == DXGI_ERROR_DEVICE_HUNG
}

/// Queries the device-removed reason, or zero when the device is still alive.
pub(crate) fn device_removed_reason(device: &ID3D11Device) -> i32 {
    // SAFETY: GetDeviceRemovedReason is valid on any live device object and returns the reason
    // HRESULT when the device has been removed.
    unsafe { device.GetDeviceRemovedReason() }
        .err()
        .map(|error| error.code().0)
        .unwrap_or(0)
}

/// Queries the DXGI adapter description string.
pub(crate) fn query_adapter_name(device: &ID3D11Device) -> windows::core::Result<String> {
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

/// Names a Direct3D feature level for reports.
pub(crate) fn feature_level_name(feature_level: D3D_FEATURE_LEVEL) -> &'static str {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_device_lost_hresults() {
        assert!(is_device_lost_hresult(DXGI_ERROR_DEVICE_REMOVED));
        assert!(is_device_lost_hresult(DXGI_ERROR_DEVICE_RESET));
        assert!(is_device_lost_hresult(DXGI_ERROR_DRIVER_INTERNAL_ERROR));
        assert!(!is_device_lost_hresult(HRESULT(0)));
        assert!(!is_device_lost_hresult(HRESULT(0x8000_4005u32 as i32)));
        // DXGI_ERROR_DEVICE_HUNG is normally a removed reason, not an operation result.
        assert!(!is_device_lost_hresult(DXGI_ERROR_DEVICE_HUNG));
    }

    #[test]
    fn removed_reason_also_classifies_operation_failures() {
        let e_fail = HRESULT(0x8000_4005u32 as i32);
        // Healthy device: only direct device-lost result codes count.
        assert!(!is_device_lost(e_fail, 0));
        assert!(!is_device_lost(e_fail, e_fail.0));
        assert!(is_device_lost(DXGI_ERROR_DEVICE_REMOVED, 0));
        assert!(is_device_lost(DXGI_ERROR_DEVICE_RESET, 0));
        assert!(is_device_lost(DXGI_ERROR_DRIVER_INTERNAL_ERROR, 0));
        // Removed/reset/hung/driver-internal reasons make any failed operation device-lost.
        for reason in [
            DXGI_ERROR_DEVICE_REMOVED,
            DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DRIVER_INTERNAL_ERROR,
            DXGI_ERROR_DEVICE_HUNG,
        ] {
            assert!(
                is_device_lost(e_fail, reason.0),
                "reason 0x{:08x} must classify E_FAIL as device lost",
                reason.0 as u32
            );
        }
    }

    #[test]
    fn feature_level_names_cover_supported_levels() {
        assert_eq!(feature_level_name(D3D_FEATURE_LEVEL_11_1), "11.1");
        assert_eq!(feature_level_name(D3D_FEATURE_LEVEL_11_0), "11.0");
        assert_eq!(feature_level_name(D3D_FEATURE_LEVEL_10_1), "10.1");
        assert_eq!(feature_level_name(D3D_FEATURE_LEVEL_10_0), "10.0");
        assert_eq!(feature_level_name(D3D_FEATURE_LEVEL::default()), "unknown");
    }
}

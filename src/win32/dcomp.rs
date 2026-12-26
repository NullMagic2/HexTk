//! DirectComposition alpha compositor GPU surface (`IDCompositionDevice` +
//! `IDCompositionTarget` + `IDCompositionVisual` + `DXGI_SWAP_EFFECT_FLIP_DISCARD`)
//! loaded dynamically via `libloading` (`dcomp.dll`, `dxgi.dll`, `d3d11.dll`).
//!
//! Enables true hardware-accelerated per-pixel alpha transparency for CSD / glass /
//! rounded toplevel windows on Windows 10/11 without black fringes and with zero
//! extra Cargo dependencies. All `unsafe` COM vtable and DLL calls are strictly
//! isolated inside `mod native_dcomp`.

#![deny(unsafe_code)]
#![allow(dead_code)]

use super::ffi::{Point, Rect};
use crate::geometry::PixelRect;
use crate::gpu::GpuError;
use crate::surface::RgbaPixel;
use std::ffi::c_void;
use std::mem::size_of;

// DXGI / D3D11 constants (Windows SDK `dxgiformat.h`, `dxgi1_2.h`, `d3d11.h`).
pub(crate) const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
pub(crate) const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;
pub(crate) const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 0x0000_0020;
pub(crate) const DXGI_SCALING_STRETCH: u32 = 0;
pub(crate) const DXGI_SCALING_NONE: u32 = 1;
pub(crate) const DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL: u32 = 3;
pub(crate) const DXGI_SWAP_EFFECT_FLIP_DISCARD: u32 = 4;
pub(crate) const DXGI_ALPHA_MODE_UNSPECIFIED: u32 = 0;
pub(crate) const DXGI_ALPHA_MODE_PREMULTIPLIED: u32 = 1;
pub(crate) const DXGI_ALPHA_MODE_STRAIGHT: u32 = 2;
pub(crate) const DXGI_ALPHA_MODE_IGNORE: u32 = 3;
pub(crate) const DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT: u32 = 0x0000_0040;

pub(crate) const D3D_DRIVER_TYPE_HARDWARE: u32 = 1;
pub(crate) const D3D_DRIVER_TYPE_WARP: u32 = 5;
pub(crate) const D3D11_CREATE_DEVICE_BGRA_SUPPORT: u32 = 0x0000_0020;
pub(crate) const D3D11_SDK_VERSION: u32 = 7;

/// Standard Windows COM `GUID` (16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}
const _: () = assert!(size_of::<Guid>() == 16);

/// `IID_IDCompositionDevice` (`C37EA93A-E7AA-450D-B16F-9746CB0407F3`).
pub(crate) const IID_IDCOMPOSITION_DEVICE: Guid = Guid {
    data1: 0xC37E_A93A,
    data2: 0xE7AA,
    data3: 0x450D,
    data4: [0xB1, 0x6F, 0x97, 0x46, 0xCB, 0x04, 0x07, 0xF3],
};

/// `IID_IDXGIDevice` (`54EC77FA-1377-44E6-8C32-88FD5F44C84C`).
pub(crate) const IID_IDXGI_DEVICE: Guid = Guid {
    data1: 0x54EC_77FA,
    data2: 0x1377,
    data3: 0x44E6,
    data4: [0x8C, 0x32, 0x88, 0xFD, 0x5F, 0x44, 0xC8, 0x4C],
};

/// `IID_IDXGIFactory2` (`50C83A1C-E072-4C48-87B0-3630FA36A6D0`).
pub(crate) const IID_IDXGI_FACTORY2: Guid = Guid {
    data1: 0x50C8_3A1C,
    data2: 0xE072,
    data3: 0x4C48,
    data4: [0x87, 0xB0, 0x36, 0x30, 0xFA, 0x36, 0xA6, 0xD0],
};

/// `IID_ID3D11Texture2D` (`6F15AAF2-D208-4E89-9AB4-489535D34F9C`).
pub(crate) const IID_ID3D11_TEXTURE2D: Guid = Guid {
    data1: 0x6F15_AAF2,
    data2: 0xD208,
    data3: 0x4E89,
    data4: [0x9A, 0xB4, 0x48, 0x95, 0x35, 0xD3, 0x4F, 0x9C],
};

/// `DXGI_SAMPLE_DESC` (8 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct DxgiSampleDesc {
    pub count: u32,
    pub quality: u32,
}
const _: () = assert!(size_of::<DxgiSampleDesc>() == 8);

/// `DXGI_SWAP_CHAIN_DESC1` (48 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct DxgiSwapChainDesc1 {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub stereo: i32,
    pub sample_desc: DxgiSampleDesc,
    pub buffer_usage: u32,
    pub buffer_count: u32,
    pub scaling: u32,
    pub swap_effect: u32,
    pub alpha_mode: u32,
    pub flags: u32,
}
const _: () = assert!(size_of::<DxgiSwapChainDesc1>() == 48);

/// `DXGI_PRESENT_PARAMETERS` (32 bytes on 64-bit, 16 bytes on 32-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct DxgiPresentParameters {
    pub dirty_rects_count: u32,
    pub p_dirty_rects: *mut Rect,
    pub p_scroll_rect: *mut Rect,
    pub p_scroll_offset: *mut Point,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<DxgiPresentParameters>() == 32);

/// `D3D11_TEXTURE2D_DESC` (44 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct D3d11Texture2dDesc {
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    pub array_size: u32,
    pub format: u32,
    pub sample_desc: DxgiSampleDesc,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
}
const _: () = assert!(size_of::<D3d11Texture2dDesc>() == 44);

/// `D3D11_MAPPED_SUBRESOURCE` (16 bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct D3d11MappedSubresource {
    pub p_data: *mut c_void,
    pub row_pitch: u32,
    pub depth_pitch: u32,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<D3d11MappedSubresource>() == 16);

/// `D3D11_BOX` (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct D3d11Box {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}
const _: () = assert!(size_of::<D3d11Box>() == 24);

/// Swap-chain flip model used by `Win32DcompSurface`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum DcompSwapEffect {
    /// `DXGI_SWAP_EFFECT_FLIP_DISCARD` (recommended on Windows 10/11 for lowest latency).
    #[default]
    FlipDiscard,
    /// `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL` (preserves back-buffer contents for dirty-rect presents).
    FlipSequential,
}

impl DcompSwapEffect {
    pub(crate) const fn to_dxgi(self) -> u32 {
        match self {
            Self::FlipDiscard => DXGI_SWAP_EFFECT_FLIP_DISCARD,
            Self::FlipSequential => DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        }
    }
}

/// Alpha compositing mode for the DirectComposition swap chain.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum DcompAlphaMode {
    /// `DXGI_ALPHA_MODE_PREMULTIPLIED` — required for per-pixel alpha CSD/glass windows.
    #[default]
    Premultiplied,
    /// `DXGI_ALPHA_MODE_IGNORE` — opaque presentation without alpha blending.
    Ignore,
}

impl DcompAlphaMode {
    pub(crate) const fn to_dxgi(self) -> u32 {
        match self {
            Self::Premultiplied => DXGI_ALPHA_MODE_PREMULTIPLIED,
            Self::Ignore => DXGI_ALPHA_MODE_IGNORE,
        }
    }
}

/// Configuration for creating a `Win32DcompSurface`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DcompSurfaceConfig {
    pub width: u32,
    pub height: u32,
    pub buffer_count: u32,
    pub swap_effect: DcompSwapEffect,
    pub alpha_mode: DcompAlphaMode,
    pub vsync: bool,
    pub topmost_visual: bool,
}

impl Default for DcompSurfaceConfig {
    fn default() -> Self {
        Self {
            width: 1,
            height: 1,
            buffer_count: 2,
            swap_effect: DcompSwapEffect::FlipDiscard,
            alpha_mode: DcompAlphaMode::Premultiplied,
            vsync: false,
            topmost_visual: true,
        }
    }
}

impl DcompSurfaceConfig {
    pub(crate) const fn new(width: u32, height: u32) -> Self {
        Self {
            width: if width == 0 { 1 } else { width },
            height: if height == 0 { 1 } else { height },
            buffer_count: 2,
            swap_effect: DcompSwapEffect::FlipDiscard,
            alpha_mode: DcompAlphaMode::Premultiplied,
            vsync: false,
            topmost_visual: true,
        }
    }

    pub(crate) const fn validated(self) -> Self {
        let width = if self.width == 0 { 1 } else { self.width };
        let height = if self.height == 0 { 1 } else { self.height };
        let buffer_count = if self.buffer_count < 2 {
            2
        } else if self.buffer_count > 16 {
            16
        } else {
            self.buffer_count
        };
        Self { width, height, buffer_count, ..self }
    }

    /// Builds a valid `DXGI_SWAP_CHAIN_DESC1` for `IDXGIFactory2::CreateSwapChainForComposition`.
    pub(crate) const fn to_swap_chain_desc1(self) -> DxgiSwapChainDesc1 {
        let cfg = self.validated();
        DxgiSwapChainDesc1 {
            width: cfg.width,
            height: cfg.height,
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            stereo: 0,
            sample_desc: DxgiSampleDesc { count: 1, quality: 0 },
            buffer_usage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            buffer_count: cfg.buffer_count,
            scaling: DXGI_SCALING_STRETCH,
            swap_effect: cfg.swap_effect.to_dxgi(),
            alpha_mode: cfg.alpha_mode.to_dxgi(),
            flags: 0,
        }
    }
}

/// Premultiplies a single straight `RgbaPixel` and packs it into `DXGI_FORMAT_B8G8R8A8_UNORM`.
#[inline]
pub(crate) const fn pack_premultiplied_bgra(px: RgbaPixel, alpha_enabled: bool) -> [u8; 4] {
    if !alpha_enabled {
        let a = px.alpha as u32;
        if a == 255 {
            return [px.blue, px.green, px.red, 255];
        }
        let r = ((px.red as u32 * a + 127) / 255) as u8;
        let g = ((px.green as u32 * a + 127) / 255) as u8;
        let b = ((px.blue as u32 * a + 127) / 255) as u8;
        return [b, g, r, 255];
    }
    match px.alpha {
        0 => [0, 0, 0, 0],
        255 => [px.blue, px.green, px.red, 255],
        a => {
            let a32 = a as u32;
            let r = ((px.red as u32 * a32 + 127) / 255) as u8;
            let g = ((px.green as u32 * a32 + 127) / 255) as u8;
            let b = ((px.blue as u32 * a32 + 127) / 255) as u8;
            [b, g, r, a]
        }
    }
}

/// Converts a full tightly-packed RGBA8 frame into premultiplied BGRA8 bytes for DirectComposition.
pub(crate) fn encode_premultiplied_bgra(
    pixels: &[RgbaPixel],
    alpha_enabled: bool,
    out: &mut Vec<u8>,
) {
    out.clear();
    out.reserve(pixels.len().saturating_mul(4));
    for &px in pixels {
        out.extend_from_slice(&pack_premultiplied_bgra(px, alpha_enabled));
    }
}

/// Converts a sub-rectangle `(x0, y0, rw, rh)` from a `width`-stride RGBA8 buffer into
/// tightly-packed premultiplied BGRA8 bytes for partial `UpdateSubresource` uploads.
pub(crate) fn encode_premultiplied_bgra_region(
    pixels: &[RgbaPixel],
    width: u32,
    region: (u32, u32, u32, u32),
    alpha_enabled: bool,
    out: &mut Vec<u8>,
) {
    let (x0, y0, rw, rh) = region;
    let stride = width as usize;
    let rw_us = rw as usize;
    let rh_us = rh as usize;
    out.clear();
    out.reserve(rw_us.saturating_mul(rh_us).saturating_mul(4));
    for row in 0..rh_us {
        let start = (y0 as usize + row) * stride + x0 as usize;
        let end = (start + rw_us).min(pixels.len());
        for &px in &pixels[start..end] {
            out.extend_from_slice(&pack_premultiplied_bgra(px, alpha_enabled));
        }
    }
}

/// Clamps an optional dirty `PixelRect` into a `(D3d11Box, Rect)` pair when the swap chain
/// supports partial updates (`FlipSequential` + already initialized backing).
pub(crate) fn compute_dirty_update_box(
    width: u32,
    height: u32,
    dirty: Option<PixelRect>,
    swap_effect: DcompSwapEffect,
    initialized: bool,
) -> Option<((u32, u32, u32, u32), D3d11Box, Rect)> {
    if !initialized || swap_effect != DcompSwapEffect::FlipSequential {
        return None;
    }
    let r = dirty?;
    let x0 = r.x().clamp(0, i64::from(width)) as u32;
    let y0 = r.y().clamp(0, i64::from(height)) as u32;
    let x1 = (r.x() + i64::from(r.width())).clamp(0, i64::from(width)) as u32;
    let y1 = (r.y() + i64::from(r.height())).clamp(0, i64::from(height)) as u32;
    let rw = x1.saturating_sub(x0);
    let rh = y1.saturating_sub(y0);
    if rw == 0 || rh == 0 || (rw == width && rh == height) {
        return None;
    }
    let d3d_box = D3d11Box { left: x0, top: y0, front: 0, right: x1, bottom: y1, back: 1 };
    let rect = Rect {
        left: x0 as i32,
        top: y0 as i32,
        right: x1 as i32,
        bottom: y1 as i32,
    };
    Some(((x0, y0, rw, rh), d3d_box, rect))
}

/// Probes whether DirectComposition (`dcomp.dll`), DXGI (`dxgi.dll`), and D3D11 (`d3d11.dll`)
/// are dynamically available in the current process. Always returns `false` on non-Windows.
pub(crate) fn probe_dcomp_available() -> bool {
    #[cfg(target_os = "windows")]
    {
        native_dcomp::probe()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// DirectComposition alpha compositor surface bound to a Win32 `HWND`.
///
/// Owns the D3D11 device/context, DXGI composition swap chain (`IDXGISwapChain1`),
/// `IDCompositionDevice`, `IDCompositionTarget`, and root `IDCompositionVisual`.
pub(crate) struct Win32DcompSurface {
    config: DcompSurfaceConfig,
    hardware: bool,
    device_name: String,
    initialized: bool,
    staging_bgra: Vec<u8>,
    #[cfg(target_os = "windows")]
    native: native_dcomp::NativeDcomp,
}

impl Win32DcompSurface {
    /// Creates a DirectComposition composition swap chain bound to `hwnd` (`HWND` as `usize`).
    ///
    /// For true per-pixel desktop transparency without flicker, the target `HWND` should be
    /// created with `WS_EX_NOREDIRECTIONBITMAP` (and without `WS_EX_LAYERED`).
    pub(crate) fn new(hwnd: usize, config: DcompSurfaceConfig) -> Result<Self, GpuError> {
        let config = config.validated();
        #[cfg(target_os = "windows")]
        {
            if hwnd == 0 {
                return Err(GpuError("DirectComposition requires a non-null HWND".into()));
            }
            let (native, hardware, device_name) = native_dcomp::NativeDcomp::create(hwnd, config)?;
            Ok(Self {
                config,
                hardware,
                device_name,
                initialized: false,
                staging_bgra: Vec::new(),
                native,
            })
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (hwnd, config);
            Err(GpuError("DirectComposition is only supported on Windows".into()))
        }
    }

    pub(crate) fn config(&self) -> DcompSurfaceConfig {
        self.config
    }

    pub(crate) fn dimensions(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub(crate) fn is_hardware(&self) -> bool {
        self.hardware
    }

    pub(crate) fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Resizes the underlying DXGI composition swap chain and commits the visual tree.
    pub(crate) fn resize(&mut self, width: u32, height: u32) -> Result<(), GpuError> {
        let w = width.max(1);
        let h = height.max(1);
        if self.config.width == w && self.config.height == h {
            return Ok(());
        }
        #[cfg(target_os = "windows")]
        {
            self.native.resize(self.config.buffer_count, w, h)?;
            self.native.commit()?;
        }
        self.config.width = w;
        self.config.height = h;
        self.initialized = false;
        Ok(())
    }

    /// Uploads tightly-packed straight RGBA8 pixels into the composition swap chain back buffer
    /// (converting to premultiplied BGRA8) and presents via `IDXGISwapChain1::Present1`.
    pub(crate) fn present_rgba(
        &mut self,
        pixels: &[RgbaPixel],
        width: u32,
        height: u32,
        alpha: bool,
        dirty: Option<PixelRect>,
    ) -> Result<(), GpuError> {
        let expected = (width as usize).saturating_mul(height as usize);
        if width == 0 || height == 0 || pixels.len() < expected {
            return Err(GpuError("DirectComposition: invalid RGBA frame dimensions".into()));
        }
        self.resize(width, height)?;
        let alpha_enabled = alpha && self.config.alpha_mode == DcompAlphaMode::Premultiplied;
        let partial = compute_dirty_update_box(
            width,
            height,
            dirty,
            self.config.swap_effect,
            self.initialized,
        );
        if let Some((region, _, _)) = partial {
            encode_premultiplied_bgra_region(
                &pixels[..expected],
                width,
                region,
                alpha_enabled,
                &mut self.staging_bgra,
            );
        } else {
            encode_premultiplied_bgra(&pixels[..expected], alpha_enabled, &mut self.staging_bgra);
        }
        #[cfg(target_os = "windows")]
        {
            let sync_interval = u32::from(self.config.vsync);
            if let Some(((_, _, rw, _), d3d_box, dirty_rect)) = partial {
                self.native.present_bgra(
                    &self.staging_bgra,
                    rw * 4,
                    Some((d3d_box, dirty_rect)),
                    sync_interval,
                )?;
            } else {
                self.native.present_bgra(
                    &self.staging_bgra,
                    width * 4,
                    None,
                    sync_interval,
                )?;
            }
            self.initialized = true;
            Ok(())
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (partial, expected);
            Err(GpuError("DirectComposition is only supported on Windows".into()))
        }
    }

    /// Explicitly commits pending `IDCompositionDevice` visual tree changes.
    pub(crate) fn commit(&self) -> Result<(), GpuError> {
        #[cfg(target_os = "windows")]
        {
            self.native.commit()
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err(GpuError("DirectComposition is only supported on Windows".into()))
        }
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod native_dcomp {
    use super::*;
    use crate::win32::ffi::{Bool32, Hresult, Hwnd, Rect};
    use libloading::Library;
    use std::ptr;

    type PfnD3d11CreateDevice = unsafe extern "system" fn(
        *mut c_void, // pAdapter
        u32,         // DriverType
        *mut c_void, // Software
        u32,         // Flags
        *const u32,  // pFeatureLevels
        u32,         // FeatureLevels
        u32,         // SDKVersion
        *mut *mut c_void,
        *mut u32,
        *mut *mut c_void,
    ) -> Hresult;

    type PfnCreateDxgiFactory2 =
        unsafe extern "system" fn(u32, *const Guid, *mut *mut c_void) -> Hresult;
    type PfnCreateDxgiFactory1 =
        unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> Hresult;
    type PfnDCompositionCreateDevice =
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult;

    // Minimal COM vtable dispatch helpers. Every COM interface starts with a pointer to its
    // vtable array of `extern "system"` function pointers.
    #[inline]
    unsafe fn vtable_slot<F: Copy>(obj: *mut c_void, index: usize) -> F {
        unsafe {
            let vtbl = *(obj as *const *const *const c_void);
            let fn_ptr = *vtbl.add(index);
            std::mem::transmute_copy(&fn_ptr)
        }
    }

    unsafe fn com_query_interface(
        obj: *mut c_void,
        iid: &Guid,
    ) -> Result<*mut c_void, Hresult> {
        type PfnQi =
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult;
        let qi: PfnQi = unsafe { vtable_slot(obj, 0) };
        let mut out = ptr::null_mut();
        let hr = unsafe { qi(obj, iid, &mut out) };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn com_release(obj: *mut c_void) {
        if obj.is_null() {
            return;
        }
        type PfnRelease = unsafe extern "system" fn(*mut c_void) -> u32;
        let release: PfnRelease = unsafe { vtable_slot(obj, 2) };
        let _ = unsafe { release(obj) };
    }

    /// RAII wrapper around a raw COM interface pointer.
    struct ComPtr(*mut c_void);

    impl ComPtr {
        fn new(ptr: *mut c_void) -> Option<Self> {
            (!ptr.is_null()).then_some(Self(ptr))
        }

        fn as_ptr(&self) -> *mut c_void {
            self.0
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            unsafe { com_release(self.0) };
        }
    }

    fn hr_err(op: &str, hr: Hresult) -> GpuError {
        GpuError(format!("DirectComposition {op} failed (HRESULT 0x{:08x})", hr as u32))
    }

    pub(super) fn probe() -> bool {
        let Ok(dcomp_lib) = (unsafe { Library::new("dcomp.dll") }) else {
            return false;
        };
        let Ok(d3d11_lib) = (unsafe { Library::new("d3d11.dll") }) else {
            return false;
        };
        let Ok(dxgi_lib) = (unsafe { Library::new("dxgi.dll") }) else {
            return false;
        };
        let has_dcomp =
            unsafe { dcomp_lib.get::<PfnDCompositionCreateDevice>(b"DCompositionCreateDevice\0") }
                .is_ok();
        let has_d3d11 =
            unsafe { d3d11_lib.get::<PfnD3d11CreateDevice>(b"D3D11CreateDevice\0") }.is_ok();
        let has_dxgi =
            unsafe { dxgi_lib.get::<PfnCreateDxgiFactory2>(b"CreateDXGIFactory2\0") }.is_ok()
                || unsafe { dxgi_lib.get::<PfnCreateDxgiFactory1>(b"CreateDXGIFactory1\0") }
                    .is_ok();
        has_dcomp && has_d3d11 && has_dxgi
    }

    pub(super) struct NativeDcomp {
        // Drop order matters: release COM objects BEFORE unloading their DLLs.
        visual: ComPtr,
        target: ComPtr,
        dcomp_device: ComPtr,
        swap_chain: ComPtr,
        d3d_context: ComPtr,
        _d3d_device: ComPtr,
        _dcomp_lib: Library,
        _dxgi_lib: Library,
        _d3d11_lib: Library,
    }

    impl NativeDcomp {
        pub(super) fn create(
            hwnd: usize,
            config: DcompSurfaceConfig,
        ) -> Result<(Self, bool, String), GpuError> {
            let d3d11_lib = unsafe { Library::new("d3d11.dll") }
                .map_err(|e| GpuError(format!("d3d11.dll unavailable: {e}")))?;
            let dxgi_lib = unsafe { Library::new("dxgi.dll") }
                .map_err(|e| GpuError(format!("dxgi.dll unavailable: {e}")))?;
            let dcomp_lib = unsafe { Library::new("dcomp.dll") }
                .map_err(|e| GpuError(format!("dcomp.dll unavailable: {e}")))?;

            let d3d11_create: PfnD3d11CreateDevice = unsafe {
                *d3d11_lib
                    .get(b"D3D11CreateDevice\0")
                    .map_err(|e| GpuError(format!("D3D11CreateDevice missing: {e}")))?
            };
            let dcomp_create: PfnDCompositionCreateDevice = unsafe {
                *dcomp_lib
                    .get(b"DCompositionCreateDevice\0")
                    .map_err(|e| GpuError(format!("DCompositionCreateDevice missing: {e}")))?
            };

            // 1. Create D3D11 device (prefer hardware; fall back to WARP only if hardware fails).
            let mut raw_device = ptr::null_mut();
            let mut raw_context = ptr::null_mut();
            let mut feature_level = 0u32;
            let mut hardware = true;
            let hr = unsafe {
                d3d11_create(
                    ptr::null_mut(),
                    D3D_DRIVER_TYPE_HARDWARE,
                    ptr::null_mut(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    ptr::null(),
                    0,
                    D3D11_SDK_VERSION,
                    &mut raw_device,
                    &mut feature_level,
                    &mut raw_context,
                )
            };
            if hr < 0 || raw_device.is_null() || raw_context.is_null() {
                hardware = false;
                let warp_hr = unsafe {
                    d3d11_create(
                        ptr::null_mut(),
                        D3D_DRIVER_TYPE_WARP,
                        ptr::null_mut(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        ptr::null(),
                        0,
                        D3D11_SDK_VERSION,
                        &mut raw_device,
                        &mut feature_level,
                        &mut raw_context,
                    )
                };
                if warp_hr < 0 || raw_device.is_null() || raw_context.is_null() {
                    return Err(hr_err("D3D11CreateDevice", warp_hr));
                }
            }
            let d3d_device = ComPtr::new(raw_device)
                .ok_or_else(|| GpuError("D3D11CreateDevice returned null device".into()))?;
            let d3d_context = ComPtr::new(raw_context)
                .ok_or_else(|| GpuError("D3D11CreateDevice returned null context".into()))?;

            // 2. Query IDXGIDevice from ID3D11Device.
            let dxgi_device = ComPtr::new(
                unsafe { com_query_interface(d3d_device.as_ptr(), &IID_IDXGI_DEVICE) }
                    .map_err(|hr| hr_err("QueryInterface(IDXGIDevice)", hr))?,
            )
            .ok_or_else(|| GpuError("QueryInterface(IDXGIDevice) returned null".into()))?;

            // 3. Create IDXGIFactory2.
            let mut raw_factory = ptr::null_mut();
            let factory_hr = if let Ok(create2) =
                unsafe { dxgi_lib.get::<PfnCreateDxgiFactory2>(b"CreateDXGIFactory2\0") }
            {
                unsafe { (*create2)(0, &IID_IDXGI_FACTORY2, &mut raw_factory) }
            } else {
                let create1: PfnCreateDxgiFactory1 = unsafe {
                    *dxgi_lib
                        .get(b"CreateDXGIFactory1\0")
                        .map_err(|e| GpuError(format!("CreateDXGIFactory1 missing: {e}")))?
                };
                unsafe { create1(&IID_IDXGI_FACTORY2, &mut raw_factory) }
            };
            if factory_hr < 0 || raw_factory.is_null() {
                return Err(hr_err("CreateDXGIFactory2", factory_hr));
            }
            let dxgi_factory = ComPtr::new(raw_factory)
                .ok_or_else(|| GpuError("CreateDXGIFactory2 returned null".into()))?;

            // 4. IDXGIFactory2::CreateSwapChainForComposition (vtable slot 24).
            type PfnCreateSwapChainForComposition = unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *const DxgiSwapChainDesc1,
                *mut c_void,
                *mut *mut c_void,
            ) -> Hresult;
            let create_sc: PfnCreateSwapChainForComposition =
                unsafe { vtable_slot(dxgi_factory.as_ptr(), 24) };
            let desc = config.to_swap_chain_desc1();
            let mut raw_sc = ptr::null_mut();
            let sc_hr = unsafe {
                create_sc(
                    dxgi_factory.as_ptr(),
                    d3d_device.as_ptr(),
                    &desc,
                    ptr::null_mut(),
                    &mut raw_sc,
                )
            };
            if sc_hr < 0 || raw_sc.is_null() {
                return Err(hr_err("CreateSwapChainForComposition", sc_hr));
            }
            let swap_chain = ComPtr::new(raw_sc)
                .ok_or_else(|| GpuError("CreateSwapChainForComposition returned null".into()))?;

            // 5. DCompositionCreateDevice(dxgi_device, &IID_IDCompositionDevice, &dcomp_device).
            let mut raw_dcomp = ptr::null_mut();
            let dc_hr = unsafe {
                dcomp_create(dxgi_device.as_ptr(), &IID_IDCOMPOSITION_DEVICE, &mut raw_dcomp)
            };
            if dc_hr < 0 || raw_dcomp.is_null() {
                return Err(hr_err("DCompositionCreateDevice", dc_hr));
            }
            let dcomp_device = ComPtr::new(raw_dcomp)
                .ok_or_else(|| GpuError("DCompositionCreateDevice returned null".into()))?;

            // 6. IDCompositionDevice::CreateTargetForHwnd (vtable slot 6).
            type PfnCreateTargetForHwnd = unsafe extern "system" fn(
                *mut c_void,
                Hwnd,
                Bool32,
                *mut *mut c_void,
            ) -> Hresult;
            let create_target: PfnCreateTargetForHwnd =
                unsafe { vtable_slot(dcomp_device.as_ptr(), 6) };
            let mut raw_target = ptr::null_mut();
            let tgt_hr = unsafe {
                create_target(
                    dcomp_device.as_ptr(),
                    hwnd as Hwnd,
                    i32::from(config.topmost_visual),
                    &mut raw_target,
                )
            };
            if tgt_hr < 0 || raw_target.is_null() {
                return Err(hr_err("CreateTargetForHwnd", tgt_hr));
            }
            let target = ComPtr::new(raw_target)
                .ok_or_else(|| GpuError("CreateTargetForHwnd returned null".into()))?;

            // 7. IDCompositionDevice::CreateVisual (vtable slot 7).
            type PfnCreateVisual =
                unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult;
            let create_visual: PfnCreateVisual =
                unsafe { vtable_slot(dcomp_device.as_ptr(), 7) };
            let mut raw_visual = ptr::null_mut();
            let vis_hr = unsafe { create_visual(dcomp_device.as_ptr(), &mut raw_visual) };
            if vis_hr < 0 || raw_visual.is_null() {
                return Err(hr_err("CreateVisual", vis_hr));
            }
            let visual = ComPtr::new(raw_visual)
                .ok_or_else(|| GpuError("CreateVisual returned null".into()))?;

            // 8. IDCompositionVisual::SetContent (vtable slot 15).
            type PfnSetContent = unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult;
            let set_content: PfnSetContent = unsafe { vtable_slot(visual.as_ptr(), 15) };
            let content_hr = unsafe { set_content(visual.as_ptr(), swap_chain.as_ptr()) };
            if content_hr < 0 {
                return Err(hr_err("IDCompositionVisual::SetContent", content_hr));
            }

            // 9. IDCompositionTarget::SetRoot (vtable slot 3).
            type PfnSetRoot = unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult;
            let set_root: PfnSetRoot = unsafe { vtable_slot(target.as_ptr(), 3) };
            let root_hr = unsafe { set_root(target.as_ptr(), visual.as_ptr()) };
            if root_hr < 0 {
                return Err(hr_err("IDCompositionTarget::SetRoot", root_hr));
            }

            // 10. IDCompositionDevice::Commit (vtable slot 3).
            type PfnCommit = unsafe extern "system" fn(*mut c_void) -> Hresult;
            let commit_fn: PfnCommit = unsafe { vtable_slot(dcomp_device.as_ptr(), 3) };
            let commit_hr = unsafe { commit_fn(dcomp_device.as_ptr()) };
            if commit_hr < 0 {
                return Err(hr_err("IDCompositionDevice::Commit", commit_hr));
            }

            let device_name = if hardware {
                format!("DirectComposition D3D11 Hardware (FL 0x{feature_level:x})")
            } else {
                format!("Microsoft Basic Render Driver WARP (FL 0x{feature_level:x})")
            };

            Ok((
                Self {
                    visual,
                    target,
                    dcomp_device,
                    swap_chain,
                    d3d_context,
                    _d3d_device: d3d_device,
                    _dcomp_lib: dcomp_lib,
                    _dxgi_lib: dxgi_lib,
                    _d3d11_lib: d3d11_lib,
                },
                hardware,
                device_name,
            ))
        }

        pub(super) fn resize(
            &self,
            buffer_count: u32,
            width: u32,
            height: u32,
        ) -> Result<(), GpuError> {
            // IDXGISwapChain::ResizeBuffers (vtable slot 13).
            type PfnResizeBuffers =
                unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32, u32) -> Hresult;
            let resize_fn: PfnResizeBuffers = unsafe { vtable_slot(self.swap_chain.as_ptr(), 13) };
            let hr = unsafe {
                resize_fn(
                    self.swap_chain.as_ptr(),
                    buffer_count,
                    width,
                    height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    0,
                )
            };
            if hr < 0 {
                return Err(hr_err("IDXGISwapChain::ResizeBuffers", hr));
            }
            Ok(())
        }

        pub(super) fn present_bgra(
            &self,
            bgra: &[u8],
            row_pitch: u32,
            dirty: Option<(D3d11Box, Rect)>,
            sync_interval: u32,
        ) -> Result<(), GpuError> {
            // IDXGISwapChain::GetBuffer (vtable slot 9).
            type PfnGetBuffer = unsafe extern "system" fn(
                *mut c_void,
                u32,
                *const Guid,
                *mut *mut c_void,
            ) -> Hresult;
            let get_buffer: PfnGetBuffer = unsafe { vtable_slot(self.swap_chain.as_ptr(), 9) };
            let mut raw_tex = ptr::null_mut();
            let buf_hr = unsafe {
                get_buffer(self.swap_chain.as_ptr(), 0, &IID_ID3D11_TEXTURE2D, &mut raw_tex)
            };
            if buf_hr < 0 || raw_tex.is_null() {
                return Err(hr_err("IDXGISwapChain::GetBuffer", buf_hr));
            }
            let back_buffer = ComPtr::new(raw_tex)
                .ok_or_else(|| GpuError("GetBuffer returned null texture".into()))?;

            // ID3D11DeviceContext::UpdateSubresource (vtable slot 48).
            type PfnUpdateSubresource = unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                u32,
                *const D3d11Box,
                *const c_void,
                u32,
                u32,
            );
            let update_subresource: PfnUpdateSubresource =
                unsafe { vtable_slot(self.d3d_context.as_ptr(), 48) };
            let box_ptr = dirty.as_ref().map_or(ptr::null(), |(b, _)| b as *const D3d11Box);
            unsafe {
                update_subresource(
                    self.d3d_context.as_ptr(),
                    back_buffer.as_ptr(),
                    0,
                    box_ptr,
                    bgra.as_ptr().cast(),
                    row_pitch,
                    0,
                );
            }
            drop(back_buffer);

            // IDXGISwapChain1::Present1 (vtable slot 22).
            type PfnPresent1 = unsafe extern "system" fn(
                *mut c_void,
                u32,
                u32,
                *const DxgiPresentParameters,
            ) -> Hresult;
            let present1: PfnPresent1 = unsafe { vtable_slot(self.swap_chain.as_ptr(), 22) };
            let mut dirty_rect = dirty.map(|(_, r)| r).unwrap_or_default();
            let params = DxgiPresentParameters {
                dirty_rects_count: u32::from(dirty.is_some()),
                p_dirty_rects: if dirty.is_some() {
                    &mut dirty_rect
                } else {
                    ptr::null_mut()
                },
                p_scroll_rect: ptr::null_mut(),
                p_scroll_offset: ptr::null_mut(),
            };
            let pres_hr = unsafe { present1(self.swap_chain.as_ptr(), sync_interval, 0, &params) };
            if pres_hr < 0 {
                return Err(hr_err("IDXGISwapChain1::Present1", pres_hr));
            }
            self.commit()
        }

        pub(super) fn commit(&self) -> Result<(), GpuError> {
            // IDCompositionDevice::Commit (vtable slot 3).
            type PfnCommit = unsafe extern "system" fn(*mut c_void) -> Hresult;
            let commit_fn: PfnCommit = unsafe { vtable_slot(self.dcomp_device.as_ptr(), 3) };
            let hr = unsafe { commit_fn(self.dcomp_device.as_ptr()) };
            if hr < 0 {
                return Err(hr_err("IDCompositionDevice::Commit", hr));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dcomp_swap_chain_desc1_defaults_and_validation() {
        let cfg = DcompSurfaceConfig::new(0, 0);
        let desc = cfg.to_swap_chain_desc1();
        assert_eq!(desc.width, 1);
        assert_eq!(desc.height, 1);
        assert_eq!(desc.format, DXGI_FORMAT_B8G8R8A8_UNORM);
        assert_eq!(desc.buffer_count, 2);
        assert_eq!(desc.buffer_usage, DXGI_USAGE_RENDER_TARGET_OUTPUT);
        assert_eq!(desc.swap_effect, DXGI_SWAP_EFFECT_FLIP_DISCARD);
        assert_eq!(desc.alpha_mode, DXGI_ALPHA_MODE_PREMULTIPLIED);
        assert_eq!(desc.sample_desc, DxgiSampleDesc { count: 1, quality: 0 });

        let custom = DcompSurfaceConfig {
            width: 1280,
            height: 720,
            buffer_count: 99,
            swap_effect: DcompSwapEffect::FlipSequential,
            alpha_mode: DcompAlphaMode::Ignore,
            vsync: true,
            topmost_visual: false,
        };
        let desc2 = custom.to_swap_chain_desc1();
        assert_eq!(desc2.width, 1280);
        assert_eq!(desc2.height, 720);
        assert_eq!(desc2.buffer_count, 16);
        assert_eq!(desc2.swap_effect, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL);
        assert_eq!(desc2.alpha_mode, DXGI_ALPHA_MODE_IGNORE);
    }

    #[test]
    fn premultiplied_bgra_packing_prevents_black_fringes() {
        // Transparent pixel -> zeroed BGRA.
        assert_eq!(pack_premultiplied_bgra(RgbaPixel::new(200, 100, 50, 0), true), [0, 0, 0, 0]);
        // Opaque pixel -> exact channel swap R<->B.
        assert_eq!(
            pack_premultiplied_bgra(RgbaPixel::new(0x12, 0x34, 0x56, 0xFF), true),
            [0x56, 0x34, 0x12, 0xFF]
        );
        // Semi-transparent white (50% alpha) -> premultiplied ~128.
        let half = pack_premultiplied_bgra(RgbaPixel::new(255, 255, 255, 128), true);
        assert_eq!(half, [128, 128, 128, 128]);
        // Non-alpha mode forces opaque 255 alpha composited over black.
        let opaque = pack_premultiplied_bgra(RgbaPixel::new(200, 100, 50, 128), false);
        assert_eq!(opaque[3], 255);
        assert_eq!(opaque[2], 100);
        assert_eq!(opaque[1], 50);
        assert_eq!(opaque[0], 25);
    }

    #[test]
    fn partial_region_encoding_and_dirty_box_clamping() {
        let pixels = vec![
            RgbaPixel::new(10, 20, 30, 255),
            RgbaPixel::new(40, 50, 60, 255),
            RgbaPixel::new(70, 80, 90, 255),
            RgbaPixel::new(100, 110, 120, 255),
        ];
        let mut buf = Vec::new();
        encode_premultiplied_bgra_region(&pixels, 2, (1, 0, 1, 2), true, &mut buf);
        assert_eq!(buf, vec![60, 50, 40, 255, 120, 110, 100, 255]);

        let sub = PixelRect::new(10, 20, 30, 40).unwrap();
        // FlipDiscard does not allow partial subresource dirty presents.
        assert_eq!(
            compute_dirty_update_box(100, 100, Some(sub), DcompSwapEffect::FlipDiscard, true),
            None
        );
        // Uninitialized FlipSequential requires full frame.
        assert_eq!(
            compute_dirty_update_box(100, 100, Some(sub), DcompSwapEffect::FlipSequential, false),
            None
        );
        // Initialized FlipSequential clamps partial rect accurately.
        let (region, d3d_box, rect) =
            compute_dirty_update_box(100, 100, Some(sub), DcompSwapEffect::FlipSequential, true)
                .unwrap();
        assert_eq!(region, (10, 20, 30, 40));
        assert_eq!(
            d3d_box,
            D3d11Box { left: 10, top: 20, front: 0, right: 40, bottom: 60, back: 1 }
        );
        assert_eq!(rect, Rect { left: 10, top: 20, right: 40, bottom: 60 });
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn non_windows_probe_returns_false_and_new_errors() {
        assert!(!probe_dcomp_available());
        assert!(Win32DcompSurface::new(1, DcompSurfaceConfig::new(64, 64)).is_err());
    }
}

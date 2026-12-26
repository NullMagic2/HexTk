//! Module: hex_toolkit::gpu
//! Purpose: Lightweight hardware GPU presentation calling system Vulkan (preferred) and
//! OpenGL/EGL APIs directly via `libloading`, with automatic fallback to CPU X11 PutImage.
//! Zero extra crate dependencies (no `ash`, no `naga`, no runtime SPIR-V compiler).

pub mod audio_compute;
pub mod canvas;
pub mod compositor;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod opengl;
pub mod render_thread;
pub mod scene;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod vulkan;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod vulkan_2d;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod vulkan_shaders;

pub use audio_compute::{
    AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS, AudioComputeShaderKind, ComputeQueueFamilyInfo,
    FFT_CONVOLVE_SPV, GpuFftConvolvePushConstants, GpuHrtfPushConstants, GpuHrtfSourceParamAbi,
    GpuMixPushConstants, GpuVoiceParamAbi, HRTF_SPATIAL_SPV, MIX_VOICES_SPV, SPIRV_HEADER_WORDS,
    SPIRV_MAGIC, SelectedComputeQueue, SpirvComputeModuleInfo, SpirvValidationError,
    VK_ERROR_DEVICE_LOST, VK_QUEUE_COMPUTE_BIT, VK_QUEUE_GRAPHICS_BIT, VK_QUEUE_TRANSFER_BIT,
    VK_SUCCESS, VK_TIMEOUT, VulkanAudioComputeDevice, VulkanAudioComputeError,
    VulkanAudioComputeProbe, VulkanDispatchResult, probe_vulkan_audio_compute_caps,
    select_compute_queue_family, validate_spirv_compute_module,
};
pub use canvas::{CanvasFrame, FrameProducer, GpuCanvas, WeakGpuCanvas};
pub use compositor::{
    AnimationEvent, AnimationEventKind, AnimationId, CanvasStreamBinding, CaretBlinkSpec,
    CompositorAnimation, CompositorCurve, CssTiming, CursorBlinkPolicy, KineticAxis, KineticPhase,
    KineticScroll2D, LayerId, LayerPropsPatch, LayerTransform, SceneDiff, SceneLayer, SceneTree,
    TransitionSpec, is_compositor_safe_css_property,
};
pub use render_thread::{
    PresentedFrame, RenderExecutor, RenderSurfaceHandle, RenderSurfaceId, RenderSurfaceMeta,
    RenderWorker,
};
pub use scene::{GpuDrawList, GpuDrawOp, QuadPixels};

use crate::surface::RgbaPixel;
use std::fmt;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};

const PREF_UNSET: u8 = 0;
const PREF_AUTO: u8 = 1;
const PREF_VULKAN: u8 = 2;
const PREF_OPENGL: u8 = 3;
const PREF_CPU: u8 = 4;

static GPU_PREFERENCE_OVERRIDE: AtomicU8 = AtomicU8::new(PREF_UNSET);
static GPU_PREFERENCE_EPOCH: AtomicU64 = AtomicU64::new(1);

/// Active GPU execution backend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GpuBackendKind {
    Vulkan,
    OpenGl,
    Cpu,
}

impl GpuBackendKind {
    /// Returns a canonical lowercase identifier (`"vulkan"`, `"opengl"`, `"cpu"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::OpenGl => "opengl",
            Self::Cpu => "cpu",
        }
    }
}

impl fmt::Display for GpuBackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Preferred hardware acceleration backend policy.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GpuPreference {
    /// Automatic hardware GPU acceleration: prefer Vulkan, fall back to OpenGL/EGL, then smooth CPU.
    #[default]
    Auto,
    /// Prefer Vulkan (falling back smoothly to CPU if Vulkan is unavailable).
    Vulkan,
    /// Prefer OpenGL via EGL/GL (falling back smoothly to CPU if OpenGL is unavailable).
    OpenGl,
    /// Disable GPU acceleration and use smooth CPU rendering.
    Cpu,
}

impl GpuPreference {
    /// Parses a backend name (`"auto"`/`"gpu"`, `"vulkan"`/`"vk"`, `"opengl"`/`"gl"`/`"egl"`,
    /// `"cpu"`/`"software"`/`"off"`).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "gpu" | "default" | "on" | "1" | "true" => Some(Self::Auto),
            "vulkan" | "vk" => Some(Self::Vulkan),
            "opengl" | "gl" | "egl" | "gles" => Some(Self::OpenGl),
            "cpu" | "software" | "off" | "none" | "0" | "false" => Some(Self::Cpu),
            _ => None,
        }
    }

    /// Returns a canonical lowercase identifier (`"auto"`, `"vulkan"`, `"opengl"`, `"cpu"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Vulkan => "vulkan",
            Self::OpenGl => "opengl",
            Self::Cpu => "cpu",
        }
    }

    /// Reads `HEXTK_GPU` (`auto`/`gpu`, `vulkan`, `opengl`/`gl`, `cpu`/`software`), defaulting to `Auto`.
    pub fn from_env() -> Self {
        std::env::var("HEXTK_GPU")
            .ok()
            .and_then(|raw| Self::parse(&raw))
            .unwrap_or(Self::Auto)
    }

    const fn to_atomic(self) -> u8 {
        match self {
            Self::Auto => PREF_AUTO,
            Self::Vulkan => PREF_VULKAN,
            Self::OpenGl => PREF_OPENGL,
            Self::Cpu => PREF_CPU,
        }
    }

    const fn from_atomic(raw: u8) -> Option<Self> {
        match raw {
            PREF_AUTO => Some(Self::Auto),
            PREF_VULKAN => Some(Self::Vulkan),
            PREF_OPENGL => Some(Self::OpenGl),
            PREF_CPU => Some(Self::Cpu),
            _ => None,
        }
    }
}

impl fmt::Display for GpuPreference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for GpuPreference {
    type Err = GpuError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or_else(|| {
            GpuError(format!(
                "unknown GPU backend '{s}' (expected auto/gpu, vulkan, opengl, or cpu)"
            ))
        })
    }
}

/// Returns the active process-wide hardware acceleration preference.
/// Uses any value set via [`set_gpu_preference`], falling back to [`GpuPreference::from_env`].
pub fn gpu_preference() -> GpuPreference {
    GpuPreference::from_atomic(GPU_PREFERENCE_OVERRIDE.load(Ordering::Acquire))
        .unwrap_or_else(GpuPreference::from_env)
}

/// Programmatically changes the process-wide hardware acceleration backend (`Auto`, `Vulkan`,
/// `OpenGl`, or `Cpu`). Existing windows without a per-window override immediately switch
/// backends and schedule a full repaint on the new renderer.
pub fn set_gpu_preference(preference: GpuPreference) {
    GPU_PREFERENCE_OVERRIDE.store(preference.to_atomic(), Ordering::Release);
    GPU_PREFERENCE_EPOCH.fetch_add(1, Ordering::AcqRel);
    crate::window::notify_global_gpu_preference_changed();
}

/// Simple hardware acceleration toggle.
/// - `true` enables automatic hardware GPU acceleration ([`GpuPreference::Auto`]: Vulkan -> OpenGL/EGL -> CPU fallback).
/// - `false` forces smooth CPU rendering ([`GpuPreference::Cpu`]).
///
/// Open windows without a per-window override live-switch on the next frame/repaint while
/// preserving widget state, text, focus, and geometry.
pub fn set_hardware_acceleration(enabled: bool) {
    set_gpu_preference(if enabled {
        GpuPreference::Auto
    } else {
        GpuPreference::Cpu
    });
}

/// Returns `true` when hardware GPU acceleration is enabled (i.e. preference is not [`GpuPreference::Cpu`]).
pub fn hardware_acceleration() -> bool {
    gpu_preference() != GpuPreference::Cpu
}

/// Clears any programmatic override set by [`set_gpu_preference`], returning to the `HEXTK_GPU`
/// environment variable (defaulting to [`GpuPreference::Auto`]).
pub fn reset_gpu_preference() {
    GPU_PREFERENCE_OVERRIDE.store(PREF_UNSET, Ordering::Release);
    GPU_PREFERENCE_EPOCH.fetch_add(1, Ordering::AcqRel);
    crate::window::notify_global_gpu_preference_changed();
}

pub(crate) fn gpu_preference_epoch() -> u64 {
    GPU_PREFERENCE_EPOCH.load(Ordering::Acquire)
}

/// Returns `true` when `name` identifies a known software/CPU rasterizer driver
/// (e.g. Mesa llvmpipe, lavapipe, softpipe, swrast, Google SwiftShader, or generic software renderers).
pub(crate) fn is_software_driver_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("llvmpipe")
        || lower.contains("lavapipe")
        || lower.contains("swiftshader")
        || lower.contains("softpipe")
        || lower.contains("swrast")
        || lower.contains("software")
        || lower.contains("microsoft basic render")
}

/// Clamps an optional dirty rectangle to `(width, height)` for partial texture/staging upload.
/// Returns `Some((x0, y0, rw, rh))` only when the backing image already holds the previous frame
/// (`initialized == true`) and the clamped dirty region is a strict non-empty sub-rectangle.
#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
pub(crate) fn clamp_dirty_region(
    width: u32,
    height: u32,
    dirty: Option<crate::geometry::PixelRect>,
    initialized: bool,
) -> Option<(u32, u32, u32, u32)> {
    dirty.filter(|_| initialized).and_then(|r| {
        let x0 = r.x().clamp(0, i64::from(width)) as u32;
        let y0 = r.y().clamp(0, i64::from(height)) as u32;
        let x1 = (r.x() + i64::from(r.width())).clamp(0, i64::from(width)) as u32;
        let y1 = (r.y() + i64::from(r.height())).clamp(0, i64::from(height)) as u32;
        let rw = x1.saturating_sub(x0);
        let rh = y1.saturating_sub(y0);
        (rw > 0 && rh > 0 && (rw < width || rh < height)).then_some((x0, y0, rw, rh))
    })
}

/// Probes all available system GPU backends (Vulkan and OpenGL) in preference order.
pub fn available_gpu_backends() -> Vec<GpuDeviceInfo> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let mut out = Vec::with_capacity(2);
        if let Some(vk) = vulkan::probe() {
            out.push(vk);
        }
        if let Some(gl) = opengl::probe() {
            out.push(gl);
        }
        out
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Vec::new()
    }
}

/// Summary of the selected GPU device and driver.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GpuDeviceInfo {
    pub backend: GpuBackendKind,
    pub name: String,
    pub hardware: bool,
}

impl GpuDeviceInfo {
    /// Returns `true` only when this device is backed by real GPU hardware (never a software
    /// rasterizer such as llvmpipe, lavapipe, SwiftShader, softpipe, or swrast).
    pub fn is_hardware(&self) -> bool {
        self.hardware && !is_software_driver_name(&self.name)
    }
}

/// Structured diagnostics describing a window's requested vs. active rendering backend.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RendererDiagnostics {
    pub requested: GpuPreference,
    pub active: GpuBackendKind,
    pub hardware_accelerated: bool,
    pub device_name: Option<String>,
    pub fallback_reason: Option<String>,
}

/// Error from probing, initializing, or presenting on a GPU backend.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GpuError(pub String);

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GpuError {}

/// Under `GpuPreference::Auto`, only real hardware GPUs qualify (Vulkan preferred over OpenGL).
/// Software rasterizers return `None` so callers fall back cleanly to smooth CPU rendering.
#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
fn select_auto_probe(
    vk: Option<GpuDeviceInfo>,
    gl: Option<GpuDeviceInfo>,
) -> Option<GpuDeviceInfo> {
    if vk.as_ref().is_some_and(GpuDeviceInfo::is_hardware) {
        return vk;
    }
    if gl.as_ref().is_some_and(GpuDeviceInfo::is_hardware) {
        return gl;
    }
    None
}

/// Probes available system GPU APIs according to `preference` (default: hardware Vulkan -> hardware OpenGL).
/// Returns `None` when CPU mode is requested, when no system GPU driver is available, or when
/// `GpuPreference::Auto` finds only software rasterizers (which fall back cleanly to CPU).
pub fn probe_gpu(preference: GpuPreference) -> Option<GpuDeviceInfo> {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        match preference {
            GpuPreference::Cpu => None,
            GpuPreference::Vulkan => vulkan::probe(),
            GpuPreference::OpenGl => opengl::probe(),
            GpuPreference::Auto => select_auto_probe(vulkan::probe(), opengl::probe()),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = preference;
        None
    }
}

enum PresenterBackend {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    Vulkan(vulkan::VulkanWindow),
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    OpenGl(opengl::OpenGlWindow),
}

/// Per-window hardware-accelerated RGBA presenter bound directly to a native window surface.
pub struct GpuPresenter {
    #[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
    backend: PresenterBackend,
    info: GpuDeviceInfo,
}

impl GpuPresenter {
    /// Creates a GPU presenter attached to an existing X11 `window_id`.
    /// Under `GpuPreference::Auto`, tries Vulkan (`VK_KHR_xlib_surface` + `VK_KHR_swapchain`)
    /// first and automatically falls back to OpenGL (`libEGL` + `libGL`/`libGLESv2`).
    pub fn for_x11_window(
        display_name: Option<&str>,
        window_id: u32,
        width: u32,
        height: u32,
        preference: GpuPreference,
    ) -> Result<Self, GpuError> {
        #[cfg(target_os = "linux")]
        {
            match preference {
                GpuPreference::Cpu => Err(GpuError("GPU disabled by preference".into())),
                GpuPreference::Vulkan => {
                    let (win, info) = vulkan::VulkanWindow::new(display_name, window_id, width, height)?;
                    Ok(Self {
                        backend: PresenterBackend::Vulkan(win),
                        info,
                    })
                }
                GpuPreference::OpenGl => {
                    let (win, info) = opengl::OpenGlWindow::new(display_name, window_id, width, height)?;
                    Ok(Self {
                        backend: PresenterBackend::OpenGl(win),
                        info,
                    })
                }
                GpuPreference::Auto => {
                    // Default to hardware Vulkan (full Vulkan 2D SDF + glyph atlas + swapchain),
                    // then fall back to hardware OpenGL/EGL (matching 2D SDF + glyph atlas + FBO),
                    // and finally fall back smoothly to CPU rendering if no hardware GPU exists.
                    let vk_reason = match vulkan::VulkanWindow::new(
                        display_name,
                        window_id,
                        width,
                        height,
                    ) {
                        Ok((win, info)) if info.is_hardware() => {
                            return Ok(Self {
                                backend: PresenterBackend::Vulkan(win),
                                info,
                            });
                        }
                        Ok((_, info)) => {
                            format!("Vulkan device '{}' is a software rasterizer", info.name)
                        }
                        Err(err) => format!("Vulkan unavailable: {err}"),
                    };
                    match opengl::OpenGlWindow::new(display_name, window_id, width, height) {
                        Ok((win, info)) if info.is_hardware() => Ok(Self {
                            backend: PresenterBackend::OpenGl(win),
                            info,
                        }),
                        Ok((_, info)) => Err(GpuError(format!(
                            "no hardware GPU available ({vk_reason}; OpenGL renderer '{}' is a software rasterizer); falling back to CPU rendering",
                            info.name
                        ))),
                        Err(gl_err) => Err(GpuError(format!(
                            "no hardware GPU available ({vk_reason}; OpenGL unavailable: {gl_err}); falling back to CPU rendering"
                        ))),
                    }
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (display_name, window_id, width, height, preference);
            Err(GpuError("X11 GPU presentation is only supported on Linux".into()))
        }
    }

    /// Creates a GPU presenter attached to a native Wayland `(wl_display, wl_surface)` pair.
    /// Under `GpuPreference::Auto`, tries Vulkan (`VK_KHR_wayland_surface`) first, then
    /// OpenGL/EGL (`libwayland-egl` + `EGL_PLATFORM_WAYLAND_KHR`), falling back to `wl_shm` CPU.
    #[cfg(target_os = "linux")]
    pub(crate) fn for_wayland_surface(
        handles: crate::wayland::WaylandSurfaceHandles,
        width: u32,
        height: u32,
        preference: GpuPreference,
    ) -> Result<Self, GpuError> {
        match preference {
            GpuPreference::Cpu => Err(GpuError("GPU disabled by preference".into())),
            GpuPreference::Vulkan => {
                let (win, info) =
                    vulkan::VulkanWindow::new_wayland(handles.display, handles.surface, width, height)?;
                Ok(Self {
                    backend: PresenterBackend::Vulkan(win),
                    info,
                })
            }
            GpuPreference::OpenGl => {
                let (win, info) =
                    opengl::OpenGlWindow::new_wayland(handles.display, handles.surface, width, height)?;
                Ok(Self {
                    backend: PresenterBackend::OpenGl(win),
                    info,
                })
            }
            GpuPreference::Auto => {
                let vk_reason = match vulkan::VulkanWindow::new_wayland(
                    handles.display,
                    handles.surface,
                    width,
                    height,
                ) {
                    Ok((win, info)) if info.is_hardware() => {
                        return Ok(Self {
                            backend: PresenterBackend::Vulkan(win),
                            info,
                        });
                    }
                    Ok((_, info)) => {
                        format!("Vulkan device '{}' is a software rasterizer", info.name)
                    }
                    Err(err) => format!("Vulkan unavailable: {err}"),
                };
                match opengl::OpenGlWindow::new_wayland(
                    handles.display,
                    handles.surface,
                    width,
                    height,
                ) {
                    Ok((win, info)) if info.is_hardware() => Ok(Self {
                        backend: PresenterBackend::OpenGl(win),
                        info,
                    }),
                    Ok((_, info)) => Err(GpuError(format!(
                        "no hardware Wayland GPU available ({vk_reason}; OpenGL renderer '{}' is a software rasterizer); falling back to wl_shm rendering",
                        info.name
                    ))),
                    Err(gl_err) => Err(GpuError(format!(
                        "no hardware Wayland GPU available ({vk_reason}; OpenGL unavailable: {gl_err}); falling back to wl_shm rendering"
                    ))),
                }
            }
        }
    }

    /// Creates a GPU presenter attached to a native Win32 `(HINSTANCE, HWND)` pair.
    /// Under `GpuPreference::Auto`, tries hardware Vulkan (`VK_KHR_win32_surface`) first,
    /// then hardware WGL OpenGL (`opengl32.dll`), falling back smoothly to GDI CPU rendering.
    #[cfg(target_os = "windows")]
    pub(crate) fn for_win32_window(
        handles: crate::win32::Win32SurfaceHandles,
        width: u32,
        height: u32,
        preference: GpuPreference,
    ) -> Result<Self, GpuError> {
        match preference {
            GpuPreference::Cpu => Err(GpuError("GPU disabled by preference".into())),
            GpuPreference::Vulkan => {
                let (win, info) =
                    vulkan::VulkanWindow::new_win32(handles.hinstance, handles.hwnd, width, height)?;
                Ok(Self { backend: PresenterBackend::Vulkan(win), info })
            }
            GpuPreference::OpenGl => {
                let (win, info) =
                    opengl::OpenGlWindow::new_win32(handles.hinstance, handles.hwnd, width, height)?;
                Ok(Self { backend: PresenterBackend::OpenGl(win), info })
            }
            GpuPreference::Auto => {
                let vk_reason = match vulkan::VulkanWindow::new_win32(
                    handles.hinstance,
                    handles.hwnd,
                    width,
                    height,
                ) {
                    Ok((win, info)) if info.is_hardware() => {
                        return Ok(Self { backend: PresenterBackend::Vulkan(win), info });
                    }
                    Ok((_, info)) => {
                        format!("Vulkan device '{}' is a software rasterizer", info.name)
                    }
                    Err(err) => format!("Vulkan unavailable: {err}"),
                };
                match opengl::OpenGlWindow::new_win32(handles.hinstance, handles.hwnd, width, height) {
                    Ok((win, info)) if info.is_hardware() => {
                        Ok(Self { backend: PresenterBackend::OpenGl(win), info })
                    }
                    Ok((_, info)) => Err(GpuError(format!(
                        "no hardware Win32 GPU available ({vk_reason}; WGL OpenGL renderer '{}' is a software rasterizer); falling back to GDI CPU rendering",
                        info.name
                    ))),
                    Err(gl_err) => Err(GpuError(format!(
                        "no hardware Win32 GPU available ({vk_reason}; WGL OpenGL unavailable: {gl_err}); falling back to GDI CPU rendering"
                    ))),
                }
            }
        }
    }

    pub fn backend(&self) -> GpuBackendKind {
        self.info.backend
    }

    pub fn device_info(&self) -> &GpuDeviceInfo {
        &self.info
    }

    /// True when the active GPU backend can execute 2D widget draw lists directly on the GPU.
    pub fn supports_draw_list(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        match &self.backend {
            PresenterBackend::Vulkan(win) => win.supports_draw_list(),
            PresenterBackend::OpenGl(_) => true,
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            false
        }
    }

    /// True when the GPU backend's persistent framebuffer must be repainted in full (initial frame or resize).
    pub fn needs_full_redraw(&self, width: u32, height: u32) -> bool {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        match &self.backend {
            PresenterBackend::Vulkan(win) => win.needs_full_redraw(width, height),
            PresenterBackend::OpenGl(win) => win.needs_full_redraw(width, height),
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (width, height);
            false
        }
    }

    /// Executes a recorded 2D widget `GpuDrawList` directly on the GPU and presents the frame.
    pub fn render_draw_list(&mut self, list: &GpuDrawList) -> Result<(), GpuError> {
        self.render_pass(list, true, None, &[list.clip])
    }

    /// Synchronously imports `frame` into this presenter's GPU backend (warming the internal
    /// DMA-BUF texture cache on success) and returns an explicit error if the device, format,
    /// or DRM modifier is rejected.
    pub fn try_import_dmabuf(&mut self, frame: &crate::dmabuf::DmabufFrame) -> Result<(), GpuError> {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        match &mut self.backend {
            PresenterBackend::Vulkan(win) => win.try_import_dmabuf(frame),
            PresenterBackend::OpenGl(win) => win.try_import_dmabuf(frame),
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = frame;
            Err(GpuError("DMA-BUF GPU import is only supported on Linux".into()))
        }
    }

    /// Reports the DMA-BUF zero-copy capabilities of this presenter's active GPU backend.
    pub fn dmabuf_capabilities(&self) -> crate::dmabuf::DmabufCapabilities {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        match &self.backend {
            PresenterBackend::Vulkan(win) => win.dmabuf_capabilities(&self.info.name),
            PresenterBackend::OpenGl(win) => win.dmabuf_capabilities(&self.info.name),
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            crate::dmabuf::DmabufCapabilities::cpu()
        }
    }

    /// A window with `cuts` keeps its transparency, also when nothing is cut out of it.
    pub(crate) fn render_pass(
        &mut self, list: &GpuDrawList, present: bool,
        cuts: Option<&[crate::geometry::PixelRect]>, damage: &[crate::geometry::PixelRect],
    ) -> Result<(), GpuError> {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        match &mut self.backend {
            PresenterBackend::Vulkan(win) => win.render_draw_list(list, present, cuts, damage),
            PresenterBackend::OpenGl(win) => win.render_draw_list(list, present, cuts.unwrap_or_default()),
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (list, present, cuts, damage);
            Err(GpuError("GPU 2D rendering is not supported on this platform".into()))
        }
    }

    /// Presents a tightly packed `width * height` RGBA8 pixel frame to the window on the GPU.
    /// Automatically recreates the swapchain/texture when `width`/`height` change.
    pub fn present_rgba(
        &mut self,
        pixels: &[RgbaPixel],
        width: u32,
        height: u32,
        alpha: bool,
    ) -> Result<(), GpuError> {
        self.present_rgba_region(pixels, width, height, alpha, None)
    }

    /// Presents a frame, uploading only the `dirty` sub-rectangle when the backend holds a
    /// persistent backing image/texture (Vulkan and OpenGL/EGL).
    pub fn present_rgba_region(
        &mut self,
        pixels: &[RgbaPixel],
        width: u32,
        height: u32,
        alpha: bool,
        dirty: Option<crate::geometry::PixelRect>,
    ) -> Result<(), GpuError> {
        let expected = (width as usize).saturating_mul(height as usize);
        if width == 0 || height == 0 || pixels.len() < expected {
            return Err(GpuError("invalid RGBA frame dimensions".into()));
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        match &mut self.backend {
            PresenterBackend::Vulkan(win) => {
                win.present_rgba(&pixels[..expected], width, height, alpha, dirty)
            }
            PresenterBackend::OpenGl(win) => {
                win.present_rgba(&pixels[..expected], width, height, alpha, dirty)
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (pixels, width, height, alpha, dirty);
            unreachable!()
        }
    }
}

#[cfg(test)]
mod m1_tests {
    use super::*;
    use crate::geometry::PixelRect;

    #[test]
    fn m1_software_driver_rejection_and_auto_probe() {
        for name in [
            "llvmpipe (LLVM 19.1.1, 256 bits)",
            "lavapipe",
            "Google SwiftShader",
            "softpipe",
            "Mesa swrast",
            "Generic Software Rasterizer",
            "Microsoft Basic Render Driver",
        ] {
            assert!(
                is_software_driver_name(name),
                "expected '{name}' to be classified as software rasterizer"
            );
            let vk_info = GpuDeviceInfo {
                backend: GpuBackendKind::Vulkan,
                name: name.to_owned(),
                hardware: true, // Even if a buggy driver claims hardware, is_hardware() rejects it.
            };
            assert!(!vk_info.is_hardware());
            let gl_info = GpuDeviceInfo {
                backend: GpuBackendKind::OpenGl,
                name: name.to_owned(),
                hardware: false,
            };
            assert!(!gl_info.is_hardware());
            assert_eq!(select_auto_probe(Some(vk_info), Some(gl_info)), None);
        }

        let hw_vk = GpuDeviceInfo {
            backend: GpuBackendKind::Vulkan,
            name: "AMD Radeon RX 7800 XT (RADV NAVI32)".to_owned(),
            hardware: true,
        };
        let hw_gl = GpuDeviceInfo {
            backend: GpuBackendKind::OpenGl,
            name: "Mesa Intel(R) Iris(R) Xe Graphics".to_owned(),
            hardware: true,
        };
        let sw_vk = GpuDeviceInfo {
            backend: GpuBackendKind::Vulkan,
            name: "llvmpipe (LLVM 19.1.1, 256 bits)".to_owned(),
            hardware: false,
        };
        assert!(hw_vk.is_hardware());
        assert!(hw_gl.is_hardware());
        // Auto prefers hardware Vulkan, falls back to hardware OpenGL when Vulkan is software,
        // and falls back cleanly to None (CPU) when neither is real hardware.
        assert_eq!(
            select_auto_probe(Some(hw_vk.clone()), Some(hw_gl.clone())),
            Some(hw_vk)
        );
        assert_eq!(select_auto_probe(Some(sw_vk), Some(hw_gl.clone())), Some(hw_gl));
        assert_eq!(select_auto_probe(None, None), None);
    }

    #[test]
    fn m1_hardware_acceleration_toggle_and_window_diagnostics() {
        use crate::entry::Entry;
        use crate::widget_object::OwnedWidget;
        use crate::window::{Window, WindowDefaultSize};

        reset_gpu_preference();
        let epoch_before = gpu_preference_epoch();

        let win = Window::new();
        win.set_default_size(640, 480);
        let entry = Entry::new("hello hextk").expect("entry");
        entry.widget().show().expect("show entry");
        let owned = OwnedWidget::new(entry.clone());
        win.set_child(Some(&owned)).expect("set_child");
        win.set_focus(Some(&owned)).expect("set_focus");

        set_hardware_acceleration(false);
        assert!(!hardware_acceleration());
        assert_eq!(gpu_preference(), GpuPreference::Cpu);
        assert!(gpu_preference_epoch() > epoch_before);
        assert_eq!(
            win.renderer_diagnostics(),
            RendererDiagnostics {
                requested: GpuPreference::Cpu,
                active: GpuBackendKind::Cpu,
                hardware_accelerated: false,
                device_name: None,
                fallback_reason: None,
            }
        );

        let epoch_cpu = gpu_preference_epoch();
        set_hardware_acceleration(true);
        assert!(hardware_acceleration());
        assert_eq!(gpu_preference(), GpuPreference::Auto);
        assert!(gpu_preference_epoch() > epoch_cpu);

        let diag = win.renderer_diagnostics();
        assert_eq!(diag.requested, GpuPreference::Auto);
        assert_eq!(diag.active, GpuBackendKind::Cpu);
        assert!(!diag.hardware_accelerated);
        assert!(diag.device_name.is_none());
        assert!(
            diag.fallback_reason.is_some(),
            "fallback_reason must explain why CPU is active when Auto was requested"
        );

        // Live toggle preserves widget text, focus, and window geometry.
        assert_eq!(entry.get_text().expect("get_text"), "hello hextk");
        assert!(
            win.get_focus()
                .is_some_and(|w| w.widget_state().shares_state_with(&entry.widget()))
        );
        assert_eq!(
            win.default_size(),
            WindowDefaultSize {
                width: 640,
                height: 480,
            }
        );

        // Per-window CPU override produces no fallback_reason even while global is Auto.
        win.set_gpu_preference(Some(GpuPreference::Cpu));
        let override_diag = win.renderer_diagnostics();
        assert_eq!(override_diag.requested, GpuPreference::Cpu);
        assert_eq!(override_diag.active, GpuBackendKind::Cpu);
        assert_eq!(override_diag.fallback_reason, None);

        reset_gpu_preference();
    }

    #[test]
    fn m1_partial_damage_region_clamping() {
        let sub = PixelRect::new(10, 20, 40, 30).unwrap();
        // Uninitialized backing always performs a full upload (None).
        assert_eq!(clamp_dirty_region(800, 600, Some(sub), false), None);
        // Initialized backing clamps sub-rect cleanly.
        assert_eq!(
            clamp_dirty_region(800, 600, Some(sub), true),
            Some((10, 20, 40, 30))
        );
        // Full-frame dirty rect collapses to full upload (None).
        let full = PixelRect::new(0, 0, 800, 600).unwrap();
        assert_eq!(clamp_dirty_region(800, 600, Some(full), true), None);
        // Out-of-bounds partial rect is clamped to intersection.
        let edge = PixelRect::new(790, 580, 50, 50).unwrap();
        assert_eq!(
            clamp_dirty_region(800, 600, Some(edge), true),
            Some((790, 580, 10, 20))
        );
    }
}

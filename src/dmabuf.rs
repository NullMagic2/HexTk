//! Agnostic zero-copy Linux DMA-BUF frame descriptor, content-fit geometry, `DmabufSurface`
//! widget, and safe linear `mmap` + `DMA_BUF_IOCTL_SYNC` CPU fallback.
#![deny(unsafe_code)]

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, MAX_PIXEL_DIMENSION, PixelRect};
use crate::signal::HandlerId;
use crate::surface::{CpuSurface, RgbaPixel};
use crate::widget::{WidgetClass, WidgetDraw, WidgetNativeClassFuture, WidgetState};
use crate::widget_object::WidgetObject;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
#[cfg(unix)]
use std::os::fd::{BorrowedFd, OwnedFd};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};

pub const fn fourcc_code(a: u8, b: u8, c: u8, d: u8) -> u32 { u32::from_le_bytes([a, b, c, d]) }
pub const DRM_FORMAT_ARGB8888: u32 = fourcc_code(b'A', b'R', b'2', b'4');
pub const DRM_FORMAT_XRGB8888: u32 = fourcc_code(b'X', b'R', b'2', b'4');
pub const DRM_FORMAT_ABGR8888: u32 = fourcc_code(b'A', b'B', b'2', b'4');
pub const DRM_FORMAT_XBGR8888: u32 = fourcc_code(b'X', b'B', b'2', b'4');
pub const DRM_FORMAT_RGBA8888: u32 = fourcc_code(b'R', b'A', b'2', b'4');
pub const DRM_FORMAT_RGBX8888: u32 = fourcc_code(b'R', b'X', b'2', b'4');
pub const DRM_FORMAT_BGRA8888: u32 = fourcc_code(b'B', b'A', b'2', b'4');
pub const DRM_FORMAT_BGRX8888: u32 = fourcc_code(b'B', b'X', b'2', b'4');
pub const DRM_FORMAT_MOD_LINEAR: u64 = 0;
pub const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

/// All DRM FourCC formats accepted by HexTk's zero-copy GPU and linear CPU DMA-BUF paths.
pub const SUPPORTED_DRM_FOURCCS: &[u32] = &[
    DRM_FORMAT_ARGB8888, DRM_FORMAT_XRGB8888, DRM_FORMAT_ABGR8888, DRM_FORMAT_XBGR8888,
    DRM_FORMAT_RGBA8888, DRM_FORMAT_RGBX8888, DRM_FORMAT_BGRA8888, DRM_FORMAT_BGRX8888,
];

/// DMA-BUF zero-copy import capabilities of a window's active GPU presenter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DmabufCapabilities {
    pub backend: crate::gpu::GpuBackendKind,
    pub zero_copy_supported: bool,
    pub modifiers_supported: bool,
    pub device_name: Option<String>,
    pub supported_fourccs: &'static [u32],
}

impl DmabufCapabilities {
    pub const fn cpu() -> Self {
        Self {
            backend: crate::gpu::GpuBackendKind::Cpu,
            zero_copy_supported: false,
            modifiers_supported: false,
            device_name: None,
            supported_fourccs: SUPPORTED_DRM_FOURCCS,
        }
    }
}

/// Scales `[top_left, top_right, bottom_right, bottom_left]` corner radii proportionally
/// per CSS Backgrounds Level 3 whenever adjacent corners exceed `width` or `height`.
pub fn clamp_corner_radii(radii: [f32; 4], width: u32, height: u32) -> [f32; 4] {
    let mut r = radii.map(|v| if v.is_finite() && v > 0.0 { v } else { 0.0 });
    if r.iter().all(|&v| v == 0.0) || width == 0 || height == 0 { return [0.0; 4]; }
    let (w, h) = (width as f32, height as f32);
    let mut factor = 1.0_f32;
    for (sum, span) in [(r[0] + r[1], w), (r[3] + r[2], w), (r[0] + r[3], h), (r[1] + r[2], h)] {
        if sum > span && sum > 0.0 { factor = factor.min(span / sum); }
    }
    if factor < 1.0 { for v in &mut r { *v *= factor; } }
    r
}

pub const fn has_alpha(fourcc: u32) -> bool {
    matches!(fourcc, DRM_FORMAT_ARGB8888 | DRM_FORMAT_ABGR8888 | DRM_FORMAT_RGBA8888 | DRM_FORMAT_BGRA8888)
}

pub const fn fourcc_without_alpha(fourcc: u32) -> u32 {
    match fourcc {
        DRM_FORMAT_ARGB8888 => DRM_FORMAT_XRGB8888, DRM_FORMAT_ABGR8888 => DRM_FORMAT_XBGR8888,
        DRM_FORMAT_RGBA8888 => DRM_FORMAT_RGBX8888, DRM_FORMAT_BGRA8888 => DRM_FORMAT_BGRX8888,
        other => other,
    }
}

pub const fn bytes_per_pixel(fourcc: u32) -> Option<u32> {
    if matches!(fourcc_without_alpha(fourcc), DRM_FORMAT_XRGB8888 | DRM_FORMAT_XBGR8888 | DRM_FORMAT_RGBX8888 | DRM_FORMAT_BGRX8888) { Some(4) } else { None }
}

pub const fn decode_drm_pixel(fourcc: u32, b: [u8; 4]) -> Option<RgbaPixel> {
    match fourcc {
        DRM_FORMAT_ARGB8888 => Some(RgbaPixel::new(b[2], b[1], b[0], b[3])),
        DRM_FORMAT_XRGB8888 => Some(RgbaPixel::new(b[2], b[1], b[0], 255)),
        DRM_FORMAT_ABGR8888 => Some(RgbaPixel::new(b[0], b[1], b[2], b[3])),
        DRM_FORMAT_XBGR8888 => Some(RgbaPixel::new(b[0], b[1], b[2], 255)),
        DRM_FORMAT_RGBA8888 => Some(RgbaPixel::new(b[3], b[2], b[1], b[0])),
        DRM_FORMAT_RGBX8888 => Some(RgbaPixel::new(b[3], b[2], b[1], 255)),
        DRM_FORMAT_BGRA8888 => Some(RgbaPixel::new(b[1], b[2], b[3], b[0])),
        DRM_FORMAT_BGRX8888 => Some(RgbaPixel::new(b[1], b[2], b[3], 255)),
        _ => None,
    }
}

static NEXT_BUFFER_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_SURFACE_LISTENER_ID: AtomicU64 = AtomicU64::new(1);
pub fn next_dmabuf_buffer_id() -> u64 { NEXT_BUFFER_ID.fetch_add(1, Ordering::Relaxed) }
fn render_err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Render, kind, msg) }

static SURFACE_IMPORT_LISTENERS: std::sync::OnceLock<
    Mutex<HashMap<u64, std::sync::Weak<Mutex<Option<ToolkitError>>>>>,
> = std::sync::OnceLock::new();

fn surface_import_listeners() -> &'static Mutex<HashMap<u64, std::sync::Weak<Mutex<Option<ToolkitError>>>>> {
    SURFACE_IMPORT_LISTENERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_surface_listener(id: u64, slot: std::sync::Weak<Mutex<Option<ToolkitError>>>) {
    let mut map = surface_import_listeners().lock().unwrap_or_else(|e| e.into_inner());
    map.insert(id, slot);
}

fn unregister_surface_listener(id: u64) {
    let mut map = surface_import_listeners().lock().unwrap_or_else(|e| e.into_inner());
    map.remove(&id);
}

fn notify_surface_listener(id: u64, err: &ToolkitError) {
    if id == 0 { return; }
    let slot = {
        let mut map = surface_import_listeners().lock().unwrap_or_else(|e| e.into_inner());
        let upgraded = map.get(&id).and_then(std::sync::Weak::upgrade);
        if upgraded.is_none() { map.remove(&id); }
        upgraded
    };
    if let Some(slot) = slot {
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(err.clone());
    }
}

#[derive(Clone, Debug)]
pub struct DmabufPlane {
    #[cfg(unix)]
    pub fd: Arc<OwnedFd>,
    pub offset: u32,
    pub stride: u32,
}

#[cfg(unix)]
impl DmabufPlane {
    pub fn new(fd: OwnedFd, offset: u32, stride: u32) -> Self { Self { fd: Arc::new(fd), offset, stride } }
    pub fn from_shared_fd(fd: Arc<OwnedFd>, offset: u32, stride: u32) -> Self { Self { fd, offset, stride } }
    pub fn from_borrowed_fd(fd: BorrowedFd<'_>, offset: u32, stride: u32) -> Result<Self, ToolkitError> {
        Ok(Self::new(fd.try_clone_to_owned()?, offset, stride))
    }
}

#[derive(Clone, Debug)]
pub struct DmabufFrame {
    buffer_id: u64, generation: u64, width: u32, height: u32, fourcc: u32, modifier: u64,
    y_inverted: bool, src_crop: Option<PixelRect>, planes: Arc<[DmabufPlane]>,
    #[cfg(unix)]
    acquire_fence: Option<Arc<OwnedFd>>,
    corner_radii: [f32; 4], require_zero_copy: bool,
    import_status: Arc<Mutex<Option<Result<(), ToolkitError>>>>,
    surface_listener_id: u64,
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<DmabufFrame>();
};

impl DmabufFrame {
    pub fn new(width: u32, height: u32, fourcc: u32, modifier: u64, planes: impl Into<Arc<[DmabufPlane]>>) -> Result<Self, ToolkitError> {
        if width == 0 || height == 0 || width > MAX_PIXEL_DIMENSION || height > MAX_PIXEL_DIMENSION {
            return Err(render_err(ErrorKind::InvalidGeometry, "dmabuf: invalid frame dimensions"));
        }
        let planes: Arc<[DmabufPlane]> = planes.into();
        if !(1..=4).contains(&planes.len()) || planes.iter().any(|p| p.stride == 0) {
            return Err(render_err(ErrorKind::InvalidArgument, "dmabuf: invalid plane count or stride"));
        }
        Ok(Self {
            buffer_id: next_dmabuf_buffer_id(), generation: 0, width, height, fourcc, modifier,
            y_inverted: false, src_crop: None, planes,
            #[cfg(unix)]
            acquire_fence: None,
            corner_radii: [0.0; 4], require_zero_copy: false,
            import_status: Arc::new(Mutex::new(None)), surface_listener_id: 0,
        })
    }
    pub fn new_single_plane(width: u32, height: u32, fourcc: u32, modifier: u64, plane: DmabufPlane) -> Result<Self, ToolkitError> {
        Self::new(width, height, fourcc, modifier, [plane])
    }
    pub fn with_buffer_id(mut self, buffer_id: u64) -> Self { self.buffer_id = buffer_id; self }
    pub fn with_generation(mut self, generation: u64) -> Self { self.generation = generation; self }
    pub fn with_y_inverted(mut self, y_inverted: bool) -> Self { self.y_inverted = y_inverted; self }
    pub fn with_crop(mut self, crop: Option<PixelRect>) -> Self { self.src_crop = crop; self }
    #[cfg(unix)]
    pub fn with_acquire_fence(mut self, fence: Option<Arc<OwnedFd>>) -> Self { self.acquire_fence = fence; self }
    pub fn with_corner_radius(self, radius: f32) -> Self { self.with_corner_radii([radius; 4]) }
    pub fn with_corner_radii(mut self, radii: [f32; 4]) -> Self {
        self.corner_radii = radii.map(|r| if r.is_finite() && r > 0.0 { r } else { 0.0 });
        self
    }
    /// When `true`, forbids silent linear `mmap` CPU fallback if zero-copy GPU import fails
    /// (always reporting the import failure via [`Self::last_import_error`] and
    /// [`DmabufSurface::connect_import_error`]).
    pub fn with_require_zero_copy(mut self, require: bool) -> Self { self.require_zero_copy = require; self }
    pub(crate) fn with_surface_listener(mut self, id: u64) -> Self { self.surface_listener_id = id; self }

    pub const fn buffer_id(&self) -> u64 { self.buffer_id }
    pub const fn generation(&self) -> u64 { self.generation }
    pub const fn width(&self) -> u32 { self.width }
    pub const fn height(&self) -> u32 { self.height }
    pub const fn fourcc(&self) -> u32 { self.fourcc }
    pub const fn modifier(&self) -> u64 { self.modifier }
    pub const fn y_inverted(&self) -> bool { self.y_inverted }
    pub const fn src_crop(&self) -> Option<PixelRect> { self.src_crop }
    pub fn planes(&self) -> &[DmabufPlane] { &self.planes }
    #[cfg(unix)]
    pub fn acquire_fence(&self) -> Option<&Arc<OwnedFd>> { self.acquire_fence.as_ref() }
    pub const fn has_alpha(&self) -> bool { has_alpha(self.fourcc) }
    pub const fn corner_radii(&self) -> [f32; 4] { self.corner_radii }
    pub const fn requires_zero_copy(&self) -> bool { self.require_zero_copy }

    /// Returns the most recent GPU/CPU import result recorded for this frame handle, if any.
    pub fn import_status(&self) -> Option<Result<(), ToolkitError>> {
        self.import_status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    /// Returns `Some(true)` if the last import succeeded, `Some(false)` if it failed, or `None` if not yet imported.
    pub fn import_succeeded(&self) -> Option<bool> {
        self.import_status.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(Result::is_ok)
    }
    /// Returns the error from the most recent failed import attempt on this frame handle.
    pub fn last_import_error(&self) -> Option<ToolkitError> {
        self.import_status.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|r| r.as_ref().err().cloned())
    }
    pub fn clear_import_status(&self) {
        *self.import_status.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    /// Validates whether this frame can be mapped directly on the CPU (single-plane linear RGB32).
    pub fn can_mmap_cpu(&self) -> Result<(), ToolkitError> {
        #[cfg(target_os = "linux")] { mmap_fallback::can_map_linear(self) }
        #[cfg(not(target_os = "linux"))] { Err(render_err(ErrorKind::Unsupported, "dmabuf: linux required")) }
    }

    pub(crate) fn record_import_result(&self, result: Result<(), ToolkitError>) {
        let should_notify = {
            let mut guard = self.import_status.lock().unwrap_or_else(|e| e.into_inner());
            let changed = match (guard.as_ref(), &result) {
                (Some(Ok(())), Ok(())) => false,
                (Some(Err(prev)), Err(next)) => prev.to_string() != next.to_string(),
                _ => true,
            };
            *guard = Some(result.clone());
            changed
        };
        if should_notify && let Err(err) = &result {
            notify_surface_listener(self.surface_listener_id, err);
        }
    }

    pub fn effective_crop(&self) -> PixelRect {
        let full = PixelRect::new(0, 0, self.width, self.height).expect("validated dmabuf bounds");
        self.src_crop.and_then(|c| c.intersection(full)).filter(|c| !c.is_empty()).unwrap_or(full)
    }

    pub fn normalized_uv(&self) -> [f32; 4] {
        let (crop, fw, fh) = (self.effective_crop(), self.width as f32, self.height as f32);
        let (v0, v1) = if self.y_inverted { (1.0 - crop.y() as f32 / fh, 1.0 - crop.bottom() as f32 / fh) } else { (crop.y() as f32 / fh, crop.bottom() as f32 / fh) };
        [crop.x() as f32 / fw, v0, crop.right() as f32 / fw, v1]
    }

    pub fn wait_acquire_fence(&self, timeout_ms: i32) -> Result<bool, ToolkitError> {
        #[cfg(target_os = "linux")] {
            let Some(fence) = &self.acquire_fence else { return Ok(true) };
            mmap_fallback::poll_readable(fence.as_ref(), timeout_ms)
        }
        #[cfg(not(target_os = "linux"))] { let _ = timeout_ms; Ok(true) }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DmabufContentFit { #[default] Contain, Fill, Cover, OneToOne }

pub fn compute_content_fit(fit: DmabufContentFit, src: PixelRect, dst: PixelRect) -> Option<(PixelRect, PixelRect)> {
    if src.is_empty() || dst.is_empty() { return None; }
    let ((sw, sh), (aw, ah)) = ((src.width(), src.height()), (dst.width(), dst.height()));
    match fit {
        DmabufContentFit::Fill => Some((dst, src)),
        DmabufContentFit::Contain => {
            let (dw, dh) = if u64::from(aw) * u64::from(sh) <= u64::from(ah) * u64::from(sw) {
                (aw, ((u64::from(aw) * u64::from(sh) + u64::from(sw) / 2) / u64::from(sw)).clamp(1, u64::from(ah)) as u32)
            } else {
                (((u64::from(ah) * u64::from(sw) + u64::from(sh) / 2) / u64::from(sh)).clamp(1, u64::from(aw)) as u32, ah)
            };
            Some((PixelRect::new(dst.x() + i64::from(aw - dw) / 2, dst.y() + i64::from(ah - dh) / 2, dw, dh).ok()?, src))
        }
        DmabufContentFit::Cover => {
            let (vw, vh) = if u64::from(aw) * u64::from(sh) >= u64::from(ah) * u64::from(sw) {
                (sw, ((u64::from(sw) * u64::from(ah) + u64::from(aw) / 2) / u64::from(aw)).clamp(1, u64::from(sh)) as u32)
            } else {
                (((u64::from(sh) * u64::from(aw) + u64::from(ah) / 2) / u64::from(ah)).clamp(1, u64::from(sw)) as u32, sh)
            };
            Some((dst, PixelRect::new(src.x() + i64::from(sw - vw) / 2, src.y() + i64::from(sh - vh) / 2, vw, vh).ok()?))
        }
        DmabufContentFit::OneToOne => {
            let (dw, dx, vw, vx) = if sw <= aw { (sw, dst.x() + i64::from(aw - sw) / 2, sw, src.x()) } else { (aw, dst.x(), aw, src.x() + i64::from(sw - aw) / 2) };
            let (dh, dy, vh, vy) = if sh <= ah { (sh, dst.y() + i64::from(ah - sh) / 2, sh, src.y()) } else { (ah, dst.y(), ah, src.y() + i64::from(sh - ah) / 2) };
            Some((PixelRect::new(dx, dy, dw, dh).ok()?, PixelRect::new(vx, vy, vw, vh).ok()?))
        }
    }
}

pub fn map_scanout_damage_rect(dmg: PixelRect, vis: PixelRect, dst: PixelRect, linear: bool) -> Option<PixelRect> {
    let sub = dmg.intersection(vis)?;
    if sub.is_empty() || dst.is_empty() { return None; }
    let (vw, vh, dw, dh, pad) = (u64::from(vis.width()), u64::from(vis.height()), u64::from(dst.width()), u64::from(dst.height()), u64::from(linear));
    let (rx0, ry0, rx1, ry1) = ((sub.x() - vis.x()).max(0) as u64, (sub.y() - vis.y()).max(0) as u64, (sub.right() - vis.x()).max(0) as u64, (sub.bottom() - vis.y()).max(0) as u64);
    let (dx0, dy0, dx1, dy1) = ((rx0 * dw / vw).saturating_sub(pad), (ry0 * dh / vh).saturating_sub(pad), ((rx1 * dw).div_ceil(vw) + pad).min(dw), ((ry1 * dh).div_ceil(vh) + pad).min(dh));
    (dx1 > dx0 && dy1 > dy0).then(|| PixelRect::new(dst.x() + dx0 as i64, dst.y() + dy0 as i64, (dx1 - dx0) as u32, (dy1 - dy0) as u32).ok())?
}

#[doc(hidden)]
pub struct DmabufSurfaceInner {
    surface_id: u64,
    widget: WidgetState,
    frame: RefCell<Option<DmabufFrame>>,
    content_fit: Cell<DmabufContentFit>,
    linear_filter: Cell<bool>,
    corner_radii: Cell<Option<[f32; 4]>>,
    require_zero_copy: Cell<bool>,
    event_window: RefCell<Option<crate::gdk_window::GdkWindow>>,
    runtime_error: RefCell<Option<ToolkitError>>,
    import_error: RefCell<Option<ToolkitError>>,
    shared_import_error: Arc<Mutex<Option<ToolkitError>>>,
    import_error_signal: crate::signal::Signal<ToolkitError>,
}

impl Drop for DmabufSurfaceInner {
    fn drop(&mut self) {
        unregister_surface_listener(self.surface_id);
    }
}

struct DmabufSurfaceClass(Weak<DmabufSurfaceInner>);
impl DmabufSurfaceClass { fn surface(&self) -> Option<DmabufSurface> { self.0.upgrade().map(DmabufSurface) } }

fn resolve_css_corner_radii(widget: &WidgetState, dst: PixelRect) -> [f32; 4] {
    if !crate::effects::current_effect_settings().effective_corners().enabled {
        return [0.0; 4];
    }
    let Ok(ctx) = widget.get_style_context() else { return [0.0; 4] };
    let Ok(snap) = ctx.capture() else { return [0.0; 4] };
    let br = snap.computed().border_radii;
    if br.is_right_angled() { return [0.0; 4]; }
    let (w, h) = (f64::from(dst.width()), f64::from(dst.height()));
    let corner = |c: crate::css::CssCornerRadius| c.x.resolve(w).min(c.y.resolve(h)).max(0.0) as f32;
    [corner(br.top_left), corner(br.top_right), corner(br.bottom_right), corner(br.bottom_left)]
}

impl WidgetClass for DmabufSurfaceClass {
    fn can_draw_directly(&self) -> bool { true }
    fn realize(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        widget.realize_default()?;
        if let Some(parent) = widget.get_parent_window()? {
            use crate::gdk_event::GdkEventMask as M;
            let mask = [M::BUTTON_RELEASE, M::POINTER_MOTION, M::BUTTON_MOTION, M::SCROLL, M::SMOOTH_SCROLL, M::KEY_PRESS, M::KEY_RELEASE, M::ENTER_NOTIFY, M::LEAVE_NOTIFY, M::FOCUS_CHANGE].into_iter().fold(M::BUTTON_PRESS, M::union);
            let win = crate::container::create_widget_child_window(widget, &parent, widget.allocation(), mask, true)?;
            if let Some(s) = self.surface() { s.0.event_window.replace(Some(win)); }
        }
        Ok(())
    }
    fn map<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = widget.map_default().await?;
            if let Some(w) = self.surface().and_then(|s| s.0.event_window.borrow().clone()) { w.show().await?; }
            Ok(first)
        })
    }
    fn unmap<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let unmapped = widget.unmap_default().await?;
            let hidden = match self.surface().and_then(|s| s.0.event_window.borrow().clone()) { Some(w) => Some(w.hide().await?), None => None };
            Ok(hidden.or(unmapped))
        })
    }
    fn unrealize<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let mut first = None;
            if let Some(w) = self.surface().and_then(|s| s.0.event_window.borrow_mut().take()) {
                first = crate::container::destroy_widget_child_window(widget, &w).await?;
            }
            Ok(first.or(widget.unrealize_default().await?))
        })
    }
    fn size_allocate(&self, widget: &WidgetState, a: GdkRectangle, _baseline: i32) -> Result<(), ToolkitError> {
        widget.set_allocation(a)?;
        if widget.get_realized() && let Some(w) = self.surface().and_then(|s| s.0.event_window.borrow().clone()) {
            crate::container::wait_window(&w, w.move_resize(f64::from(a.x), f64::from(a.y), f64::from(a.width), f64::from(a.height)))
                .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("dmabuf surface: native: {e:?}")))?;
        }
        Ok(())
    }
    fn draw(&self, draw: &WidgetDraw) -> bool {
        let Some(s) = self.surface() else { return false };
        let Some(f) = s.frame() else { return false };
        let a = draw.widget.allocation();
        if a.width <= 0 || a.height <= 0 { return false; }
        let Ok(bounds) = PixelRect::new(i64::from(a.x), i64::from(a.y), a.width as u32, a.height as u32) else { return false };
        let Some((dst, vis)) = compute_content_fit(s.content_fit(), f.effective_crop(), bounds) else { return false };
        let radii = s.corner_radii()
            .or_else(|| { let fr = f.corner_radii(); fr.iter().any(|&v| v > 0.0).then_some(fr) })
            .unwrap_or_else(|| resolve_css_corner_radii(&draw.widget, dst));
        let require_zc = f.requires_zero_copy() || s.require_zero_copy();
        let draw_frame = f
            .with_crop(Some(vis))
            .with_require_zero_copy(require_zc)
            .with_surface_listener(s.0.surface_id);
        if let Err(e) = draw.context.paint_dmabuf_rounded(&draw_frame, dst, radii, s.linear_filter()) {
            *s.0.runtime_error.borrow_mut() = Some(e);
        }
        s.sync_shared_import_error();
        false
    }
    fn destroy(&self, _widget: &WidgetState) {
        if let Some(s) = self.surface() {
            s.0.frame.borrow_mut().take();
            unregister_surface_listener(s.0.surface_id);
        }
    }
}

#[derive(Clone)]
pub struct DmabufSurface(Rc<DmabufSurfaceInner>);
pub type DmabufView = DmabufSurface;
crate::impl_rc_handle!(DmabufSurface => DmabufSurfaceInner);
pub type WeakDmabufSurface = crate::handle::WeakHandle<DmabufSurface>;

impl Default for DmabufSurface { fn default() -> Self { Self::new() } }
impl WidgetObject for DmabufSurface { fn widget_state(&self) -> WidgetState { self.widget() } }

impl DmabufSurface {
    pub fn new() -> Self {
        let surface_id = NEXT_SURFACE_LISTENER_ID.fetch_add(1, Ordering::Relaxed);
        let shared_import_error = Arc::new(Mutex::new(None));
        register_surface_listener(surface_id, Arc::downgrade(&shared_import_error));
        let s = Self(Rc::new_cyclic(|weak| {
            DmabufSurfaceInner {
                surface_id,
                widget: WidgetState::with_builtin_class(Rc::new(DmabufSurfaceClass(weak.clone())), "DmabufSurface", "dmabufsurface"),
                frame: RefCell::new(None), content_fit: Cell::new(DmabufContentFit::Contain), linear_filter: Cell::new(true),
                corner_radii: Cell::new(None), require_zero_copy: Cell::new(false),
                event_window: RefCell::new(None), runtime_error: RefCell::new(None),
                import_error: RefCell::new(None), shared_import_error,
                import_error_signal: crate::signal::Signal::new(),
            }
        }));
        let _ = (s.0.widget.set_has_window(false), s.0.widget.set_app_paintable(true), s.0.widget.set_can_focus(true));
        s.0.widget.style_class().set_accessible_role(crate::accessibility::AccessibleRole::DRAWING_AREA);
        let body = s.downgrade();
        let _ = s.0.widget.set_owned_body_capture(move || body.upgrade().map(crate::widget_object::OwnedWidget::new));
        s
    }
    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }
    pub fn downgrade(&self) -> WeakDmabufSurface { crate::handle::RcHandle::downgrade(self) }
    pub fn frame(&self) -> Option<DmabufFrame> { self.0.frame.borrow().clone() }
    pub fn clear(&self) { self.set_frame(None); }
    pub fn content_fit(&self) -> DmabufContentFit { self.0.content_fit.get() }
    pub fn linear_filter(&self) -> bool { self.0.linear_filter.get() }
    pub fn corner_radii(&self) -> Option<[f32; 4]> { self.0.corner_radii.get() }
    pub fn require_zero_copy(&self) -> bool { self.0.require_zero_copy.get() }
    pub fn take_runtime_error(&self) -> Option<ToolkitError> { self.0.runtime_error.borrow_mut().take() }

    fn host_window(&self) -> Option<crate::gdk_window::GdkWindow> {
        self.0.widget.get_window()
            .or_else(|| self.0.widget.get_parent_window().ok().flatten())
            .or_else(|| self.0.event_window.borrow().clone())
    }

    /// Reports the DMA-BUF zero-copy import capabilities of this widget's host window.
    pub fn dmabuf_capabilities(&self) -> DmabufCapabilities {
        self.host_window().map(|w| w.dmabuf_capabilities()).unwrap_or_else(DmabufCapabilities::cpu)
    }

    /// Synchronously validates and imports `frame` into this widget's host window GPU presenter
    /// (warming its DMA-BUF cache on success) and returns an actionable error on rejection.
    pub fn try_import(&self, frame: &DmabufFrame) -> Result<(), ToolkitError> {
        let Some(win) = self.host_window() else {
            let err = render_err(ErrorKind::Unavailable, "dmabuf GPU import unavailable: surface not realized");
            frame.record_import_result(Err(err.clone()));
            *self.0.import_error.borrow_mut() = Some(err.clone());
            return Err(err);
        };
        let res = win.try_import_dmabuf(frame);
        match &res {
            Ok(()) => { self.0.import_error.borrow_mut().take(); }
            Err(err) => { *self.0.import_error.borrow_mut() = Some(err.clone()); }
        }
        res
    }

    fn sync_shared_import_error(&self) {
        let pending = self.0.shared_import_error.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(err) = pending {
            *self.0.import_error.borrow_mut() = Some(err.clone());
            self.0.import_error_signal.emit(&err);
        }
    }

    /// Returns the most recent GPU/CPU DMA-BUF import error observed by this surface.
    pub fn last_import_error(&self) -> Option<ToolkitError> {
        self.sync_shared_import_error();
        self.0.import_error.borrow().clone()
            .or_else(|| self.0.frame.borrow().as_ref().and_then(DmabufFrame::last_import_error))
            .or_else(|| self.0.runtime_error.borrow().clone())
    }

    /// Takes and clears the most recent DMA-BUF import error observed by this surface.
    pub fn take_import_error(&self) -> Option<ToolkitError> {
        self.sync_shared_import_error();
        let err = self.0.import_error.borrow_mut().take()
            .or_else(|| self.0.runtime_error.borrow_mut().take())
            .or_else(|| self.0.frame.borrow().as_ref().and_then(DmabufFrame::last_import_error));
        if let Some(f) = self.0.frame.borrow().as_ref() { f.clear_import_status(); }
        err
    }

    /// Connects a callback invoked whenever a presented DMA-BUF fails import on the GPU (or CPU).
    pub fn connect_import_error(&self, cb: impl Fn(&ToolkitError) + 'static) -> HandlerId {
        self.0.import_error_signal.connect(cb)
    }

    /// Disconnects a previously registered [`Self::connect_import_error`] handler.
    pub fn disconnect_import_error(&self, id: HandlerId) -> bool {
        self.0.import_error_signal.disconnect(id)
    }

    /// Sets uniform anti-aliased rounded corner radius (in logical pixels) on the displayed DMA-BUF quad.
    pub fn set_corner_radius(&self, radius: f32) {
        self.set_corner_radii([radius; 4]);
    }

    /// Sets per-corner `[top_left, top_right, bottom_right, bottom_left]` rounded corner radii
    /// (in logical pixels) on the displayed DMA-BUF quad.
    pub fn set_corner_radii(&self, radii: [f32; 4]) {
        let clamped = radii.map(|r| if r.is_finite() && r > 0.0 { r } else { 0.0 });
        if !self.0.widget.is_destroyed() && self.0.corner_radii.replace(Some(clamped)) != Some(clamped) {
            let _ = self.0.widget.queue_draw();
        }
    }

    /// Clears explicit widget corner radii, reverting to frame radii or CSS `border-radius`.
    pub fn clear_corner_radii(&self) {
        if !self.0.widget.is_destroyed() && self.0.corner_radii.replace(None).is_some() {
            let _ = self.0.widget.queue_draw();
        }
    }

    /// When `true`, refuses silent linear `mmap` CPU fallback when zero-copy GPU import fails.
    pub fn set_require_zero_copy(&self, require: bool) {
        if !self.0.widget.is_destroyed() && self.0.require_zero_copy.replace(require) != require {
            let _ = self.0.widget.queue_draw();
        }
    }

    pub fn set_frame(&self, frame: Option<DmabufFrame>) {
        if !self.0.widget.is_destroyed() {
            self.0.import_error.borrow_mut().take();
            *self.0.frame.borrow_mut() = frame;
            let _ = self.0.widget.queue_draw();
        }
    }
    pub fn set_content_fit(&self, fit: DmabufContentFit) {
        if !self.0.widget.is_destroyed() && self.0.content_fit.replace(fit) != fit { let _ = self.0.widget.queue_draw(); }
    }
    pub fn set_linear_filter(&self, linear: bool) {
        if !self.0.widget.is_destroyed() && self.0.linear_filter.replace(linear) != linear { let _ = self.0.widget.queue_draw(); }
    }
    pub fn map_damage_to_widget(&self, frame: &DmabufFrame, damage: &[PixelRect]) -> Vec<PixelRect> {
        let (w, h) = (self.0.widget.allocated_width(), self.0.widget.allocated_height());
        if w <= 0 || h <= 0 || damage.is_empty() { return Vec::new(); }
        let Ok(local) = PixelRect::new(0, 0, w as u32, h as u32) else { return Vec::new() };
        let Some((dst, vis)) = compute_content_fit(self.content_fit(), frame.effective_crop(), local) else { return Vec::new() };
        damage.iter().filter_map(|&d| map_scanout_damage_rect(d, vis, dst, self.linear_filter())).collect()
    }
    pub fn present_damage(&self, frame: DmabufFrame, damage: &[PixelRect]) {
        if self.0.widget.is_destroyed() { return; }
        let nc = frame.effective_crop();
        let geom_changed = self.0.frame.borrow().as_ref().is_none_or(|p| { let oc = p.effective_crop(); (oc.width(), oc.height()) != (nc.width(), nc.height()) });
        *self.0.frame.borrow_mut() = Some(frame.clone());
        if damage.is_empty() { if geom_changed { let _ = self.0.widget.queue_draw(); } return; }
        if geom_changed || self.0.widget.allocated_width() <= 0 || self.0.widget.allocated_height() <= 0 { let _ = self.0.widget.queue_draw(); return; }
        let rects: Vec<GdkRectangle> = self.map_damage_to_widget(&frame, damage).into_iter()
            .map(|r| GdkRectangle { x: r.x() as i32, y: r.y() as i32, width: r.width() as i32, height: r.height() as i32 }).collect();
        if !rects.is_empty() { let _ = self.0.widget.queue_draw_region(&rects); }
    }
}

pub(crate) fn rasterize_dmabuf_cpu(
    frame: &DmabufFrame,
    dst: PixelRect,
    clip: PixelRect,
    radii: [f32; 4],
    linear: bool,
    opacity: f64,
    target: &mut CpuSurface,
) -> Result<(), ToolkitError> {
    #[cfg(target_os = "linux")] { mmap_fallback::rasterize_to_surface(frame, dst, clip, radii, linear, opacity, target) }
    #[cfg(not(target_os = "linux"))] { let _ = (frame, dst, clip, radii, linear, opacity, target); Err(render_err(ErrorKind::Unsupported, "dmabuf: linux required")) }
}

pub(crate) fn read_dmabuf_rgba_cropped(frame: &DmabufFrame) -> Result<(u32, u32, Vec<RgbaPixel>), ToolkitError> {
    #[cfg(target_os = "linux")] { mmap_fallback::read_cropped_pixels(frame) }
    #[cfg(not(target_os = "linux"))] { let _ = frame; Err(render_err(ErrorKind::Unsupported, "dmabuf: linux required")) }
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod mmap_fallback {
    use super::{DRM_FORMAT_MOD_INVALID, DRM_FORMAT_MOD_LINEAR, DmabufFrame, ErrorKind, PixelRect, ToolkitError, bytes_per_pixel, decode_drm_pixel, render_err};
    use crate::linux_poll::{PollFd, poll};
    use crate::surface::{CpuSurface, RgbaPixel};
    use std::ffi::{c_int, c_ulong, c_void};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::ptr;

    const DMA_BUF_SYNC_READ: u64 = 1;
    const DMA_BUF_SYNC_END: u64 = 1 << 2;
    const DMA_BUF_IOCTL_SYNC: c_ulong = 0x4008_6200;
    #[repr(C)] struct DmaBufSync { flags: u64 }
    unsafe extern "C" {
        fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, offset: i64) -> *mut c_void;
        fn munmap(addr: *mut c_void, len: usize) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
        fn lseek(fd: c_int, offset: i64, whence: c_int) -> i64;
    }

    pub(super) fn poll_readable(fd: &OwnedFd, timeout_ms: i32) -> Result<bool, ToolkitError> {
        let mut pfd = PollFd { fd: fd.as_raw_fd(), events: 1, revents: 0 };
        let rc = unsafe { poll(&mut pfd, 1, timeout_ms) };
        if rc >= 0 { return Ok(rc > 0); }
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::Interrupted { Ok(false) } else { Err(err.into()) }
    }

    struct MappedLinear { raw_fd: c_int, base: *mut c_void, map_len: usize, off: usize, len: usize }
    impl MappedLinear {
        fn open(f: &DmabufFrame) -> Result<Self, ToolkitError> {
            if f.planes().len() != 1 || (f.modifier() != DRM_FORMAT_MOD_LINEAR && f.modifier() != DRM_FORMAT_MOD_INVALID) {
                return Err(render_err(ErrorKind::Unsupported, "dmabuf: non-linear or multi-plane buffer requires GPU import"));
            }
            let bpp = bytes_per_pixel(f.fourcc()).ok_or_else(|| render_err(ErrorKind::Unsupported, "dmabuf: unsupported FourCC"))? as usize;
            let _ = f.wait_acquire_fence(50);
            let p = &f.planes()[0];
            let row = (f.width() as usize).checked_mul(bpp).ok_or_else(|| render_err(ErrorKind::Overflow, "dmabuf: row overflow"))?;
            let stride = p.stride as usize;
            if stride < row { return Err(render_err(ErrorKind::InvalidArgument, "dmabuf: stride smaller than row")); }
            let len = (f.height() as usize - 1).checked_mul(stride).and_then(|v| v.checked_add(row)).ok_or_else(|| render_err(ErrorKind::Overflow, "dmabuf: size overflow"))?;
            let total_end = (p.offset as usize).checked_add(len).ok_or_else(|| render_err(ErrorKind::Overflow, "dmabuf: offset overflow"))?;
            let raw_fd = p.fd.as_raw_fd();
            let end_pos = unsafe { lseek(raw_fd, 0, 2) };
            if end_pos >= 0 && (end_pos as usize) < total_end { return Err(render_err(ErrorKind::InvalidGeometry, "dmabuf: backing fd shorter than stride * height")); }
            let (page, off) = ((p.offset as usize) & !4095usize, (p.offset as usize) & 4095usize);
            let map_len = off.checked_add(len).ok_or_else(|| render_err(ErrorKind::Overflow, "dmabuf: map overflow"))?;
            let _ = unsafe { ioctl(raw_fd, DMA_BUF_IOCTL_SYNC, &DmaBufSync { flags: DMA_BUF_SYNC_READ }) };
            let base = unsafe { mmap(ptr::null_mut(), map_len, 1, 1, raw_fd, page as i64) };
            if base == (!0usize as *mut c_void) || base.is_null() {
                let _ = unsafe { ioctl(raw_fd, DMA_BUF_IOCTL_SYNC, &DmaBufSync { flags: DMA_BUF_SYNC_END | DMA_BUF_SYNC_READ }) };
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(Self { raw_fd, base, map_len, off, len })
        }
        fn bytes(&self) -> &[u8] { unsafe { std::slice::from_raw_parts(self.base.cast::<u8>().add(self.off), self.len) } }
    }
    impl Drop for MappedLinear {
        fn drop(&mut self) {
            unsafe {
                let _ = munmap(self.base, self.map_len);
                let _ = ioctl(self.raw_fd, DMA_BUF_IOCTL_SYNC, &DmaBufSync { flags: DMA_BUF_SYNC_END | DMA_BUF_SYNC_READ });
            }
        }
    }

    #[inline]
    fn sample(b: &[u8], stride: usize, fourcc: u32, fh: u32, y_inv: bool, x: u32, y: u32) -> RgbaPixel {
        let by = if y_inv { fh - 1 - y } else { y } as usize * stride + x as usize * 4;
        decode_drm_pixel(fourcc, [b[by], b[by + 1], b[by + 2], b[by + 3]]).unwrap_or(RgbaPixel::TRANSPARENT)
    }

    #[inline]
    fn sample_bilinear(b: &[u8], stride: usize, fourcc: u32, fw: u32, fh: u32, y_inv: bool, fx: f32, fy: f32) -> RgbaPixel {
        let (cx, cy) = ((fx - 0.5).clamp(0.0, (fw - 1) as f32), (fy - 0.5).clamp(0.0, (fh - 1) as f32));
        let (x0, y0) = (cx.floor() as u32, cy.floor() as u32);
        let (x1, y1, tx, ty) = ((x0 + 1).min(fw - 1), (y0 + 1).min(fh - 1), cx - x0 as f32, cy - y0 as f32);
        let (p00, p10, p01, p11) = (sample(b, stride, fourcc, fh, y_inv, x0, y0), sample(b, stride, fourcc, fh, y_inv, x1, y0), sample(b, stride, fourcc, fh, y_inv, x0, y1), sample(b, stride, fourcc, fh, y_inv, x1, y1));
        let mix = |a: u8, c: u8, d: u8, e: u8| ((f32::from(a) * (1.0 - tx) + f32::from(c) * tx) * (1.0 - ty) + (f32::from(d) * (1.0 - tx) + f32::from(e) * tx) * ty).round().clamp(0.0, 255.0) as u8;
        RgbaPixel::new(mix(p00.red, p10.red, p01.red, p11.red), mix(p00.green, p10.green, p01.green, p11.green), mix(p00.blue, p10.blue, p01.blue, p11.blue), mix(p00.alpha, p10.alpha, p01.alpha, p11.alpha))
    }

    pub(super) fn can_map_linear(f: &DmabufFrame) -> Result<(), ToolkitError> {
        MappedLinear::open(f).map(|_| ())
    }

    pub(super) fn read_cropped_pixels(f: &DmabufFrame) -> Result<(u32, u32, Vec<RgbaPixel>), ToolkitError> {
        let map = MappedLinear::open(f)?;
        let (b, stride, crop) = (map.bytes(), f.planes()[0].stride as usize, f.effective_crop());
        let mut out = Vec::with_capacity(crop.width() as usize * crop.height() as usize);
        for r in 0..crop.height() { for c in 0..crop.width() { out.push(sample(b, stride, f.fourcc(), f.height(), f.y_inverted(), crop.x() as u32 + c, crop.y() as u32 + r)); } }
        Ok((crop.width(), crop.height(), out))
    }

    #[inline]
    fn rounded_corner_coverage(dx: i64, dy: i64, dst: PixelRect, radii: [f32; 4]) -> f32 {
        let (half_w, half_h) = (dst.width() as f32 * 0.5, dst.height() as f32 * 0.5);
        let px = dx as f32 + 0.5 - (dst.x() as f32 + half_w);
        let py = dy as f32 + 0.5 - (dst.y() as f32 + half_h);
        let r = if px < 0.0 {
            if py < 0.0 { radii[0] } else { radii[3] }
        } else if py < 0.0 {
            radii[1]
        } else {
            radii[2]
        };
        if r <= 0.0 { return 1.0; }
        let qx = px.abs() - (half_w - r);
        let qy = py.abs() - (half_h - r);
        let d_out = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
        (0.5 - d_out).clamp(0.0, 1.0)
    }

    pub(super) fn rasterize_to_surface(
        f: &DmabufFrame,
        dst: PixelRect,
        clip: PixelRect,
        radii: [f32; 4],
        linear: bool,
        opacity: f64,
        target: &mut CpuSurface,
    ) -> Result<(), ToolkitError> {
        let Some(vis) = dst.intersection(clip).and_then(|r| r.intersection(target.dimensions().bounds())) else { return Ok(()) };
        if vis.is_empty() || opacity <= 0.0 { return Ok(()); }
        let map = MappedLinear::open(f)?;
        let (b, stride, crop) = (map.bytes(), f.planes()[0].stride as usize, f.effective_crop());
        let clamped_radii = super::clamp_corner_radii(radii, dst.width(), dst.height());
        let has_radii = clamped_radii.iter().any(|&r| r > 0.0);
        let ((fw, fh), (cw, ch), (dw, dh), fourcc, y_inv, exact, a_scale) = ((f.width(), f.height()), (crop.width(), crop.height()), (dst.width(), dst.height()), f.fourcc(), f.y_inverted(), crop.width() == dst.width() && crop.height() == dst.height(), opacity.clamp(0.0, 1.0));
        for dy in vis.y()..vis.bottom() {
            let ry = (dy - dst.y()) as u32;
            for dx in vis.x()..vis.right() {
                let cov = if has_radii {
                    let c = rounded_corner_coverage(dx, dy, dst, clamped_radii);
                    if c <= 0.0 { continue; }
                    c
                } else { 1.0 };
                let rx = (dx - dst.x()) as u32;
                let mut px = if exact { sample(b, stride, fourcc, fh, y_inv, crop.x() as u32 + rx, crop.y() as u32 + ry) }
                    else if linear { sample_bilinear(b, stride, fourcc, fw, fh, y_inv, crop.x() as f32 + (rx as f32 + 0.5) * cw as f32 / dw as f32, crop.y() as f32 + (ry as f32 + 0.5) * ch as f32 / dh as f32) }
                    else { sample(b, stride, fourcc, fh, y_inv, (crop.x() as u32 + ((u64::from(rx) * u64::from(cw)) / u64::from(dw)) as u32).min(fw - 1), (crop.y() as u32 + ((u64::from(ry) * u64::from(ch)) / u64::from(dh)) as u32).min(fh - 1)) };
                let eff_a = a_scale * f64::from(cov);
                if eff_a < 1.0 { px.alpha = (f64::from(px.alpha) * eff_a).round() as u8; }
                let (ux, uy) = (dx as u32, dy as u32);
                if px.alpha == 255 { let _ = target.set_pixel(ux, uy, px); }
                else if px.alpha > 0 && let Some(bg) = target.pixel(ux, uy) { let _ = target.set_pixel(ux, uy, px.source_over(bg)); }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::geometry::PixelDimensions;
    #[cfg(unix)]
    use crate::gpu::{GpuDrawList, GpuDrawOp};
    #[cfg(unix)]
    use crate::widget::WidgetDrawContext;
    #[cfg(unix)]
    use crate::window::OffscreenWindow;
    #[cfg(unix)]
    use crate::window_group::WindowEnvironment;
    #[cfg(unix)]
    use std::io::{Seek, SeekFrom, Write};
    #[cfg(unix)]
    use std::os::fd::AsFd;
    #[cfg(unix)]
    use std::sync::atomic::AtomicU32;

    #[cfg(unix)]
    fn make_linear_file(w: u32, h: u32, stride: u32, bytes: &[u8]) -> std::fs::File {
        static SEQ: AtomicU32 = AtomicU32::new(1);
        let path = std::env::temp_dir().join(format!("hextk-dmabuf-{}-{}.raw", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
        let mut f = std::fs::OpenOptions::new().create(true).truncate(true).read(true).write(true).open(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(bytes.len() >= (h as usize - 1) * stride as usize + w as usize * 4);
        f.write_all(bytes).unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        f
    }

    #[test]
    fn fourcc_alpha_and_pixel_decoding_cover_all_rgb32_formats() {
        for f in [DRM_FORMAT_ARGB8888, DRM_FORMAT_ABGR8888, DRM_FORMAT_RGBA8888, DRM_FORMAT_BGRA8888] { assert!(has_alpha(f)); }
        for f in [DRM_FORMAT_XRGB8888, DRM_FORMAT_XBGR8888, DRM_FORMAT_RGBX8888, DRM_FORMAT_BGRX8888] { assert!(!has_alpha(f)); }
        assert_eq!(fourcc_without_alpha(DRM_FORMAT_ARGB8888), DRM_FORMAT_XRGB8888);
        assert_eq!(decode_drm_pixel(DRM_FORMAT_ARGB8888, 0x8011_2233u32.to_le_bytes()), Some(RgbaPixel::new(0x11, 0x22, 0x33, 0x80)));
        assert_eq!(decode_drm_pixel(DRM_FORMAT_XRGB8888, 0x0011_2233u32.to_le_bytes()), Some(RgbaPixel::new(0x11, 0x22, 0x33, 0xFF)));
        assert_eq!(decode_drm_pixel(DRM_FORMAT_ABGR8888, 0x4033_2211u32.to_le_bytes()), Some(RgbaPixel::new(0x11, 0x22, 0x33, 0x40)));
        assert_eq!(decode_drm_pixel(DRM_FORMAT_XBGR8888, 0x0033_2211u32.to_le_bytes()), Some(RgbaPixel::new(0x11, 0x22, 0x33, 0xFF)));
    }

    #[cfg(unix)]
    #[test]
    fn dmabuf_frame_validates_dimensions_planes_and_preserves_stable_buffer_id() {
        let f = make_linear_file(4, 4, 16, &[0u8; 64]);
        let p = DmabufPlane::from_borrowed_fd(f.as_fd(), 0, 16).unwrap();
        assert!(DmabufFrame::new_single_plane(0, 4, DRM_FORMAT_XRGB8888, 0, p.clone()).is_err());
        assert!(DmabufFrame::new_single_plane(4, 0, DRM_FORMAT_XRGB8888, 0, p.clone()).is_err());
        assert!(DmabufFrame::new(4, 4, DRM_FORMAT_XRGB8888, 0, Vec::<DmabufPlane>::new()).is_err());
        assert!(DmabufFrame::new(4, 4, DRM_FORMAT_XRGB8888, 0, vec![p.clone(); 5]).is_err());
        assert!(DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0, DmabufPlane::from_borrowed_fd(f.as_fd(), 0, 0).unwrap()).is_err());
        let f1 = DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0, p.clone()).unwrap().with_buffer_id(777).with_generation(1);
        let f2 = DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0, p).unwrap().with_buffer_id(f1.buffer_id()).with_generation(2);
        assert_eq!((f1.buffer_id(), f2.buffer_id()), (777, 777));
        assert_ne!(f1.generation(), f2.generation());
    }

    #[test]
    fn content_fit_computes_contain_cover_fill_and_one_to_one() {
        let (src, dst) = (PixelRect::new(0, 0, 1920, 1080).unwrap(), PixelRect::new(10, 20, 1920, 1200).unwrap());
        assert_eq!(compute_content_fit(DmabufContentFit::Contain, src, dst), Some((PixelRect::new(10, 80, 1920, 1080).unwrap(), src)));
        assert_eq!(compute_content_fit(DmabufContentFit::Fill, src, dst), Some((dst, src)));
        assert_eq!(compute_content_fit(DmabufContentFit::Cover, src, dst), Some((dst, PixelRect::new(96, 0, 1728, 1080).unwrap())));
        let small = PixelRect::new(0, 0, 800, 600).unwrap();
        assert_eq!(compute_content_fit(DmabufContentFit::OneToOne, small, dst), Some((PixelRect::new(570, 320, 800, 600).unwrap(), small)));
    }

    #[cfg(unix)]
    #[test]
    fn dmabuf_surface_maps_partial_damage_and_records_gpu_dmabuf_quad() {
        let (win, surface, dims) = (OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap(), DmabufSurface::new(), PixelDimensions::new(400, 300).unwrap());
        surface.set_linear_filter(false);
        let child = crate::widget_object::OwnedWidget::new(surface.clone());
        child.show_all().unwrap();
        win.add_child(&child).unwrap();
        win.render_at_size(dims).unwrap();
        let file = make_linear_file(200, 100, 800, &[0u8; 80_000]);
        let frame = DmabufFrame::new_single_plane(200, 100, DRM_FORMAT_XRGB8888, 0, DmabufPlane::from_borrowed_fd(file.as_fd(), 0, 800).unwrap()).unwrap().with_buffer_id(42);
        surface.set_frame(Some(frame.clone()));
        assert_eq!(surface.map_damage_to_widget(&frame, &[PixelRect::new(10, 20, 15, 10).unwrap()]), vec![PixelRect::new(20, 90, 30, 20).unwrap()]);
        let (target, list) = (Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap())), Rc::new(RefCell::new(GpuDrawList::new(400, 300, dims.bounds()))));
        win.widget().draw_checked(&WidgetDrawContext::new(target, dims.bounds()).with_direct_surface(true).with_gpu_list(list.clone())).unwrap();
        assert!(!list.borrow().ops.iter().any(|op| matches!(op, GpuDrawOp::ImageQuad { .. })));
        let dmabufs: Vec<_> = list.borrow().ops.iter().filter_map(|op| match op { GpuDrawOp::DmabufQuad { rect, frame, .. } => Some((*rect, frame.buffer_id())), _ => None }).collect();
        assert_eq!(dmabufs, vec![(PixelRect::new(0, 50, 400, 200).unwrap(), 42)]);
    }

    #[cfg(unix)]
    #[test]
    fn dmabuf_surface_linear_cpu_fallback_renders_xrgb_and_y_inverted_frames() {
        let mut raw = vec![0u8; 32];
        for (off, px) in [(0, 0x00FF_0000u32), (4, 0x0000_FF00), (16, 0x0000_00FF), (20, 0x00FF_FFFF)] { raw[off..off + 4].copy_from_slice(&px.to_le_bytes()); }
        let file = make_linear_file(2, 2, 16, &raw);
        let plane = DmabufPlane::from_borrowed_fd(file.as_fd(), 0, 16).unwrap();
        let (win, surface, dims) = (OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap(), DmabufSurface::new(), PixelDimensions::new(2, 2).unwrap());
        surface.set_content_fit(DmabufContentFit::Fill);
        surface.set_linear_filter(false);
        surface.set_frame(Some(DmabufFrame::new_single_plane(2, 2, DRM_FORMAT_XRGB8888, 0, plane.clone()).unwrap()));
        let child = crate::widget_object::OwnedWidget::new(surface.clone());
        child.show_all().unwrap();
        win.add_child(&child).unwrap();
        win.render_at_size(dims).unwrap();
        let out = win.get_pixbuf().unwrap().unwrap();
        for ((x, y), exp) in [((0, 0), (255, 0, 0)), ((1, 0), (0, 255, 0)), ((0, 1), (0, 0, 255)), ((1, 1), (255, 255, 255))] {
            assert_eq!(out.surface().pixel(x, y), Some(RgbaPixel::new(exp.0, exp.1, exp.2, 255)));
        }
        surface.set_frame(Some(DmabufFrame::new_single_plane(2, 2, DRM_FORMAT_XRGB8888, 0, plane.clone()).unwrap().with_y_inverted(true)));
        win.render_at_size(dims).unwrap();
        let inv = win.get_pixbuf().unwrap().unwrap();
        assert_eq!((inv.surface().pixel(0, 0), inv.surface().pixel(0, 1)), (Some(RgbaPixel::new(0, 0, 255, 255)), Some(RgbaPixel::new(255, 0, 0, 255))));

        let (img, win2) = (crate::Image::new(), OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap());
        img.set_from_dmabuf(Some(DmabufFrame::new_single_plane(2, 2, DRM_FORMAT_XRGB8888, 0, plane).unwrap().with_buffer_id(99))).unwrap();
        let ic = crate::widget_object::OwnedWidget::new(img);
        ic.show_all().unwrap();
        win2.add_child(&ic).unwrap();
        win2.render_at_size(dims).unwrap();
        let (target, list) = (Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap())), Rc::new(RefCell::new(GpuDrawList::new(2, 2, dims.bounds()))));
        win2.widget().draw_checked(&WidgetDrawContext::new(target, dims.bounds()).with_direct_surface(true).with_gpu_list(list.clone())).unwrap();
        assert!(list.borrow().ops.iter().any(|op| matches!(op, GpuDrawOp::DmabufQuad { frame, .. } if frame.buffer_id() == 99)));
    }

    #[cfg(unix)]
    #[test]
    fn dmabuf_rounded_corners_clip_cpu_pixels_scale_gpu_radii_and_inherit_css_border_radius() {
        let raw = vec![0xFFu8; 32 * 32 * 4];
        let file = make_linear_file(32, 32, 128, &raw);
        let plane = DmabufPlane::from_borrowed_fd(file.as_fd(), 0, 128).unwrap();
        let frame = DmabufFrame::new_single_plane(32, 32, DRM_FORMAT_XRGB8888, 0, plane).unwrap().with_buffer_id(101);
        let (win, surface, dims) = (OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap(), DmabufSurface::new(), PixelDimensions::new(32, 32).unwrap());
        surface.set_content_fit(DmabufContentFit::Fill);
        surface.set_corner_radius(10.0);
        surface.set_frame(Some(frame.clone()));
        let child = crate::widget_object::OwnedWidget::new(surface.clone());
        child.show_all().unwrap();
        win.add_child(&child).unwrap();
        win.render_at_size(dims).unwrap();
        let out = win.get_pixbuf().unwrap().unwrap();
        // Extreme corners outside radius 10 must remain untouched (transparent), while center is opaque white.
        assert_eq!(out.surface().pixel(0, 0), Some(RgbaPixel::TRANSPARENT));
        assert_eq!(out.surface().pixel(31, 0), Some(RgbaPixel::TRANSPARENT));
        assert_eq!(out.surface().pixel(0, 31), Some(RgbaPixel::TRANSPARENT));
        assert_eq!(out.surface().pixel(31, 31), Some(RgbaPixel::TRANSPARENT));
        assert_eq!(out.surface().pixel(16, 16), Some(RgbaPixel::new(255, 255, 255, 255)));

        // GPU draw list at 2x scale records physically scaled corner radii [20, 20, 20, 20].
        let phys = PixelDimensions::new(64, 64).unwrap();
        let (target, list) = (Rc::new(RefCell::new(CpuSurface::new(phys, RgbaPixel::TRANSPARENT).unwrap())), Rc::new(RefCell::new(GpuDrawList::new(64, 64, phys.bounds()))));
        let scale = crate::scaling::ScaleFactor::new(2, 1).unwrap();
        win.widget().draw_checked(&WidgetDrawContext::new(target, dims.bounds()).with_scale(scale).unwrap().with_direct_surface(true).with_gpu_list(list.clone())).unwrap();
        let radii: Vec<_> = list.borrow().ops.iter().filter_map(|op| match op { GpuDrawOp::DmabufQuad { radii, .. } => Some(*radii), _ => None }).collect();
        assert_eq!(radii, vec![[20.0, 20.0, 20.0, 20.0]]);

        // Clearing explicit corner radii falls back to CSS `border-radius`.
        surface.clear_corner_radii();
        let provider = crate::css::CssProvider::new();
        provider.load_from_data("dmabufsurface { border-radius: 6px; }", 600).unwrap();
        surface.widget().get_style_context().unwrap().add_provider(provider.stylesheet());
        list.borrow_mut().ops.clear();
        let target1x = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
        win.widget().draw_checked(&WidgetDrawContext::new(target1x, dims.bounds()).with_direct_surface(true).with_gpu_list(list.clone())).unwrap();
        let css_radii: Vec<_> = list.borrow().ops.iter().filter_map(|op| match op { GpuDrawOp::DmabufQuad { radii, .. } => Some(*radii), _ => None }).collect();
        assert_eq!(css_radii, vec![[6.0, 6.0, 6.0, 6.0]]);
    }

    #[cfg(unix)]
    #[test]
    fn dmabuf_import_failure_reports_errors_via_try_import_frame_status_and_signal() {
        let file = make_linear_file(4, 4, 16, &[0u8; 64]);
        let plane = DmabufPlane::from_borrowed_fd(file.as_fd(), 0, 16).unwrap();
        let tiled_frame = DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0x0100_0000_0000_0001, plane.clone()).unwrap();
        assert!(tiled_frame.can_mmap_cpu().is_err());

        let (win, surface, dims) = (OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap(), DmabufSurface::new(), PixelDimensions::new(16, 16).unwrap());
        let seen = Rc::new(RefCell::new(Vec::<String>::new()));
        let seen_cb = seen.clone();
        let handler = surface.connect_import_error(move |err| seen_cb.borrow_mut().push(err.to_string()));
        // Unrealized surface fails synchronous try_import cleanly with an actionable error.
        assert!(surface.try_import(&tiled_frame).is_err());
        assert_eq!(tiled_frame.import_succeeded(), Some(false));
        assert!(surface.last_import_error().is_some());
        assert!(surface.take_import_error().is_some());

        // Presenting a tiled buffer (or a linear buffer with require_zero_copy) on CPU reports the error once via signal & frame status.
        let linear_zc = DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0, plane).unwrap().with_require_zero_copy(true);
        assert!(linear_zc.can_mmap_cpu().is_ok());
        surface.set_frame(Some(linear_zc.clone()));
        let child = crate::widget_object::OwnedWidget::new(surface.clone());
        child.show_all().unwrap();
        win.add_child(&child).unwrap();
        win.render_at_size(dims).unwrap();
        assert_eq!(linear_zc.import_succeeded(), Some(false));
        assert!(linear_zc.last_import_error().is_some());
        assert_eq!(seen.borrow().len(), 1);
        // Re-rendering the same failing frame must not spam duplicate callbacks.
        win.render_at_size(dims).unwrap();
        assert_eq!(seen.borrow().len(), 1);
        assert!(surface.disconnect_import_error(handler));
    }
}

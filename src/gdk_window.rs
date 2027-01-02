//! Module: hex_toolkit.gdk_window
//! Purpose: Route owned native windows through safe asynchronous X11/Wayland core operations.

use crate::color::GdkRgba;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::{GdkCursor, GdkNativeScreen};
use crate::gdk_device::{GdkDevice, GdkDeviceType, GdkInputSource, WeakGdkDevice};
use crate::gdk_event::{GdkEventMask, GdkEventType};
use crate::geometry::{PixelDimensions, PixelRect};
use crate::scaling::ScaleFactor;
use crate::signal::{HandlerId, Signal};
use crate::surface::{CpuSurface, RgbaPixel};
use crate::x11::{
    X11CoordinateObservation, X11CoreWindowOperation, X11CoreWindowResult, X11DesktopOperation,
    X11DesktopResult, X11Event, X11EventKind, X11EventMask, X11FocusDestination, X11FocusRevert,
    X11FocusTime, X11GeometryObservation, X11NativeDesktopOperation, X11NativeDesktopResult,
    X11PeerWindow, X11Request, X11ShapeKind, X11StackMode, X11TreeObservation, X11Window,
    X11WindowAttributes, X11WindowControl, X11WindowGeometry, X11WindowHintOperation,
    X11WindowMapState, X11WindowTitle, X11WmStateHint,
};
use crate::x11_worker::{X11Operation, X11OperationResult, X11Worker};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

const GDK_NATIVE_DEFAULT_BELL_PERCENT: i8 = 0;
const X11_MOTION_HINT_DETAIL: u8 = 1;
const X11_CONTEXT_MENU_MODIFIERS: u32 = 0;
pub(crate) const GDK_WINDOW_STATE_WITHDRAWN: u32 = 1 << 0;
pub const GDK_WINDOW_STATE_MAXIMIZED: u32 = 1 << 2;

pub type GdkWindowError = crate::error::ToolkitError;

#[inline] fn werr(kind: ErrorKind, msg: &'static str) -> GdkWindowError { ToolkitError::new(ErrorDomain::Window, kind, msg) }
#[inline] fn wmsg(kind: ErrorKind, msg: String) -> GdkWindowError { ToolkitError::message(ErrorDomain::Window, kind, msg) }
#[inline] fn wrong_reply() -> GdkWindowError { werr(ErrorKind::InvalidArgument, "gdk window: wrong reply") }
#[inline] fn coord_range() -> GdkWindowError { werr(ErrorKind::InvalidGeometry, "gdk window: coordinate range") }
#[inline] fn wrong_display() -> GdkWindowError { werr(ErrorKind::InvalidArgument, "gdk window: wrong display") }
#[inline] fn destroyed_err() -> GdkWindowError { werr(ErrorKind::Destroyed, "gdk window: destroyed") }
#[inline] fn worker_err<E: std::fmt::Debug>(e: E) -> GdkWindowError { wmsg(ErrorKind::InvalidArgument, format!("gdk window: worker: {:?}", e)) }
#[inline] fn display_err<E: std::fmt::Debug>(e: E) -> GdkWindowError { wmsg(ErrorKind::InvalidArgument, format!("gdk window: display: {:?}", e)) }
#[inline] fn native_err<E: std::fmt::Debug>(e: E) -> GdkWindowError { wmsg(ErrorKind::Native, format!("gdk window: native desktop: {:?}", Box::new(e))) }
#[inline] fn dev_err<E: std::fmt::Debug>(e: E) -> GdkWindowError { wmsg(ErrorKind::InvalidArgument, format!("gdk window: device: {:?}", e)) }
#[inline] fn clock_err<E: std::fmt::Debug>(e: E) -> GdkWindowError { wmsg(ErrorKind::InvalidArgument, format!("gdk window: frame clock: {:?}", e)) }
#[inline] fn scale_mismatch(expected: ScaleFactor, actual: ScaleFactor) -> GdkWindowError {
    wmsg(ErrorKind::InvalidGeometry, format!("gdk window: coordinate scale mismatch (expected={:?}, actual={:?})", expected, actual))
}
#[inline] fn wrong_type() -> GdkWindowError { werr(ErrorKind::Native, "gdk window: wrong window type") }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GdkWindowGeometry {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub native: X11GeometryObservation,
}

impl GdkWindowGeometry {
    fn from_native(native: X11GeometryObservation, scale: ScaleFactor) -> Self {
        let border = i64::from(native.border_width);
        Self {
            x: scale.physical_to_logical(i64::from(native.geometry.x) + border),
            y: scale.physical_to_logical(i64::from(native.geometry.y) + border),
            width: scale.physical_to_logical(i64::from(native.geometry.width)),
            height: scale.physical_to_logical(i64::from(native.geometry.height)),
            native,
        }
    }

    fn native_bounds(&self) -> Result<PixelRect, GdkWindowError> { native_bounds(&self.native) }
}

fn native_bounds(native: &X11GeometryObservation) -> Result<PixelRect, GdkWindowError> {
    let size = native.geometry;
    PixelRect::new(0, 0, u32::from(size.width), u32::from(size.height)).map_err(|_| coord_range())
}

impl GdkWindow {
    /// Returns structured diagnostics describing this window's requested vs. active renderer.
    pub fn renderer_diagnostics(&self) -> crate::gpu::RendererDiagnostics {
        let requested = self.gpu_preference();
        match self.0.raster.gpu.borrow().as_ref() {
            Some(GpuWindowSlot::Active(presenter)) => {
                let info = presenter.device_info();
                crate::gpu::RendererDiagnostics {
                    requested,
                    active: info.backend,
                    hardware_accelerated: info.is_hardware(),
                    device_name: Some(info.name.clone()),
                    fallback_reason: None,
                }
            }
            _ => {
                let fallback_reason = if requested == crate::gpu::GpuPreference::Cpu {
                    None
                } else {
                    self.0.raster.gpu_fallback_reason.borrow().clone()
                        .or_else(|| Some("renderer not initialized yet".to_owned()))
                };
                crate::gpu::RendererDiagnostics {
                    requested,
                    active: crate::gpu::GpuBackendKind::Cpu,
                    hardware_accelerated: false,
                    device_name: None,
                    fallback_reason,
                }
            }
        }
    }

    fn dmabuf_gpu_host(&self) -> GdkWindow {
        if let Some((toplevel, _)) = self.wayland_frame_tree() {
            return toplevel;
        }
        self.logical_toplevel().unwrap_or_else(|_| self.clone())
    }

    fn ensure_dmabuf_gpu_host(&self) -> GdkWindow {
        let host = self.dmabuf_gpu_host();
        if host.0.raster.gpu.borrow().is_none() {
            let (w, h) = host.cached_physical_bounds()
                .map(|(_, _, w, h)| ((w as u32).max(64), (h as u32).max(64)))
                .unwrap_or((64, 64));
            let alpha = host.0.raster.whole.get().unwrap_or(false);
            let _ = host.ensure_gpu_presenter(w, h, alpha);
        }
        host
    }

    /// Reports the DMA-BUF zero-copy import capabilities of this window's active GPU presenter.
    pub fn dmabuf_capabilities(&self) -> crate::dmabuf::DmabufCapabilities {
        let host = self.ensure_dmabuf_gpu_host();
        let slot = host.0.raster.gpu.borrow();
        match slot.as_ref() {
            Some(GpuWindowSlot::Active(presenter)) => presenter.dmabuf_capabilities(),
            _ => crate::dmabuf::DmabufCapabilities::cpu(),
        }
    }

    /// Synchronously validates and imports `frame` into this window's active GPU presenter.
    pub fn try_import_dmabuf(&self, frame: &crate::dmabuf::DmabufFrame) -> Result<(), ToolkitError> {
        let host = self.ensure_dmabuf_gpu_host();
        let mut slot = host.0.raster.gpu.borrow_mut();
        let res = match slot.as_mut() {
            Some(GpuWindowSlot::Active(presenter)) => presenter.try_import_dmabuf(frame).map_err(|err| {
                ToolkitError::message(ErrorDomain::Render, ErrorKind::Unsupported, format!("dmabuf GPU import failed: {err}"))
            }),
            _ => {
                let reason = host.0.raster.gpu_fallback_reason.borrow().clone()
                    .unwrap_or_else(|| "window is using CPU rendering".to_owned());
                Err(ToolkitError::message(ErrorDomain::Render, ErrorKind::Unsupported, format!("dmabuf GPU import unavailable: {reason}")))
            }
        };
        frame.record_import_result(res.clone());
        res
    }

    fn complete_core_grab(
        &self,
        change: Option<&crate::gdk_desktop::GdkGrabChange>,
        observation: crate::x11::X11CoreGrabObservation,
        owner_events: bool,
        time: X11FocusTime,
    ) {
        let Some(change) = change else { return };
        if self.is_destroyed() {
            change.release(None);
        } else if observation.status == crate::x11::X11CoreGrabStatus::Success {
            change.grab(u64::from(self.native_window().id()), owner_events, time.value(), Some(observation.request), Some(self.downgrade()));
        } else {
            change.refused();
        }
    }

    fn cursor_image(&self, cursor: Option<&GdkCursor>) -> Result<Option<crate::x11::X11CursorImage>, GdkWindowError> {
        let Some(cursor) = cursor else { return Ok(None) };
        if cursor.get_display() != &self.get_display() {
            return Err(wrong_display());
        }
        cursor.native_first_frame_at_scale(self.get_scale_factor()).map(Some)
    }

    pub async fn keyboard_grab(&self, owner_events: bool, time: X11FocusTime) -> Result<crate::x11::X11CoreGrabObservation, GdkWindowError> {
        self.live()?;
        let change = self.core_grab_change(false)?;
        let op = X11NativeDesktopOperation::KeyboardGrab { window: self.native_window(), owner_events, time };
        match self.shape_operation(op).await? {
            X11NativeDesktopResult::Grab(obs) => { self.complete_core_grab(change.as_ref(), obs, owner_events, time); Ok(obs) }
            _ => Err(wrong_reply()),
        }
    }

    pub async fn pointer_grab(
        &self,
        owner_events: bool,
        events: u16,
        confine_to: Option<&GdkWindow>,
        cursor: Option<&GdkCursor>,
        time: X11FocusTime,
    ) -> Result<crate::x11::X11CoreGrabObservation, GdkWindowError> {
        self.live()?;
        if let Some(confine) = confine_to {
            if confine.get_display() != self.get_display() { return Err(wrong_display()); }
            confine.live()?;
        }
        let window = self.native_window();
        let operation = match (self.cursor_image(cursor)?, confine_to) {
            (Some(image), Some(confine)) => X11Operation::GrabPointerWithCursorConfined { window, owner_events, events, confine_to: confine.native_window(), time, image },
            (Some(image), None) => X11Operation::GrabPointerWithCursor { window, owner_events, events, time, image },
            (None, _) => X11Operation::Desktop(X11DesktopOperation::Native(X11NativeDesktopOperation::PointerGrab {
                window, owner_events, events, confine_to: confine_to.map(GdkWindow::native_window), time,
            })),
        };
        let change = self.core_grab_change(true)?;
        let obs = match self.0.display.submit(operation).await {
            Ok(X11OperationResult::PointerCursorGrab(o))
            | Ok(X11OperationResult::Desktop(X11DesktopResult::Native(X11NativeDesktopResult::Grab(o)))) => Some(o),
            Ok(_) => None,
            Err(error) => { if let Some(c) = change.as_ref() { c.refused(); } return Err(error); }
        };
        match obs.filter(|grab| grab.pointer && grab.window == window) {
            Some(obs) => { self.complete_core_grab(change.as_ref(), obs, owner_events, time); Ok(obs) }
            None => { if let Some(c) = change.as_ref() { c.refused(); } Err(wrong_reply()) }
        }
    }

    pub async fn sync_rendering(&self) -> Result<(), GdkWindowError> {
        match self.core(X11CoreWindowOperation::SyncRendering).await? {
            X11CoreWindowResult::Done => Ok(()),
            _ => Err(wrong_reply()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GdkWindowPoint {
    pub native_x: i16,
    pub native_y: i16,
    pub x: f64,
    pub y: f64,
    pub child: Option<X11PeerWindow>,
    pub same_screen: bool,
    pub request: X11Request,
}

#[derive(Clone, Debug)]
pub struct GdkWindowPointer {
    pub x: f64,
    pub y: f64,
    pub root_x: f64,
    pub root_y: f64,
    pub device: crate::gdk_device::GdkDeviceWindowPointer,
}

#[derive(Clone)]
pub struct GdkWindowDevicePosition {
    pub device: GdkDevice,
    pub pointer: crate::gdk_device::GdkDeviceWindowPointer,
    pub window: Option<GdkWindow>,
}

#[derive(Clone)]
pub struct GdkWindowDevicePositionInteger {
    pub observation: GdkWindowDevicePosition,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone)]
pub struct GdkWindowFilterEvent {
    pub event: X11Event,
    pub user_data: Option<Rc<dyn Any>>,
}

#[derive(Clone)]
pub enum GdkWindowFilterResult {
    Continue,
    Remove,
    Translate(X11Event),
}

#[doc(hidden)]
pub struct GdkWindowDisplayInner {
    worker: X11Worker,
    core_pointer: Option<GdkDevice>,
    core_keyboard: Option<GdkDevice>,
    native_display: Option<crate::gdk_desktop::WeakGdkNativeDisplay>,
    display: crate::gdk_desktop::GdkDisplay,
    windows: RefCell<BTreeMap<u32, Weak<GdkWindowInner>>>,
    registration: RefCell<Vec<Weak<GdkWindowInner>>>,
    owned: RefCell<Vec<GdkWindow>>,
    move_resize: RefCell<Option<GdkMoveResizeEmulation>>,
    touches: RefCell<Vec<(WeakGdkDevice, u32, crate::gdk_event::GdkEventSequence)>>,
}

#[derive(Clone)]
pub struct GdkWindowDisplay(Rc<GdkWindowDisplayInner>);

crate::impl_rc_handle!(GdkWindowDisplay => GdkWindowDisplayInner);
pub(crate) type WeakGdkWindowDisplay = crate::handle::WeakHandle<GdkWindowDisplay>;

impl GdkWindowDisplay {
    pub(crate) async fn create_input_only_with_events(
        &self,
        parent: X11PeerWindow,
        geometry: X11WindowGeometry,
        events: GdkEventMask,
        scale: ScaleFactor,
    ) -> Result<GdkWindow, GdkWindowError> {
        let op = X11Operation::CreateInput { parent, geometry, events: events.core_selection().0, override_redirect: true };
        let logical = (events.bits() != 0).then_some(events);
        self.create_and_adopt(op, scale, root_child_type(true), logical).await.map(|c| c.window)
    }

    pub(crate) fn native_desktop(&self) -> Option<crate::gdk_desktop::GdkNativeDisplay> {
        self.0.native_display.as_ref().and_then(crate::gdk_desktop::WeakGdkNativeDisplay::upgrade)
    }

    fn open_native_desktop(&self) -> Result<crate::gdk_desktop::GdkNativeDisplay, GdkWindowError> {
        self.native_desktop().filter(|d| !d.is_closed()).ok_or_else(|| werr(ErrorKind::Native, "gdk window: unbound native display"))
    }

    fn native_screen(&self, root: u32) -> Option<GdkNativeScreen> {
        let native = self.native_desktop().filter(|n| !n.is_closed())?;
        (0..native.get_n_screens()).filter_map(|i| native.get_screen(i)).find(|s| s.get_root_window().id() == root)
    }

    fn new_inner(worker: X11Worker, display: crate::gdk_desktop::GdkDisplay, native: Option<&crate::gdk_desktop::GdkNativeDisplay>) -> Self {
        Self(Rc::new(GdkWindowDisplayInner {
            worker,
            core_pointer: native.map(|n| n.native_core_pointer()),
            core_keyboard: native.map(|n| n.native_core_keyboard()),
            native_display: native.map(|n| n.downgrade()),
            display,
            windows: RefCell::new(BTreeMap::new()),
            registration: RefCell::new(Vec::new()),
            owned: RefCell::new(Vec::new()),
            move_resize: RefCell::new(None),
            touches: RefCell::new(Vec::new()),
        }))
    }

    fn touch_sequence(&self, device: &GdkDevice, touch: u32, end: bool) -> crate::gdk_event::GdkEventSequence {
        let mut touches = self.0.touches.borrow_mut();
        touches.retain(|(owner, _, _)| owner.upgrade().is_some());
        let sequence = match touches.iter().position(|(owner, id, _)| *id == touch && is_device(owner, device)) {
            Some(index) => touches[index].2,
            None => {
                let seq = crate::gdk_event::GdkEventSequence::new();
                touches.push((device.downgrade(), touch, seq));
                seq
            }
        };
        if end {
            touches.retain(|(owner, id, _)| !(*id == touch && is_device(owner, device)));
        }
        sequence
    }

    pub fn new(worker: X11Worker, display: &crate::gdk_desktop::GdkDisplay) -> Result<Self, GdkWindowError> {
        display.ensure_open().map_err(display_err)?;
        if let Some(native) = display.native_display() {
            if !worker.shares_connection_with(&native.worker()) { return Err(wrong_display()); }
            return Self::from_native(&native);
        }
        Ok(Self::new_inner(worker, display.clone(), None))
    }

    pub fn from_native(display: &crate::gdk_desktop::GdkNativeDisplay) -> Result<Self, GdkWindowError> {
        let identity = display.identity();
        identity.ensure_open().map_err(display_err)?;
        if let Some(registry) = display.native_window_registry() {
            return Ok(registry);
        }
        let registry = Self::new_inner(display.worker(), identity, Some(display));
        display.remember_native_window_registry(&registry);
        Ok(registry)
    }

    pub fn downgrade(&self) -> WeakGdkWindowDisplay { crate::handle::RcHandle::downgrade(self) }
    /// Actual display protocol, including X11 for XWayland clients.
    pub fn backend(&self) -> crate::DisplayBackend { crate::DisplayBackend::for_worker(&self.0.worker) }
    pub fn is_wayland(&self) -> bool { self.0.worker.is_wayland() }

    #[cfg(target_os = "linux")]
    pub fn poll_wayland_dnd_events(&self) -> Vec<crate::wayland::WaylandDndEvent> {
        self.0
            .worker
            .wayland_dnd()
            .map_or_else(Vec::new, |dnd| dnd.poll_events())
    }

    #[cfg(target_os = "linux")]
    pub fn set_wayland_dnd_event_callback(
        &self,
        callback: Option<std::sync::Arc<dyn Fn(crate::wayland::WaylandDndEvent) + Send + Sync>>,
    ) {
        if let Some(dnd) = self.0.worker.wayland_dnd() {
            dnd.set_event_callback(callback);
        }
    }

    #[cfg(target_os = "linux")]
    pub fn connect_wayland_dnd_event(
        &self,
        callback: impl Fn(crate::wayland::WaylandDndEvent) + Send + Sync + 'static,
    ) -> Option<u64> {
        let dnd = self.0.worker.wayland_dnd()?;
        Some(dnd.add_event_listener(std::sync::Arc::new(callback)))
    }

    #[cfg(target_os = "linux")]
    pub fn disconnect_wayland_dnd_event(&self, id: u64) -> bool {
        self.0
            .worker
            .wayland_dnd()
            .is_some_and(|dnd| dnd.remove_event_listener(id))
    }

    fn ensure_open(&self) -> Result<(), GdkWindowError> { self.0.display.ensure_open().map_err(display_err) }
    fn registered(&self) -> Vec<GdkWindow> {
        self.0.registration.borrow().iter().filter_map(Weak::upgrade).map(GdkWindow).collect()
    }

    pub(crate) fn lookup_native_window(&self, native_id: u32) -> Option<GdkWindow> {
        self.0.windows.borrow().get(&native_id).and_then(Weak::upgrade).filter(|w| !w.destroyed.get()).map(GdkWindow)
    }

    fn parent_from_peer(&self, peer: X11PeerWindow, root: u32, scale: ScaleFactor) -> Result<GdkWindowParent, GdkWindowError> {
        self.ensure_open()?;
        if let Some(window) = self.lookup_native_window(peer.id()) { return Ok(GdkWindowParent::Window(window)); }
        if peer.id() == root
            && let Some(screen) = self.native_screen(root) { return Ok(GdkWindowParent::Root(screen)); }
        Ok(GdkWindowParent::Peer(GdkWindowPeer { display: self.clone(), native: peer, root, scale }))
    }

    async fn resolve_parent(&self, id: u32, root: u32, scale: ScaleFactor) -> Result<GdkWindowParent, GdkWindowError> {
        if let Some(window) = self.lookup_native_window(id) { return Ok(GdkWindowParent::Window(window)); }
        if id == root
            && let Some(screen) = self.native_screen(root) { return Ok(GdkWindowParent::Root(screen)); }
        match self.submit(X11Operation::Desktop(X11DesktopOperation::PeerWindow { id })).await? {
            X11OperationResult::Desktop(X11DesktopResult::PeerWindow(peer)) => self.parent_from_peer(peer, root, scale),
            _ => Err(wrong_reply()),
        }
    }

    async fn submit(&self, operation: X11Operation) -> Result<X11OperationResult, GdkWindowError> {
        self.0.worker.submit(operation).map_err(|e| worker_err(e.error))?.await.map_err(worker_err)
    }

    async fn peer_tree(&self, window: X11PeerWindow) -> Result<X11TreeObservation, GdkWindowError> {
        match self.submit(X11Operation::Desktop(X11DesktopOperation::PeerTree { window })).await? {
            X11OperationResult::Desktop(X11DesktopResult::Tree(tree)) if tree.window == window => Ok(tree),
            _ => Err(wrong_reply()),
        }
    }

    async fn peer_geometry(&self, window: X11PeerWindow) -> Result<X11GeometryObservation, GdkWindowError> {
        match self.submit(X11Operation::Desktop(X11DesktopOperation::PeerGeometry { window })).await? {
            X11OperationResult::Desktop(X11DesktopResult::Geometry(native)) if native.window == window => Ok(native),
            _ => Err(wrong_reply()),
        }
    }

    pub fn worker(&self) -> X11Worker { self.0.worker.clone() }

    async fn adopt_typed(&self, window: X11Window, scale: ScaleFactor, kind: GdkNativeWindowType) -> Result<GdkWindow, GdkWindowError> {
        let window = self.adopt(window, scale).await?;
        window.0.window_type.set(kind);
        if window.is_toplevel_kind() {
            window.connect_toplevel_clock();
            if !window.0.mapped.get() { window.set_map_frozen(true)?; }
        }
        Ok(window)
    }

    pub(crate) async fn refresh_output_scales(&self) -> Result<(), GdkWindowError> {
        for window in self.registered() {
            if !window.is_destroyed() && window.follows_output_scale() {
                window.refresh_output_scale().await?;
            }
        }
        Ok(())
    }

    pub fn display(&self) -> crate::gdk_desktop::GdkDisplay { self.0.display.clone() }

    pub fn close(&self) {
        self.0.display.close();
        self.0.worker.request_shutdown();
        self.0.move_resize.borrow_mut().take();
        drop(std::mem::take(&mut *self.0.owned.borrow_mut()));
    }

    pub async fn adopt(&self, window: X11Window, scale: ScaleFactor) -> Result<GdkWindow, GdkWindowError> {
        self.ensure_open()?;
        let core = |operation| X11Operation::WindowCore { window, operation };
        let X11OperationResult::WindowCore(X11CoreWindowResult::Attributes(attributes)) =
            self.submit(core(X11CoreWindowOperation::Attributes)).await? else { return Err(wrong_reply()); };
        let X11OperationResult::WindowCore(X11CoreWindowResult::Tree(tree)) =
            self.submit(core(X11CoreWindowOperation::Tree)).await? else { return Err(wrong_reply()); };
        self.ensure_open()?;
        let mut windows = self.0.windows.borrow_mut();
        windows.retain(|_, w| w.strong_count() != 0);
        if windows.contains_key(&window.id()) {
            return Err(werr(ErrorKind::AlreadyAttached, "gdk window: duplicate window"));
        }
        if tree.parent.and_then(|p| windows.get(&p.id()).and_then(Weak::upgrade)).is_some_and(|p| p.destroyed.get()) {
            return Err(destroyed_err());
        }
        let mapped = attributes.map_state != X11WindowMapState::Unmapped;
        let parent = tree.parent.map(|p| p.id());
        let owner = GdkWindow(Rc::new(GdkWindowInner {
            display: self.clone(),
            native: window,
            native_visual: Cell::new(None),
            input_only: attributes.input_only,
            window_type: Cell::new(GdkNativeWindowType::Toplevel),
            scale: Cell::new(scale),
            scale_epoch: Cell::new(0),
            follow_output_scale: Cell::new(false),
            anchor_placements: Cell::new(0),
            scale_changed: Signal::new(),
            destroyed: Cell::new(false),
            mapped: Cell::new(mapped),
            state_flags: Cell::new(if mapped { 0 } else { GDK_WINDOW_STATE_WITHDRAWN }),
            old_state_flags: Cell::new(0),
            native_retirement_queued: Cell::new(false),
            raster: GdkWindowRaster::default(),
            composite: crate::x11::composite::X11CompositeStatus::new(window),
            frame_clock: crate::frame_pacing::GdkFrameClock::new(),
            map_frozen: Cell::new(false),
            events_paused: Cell::new(false),
            user_time_window: Cell::new(None),
            input_shape_specified: Cell::new(None),
            cursor: RefCell::new(None),
            inherited_cursor: RefCell::new(None),
            cursor_epoch: Cell::new(0),
            installed_cursor: RefCell::new(None),
            device_policies: WindowDevicePolicies::default(),
            pass_through: Cell::new(false),
            pass_through_restore: RefCell::new(None),
            fullscreen_mode: Cell::new(GdkFullscreenMode::CurrentMonitor),
            dnd_registered: Cell::new(false),
            focus_on_map: Cell::new(true),
            toplevel_hints: GdkToplevelHints::default(),
            event_compression: Cell::new(true),
            support_multidevice: Cell::new(false),
            user_data: RefCell::new(None),
            qdata: RefCell::new(Vec::new()),
            filters: Signal::new(),
            events: Signal::new(),
            placement: Signal::new(),
            cursor_notify: Signal::new(),
            event_mask: Cell::new(GdkEventMask::default()),
            applied_selection: Cell::new(None),
            native_parent: Cell::new(parent),
            logical_parent: Cell::new(parent),
            native_position: Cell::new(None),
            foreign_parent: Cell::new(None),
            screen_root: tree.root.id(),
            previous_toplevel_type: Cell::new(None),
            group_leader: RefCell::new(None),
            toplevel_focus: GdkToplevelFocus::default(),
        }));
        windows.insert(window.id(), Rc::downgrade(&owner.0));
        let mut registrations = self.0.registration.borrow_mut();
        registrations.retain(|w| w.strong_count() != 0);
        registrations.push(Rc::downgrade(&owner.0));
        Ok(owner)
    }
}

struct GdkWindowAnchorPlacement { window: GdkWindow }

impl GdkWindowAnchorPlacement {
    fn hold(window: &GdkWindow) -> Result<Self, GdkWindowError> {
        let count = window.0.anchor_placements.get().checked_add(1).ok_or_else(coord_range)?;
        window.0.anchor_placements.set(count);
        Ok(Self { window: window.clone() })
    }
}

impl Drop for GdkWindowAnchorPlacement {
    fn drop(&mut self) {
        let p = &self.window.0.anchor_placements;
        p.set(p.get() - 1);
    }
}

#[doc(hidden)]
pub struct GdkWindowInner {
    display: GdkWindowDisplay,
    native: X11Window,
    native_visual: Cell<Option<crate::x11::X11Visual>>,
    input_only: bool,
    group_leader: RefCell<Option<GdkWindowGroupLeader>>,
    window_type: Cell<GdkNativeWindowType>,
    scale: Cell<ScaleFactor>,
    scale_epoch: Cell<u64>,
    follow_output_scale: Cell<bool>,
    anchor_placements: Cell<usize>,
    scale_changed: Signal<GdkWindowScaleChange>,
    destroyed: Cell<bool>,
    mapped: Cell<bool>,
    state_flags: Cell<u32>,
    old_state_flags: Cell<u32>,
    native_retirement_queued: Cell<bool>,
    raster: GdkWindowRaster,
    composite: crate::x11::composite::X11CompositeStatus,
    frame_clock: crate::frame_pacing::GdkFrameClock,
    map_frozen: Cell<bool>,
    events_paused: Cell<bool>,
    user_time_window: Cell<Option<X11Window>>,
    input_shape_specified: Cell<Option<bool>>,
    cursor: RefCell<Option<GdkCursor>>,
    inherited_cursor: RefCell<Option<GdkCursor>>,
    cursor_epoch: Cell<u64>,
    installed_cursor: RefCell<Option<Rc<crate::gdk_desktop::GdkNativeCursor>>>,
    device_policies: WindowDevicePolicies,
    pass_through: Cell<bool>,
    pass_through_restore: RefCell<Option<GdkWindowInputShape>>,
    fullscreen_mode: Cell<GdkFullscreenMode>,
    dnd_registered: Cell<bool>,
    focus_on_map: Cell<bool>,
    toplevel_hints: GdkToplevelHints,
    event_compression: Cell<bool>,
    support_multidevice: Cell<bool>,
    user_data: RefCell<Option<Rc<dyn Any>>>,
    qdata: RefCell<Vec<(&'static str, Rc<dyn Any>)>>,
    filters: Signal<GdkWindowFilterEvent, Option<GdkWindowFilterResult>>,
    events: Signal<X11Event>,
    placement: Signal<GdkWindowMovedToRect>,
    cursor_notify: Signal<GdkWindow>,
    event_mask: Cell<GdkEventMask>,
    applied_selection: Cell<Option<(X11EventMask, Option<GdkEventMask>)>>,
    native_parent: Cell<Option<u32>>,
    logical_parent: Cell<Option<u32>>,
    native_position: Cell<Option<(i16, i16)>>,
    foreign_parent: Cell<Option<u32>>,
    screen_root: u32,
    previous_toplevel_type: Cell<Option<GdkNativeWindowType>>,
    toplevel_focus: GdkToplevelFocus,
}

impl Drop for GdkWindowInner {
    fn drop(&mut self) {
        if self.events_paused.replace(false)
            && let Some(queues) = self.display.native_desktop().and_then(|d| d.bound_event_queues()) {
                queues.unpause_display(&self.display.display());
            }
        let mut windows = self.display.0.windows.borrow_mut();
        let own = std::ptr::from_ref::<GdkWindowInner>(self);
        if windows.get(&self.native.id()).is_some_and(|e| e.as_ptr() == own) {
            windows.remove(&self.native.id());
        }
        drop(windows);
        let composited = self.composite.snapshot().enabled || self.composite.has_pending();
        if composited && !self.destroyed.get() {
            let op = X11Operation::Desktop(X11DesktopOperation::Native(
                X11NativeDesktopOperation::Composite(self.composite.command(false)),
            ));
            if let Ok(pending) = self.display.0.worker.submit(op) {
                pending.detach();
            }
        }
        if let Some(context) = self.raster.graphics.take() {
            let _ = self.display.0.worker.submit(X11Operation::FreeGraphicsContext(context));
        }
    }
}

#[derive(Clone)]
pub struct GdkWindowScaleChange {
    pub window: GdkWindow,
    pub previous: ScaleFactor,
    pub current: ScaleFactor,
}

#[derive(Clone)]
pub struct GdkWindow(Rc<GdkWindowInner>);

#[derive(Clone)]
pub struct GdkWindowPeer {
    display: GdkWindowDisplay,
    native: X11PeerWindow,
    root: u32,
    scale: ScaleFactor,
}

impl GdkWindowPeer {
    pub(crate) fn native_peer(&self) -> X11PeerWindow { self.native }
    pub fn get_display(&self) -> crate::gdk_desktop::GdkDisplay { self.display.display() }
    pub fn get_scale_factor(&self) -> ScaleFactor { self.scale }
    pub(crate) fn is_root(&self) -> bool { self.native.id() == self.root }
    pub fn native_display(&self) -> GdkWindowDisplay { self.display.clone() }

    pub async fn get_geometry(&self) -> Result<GdkWindowGeometry, GdkWindowError> {
        self.display.ensure_open()?;
        Ok(GdkWindowGeometry::from_native(self.display.peer_geometry(self.native).await?, self.scale))
    }

    pub async fn tree(&self) -> Result<X11TreeObservation, GdkWindowError> {
        self.display.ensure_open()?;
        self.display.peer_tree(self.native).await
    }

    pub async fn get_parent(&self) -> Result<Option<GdkWindowParent>, GdkWindowError> {
        let tree = self.tree().await?;
        if tree.window != self.native { return Err(wrong_reply()); }
        tree.parent.map(|p| self.display.parent_from_peer(p, tree.root.id(), self.scale)).transpose()
    }
}

#[derive(Clone)]
pub enum GdkWindowParent {
    Window(GdkWindow),
    Root(GdkNativeScreen),
    Peer(GdkWindowPeer),
}

impl GdkWindowParent {
    pub(crate) fn as_window(&self) -> Option<GdkWindow> {
        match self { Self::Window(w) => Some(w.clone()), Self::Root(_) | Self::Peer(_) => None }
    }
    pub fn native_id(&self) -> u32 {
        match self { Self::Window(w) => w.native_window().id(), Self::Root(s) => s.get_root_window().id(), Self::Peer(p) => p.native_peer().id() }
    }
    pub fn get_display(&self) -> crate::gdk_desktop::GdkDisplay {
        match self { Self::Window(w) => w.get_display(), Self::Root(s) => s.get_display(), Self::Peer(p) => p.get_display() }
    }
}

impl GdkWindow {
    async fn observe_native_offset(&self, ancestor: &GdkWindow) -> Result<Option<[i64; 2]>, GdkWindowError> {
        self.live()?;
        ancestor.live()?;
        let display = self.native_display();
        if self.get_display() != ancestor.get_display()
            || !display.worker().shares_connection_with(&ancestor.native_display().worker())
        {
            return Ok(None);
        }
        let expected = self.get_scale_factor();
        let mut node = GdkWindowParent::Window(self.clone());
        let mut visited = std::collections::BTreeSet::new();
        let mut offset = [0i64; 2];
        loop {
            if node.native_id() == ancestor.native_window().id() { return Ok(Some(offset)); }
            if !visited.insert(node.native_id()) { return Err(wrong_reply()); }
            let (geometry, tree) = match &node {
                GdkWindowParent::Window(w) => (w.get_geometry().await?, w.tree().await?),
                GdkWindowParent::Peer(p) if !p.is_root() => (p.get_geometry().await?, p.tree().await?),
                GdkWindowParent::Root(_) | GdkWindowParent::Peer(_) => return Ok(None),
            };
            let scale = match &node { GdkWindowParent::Window(w) => w.get_scale_factor(), _ => expected };
            if scale != expected { return Err(scale_mismatch(expected, scale)); }
            if tree.window != geometry.native.window || tree.root != geometry.native.root { return Err(wrong_reply()); }
            let Some(parent) = tree.parent.map(|p| display.parent_from_peer(p, tree.root.id(), expected)).transpose()? else {
                return Ok(None);
            };
            let border = i64::from(geometry.native.border_width);
            let native = geometry.native.geometry;
            for (axis, value) in [native.x, native.y].into_iter().enumerate() {
                offset[axis] = offset[axis].checked_add(i64::from(value) + border).ok_or_else(coord_range)?;
            }
            node = parent;
        }
    }
}

crate::impl_rc_handle!(GdkWindow => GdkWindowInner);
pub(crate) type WeakGdkWindow = crate::handle::WeakHandle<GdkWindow>;

impl WeakGdkWindow {
    pub(crate) fn shares_state_with(&self, other: &Self) -> bool { self.ptr_eq(other) }
}

impl GdkWindow {
    pub(crate) fn shares_object_with(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    pub fn downgrade(&self) -> WeakGdkWindow { crate::handle::RcHandle::downgrade(self) }
    pub fn native_window(&self) -> X11Window { self.0.native }
    pub fn get_display(&self) -> crate::gdk_desktop::GdkDisplay { self.0.display.display() }
    pub fn native_display(&self) -> GdkWindowDisplay { self.0.display.clone() }
    pub fn get_scale_factor(&self) -> ScaleFactor { self.0.scale.get() }

    pub fn get_root_scale_factor(&self) -> ScaleFactor {
        self.0.display.native_screen(self.0.screen_root).map_or_else(ScaleFactor::default, |s| s.get_root_scale_factor())
    }

    fn position_scale_factor(&self) -> ScaleFactor {
        self.logical_parent_window().map_or_else(|| self.get_root_scale_factor(), |p| p.get_scale_factor())
    }

    pub(crate) fn scale_at_root_point(&self, x: i32, y: i32) -> ScaleFactor {
        let root = self.get_root_scale_factor();
        self.0.display.native_screen(self.0.screen_root)
            .and_then(|s| s.get_monitor_at_point(root.physical_to_logical(i64::from(x)), root.physical_to_logical(i64::from(y))).and_then(|i| s.get_monitor(i)))
            .map_or_else(|| self.get_scale_factor(), |m| m.get_scale_factor())
    }

    pub fn set_scale_factor(&self, scale: ScaleFactor) -> Result<bool, GdkWindowError> {
        self.live()?;
        self.0.follow_output_scale.set(false);
        self.apply_scale_factor(scale)
    }

    fn apply_scale_factor(&self, scale: ScaleFactor) -> Result<bool, GdkWindowError> {
        self.live()?;
        let mut changes = Vec::new();
        for window in self.0.display.registered() {
            if window.is_destroyed() || window.logical_depth_from(self).is_none() { continue; }
            let previous = window.get_scale_factor();
            if previous == scale { continue; }
            window.0.scale.set(scale);
            let epoch = window.0.scale_epoch.get().wrapping_add(1);
            window.0.scale_epoch.set(epoch);
            window.invalidate_raster_backing();
            changes.push((GdkWindowScaleChange { window: window.clone(), previous, current: scale }, epoch));
        }
        let changed = !changes.is_empty();
        for (change, epoch) in changes {
            if !change.window.is_destroyed() && change.window.0.scale_epoch.get() == epoch {
                let signal = &change.window.0.scale_changed;
                signal.emit_in(&change, &signal.snapshot_ids(), |_, ()| false,
                    || change.window.is_destroyed() || change.window.0.scale_epoch.get() != epoch);
            }
        }
        Ok(changed)
    }

    crate::signal_methods! {
        pub connect connect_scale_changed(&GdkWindowScaleChange) => [0.scale_changed];
        pub disconnect disconnect_scale_changed => [0.scale_changed];
    }

    pub async fn set_follow_output_scale(&self, enabled: bool) -> Result<(), GdkWindowError> {
        self.live()?;
        self.0.follow_output_scale.set(enabled);
        if enabled { self.refresh_output_scale().await?; }
        Ok(())
    }

    pub fn follows_output_scale(&self) -> bool { self.0.follow_output_scale.get() }

    pub(crate) fn apply_output_scale(&self, scale: ScaleFactor) -> Result<bool, GdkWindowError> {
        self.live()?;
        if self.follows_output_scale() { self.apply_scale_factor(scale) } else { Ok(false) }
    }

    async fn refresh_output_scale(&self) -> Result<bool, GdkWindowError> {
        self.live()?;
        if self.0.anchor_placements.get() != 0 { return Ok(false); }
        let epoch = self.0.scale_epoch.get();
        let following = self.follows_output_scale();
        let Some(desktop) = self.0.display.native_desktop() else { return Ok(false); };
        let monitor = desktop.get_monitor_at_window(self).await.map_err(native_err)?;
        self.live()?;
        if self.0.scale_epoch.get() != epoch || self.follows_output_scale() != following { return Ok(false); }
        let Some(monitor) = monitor.filter(|m| m.is_valid()) else { return Ok(false); };
        self.0.frame_clock.set_output_refresh_millihz(monitor.get_refresh_rate()).map_err(clock_err)?;
        self.apply_scale_factor(monitor.get_scale_factor())
    }

    pub fn is_destroyed(&self) -> bool { self.0.destroyed.get() }
    pub(crate) fn get_support_multidevice(&self) -> bool { !self.is_destroyed() && self.0.support_multidevice.get() }
    pub(crate) fn set_support_multidevice(&self, enabled: bool) { if !self.is_destroyed() { self.0.support_multidevice.set(enabled); } }
    pub(crate) fn ensure_native(&self) -> Result<bool, GdkWindowError> { self.live()?; Ok(true) }

    fn live(&self) -> Result<(), GdkWindowError> {
        if self.is_destroyed() { return Err(destroyed_err()); }
        self.0.display.ensure_open()
    }

    fn child_position(&self) -> Option<[i64; 2]> {
        if self.is_toplevel_kind() || self.0.foreign_parent.get().is_some()
            || self.0.native_parent.get() != self.0.logical_parent.get()
        { return None; }
        let (x, y) = self.0.native_position.get()?;
        Some([i64::from(x), i64::from(y)])
    }

    pub(crate) async fn damage_position(&self) -> Result<[i64; 2], GdkWindowError> {
        if let Some(pos) = self.child_position() { return Ok(pos); }
        let g = self.get_geometry().await?.native;
        let b = i64::from(g.border_width);
        Ok([i64::from(g.geometry.x) + b, i64::from(g.geometry.y) + b])
    }

    pub(crate) async fn drawing_offset_to(&self, ancestor: &Self) -> Result<Option<[i64; 2]>, GdkWindowError> {
        let mut node = self.clone();
        let mut offset = [0, 0];
        while !node.shares_object_with(ancestor) {
            let (Some([x, y]), Some(parent)) = (node.child_position(), node.logical_parent_window()) else {
                return self.observe_native_offset(ancestor).await;
            };
            if node.get_scale_factor() != ancestor.get_scale_factor() {
                return Err(scale_mismatch(ancestor.get_scale_factor(), node.get_scale_factor()));
            }
            offset[0] += x;
            offset[1] += y;
            node = parent;
        }
        Ok(Some(offset))
    }

    pub(crate) fn logical_parent_window(&self) -> Option<GdkWindow> {
        self.0.logical_parent.get().and_then(|id| self.0.display.lookup_native_window(id))
    }

    async fn execute(&self, operation: X11Operation) -> Result<X11OperationResult, GdkWindowError> {
        self.live()?;
        let own = |w: &X11Window| w.id() == self.native_window().id();
        let mapping = match &operation {
            X11Operation::Map(w) if own(w) => Some(true),
            X11Operation::WindowCore { window: w, operation: X11CoreWindowOperation::Unmap } if own(w) => Some(false),
            X11Operation::Desktop(X11DesktopOperation::Native(X11NativeDesktopOperation::Withdraw { window: w, .. })) if own(w) => Some(false),
            _ => None,
        };
        let child_change = mapping.is_some()
            || matches!(&operation, X11Operation::Configure { window: w, .. } if own(w))
            || matches!(&operation, X11Operation::WindowCore { window: w, operation: X11CoreWindowOperation::Move { .. } | X11CoreWindowOperation::Resize { .. } | X11CoreWindowOperation::Reparent { .. } } if own(w));
        let position = match &operation {
            X11Operation::Configure { window: w, geometry } if own(w) => Some((geometry.x, geometry.y)),
            X11Operation::WindowCore { window: w, operation: X11CoreWindowOperation::Move { x, y } | X11CoreWindowOperation::Reparent { x, y, .. } } if own(w) => Some((*x, *y)),
            _ => None,
        };
        let size = match &operation {
            X11Operation::Configure { window: w, geometry } if own(w) => Some((geometry.width, geometry.height)),
            X11Operation::WindowCore { window: w, operation: X11CoreWindowOperation::Resize { width, height } } if own(w) => Some((*width, *height)),
            _ => None,
        };
        let queued = if self.is_child_kind() {
            match &operation {
                X11Operation::Map(w) if own(w) => Some(X11OperationResult::Mapped(X11Request { sequence: 0, opcode: 0 })),
                X11Operation::Configure { window: w, .. } if own(w) => Some(X11OperationResult::Configured(X11Request { sequence: 0, opcode: 0 })),
                X11Operation::WindowCore {
                    window: w,
                    operation: X11CoreWindowOperation::Unmap | X11CoreWindowOperation::Move { .. } | X11CoreWindowOperation::Resize { .. } | X11CoreWindowOperation::Stack { .. },
                } if own(w) => Some(X11OperationResult::WindowCore(X11CoreWindowResult::Sent(X11Request { sequence: 0, opcode: 0 }))),
                _ => None,
            }
        } else { None };
        let pending = match queued {
            Some(reply) => { self.0.display.0.worker.submit_queued(operation).map_err(worker_err)?; Ok(reply) }
            None => Err(self.0.display.0.worker.submit(operation).map_err(|e| worker_err(e.error))?),
        };
        // Toplevel geometry is committed by the window manager's Configure.
        // A child request takes effect directly in parent coordinates.
        if let Some((width, height)) = size && !self.is_toplevel_kind() {
            self.observe_raster_size(width, height);
        }
        if position.is_some() { self.0.native_position.set(position); }
        if child_change { Self::queue_parent_pass_through(self.logical_parent_window()); }
        let Some(mapped) = mapping else {
            return match pending { Ok(reply) => Ok(reply), Err(p) => p.await.map_err(worker_err) };
        };
        self.0.mapped.set(mapped);
        let clock = if self.is_toplevel_kind() { self.set_map_frozen(!mapped) } else { Ok(()) };
        let state = self.0.state_flags.get();
        self.0.state_flags.set(if mapped { state & !GDK_WINDOW_STATE_WITHDRAWN } else { state | GDK_WINDOW_STATE_WITHDRAWN });
        let result = match pending { Ok(reply) => Ok(reply), Err(p) => p.detach().await.map_err(worker_err) };
        clock.and(result)
    }

    async fn core(&self, operation: X11CoreWindowOperation) -> Result<X11CoreWindowResult, GdkWindowError> {
        match self.execute(X11Operation::WindowCore { window: self.native_window(), operation }).await? {
            X11OperationResult::WindowCore(reply) => Ok(reply),
            _ => Err(wrong_reply()),
        }
    }

    async fn sent(&self, operation: X11CoreWindowOperation) -> Result<X11Request, GdkWindowError> {
        match self.core(operation).await? {
            X11CoreWindowResult::Sent(req) => Ok(req),
            _ => Err(wrong_reply()),
        }
    }

    pub(crate) async fn show_unraised(&self) -> Result<X11Request, GdkWindowError> {
        self.live()?;
        if self.0.window_type.get() == GdkNativeWindowType::Child && self.is_logically_mapped()
            && let Some(req) = self.0.raster.last_map_request.get() { return Ok(req); }
        let first_map = !self.is_logically_mapped() && self.is_toplevel_kind();
        if first_map { self.publish_initial_hints().await?; }
        self.synchronize_group_hint().await?;
        self.synchronize_focus_on_map().await?;
        if first_map {
            let focused = if self.window_manager_supports(b"_NET_WM_STATE_FOCUSED").await? { 0 } else { GDK_WINDOW_STATE_FOCUSED };
            self.synthesize_mapping_state(GDK_WINDOW_STATE_WITHDRAWN, focused)?;
        }
        let request = match self.execute(X11Operation::Map(self.native_window())).await? {
            X11OperationResult::Mapped(r) => r,
            _ => return Err(wrong_reply()),
        };
        if self.0.window_type.get() == GdkNativeWindowType::Child { self.0.raster.last_map_request.set(Some(request)); }
        if self.get_fullscreen_mode() == GdkFullscreenMode::AllMonitors { self.apply_fullscreen_mode().await?; }
        Ok(request)
    }

    pub async fn show(&self) -> Result<(), GdkWindowError> {
        self.show_unraised().await?;
        self.raise().await?;
        Ok(())
    }

    pub async fn hide(&self) -> Result<X11Request, GdkWindowError> {
        if self.0.window_type.get() == GdkNativeWindowType::Child && !self.is_destroyed() && !self.is_logically_mapped()
            && let Some(req) = self.0.raster.last_unmap_request.get() { return Ok(req); }
        if !self.is_destroyed() { self.get_display().end_window_grabs_on_hide(&self.downgrade()); }
        self.synthesize_withdrawn()?;
        let request = self.sent(X11CoreWindowOperation::Unmap).await?;
        if self.0.window_type.get() == GdkNativeWindowType::Child { self.0.raster.last_unmap_request.set(Some(request)); }
        Ok(request)
    }

    fn is_toplevel_kind(&self) -> bool {
        matches!(self.0.window_type.get(), GdkNativeWindowType::Toplevel | GdkNativeWindowType::Temporary)
    }

    pub(crate) fn is_child_kind(&self) -> bool { self.0.window_type.get() == GdkNativeWindowType::Child }

    fn synthesize_withdrawn(&self) -> Result<(), GdkWindowError> {
        self.live()?;
        if self.is_toplevel_kind() && self.is_logically_mapped() {
            self.synthesize_mapping_state(0, GDK_WINDOW_STATE_WITHDRAWN)?;
        }
        Ok(())
    }

    fn synthesize_mapping_state(&self, unset: u32, set: u32) -> Result<(), GdkWindowError> {
        if let Some(queues) = self.0.display.native_desktop().and_then(|d| d.bound_event_queues()) {
            return queues.synthesize_mapping_state(self, unset, set);
        }
        let before = self.0.state_flags.get();
        let after = (before | set) & !unset;
        if after != before { self.commit_synthesized_state(after, before); }
        Ok(())
    }

    pub(crate) fn hide_queued(&self) -> Result<Option<crate::x11_worker::X11DetachedOperation>, GdkWindowError> {
        if self.is_destroyed() { return Ok(None); }
        self.0.display.ensure_open()?;
        self.get_display().end_window_grabs_on_hide(&self.downgrade());
        self.native_display().worker().retire_window_mapping(self.native_window()).map(Some).map_err(worker_err)
    }

    pub async fn withdraw(&self) -> Result<(), GdkWindowError> {
        self.synthesize_withdrawn()?;
        match self.shape_operation(X11NativeDesktopOperation::Withdraw {
            window: self.native_window(),
            notify_root: self.0.window_type.get() == GdkNativeWindowType::Toplevel,
        }).await? {
            X11NativeDesktopResult::Done => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    pub async fn raise(&self) -> Result<X11Request, GdkWindowError> { self.restack(None, true).await }
    pub async fn lower(&self) -> Result<X11Request, GdkWindowError> { self.restack(None, false).await }

    async fn restack(&self, sibling: Option<&GdkWindow>, above: bool) -> Result<X11Request, GdkWindowError> {
        self.live()?;
        let native_sibling = match sibling {
            Some(s) => {
                if !Rc::ptr_eq(&self.0.display.0, &s.0.display.0) { return Err(wrong_display()); }
                if Rc::ptr_eq(&self.0, &s.0) || self.0.logical_parent.get() != s.0.logical_parent.get() { return Err(wrong_type()); }
                Some(s.get_geometry().await?.native.window)
            }
            None => None,
        };
        self.live()?;
        self.order_logical_window(sibling, above);
        self.sent(X11CoreWindowOperation::Stack {
            sibling: native_sibling,
            mode: if above { X11StackMode::Above } else { X11StackMode::Below },
        }).await
    }

    fn logical_depth_from(&self, ancestor: &GdkWindow) -> Option<usize> {
        let mut current = self.clone();
        let mut depth = 0;
        loop {
            if Rc::ptr_eq(&current.0, &ancestor.0) { return Some(depth); }
            let parent = current.0.logical_parent.get()?;
            let parent = current.0.display.0.windows.borrow().get(&parent)?.upgrade()?;
            current = GdkWindow(parent);
            depth += 1;
        }
    }

    fn retire_logical_subtree(&self) {
        let retired: Vec<_> = self.0.display.registered().into_iter().filter(|w| w.logical_depth_from(self).is_some()).collect();
        for w in &retired { w.0.destroyed.set(true); }
        let retired_owned: Vec<_> = {
            let mut owned = self.0.display.0.owned.borrow_mut();
            let (gone, kept) = std::mem::take(&mut *owned).into_iter().partition(|w: &GdkWindow| w.is_destroyed());
            *owned = kept;
            gone
        };
        drop(retired_owned);
        for w in retired {
            w.0.logical_parent.set(None);
            w.0.mapped.set(false);
            let state = w.0.state_flags.get();
            w.0.old_state_flags.set(state);
            w.0.state_flags.set(state | GDK_WINDOW_STATE_WITHDRAWN);
            w.0.filters.disconnect_all();
            w.0.scale_changed.disconnect_all();
            w.0.frame_clock.dispose();
            w.resume_frame_events();
            if let Some(ctx) = w.0.raster.current.borrow_mut().take().as_ref().and_then(WeakGdkDrawingContext::upgrade) {
                ctx.abort();
            }
            *w.0.raster.dirty.borrow_mut() = GdkWindowRegion::default();
            w.0.raster.full_damage.set(false);
            w.0.raster.background.borrow_mut().take();
            w.0.cursor.borrow_mut().take();
            w.0.inherited_cursor.borrow_mut().take();
            w.0.device_policies.cursors.borrow_mut().clear();
            w.0.device_policies.events.borrow_mut().clear();
            w.0.installed_cursor.borrow_mut().take();
            w.get_display().retire_window_grabs(&w.downgrade());
            w.0.group_leader.borrow_mut().take();
        }
    }

    pub(crate) fn destroy_queued(&self) -> Result<Option<crate::x11_worker::X11DetachedOperation>, GdkWindowError> {
        if self.0.native_retirement_queued.get() { return Ok(None); }
        self.0.raster.gpu.borrow_mut().take();
        self.retire_logical_subtree();
        if let Some(focus) = self.0.user_time_window.take() {
            drop(self.0.display.0.worker.retire_window(focus));
        }
        let future = self.0.display.0.worker.retire_window(self.native_window()).map_err(worker_err)?;
        self.0.native_retirement_queued.set(true);
        Ok(Some(future))
    }

    pub async fn destroy(&self) -> Result<Option<X11Request>, GdkWindowError> {
        if self.0.native_retirement_queued.get() || self.is_destroyed() { return Ok(None); }
        if self.0.mapped.get() { self.invalidate_in_parent().await.ok(); }
        if self.0.window_type.get() == GdkNativeWindowType::Foreign { return self.destroy_foreign().await.map(Some); }
        let parent = self.logical_parent_window();
        let Some(operation) = self.destroy_queued()? else { return Ok(None); };
        Self::queue_parent_pass_through(parent);
        match operation.await.map_err(worker_err)? {
            X11OperationResult::Destroyed(req) => Ok(Some(req)),
            _ => Err(wrong_reply()),
        }
    }

    async fn destroy_foreign(&self) -> Result<X11Request, GdkWindowError> {
        let root = self.tree().await?.root;
        self.hide().await?;
        self.sent(X11CoreWindowOperation::Reparent { parent: root, x: 0, y: 0 }).await?;
        self.0.raster.gpu.borrow_mut().take();
        self.0.native_retirement_queued.set(true);
        self.retire_logical_subtree();
        self.0.native_parent.set(Some(root.id()));
        match self.0.display.submit(X11Operation::DeleteWindowMessage(self.native_window())).await? {
            X11OperationResult::DeleteWindowSent(req) => Ok(req),
            _ => Err(wrong_reply()),
        }
    }

    async fn invalidate_in_parent(&self) -> Result<(), GdkWindowError> {
        let Some(parent) = self.logical_parent_window().filter(|p| !p.is_destroyed()) else { return Ok(()); };
        let child = self.get_geometry().await?.native;
        let b = i64::from(child.border_width);
        let area = PixelRect::new(i64::from(child.geometry.x) + b, i64::from(child.geometry.y) + b, u32::from(child.geometry.width), u32::from(child.geometry.height)).map_err(|_| coord_range())?;
        if let Some(area) = parent.get_geometry().await?.native_bounds()?.intersection(area) {
            parent.invalidate_local_region(&GdkWindowRegion::new([area]))?;
        }
        Ok(())
    }

    pub async fn synchronize(&self) -> Result<crate::x11::X11SyncReport, GdkWindowError> {
        match self.execute(X11Operation::Synchronize).await? {
            X11OperationResult::Synchronized(r) => Ok(r),
            _ => Err(wrong_reply()),
        }
    }

    pub fn flush(&self) {}

    pub async fn focus(&self, time: X11FocusTime) -> Result<(), GdkWindowError> {
        self.wm_managed_type()?;
        if self.window_manager_supports(b"_NET_ACTIVE_WINDOW").await? && self.control(X11WindowControl::Activate { time }).await? {
            return Ok(());
        }
        self.raise().await?;
        self.set_input_focus(time).await
    }

    async fn set_input_focus(&self, time: X11FocusTime) -> Result<(), GdkWindowError> {
        match self.execute(X11Operation::SetInputFocus { destination: X11FocusDestination::Owned(self.native_window()), revert_to: X11FocusRevert::Parent, time }).await? {
            X11OperationResult::InputFocusSent(_) => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    pub async fn get_geometry(&self) -> Result<GdkWindowGeometry, GdkWindowError> {
        let backing_epoch = self.0.raster.backing_epoch.get();
        match self.core(X11CoreWindowOperation::Geometry).await? {
            X11CoreWindowResult::Geometry(native) => {
                if self.0.raster.backing_epoch.get() == backing_epoch {
                    self.observe_raster_size(native.geometry.width, native.geometry.height);
                }
                let mut g = GdkWindowGeometry::from_native(native, self.get_scale_factor());
                let b = i64::from(g.native.border_width);
                let scale = self.position_scale_factor();
                g.x = scale.physical_to_logical(i64::from(g.native.geometry.x) + b);
                g.y = scale.physical_to_logical(i64::from(g.native.geometry.y) + b);
                Ok(g)
            }
            _ => Err(wrong_reply()),
        }
    }

    pub(crate) async fn get_screen(&self) -> Result<crate::x11::X11Screen, GdkWindowError> {
        match self.core(X11CoreWindowOperation::Screen).await? {
            X11CoreWindowResult::Screen(s) => Ok(s),
            _ => Err(wrong_reply()),
        }
    }

    pub(crate) async fn get_visual(&self) -> Result<crate::x11::X11Visual, GdkWindowError> {
        self.live()?;
        if let Some(v) = self.0.native_visual.get() { return Ok(v); }
        match self.core(X11CoreWindowOperation::Visual).await? {
            X11CoreWindowResult::Visual(v) => { self.0.native_visual.set(Some(v)); Ok(v) }
            _ => Err(wrong_reply()),
        }
    }

    pub async fn get_position(&self) -> Result<(f64, f64), GdkWindowError> {
        if self.is_toplevel_kind() && self.embedding_at_root() {
            let origin = self.get_origin().await?;
            return Ok((origin.x, origin.y));
        }
        let g = self.get_geometry().await?;
        Ok((g.x, g.y))
    }

    pub async fn get_width(&self) -> Result<f64, GdkWindowError> { Ok(self.get_geometry().await?.width) }
    pub async fn get_height(&self) -> Result<f64, GdkWindowError> { Ok(self.get_geometry().await?.height) }

    pub async fn attributes(&self) -> Result<X11WindowAttributes, GdkWindowError> {
        match self.core(X11CoreWindowOperation::Attributes).await? {
            X11CoreWindowResult::Attributes(a) => Ok(a),
            _ => Err(wrong_reply()),
        }
    }

    pub fn is_logically_viewable(&self) -> Result<bool, GdkWindowError> {
        if self.0.display.0.display.is_closed() { return Ok(false); }
        let mut current = self.clone();
        loop {
            if current.is_destroyed() { return Ok(false); }
            let kind = current.0.window_type.get();
            if kind == GdkNativeWindowType::Foreign { return Ok(true); }
            if !current.0.mapped.get() { return Ok(false); }
            let Some(parent) = current.0.logical_parent.get() else {
                return if kind == GdkNativeWindowType::Child { Err(werr(ErrorKind::NotFound, "gdk window: unknown logical parent")) } else { Ok(true) };
            };
            if parent == current.0.screen_root { return Ok(true); }
            match current.0.display.lookup_native_window(parent) {
                Some(p) => current = p,
                None if kind != GdkNativeWindowType::Child => return Ok(true),
                None => return Err(werr(ErrorKind::NotFound, "gdk window: unknown logical parent")),
            }
        }
    }

    pub async fn is_visible(&self) -> Result<bool, GdkWindowError> {
        Ok(!self.is_destroyed() && !self.0.display.0.display.is_closed() && self.0.mapped.get())
    }
    pub fn get_events(&self) -> GdkEventMask {
        if self.is_destroyed() { GdkEventMask::default() } else { self.0.event_mask.get() }
    }

    pub async fn set_events(&self, events: GdkEventMask) -> Result<(), GdkWindowError> {
        self.apply_event_mask(events, false).await
    }

    pub(crate) async fn merge_event_mask(&self, events: GdkEventMask) -> Result<(), GdkWindowError> {
        self.live()?;
        let current = self.get_events();
        let merged = current.union(events);
        if self.0.window_type.get() == GdkNativeWindowType::Child
            && merged == current
            && !merged.contains(GdkEventMask::POINTER_MOTION_HINT)
            && self.0.applied_selection.get() == Some(self.native_selection(merged))
        {
            return Ok(());
        }
        self.apply_event_mask(merged, true).await
    }

    pub(crate) async fn get_native_events(&self) -> Result<X11EventMask, GdkWindowError> {
        X11EventMask::from_bits(self.attributes().await?.your_event_mask).map_err(x11_err)
    }

    pub(crate) async fn set_native_events(&self, events: X11EventMask) -> Result<X11Request, GdkWindowError> {
        self.0.applied_selection.set(None);
        self.sent(X11CoreWindowOperation::SetEvents(events)).await
    }

    pub async fn tree(&self) -> Result<X11TreeObservation, GdkWindowError> {
        match self.core(X11CoreWindowOperation::Tree).await? {
            X11CoreWindowResult::Tree(tree) => {
                self.0.native_parent.set(tree.parent.map(|p| p.id()));
                Ok(tree)
            }
            _ => Err(wrong_reply()),
        }
    }

    pub async fn get_children(&self) -> Result<Vec<GdkWindow>, GdkWindowError> {
        if self.is_destroyed() { return Ok(Vec::new()); }
        self.0.display.ensure_open()?;
        let id = self.native_window().id();
        Ok(self.0.display.registered().into_iter().rev()
            .filter(|c| !c.is_destroyed() && c.0.logical_parent.get() == Some(id))
            .collect())
    }

    pub async fn get_parent(&self) -> Result<Option<GdkWindowParent>, GdkWindowError> {
        if self.is_destroyed() { return Ok(None); }
        self.0.display.ensure_open()?;
        let Some(parent) = self.0.foreign_parent.get().or_else(|| self.0.logical_parent.get()) else { return Ok(None); };
        self.0.display.resolve_parent(parent, self.0.screen_root, self.get_scale_factor()).await.map(Some)
    }

    pub(crate) async fn get_native_parent(&self) -> Result<Option<GdkWindow>, GdkWindowError> {
        Ok(self.tree().await?.parent.and_then(|p| self.0.display.lookup_native_window(p.id())))
    }

    fn logical_toplevel(&self) -> Result<GdkWindow, GdkWindowError> {
        let mut current = self.clone();
        loop {
            if current.is_destroyed()
                || current.0.window_type.get() != GdkNativeWindowType::Child
                || current.0.logical_parent.get() == Some(current.0.screen_root)
            {
                return Ok(current);
            }
            let parent = current.0.logical_parent.get().ok_or_else(|| werr(ErrorKind::NotFound, "gdk window: unknown logical parent"))?;
            current = current.0.display.lookup_native_window(parent).ok_or_else(|| werr(ErrorKind::NotFound, "gdk window: unknown logical parent"))?;
        }
    }

    pub(crate) fn logical_position(&self) -> Option<(f64, f64)> {
        if self.is_destroyed() { return None; }
        let (x, y) = self.0.native_position.get()?;
        let scale = self.position_scale_factor();
        Some((native_logical_float(scale, f64::from(x)).ok()?, native_logical_float(scale, f64::from(y)).ok()?))
    }

    pub(crate) fn native_grab_target(&self) -> Result<GdkWindow, GdkWindowError> {
        self.live()?;
        let target = self.logical_toplevel()?;
        target.live()?;
        Ok(target)
    }

    pub async fn get_toplevel(&self) -> Result<GdkWindow, GdkWindowError> { self.logical_toplevel() }

    pub(crate) async fn get_frame_clock(&self) -> Result<Option<crate::frame_pacing::GdkFrameClock>, GdkWindowError> {
        self.frame_clock_snapshot()
    }

    pub(crate) fn frame_clock_snapshot(&self) -> Result<Option<crate::frame_pacing::GdkFrameClock>, GdkWindowError> {
        let toplevel = self.logical_toplevel()?;
        if toplevel.is_destroyed() || toplevel.0.window_type.get() == GdkNativeWindowType::Foreign {
            return Ok(None);
        }
        toplevel.live()?;
        Ok(Some(toplevel.0.frame_clock.clone()))
    }

    pub(crate) async fn get_effective_parent(&self) -> Result<Option<GdkWindowParent>, GdkWindowError> {
        self.get_parent().await
    }

    pub async fn get_pointer(&self) -> Result<GdkWindowPointer, GdkWindowError> {
        let display = self.native_display().native_desktop()
            .ok_or_else(|| werr(ErrorKind::Native, "gdk window: unbound native display"))?;
        let pointer = display.get_default_seat().and_then(|s| s.get_pointer())
            .ok_or_else(|| werr(ErrorKind::InvalidArgument, "gdk window: unbound core pointer"))?;
        let device = self.get_device_position_double(&pointer).await?.pointer;
        Ok(GdkWindowPointer { x: device.x, y: device.y, root_x: device.root_x, root_y: device.root_y, device })
    }

    pub(crate) fn event_device_manager(&self) -> Option<crate::gdk_device::GdkDeviceManager> {
        self.0.display.0.core_pointer.as_ref().and_then(GdkDevice::get_device_manager)
    }

    fn validate_core_pointer(&self, device: &GdkDevice) -> Result<(), GdkWindowError> {
        self.live()?;
        if device.get_display() != self.get_display() { return Err(wrong_display()); }
        if device.is_retired() {
            return Err(dev_err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk device: retired")));
        }
        let original = self.core_pointer()?;
        if original != device || !device.core_pair_authority() {
            return Err(werr(ErrorKind::Unsupported, "gdk window: unsupported device"));
        }
        Ok(())
    }

    fn core_pointer(&self) -> Result<&GdkDevice, GdkWindowError> {
        self.0.display.0.core_pointer.as_ref()
            .ok_or_else(|| werr(ErrorKind::InvalidArgument, "gdk window: unbound core pointer"))
    }

    pub(crate) async fn get_device_position_double(&self, device: &GdkDevice) -> Result<GdkWindowDevicePosition, GdkWindowError> {
        let display = self.native_display().native_desktop()
            .ok_or_else(|| werr(ErrorKind::Native, "gdk window: unbound native display"))?;
        let hint_error = |e| wmsg(ErrorKind::Io, format!("gdk window: motion hints: {:?}", Rc::new(e)));
        let hints = display.motion_hints().map_err(hint_error)?;
        let _rearm = hints.begin_rearm(device).map_err(hint_error)?;
        let pointer = device.query_window_pointer(self).await
            .map_err(|e| wmsg(ErrorKind::InvalidArgument, format!("gdk window: device query: {:?}", Rc::new(e))))?;
        hints.enable_for_window_after_query(self, device, pointer.request_sequence()).await.map_err(hint_error)?;
        let window = pointer.child.filter(|_| pointer.same_screen)
            .and_then(|c| self.0.display.lookup_native_window(c.id()))
            .filter(|w| w.0.logical_parent.get() == Some(self.native_window().id()));
        Ok(GdkWindowDevicePosition { device: device.clone(), pointer, window })
    }

    pub async fn get_device_position(&self, device: &GdkDevice) -> Result<GdkWindowDevicePositionInteger, GdkWindowError> {
        let observation = self.get_device_position_double(device).await?;
        let integer = |v: f64| {
            let v = v.round();
            if v.is_finite() && v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX) { Ok(v as i32) } else { Err(coord_range()) }
        };
        Ok(GdkWindowDevicePositionInteger { x: integer(observation.pointer.x)?, y: integer(observation.pointer.y)?, observation })
    }

    async fn coordinates(&self, x: f64, y: f64) -> Result<GdkWindowPoint, GdkWindowError> {
        let scale = self.get_scale_factor();
        let (x, y) = (native_coordinate(scale, x)?, native_coordinate(scale, y)?);
        let result: X11CoordinateObservation = match self.core(X11CoreWindowOperation::Translate { destination: None, x, y }).await? {
            X11CoreWindowResult::Coordinates(p) => p,
            _ => return Err(wrong_reply()),
        };
        let root_scale = self.get_root_scale_factor();
        Ok(GdkWindowPoint {
            native_x: result.x,
            native_y: result.y,
            x: root_scale.physical_to_logical(i64::from(result.x)),
            y: root_scale.physical_to_logical(i64::from(result.y)),
            child: result.child,
            same_screen: result.same_screen,
            request: result.request,
        })
    }

    pub async fn get_origin(&self) -> Result<GdkWindowPoint, GdkWindowError> { self.coordinates(0.0, 0.0).await }
    pub async fn get_root_coords(&self, x: f64, y: f64) -> Result<GdkWindowPoint, GdkWindowError> { self.coordinates(x, y).await }

    pub async fn move_resize(&self, x: f64, y: f64, width: f64, height: f64) -> Result<X11Request, GdkWindowError> {
        let scale = self.get_scale_factor();
        let pos_scale = self.position_scale_factor();
        self.configure(X11WindowGeometry {
            x: native_coordinate(pos_scale, x)?,
            y: native_coordinate(pos_scale, y)?,
            width: native_size(scale, width)?,
            height: native_size(scale, height)?,
        }).await
    }

    async fn configure(&self, geometry: X11WindowGeometry) -> Result<X11Request, GdkWindowError> {
        let mut vacated = None;
        if self.0.window_type.get() == GdkNativeWindowType::Child
            && let Some((last, request)) = self.0.raster.last_configured.get() {
                if last == geometry { self.live()?; return Ok(request); }
                vacated = Some(last);
            }
        match self.execute(X11Operation::Configure { window: self.native_window(), geometry }).await? {
            X11OperationResult::Configured(request) => {
                if self.0.window_type.get() == GdkNativeWindowType::Child {
                    self.0.raster.last_configured.set(Some((geometry, request)));
                }
                if let (Some(last), Some(parent)) = (vacated, self.logical_parent_window()) {
                    let area = PixelRect::new(i64::from(last.x), i64::from(last.y), u32::from(last.width), u32::from(last.height)).map_err(|_| coord_range())?;
                    let covered = PixelRect::new(i64::from(geometry.x), i64::from(geometry.y), u32::from(geometry.width), u32::from(geometry.height)).map_err(|_| coord_range())?;
                    if !parent.is_destroyed() {
                        parent.invalidate_local_region(&GdkWindowRegion::new(subtract_rectangle(area, covered)))?;
                    }
                }
                Ok(request)
            }
            _ => Err(wrong_reply()),
        }
    }

    pub async fn move_window(&self, x: f64, y: f64) -> Result<X11Request, GdkWindowError> {
        self.0.raster.last_configured.set(None);
        let scale = self.position_scale_factor();
        self.sent(X11CoreWindowOperation::Move { x: native_coordinate(scale, x)?, y: native_coordinate(scale, y)? }).await
    }

    pub async fn resize(&self, width: f64, height: f64) -> Result<X11Request, GdkWindowError> {
        self.0.raster.last_configured.set(None);
        let scale = self.get_scale_factor();
        self.sent(X11CoreWindowOperation::Resize { width: native_size(scale, width)?, height: native_size(scale, height)? }).await
    }

    pub(crate) fn mark_foreign_registration(&self) { self.0.window_type.set(GdkNativeWindowType::Foreign); }

    fn validate_logical_parent(&self, parent: &GdkWindow) -> Result<(), GdkWindowError> {
        self.live()?;
        parent.live()?;
        if !Rc::ptr_eq(&self.0.display.0, &parent.0.display.0) { return Err(wrong_display()); }
        if self.0.screen_root != parent.0.screen_root || (parent.0.input_only && !self.0.input_only) || parent.logical_depth_from(self).is_some() {
            return Err(wrong_type());
        }
        Ok(())
    }

    fn order_logical_window(&self, sibling: Option<&GdkWindow>, above: bool) {
        let mut regs = self.0.display.0.registration.borrow_mut();
        let Some(index) = regs.iter().position(|e| e.as_ptr() == Rc::as_ptr(&self.0)) else { return };
        let source = regs.remove(index);
        let target = sibling
            .and_then(|s| regs.iter().position(|e| e.as_ptr() == Rc::as_ptr(&s.0)))
            .map(|i| i + usize::from(above))
            .unwrap_or(if above { regs.len() } else { 0 });
        regs.insert(target, source);
    }

    fn commit_logical_parent(&self, parent: u32, root_parent: bool) {
        self.0.foreign_parent.set(None);
        self.0.logical_parent.set(Some(if root_parent { self.0.screen_root } else { parent }));
        let type_ = self.0.window_type.get();
        if root_parent {
            if let Some(prev) = self.0.previous_toplevel_type.take() {
                self.0.window_type.set(prev);
            } else if type_ == GdkNativeWindowType::Child {
                self.0.window_type.set(GdkNativeWindowType::Toplevel);
            }
        } else if !matches!(type_, GdkNativeWindowType::Child | GdkNativeWindowType::Foreign) {
            self.0.previous_toplevel_type.set(Some(type_));
            self.0.window_type.set(GdkNativeWindowType::Child);
        }
        self.order_logical_window(None, true);
    }

    async fn reparent_native(&self, parent: X11PeerWindow, root_parent: bool, x: i16, y: i16) -> Result<X11Request, GdkWindowError> {
        let previous = self.logical_parent_window();
        self.commit_logical_parent(parent.id(), root_parent);
        let kind = self.0.window_type.get();
        self.invalidate_raster_backing();
        let request = self.sent(X11CoreWindowOperation::Reparent { parent, x, y }).await;
        Self::queue_parent_pass_through(previous);
        let request = request?;
        if self.is_destroyed() { return Ok(request); }
        self.0.native_parent.set(Some(parent.id()));
        let changed = self.0.window_type.get();
        if changed != kind { self.adapt_reparented_type(changed).await?; }
        Ok(request)
    }

    async fn adapt_reparented_type(&self, kind: GdkNativeWindowType) -> Result<(), GdkWindowError> {
        if kind == GdkNativeWindowType::Child {
            self.0.group_leader.borrow_mut().take();
        } else {
            match self.execute(X11Operation::RegisterDeleteWindow(self.native_window())).await? {
                X11OperationResult::DeleteWindowRegistered(_) => {}
                _ => return Err(wrong_reply()),
            }
        }
        self.apply_event_mask(self.get_events(), true).await
    }

    pub async fn reparent(&self, parent: &GdkWindow, x: f64, y: f64) -> Result<X11Request, GdkWindowError> {
        self.validate_logical_parent(parent)?;
        let (x, y) = (native_coordinate(parent.get_scale_factor(), x)?, native_coordinate(parent.get_scale_factor(), y)?);
        let native_parent = parent.get_geometry().await?.native.window;
        self.validate_logical_parent(parent)?;
        let foreign = parent.0.window_type.get() == GdkNativeWindowType::Foreign;
        let request = self.reparent_native(native_parent, foreign, x, y).await?;
        if foreign && !self.is_destroyed() { self.0.foreign_parent.set(Some(native_parent.id())); }
        Ok(request)
    }

    pub async fn set_override_redirect(&self, value: bool) -> Result<X11Request, GdkWindowError> {
        self.sent(X11CoreWindowOperation::SetOverrideRedirect(value)).await
    }

    pub(crate) async fn beep(&self) -> Result<X11Request, GdkWindowError> {
        self.sent(X11CoreWindowOperation::Bell(GDK_NATIVE_DEFAULT_BELL_PERCENT)).await
    }

    pub async fn set_title(&self, title: &str) -> Result<(), GdkWindowError> {
        X11WindowTitle::new(title.to_owned()).map_err(x11_err)?;
        self.set_text_property(b"WM_NAME", title).await?;
        self.set_text_hint(b"_NET_WM_NAME", b"UTF8_STRING", Some(title)).await?;
        if self.0.toplevel_hints.icon_name_set.get() { return Ok(()); }
        self.publish_icon_name(Some(title)).await
    }

    async fn set_text_property(&self, name: &[u8], text: &str) -> Result<(), GdkWindowError> {
        let (bytes, property_type) = if text.chars().all(|c| u8::try_from(u32::from(c)).is_ok()) {
            (crate::selection_data::utf8_to_string_target(text), b"STRING".as_slice())
        } else if crate::localization::environment_locale_is_utf8() {
            (crate::selection_data::utf8_to_locale_compound_text(text), b"COMPOUND_TEXT".as_slice())
        } else {
            return self.live();
        };
        let data = crate::x11::X11PropertyData::from_bytes(bytes).map_err(x11_err)?;
        self.replace_hint(name, property_type, data).await
    }

    pub(crate) async fn set_window_class(&self, instance: &str, class: &str) -> Result<X11Request, GdkWindowError> {
        let class = crate::x11::X11WindowClass::new(instance, class).map_err(x11_err)?;
        match self.execute(X11Operation::SetWindowClass { window: self.native_window(), class }).await? {
            X11OperationResult::WindowClassSet(req) => Ok(req),
            _ => Err(wrong_reply()),
        }
    }

    async fn control(&self, action: X11WindowControl) -> Result<bool, GdkWindowError> {
        let releases = matches!(action, X11WindowControl::Move { .. } | X11WindowControl::Resize { .. } | X11WindowControl::WindowMenu { .. });
        let (pointer, keyboard) = if releases {
            let pointer = self.core_grab_change(true)?;
            match self.core_grab_change(false) {
                Ok(keyboard) => (pointer, keyboard),
                Err(error) => { if let Some(p) = &pointer { p.refused(); } return Err(error); }
            }
        } else {
            (None, None)
        };
        let sent = match self.execute(X11Operation::RequestWindowControl { window: self.native_window(), action }).await {
            Ok(X11OperationResult::WindowControlSent(s)) => Ok(s),
            Ok(_) => Err(wrong_reply()),
            Err(e) => Err(e),
        };
        for change in [pointer.as_ref(), keyboard.as_ref()].into_iter().flatten() {
            if matches!(sent, Ok(true)) { change.release(None); } else { change.refused(); }
        }
        sent
    }

    async fn advise(&self, action: X11WindowControl) -> Result<(), GdkWindowError> { self.control(action).await.map(drop) }

    pub(crate) async fn begin_move_drag(&self, root_x: f64, root_y: f64, button: u8, time: X11FocusTime) -> Result<(), GdkWindowError> {
        let pointer = self.core_pointer()?.clone();
        self.wm_managed_type()?;
        let scale = self.get_root_scale_factor();
        let action = X11WindowControl::Move { root_x: native_root_coordinate(scale, root_x)?, root_y: native_root_coordinate(scale, root_y)?, button, time };
        if self.control(action).await? { return Ok(()); }
        self.emulate_move_resize(&pointer, None, button, root_x, root_y).await
    }

    pub async fn iconify(&self) -> Result<(), GdkWindowError> {
        self.wm_managed_type()?;
        if self.is_logically_mapped() { return self.advise(X11WindowControl::Minimize).await; }
        self.synthesize_client_state(0, GDK_WINDOW_STATE_ICONIFIED)
    }

    pub(crate) async fn deiconify(&self) -> Result<(), GdkWindowError> {
        self.wm_managed_type()?;
        if self.is_logically_mapped() { return self.show().await; }
        self.synthesize_client_state(GDK_WINDOW_STATE_ICONIFIED, 0)
    }

    pub async fn maximize(&self) -> Result<(), GdkWindowError> { self.maximize_change(true).await }
    pub(crate) async fn unmaximize(&self) -> Result<(), GdkWindowError> { self.maximize_change(false).await }

    fn forget_native_identity(&self) {
        let display = &self.0.display.0;
        let id = self.native_window().id();
        let mut windows = display.windows.borrow_mut();
        if windows.get(&id).is_some_and(|e| e.as_ptr() == Rc::as_ptr(&self.0)) { windows.remove(&id); }
        drop(windows);
        display.registration.borrow_mut().retain(|e| e.strong_count() != 0 && e.as_ptr() != Rc::as_ptr(&self.0));
        display.owned.borrow_mut().retain(|w| !Rc::ptr_eq(&w.0, &self.0));
    }

    pub(crate) fn get_user_data(&self) -> Option<Rc<dyn Any>> { self.0.user_data.borrow().clone() }
    pub(crate) fn set_user_data(&self, data: Option<Rc<dyn Any>>) { drop(self.0.user_data.replace(data)); }

    pub(crate) fn set_qdata(&self, key: &'static str, data: Option<Rc<dyn Any>>) {
        let mut entries = self.0.qdata.borrow_mut();
        let retired = entries.iter().position(|(k, _)| *k == key).map(|i| entries.remove(i));
        entries.extend(data.map(|d| (key, d)));
        drop(entries);
        drop(retired);
    }

    pub(crate) fn get_qdata(&self, key: &'static str) -> Option<Rc<dyn Any>> {
        self.0.qdata.borrow().iter().find_map(|(k, d)| (*k == key).then(|| d.clone()))
    }

    pub fn add_filter(&self, callback: impl Fn(&GdkWindowFilterEvent) -> GdkWindowFilterResult + 'static) -> HandlerId {
        self.0.filters.connect(move |event| match callback(event) {
            GdkWindowFilterResult::Continue => None,
            result => Some(result),
        })
    }

    pub(crate) fn remove_filter(&self, id: HandlerId) -> bool { self.0.filters.disconnect(id) }

    crate::signal_methods! {
        pub connect connect_event(&X11Event) => [0.events];
        pub disconnect disconnect_event => [0.events];
    }

    pub fn translate_motion_event(&self, event: &X11Event) -> Result<Option<crate::gdk_event::GdkEvent>, GdkWindowError> {
        use crate::gdk_event::{GdkEvent, GdkEventPoint, GdkPointerEvent};
        let X11EventKind::Input(input) = &event.kind else { return Ok(None); };
        if input.kind != crate::x11::X11InputKind::Motion { return Ok(None); }
        self.live()?;
        if !self.accepts_event(event) || input.detail > X11_MOTION_HINT_DETAIL || (input.same_screen && input.root != self.0.screen_root) {
            return Err(wrong_reply());
        }
        let root_screen = self.0.display.native_screen(input.root).ok_or_else(wrong_display)?;
        let pointer = self.core_pointer()?;
        self.validate_core_pointer(pointer)?;
        let (local_scale, root_scale) = (self.get_scale_factor(), root_screen.get_root_scale_factor());
        Ok(Some(GdkEvent::native_motion(
            self,
            GdkPointerEvent {
                time: input.time_ms,
                position: GdkEventPoint { x: local_scale.physical_to_logical(i64::from(input.x)), y: local_scale.physical_to_logical(i64::from(input.y)) },
                root: GdkEventPoint { x: root_scale.physical_to_logical(i64::from(input.root_x)), y: root_scale.physical_to_logical(i64::from(input.root_y)) },
                state: u32::from(input.state),
                axes: None,
                device: Some(pointer.clone()),
            },
            input.detail == X11_MOTION_HINT_DETAIL,
            event.synthetic,
        )?))
    }

    pub(crate) fn translate_crossing_event(&self, event: &X11Event) -> Result<Option<crate::gdk_event::GdkEvent>, GdkWindowError> {
        use crate::gdk_event::{GdkCrossingMode, GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventWindow, GdkNotifyType, GdkPointerEvent};
        let X11EventKind::Crossing(crossing) = &event.kind else { return Ok(None); };
        self.live()?;
        if !self.accepts_event(event)
            || u32::from(crossing.mode) > GdkCrossingMode::Ungrab as u32
            || u32::from(crossing.detail) > GdkNotifyType::NonlinearVirtual as u32
            || (crossing.same_screen && crossing.root != self.0.screen_root)
        {
            return Err(wrong_reply());
        }
        let screen = self.0.display.native_screen(self.0.screen_root).ok_or_else(wrong_display)?;
        let root_screen = self.0.display.native_screen(crossing.root).ok_or_else(wrong_display)?;
        let pointer = self.core_pointer()?;
        self.validate_core_pointer(pointer)?;
        let dev_win = |id: u32| crate::gdk_device::GdkDeviceWindow::new(&self.get_display(), u64::from(id)).map_err(dev_err);
        let subwindow = if crossing.child == 0 { None } else { Some(dev_win(crossing.child)?) };
        let event_window = GdkEventWindow::new(
            dev_win(crossing.window)?, screen.identity(), Some(pointer.clone()),
            self.0.display.0.core_keyboard.clone(), X11_CONTEXT_MENU_MODIFIERS,
        ).map_err(event_err)?;
        let mut translated = GdkEvent::new(if crossing.entered { GdkEventType::EnterNotify } else { GdkEventType::LeaveNotify });
        translated.set_window(Some(event_window)).map_err(event_err)?;
        let (local_scale, root_scale) = (self.get_scale_factor(), root_screen.get_root_scale_factor());
        translated.set_payload(GdkEventPayload::Crossing {
            pointer: GdkPointerEvent {
                time: crossing.time_ms,
                position: GdkEventPoint { x: local_scale.physical_to_logical(i64::from(crossing.x)), y: local_scale.physical_to_logical(i64::from(crossing.y)) },
                root: GdkEventPoint { x: root_scale.physical_to_logical(i64::from(crossing.root_x)), y: root_scale.physical_to_logical(i64::from(crossing.root_y)) },
                state: u32::from(crossing.state),
                axes: None,
                device: Some(pointer.clone()),
            },
            subwindow,
            mode: u32::from(crossing.mode),
            detail: u32::from(crossing.detail),
            focus: crossing.focus,
        }).map_err(event_err)?;
        translated.set_device(Some(pointer.clone())).map_err(event_err)?;
        translated.set_send_event(event.synthetic);
        Ok(Some(translated))
    }

    fn accepts_event(&self, event: &X11Event) -> bool {
        let id = self.native_window().id();
        match &event.kind {
            X11EventKind::Input(i) => i.window == id,
            X11EventKind::Crossing(c) => c.window == id,
            X11EventKind::PropertyChanged { window, .. }
            | X11EventKind::Destroy { window, .. }
            | X11EventKind::Map { window, .. }
            | X11EventKind::Unmap { window, .. }
            | X11EventKind::Configure { window, .. }
            | X11EventKind::Reparent { window, .. }
            | X11EventKind::Expose { window, .. }
            | X11EventKind::Focus { window, .. }
            | X11EventKind::ClientMessage { window, .. } => *window == id,
            X11EventKind::Damage(d) => d.drawable == id,
            X11EventKind::CloseRequested { window, .. } | X11EventKind::TakeFocusRequested { window, .. } => window.id() == id,
            X11EventKind::SelectionCleared { owner_window, .. } => *owner_window == id,
            X11EventKind::SelectionRequested(r) => r.owner_window == id,
            X11EventKind::SelectionNotified(r) => r.requestor_window == id,
            X11EventKind::SelectionOwnerChanged(c) => c.is_for(self.native_window()),
            _ => true,
        }
    }

    pub(crate) fn filter_native_event(&self, event: X11Event, serial: Option<crate::x11::X11EventSerial>) -> Result<Option<X11Event>, GdkWindowError> {
        self.live()?;
        if !self.accepts_event(&event) { return Err(wrong_reply()); }
        if let Some(pointer) = self.0.display.0.core_pointer.as_ref() {
            pointer.observe_x11_event(&event).map_err(dev_err)?;
        }
        let structural = matches!(event.kind, X11EventKind::Map { .. } | X11EventKind::Unmap { .. } | X11EventKind::Configure { .. } | X11EventKind::Reparent { .. } | X11EventKind::Destroy { .. });
        if !event.synthetic && structural { Self::queue_parent_pass_through(self.logical_parent_window()); }
        let destroyed = !event.synthetic && matches!(event.kind, X11EventKind::Destroy { .. });
        let mut swallowed = false;
        match &event.kind {
            X11EventKind::Expose { x, y, width, height, .. } => {
                let sequence = serial.filter(|s| !event.synthetic && s.is_for_window(self.native_window())).map(|s| s.sequence());
                if self.already_uploaded(sequence) { return Ok(None); }
                let rect = PixelRect::new(i64::from(*x), i64::from(*y), u32::from(*width), u32::from(*height)).map_err(|_| coord_range())?;
                let region = GdkWindowRegion::new([rect]);
                swallowed = self.0.raster.freeze.get() != 0 || self.toplevel_updates_frozen()?;
                if !swallowed && self.0.raster.active.get().is_some() && self.accepts_invalidation(&region)? {
                    self.0.raster.exposed.borrow_mut().push((rect, sequence));
                } else if swallowed {
                    self.render_exposed(&region)?;
                } else {
                    self.answer_exposed(&region)?;
                }
            }
            X11EventKind::Damage(d) => {
                let current = self.0.composite.snapshot();
                if current.enabled && current.damage == Some(d.damage) { self.invalidate_composite_parent()?; }
            }
            X11EventKind::Configure { geometry, .. } => {
                if !event.synthetic {
                    self.0.raster.last_configured.set(None);
                    self.observe_raster_size(geometry.width, geometry.height);
                }
                if self.0.raster.surface.borrow().is_none() && self.0.raster.backing_dimensions.get().is_none() {
                    self.0.raster.full_damage.set(true);
                }
            }
            X11EventKind::Map { .. } | X11EventKind::Unmap { .. } if !event.synthetic && self.is_toplevel_kind() => {
                self.set_map_frozen(matches!(event.kind, X11EventKind::Unmap { .. }))?;
            }
            X11EventKind::Reparent { parent, .. } if !event.synthetic => {
                self.0.raster.last_configured.set(None);
                self.0.native_parent.set(Some(*parent));
                self.0.raster.full_damage.set(true);
            }
            _ => {}
        }
        let frame = GdkWindowFilterEvent { event, user_data: self.get_user_data() };
        let filtered = self.0.filters.emit_first_some(&frame);
        if destroyed {
            self.0.native_retirement_queued.set(true);
            self.retire_logical_subtree();
        }
        let passed = match filtered {
            Some(GdkWindowFilterResult::Remove) => return Ok(None),
            _ if swallowed => return Ok(None),
            Some(GdkWindowFilterResult::Translate(ev)) => ev,
            _ => frame.event,
        };
        self.0.events.emit(&passed);
        Ok(Some(passed))
    }
}

#[inline] fn x11_err<E: std::fmt::Debug>(e: E) -> GdkWindowError { wmsg(ErrorKind::Native, format!("gdk window: native: {:?}", e)) }
#[inline] fn event_err<E: std::fmt::Debug>(e: E) -> GdkWindowError { wmsg(ErrorKind::InvalidArgument, format!("gdk window: event: {:?}", e)) }
#[inline] fn cursor_err<E: std::fmt::Debug>(e: E) -> GdkWindowError { wmsg(ErrorKind::Native, format!("gdk window: cursor native: {:?}", Rc::new(e))) }

fn predict_presentation(clock: &crate::frame_pacing::GdkFrameClock) {
    let Some(timings) = clock.get_current_timings() else { return };
    let frame_time = timings.get_frame_time();
    let info = clock.get_refresh_info(frame_time);
    let interval = info.refresh_interval_us;
    let slept = clock.slept_before_frame();
    let mut predicted = info.predicted_presentation_time_us;
    if predicted != 0 {
        if slept || predicted < frame_time.saturating_add(interval / 2) {
            predicted = predicted.saturating_add(interval);
        }
    } else {
        predicted = frame_time.saturating_add(interval);
        if slept { predicted = predicted.saturating_add(interval / 2); }
    }
    let _ = clock.set_prediction(&timings, predicted);
}

fn scaled_native(scale: ScaleFactor, logical: f64) -> f64 {
    logical * f64::from(scale.numerator()) / f64::from(scale.denominator())
}

fn native_coordinate(scale: ScaleFactor, logical: f64) -> Result<i16, GdkWindowError> {
    let v = scaled_native(scale, logical).round();
    if !v.is_finite() || v < f64::from(i16::MIN) || v > f64::from(i16::MAX) { Err(coord_range()) } else { Ok(v as i16) }
}

fn native_extent(scale: ScaleFactor, logical: f64) -> Result<u16, GdkWindowError> {
    let v = scaled_native(scale, logical).round();
    if !v.is_finite() || v < 1.0 || v > f64::from(u16::MAX) { Err(coord_range()) } else { Ok(v as u16) }
}

fn native_size(scale: ScaleFactor, logical: f64) -> Result<u16, GdkWindowError> {
    native_extent(scale, if logical < 1.0 { 1.0 } else { logical })
}

fn native_root_coordinate(scale: ScaleFactor, logical: f64) -> Result<i32, GdkWindowError> {
    let v = scaled_native(scale, logical).round();
    if !v.is_finite() || v < f64::from(i32::MIN) || v > f64::from(i32::MAX) { Err(coord_range()) } else { Ok(v as i32) }
}

const WINDOW_CARDINAL_ATOM: u32 = 6;
const WINDOW_ATOM_ATOM: u32 = 4;
const WINDOW_WM_HINTS_ATOM: u32 = 35;
const WINDOW_NATIVE_WINDOW_ATOM: u32 = 33;
const WINDOW_WM_SIZE_HINTS_ATOM: u32 = 41;
const WINDOW_HINT_WORD_BYTES: usize = 4;
const WINDOW_WM_HINTS_WORDS: usize = 9;
const WINDOW_MOTIF_HINTS_WORDS: usize = 5;
const WINDOW_WM_INPUT_FLAG: u32 = 1;
const WINDOW_WM_INITIAL_STATE_FLAG: u32 = 1 << 1;
const WINDOW_WM_GROUP_FLAG: u32 = 1 << 6;
const WINDOW_WM_INPUT_INDEX: usize = 1;
const WINDOW_WM_INITIAL_STATE_INDEX: usize = 2;
const WINDOW_WM_GROUP_INDEX: usize = 8;
const WINDOW_WM_WITHDRAWN_STATE: u32 = 0;
const WINDOW_WM_NORMAL_STATE: u32 = 1;
const WINDOW_WM_ICONIC_STATE: u32 = 3;
const WINDOW_MOTIF_FUNCTIONS_FLAG: u32 = 1;
const WINDOW_MOTIF_DECORATIONS_FLAG: u32 = 1 << 1;
const WINDOW_MOTIF_FUNCTIONS_INDEX: usize = 1;
const WINDOW_MOTIF_DECORATIONS_INDEX: usize = 2;
const WINDOW_MOTIF_ALL_DECORATIONS: u32 = 1;
const WINDOW_MOTIF_ALL_FUNCTIONS: u32 = 1;
const WINDOW_MOTIF_CLOSE_FUNCTION: u32 = 1 << 5;
const WINDOW_OPACITY_MAXIMUM: f64 = u32::MAX as f64;
const WINDOW_ICON_ALPHA_SHIFT: u32 = 24;
const WINDOW_ICON_RED_SHIFT: u32 = 16;
const WINDOW_ICON_GREEN_SHIFT: u32 = 8;
const WINDOW_ALL_DESKTOPS: u32 = u32::MAX;
const WINDOW_FRAME_EXTENT_WORDS: usize = 4;
const WINDOW_ALPHA_SCALE: f64 = u8::MAX as f64;
const WINDOW_WM_STATE_WORDS: usize = 2;
const WINDOW_HIDDEN_STATE_ATOM: &[u8] = b"_NET_WM_STATE_HIDDEN";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkWindowTypeHint {
    Normal, Dialog, Menu, Toolbar, Splashscreen, Utility, Dock, Desktop,
    DropdownMenu, PopupMenu, Tooltip, Notification, Combo, Dnd,
}

impl GdkWindowTypeHint {
    const ALL: [Self; 14] = [
        Self::Normal, Self::Dialog, Self::Menu, Self::Toolbar, Self::Splashscreen,
        Self::Utility, Self::Dock, Self::Desktop, Self::DropdownMenu, Self::PopupMenu,
        Self::Tooltip, Self::Notification, Self::Combo, Self::Dnd,
    ];

    fn name(self) -> &'static [u8] {
        match self {
            Self::Normal => b"_NET_WM_WINDOW_TYPE_NORMAL",
            Self::Dialog => b"_NET_WM_WINDOW_TYPE_DIALOG",
            Self::Menu => b"_NET_WM_WINDOW_TYPE_MENU",
            Self::Toolbar => b"_NET_WM_WINDOW_TYPE_TOOLBAR",
            Self::Splashscreen => b"_NET_WM_WINDOW_TYPE_SPLASH",
            Self::Utility => b"_NET_WM_WINDOW_TYPE_UTILITY",
            Self::Dock => b"_NET_WM_WINDOW_TYPE_DOCK",
            Self::Desktop => b"_NET_WM_WINDOW_TYPE_DESKTOP",
            Self::DropdownMenu => b"_NET_WM_WINDOW_TYPE_DROPDOWN_MENU",
            Self::PopupMenu => b"_NET_WM_WINDOW_TYPE_POPUP_MENU",
            Self::Tooltip => b"_NET_WM_WINDOW_TYPE_TOOLTIP",
            Self::Notification => b"_NET_WM_WINDOW_TYPE_NOTIFICATION",
            Self::Combo => b"_NET_WM_WINDOW_TYPE_COMBO",
            Self::Dnd => b"_NET_WM_WINDOW_TYPE_DND",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum GdkFullscreenMode { #[default] CurrentMonitor, AllMonitors }

fn native_hint_name(name: &[u8]) -> Result<crate::x11::X11AtomName, GdkWindowError> {
    crate::x11::X11AtomName::new(name.to_vec()).map_err(x11_err)
}

fn property_bytes(property: Option<crate::x11::X11PropertyReply>, format: u8, expected_type: Option<u32>) -> Result<Option<Vec<u8>>, GdkWindowError> {
    let Some(property) = property else { return Ok(None); };
    let Some(kind) = property.property_type else { return Ok(None); };
    if property.format != format || property.bytes_after != 0 || expected_type.is_some_and(|e| kind.id() != e) {
        return Err(wrong_reply());
    }
    Ok(Some(property.data.ok_or_else(wrong_reply)?.encoded().to_vec()))
}

fn property_words(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(WINDOW_HINT_WORD_BYTES).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect()
}

impl GdkWindow {
    async fn atom(&self, name: &[u8], only_if_exists: bool) -> Result<Option<crate::x11::X11Atom>, GdkWindowError> {
        match self.execute(X11Operation::InternAtom { name: native_hint_name(name)?, only_if_exists }).await? {
            X11OperationResult::AtomInterned(a) => Ok(a),
            _ => Err(wrong_reply()),
        }
    }

    async fn read_property(&self, window: Option<X11PeerWindow>, name: &[u8]) -> Result<Option<crate::x11::X11PropertyReply>, GdkWindowError> {
        match self.execute(X11Operation::Desktop(X11DesktopOperation::ReadProperty { window, name: native_hint_name(name)? })).await? {
            X11OperationResult::Desktop(X11DesktopResult::Property(v)) => Ok(v),
            _ => Err(wrong_reply()),
        }
    }

    async fn read_native_property(&self, name: &[u8]) -> Result<Option<crate::x11::X11PropertyReply>, GdkWindowError> {
        self.read_property(Some(self.native_window().as_peer()), name).await
    }

    async fn property_data(&self, name: &[u8], format: u8, expected_type: Option<u32>) -> Result<Option<Vec<u8>>, GdkWindowError> {
        property_bytes(self.read_native_property(name).await?, format, expected_type)
    }

    async fn words(&self, name: &[u8], expected_type: u32) -> Result<Option<Vec<u32>>, GdkWindowError> {
        Ok(self.property_data(name, 32, Some(expected_type)).await?.as_deref().map(property_words))
    }

    async fn root_word(&self, name: &[u8], expected_type: u32) -> Result<Option<u32>, GdkWindowError> {
        match property_bytes(self.read_property(None, name).await?, 32, Some(expected_type))? {
            None => Ok(None),
            Some(bytes) if bytes.len() == WINDOW_HINT_WORD_BYTES => Ok(property_words(&bytes).first().copied()),
            Some(_) => Err(wrong_reply()),
        }
    }

    async fn text_property(&self, name: &[u8]) -> Result<Option<String>, GdkWindowError> {
        let Some(bytes) = self.property_data(name, 8, None).await? else { return Ok(None); };
        String::from_utf8(bytes).map(Some).map_err(|_| wrong_reply())
    }

    async fn hint(&self, operation: X11WindowHintOperation) -> Result<(), GdkWindowError> {
        match self.execute(X11Operation::WindowHint { window: self.native_window(), operation }).await? {
            X11OperationResult::WindowHintSet => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    async fn replace_hint(&self, name: &[u8], property_type: &[u8], data: crate::x11::X11PropertyData) -> Result<(), GdkWindowError> {
        self.hint(X11WindowHintOperation::Replace { name: native_hint_name(name)?, property_type: native_hint_name(property_type)?, data }).await
    }

    async fn delete_hint(&self, name: &[u8]) -> Result<(), GdkWindowError> {
        self.hint(X11WindowHintOperation::Delete { name: native_hint_name(name)? }).await
    }

    async fn replace_words(&self, name: &[u8], property_type: &[u8], words: Vec<u32>) -> Result<(), GdkWindowError> {
        let data = crate::x11::X11PropertyData::from_words(words).map_err(x11_err)?;
        self.replace_hint(name, property_type, data).await
    }

    async fn set_text_hint(&self, name: &[u8], property_type: &[u8], value: Option<&str>) -> Result<(), GdkWindowError> {
        let Some(value) = value else { return self.delete_hint(name).await; };
        if value.contains('\0') { return Err(coord_range()); }
        let data = crate::x11::X11PropertyData::from_bytes(value.as_bytes().to_vec()).map_err(x11_err)?;
        self.replace_hint(name, property_type, data).await
    }

    async fn edit_words(&self, name: &[u8], minimum_words: usize, edits: Vec<(usize, u32)>, flags: u32, clear_flags: u32) -> Result<(), GdkWindowError> {
        self.hint(X11WindowHintOperation::EditWords {
            name: native_hint_name(name)?,
            property_type: native_hint_name(name)?,
            minimum_words,
            edits,
            flags,
            clear_flags,
        }).await
    }

    async fn edit_wm_hints(&self, edits: Vec<(usize, u32)>, flags: u32, clear_flags: u32) -> Result<(), GdkWindowError> {
        self.edit_words(b"WM_HINTS", WINDOW_WM_HINTS_WORDS, edits, flags, clear_flags).await
    }

    async fn motif_hints(&self) -> Result<Option<Vec<u32>>, GdkWindowError> {
        let Some(pt) = self.atom(b"_MOTIF_WM_HINTS", true).await? else { return Ok(None); };
        let words = self.words(b"_MOTIF_WM_HINTS", pt.id()).await?;
        if words.as_ref().is_some_and(|w| w.len() < WINDOW_MOTIF_HINTS_WORDS) { return Err(wrong_reply()); }
        Ok(words)
    }

    pub async fn set_accept_focus(&self, accept_focus: bool) -> Result<(), GdkWindowError> {
        match self.execute(X11Operation::ConfigureAcceptFocus { window: self.native_window(), accept_focus }).await? {
            X11OperationResult::AcceptFocusSet(_) => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    pub(crate) async fn get_accept_focus(&self) -> Result<bool, GdkWindowError> {
        let Some(words) = self.words(b"WM_HINTS", WINDOW_WM_HINTS_ATOM).await? else { return Ok(true); };
        if words.len() < WINDOW_WM_HINTS_WORDS { return Err(wrong_reply()); }
        Ok(words[0] & WINDOW_WM_INPUT_FLAG == 0 || words[WINDOW_WM_INPUT_INDEX] != 0)
    }

    async fn set_decorations(&self, decorations: u32) -> Result<(), GdkWindowError> {
        self.edit_words(b"_MOTIF_WM_HINTS", WINDOW_MOTIF_HINTS_WORDS, vec![(WINDOW_MOTIF_DECORATIONS_INDEX, decorations)], WINDOW_MOTIF_DECORATIONS_FLAG, 0).await
    }

    async fn get_decorations(&self) -> Result<Option<u32>, GdkWindowError> {
        Ok(self.motif_hints().await?.and_then(|w| (w[0] & WINDOW_MOTIF_DECORATIONS_FLAG != 0).then_some(w[WINDOW_MOTIF_DECORATIONS_INDEX])))
    }

    pub async fn set_type_hint(&self, hint: GdkWindowTypeHint) -> Result<(), GdkWindowError> {
        let atom = self.atom(hint.name(), false).await?.ok_or_else(wrong_reply)?;
        self.replace_words(b"_NET_WM_WINDOW_TYPE", b"ATOM", vec![atom.id()]).await
    }

    pub(crate) async fn get_type_hint(&self) -> Result<GdkWindowTypeHint, GdkWindowError> {
        let Some(words) = self.words(b"_NET_WM_WINDOW_TYPE", WINDOW_ATOM_ATOM).await? else { return Ok(GdkWindowTypeHint::Normal); };
        for word in words {
            for hint in GdkWindowTypeHint::ALL {
                if self.atom(hint.name(), true).await?.is_some_and(|a| a.id() == word) { return Ok(hint); }
            }
        }
        Ok(GdkWindowTypeHint::Normal)
    }

    async fn has_state_atoms(&self, names: &[&[u8]]) -> Result<bool, GdkWindowError> {
        let Some(words) = self.words(b"_NET_WM_STATE", WINDOW_ATOM_ATOM).await? else { return Ok(false); };
        for name in names {
            if !self.atom(name, true).await?.is_some_and(|a| words.contains(&a.id())) { return Ok(false); }
        }
        Ok(true)
    }

    pub(crate) async fn state_hint(&self, state: X11WmStateHint) -> Result<bool, GdkWindowError> {
        self.has_state_atoms(&[state.atom_name()]).await
    }

    pub(crate) fn is_logically_mapped(&self) -> bool { self.0.state_flags.get() & GDK_WINDOW_STATE_WITHDRAWN == 0 }

    fn wm_managed_type(&self) -> Result<(), GdkWindowError> {
        self.live()?;
        if self.0.window_type.get() == GdkNativeWindowType::Child { return Err(wrong_type()); }
        Ok(())
    }

    fn synthesize_client_state(&self, unset: u32, set: u32) -> Result<(), GdkWindowError> {
        if let Some(queues) = self.0.display.native_desktop().and_then(|d| d.bound_event_queues()) {
            return queues.synthesize_window_state(self, unset, set);
        }
        let before = self.0.state_flags.get();
        let after = (before | set) & !unset;
        if after != before { self.commit_synthesized_state(after, before); }
        Ok(())
    }

    async fn change_state(&self, state: X11WmStateHint, enabled: bool, flag: u32) -> Result<bool, GdkWindowError> {
        self.wm_managed_type()?;
        if self.is_logically_mapped() {
            self.advise(X11WindowControl::State { state, enabled }).await?;
            return Ok(true);
        }
        let (unset, set) = if enabled { (0, flag) } else { (flag, 0) };
        self.synthesize_client_state(unset, set)?;
        Ok(false)
    }

    async fn set_state_hint(&self, state: X11WmStateHint, enabled: bool) -> Result<(), GdkWindowError> {
        let hints = &self.0.toplevel_hints;
        let (cached, flag) = match state {
            X11WmStateHint::Modal => (Some(&hints.modal), 0),
            X11WmStateHint::SkipTaskbar => (Some(&hints.skip_taskbar), 0),
            X11WmStateHint::SkipPager => (Some(&hints.skip_pager), 0),
            X11WmStateHint::Sticky => (None, GDK_WINDOW_STATE_STICKY),
            X11WmStateHint::Fullscreen => (None, GDK_WINDOW_STATE_FULLSCREEN),
            X11WmStateHint::Above => (None, GDK_WINDOW_STATE_ABOVE),
            X11WmStateHint::Below => (None, GDK_WINDOW_STATE_BELOW),
            X11WmStateHint::DemandsAttention | X11WmStateHint::MaximizedVertical | X11WmStateHint::MaximizedHorizontal => (None, 0),
        };
        self.wm_managed_type()?;
        match cached {
            Some(c) => c.set(enabled),
            None if flag == 0 && !self.is_logically_mapped() => {
                return self.hint(X11WindowHintOperation::EditAtoms {
                    name: native_hint_name(b"_NET_WM_STATE")?,
                    atom: native_hint_name(state.atom_name())?,
                    enabled,
                }).await;
            }
            None => {}
        }
        self.change_state(state, enabled, flag).await.map(drop)
    }

    pub(crate) async fn get_modal_hint(&self) -> Result<bool, GdkWindowError> { self.live()?; Ok(self.0.toplevel_hints.modal.get()) }
    pub(crate) async fn set_modal_hint(&self, value: bool) -> Result<(), GdkWindowError> { self.set_state_hint(X11WmStateHint::Modal, value).await }
    pub async fn set_keep_above(&self, value: bool) -> Result<(), GdkWindowError> {
        if value { self.set_state_hint(X11WmStateHint::Below, false).await?; }
        self.set_state_hint(X11WmStateHint::Above, value).await
    }

    pub async fn set_skip_taskbar_hint(&self, value: bool) -> Result<(), GdkWindowError> { self.set_state_hint(X11WmStateHint::SkipTaskbar, value).await }
    pub async fn set_skip_pager_hint(&self, value: bool) -> Result<(), GdkWindowError> { self.set_state_hint(X11WmStateHint::SkipPager, value).await }

    pub async fn fullscreen(&self) -> Result<(), GdkWindowError> {
        self.set_state_hint(X11WmStateHint::Fullscreen, true).await?;
        if self.get_fullscreen_mode() == GdkFullscreenMode::AllMonitors && self.is_logically_mapped() {
            self.apply_fullscreen_mode().await?;
        }
        Ok(())
    }

    async fn publish_initial_hints(&self) -> Result<(), GdkWindowError> {
        let flags = self.0.state_flags.get();
        let hints = &self.0.toplevel_hints;
        let mut names: Vec<&[u8]> = Vec::new();
        if flags & GDK_WINDOW_STATE_MAXIMIZED != 0 {
            names.push(X11WmStateHint::MaximizedVertical.atom_name());
            names.push(X11WmStateHint::MaximizedHorizontal.atom_name());
        }
        for (on, state) in [
            (flags & GDK_WINDOW_STATE_ABOVE != 0, X11WmStateHint::Above),
            (flags & GDK_WINDOW_STATE_BELOW != 0, X11WmStateHint::Below),
            (flags & GDK_WINDOW_STATE_STICKY != 0, X11WmStateHint::Sticky),
            (flags & GDK_WINDOW_STATE_FULLSCREEN != 0, X11WmStateHint::Fullscreen),
            (hints.modal.get(), X11WmStateHint::Modal),
            (hints.skip_taskbar.get(), X11WmStateHint::SkipTaskbar),
            (hints.skip_pager.get(), X11WmStateHint::SkipPager),
        ] {
            if on { names.push(state.atom_name()); }
        }
        let iconified = flags & GDK_WINDOW_STATE_ICONIFIED != 0;
        if iconified { names.push(WINDOW_HIDDEN_STATE_ATOM); }
        self.set_initial_iconic(iconified).await?;
        let input = u32::from(self.get_accept_focus().await?);
        self.edit_wm_hints(vec![(WINDOW_WM_INPUT_INDEX, input)], WINDOW_WM_INPUT_FLAG, 0).await?;
        if names.is_empty() {
            self.delete_hint(b"_NET_WM_STATE").await?;
        } else {
            let mut atoms = Vec::with_capacity(names.len());
            for name in names {
                atoms.push(self.atom(name, false).await?.ok_or_else(wrong_reply)?.id());
            }
            self.replace_words(b"_NET_WM_STATE", b"ATOM", atoms).await?;
        }
        if flags & GDK_WINDOW_STATE_STICKY != 0 {
            self.replace_words(b"_NET_WM_DESKTOP", b"CARDINAL", vec![WINDOW_ALL_DESKTOPS]).await
        } else {
            self.delete_hint(b"_NET_WM_DESKTOP").await
        }
    }

    fn get_fullscreen_mode(&self) -> GdkFullscreenMode { self.0.fullscreen_mode.get() }

    async fn set_fullscreen_mode(&self, mode: GdkFullscreenMode) -> Result<(), GdkWindowError> {
        self.live()?;
        if self.0.fullscreen_mode.replace(mode) != mode { self.apply_fullscreen_mode().await?; }
        Ok(())
    }

    async fn apply_fullscreen_mode(&self) -> Result<(), GdkWindowError> {
        self.live()?;
        if self.0.window_type.get() != GdkNativeWindowType::Toplevel {
            return Err(werr(ErrorKind::Unsupported, "gdk window: unsupported visual"));
        }
        if !self.is_logically_mapped() { return Ok(()); }
        let edges = match self.get_fullscreen_mode() {
            GdkFullscreenMode::CurrentMonitor => [u32::MAX; 4],
            GdkFullscreenMode::AllMonitors => {
                let X11NativeDesktopResult::XineramaScreens(screens) = self.shape_operation(X11NativeDesktopOperation::XineramaScreens { window: self.native_window() }).await? else {
                    return Err(wrong_reply());
                };
                let edge = |key: fn(&PixelRect) -> i64, max: bool| {
                    let best = if max { screens.iter().enumerate().rev().max_by_key(|(_, r)| key(r)) } else { screens.iter().enumerate().min_by_key(|(_, r)| key(r)) };
                    best.map(|(i, _)| i as u32).ok_or_else(|| werr(ErrorKind::InvalidArgument, "gdk window: invalid monitor"))
                };
                [edge(|r| r.y(), false)?, edge(|r| r.bottom(), true)?, edge(|r| r.x(), false)?, edge(|r| r.right(), true)?]
            }
        };
        self.advise(X11WindowControl::FullscreenMonitors { edges }).await
    }

    pub async fn fullscreen_on_monitor(&self, screen: &GdkNativeScreen, index: usize) -> Result<(), GdkWindowError> {
        self.live()?;
        let bad_mon = || werr(ErrorKind::InvalidArgument, "gdk window: invalid monitor");
        if screen.get_display() != self.0.display.display() || self.0.window_type.get() != GdkNativeWindowType::Toplevel {
            return Err(bad_mon());
        }
        let monitor = screen.get_monitor(index).filter(|m| m.is_valid()).ok_or_else(bad_mon)?;
        let bounds = monitor.snapshot().native_bounds;
        if self.get_geometry().await?.native.root != screen.get_root_window() { return Err(bad_mon()); }
        let scale = self.get_scale_factor();
        self.move_window(scale.physical_to_logical(bounds.x()), scale.physical_to_logical(bounds.y())).await?;
        self.set_fullscreen_mode(GdkFullscreenMode::CurrentMonitor).await?;
        self.set_state_hint(X11WmStateHint::Fullscreen, true).await
    }

    pub(crate) async fn unfullscreen(&self) -> Result<(), GdkWindowError> { self.set_state_hint(X11WmStateHint::Fullscreen, false).await }

    pub async fn stick(&self) -> Result<(), GdkWindowError> {
        if !self.change_state(X11WmStateHint::Sticky, true, GDK_WINDOW_STATE_STICKY).await? { return Ok(()); }
        self.advise(X11WindowControl::Desktop { desktop: WINDOW_ALL_DESKTOPS }).await
    }

    pub async fn set_role(&self, value: Option<&str>) -> Result<(), GdkWindowError> { self.set_text_hint(b"WM_WINDOW_ROLE", b"STRING", value).await }
    pub async fn set_startup_id(&self, value: Option<&str>) -> Result<(), GdkWindowError> { self.set_text_hint(b"_NET_STARTUP_ID", b"UTF8_STRING", value).await }

    pub async fn set_icon_name(&self, value: Option<&str>) -> Result<(), GdkWindowError> {
        if value.is_some_and(|t| t.contains('\0')) { return Err(coord_range()); }
        self.live()?;
        self.0.toplevel_hints.icon_name_set.set(value.is_some());
        self.publish_icon_name(value).await
    }

    async fn publish_icon_name(&self, value: Option<&str>) -> Result<(), GdkWindowError> {
        self.set_text_hint(b"_NET_WM_ICON_NAME", b"UTF8_STRING", value).await?;
        match value {
            None => self.delete_hint(b"WM_ICON_NAME").await,
            Some(text) => self.set_text_property(b"WM_ICON_NAME", text).await,
        }
    }

    pub async fn set_opacity(&self, value: f64) -> Result<(), GdkWindowError> {
        if !value.is_finite() { return Err(coord_range()); }
        let value = value.clamp(0.0, 1.0);
        if value == 1.0 { return self.delete_hint(b"_NET_WM_WINDOW_OPACITY").await; }
        self.replace_words(b"_NET_WM_WINDOW_OPACITY", b"CARDINAL", vec![(value * WINDOW_OPACITY_MAXIMUM) as u32]).await
    }

    pub async fn opacity(&self) -> Result<f64, GdkWindowError> {
        Ok(self.words(b"_NET_WM_WINDOW_OPACITY", WINDOW_CARDINAL_ATOM).await?
            .and_then(|w| w.first().copied())
            .map_or(1.0, |v| f64::from(v) / WINDOW_OPACITY_MAXIMUM))
    }

    pub(crate) async fn set_icon_list(&self, images: &[std::sync::Arc<crate::image::ImagePixels>]) -> Result<(), GdkWindowError> {
        if images.is_empty() { return self.delete_hint(b"_NET_WM_ICON").await; }
        let mut words = Vec::new();
        for image in images {
            words.extend([image.dimensions().width(), image.dimensions().height()]);
            for pixel in image.surface().pixels() {
                let unit = |c: u8| f64::from(c) / WINDOW_ALPHA_SCALE;
                let color = crate::color::ProfiledColor::new([unit(pixel.red), unit(pixel.green), unit(pixel.blue)], unit(pixel.alpha), image.profile())
                    .map_err(|_| coord_range())?.convert(crate::color::RgbProfile::Srgb).color.to_pixel();
                words.push((u32::from(color.alpha) << WINDOW_ICON_ALPHA_SHIFT) | (u32::from(color.red) << WINDOW_ICON_RED_SHIFT) | (u32::from(color.green) << WINDOW_ICON_GREEN_SHIFT) | u32::from(color.blue));
            }
        }
        self.replace_words(b"_NET_WM_ICON", b"CARDINAL", words).await
    }

    pub async fn set_transient_for(&self, parent: Option<&GdkWindow>) -> Result<(), GdkWindowError> {
        match parent {
            Some(parent) => {
                self.same_display(parent)?;
                parent.live()?;
                self.replace_words(b"WM_TRANSIENT_FOR", b"WINDOW", vec![parent.native_window().id()]).await
            }
            None => self.delete_hint(b"WM_TRANSIENT_FOR").await,
        }
    }

    async fn set_native_group(&self, group: &GdkWindow) -> Result<(), GdkWindowError> {
        self.same_display(group)?;
        group.live()?;
        self.edit_wm_hints(vec![(WINDOW_WM_GROUP_INDEX, group.native_window().id())], WINDOW_WM_GROUP_FLAG, 0).await
    }

    async fn set_initial_iconic(&self, iconic: bool) -> Result<(), GdkWindowError> {
        let state = if iconic { WINDOW_WM_ICONIC_STATE } else { WINDOW_WM_NORMAL_STATE };
        self.edit_wm_hints(vec![(WINDOW_WM_INITIAL_STATE_INDEX, state)], WINDOW_WM_INITIAL_STATE_FLAG, 0).await
    }

    pub async fn set_focus_on_map(&self, value: bool) -> Result<(), GdkWindowError> {
        if self.0.focus_on_map.replace(value) != value { self.synchronize_focus_on_map().await?; }
        Ok(())
    }

    async fn synchronize_focus_on_map(&self) -> Result<(), GdkWindowError> {
        if self.0.focus_on_map.get() || self.is_destroyed()
            || !matches!(self.0.window_type.get(), GdkNativeWindowType::Toplevel | GdkNativeWindowType::Foreign)
        {
            return Ok(());
        }
        self.set_user_time(X11FocusTime::current_time()).await
    }

    pub(crate) async fn set_user_time(&self, time: X11FocusTime) -> Result<(), GdkWindowError> {
        let words = vec![time.value()];
        if let Some(window) = self.0.user_time_window.get()
            && self.window_manager_supports(b"_NET_WM_USER_TIME_WINDOW").await? {
                return self.change_words_on(window, b"_NET_WM_USER_TIME", b"CARDINAL", words).await;
            }
        self.replace_words(b"_NET_WM_USER_TIME", b"CARDINAL", words).await
    }

    async fn create_user_time_window(&self) -> Result<(), GdkWindowError> {
        let geometry = X11WindowGeometry { x: USER_TIME_WINDOW_ORIGIN, y: USER_TIME_WINDOW_ORIGIN, width: USER_TIME_WINDOW_EDGE, height: USER_TIME_WINDOW_EDGE };
        let events = X11EventMask::from_bits(0).map_err(x11_err)?;
        let window = match self.execute(X11Operation::CreateChildInput { parent: self.native_window(), geometry, events }).await? {
            X11OperationResult::ChildWindowCreated { window, .. } | X11OperationResult::InputWindowCreated { window, .. } => window,
            _ => return Err(wrong_reply()),
        };
        self.0.user_time_window.set(Some(window));
        match self.execute(X11Operation::Map(window)).await? {
            X11OperationResult::Mapped(_) => {}
            _ => return Err(wrong_reply()),
        }
        self.replace_words(b"_NET_WM_USER_TIME_WINDOW", b"WINDOW", vec![window.id()]).await
    }

    async fn change_words_on(&self, window: X11Window, name: &[u8], property_type: &[u8], words: Vec<u32>) -> Result<(), GdkWindowError> {
        let (Some(property), Some(property_type)) = (self.atom(name, false).await?, self.atom(property_type, false).await?) else {
            return Err(wrong_reply());
        };
        let data = crate::x11::X11PropertyData::from_words(words).map_err(x11_err)?;
        match self.execute(X11Operation::ChangeProperty { window, property, property_type, data }).await? {
            X11OperationResult::PropertyChanged(_) => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    pub(crate) async fn begin_resize_drag(&self, direction: crate::x11::X11ResizeEdge, button: u8, root_x: f64, root_y: f64, time: X11FocusTime) -> Result<(), GdkWindowError> {
        let pointer = self.core_pointer()?.clone();
        self.wm_managed_type()?;
        let scale = self.get_root_scale_factor();
        let action = X11WindowControl::Resize { direction, button, root_x: native_root_coordinate(scale, root_x)?, root_y: native_root_coordinate(scale, root_y)?, time };
        if self.control(action).await? { return Ok(()); }
        self.emulate_move_resize(&pointer, Some(direction), button, root_x, root_y).await
    }

    pub async fn get_frame_extents(&self) -> Result<crate::geometry::LogicalRect, GdkWindowError> {
        let geometry = self.get_geometry().await?;
        let scale = self.get_root_scale_factor();
        let bounds = if let Some(words) = self.words(b"_NET_FRAME_EXTENTS", WINDOW_CARDINAL_ATOM).await? {
            if words.len() != WINDOW_FRAME_EXTENT_WORDS { return Err(wrong_reply()); }
            let origin = self.get_origin().await?;
            let [left, right, top, bottom] = [words[0], words[1], words[2], words[3]];
            let extent = |base: u16, a: u32, b: u32| u32::from(base).checked_add(a).and_then(|v| v.checked_add(b)).ok_or_else(coord_range);
            PixelRect::new(
                i64::from(native_root_coordinate(scale, origin.x)?) - i64::from(left),
                i64::from(native_root_coordinate(scale, origin.y)?) - i64::from(top),
                extent(geometry.native.geometry.width, left, right)?,
                extent(geometry.native.geometry.height, top, bottom)?,
            )
        } else {
            let display = &self.0.display;
            let mut peer = geometry.native.window;
            let mut obs = geometry.native;
            let mut seen = std::collections::BTreeSet::new();
            loop {
                if !seen.insert(peer.id()) { return Err(wrong_reply()); }
                let tree = display.peer_tree(peer).await?;
                match tree.parent { Some(p) if p != tree.root => peer = p, _ => break }
                obs = display.peer_geometry(peer).await?;
            }
            let b = u32::from(obs.border_width) * 2;
            PixelRect::new(i64::from(obs.geometry.x), i64::from(obs.geometry.y), u32::from(obs.geometry.width) + b, u32::from(obs.geometry.height) + b)
        }.map_err(|_| coord_range())?;
        Ok(crate::geometry::LogicalRect::from_native(bounds, scale))
    }

    pub async fn get_root_origin(&self) -> Result<(f64, f64), GdkWindowError> {
        let b = self.get_frame_extents().await?;
        Ok((b.x, b.y))
    }

    fn same_display(&self, other: &GdkWindow) -> Result<(), GdkWindowError> {
        if Rc::ptr_eq(&self.0.display.0, &other.0.display.0)
            || (self.get_display() == other.get_display() && self.0.display.0.worker.shares_connection_with(&other.0.display.0.worker))
        { Ok(()) } else { Err(wrong_display()) }
    }

    pub(crate) async fn request_activation(&self, time: X11FocusTime) -> Result<bool, GdkWindowError> {
        self.control(X11WindowControl::Activate { time }).await
    }

    pub(crate) async fn native_transient_for(&self) -> Result<Option<u32>, GdkWindowError> {
        Ok(self.words(b"WM_TRANSIENT_FOR", WINDOW_NATIVE_WINDOW_ATOM).await?.and_then(|w| w.first().copied()))
    }

    pub async fn native_role(&self) -> Result<Option<String>, GdkWindowError> { self.text_property(b"WM_WINDOW_ROLE").await }
    pub async fn decorated(&self) -> Result<bool, GdkWindowError> { Ok(self.get_decorations().await?.is_none_or(|d| d != 0)) }
    pub async fn set_decorated(&self, decorated: bool) -> Result<(), GdkWindowError> {
        self.set_decorations(if decorated { WINDOW_MOTIF_ALL_DECORATIONS } else { 0 }).await
    }
    pub(crate) fn get_event_compression(&self) -> bool { self.0.event_compression.get() }

    pub async fn maximized(&self) -> Result<bool, GdkWindowError> {
        self.has_state_atoms(&[b"_NET_WM_STATE_MAXIMIZED_VERT", b"_NET_WM_STATE_MAXIMIZED_HORZ"]).await
    }

    pub async fn active(&self) -> Result<bool, GdkWindowError> {
        Ok(self.root_word(b"_NET_ACTIVE_WINDOW", WINDOW_NATIVE_WINDOW_ATOM).await? == Some(self.native_window().id()))
    }

    pub async fn has_toplevel_focus(&self) -> Result<bool, GdkWindowError> {
        let X11OperationResult::InputFocusObserved(state) = self.execute(X11Operation::GetInputFocus).await? else {
            return Err(wrong_reply());
        };
        let crate::x11::X11ObservedFocus::Window(mut window) = state.focus else { return Ok(false); };
        let mut seen = std::collections::BTreeSet::new();
        loop {
            if window.id() == self.native_window().id() { return Ok(true); }
            if !seen.insert(window.id()) { return Err(wrong_reply()); }
            let tree = self.0.display.peer_tree(window).await?;
            match tree.parent { Some(p) if p != tree.root => window = p, _ => return Ok(false) }
        }
    }

    pub(crate) async fn normal_size_hints(&self) -> Result<crate::x11::X11NormalSizeHints, GdkWindowError> {
        let Some(words) = self.words(b"WM_NORMAL_HINTS", WINDOW_WM_SIZE_HINTS_ATOM).await? else {
            return Ok(crate::x11::X11NormalSizeHints::unconstrained());
        };
        if words.len() < crate::x11::X11_NORMAL_SIZE_HINT_WORDS { return Err(wrong_reply()); }
        let size = |flag: u32, pair: usize| {
            if words[0] & flag == 0 { return Ok(None); }
            PixelDimensions::new(words[pair], words[pair + 1]).map(Some).map_err(|_| coord_range())
        };
        crate::x11::X11NormalSizeHints::new(size(NORMAL_HINT_MIN_SIZE, NORMAL_HINT_MIN_PAIR)?, size(NORMAL_HINT_MAX_SIZE, NORMAL_HINT_MAX_PAIR)?).map_err(x11_err)
    }

    pub(crate) async fn apply_normal_size_hints(&self, hints: crate::x11::X11NormalSizeHints) -> Result<(), GdkWindowError> {
        match self.execute(X11Operation::SetNormalSizeHints { window: self.native_window(), hints }).await? {
            X11OperationResult::NormalSizeHintsSet(_) => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    pub(crate) async fn set_deletable(&self, value: bool) -> Result<(), GdkWindowError> {
        let policy = if value { crate::x11::X11CloseButtonPolicy::Enabled } else { crate::x11::X11CloseButtonPolicy::Disabled };
        match self.execute(X11Operation::ConfigureCloseButton { window: self.native_window(), policy }).await? {
            X11OperationResult::CloseButtonSet(_) => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    pub async fn deletable(&self) -> Result<bool, GdkWindowError> {
        let Some(words) = self.motif_hints().await? else { return Ok(true); };
        if words[0] & WINDOW_MOTIF_FUNCTIONS_FLAG == 0 { return Ok(true); }
        let f = words[WINDOW_MOTIF_FUNCTIONS_INDEX];
        Ok((f & WINDOW_MOTIF_CLOSE_FUNCTION != 0) != (f & WINDOW_MOTIF_ALL_FUNCTIONS != 0))
    }

    async fn maximize_change(&self, enabled: bool) -> Result<(), GdkWindowError> {
        self.wm_managed_type()?;
        if self.is_logically_mapped() {
            return self.advise(if enabled { X11WindowControl::Maximize } else { X11WindowControl::Restore }).await;
        }
        let flag = GDK_WINDOW_STATE_MAXIMIZED;
        let (unset, set) = if enabled { (0, flag) } else { (flag, 0) };
        self.synthesize_client_state(unset, set)
    }

    pub fn get_cursor(&self) -> Result<Option<GdkCursor>, GdkWindowError> { Ok(self.0.cursor.borrow().clone()) }

    crate::signal_methods! {
        pub connect connect_cursor_notify(&GdkWindow) => [0.cursor_notify];
        pub disconnect disconnect_cursor_notify => [0.cursor_notify];
    }

    pub async fn set_cursor(&self, cursor: Option<&GdkCursor>) -> Result<(), GdkWindowError> {
        self.live()?;
        if cursor.is_some_and(|c| c.get_display() != &self.get_display()) { return Err(wrong_display()); }
        self.0.cursor.replace(cursor.cloned());
        self.0.cursor_epoch.set(self.0.cursor_epoch.get().wrapping_add(1));
        self.0.cursor_notify.emit(self);
        self.install_current_cursor().await
    }

    pub(crate) async fn set_inherited_cursor(&self, cursor: &GdkCursor) -> Result<(), GdkWindowError> {
        self.live()?;
        if cursor.get_display() != &self.get_display() { return Err(wrong_display()); }
        self.0.inherited_cursor.replace(Some(cursor.clone()));
        self.0.cursor_epoch.set(self.0.cursor_epoch.get().wrapping_add(1));
        self.install_current_cursor().await
    }

    async fn install_current_cursor(&self) -> Result<(), GdkWindowError> {
        self.live()?;
        let epoch = (self.0.scale_epoch.get(), self.0.cursor_epoch.get());
        let device_override = self.0.display.0.core_pointer.as_ref()
            .filter(|p| p.core_pair_authority())
            .map(|p| self.get_device_cursor(p))
            .transpose()?.flatten();
        let effective = device_override
            .or_else(|| self.0.cursor.borrow().clone())
            .or_else(|| self.0.inherited_cursor.borrow().clone());
        let native = match &effective {
            Some(c) => Some(c.prepare_native_at_scale(&self.0.display, self.get_scale_factor()).await.map_err(cursor_err)?),
            None => None,
        };
        self.live()?;
        if epoch != (self.0.scale_epoch.get(), self.0.cursor_epoch.get()) { return Ok(()); }
        let lease = native.as_ref().map(|c| c.lease_for(&self.0.display)).transpose().map_err(cursor_err)?;
        self.write_cursor_request(X11Operation::InstallOwnedCursor { window: self.0.native, cursor: lease }).await?;
        if epoch == (self.0.scale_epoch.get(), self.0.cursor_epoch.get()) {
            self.0.installed_cursor.replace(native);
        }
        Ok(())
    }

    pub async fn refresh_scaled_cursors(&self) -> Result<(), GdkWindowError> {
        self.live()?;
        for window in self.0.display.registered() {
            if window.is_destroyed() || window.logical_depth_from(self).is_none() { continue; }
            let policies: Vec<_> = window.0.device_policies.cursors.borrow().iter()
                .filter_map(|(d, c)| d.upgrade().filter(|d| !d.is_retired()).map(|d| (d, c.clone())))
                .collect();
            window.install_current_cursor().await?;
            for (device, _) in policies {
                if window.0.display.0.core_pointer.as_ref() != Some(&device) {
                    return Err(werr(ErrorKind::InvalidArgument, "gdk window: device: unsupported"));
                }
            }
        }
        Ok(())
    }

    async fn write_cursor_request(&self, operation: X11Operation) -> Result<(), GdkWindowError> {
        self.live()?;
        match self.0.display.submit(operation).await? {
            X11OperationResult::CursorInstalled | X11OperationResult::Desktop(X11DesktopResult::Native(X11NativeDesktopResult::Done)) => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    async fn shape_operation(&self, operation: X11NativeDesktopOperation) -> Result<X11NativeDesktopResult, GdkWindowError> {
        match self.execute(X11Operation::Desktop(X11DesktopOperation::Native(operation))).await? {
            X11OperationResult::Desktop(X11DesktopResult::Native(r)) => Ok(r),
            _ => Err(wrong_reply()),
        }
    }

    async fn shape_write(&self, operation: X11NativeDesktopOperation) -> Result<(), GdkWindowError> {
        match self.shape_operation(operation).await? {
            X11NativeDesktopResult::Done => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    fn other_native_windows(&self) -> Vec<X11Window> {
        self.0.display.0.windows.borrow().values().filter_map(Weak::upgrade)
            .filter(|w| !w.destroyed.get() && w.native != self.native_window())
            .map(|w| w.native).collect()
    }

    async fn set_shape(&self, kind: X11ShapeKind, rectangles: Option<&[PixelRect]>, x: f64, y: f64) -> Result<(), GdkWindowError> {
        match self.queue_shape(kind, rectangles, x, y)?.await.map_err(worker_err)? {
            X11OperationResult::Desktop(X11DesktopResult::Native(X11NativeDesktopResult::Done)) => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    pub(crate) fn queue_shape(&self, kind: X11ShapeKind, rectangles: Option<&[PixelRect]>, x: f64, y: f64) -> Result<crate::x11_worker::X11DetachedOperation, GdkWindowError> {
        self.live()?;
        let scale = self.get_scale_factor();
        let (x, y) = (native_coordinate(scale, x)?, native_coordinate(scale, y)?);
        let rectangles = rectangles.map(|rects| {
            rects.iter().map(|r| scale.snap_rect(*r).map_err(|_| coord_range())).collect::<Result<Vec<_>, _>>()
        }).transpose()?;
        if kind == X11ShapeKind::Bounding { self.0.raster.rounded_size.take(); }
        if kind == X11ShapeKind::Bounding && self.0.display.0.worker.is_wayland() {
            self.0.raster.rounded.set([0.0; 4]);
            self.0.raster.corner_cuts.take();
            *self.0.raster.bounding.borrow_mut() = rectangles.as_ref().map(|rects| GdkWindowInputShape { rectangles: Some(rects.clone()), x, y });
        }
        let input = kind == X11ShapeKind::Input;
        let op = if input && self.0.pass_through.get() {
            *self.0.pass_through_restore.borrow_mut() = Some(GdkWindowInputShape { rectangles, x, y });
            self.0.input_shape_specified.set(Some(true));
            self.pass_through_input_operation()
        } else {
            if input { self.0.input_shape_specified.set(Some(rectangles.is_some())); }
            X11NativeDesktopOperation::ShapeSet { window: self.native_window(), kind, rectangles, x, y }
        };
        Ok(self.0.display.0.worker.submit(X11Operation::Desktop(X11DesktopOperation::Native(op))).map_err(|e| worker_err(e.error))?.detach())
    }

    pub(crate) fn set_client_shadow(&self, shown: bool) {
        #[cfg(target_os = "linux")]
        self.0.display.0.worker.set_wayland_shadow(self.native_window().id(), shown);
        #[cfg(not(target_os = "linux"))]
        let _ = shown;
    }

    pub(crate) fn queue_rounded_bounding_shape(&self, logical_width: u32, logical_height: u32, logical_radii: [f64; 4]) -> Result<(), GdkWindowError> {
        self.live()?;
        let scale = self.get_scale_factor();
        let factor = f64::from(scale.numerator()) / f64::from(scale.denominator());
        let has_radius = logical_radii.iter().any(|r| r.is_finite() && *r * factor > 0.5);
        let (phys_w, phys_h) = if logical_width > 0 && logical_height > 0 {
            (
                u32::from(native_size(scale, f64::from(logical_width))?),
                u32::from(native_size(scale, f64::from(logical_height))?),
            )
        } else {
            (0, 0)
        };
        let phys_radii = logical_radii.map(|r| r * factor);
        // A binary X Shape mask must leave partially covered pixels to the compositor.
        // On an opaque X11 visual only the pixel-centre silhouette is available.
        let alpha = self.0.display.0.worker.is_wayland()
            || self.0.native_visual.get().is_some_and(|v| v.is_rgba_8888());
        // Style and allocation can report the same shape in a single frame.
        let size = (phys_w, phys_h, scale, alpha);
        if self.0.raster.rounded_size.get() == Some(size) && self.0.raster.rounded.get() == logical_radii {
            return Ok(());
        }
        let rectangles = if has_radius && phys_w > 0 && phys_h > 0 {
            Some(if alpha {
                rounded_spans(phys_w, phys_h, phys_radii, true)
            } else {
                rounded_rect_scanlines(phys_w, phys_h, phys_radii)
            })
        } else {
            None
        };
        let op = X11DesktopOperation::Native(X11NativeDesktopOperation::ShapeSet {
            window: self.native_window(), kind: X11ShapeKind::Bounding, rectangles, x: 0, y: 0,
        });
        let _ = self.0.display.0.worker.submit(X11Operation::Desktop(op)).map_err(|e| worker_err(e.error))?.detach();
        if self.0.window_type.get() == GdkNativeWindowType::Toplevel && alpha {
            let cuts = if has_radius && phys_w > 0 && phys_h > 0 {
                rounded_corner_cuts(phys_w, phys_h, phys_radii)
            } else {
                Vec::new()
            };
            self.0.raster.corner_cuts.replace(Some(cuts));
        }
        self.0.raster.bounding.take();
        self.0.raster.rounded.set(logical_radii);
        self.0.raster.rounded_size.set(Some(size));
        Ok(())
    }

    pub async fn input_shape_combine_region(&self, rectangles: Option<&[PixelRect]>, x: f64, y: f64) -> Result<(), GdkWindowError> {
        self.set_shape(X11ShapeKind::Input, rectangles, x, y).await
    }

    pub async fn shape_rectangles(&self, kind: X11ShapeKind) -> Result<Vec<PixelRect>, GdkWindowError> {
        let window = self.get_geometry().await?.native.window;
        match self.shape_operation(X11NativeDesktopOperation::ShapeRectangles { window, kind }).await? {
            X11NativeDesktopResult::ShapeRectangles(r) => Ok(r),
            _ => Err(wrong_reply()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct GdkWindowState {
    pub withdrawn: bool,
    pub iconified: bool,
    pub maximized: bool,
    pub sticky: bool,
    pub fullscreen: bool,
    pub above: bool,
    pub below: bool,
    pub focused: bool,
    pub maximized_horizontally: bool,
    pub maximized_vertically: bool,
    pub edge_constraints: Option<u32>,
    pub native_atoms: Vec<u32>,
    pub icccm_state: Option<u32>,
    pub desktop: Option<u32>,
    pub attributes: X11WindowAttributes,
}

pub(crate) struct GdkWindowViewabilityCapture {
    window: GdkWindow,
    was_viewable: bool,
}

impl GdkWindow {
    pub(crate) fn get_cached_state_flags(&self) -> u32 { self.0.state_flags.get() }

    pub fn synthesize_window_state(&self, queues: &crate::gdk_event::GdkEventQueues, unset_flags: u32, set_flags: u32) -> Result<(), GdkWindowError> {
        queues.synthesize_window_state(self, unset_flags, set_flags)
    }

    pub(crate) fn state_synthesis_source(&self) -> Result<(u32, u32, bool), GdkWindowError> {
        self.live()?;
        Ok((self.0.state_flags.get(), self.0.old_state_flags.get(), self.is_toplevel_kind()))
    }

    pub(crate) fn commit_synthesized_state(&self, state: u32, old: u32) {
        self.0.old_state_flags.set(old);
        self.0.state_flags.set(state);
        self.0.mapped.set(state & GDK_WINDOW_STATE_WITHDRAWN == 0);
    }

    pub(crate) fn prepare_state_viewability(&self, after: u32) -> Result<Vec<GdkWindowViewabilityCapture>, GdkWindowError> {
        if (self.0.state_flags.get() ^ after) & GDK_WINDOW_STATE_WITHDRAWN == 0 { return Ok(Vec::new()); }
        let mut candidates: Vec<_> = self.0.display.registered().into_iter().enumerate()
            .filter(|(_, w)| !w.is_destroyed() && w.0.window_type.get() == GdkNativeWindowType::Child)
            .filter_map(|(order, w)| Some((w.logical_depth_from(self)?, order, w)))
            .collect();
        candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        candidates.into_iter().map(|(_, _, w)| Ok(GdkWindowViewabilityCapture { was_viewable: w.is_logically_viewable()?, window: w })).collect()
    }

    pub(crate) fn reconcile_state_viewability(&self, candidates: Vec<GdkWindowViewabilityCapture>) -> Result<(), GdkWindowError> {
        for capture in candidates {
            let child = &capture.window;
            let after = child.is_logically_viewable()?;
            if capture.was_viewable == after { continue; }
            let op = if after {
                X11Operation::Map(child.native_window())
            } else {
                X11Operation::WindowCore { window: child.native_window(), operation: X11CoreWindowOperation::Unmap }
            };
            self.0.display.0.worker.submit(op).map_err(|e| worker_err(e.error))?.detach();
        }
        Ok(())
    }

    pub(crate) fn state_event_window(&self) -> Result<crate::gdk_event::GdkEventWindow, GdkWindowError> {
        self.0.display.open_native_desktop()?;
        let screen = self.0.display.native_screen(self.0.screen_root).ok_or_else(wrong_display)?;
        let window = crate::gdk_device::GdkDeviceWindow::new(&self.get_display(), u64::from(self.native_window().id())).map_err(dev_err)?;
        crate::gdk_event::GdkEventWindow::new(
            window, screen.identity(), self.0.display.0.core_pointer.clone(), self.0.display.0.core_keyboard.clone(), X11_CONTEXT_MENU_MODIFIERS,
        ).map_err(event_err)
    }

    pub async fn get_state(&self) -> Result<GdkWindowState, GdkWindowError> {
        let attributes = self.attributes().await?;
        let atoms = self.words(b"_NET_WM_STATE", WINDOW_ATOM_ATOM).await?.unwrap_or_default();
        let first = |words: Option<Vec<u32>>, req: usize| match words {
            None => Ok(None),
            Some(w) if w.len() == req => Ok(w.first().copied()),
            Some(_) => Err(wrong_reply()),
        };
        let wm_state = match self.atom(b"WM_STATE", true).await? {
            Some(a) => first(self.words(b"WM_STATE", a.id()).await?, WINDOW_WM_STATE_WORDS)?,
            None => None,
        };
        let desktop = first(self.words(b"_NET_WM_DESKTOP", WINDOW_CARDINAL_ATOM).await?, 1)?;
        let edges = first(self.words(b"_GTK_EDGE_CONSTRAINTS", WINDOW_CARDINAL_ATOM).await?, 1)?;
        let mut flags = [false; 8];
        for (flag, name) in flags.iter_mut().zip([
            b"_NET_WM_STATE_HIDDEN".as_slice(), b"_NET_WM_STATE_MAXIMIZED_HORZ", b"_NET_WM_STATE_MAXIMIZED_VERT",
            b"_NET_WM_STATE_STICKY", b"_NET_WM_STATE_FULLSCREEN", b"_NET_WM_STATE_ABOVE",
            b"_NET_WM_STATE_BELOW", b"_NET_WM_STATE_FOCUSED",
        ]) {
            *flag = self.atom(name, true).await?.is_some_and(|a| atoms.contains(&a.id()));
        }
        let [hidden, horizontal, vertical, sticky, fullscreen, above, below, focused] = flags;
        Ok(GdkWindowState {
            withdrawn: wm_state == Some(WINDOW_WM_WITHDRAWN_STATE) || (wm_state.is_none() && attributes.map_state == X11WindowMapState::Unmapped),
            iconified: wm_state == Some(WINDOW_WM_ICONIC_STATE) || hidden,
            maximized: horizontal && vertical,
            sticky: sticky && desktop == Some(WINDOW_ALL_DESKTOPS),
            fullscreen,
            above,
            below,
            focused: focused || self.has_toplevel_focus().await?,
            maximized_horizontally: horizontal,
            maximized_vertically: vertical,
            edge_constraints: edges,
            native_atoms: atoms,
            icccm_state: wm_state,
            desktop,
            attributes,
        })
    }
}

const USER_TIME_WINDOW_ORIGIN: i16 = -1;
const USER_TIME_WINDOW_EDGE: u16 = 1;
const NORMAL_HINT_MIN_SIZE: u32 = 1 << 4;
const NORMAL_HINT_MAX_SIZE: u32 = 1 << 5;
const NORMAL_HINT_RESIZE_INC: u32 = 1 << 6;
const NORMAL_HINT_ASPECT: u32 = 1 << 7;
const NORMAL_HINT_BASE_SIZE: u32 = 1 << 8;
const NORMAL_HINT_GRAVITY: u32 = 1 << 9;
const NORMAL_HINT_USER_POSITION: u32 = 1;
const NORMAL_HINT_USER_SIZE: u32 = 1 << 1;
const NORMAL_HINT_PROGRAM_POSITION: u32 = 1 << 2;
const NORMAL_HINT_MIN_PAIR: usize = 5;
const NORMAL_HINT_MAX_PAIR: usize = 7;
const NORMAL_HINT_INC_PAIR: usize = 9;
const NORMAL_HINT_ASPECT_PAIR: usize = 11;
const NORMAL_HINT_BASE_PAIR: usize = 15;
const NORMAL_HINT_GRAVITY_INDEX: usize = 17;
const NORMAL_HINT_ASPECT_DENOMINATOR: f64 = 65536.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum GdkGravity {
    NorthWest = 1, North = 2, NorthEast = 3, West = 4, Center = 5,
    East = 6, SouthWest = 7, South = 8, SouthEast = 9, Static = 10,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GdkGeometryHints {
    pub minimum: Option<(i32, i32)>,
    pub maximum: Option<(i32, i32)>,
    pub base: Option<(i32, i32)>,
    pub increments: Option<(i32, i32)>,
    pub aspect: Option<(f64, f64)>,
    pub gravity: Option<GdkGravity>,
    pub user_position: bool,
    pub user_size: bool,
    pub program_position: bool,
}

fn i32_value(value: i64) -> Result<i32, GdkWindowError> { i32::try_from(value).map_err(|_| coord_range()) }

impl GdkGeometryHints {
    pub fn validate(self) -> Result<Self, GdkWindowError> {
        let negative = [self.minimum, self.maximum, self.base].into_iter().flatten().any(|p| p.0 < 0 || p.1 < 0);
        let inverted = self.minimum.zip(self.maximum).is_some_and(|(min, max)| min.0 > max.0 || min.1 > max.1);
        let bad_aspect = self.aspect.is_some_and(|(min, max)| !min.is_finite() || !max.is_finite() || min <= 0.0 || max < min);
        if negative || inverted || bad_aspect { return Err(coord_range()); }
        Ok(self)
    }

    fn resolved(self) -> ((i64, i64), (i64, i64), (i64, i64), (i64, i64)) {
        let p = |v: (i32, i32)| (i64::from(v.0), i64::from(v.1));
        (
            p(self.minimum.or(self.base).unwrap_or((0, 0))),
            p(self.maximum.unwrap_or((i32::MAX, i32::MAX))),
            p(self.base.or(self.minimum).unwrap_or((0, 0))),
            p(self.increments.map(|v| (v.0.max(1), v.1.max(1))).unwrap_or((1, 1))),
        )
    }

    pub(crate) fn constrain_size(self, width: i32, height: i32) -> Result<(i32, i32), GdkWindowError> {
        let (min, max, base, inc) = self.resolved();
        let clamp = |v: i64, lo: i64, hi: i64| if v > hi { hi } else if v < lo { lo } else { v };
        let mut w = base.0 + (clamp(i64::from(width), min.0, max.0) - base.0) / inc.0 * inc.0;
        let mut h = base.1 + (clamp(i64::from(height), min.1, max.1) - base.1) / inc.1 * inc.1;
        let integral_delta = |v: f64, step: i64| -> Result<i64, GdkWindowError> {
            if !v.is_finite() || v.abs() > i64::MAX as f64 { return Err(coord_range()); }
            ((v / step as f64).trunc() as i64).checked_mul(step).ok_or_else(coord_range)
        };
        if let Some((min_a, max_a)) = self.aspect.filter(|(a, b)| *a > 0.0 && *b > 0.0) {
            if min_a * h as f64 > w as f64 {
                let d = integral_delta(h as f64 - w as f64 / min_a, inc.1)?;
                if h - d >= min.1 { h -= d; } else {
                    let d = integral_delta(h as f64 * min_a - w as f64, inc.0)?;
                    if w + d <= max.0 { w += d; }
                }
            }
            if max_a * (h as f64) < w as f64 {
                let d = integral_delta(w as f64 - h as f64 * max_a, inc.0)?;
                if w - d >= min.0 { w -= d; } else {
                    let d = integral_delta(w as f64 / max_a - h as f64, inc.1)?;
                    if h + d <= max.1 { h += d; }
                }
            }
        }
        Ok((i32_value(w)?, i32_value(h)?))
    }
}

impl GdkWindow {
    pub(crate) async fn set_geometry_hints(&self, hints: GdkGeometryHints) -> Result<(), GdkWindowError> {
        if hints.aspect.is_some_and(|(a, b)| !a.is_finite() || !b.is_finite()) { return Err(coord_range()); }
        let scale = self.get_scale_factor();
        let snap = |v: i32| scale.snap_edge(i64::from(v)).map_err(|_| coord_range()).and_then(i32_value);
        let mut edits = Vec::new();
        let mut flags = 0;
        let maximum = hints.maximum.map(|v| (v.0.max(1), v.1.max(1)));
        for (pair, index, flag) in [
            (hints.minimum, NORMAL_HINT_MIN_PAIR, NORMAL_HINT_MIN_SIZE),
            (maximum, NORMAL_HINT_MAX_PAIR, NORMAL_HINT_MAX_SIZE),
            (hints.increments, NORMAL_HINT_INC_PAIR, NORMAL_HINT_RESIZE_INC),
            (hints.base, NORMAL_HINT_BASE_PAIR, NORMAL_HINT_BASE_SIZE),
        ] {
            if let Some((w, h)) = pair {
                let (w, h) = (snap(w)?, snap(h)?);
                edits.extend([(index, w as u32), (index + 1, h as u32)]);
                flags |= flag;
            }
        }
        if let Some((min, max)) = hints.aspect {
            for (offset, ratio) in [min, max].into_iter().enumerate() {
                let (num, den) = if ratio <= 1.0 {
                    (ratio * NORMAL_HINT_ASPECT_DENOMINATOR, NORMAL_HINT_ASPECT_DENOMINATOR)
                } else {
                    (NORMAL_HINT_ASPECT_DENOMINATOR, NORMAL_HINT_ASPECT_DENOMINATOR / ratio)
                };
                let index = NORMAL_HINT_ASPECT_PAIR + offset * 2;
                edits.extend([(index, (num as i32) as u32), (index + 1, (den as i32) as u32)]);
            }
            flags |= NORMAL_HINT_ASPECT;
        }
        if let Some(g) = hints.gravity {
            edits.push((NORMAL_HINT_GRAVITY_INDEX, g as u32));
            flags |= NORMAL_HINT_GRAVITY;
        }
        if hints.user_position { flags |= NORMAL_HINT_USER_POSITION; }
        if hints.user_size { flags |= NORMAL_HINT_USER_SIZE; }
        if hints.program_position { flags |= NORMAL_HINT_PROGRAM_POSITION; }
        let mut words = vec![0; crate::x11::X11_NORMAL_SIZE_HINT_WORDS];
        words[0] = flags;
        for (i, v) in edits { words[i] = v; }
        self.replace_words(b"WM_NORMAL_HINTS", b"WM_SIZE_HINTS", words).await
    }

    fn core_grab_change(&self, pointer: bool) -> Result<Option<crate::gdk_desktop::GdkGrabChange>, GdkWindowError> {
        self.live()?;
        let device = if pointer { &self.0.display.0.core_pointer } else { &self.0.display.0.core_keyboard };
        let Some(device) = device.as_ref().filter(|d| !d.is_retired()) else { return Ok(None); };
        if !device.core_pair_authority() { return Err(werr(ErrorKind::Unsupported, "gdk window: unsupported device")); }
        self.get_display().begin_grab_change(device).map(Some).map_err(display_err)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GdkWindowRegion {
    rectangles: Vec<PixelRect>,
}

impl GdkWindowRegion {
    pub fn new(rectangles: impl IntoIterator<Item = PixelRect>) -> Self {
        let mut region = Self::default();
        for rect in rectangles { region.union_rectangle(rect); }
        region
    }

    pub fn rectangles(&self) -> &[PixelRect] { &self.rectangles }
    pub fn is_empty(&self) -> bool { self.rectangles.is_empty() }

    pub(crate) fn union_rectangle(&mut self, rectangle: PixelRect) {
        if rectangle.is_empty() { return; }
        if self.rectangles.iter().all(|r| r.intersection(rectangle) == Some(*r)) {
            self.rectangles.clear();
            self.rectangles.push(rectangle);
            return;
        }
        let mut additions = vec![rectangle];
        for existing in &self.rectangles {
            additions = additions.into_iter().flat_map(|a| subtract_rectangle(a, *existing)).collect();
            if additions.is_empty() { return; }
        }
        // Join touching strips only when the union adds no undamaged pixels.
        for mut part in additions {
            while let Some(i) = self.rectangles.iter().position(|r|
                (r.y() == part.y() && r.height() == part.height() && (r.right() == part.x() || part.right() == r.x()))
                || (r.x() == part.x() && r.width() == part.width() && (r.bottom() == part.y() || part.bottom() == r.y())))
            {
                let r = self.rectangles[i];
                let (x, y) = (r.x().min(part.x()), r.y().min(part.y()));
                let (Some(w), Some(h)) = (u32::try_from(r.right().max(part.right()) - x).ok(),
                    u32::try_from(r.bottom().max(part.bottom()) - y).ok()) else { break };
                let Ok(joined) = PixelRect::new(x, y, w, h) else { break };
                self.rectangles.swap_remove(i);
                part = joined;
            }
            self.rectangles.push(part);
        }
    }

    // Retained pixels stay at the same origin. A configure burst can expose
    // additional strips before we get to paint the previous ones.
    fn resized_damage(&self, old: PixelRect, new: PixelRect) -> Self {
        let mut pending = self.intersection(new);
        for strip in subtract_rectangle(new, old) {
            pending.union_rectangle(strip);
        }
        pending
    }

    pub fn intersection(&self, bounds: PixelRect) -> Self {
        Self { rectangles: self.rectangles.iter().filter_map(|r| r.intersection(bounds)).collect() }
    }

    pub(crate) fn intersect_region(&self, other: &Self) -> Self {
        Self {
            rectangles: self.rectangles.iter().flat_map(|a| other.rectangles.iter().filter_map(|b| a.intersection(*b))).collect(),
        }
    }

    pub(crate) fn intersection_region(&self, other: &Self) -> Self { self.intersect_region(other) }

    pub fn translated(&self, dx: i64, dy: i64) -> Result<Self, GdkWindowError> {
        let rectangles = self.rectangles.iter().map(|r| r.translated(dx, dy).map_err(|_| coord_range())).collect::<Result<Vec<_>, _>>()?;
        Ok(Self { rectangles })
    }
}

fn subtract_rectangle(source: PixelRect, remove: PixelRect) -> Vec<PixelRect> {
    let Some(ov) = source.intersection(remove) else { return vec![source]; };
    [
        (source.x(), source.y(), source.right(), ov.y()),
        (source.x(), ov.bottom(), source.right(), source.bottom()),
        (source.x(), ov.y(), ov.x(), ov.bottom()),
        (ov.right(), ov.y(), source.right(), ov.bottom()),
    ].into_iter()
        .filter(|(l, t, r, b)| l < r && t < b)
        .filter_map(|(l, t, r, b)| PixelRect::new(l, t, (r - l) as u32, (b - t) as u32).ok())
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkPatternExtend { None, Pad, Repeat, Reflect }

enum GdkBackgroundSource {
    Solid(RgbaPixel),
    Rgba(GdkRgba),
    Surface { surface: CpuSurface, window_to_pattern: crate::vector_transform::VectorTransform, extend: GdkPatternExtend },
}

#[derive(Clone)]
pub struct GdkBackgroundPattern(Rc<GdkBackgroundSource>);

const GDK_PATTERN_PIXEL_CENTER: f64 = 0.5;
const GDK_PATTERN_REFLECTION_PERIOD: f64 = 2.0;

impl GdkBackgroundPattern {
    pub fn solid(color: RgbaPixel) -> Self { Self(Rc::new(GdkBackgroundSource::Solid(color))) }

    pub fn rgba(color: GdkRgba) -> Result<Self, GdkWindowError> {
        if [color.red, color.green, color.blue, color.alpha].into_iter().any(f64::is_nan) {
            return Err(werr(ErrorKind::Style, "gdk window: invalid color"));
        }
        Ok(Self(Rc::new(GdkBackgroundSource::Rgba(GdkRgba::new(
            color.red.clamp(0.0, 1.0), color.green.clamp(0.0, 1.0), color.blue.clamp(0.0, 1.0), color.alpha.clamp(0.0, 1.0),
        )))))
    }

    pub fn surface(surface: CpuSurface, pattern_to_window: crate::vector_transform::VectorTransform, extend: GdkPatternExtend) -> Result<Self, GdkWindowError> {
        let window_to_pattern = pattern_to_window.inverse().map_err(|_| coord_range())?;
        Ok(Self(Rc::new(GdkBackgroundSource::Surface { surface, window_to_pattern, extend })))
    }

    pub fn surface_source(&self) -> Option<(&CpuSurface, crate::vector_transform::VectorTransform, GdkPatternExtend)> {
        match &*self.0 {
            GdkBackgroundSource::Surface { surface, window_to_pattern, extend } => {
                window_to_pattern.inverse().ok().map(|m| (surface, m, *extend))
            }
            _ => None,
        }
    }

    fn solid_color(&self) -> Option<RgbaPixel> {
        match &*self.0 {
            GdkBackgroundSource::Solid(c) => Some(*c),
            GdkBackgroundSource::Rgba(c) => {
                let b = |ch: f64| (ch * f64::from(u8::MAX)).round() as u8;
                Some(RgbaPixel::new(b(c.red), b(c.green), b(c.blue), b(c.alpha)))
            }
            GdkBackgroundSource::Surface { .. } => None,
        }
    }

    pub(crate) fn rgba_color(&self) -> Option<GdkRgba> {
        match &*self.0 {
            GdkBackgroundSource::Solid(c) => Some(pixel_rgba(*c)),
            GdkBackgroundSource::Rgba(c) => Some(*c),
            GdkBackgroundSource::Surface { .. } => None,
        }
    }

    fn sample(&self, x: i64, y: i64) -> Result<RgbaPixel, GdkWindowError> {
        let GdkBackgroundSource::Surface { surface, window_to_pattern, extend } = &*self.0 else {
            return Ok(self.solid_color().expect("solid background"));
        };
        let point = crate::vector_path::PathPoint::new(x as f64 + GDK_PATTERN_PIXEL_CENTER, y as f64 + GDK_PATTERN_PIXEL_CENTER)
            .map_err(|_| coord_range())?;
        let point = window_to_pattern.apply(point).map_err(|_| coord_range())?;
        let dims = surface.dimensions();
        let coord = |v: f64, len: u32| -> Option<u32> {
            let v = v.floor();
            let end = f64::from(len);
            match extend {
                GdkPatternExtend::None => (v >= 0.0 && v < end).then_some(v as u32),
                GdkPatternExtend::Pad => Some(v.clamp(0.0, end - 1.0) as u32),
                GdkPatternExtend::Repeat => Some(v.rem_euclid(end) as u32),
                GdkPatternExtend::Reflect => {
                    let period = end * GDK_PATTERN_REFLECTION_PERIOD;
                    let v = v.rem_euclid(period);
                    Some(if v < end { v } else { period - 1.0 - v } as u32)
                }
            }
        };
        match (coord(point.x(), dims.width()), coord(point.y(), dims.height())) {
            (Some(px), Some(py)) => surface.pixel(px, py).ok_or_else(coord_range),
            _ => Ok(RgbaPixel::TRANSPARENT),
        }
    }
}

fn pixel_rgba(c: RgbaPixel) -> GdkRgba {
    let u = |ch| f64::from(ch) / f64::from(u8::MAX);
    GdkRgba::new(u(c.red), u(c.green), u(c.blue), u(c.alpha))
}
const MAX_RASTER_BACKING_READS: usize = 3;
type NativeDrawFuture = std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>;

#[inline] fn invalid_ctx() -> GdkWindowError { werr(ErrorKind::InvalidText, "gdk window: invalid drawing context") }
#[inline] fn invalid_raster() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidText, "gdk raster: invalid context") }
#[inline] fn surface_err<E: std::fmt::Debug>(e: E) -> GdkWindowError { wmsg(ErrorKind::Native, format!("gdk window: surface: {:?}", e)) }

enum GpuWindowSlot { Active(crate::gpu::render_thread::LiveRenderSurface), Disabled }

/// Per-window counters for the native frame tests. A CPU upload can contain
/// several rectangles. Presentations count successful buffer handoffs.
#[cfg(feature = "render-diagnostics")]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NativeFrameCounts {
    pub frame: i64,
    pub schedules: u64,
    pub pending: bool,
    pub submissions: u64,
    pub duplicate_submissions: u64,
    pub upload_rectangles: u64,
    /// Direct X11 CPU uploads have no independent buffer swap.
    pub presentations: Option<u64>,
}

#[cfg(feature = "render-diagnostics")]
impl GdkWindow {
    fn record_submission(&self, rectangles: usize) {
        let mut c = self.0.raster.counts.get();
        let frame = self.0.frame_clock.get_frame_counter();
        if c.submissions > 0 && c.frame == frame { c.duplicate_submissions += 1; }
        c.frame = frame;
        c.submissions += 1;
        c.upload_rectangles += rectangles as u64;
        self.0.raster.counts.set(c);
    }

    pub fn native_frame_counts(&self) -> NativeFrameCounts {
        let mut c = self.0.raster.counts.get();
        let clock = &self.0.frame_clock;
        c.frame = clock.get_frame_counter();
        c.schedules = clock.schedule_count();
        c.pending = clock.next_wakeup_us().is_some();
        #[cfg(target_os = "linux")]
        if let Some(n) = self.0.display.0.worker.wayland_commits(self.native_window().id()) {
            c.presentations = Some(n);
        }
        if let Some(GpuWindowSlot::Active(surface)) = self.0.raster.gpu.borrow().as_ref() {
            c.presentations = Some(surface.presentation_count());
        }
        c
    }
}

#[derive(Default)]
struct GdkWindowRaster {
    #[cfg(feature = "render-diagnostics")]
    counts: Cell<NativeFrameCounts>,
    overlay: Cell<bool>,
    rounded: Cell<[f64; 4]>,
    rounded_size: Cell<Option<(u32, u32, ScaleFactor, bool)>>,
    corner_cuts: RefCell<Option<Vec<PixelRect>>>,
    bounding: RefCell<Option<GdkWindowInputShape>>,
    backing_epoch: Cell<u64>,
    backing_dimensions: Cell<Option<PixelDimensions>>,
    last_configured: Cell<Option<(X11WindowGeometry, X11Request)>>,
    full_upload: Cell<Option<u64>>,
    last_map_request: Cell<Option<X11Request>>,
    last_unmap_request: Cell<Option<X11Request>>,
    generation: Cell<u64>,
    active: Cell<Option<u64>>,
    active_clip: RefCell<Option<GdkWindowRegion>>,
    freeze: Cell<u32>,
    dirty: RefCell<GdkWindowRegion>,
    scroll_only: Cell<bool>,
    full_damage: Cell<bool>,
    surface: RefCell<Option<Rc<RefCell<CpuSurface>>>>,
    whole: Cell<Option<bool>>,
    exposed: RefCell<Vec<(PixelRect, Option<u64>)>>,
    graphics: Cell<Option<crate::x11::X11GraphicsContext>>,
    gpu: RefCell<Option<GpuWindowSlot>>,
    gpu_preference: Cell<Option<crate::gpu::GpuPreference>>,
    gpu_applied: Cell<Option<crate::gpu::GpuPreference>>,
    gpu_failed: Cell<bool>,
    gpu_epoch: Cell<u64>,
    gpu_fallback_reason: RefCell<Option<String>>,
    background: RefCell<Option<GdkBackgroundPattern>>,
    draw: Signal<GdkWindowDraw, Option<NativeDrawFuture>>,
    current: RefCell<Option<WeakGdkDrawingContext>>,
}

#[doc(hidden)]
pub struct GdkDrawingContextInner {
    window: GdkWindow,
    backing_epoch: u64,
    generation: u64,
    alpha: bool,
    surface: Rc<RefCell<CpuSurface>>,
    clip: GdkWindowRegion,
    valid: Cell<bool>,
    cairo: RefCell<Option<crate::gdk_cairo::GdkRasterContext>>,
    scroll: Cell<bool>,
    gpu_draw_list: RefCell<Option<crate::gpu::GpuDrawList>>,
}

impl GdkDrawingContextInner {
    fn end_frame(&self) {
        let raster = &self.window.0.raster;
        if raster.active.get() == Some(self.generation) {
            raster.active.set(None);
            raster.active_clip.borrow_mut().take();
        }
    }
}

struct GdkFrameUpload {
    context: GdkDrawingContext,
    complete: bool,
}

#[derive(Default)]
struct GpuFrameBatch(BTreeMap<u32, (GdkWindow, crate::gpu::GpuDrawList, Vec<PixelRect>)>);

impl GpuFrameBatch {
    fn record(&mut self, window: &GdkWindow, list: crate::gpu::GpuDrawList) {
        let key = window.native_window().id();
        if !list.clear_clip && let Some((_, pass, damage)) = self.0.get_mut(&key) {
            let images = |ops: &[crate::gpu::GpuDrawOp]| ops.iter()
                .any(|op| matches!(op, crate::gpu::GpuDrawOp::ImageQuad { .. } | crate::gpu::GpuDrawOp::DmabufQuad { .. }));
            if (!pass.clear_clip || pass.clip.intersection(list.clip) == Some(list.clip))
                && !(images(&pass.ops) && images(&list.ops))
            {
                if !pass.clear_clip {
                    damage.push(list.clip);
                    pass.clip = crate::gpu::scene::damage_bounds(pass.clip, list.clip);
                }
                pass.scrolls.extend(list.scrolls);
                pass.ops.extend(list.ops);
                return;
            }
        }
        let clips = vec![list.clip];
        if let Some((previous, pass, damage)) = self.0.insert(key, (window.clone(), list, clips)) {
            previous.render_gpu_regions(&pass, false, &damage);
        }
    }

    fn present(self) {
        for (_, (window, pass, damage)) in self.0 {
            window.render_gpu_regions(&pass, true, &damage);
        }
    }
}

impl GdkFrameUpload {
    async fn submit(mut self, batch: Option<&mut GpuFrameBatch>) -> Result<(), GdkWindowError> {
        let window = &self.context.0.window;
        // Exposes queued while painting are already satisfied by the upcoming
        // upload where it covers them. Keep any that arrive during submission.
        window.0.raster.exposed.borrow_mut().retain(|(rect, _)| {
            !self.context.0.clip.rectangles().iter().any(|clip| clip.intersection(*rect) == Some(*rect))
        });
        let result = window.upload_frame(&self.context, batch).await;
        self.complete = result.is_ok();
        let bounds = self.context.0.surface.borrow().dimensions().bounds();
        if self.complete && self.context.0.clip.rectangles() == [bounds] {
            window.0.raster.whole.set(Some(self.context.0.alpha));
        }
        let exposed = std::mem::take(&mut *window.0.raster.exposed.borrow_mut());
        if self.complete && !exposed.is_empty() {
            self.context.0.end_frame();
            let remaining = GdkWindowRegion::new(exposed.into_iter()
                .filter_map(|(rect, seq)| (!window.already_uploaded(seq)).then_some(rect)));
            if !remaining.is_empty() { window.answer_exposed(&remaining)?; }
        }
        result
    }
}

impl Drop for GdkFrameUpload {
    fn drop(&mut self) {
        self.context.0.end_frame();
        self.context.0.window.0.raster.exposed.borrow_mut().clear();
        if !self.complete && !self.context.0.window.is_destroyed() {
            self.context.0.window.0.raster.full_damage.set(true);
        }
    }
}

struct GdkRasterBacking { epoch: u64, dimensions: PixelDimensions, alpha: bool }

#[derive(Clone)]
pub struct GdkDrawingContext(Rc<GdkDrawingContextInner>);

crate::impl_rc_handle!(GdkDrawingContext => GdkDrawingContextInner);
pub(crate) type WeakGdkDrawingContext = crate::handle::WeakHandle<GdkDrawingContext>;

impl GdkDrawingContext {
    pub(crate) fn can_scroll(&self) -> bool {
        if !self.0.scroll.get() { return false; }
        let Some((root, chain)) = self.get_window().wayland_frame_tree() else { return false };
        let Some((_, _, mut w, mut h)) = root.cached_physical_bounds() else { return false };
        let slot = root.0.raster.gpu.borrow();
        let Some(GpuWindowSlot::Active(p)) = slot.as_ref() else { return false };
        if p.backend() != crate::gpu::GpuBackendKind::Vulkan || p.needs_full_redraw(w as u32, h as u32) {
            return false;
        }
        for child in chain.iter().rev() {
            let Some((x, y, cw, ch)) = child.cached_physical_bounds() else { return false };
            if x < 0 || y < 0 || cw > w - x || ch > h - y { return false; }
            (w, h) = (cw, ch);
        }
        true
    }

    pub(crate) fn set_gpu_draw_list(&self, list: crate::gpu::GpuDrawList) { self.0.gpu_draw_list.replace(Some(list)); }
    fn take_gpu_draw_list(&self) -> Option<crate::gpu::GpuDrawList> { self.0.gpu_draw_list.borrow_mut().take() }

    pub fn get_cairo_context(&self) -> Result<crate::gdk_cairo::GdkRasterContext, ToolkitError> {
        self.valid_raster()?;
        if let Some(ctx) = self.0.cairo.borrow().clone() { return Ok(ctx); }
        let ctx = crate::gdk_cairo::GdkRasterContext::for_frame(self)?;
        self.valid_raster()?;
        Ok(self.0.cairo.borrow_mut().get_or_insert(ctx).clone())
    }

    pub(crate) fn raster_clip(&self) -> Result<GdkWindowRegion, ToolkitError> {
        self.valid_raster()?;
        let mut clip = self.0.window.0.raster.active_clip.borrow().clone().ok_or_else(invalid_raster)?;
        for rect in self.0.clip.rectangles() { clip.union_rectangle(*rect); }
        Ok(clip)
    }

    pub fn downgrade(&self) -> WeakGdkDrawingContext { crate::handle::RcHandle::downgrade(self) }
    fn valid_raster(&self) -> Result<(), ToolkitError> { if self.is_valid() { Ok(()) } else { Err(invalid_raster()) } }
    pub(crate) fn raster_has_alpha(&self) -> Result<bool, ToolkitError> { self.valid_raster()?; Ok(self.0.alpha) }
    pub(crate) fn raster_dimensions(&self) -> Result<PixelDimensions, ToolkitError> { self.valid_raster()?; Ok(self.0.surface.borrow().dimensions()) }

    pub(crate) fn with_raster_surface<T>(&self, op: impl FnOnce(&mut CpuSurface, &GdkWindowRegion) -> Result<T, ToolkitError>) -> Result<T, ToolkitError> {
        self.valid_raster()?;
        let result = op(&mut self.0.surface.borrow_mut(), &self.0.clip)?;
        self.valid_raster()?;
        Ok(result)
    }

    pub fn get_window(&self) -> GdkWindow { self.0.window.clone() }
    pub(crate) fn drawable_clip(&self) -> GdkWindowRegion { self.0.clip.clone() }

    pub(crate) fn abort(&self) {
        self.0.valid.set(false);
        self.0.end_frame();
        self.0.window.0.raster.full_damage.set(true);
    }

    pub fn is_valid(&self) -> bool {
        self.0.valid.get()
            && self.0.window.live().is_ok()
            && self.0.window.0.raster.backing_epoch.get() == self.0.backing_epoch
            && self.0.window.0.raster.active.get() == Some(self.0.generation)
    }

    fn valid(&self) -> Result<(), GdkWindowError> { if self.is_valid() { Ok(()) } else { Err(invalid_ctx()) } }

    pub fn fill(&self, rectangle: PixelRect, color: RgbaPixel) -> Result<usize, GdkWindowError> {
        self.valid()?;
        let mut surface = self.0.surface.borrow_mut();
        Ok(self.0.clip.rectangles.iter().filter_map(|c| c.intersection(rectangle)).map(|c| surface.fill_rect(c, color)).sum())
    }

    fn paint_pattern(&self, pattern: &GdkBackgroundPattern) -> Result<usize, GdkWindowError> {
        self.valid()?;
        if let Some(color) = pattern.solid_color() {
            let dims = self.0.surface.borrow().dimensions();
            return self.fill(dims.bounds(), color);
        }
        let mut surface = self.0.surface.borrow_mut();
        let mut count = 0;
        for clip in &self.0.clip.rectangles {
            for y in clip.y()..clip.bottom() {
                for x in clip.x()..clip.right() {
                    surface.set_pixel(x as u32, y as u32, pattern.sample(x, y)?).map_err(surface_err)?;
                    count += 1;
                }
            }
        }
        Ok(count)
    }

    pub fn composite(&self, rectangle: PixelRect, color: RgbaPixel) -> Result<usize, GdkWindowError> {
        self.valid()?;
        let mut surface = self.0.surface.borrow_mut();
        Ok(self.0.clip.rectangles.iter().filter_map(|c| c.intersection(rectangle)).map(|c| surface.composite_rect(c, color)).sum())
    }

    pub fn blit(&self, source: &CpuSurface, source_rectangle: PixelRect, x: i64, y: i64) -> Result<usize, GdkWindowError> {
        self.valid()?;
        let original = source_rectangle;
        let Some(src_rect) = source_rectangle.intersection(source.dimensions().bounds()) else { return Ok(0); };
        let dst = x.checked_add(src_rect.x() - original.x())
            .zip(y.checked_add(src_rect.y() - original.y()))
            .and_then(|(dx, dy)| PixelRect::new(dx, dy, src_rect.width(), src_rect.height()).ok())
            .ok_or_else(coord_range)?;
        let mut surface = self.0.surface.borrow_mut();
        let mut count = 0;
        for clip in &self.0.clip.rectangles {
            let Some(clip) = dst.intersection(*clip) else { continue; };
            let src_clip = PixelRect::new(src_rect.x() + (clip.x() - dst.x()), src_rect.y() + (clip.y() - dst.y()), clip.width(), clip.height()).map_err(|_| coord_range())?;
            count += surface.blit(source, src_clip, clip.x(), clip.y()).map_err(surface_err)?;
        }
        Ok(count)
    }
}

impl Drop for GdkDrawingContextInner {
    fn drop(&mut self) {
        self.valid.set(false);
        if self.window.0.raster.active.get() == Some(self.generation) {
            self.end_frame();
            self.window.0.raster.full_damage.set(true);
        }
    }
}

#[derive(Clone)]
pub struct GdkWindowDraw {
    pub window: GdkWindow,
    pub context: GdkDrawingContext,
}

impl GdkWindow {
    pub async fn read_image(&self, rectangle: X11WindowGeometry) -> Result<CpuSurface, GdkWindowError> {
        self.live()?;
        if self.0.input_only { return Err(wrong_type()); }
        let window = self.get_geometry().await?.native.window;
        if !self.is_logically_viewable()? { return Err(werr(ErrorKind::InvalidArgument, "gdk window: not viewable")); }
        match self.execute(X11Operation::ReadImage { window, rectangle }).await? {
            X11OperationResult::ImageReadback(readback) => *readback,
            _ => Err(wrong_reply()),
        }
    }

    pub(crate) fn raster_profile(&self) -> crate::color::RgbProfile { crate::color::RgbProfile::Srgb }

    fn invalidate_raster_backing(&self) {
        self.discard_raster_storage();
        self.0.raster.dirty.take();
        self.0.raster.full_damage.set(true);
    }

    fn discard_raster_storage(&self) {
        let raster = &self.0.raster;
        raster.backing_epoch.set(raster.backing_epoch.get().wrapping_add(1));
        raster.scroll_only.set(false);
        raster.backing_dimensions.set(None);
        if let Some(paint) = raster.current.borrow_mut().take().and_then(|p| p.upgrade()) { paint.abort(); }
        raster.active.set(None);
        raster.active_clip.borrow_mut().take();
        raster.surface.borrow_mut().take();
        raster.whole.set(None);
        raster.full_upload.take();
    }

    fn observe_raster_size(&self, width: u16, height: u16) {
        let known = self.0.raster.backing_dimensions.get()
            .or_else(|| self.0.raster.surface.borrow().as_ref().map(|s| s.borrow().dimensions()));
        if let Ok(dims) = PixelDimensions::new(u32::from(width), u32::from(height)) {
            if let Some(old) = known.filter(|d| *d != dims) {
                let r = &self.0.raster;
                // X11 bit gravity and the Wayland SHM presenter retain the overlap.
                // Keep pending paints across configure bursts. An incomplete or GPU
                // frame still needs the normal full backing rebuild.
                if self.0.window_type.get() != GdkNativeWindowType::Foreign
                    && (self.is_toplevel_kind() || !self.0.display.0.worker.is_wayland())
                    && r.active.get().is_none() && !r.full_damage.get()
                    && !matches!(*r.gpu.borrow(), Some(GpuWindowSlot::Active(_)))
                {
                    let pending = r.dirty.take().resized_damage(old.bounds(), dims.bounds());
                    self.discard_raster_storage();
                    r.dirty.replace(pending);
                } else {
                    self.invalidate_raster_backing();
                }
            }
            self.0.raster.backing_dimensions.set(Some(dims));
        }
    }

    async fn raster_backing(&self) -> Result<GdkRasterBacking, GdkWindowError> {
        let cached = self.0.raster.backing_dimensions.get()
            .or_else(|| self.0.raster.surface.borrow().as_ref().map(|s| s.borrow().dimensions()));
        if let (Some(dimensions), Some(visual)) = (cached, self.0.native_visual.get()) {
            self.live()?;
            return Ok(GdkRasterBacking { epoch: self.0.raster.backing_epoch.get(), dimensions, alpha: visual.is_rgba_8888() });
        }
        for _ in 0..MAX_RASTER_BACKING_READS {
            let epoch = self.0.raster.backing_epoch.get();
            let geometry = self.get_geometry().await?;
            let visual = self.get_visual().await?;
            self.live()?;
            if epoch != self.0.raster.backing_epoch.get() { continue; }
            let dimensions = PixelDimensions::new(u32::from(geometry.native.geometry.width), u32::from(geometry.native.geometry.height)).map_err(|_| coord_range())?;
            self.0.raster.backing_dimensions.set(Some(dimensions));
            return Ok(GdkRasterBacking { epoch, dimensions, alpha: visual.is_rgba_8888() });
        }
        Err(invalid_ctx())
    }

    pub async fn begin_draw_frame(&self, region: &GdkWindowRegion) -> Result<GdkDrawingContext, GdkWindowError> {
        self.live()?;
        if self.0.input_only { return Err(wrong_type()); }
        if self.0.raster.active.get().is_some() { return Err(invalid_ctx()); }
        let backing = self.raster_backing().await?;
        self.begin_frame_with_backing(region, backing)
    }

    fn begin_frame_with_backing(&self, region: &GdkWindowRegion, backing: GdkRasterBacking) -> Result<GdkDrawingContext, GdkWindowError> {
        if self.0.raster.active.get().is_some() { return Err(invalid_ctx()); }
        let alpha = backing.alpha;
        let clear = if alpha { RgbaPixel::TRANSPARENT } else { self.opaque_clear_pixel() };
        let dimensions = backing.dimensions;
        let previous = self.0.raster.surface.borrow().clone();
        let surface = match previous.filter(|s| s.borrow().dimensions() == dimensions) {
            Some(s) => s,
            None => {
                let surface = Rc::new(RefCell::new(CpuSurface::deferred(dimensions, clear).map_err(surface_err)?));
                *self.0.raster.surface.borrow_mut() = Some(surface.clone());
                self.0.raster.whole.set(None);
                surface
            }
        };
        let clip = region.intersection(dimensions.bounds());
        for rect in clip.rectangles() { surface.borrow_mut().fill_rect(*rect, clear); }
        let generation = self.0.raster.generation.get() + 1;
        self.0.raster.generation.set(generation);
        self.0.raster.active.set(Some(generation));
        *self.0.raster.active_clip.borrow_mut() = Some(clip.clone());
        let context = GdkDrawingContext(Rc::new(GdkDrawingContextInner {
            window: self.clone(), backing_epoch: backing.epoch, generation, alpha, surface, clip,
            valid: Cell::new(true), cairo: RefCell::new(None), scroll: Cell::new(false), gpu_draw_list: RefCell::new(None),
        }));
        *self.0.raster.current.borrow_mut() = Some(context.downgrade());
        let background = self.0.raster.background.borrow().clone();
        if let Some(bg) = background { context.paint_pattern(&bg)?; }
        Ok(context)
    }

    pub async fn end_draw_frame(&self, context: GdkDrawingContext) -> Result<(), GdkWindowError> {
        self.finish_drawing(context)?.submit(None).await
    }

    fn finish_drawing(&self, context: GdkDrawingContext) -> Result<GdkFrameUpload, GdkWindowError> {
        self.live()?;
        if !context.is_valid() || !Rc::ptr_eq(&context.0.window.0, &self.0) { return Err(invalid_ctx()); }
        context.0.valid.set(false);
        Ok(GdkFrameUpload { context, complete: false })
    }

    async fn graphics_context(&self) -> Result<crate::x11::X11GraphicsContext, GdkWindowError> {
        if let Some(g) = self.0.raster.graphics.get() { return Ok(g); }
        match self.execute(X11Operation::CreateGraphicsContext(self.native_window())).await? {
            X11OperationResult::GraphicsContextCreated { context, .. } => { self.0.raster.graphics.set(Some(context)); Ok(context) }
            _ => Err(wrong_reply()),
        }
    }

    fn check_upload_backing(&self, context: &GdkDrawingContext) -> Result<(), GdkWindowError> {
        self.live()?;
        if self.0.raster.backing_epoch.get() != context.0.backing_epoch || self.0.raster.active.get() != Some(context.0.generation) {
            return Err(invalid_ctx());
        }
        Ok(())
    }

    pub fn gpu_preference(&self) -> crate::gpu::GpuPreference {
        self.0.raster.gpu_preference.get().unwrap_or_else(crate::gpu::gpu_preference)
    }

    pub(crate) fn gpu_preference_override(&self) -> Option<crate::gpu::GpuPreference> {
        self.0.raster.gpu_preference.get()
    }

    pub fn set_gpu_preference(&self, preference: Option<crate::gpu::GpuPreference>) {
        self.0.raster.gpu_preference.set(preference);
        self.reset_gpu_presenter();
    }

    pub(crate) fn reset_gpu_presenter(&self) {
        let had_gpu = self.0.raster.gpu.borrow_mut().take().is_some();
        #[cfg(target_os = "linux")]
        if had_gpu { self.0.display.0.worker.clear_wayland_gpu_bound(self.native_window().id()); }
        #[cfg(target_os = "windows")]
        if had_gpu { self.0.display.0.worker.clear_win32_gpu_bound(self.native_window().id()); }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let _ = had_gpu;
        self.0.raster.gpu_applied.set(None);
        self.0.raster.gpu_epoch.set(0);
        self.0.raster.gpu_failed.set(false);
        self.0.raster.gpu_fallback_reason.borrow_mut().take();
        self.mark_tree_full_damage();
        self.0.raster.whole.set(None);
        let _ = self.0.frame_clock.request_phase(crate::frame_pacing::GdkFramePhases::phase(crate::frame_pacing::GdkFramePhase::Paint));
    }

    pub(crate) fn active_gpu_backend(&self) -> Option<crate::gpu::GpuBackendKind> {
        match self.0.raster.gpu.borrow().as_ref() {
            Some(GpuWindowSlot::Active(p)) => Some(p.backend()),
            _ => None,
        }
    }

    pub fn gpu_device_info(&self) -> Option<crate::gpu::GpuDeviceInfo> {
        match self.0.raster.gpu.borrow().as_ref() {
            Some(GpuWindowSlot::Active(p)) => Some(p.device_info().clone()),
            _ => None,
        }
    }

    pub(crate) fn opaque_clear_pixel(&self) -> RgbaPixel {
        self.0.raster.background.borrow().as_ref().and_then(GdkBackgroundPattern::rgba_color)
            .map(|c| {
                let ch = |v: f64| (v.clamp(0.0, 1.0) * f64::from(u8::MAX)).round() as u8;
                RgbaPixel::new(ch(c.red), ch(c.green), ch(c.blue), u8::MAX)
            })
            .unwrap_or(RgbaPixel::BLACK)
    }

    pub(crate) fn mark_tree_full_damage(&self) {
        self.0.raster.full_damage.set(true);
        let registered = self.0.display.registered();
        let mut pending = vec![self.native_window().id()];
        while let Some(parent_id) = pending.pop() {
            for child in &registered {
                if child.0.logical_parent.get() == Some(parent_id) && !child.is_destroyed() {
                    if !child.0.input_only { child.0.raster.full_damage.set(true); }
                    pending.push(child.native_window().id());
                }
            }
        }
    }

    fn ensure_gpu_presenter(&self, width: u32, height: u32, alpha: bool) -> bool {
        let pref = self.gpu_preference();
        let epoch = crate::gpu::gpu_preference_epoch();
        let ineligible_reason = if self.0.input_only {
            Some("input-only window does not use GPU presentation")
        } else if alpha && self.0.raster.corner_cuts.borrow().is_none() {
            Some("transparent window uses CPU alpha compositing")
        } else if width < 64 || height < 64 {
            Some("surface smaller than 64x64 uses CPU rendering")
        } else if self.0.window_type.get() != GdkNativeWindowType::Toplevel {
            Some("non-toplevel window uses CPU rendering")
        } else {
            None
        };
        if let Some(reason) = ineligible_reason {
            if pref == crate::gpu::GpuPreference::Cpu {
                self.0.raster.gpu_fallback_reason.borrow_mut().take();
            } else {
                *self.0.raster.gpu_fallback_reason.borrow_mut() = Some(reason.to_owned());
            }
            return false;
        }
        let mut slot = self.0.raster.gpu.borrow_mut();
        if slot.is_some() && (self.0.raster.gpu_applied.get() != Some(pref) || self.0.raster.gpu_epoch.get() != epoch) {
            *slot = None;
            #[cfg(target_os = "linux")]
            self.0.display.0.worker.clear_wayland_gpu_bound(self.native_window().id());
            #[cfg(target_os = "windows")]
            self.0.display.0.worker.clear_win32_gpu_bound(self.native_window().id());
            self.0.raster.gpu_failed.set(false);
            self.0.raster.gpu_fallback_reason.borrow_mut().take();
            self.mark_tree_full_damage();
            self.0.raster.whole.set(None);
        }
        if slot.is_none() {
            self.0.raster.gpu_applied.set(Some(pref));
            self.0.raster.gpu_epoch.set(epoch);
            if pref == crate::gpu::GpuPreference::Cpu {
                self.0.raster.gpu_fallback_reason.borrow_mut().take();
                *slot = Some(GpuWindowSlot::Disabled);
                return false;
            }
            #[cfg(target_os = "linux")]
            let (presenter_result, bound_win_id) = if let Some(handles) = self.0.display.0.worker.wayland_surface(self.native_window().id()) {
                (crate::gpu::render_thread::create_wayland_render_surface(handles, width, height, pref), Some(self.native_window().id()))
            } else {
                let name = self.0.display.0.display.name();
                (crate::gpu::render_thread::create_x11_render_surface((!name.is_empty()).then(|| name.to_owned()), self.native_window().id(), width, height, pref), None)
            };
            #[cfg(target_os = "windows")]
            let (presenter_result, bound_win_id) = if let Some(handles) = self.0.display.0.worker.win32_surface(self.native_window().id()) {
                (crate::gpu::render_thread::create_win32_render_surface(handles, width, height, pref), Some(self.native_window().id()))
            } else {
                (Err(crate::gpu::GpuError("win32 window has no native HWND".into())), None)
            };
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            let (presenter_result, bound_win_id) = {
                let name = self.0.display.0.display.name();
                (crate::gpu::render_thread::create_x11_render_surface((!name.is_empty()).then(|| name.to_owned()), self.native_window().id(), width, height, pref), None::<u32>)
            };
            match presenter_result {
                Ok(presenter) => {
                    #[cfg(target_os = "linux")]
                    if let Some(wl_id) = bound_win_id { self.0.display.0.worker.mark_wayland_gpu_bound(wl_id); }
                    #[cfg(target_os = "windows")]
                    if let Some(w32_id) = bound_win_id { self.0.display.0.worker.mark_win32_gpu_bound(w32_id); }
                    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
                    let _ = bound_win_id;
                    self.0.raster.gpu_fallback_reason.borrow_mut().take();
                    *slot = Some(GpuWindowSlot::Active(presenter));
                }
                Err(err) => {
                    *self.0.raster.gpu_fallback_reason.borrow_mut() = Some(err.0);
                    *slot = Some(GpuWindowSlot::Disabled);
                    return false;
                }
            }
        }
        matches!(slot.as_ref(), Some(GpuWindowSlot::Active(_)))
    }

    pub(crate) fn begin_gpu_2d_frame(&self, width: u32, height: u32, alpha: bool) -> Option<bool> {
        if let Some((root, chain)) = self.wayland_frame_tree() {
            if chain.iter().any(|w| w.0.raster.rounded.get().iter().any(|r| *r > 0.) || w.0.raster.bounding.borrow().is_some()) {
                return None;
            }
            return match root.0.raster.gpu.borrow().as_ref() {
                Some(GpuWindowSlot::Active(p)) if p.supports_draw_list() => Some(false),
                _ => None,
            };
        }
        if !self.ensure_gpu_presenter(width, height, alpha) { return None; }
        match self.0.raster.gpu.borrow().as_ref() {
            Some(GpuWindowSlot::Active(p)) if p.supports_draw_list() => Some(p.needs_full_redraw(width, height)),
            _ => None,
        }
    }

    fn render_gpu_pass(&self, list: &crate::gpu::GpuDrawList, present: bool) -> bool {
        self.render_gpu_regions(list, present, &[list.clip])
    }

    fn render_gpu_regions(&self, list: &crate::gpu::GpuDrawList, present: bool, damage: &[PixelRect]) -> bool {
        let mut slot = self.0.raster.gpu.borrow_mut();
        let prior_error = match slot.as_ref() {
            Some(GpuWindowSlot::Active(surface)) if surface.supports_draw_list() => surface.take_error(),
            _ => return false,
        };
        if let Some(reason) = prior_error {
            self.0.raster.full_damage.set(true);
            self.settle_gpu_slot(&mut slot, Some(reason));
            if !matches!(slot.as_ref(), Some(GpuWindowSlot::Active(_))) {
                return false;
            }
        }
        if let Some(GpuWindowSlot::Active(surface)) = slot.as_ref() {
            let cuts = self.0.raster.corner_cuts.borrow().clone();
            surface.submit_draw_list(list.clone(), present, cuts, damage.to_vec());
            #[cfg(feature = "render-diagnostics")]
            if present { self.record_submission(0); }
            self.settle_gpu_slot(&mut slot, None);
            return true;
        }
        false
    }

    fn try_gpu_present(&self, source: &CpuSurface, alpha: bool, dirty: Option<PixelRect>) -> bool {
        if alpha && self.0.raster.corner_cuts.borrow().is_some() { return false; }
        let dims = source.dimensions();
        if !self.ensure_gpu_presenter(dims.width(), dims.height(), alpha) { return false; }
        let mut slot = self.0.raster.gpu.borrow_mut();
        let prior_error = match slot.as_ref() {
            Some(GpuWindowSlot::Active(surface)) => surface.take_error(),
            _ => return false,
        };
        if let Some(reason) = prior_error {
            self.settle_gpu_slot(&mut slot, Some(reason));
            if !matches!(slot.as_ref(), Some(GpuWindowSlot::Active(_))) {
                return false;
            }
        }
        if let Some(GpuWindowSlot::Active(surface)) = slot.as_ref() {
            surface.submit_rgba(source.pixels().to_vec(), dims.width(), dims.height(), alpha, dirty);
            #[cfg(feature = "render-diagnostics")]
            self.record_submission(0);
            self.settle_gpu_slot(&mut slot, None);
            return true;
        }
        false
    }

    fn settle_gpu_slot(&self, slot: &mut Option<GpuWindowSlot>, failure: Option<String>) {
        let worked = failure.is_none();
        let failed_before = self.0.raster.gpu_failed.replace(!worked);
        if let Some(reason) = failure {
            *slot = failed_before.then_some(GpuWindowSlot::Disabled);
            if failed_before {
                #[cfg(target_os = "linux")]
                self.0.display.0.worker.clear_wayland_gpu_bound(self.native_window().id());
                #[cfg(target_os = "windows")]
                self.0.display.0.worker.clear_win32_gpu_bound(self.native_window().id());
                *self.0.raster.gpu_fallback_reason.borrow_mut() = Some(format!(
                    "GPU frame presentation failed ({reason}); falling back to CPU rendering"
                ));
            }
            self.mark_tree_full_damage();
            let _ = self.0.frame_clock.request_phase(crate::frame_pacing::GdkFramePhases::phase(crate::frame_pacing::GdkFramePhase::Paint));
        } else {
            self.0.raster.gpu_fallback_reason.borrow_mut().take();
        }
    }

    fn cached_physical_bounds(&self) -> Option<(i32, i32, i32, i32)> {
        let (x, y) = self.0.native_position.get().map(|(x, y)| (i32::from(x), i32::from(y)))
            .or_else(|| self.0.raster.last_configured.get().map(|(g, _)| (i32::from(g.x), i32::from(g.y))))
            .unwrap_or((0, 0));
        let (w, h) = self.0.raster.backing_dimensions.get().map(|d| (d.width() as i32, d.height() as i32))
            .or_else(|| self.0.raster.last_configured.get().map(|(g, _)| (i32::from(g.width), i32::from(g.height))))
            .or_else(|| self.0.raster.surface.borrow().as_ref().map(|s| { let d = s.borrow().dimensions(); (d.width() as i32, d.height() as i32) }))?;
        Some((x, y, w.max(0), h.max(0)))
    }

    fn wayland_frame_tree(&self) -> Option<(GdkWindow, Vec<GdkWindow>)> {
        if !self.0.display.0.worker.is_wayland() || self.0.window_type.get() == GdkNativeWindowType::Toplevel {
            return None;
        }
        let mut chain = Vec::new();
        let mut cur = self.clone();
        let mut toplevel = None;
        for _ in 0..64 {
            let parent_id = cur.0.native_parent.get()?;
            let parent = self.0.display.0.windows.borrow().get(&parent_id).and_then(Weak::upgrade).map(GdkWindow)?;
            chain.push(cur);
            if parent.0.window_type.get() == GdkNativeWindowType::Toplevel {
                toplevel = Some(parent);
                break;
            }
            cur = parent;
        }
        Some((toplevel?, chain))
    }

    fn try_wayland_child_gpu_present(
        &self,
        context: &GdkDrawingContext,
        mut batch: Option<&mut GpuFrameBatch>,
        commands: Option<crate::gpu::GpuDrawList>,
    ) -> bool {
        let Some((toplevel, chain)) = self.wayland_frame_tree() else { return false; };
        let Some((_, _, top_w_i, top_h_i)) = toplevel.cached_physical_bounds() else { return false; };
        let (top_w, top_h) = (top_w_i as u32, top_h_i as u32);
        if top_w == 0 || top_h == 0 { return false; }
        if toplevel.0.raster.gpu.borrow().is_none() {
            let top_alpha = toplevel.0.raster.whole.get().unwrap_or(false);
            let _ = toplevel.ensure_gpu_presenter(top_w, top_h, top_alpha);
        }
        let mut slot = toplevel.0.raster.gpu.borrow_mut();
        let Some(GpuWindowSlot::Active(presenter)) = slot.as_mut() else { return false; };
        if !presenter.supports_draw_list() { return true; }
        let parent_queued = batch.as_ref().is_some_and(|b| b.0.contains_key(&toplevel.native_window().id()));
        if presenter.needs_full_redraw(top_w, top_h) && !parent_queued {
            toplevel.0.raster.full_damage.set(true);
            let _ = toplevel.0.frame_clock.request_phase(crate::frame_pacing::GdkFramePhases::phase(crate::frame_pacing::GdkFramePhase::Paint));
            return true;
        }
        let (mut ox, mut oy, mut cx0, mut cy0, mut cx1, mut cy1) = (0i32, 0i32, 0i32, 0i32, top_w_i, top_h_i);
        for win in chain.iter().rev() {
            let Some((wx, wy, ww, wh)) = win.cached_physical_bounds() else { return true; };
            ox += wx; oy += wy;
            cx0 = cx0.max(ox); cy0 = cy0.max(oy);
            cx1 = cx1.min(ox + ww); cy1 = cy1.min(oy + wh);
        }
        if cx1 <= cx0 || cy1 <= cy0 { return true; }
        let Ok(visible_clip) = PixelRect::new(i64::from(cx0), i64::from(cy0), (cx1 - cx0) as u32, (cy1 - cy0) as u32) else { return true; };
        if let Some(mut list) = commands {
            drop(slot);
            let damage = context.0.clip.rectangles();
            let mut submit = |mut pass: crate::gpu::GpuDrawList| {
                if !pass.place_child(ox.into(), oy.into(), visible_clip, top_w, top_h) { return; }
                if let Some(batch) = batch.as_deref_mut() { batch.record(&toplevel, pass); }
                else { toplevel.render_gpu_pass(&pass, true); }
            };
            if !list.scrolls.is_empty() {
                debug_assert_eq!(damage.len(), 1);
                submit(list);
            } else if let Some((last, earlier)) = damage.split_last() {
                for &rect in earlier { list.clip = rect; submit(list.clone()); }
                list.clip = *last;
                submit(list);
            }
            return true;
        }
        let source = context.0.surface.borrow();
        let (src_w, src_h) = (source.dimensions().width() as usize, source.dimensions().height() as usize);
        let clear_bg = self.opaque_clear_pixel();
        let alpha = context.0.alpha;
        let mut list = crate::gpu::GpuDrawList::new(top_w, top_h, visible_clip);
        list.clear_clip = false;
        let (mut ux0, mut uy0, mut ux1, mut uy1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for clip in context.0.clip.rectangles() {
            let (dx0, dy0) = ((ox + clip.x() as i32).max(cx0), (oy + clip.y() as i32).max(cy0));
            let (dx1, dy1) = ((ox + clip.right() as i32).min(cx1), (oy + clip.bottom() as i32).min(cy1));
            if dx1 <= dx0 || dy1 <= dy0 { continue; }
            let (sx0, sy0, cw, ch) = ((dx0 - ox).max(0) as usize, (dy0 - oy).max(0) as usize, (dx1 - dx0) as usize, (dy1 - dy0) as usize);
            if sx0 + cw > src_w || sy0 + ch > src_h { continue; }
            let mut pixels = Vec::with_capacity(cw * ch);
            for row in 0..ch {
                let start = (sy0 + row) * src_w + sx0;
                let slice = &source.pixels()[start..start + cw];
                if alpha || source.known_opaque() || RgbaPixel::all_opaque(slice) { pixels.extend_from_slice(slice); }
                else { pixels.extend(slice.iter().map(|p| p.source_over(clear_bg))); }
            }
            if let Ok(dst_rect) = PixelRect::new(i64::from(dx0), i64::from(dy0), cw as u32, ch as u32) {
                self.clip_wayland_pixels(&mut pixels, sx0 as i64, sy0 as i64, cw);
                ux0 = ux0.min(dx0); uy0 = uy0.min(dy0); ux1 = ux1.max(dx1); uy1 = uy1.max(dy1);
                list.ops.push(crate::gpu::GpuDrawOp::ImageQuad {
                    rect: dst_rect, clip: dst_rect, src_w: cw as u32, src_h: ch as u32,
                    pixels: crate::gpu::QuadPixels::Owned(pixels),
                });
            }
        }
        if list.ops.is_empty() { return true; }
        if let Ok(damage_clip) = PixelRect::new(i64::from(ux0), i64::from(uy0), (ux1 - ux0) as u32, (uy1 - uy0) as u32) {
            list.clip = damage_clip;
        }
        drop(slot);
        if let Some(batch) = batch { batch.record(&toplevel, list); } else { toplevel.render_gpu_pass(&list, true); }
        true
    }

    async fn upload_frame(&self, context: &GdkDrawingContext, mut batch: Option<&mut GpuFrameBatch>) -> Result<(), GdkWindowError> {
        self.check_upload_backing(context)?;
        if let Some(mut list) = context.take_gpu_draw_list() {
            if self.0.display.0.worker.is_wayland() && self.0.window_type.get() != GdkNativeWindowType::Toplevel {
                self.try_wayland_child_gpu_present(context, batch, Some(list));
                return Ok(());
            }
            let damage = context.0.clip.rectangles();
            if damage.len() > 1 && self.begin_gpu_2d_frame(list.width, list.height, context.0.alpha) == Some(false)
                && let Some((last, earlier)) = damage.split_last() {
                    for &rect in earlier {
                        list.clip = rect;
                        if let Some(batch) = batch.as_deref_mut() {
                            batch.record(self, list.clone());
                        } else if !self.render_gpu_pass(&list, false) {
                            return Ok(());
                        }
                    }
                    list.clip = *last;
                }
            if let Some(batch) = batch { batch.record(self, list); return Ok(()); }
            if self.render_gpu_pass(&list, true) { return Ok(()); }
            self.0.raster.full_damage.set(true);
        }
        if context.0.clip.rectangles().is_empty() { return Ok(()); }
        let dimensions = context.0.surface.borrow().dimensions();
        let backing_matches = self.0.raster.surface.borrow().as_ref().is_some_and(|s| s.borrow().dimensions() == dimensions);
        if !backing_matches {
            let geometry = self.get_geometry().await?;
            self.check_upload_backing(context)?;
            if dimensions.width() != u32::from(geometry.native.geometry.width) || dimensions.height() != u32::from(geometry.native.geometry.height) {
                return Err(invalid_ctx());
            }
        }
        let dirty = context.0.clip.rectangles().iter().fold(None, |acc: Option<PixelRect>, r| {
            Some(match acc {
                None => *r,
                Some(a) => {
                    let (x0, y0) = (a.x().min(r.x()), a.y().min(r.y()));
                    let (x1, y1) = ((a.x() + i64::from(a.width())).max(r.x() + i64::from(r.width())), (a.y() + i64::from(a.height())).max(r.y() + i64::from(r.height())));
                    PixelRect::new(x0, y0, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32).unwrap_or(a)
                }
            })
        });
        if self.try_gpu_present(&context.0.surface.borrow(), context.0.alpha, dirty) { return Ok(()); }
        if self.try_wayland_child_gpu_present(context, batch.as_deref_mut(), None) { return Ok(()); }
        let graphics = self.graphics_context().await?;
        self.check_upload_backing(context)?;
        // Multiple windows already share a batch. A single wl_shm surface
        // also needs one when the frame arrives in disjoint rectangles.
        #[cfg(target_os = "linux")]
        let regions = if batch.is_none() && context.0.clip.rectangles().len() > 1 {
            self.0.display.0.worker.begin_wayland_frame()
        } else { None };
        for clip in context.0.clip.rectangles() {
            let op = self.surface_upload(graphics, &context.0.surface.borrow(), *clip, context.0.alpha)?;
            let X11OperationResult::SurfaceUploaded(request) = self.execute(op).await? else { return Err(wrong_reply()); };
            self.check_upload_backing(context)?;
            if *clip == dimensions.bounds() {
                self.0.raster.full_upload.set(request.map(|r| r.sequence));
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(guard) = regions { self.finish_wayland_batch(guard).await?; }
        #[cfg(feature = "render-diagnostics")]
        self.record_submission(context.0.clip.rectangles().len());
        Ok(())
    }

    fn clip_wayland_pixels(&self, pixels: &mut [RgbaPixel], mut x: i64, mut y: i64, stride: usize) {
        let mut window = self.clone();
        for _ in 0..64 {
            let Some((dx, dy, w, h)) = window.cached_physical_bounds() else { break };
            let radii = window.0.raster.rounded.get();
            if radii.iter().any(|&r| r > 0.0) {
                let scale = window.get_scale_factor();
                let factor = f64::from(scale.numerator()) / f64::from(scale.denominator());
                clip_rounded_pixels(pixels, stride, x, y, w, h, radii.map(|r| r * factor));
            }
            if let Some(GdkWindowInputShape { rectangles: Some(rects), x: sx, y: sy }) = window.0.raster.bounding.borrow().as_ref() {
                for (row, line) in pixels.chunks_mut(stride).enumerate() {
                    let py = y + row as i64 - i64::from(*sy);
                    let spans: Vec<_> = rects.iter().filter(|r| r.y() <= py && py < r.bottom()).map(|r| (r.x(), r.right())).collect();
                    let mut start = x - i64::from(*sx);
                    for px in line {
                        if !spans.iter().any(|&(l, r)| l <= start && start < r) { *px = RgbaPixel::TRANSPARENT; }
                        start += 1;
                    }
                }
            }
            let Some(id) = window.0.native_parent.get() else { break };
            let Some(parent) = self.0.display.0.windows.borrow().get(&id).and_then(Weak::upgrade) else { break };
            x += i64::from(dx); y += i64::from(dy);
            window = GdkWindow(parent);
        }
    }

    fn surface_upload(&self, context: crate::x11::X11GraphicsContext, source: &CpuSurface, clip: PixelRect, alpha: bool) -> Result<X11Operation, GdkWindowError> {
        let dimensions = PixelDimensions::new(clip.width(), clip.height()).map_err(|_| coord_range())?;
        let width = source.dimensions().width() as usize;
        if clip.x() < 0 || clip.y() < 0 || clip.right() > width as i64 || clip.bottom() > i64::from(source.dimensions().height()) {
            return Err(wrong_reply());
        }
        let copy = alpha || source.known_opaque();
        let mut pixels = Vec::with_capacity(dimensions.pixel_count() as usize);
        if copy && clip.width() as usize == width {
            pixels.extend_from_slice(&source.pixels()[clip.y() as usize * width..clip.bottom() as usize * width]);
        } else {
            let clear_bg = self.opaque_clear_pixel();
            for y in clip.y()..clip.bottom() {
                let start = y as usize * width + clip.x() as usize;
                let row = &source.pixels()[start..start + clip.width() as usize];
                if copy || RgbaPixel::all_opaque(row) { pixels.extend_from_slice(row); }
                else { pixels.extend(row.iter().map(|p| p.source_over(clear_bg))); }
            }
        }
        let masked = alpha || self.0.display.0.worker.is_wayland();
        if masked {
            self.clip_wayland_pixels(&mut pixels, clip.x(), clip.y(), clip.width() as usize);
        }
        Ok(X11Operation::UploadSurface {
            window: self.native_window(),
            context,
            surface: CpuSurface::from_upload(dimensions, pixels, !masked).map_err(surface_err)?,
            position: crate::x11::X11ImagePosition {
                x: i16::try_from(clip.x()).map_err(|_| coord_range())?,
                y: i16::try_from(clip.y()).map_err(|_| coord_range())?,
            },
        })
    }

    pub fn connect_draw(&self, callback: impl Fn(&GdkWindowDraw) + 'static) -> HandlerId {
        self.0.raster.draw.connect(move |draw| { callback(draw); None })
    }

    pub(crate) fn connect_native_draw<F: std::future::Future<Output = ()> + 'static>(&self, callback: impl Fn(GdkWindowDraw) -> F + 'static) -> HandlerId {
        self.0.raster.draw.connect(move |draw| Some(Box::pin(callback(draw.clone()))))
    }

    pub fn disconnect_draw(&self, handler: HandlerId) -> bool { self.0.raster.draw.disconnect(handler) }

    pub(crate) fn set_background_rgba(&self, color: Option<GdkRgba>) -> Result<(), GdkWindowError> {
        let prev = self.0.raster.background.borrow().as_ref().and_then(GdkBackgroundPattern::rgba_color);
        if color.is_some() && color == prev { return Ok(()); }
        let pattern = color.map(GdkBackgroundPattern::rgba).transpose()?;
        self.set_background_pattern(pattern.as_ref())
    }

    pub(crate) fn set_background_pixel(&self, color: Option<RgbaPixel>) -> Result<(), GdkWindowError> {
        self.set_background_rgba(color.map(pixel_rgba))
    }

    pub fn set_background_pattern(&self, pattern: Option<&GdkBackgroundPattern>) -> Result<(), GdkWindowError> {
        if self.0.input_only || self.is_destroyed() { return Ok(()); }
        *self.0.raster.background.borrow_mut() = pattern.cloned();
        if self.get_display().is_closed() { return Ok(()); }
        let native = match pattern {
            None => crate::x11::X11WindowBackground::ParentRelative,
            Some(p) => p.rgba_color().map_or(crate::x11::X11WindowBackground::None, crate::x11::X11WindowBackground::Solid),
        };
        self.0.display.0.worker.submit(X11Operation::WindowCore {
            window: self.native_window(),
            operation: X11CoreWindowOperation::SetBackground(native),
        }).map_err(|e| worker_err(e.error))?.detach();
        Ok(())
    }

    pub fn get_background_pattern(&self) -> Option<GdkBackgroundPattern> { self.0.raster.background.borrow().clone() }

    pub(crate) async fn invalidate_region(&self, region: &GdkWindowRegion, invalidate_children: bool) -> Result<(), GdkWindowError> {
        if invalidate_children { self.invalidate_maybe_recurse(region, |_| true).await }
        else { self.invalidate_local_region(region) }
    }

    fn accepts_invalidation(&self, region: &GdkWindowRegion) -> Result<bool, GdkWindowError> {
        self.live()?;
        Ok(!self.0.input_only && self.native_window().id() != self.0.screen_root && !region.is_empty() && self.is_logically_viewable()?)
    }

    fn commit_invalidation(&self, region: GdkWindowRegion) {
        let bounds = self.backing_bounds();
        let mut dirty = self.0.raster.dirty.borrow_mut();
        for rect in region.rectangles {
            if let Some(b) = bounds {
                if let Some(clip) = rect.intersection(b) {
                    self.0.raster.scroll_only.set(false);
                    dirty.union_rectangle(clip);
                }
            } else {
                self.0.raster.scroll_only.set(false);
                dirty.union_rectangle(rect);
            }
        }
    }

    fn backing_bounds(&self) -> Option<PixelRect> {
        self.0.raster.surface.borrow().as_ref().and_then(|s| s.try_borrow().ok().map(|p| p.dimensions().bounds()))
    }

    pub(crate) fn invalidate_backing(&self, scroll: bool) -> Result<bool, GdkWindowError> {
        let Some(bounds) = self.backing_bounds() else { return Ok(false); };
        let raster = &self.0.raster;
        let only_scroll = scroll && (raster.scroll_only.get() || raster.dirty.borrow().is_empty());
        self.invalidate_local_region(&GdkWindowRegion::new([bounds]))?;
        raster.scroll_only.set(only_scroll);
        Ok(true)
    }

    pub(crate) fn invalidate_backing_rows(&self, top: u32, rows: u32) -> Result<bool, GdkWindowError> {
        let Some(bounds) = self.backing_bounds() else { return Ok(false); };
        if let Some(band) = PixelRect::new(bounds.x(), i64::from(top), bounds.width(), rows).ok().and_then(|b| b.intersection(bounds)) {
            self.invalidate_local_region(&GdkWindowRegion::new([band]))?;
        }
        Ok(true)
    }

    // A shape change can expose the entire window. Only skip the repair
    // if the server generated the event before a completed full upload.
    fn already_uploaded(&self, sequence: Option<u64>) -> bool {
        matches!((sequence, self.0.raster.full_upload.get()), (Some(seq), Some(start)) if seq < start)
    }

    fn answer_exposed(&self, region: &GdkWindowRegion) -> Result<(), GdkWindowError> {
        match self.resend_retained(region) {
            Ok(true) => Ok(()),
            Ok(false) => self.render_exposed(region),
            Err(ref err) if err.has_tag("x11 worker: backpressure") => self.render_exposed(region),
            Err(error) => Err(error),
        }
    }

    fn render_exposed(&self, region: &GdkWindowRegion) -> Result<(), GdkWindowError> {
        self.invalidate_local_region(region)?;
        if let Some(clock) = self.frame_clock_snapshot()? {
            clock.request_phase(crate::frame_pacing::GdkFramePhases::phase(crate::frame_pacing::GdkFramePhase::Paint)).map_err(clock_err)?;
        }
        Ok(())
    }

    pub(crate) fn mark_overlay(&self) { self.0.raster.overlay.set(true); }

    fn wayland_frame_origin(&self) -> Option<(i64, i64)> {
        if self.0.window_type.get() == GdkNativeWindowType::Toplevel { return Some((0, 0)); }
        let (_, chain) = self.wayland_frame_tree()?;
        chain.iter().try_fold((0, 0), |(x, y), child| {
            let (dx, dy, _, _) = child.cached_physical_bounds()?;
            Some((x + i64::from(dx), y + i64::from(dy)))
        })
    }

    fn is_mapped_drawing_child_of(&self, parent: &Self) -> bool {
        self.0.native_parent.get() == Some(parent.native_window().id()) && !self.0.input_only && self.0.mapped.get() && !self.is_destroyed()
    }

    fn resend_retained(&self, region: &GdkWindowRegion) -> Result<bool, GdkWindowError> {
        let raster = &self.0.raster;
        let (Some(alpha), Some(graphics)) = (raster.whole.get(), raster.graphics.get()) else { return Ok(false); };
        if raster.full_damage.get() || self.current_paint().is_some() || !self.accepts_invalidation(region)? {
            return Ok(false);
        }
        if self.0.display.0.worker.is_wayland()
            && self.0.display.registered().iter().any(|c| c.is_mapped_drawing_child_of(self))
        {
            return Ok(false);
        }
        let Some(surface) = raster.surface.borrow().clone() else { return Ok(false); };
        let source = surface.borrow();
        let clips = region.intersection(source.dimensions().bounds());
        for clip in clips.rectangles() {
            let op = self.surface_upload(graphics, &source, *clip, alpha)?;
            self.0.display.0.worker.submit(op).map_err(|e| worker_err(e.error))?.detach();
        }
        #[cfg(feature = "render-diagnostics")]
        if !clips.is_empty() { self.record_submission(clips.rectangles().len()); }
        Ok(true)
    }

    fn invalidate_local_region(&self, region: &GdkWindowRegion) -> Result<(), GdkWindowError> {
        if !self.accepts_invalidation(region)? { return Ok(()); }
        self.commit_invalidation(region.clone());
        Ok(())
    }

    pub(crate) async fn invalidate_rect(&self, rectangle: Option<PixelRect>, invalidate_children: bool) -> Result<(), GdkWindowError> {
        let rect = match rectangle {
            Some(r) => r,
            None => self.get_geometry().await?.native_bounds()?,
        };
        self.invalidate_region(&GdkWindowRegion::new([rect]), invalidate_children).await
    }

    pub(crate) async fn invalidate_maybe_recurse(&self, region: &GdkWindowRegion, predicate: impl Fn(&GdkWindow) -> bool) -> Result<(), GdkWindowError> {
        struct Work { window: GdkWindow, region: GdkWindowRegion, children: std::vec::IntoIter<GdkWindow> }
        let mut pending = Vec::new();
        if self.accepts_invalidation(region)? {
            pending.push(Work { window: self.clone(), region: region.clone(), children: self.get_children().await?.into_iter() });
        }
        while let Some(mut work) = pending.pop() {
            let Some(child) = work.children.next() else {
                if !work.window.is_destroyed() { work.window.invalidate_local_region(&work.region)?; }
                continue;
            };
            let parent_region = work.region.clone();
            pending.push(work);
            if child.is_destroyed() || child.0.input_only || !child.is_logically_viewable()? || !predicate(&child) { continue; }
            let [x, y] = child.damage_position().await?;
            let region = parent_region.translated(-x, -y)?;
            if child.accepts_invalidation(&region)? {
                pending.push(Work { children: child.get_children().await?.into_iter(), window: child, region });
            }
        }
        Ok(())
    }

    fn take_damage(&self, bounds: PixelRect) -> GdkWindowRegion {
        let dirty = std::mem::take(&mut *self.0.raster.dirty.borrow_mut());
        if self.0.raster.full_damage.replace(false) { GdkWindowRegion::new([bounds]) } else { dirty.intersection(bounds) }
    }

    pub(crate) async fn process_updates(&self, update_children: bool) -> Result<(), GdkWindowError> {
        self.live()?;
        let registered = update_children.then(|| self.0.display.registered()).unwrap_or_default();
        let shared_surface = self.0.display.0.worker.is_wayland();
        let mut affected = Vec::new();
        let mut pending = vec![self.clone()];
        while let Some(window) = pending.pop() {
            if shared_surface && window.0.window_type.get() == GdkNativeWindowType::Child && !window.is_logically_viewable()? {
                continue;
            }
            let id = window.native_window().id();
            pending.extend(registered.iter().rev().filter(|c| c.0.logical_parent.get() == Some(id) && !c.is_destroyed()).cloned());
            affected.push(window);
        }
        let overlays: Vec<_> = affected.iter().enumerate()
            .filter(|(_, w)| shared_surface && w.0.raster.overlay.get())
            .filter_map(|(i, w)| Some((i, w.clone(), w.wayland_frame_origin()?)))
            .collect();
        let mut uploads = Vec::with_capacity(affected.len());
        for (index, window) in affected.into_iter().enumerate() {
            if !window.0.raster.full_damage.get() && window.0.raster.dirty.borrow().is_empty() { continue; }
            if window.is_destroyed() || window.0.input_only || window.0.raster.freeze.get() != 0
                || window.toplevel_updates_frozen()? || window.0.raster.active.get().is_some()
            { continue; }
            let backing = window.raster_backing().await?;
            let raster = &window.0.raster;
            let scroll = raster.scroll_only.replace(false) && !raster.full_damage.get();
            let bounds = backing.dimensions.bounds();
            let region = window.take_damage(bounds);
            if region.is_empty() { continue; }
            let context = match window.begin_frame_with_backing(&region, backing) {
                Ok(c) => c,
                Err(error) => { window.0.raster.full_damage.set(true); return Err(error); }
            };
            let origin = (!overlays.is_empty()).then(|| window.wayland_frame_origin()).flatten();
            if scroll && shared_surface && region.rectangles() == [bounds] {
                let covered = overlays.iter().any(|&(z, ref overlay, (ox, oy))| {
                    if z <= index { return false; }
                    let (Some((x, y)), Some(rect)) = (origin, overlay.backing_bounds()) else { return true; };
                    rect.translated(ox - x, oy - y).map_or(true, |r| r.intersection(bounds).is_some())
                });
                context.0.scroll.set(!covered);
            }
            let draw = GdkWindowDraw { window: window.clone(), context: context.clone() };
            let handlers = &window.0.raster.draw;
            for id in handlers.snapshot_ids() {
                if let Some(pending) = handlers.invoke(id, &draw).flatten() { pending.await; }
            }
            if shared_surface {
                let full = context.0.gpu_draw_list.borrow().as_ref().is_some_and(|list| {
                    window.begin_gpu_2d_frame(list.width, list.height, context.0.alpha) == Some(true)
                });
                let damage = if full { GdkWindowRegion::new([context.0.surface.borrow().dimensions().bounds()]) } else { region };
                if let Some((x, y)) = origin {
                    for &(z, ref overlay, (ox, oy)) in &overlays {
                        if z > index { overlay.commit_invalidation(damage.translated(x - ox, y - oy)?); }
                    }
                }
                for child in &registered {
                    if !child.is_mapped_drawing_child_of(&window) { continue; }
                    if let Some((x, y, _, _)) = child.cached_physical_bounds() {
                        child.commit_invalidation(damage.translated(-i64::from(x), -i64::from(y))?);
                    }
                }
            }
            uploads.push(window.finish_drawing(context)?);
        }
        #[cfg(target_os = "linux")]
        let batch = if uploads.len() > 1 { self.0.display.0.worker.begin_wayland_frame() } else { None };
        let mut gpu = (uploads.len() > 1 && shared_surface).then(GpuFrameBatch::default);
        for upload in uploads { upload.submit(gpu.as_mut()).await?; }
        if let Some(gpu) = gpu { gpu.present(); }
        #[cfg(target_os = "linux")]
        if let Some(guard) = batch { self.finish_wayland_batch(guard).await?; }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    async fn finish_wayland_batch(&self, guard: crate::wayland::WaylandFrameBatch) -> Result<(), GdkWindowError> {
        drop(guard);
        self.execute(X11Operation::Desktop(X11DesktopOperation::Flush)).await?;
        Ok(())
    }
}

fn normalized_corner_radii(w: f64, h: f64, radii: [f64; 4]) -> [f64; 4] {
    let mut r = radii.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
    let ratio = |extent: f64, sum: f64| if sum > extent && sum > 0.0 { extent / sum } else { 1.0 };
    let factor = ratio(w, r[0] + r[1]).min(ratio(w, r[3] + r[2])).min(ratio(h, r[0] + r[3])).min(ratio(h, r[1] + r[2]));
    for value in &mut r { *value *= factor; }
    r
}

pub(crate) fn clip_rounded_pixels(pixels: &mut [RgbaPixel], stride: usize, x: i64, y: i64, w: i32, h: i32, radii: [f64; 4]) {
    let radii = normalized_corner_radii(f64::from(w), f64::from(h), radii);
    for (corner, r) in radii.into_iter().enumerate() {
        if r <= 0.0 { continue; }
        let (right, bottom) = (matches!(corner, 1 | 2), corner >= 2);
        let cx = if right { f64::from(w) - r } else { r };
        let cy = if bottom { f64::from(h) - r } else { r };
        let cols = if right { (cx.floor() as i64 - x).max(0) as usize..stride } else { 0..stride.min((cx.ceil() as i64 - x).max(0) as usize) };
        for (row, line) in pixels.chunks_exact_mut(stride).enumerate() {
            let dy = (y + row as i64) as f64 + 0.5 - cy;
            if (dy > 0.0) != bottom { continue; }
            for col in cols.clone() {
                let dx = (x + col as i64) as f64 + 0.5 - cx;
                let coverage = (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
                let new_alpha = line[col].alpha.min((255.0 * coverage).round() as u8);
                if new_alpha == 0 {
                    line[col] = RgbaPixel::TRANSPARENT;
                } else {
                    line[col].alpha = new_alpha;
                }
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct GdkDirectDrawing {
    window: WeakGdkWindow,
    backing_epoch: u64,
    surface: Rc<RefCell<CpuSurface>>,
    graphics: crate::x11::X11GraphicsContext,
    alpha: bool,
}

impl GdkDirectDrawing {
    pub(crate) fn window(&self) -> Option<GdkWindow> {
        self.window.upgrade().filter(|w| {
            w.live().is_ok() && w.0.raster.backing_epoch.get() == self.backing_epoch
                && (w.0.raster.active.get().is_none() || w.current_paint().is_some())
        })
    }

    pub(crate) fn dimensions(&self) -> PixelDimensions { self.surface.borrow().dimensions() }

    pub(crate) fn with_surface<T, E: From<GdkWindowError>>(
        &self,
        touched: &GdkWindowRegion,
        operation: impl FnOnce(&mut CpuSurface) -> Result<T, E>,
    ) -> Result<T, E> {
        let window = self.window().ok_or_else(invalid_ctx)?;
        let result = operation(&mut self.surface.borrow_mut())?;
        let source = self.surface.borrow();
        let clips = touched.intersection(source.dimensions().bounds());
        for clip in clips.rectangles() {
            let op = window.surface_upload(self.graphics, &source, *clip, self.alpha)?;
            window.0.display.0.worker.submit(op).map_err(|e| worker_err(e.error))?.detach();
        }
        #[cfg(feature = "render-diagnostics")]
        if !clips.is_empty() { window.record_submission(clips.rectangles().len()); }
        Ok(result)
    }
}

impl GdkWindow {
    pub(crate) fn current_paint(&self) -> Option<GdkDrawingContext> {
        self.0.raster.current.borrow().clone().and_then(|c| c.upgrade()).filter(GdkDrawingContext::is_valid)
    }

    pub(crate) async fn begin_direct_drawing(&self) -> Result<GdkDirectDrawing, GdkWindowError> {
        self.live()?;
        if self.0.input_only { return Err(wrong_type()); }
        let graphics = self.graphics_context().await?;
        let backing = self.raster_backing().await?;
        if self.0.raster.active.get().is_some() && self.current_paint().is_none() { return Err(invalid_ctx()); }
        let (alpha, dimensions) = (backing.alpha, backing.dimensions);
        let previous = self.0.raster.surface.borrow().clone();
        let surface = match previous.filter(|s| s.borrow().dimensions() == dimensions) {
            Some(s) => s,
            None => {
                let clear = if alpha { RgbaPixel::TRANSPARENT } else { self.opaque_clear_pixel() };
                let surface = Rc::new(RefCell::new(CpuSurface::new(dimensions, clear).map_err(surface_err)?));
                *self.0.raster.surface.borrow_mut() = Some(surface.clone());
                self.0.raster.whole.set(None);
                surface
            }
        };
        Ok(GdkDirectDrawing { window: self.downgrade(), backing_epoch: backing.epoch, surface, graphics, alpha })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdkNativeWindowType { Toplevel, Child, Temporary, Foreign }

const MOVE_RESIZE_GRAB_OFFSET: i32 = -100;
const MOVE_RESIZE_GRAB_EDGE: i32 = 10;
const MOVE_RESIZE_BUTTON_STATE: u16 = 0x1f << 8;

struct GdkMoveResizeEmulation {
    window: GdkWindow,
    grab_window: GdkWindow,
    edge: Option<crate::x11::X11ResizeEdge>,
    button: u8,
    pointer: (f64, f64),
    origin: (f64, f64),
    size: (f64, f64),
    hints: Option<GdkGeometryHints>,
}

impl GdkMoveResizeEmulation {
    fn geometry(&self, root_x: f64, root_y: f64) -> Result<X11WindowGeometry, GdkWindowError> {
        use crate::x11::X11ResizeEdge::*;
        let (root_dx, root_dy) = (root_x - self.pointer.0, root_y - self.pointer.1);
        let (root_scale, local_scale) = (self.window.get_root_scale_factor(), self.window.get_scale_factor());
        let local_delta = |v| scaled_native(root_scale, v) * f64::from(local_scale.denominator()) / f64::from(local_scale.numerator());
        let (dx, dy) = (local_delta(root_dx), local_delta(root_dy));
        let ((mut x, mut y), (mut width, mut height)) = (self.origin, self.size);
        match self.edge {
            None => { x += root_dx; y += root_dy; }
            Some(edge) => {
                if matches!(edge, NorthWest | West | SouthWest) { x += root_dx; width -= dx; }
                if matches!(edge, NorthEast | East | SouthEast) { width += dx; }
                if matches!(edge, NorthWest | North | NorthEast) { y += root_dy; height -= dy; }
                if matches!(edge, SouthWest | South | SouthEast) { height += dy; }
                x = x.max(0.0); y = y.max(0.0); width = width.max(1.0); height = height.max(1.0);
                if let Some(hints) = self.hints {
                    let (w, h) = hints.constrain_size(width as i32, height as i32)?;
                    width = f64::from(w); height = f64::from(h);
                }
            }
        }
        Ok(X11WindowGeometry {
            x: native_coordinate(root_scale, x)?,
            y: native_coordinate(root_scale, y)?,
            width: native_size(local_scale, width)?,
            height: native_size(local_scale, height)?,
        })
    }
}

impl GdkWindow {
    async fn emulate_move_resize(&self, device: &GdkDevice, edge: Option<crate::x11::X11ResizeEdge>, button: u8, root_x: f64, root_y: f64) -> Result<(), GdkWindowError> {
        let display = self.0.display.clone();
        if display.0.move_resize.borrow().is_some() { return Ok(()); }
        let geometry = self.get_geometry().await?;
        let hints = self.native_geometry_hints().await?;
        let gravity = hints.and_then(|h| h.gravity);
        let origin = if gravity == Some(GdkGravity::Static) {
            let o = self.get_origin().await?;
            (o.x, o.y)
        } else {
            let frame = self.get_frame_extents().await?;
            let scale = self.get_root_scale_factor();
            unmoving_origin(gravity, &frame, scale.physical_to_logical(i64::from(geometry.native.geometry.width)), scale.physical_to_logical(i64::from(geometry.native.geometry.height)))
        };
        let root = self.tree().await?.root;
        let grab = X11WindowGeometry {
            x: native_coordinate(ScaleFactor::default(), f64::from(MOVE_RESIZE_GRAB_OFFSET))?,
            y: native_coordinate(ScaleFactor::default(), f64::from(MOVE_RESIZE_GRAB_OFFSET))?,
            width: native_extent(ScaleFactor::default(), f64::from(MOVE_RESIZE_GRAB_EDGE))?,
            height: native_extent(ScaleFactor::default(), f64::from(MOVE_RESIZE_GRAB_EDGE))?,
        };
        let events = X11EventMask::from_bits(0).map_err(x11_err)?;
        let grab_window = display.create_input_only_with_policy(root, grab, events, self.get_scale_factor(), true).await?;
        if display.0.move_resize.borrow().is_some() {
            drop(grab_window.destroy_queued()?);
            return Ok(());
        }
        let weak = display.downgrade();
        grab_window.connect_event(move |ev| { if let Some(d) = weak.upgrade() { d.move_resize_event(ev); } });
        display.0.move_resize.replace(Some(GdkMoveResizeEmulation {
            window: self.clone(), grab_window: grab_window.clone(), edge, button,
            pointer: (root_x, root_y), origin, size: (geometry.width, geometry.height), hints,
        }));
        if let Err(error) = grab_window.show_unraised().await {
            display.finish_move_resize();
            return Err(error);
        }
        let granted = match device.get_seat() {
            Some(seat) => matches!(seat.grab(&grab_window, crate::gdk_device::GdkSeatCapabilities::POINTER, false, None, None, None).await, Ok(crate::gdk_device::GdkGrabStatus::Success)),
            None => false,
        };
        if !granted { display.finish_move_resize(); }
        Ok(())
    }

    pub(crate) fn move_resize_input_event(&self, generic: &crate::x11::X11GenericEvent) {
        let display = &self.0.display;
        let button = match display.0.move_resize.borrow().as_ref() {
            Some(state) if Rc::ptr_eq(&state.grab_window.0, &self.0) => state.button,
            _ => return,
        };
        let (header, body) = (generic.header(), generic.additional());
        let evtype = generic.event_type();
        if !matches!(evtype, XI_MOTION | XI_BUTTON_RELEASE) { return; }
        let Some(buttons_len) = xi_u16(body, XI_DEVICE_BUTTONS_LEN) else { return };
        let buttons_end = XI_DEVICE_MASKS + usize::from(buttons_len) * 4;
        let (Some(x), Some(y), Some(detail), Some(mods), Some(buttons), Some(group)) = (
            xi_fixed16(body, XI_ROOT_X), xi_fixed16(body, XI_ROOT_Y), xi_u32(header, XI_HEADER_DETAIL),
            xi_u32(body, XI_DEVICE_EFFECTIVE_MODS), body.get(XI_DEVICE_MASKS..buttons_end), body.get(XI_DEVICE_EFFECTIVE_GROUP),
        ) else { return };
        let finish = if evtype == XI_MOTION {
            let mask = if button == 0 { 0 } else { crate::gdk_event::GDK_BUTTON1_MASK << (button - 1) };
            xi_state(mods, buttons, *group) & mask == 0
        } else {
            detail == u32::from(button)
        };
        display.move_resize_to(x.trunc() as i64, y.trunc() as i64, finish);
    }

    async fn native_geometry_hints(&self) -> Result<Option<GdkGeometryHints>, GdkWindowError> {
        let Some(words) = self.words(b"WM_NORMAL_HINTS", WINDOW_WM_SIZE_HINTS_ATOM).await? else { return Ok(None); };
        if words.len() < crate::x11::X11_NORMAL_SIZE_HINT_WORDS { return Err(wrong_reply()); }
        let scale = self.get_scale_factor();
        let flags = words[0];
        let pair = |flag: u32, idx: usize| -> Result<Option<(i32, i32)>, GdkWindowError> {
            if flags & flag == 0 { return Ok(None); }
            let logical = |w: u32| i32_value(scale.physical_to_logical(i64::from(w as i32)).round() as i64);
            Ok(Some((logical(words[idx])?, logical(words[idx + 1])?)))
        };
        let aspect = if flags & NORMAL_HINT_ASPECT != 0 {
            let ratio = |idx: usize| {
                let den = words[idx + 1] as i32;
                if den == 0 { return Err(wrong_reply()); }
                Ok(f64::from(words[idx] as i32) / f64::from(den))
            };
            Some((ratio(NORMAL_HINT_ASPECT_PAIR)?, ratio(NORMAL_HINT_ASPECT_PAIR + 2)?))
        } else { None };
        let gravity = (flags & NORMAL_HINT_GRAVITY != 0).then(|| gravity_from_word(words[NORMAL_HINT_GRAVITY_INDEX])).flatten();
        Ok(Some(GdkGeometryHints {
            minimum: pair(NORMAL_HINT_MIN_SIZE, NORMAL_HINT_MIN_PAIR)?,
            maximum: pair(NORMAL_HINT_MAX_SIZE, NORMAL_HINT_MAX_PAIR)?,
            base: pair(NORMAL_HINT_BASE_SIZE, NORMAL_HINT_BASE_PAIR)?,
            increments: pair(NORMAL_HINT_RESIZE_INC, NORMAL_HINT_INC_PAIR)?,
            aspect,
            gravity,
            user_position: flags & NORMAL_HINT_USER_POSITION != 0,
            user_size: flags & NORMAL_HINT_USER_SIZE != 0,
            program_position: flags & NORMAL_HINT_PROGRAM_POSITION != 0,
        }))
    }
}

fn gravity_from_word(word: u32) -> Option<GdkGravity> {
    use GdkGravity::*;
    [NorthWest, North, NorthEast, West, Center, East, SouthWest, South, SouthEast, Static]
        .into_iter().find(|g| *g as u32 == word)
}

fn unmoving_origin(gravity: Option<GdkGravity>, frame: &crate::geometry::LogicalRect, width: f64, height: f64) -> (f64, f64) {
    use GdkGravity::*;
    let half = |v: f64| (v / 2.0).trunc();
    let (cx, cy) = (frame.x + half(frame.width) - half(width), frame.y + half(frame.height) - half(height));
    let (right, bottom) = (frame.x + frame.width - width, frame.y + frame.height - height);
    match gravity {
        Some(North) => (cx, frame.y),
        Some(NorthEast) => (right, frame.y),
        Some(West) => (frame.x, cy),
        Some(Center) => (cx, cy),
        Some(East) => (right, cy),
        Some(SouthWest) => (frame.x, bottom),
        Some(South) => (cx, bottom),
        Some(SouthEast) => (right, bottom),
        _ => (frame.x, frame.y),
    }
}

impl GdkWindowDisplay {
    fn move_resize_event(&self, event: &X11Event) {
        let X11EventKind::Input(input) = &event.kind else { return };
        let finish = match input.kind {
            crate::x11::X11InputKind::Motion => input.state & MOVE_RESIZE_BUTTON_STATE == 0,
            crate::x11::X11InputKind::ButtonRelease => {
                Some(input.detail) == self.0.move_resize.borrow().as_ref().map(|s| s.button)
            }
            _ => return,
        };
        self.move_resize_to(i64::from(input.root_x), i64::from(input.root_y), finish);
    }

    fn move_resize_to(&self, root_x: i64, root_y: i64, finish: bool) {
        if let Some(state) = self.0.move_resize.borrow().as_ref() {
            let scale = state.window.get_root_scale_factor();
            if let Ok(geometry) = state.geometry(scale.physical_to_logical(root_x), scale.physical_to_logical(root_y)) {
                let window = state.window.native_window();
                let op = if state.edge.is_some() {
                    X11Operation::Configure { window, geometry }
                } else {
                    X11Operation::WindowCore { window, operation: X11CoreWindowOperation::Move { x: geometry.x, y: geometry.y } }
                };
                if !state.window.is_destroyed()
                    && let Ok(pending) = self.0.worker.submit(op) { drop(pending.detach()); }
            }
        }
        if finish { self.finish_move_resize(); }
    }

    fn finish_move_resize(&self) {
        if let Some(state) = self.0.move_resize.borrow_mut().take()
            && let Ok(Some(retire)) = state.grab_window.destroy_queued() { drop(retire); }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GdkWindowWindowClass { #[default] InputOutput, InputOnly }

#[derive(Clone)]
pub struct GdkWindowAttr {
    pub title: Option<String>,
    pub event_mask: GdkEventMask,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: i32,
    pub height: i32,
    pub wclass: GdkWindowWindowClass,
    pub visual: Option<crate::gdk_desktop::GdkVisual>,
    pub window_type: GdkNativeWindowType,
    pub cursor: Option<GdkCursor>,
    pub wmclass: Option<(String, String)>,
    pub override_redirect: Option<bool>,
    pub type_hint: Option<GdkWindowTypeHint>,
}

impl Default for GdkWindowAttr {
    fn default() -> Self {
        Self {
            title: None, event_mask: GdkEventMask::default(), x: None, y: None, width: 1, height: 1,
            wclass: GdkWindowWindowClass::InputOutput, visual: None, window_type: GdkNativeWindowType::Toplevel,
            cursor: None, wmclass: None, override_redirect: None, type_hint: None,
        }
    }
}

struct GdkWindowCreationParent {
    screen: Option<GdkNativeScreen>,
    root: X11PeerWindow,
    native: X11PeerWindow,
    logical: Option<GdkWindow>,
    scale: ScaleFactor,
}

impl GdkWindow {
    pub async fn new(display: &GdkWindowDisplay, parent: Option<&GdkWindowParent>, attributes: &GdkWindowAttr) -> Result<GdkWindow, GdkWindowError> {
        display.ensure_open()?;
        let site = display.creation_parent(parent).await?;
        let input_only = attributes.wclass == GdkWindowWindowClass::InputOnly;
        let root_parent = site.logical.is_none();
        let kind = match (input_only, attributes.window_type) {
            (true, _) if root_parent => GdkNativeWindowType::Temporary,
            (true, _) => GdkNativeWindowType::Child,
            (false, GdkNativeWindowType::Foreign) => return Err(wrong_type()),
            (false, GdkNativeWindowType::Toplevel | GdkNativeWindowType::Temporary) if !root_parent => return Err(wrong_type()),
            (false, kind) => kind,
        };
        let visual = match &attributes.visual {
            _ if input_only => None,
            Some(visual) => {
                let screen = site.screen.as_ref().ok_or_else(|| werr(ErrorKind::Unsupported, "gdk window: unsupported visual"))?;
                if visual.get_screen() != screen.identity() { return Err(wrong_display()); }
                Some(visual.native_description())
            }
            None => None,
        };
        let scale = site.scale;
        let geometry = X11WindowGeometry {
            x: native_coordinate(scale, f64::from(attributes.x.unwrap_or(0)))?,
            y: native_coordinate(scale, f64::from(attributes.y.unwrap_or(0)))?,
            width: native_extent(scale, f64::from(attributes.width.max(1)))?,
            height: native_extent(scale, f64::from(attributes.height.max(1)))?,
        };
        let override_redirect = kind == GdkNativeWindowType::Temporary || attributes.override_redirect == Some(true);
        let events = X11EventMask::from_bits(0).map_err(x11_err)?;
        let op = match visual {
            None if input_only => X11Operation::CreateInput { parent: site.root, geometry, events, override_redirect },
            Some(visual) => X11Operation::CreateOutputWithVisual { parent: site.root, geometry, events, visual, override_redirect },
            None => X11Operation::CreateOutput { parent: site.root, geometry, events, override_redirect },
        };
        let window = display.create_and_adopt(op, scale, kind, None).await?.window;
        if let Err(error) = window.initialize(&site, attributes, geometry).await {
            if let Ok(Some(retire)) = window.destroy_queued() { drop(retire); }
            return Err(error);
        }
        display.0.owned.borrow_mut().push(window.clone());
        Ok(window)
    }

    pub(crate) async fn register_delete_protocol(&self) -> Result<(), GdkWindowError> {
        match self.execute(X11Operation::RegisterDeleteWindow(self.native_window())).await? {
            X11OperationResult::DeleteWindowRegistered(_) => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    async fn initialize(&self, site: &GdkWindowCreationParent, attributes: &GdkWindowAttr, geometry: X11WindowGeometry) -> Result<(), GdkWindowError> {
        if self.is_toplevel_kind() { self.create_user_time_window().await?; }
        if site.native != site.root {
            let (parent, x, y) = (site.native, geometry.x, geometry.y);
            self.sent(X11CoreWindowOperation::Reparent { parent, x, y }).await?;
            self.0.native_parent.set(Some(parent.id()));
            let logical = site.logical.as_ref().map(GdkWindow::native_window);
            self.0.logical_parent.set(Some(logical.map_or(self.0.screen_root, |p| p.id())));
        }
        self.0.input_shape_specified.set(Some(false));
        if !self.0.input_only {
            self.0.raster.background.replace(Some(GdkBackgroundPattern::rgba(GdkRgba::new(0.0, 0.0, 0.0, 0.0))?));
        }
        self.set_events(attributes.event_mask).await?;
        if self.is_toplevel_kind() {
            let title = attributes.title.clone().unwrap_or_else(|| self.default_title());
            self.set_title(&title).await?;
            if let Some((name, class)) = &attributes.wmclass { self.set_window_class(name, class).await?; }
            self.register_delete_protocol().await?;
        }
        if let Some(cursor) = &attributes.cursor { self.set_cursor(Some(cursor)).await?; }
        if let Some(hint) = attributes.type_hint { self.set_type_hint(hint).await?; }
        Ok(())
    }

    fn default_title(&self) -> String {
        self.0.display.native_desktop().and_then(|d| d.program().get_application_name()).unwrap_or_default()
    }
}

impl GdkWindowDisplay {
    async fn creation_parent(&self, parent: Option<&GdkWindowParent>) -> Result<GdkWindowCreationParent, GdkWindowError> {
        let root_site = |screen: GdkNativeScreen| {
            if screen.get_display() != self.display() { return Err(wrong_display()); }
            let root = screen.get_root_window();
            Ok(GdkWindowCreationParent { root, native: root, logical: None, scale: screen.get_root_scale_factor(), screen: Some(screen) })
        };
        match parent {
            None => root_site(self.open_native_desktop()?.get_default_screen()),
            Some(GdkWindowParent::Root(screen)) => root_site(screen.clone()),
            Some(GdkWindowParent::Window(window)) => {
                window.live()?;
                if !Rc::ptr_eq(&self.0, &window.0.display.0) { return Err(wrong_display()); }
                let root = window.tree().await?.root;
                let native = window.get_geometry().await?.native.window;
                let foreign = window.0.window_type.get() == GdkNativeWindowType::Foreign;
                Ok(GdkWindowCreationParent {
                    screen: self.native_screen(root.id()), root, native,
                    logical: (!foreign).then(|| window.clone()), scale: window.get_scale_factor(),
                })
            }
            Some(GdkWindowParent::Peer(peer)) => {
                if !Rc::ptr_eq(&self.0, &peer.display.0) { return Err(wrong_display()); }
                let root = peer.tree().await?.root;
                Ok(GdkWindowCreationParent {
                    screen: self.native_screen(root.id()), root, native: peer.native_peer(),
                    logical: None, scale: peer.get_scale_factor(),
                })
            }
        }
    }

    pub async fn create(&self, geometry: X11WindowGeometry, events: X11EventMask, scale: ScaleFactor) -> Result<GdkWindow, GdkWindowError> {
        self.create_and_adopt(X11Operation::Create { geometry, events }, scale, GdkNativeWindowType::Toplevel, raw_logical_mask(events))
            .await.map(|c| c.window)
    }
}

impl GdkWindow {
    fn native_parent_scale(&self, tree: &X11TreeObservation) -> ScaleFactor {
        if tree.parent == Some(tree.root) { return self.get_root_scale_factor(); }
        tree.parent.and_then(|p| self.0.display.lookup_native_window(p.id()))
            .map_or(self.get_scale_factor(), |p| p.get_scale_factor())
    }

    pub(crate) async fn coords_to_parent(&self, x: f64, y: f64) -> Result<(f64, f64), GdkWindowError> {
        let tree = self.tree().await?;
        let geometry = self.get_geometry().await?;
        let (parent_scale, scale) = (self.native_parent_scale(&tree), self.get_scale_factor());
        let border = f64::from(geometry.native.border_width);
        let px = logical_native_float(scale, x)? + f64::from(geometry.native.geometry.x);
        let py = logical_native_float(scale, y)? + f64::from(geometry.native.geometry.y);
        Ok((native_logical_float(parent_scale, px + border)?, native_logical_float(parent_scale, py + border)?))
    }

    pub(crate) async fn register_dnd(&self) -> Result<(), GdkWindowError> {
        self.live()?;
        if self.0.dnd_registered.replace(true) { return Ok(()); }
        self.replace_words(b"XdndAware", b"ATOM", vec![GDK_NATIVE_XDND_VERSION]).await
    }

    #[cfg(target_os = "linux")]
    pub fn poll_wayland_dnd_events(&self) -> Vec<crate::wayland::WaylandDndEvent> {
        self.native_display().poll_wayland_dnd_events()
    }

    #[cfg(target_os = "linux")]
    pub fn set_wayland_dnd_event_callback(
        &self,
        callback: Option<std::sync::Arc<dyn Fn(crate::wayland::WaylandDndEvent) + Send + Sync>>,
    ) {
        self.native_display().set_wayland_dnd_event_callback(callback);
    }

    #[cfg(target_os = "linux")]
    pub fn connect_wayland_dnd_event(
        &self,
        callback: impl Fn(crate::wayland::WaylandDndEvent) + Send + Sync + 'static,
    ) -> Option<u64> {
        let target_window = self.native_window().id();
        self.native_display().connect_wayland_dnd_event(move |event| {
            let matches_window = match &event {
                crate::wayland::WaylandDndEvent::Enter { window_id, .. }
                | crate::wayland::WaylandDndEvent::Motion { window_id, .. }
                | crate::wayland::WaylandDndEvent::Drop { window_id }
                | crate::wayland::WaylandDndEvent::Leave { window_id } => *window_id == target_window,
                _ => false,
            };
            if matches_window {
                callback(event);
            }
        })
    }

    #[cfg(target_os = "linux")]
    pub fn disconnect_wayland_dnd_event(&self, id: u64) -> bool {
        self.native_display().disconnect_wayland_dnd_event(id)
    }

    pub(crate) fn drag_registration(&self) -> (GdkNativeWindowType, bool) {
        (self.0.window_type.get(), self.0.dnd_registered.get())
    }

    pub async fn scroll(&self, dx: i32, dy: i32) -> Result<(), GdkWindowError> {
        if dx == 0 && dy == 0 { return Ok(()); }
        self.live()?;
        let scale = self.get_scale_factor();
        let (native_dx, native_dy) = (native_root_coordinate(scale, f64::from(dx))?, native_root_coordinate(scale, f64::from(dy))?);
        let mut changes = Vec::new();
        for child in self.get_children().await? {
            let native = child.get_geometry().await?.native.geometry;
            let shift = |p: i16, d: i32| i32::from(p).checked_add(d).and_then(|v| i16::try_from(v).ok()).ok_or_else(coord_range);
            changes.push((child, shift(native.x, native_dx)?, shift(native.y, native_dy)?));
        }
        for (child, x, y) in changes { child.sent(X11CoreWindowOperation::Move { x, y }).await?; }
        self.invalidate_rect(None, true).await
    }
}

const GDK_NATIVE_XDND_VERSION: u32 = 5;

fn logical_native_float(scale: ScaleFactor, value: f64) -> Result<f64, GdkWindowError> {
    let c = scaled_native(scale, value);
    if value.is_finite() && c.is_finite() { Ok(c) } else { Err(coord_range()) }
}

fn native_logical_float(scale: ScaleFactor, value: f64) -> Result<f64, GdkWindowError> {
    let c = value * f64::from(scale.denominator()) / f64::from(scale.numerator());
    if value.is_finite() && c.is_finite() { Ok(c) } else { Err(coord_range()) }
}

const WINDOW_PLACEMENT_ANCHOR_DIVISOR: i64 = 2;
const WINDOW_PLACEMENT_EDGE_COUNT: usize = 4;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GdkAnchorHints(u8);

impl GdkAnchorHints {
    pub(crate) const FLIP_X: Self = Self(1 << 0);
    pub(crate) const FLIP_Y: Self = Self(1 << 1);
    pub(crate) const SLIDE_X: Self = Self(1 << 2);
    pub(crate) const SLIDE_Y: Self = Self(1 << 3);
    pub(crate) const RESIZE_X: Self = Self(1 << 4);
    pub(crate) const RESIZE_Y: Self = Self(1 << 5);
    pub(crate) const FLIP: Self = Self(Self::FLIP_X.0 | Self::FLIP_Y.0);
    pub const SLIDE: Self = Self(Self::SLIDE_X.0 | Self::SLIDE_Y.0);
    pub(crate) const RESIZE: Self = Self(Self::RESIZE_X.0 | Self::RESIZE_Y.0);

    pub fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
    pub fn difference(self, other: Self) -> Self { Self(self.0 & !other.0) }
    pub fn contains(self, other: Self) -> bool { self.0 & other.0 == other.0 }
}

#[derive(Clone)]
pub struct GdkWindowMovedToRect {
    pub window: GdkWindow,
    pub anchor: PixelRect,
    pub flipped_rect: PixelRect,
    pub final_rect: PixelRect,
    pub flipped_x: bool,
    pub flipped_y: bool,
    pub request: X11Request,
}

impl GdkGravity {
    pub const fn flipped_horizontal(self) -> Self {
        use GdkGravity::*;
        match self {
            NorthWest | Static => NorthEast,
            NorthEast => NorthWest,
            West => East,
            East => West,
            SouthWest => SouthEast,
            SouthEast => SouthWest,
            North | Center | South => self,
        }
    }

    fn anchor_signs(self) -> (i64, i64) {
        use GdkGravity::*;
        let h = match self { NorthWest | West | SouthWest | Static => -1, North | Center | South => 0, NorthEast | East | SouthEast => 1 };
        let v = match self { NorthWest | North | NorthEast | Static => -1, West | Center | East => 0, SouthWest | South | SouthEast => 1 };
        (h, v)
    }
}

fn placement_axis(bounds: (i64, i64), anchor: (i64, i64), extent: i64, signs: (i64, i64), offset: i64, flip: bool) -> (i64, bool) {
    let ((bp, be), (ap, ae)) = (bounds, anchor);
    let primary = ap + (1 + signs.0) * ae / WINDOW_PLACEMENT_ANCHOR_DIVISOR + offset - (1 + signs.1) * extent / WINDOW_PLACEMENT_ANCHOR_DIVISOR;
    let fits = |p: i64| p >= bp && p + extent <= bp + be;
    if !flip || fits(primary) { return (primary, false); }
    let secondary = ap + (1 - signs.0) * ae / WINDOW_PLACEMENT_ANCHOR_DIVISOR - offset - (1 - signs.1) * extent / WINDOW_PLACEMENT_ANCHOR_DIVISOR;
    if fits(secondary) { (secondary, true) } else { (primary, false) }
}

fn constrain_placement_axis(position: &mut i64, extent: &mut i64, bounds: (i64, i64), slide: bool, resize: bool) {
    let (min, size) = bounds;
    let max = min + size;
    if slide {
        if *position + *extent > max { *position = max - *extent; }
        *position = (*position).max(min);
    }
    if resize {
        if *position < min { *extent -= min - *position; *position = min; }
        if *position + *extent > max { *extent = max - *position; }
    }
}

fn placement_rectangle(x: i64, y: i64, width: i64, height: i64) -> Result<PixelRect, GdkWindowError> {
    PixelRect::new(x, y, u32::try_from(width).map_err(|_| coord_range())?, u32::try_from(height).map_err(|_| coord_range())?).map_err(|_| coord_range())
}

fn nearest_monitor_native(screen: &GdkNativeScreen, point: (i64, i64)) -> Option<crate::gdk_desktop::GdkMonitor> {
    let mut nearest = None;
    let mut best = i128::MAX;
    for index in 0..screen.get_n_monitors() {
        let Some(monitor) = screen.get_monitor(index).filter(|m| m.is_valid()) else { continue; };
        let g = monitor.get_native_geometry();
        let (x0, y0) = (i128::from(g.x()), i128::from(g.y()));
        let (x1, y1) = (x0 + i128::from(g.width()), y0 + i128::from(g.height()));
        let (px, py) = (i128::from(point.0), i128::from(point.1));
        let dx = if px < x0 { x0 - px } else if px > x1 { px - x1 } else { 0 };
        let dy = if py < y0 { y0 - py } else if py > y1 { py - y1 } else { 0 };
        let dist = dx * dx + dy * dy;
        if dist < best { best = dist; nearest = Some(monitor); }
    }
    nearest
}

impl GdkWindow {
    crate::signal_methods! {
        pub connect connect_moved_to_rect(&GdkWindowMovedToRect) => [0.placement];
        pub disconnect disconnect_moved_to_rect => [0.placement];
    }

    pub async fn move_to_rect(
        &self,
        rect: crate::geometry::GdkRectangle,
        rect_anchor: GdkGravity,
        window_anchor: GdkGravity,
        hints: GdkAnchorHints,
        offset_x: i32,
        offset_y: i32,
    ) -> Result<(), GdkWindowError> {
        self.live()?;
        if self.0.window_type.get() == GdkNativeWindowType::Child { return Err(wrong_type()); }
        if rect.width < 0 || rect.height < 0 { return Err(coord_range()); }
        let _placement = GdkWindowAnchorPlacement::hold(self)?;
        let screen = self.0.display.native_screen(self.0.screen_root)
            .ok_or_else(|| werr(ErrorKind::Native, "gdk window: unbound native display"))?;
        let parent = self.native_transient_for().await?
            .and_then(|id| self.0.display.lookup_native_window(id))
            .filter(|p| !Rc::ptr_eq(&self.0, &p.0))
            .ok_or_else(wrong_type)?;
        self.same_display(&parent)?;
        let root = screen.get_root_window();
        let mut geometry = self.get_geometry().await?;
        if geometry.native.root != root || parent.get_geometry().await?.native.root != root { return Err(wrong_display()); }
        let origin = parent.get_origin().await?;
        if !origin.same_screen { return Err(wrong_display()); }
        let snap = |scale: ScaleFactor, v: i64| scale.snap_edge(v).map_err(|_| coord_range()).and_then(i32_value).map(i64::from);
        let parent_scale = parent.get_scale_factor();
        let (left_edge, top_edge) = (snap(parent_scale, i64::from(rect.x))?, snap(parent_scale, i64::from(rect.y))?);
        let anchor = placement_rectangle(
            i64::from(origin.native_x) + left_edge,
            i64::from(origin.native_y) + top_edge,
            snap(parent_scale, i64::from(rect.x) + i64::from(rect.width))? - left_edge,
            snap(parent_scale, i64::from(rect.y) + i64::from(rect.height))? - top_edge,
        )?;
        let bad_mon = || werr(ErrorKind::InvalidArgument, "gdk window: invalid monitor");
        let mut best = None;
        let mut largest = 0_u64;
        for index in 0..screen.get_n_monitors() {
            let monitor = screen.get_monitor(index).ok_or_else(bad_mon)?;
            if !monitor.is_valid() { return Err(bad_mon()); }
            if let Some(ov) = monitor.get_native_geometry().intersection(anchor) {
                let area = u64::from(ov.width()) * u64::from(ov.height());
                if area > largest { largest = area; best = Some(monitor); }
            }
        }
        let center = (anchor.x() + i64::from(anchor.width()) / WINDOW_PLACEMENT_ANCHOR_DIVISOR, anchor.y() + i64::from(anchor.height()) / WINDOW_PLACEMENT_ANCHOR_DIVISOR);
        let monitor = best.or_else(|| nearest_monitor_native(&screen, center)).ok_or_else(bad_mon)?;
        if self.follows_output_scale() && self.get_scale_factor() != monitor.get_scale_factor() {
            let old_scale = self.get_scale_factor();
            let w = old_scale.unscale_edge(i64::from(geometry.native.geometry.width)).map_err(|_| coord_range())?.max(1);
            let h = old_scale.unscale_edge(i64::from(geometry.native.geometry.height)).map_err(|_| coord_range())?.max(1);
            self.apply_scale_factor(monitor.get_scale_factor())?;
            self.resize(w as f64, h as f64).await?;
            self.refresh_scaled_cursors().await?;
            geometry = self.get_geometry().await?;
        }
        if !monitor.is_valid() { return Err(bad_mon()); }
        let bounds = monitor.get_native_workarea();
        let shadows: [i64; WINDOW_PLACEMENT_EDGE_COUNT] = match self.words(b"_GTK_FRAME_EXTENTS", WINDOW_CARDINAL_ATOM).await? {
            None => [0; WINDOW_PLACEMENT_EDGE_COUNT],
            Some(edges) if edges.len() == WINDOW_PLACEMENT_EDGE_COUNT => std::array::from_fn(|i| i64::from(edges[i])),
            _ => return Err(wrong_reply()),
        };
        let [left, right, top, bottom] = shadows;
        let (width, height) = (i64::from(geometry.native.geometry.width) - left - right, i64::from(geometry.native.geometry.height) - top - bottom);
        if width < 0 || height < 0 { return Err(coord_range()); }
        let (rect_signs, win_signs, scale) = (rect_anchor.anchor_signs(), window_anchor.anchor_signs(), self.get_scale_factor());
        let (x, flipped_x) = placement_axis((bounds.x(), i64::from(bounds.width())), (anchor.x(), i64::from(anchor.width())), width, (rect_signs.0, win_signs.0), snap(scale, i64::from(offset_x))?, hints.contains(GdkAnchorHints::FLIP_X));
        let (y, flipped_y) = placement_axis((bounds.y(), i64::from(bounds.height())), (anchor.y(), i64::from(anchor.height())), height, (rect_signs.1, win_signs.1), snap(scale, i64::from(offset_y))?, hints.contains(GdkAnchorHints::FLIP_Y));
        let with_shadows = |x: i64, y: i64, w: i64, h: i64| placement_rectangle(x - left, y - top, w + left + right, h + top + bottom);
        let flipped_rect = with_shadows(x, y, width, height)?;
        let (mut x, mut y, mut width, mut height) = (x, y, width, height);
        constrain_placement_axis(&mut x, &mut width, (bounds.x(), i64::from(bounds.width())), hints.contains(GdkAnchorHints::SLIDE_X), hints.contains(GdkAnchorHints::RESIZE_X));
        constrain_placement_axis(&mut y, &mut height, (bounds.y(), i64::from(bounds.height())), hints.contains(GdkAnchorHints::SLIDE_Y), hints.contains(GdkAnchorHints::RESIZE_Y));
        let final_rect = with_shadows(x, y, width, height)?;
        let native = X11WindowGeometry {
            x: i16::try_from(final_rect.x()).map_err(|_| coord_range())?,
            y: i16::try_from(final_rect.y()).map_err(|_| coord_range())?,
            width: u16::try_from(final_rect.width().max(1)).map_err(|_| coord_range())?,
            height: u16::try_from(final_rect.height().max(1)).map_err(|_| coord_range())?,
        };
        let request = if native.width != geometry.native.geometry.width || native.height != geometry.native.geometry.height {
            self.configure(native).await?
        } else {
            self.sent(X11CoreWindowOperation::Move { x: native.x, y: native.y }).await?
        };
        self.0.placement.emit(&GdkWindowMovedToRect { window: self.clone(), anchor, flipped_rect, final_rect, flipped_x, flipped_y, request });
        Ok(())
    }

    pub(crate) async fn show_window_menu(&self, event: &crate::gdk_event::GdkEvent) -> Result<bool, GdkWindowError> {
        self.live()?;
        if !matches!(event.get_event_type(), GdkEventType::ButtonPress | GdkEventType::ButtonRelease) { return Ok(false); }
        if event.get_screen().is_some_and(|s| s.display() != &self.get_display()) { return Err(wrong_display()); }
        let unsup = || werr(ErrorKind::Unsupported, "gdk window: unsupported device");
        let device = event.get_device().ok_or_else(unsup)?;
        if device.get_display() != self.get_display() { return Err(wrong_display()); }
        if device.get_source() == GdkInputSource::Keyboard { return Err(unsup()); }
        let native_display = self.0.display.open_native_desktop()?;
        let worker = &self.0.display.0.worker;
        if !native_display.worker().shares_connection_with(worker) {
            return Err(werr(ErrorKind::Native, "gdk window: unbound native display"));
        }
        let source = device.window_menu_source(worker).map_err(dev_err)?;
        if source.is_none() { self.validate_core_pointer(&device)?; }
        let seat = device.get_seat().ok_or_else(unsup)?;
        let point = event.get_root_coords().ok_or_else(coord_range)?;
        let scale = self.get_root_scale_factor();
        let trunc = |logical: f64| -> Result<i32, GdkWindowError> {
            let v = scaled_native(scale, logical).trunc();
            if !v.is_finite() || v < f64::from(i32::MIN) || v > f64::from(i32::MAX) { Err(coord_range()) } else { Ok(v as i32) }
        };
        let (root_x, root_y) = (trunc(point.x)?, trunc(point.y)?);
        let root = self.get_geometry().await?.native.root;
        if !self.control(X11WindowControl::WindowMenuSupport { root }).await? { return Ok(false); }
        drop(seat.ungrab().await);
        self.advise(X11WindowControl::WindowMenuForDevice { root, device: source.map(|s| s.id), root_x, root_y }).await?;
        Ok(true)
    }
}

#[derive(Clone)]
struct GdkWindowInputShape { rectangles: Option<Vec<PixelRect>>, x: i16, y: i16 }

impl GdkWindow {
    fn pass_through_input_operation(&self) -> X11NativeDesktopOperation {
        X11NativeDesktopOperation::ChildShapes {
            window: self.native_window(), children: self.other_native_windows(),
            kind: X11ShapeKind::Input, merge: false, parent_input_specified: false,
        }
    }

    fn queue_parent_pass_through(parent: Option<GdkWindow>) {
        let Some(parent) = parent.filter(|p| p.0.pass_through.get() && !p.is_destroyed()) else { return };
        let op = X11Operation::Desktop(X11DesktopOperation::Native(parent.pass_through_input_operation()));
        if let Ok(pending) = parent.0.display.0.worker.submit(op) { drop(pending.detach()); }
    }

    pub(crate) async fn set_pass_through(&self, pass_through: bool) -> Result<(), GdkWindowError> {
        self.live()?;
        if self.0.pass_through.get() == pass_through {
            if pass_through {
                self.shape_write(self.pass_through_input_operation()).await?;
                self.0.input_shape_specified.set(Some(true));
            }
            return Ok(());
        }
        if pass_through {
            let rectangles = if self.0.input_shape_specified.get().unwrap_or(false) {
                let window = self.get_geometry().await?.native.window;
                match self.shape_operation(X11NativeDesktopOperation::ShapeRectangles { window, kind: X11ShapeKind::Input }).await? {
                    X11NativeDesktopResult::ShapeRectangles(r) => Some(r),
                    _ => return Err(wrong_reply()),
                }
            } else { None };
            *self.0.pass_through_restore.borrow_mut() = Some(GdkWindowInputShape { rectangles, x: 0, y: 0 });
            self.0.pass_through.set(true);
            self.shape_write(self.pass_through_input_operation()).await?;
            self.0.input_shape_specified.set(Some(true));
        } else {
            let saved = self.0.pass_through_restore.borrow().clone().unwrap_or(GdkWindowInputShape { rectangles: None, x: 0, y: 0 });
            let specified = saved.rectangles.is_some();
            self.0.pass_through.set(false);
            self.shape_write(X11NativeDesktopOperation::ShapeSet {
                window: self.native_window(), kind: X11ShapeKind::Input,
                rectangles: saved.rectangles, x: saved.x, y: saved.y,
            }).await?;
            self.0.input_shape_specified.set(Some(specified));
            self.0.pass_through_restore.borrow_mut().take();
        }
        Ok(())
    }

    fn toplevel_updates_frozen(&self) -> Result<bool, GdkWindowError> {
        let mut window = self.clone();
        loop {
            if window.0.frame_clock.is_frozen() { return Ok(true); }
            let Some(parent) = window.0.logical_parent.get() else { return Ok(false); };
            if parent == window.0.screen_root { return Ok(false); }
            window = window.0.display.lookup_native_window(parent)
                .ok_or_else(|| werr(ErrorKind::NotFound, "gdk window: unknown logical parent"))?;
        }
    }

    fn thaw_frame_clock(&self) -> Result<(), GdkWindowError> {
        self.0.frame_clock.thaw().map_err(clock_err)?;
        let damaged = self.0.display.registered().into_iter().any(|w| {
            !w.is_destroyed() && (w.0.raster.full_damage.get() || !w.0.raster.dirty.borrow().is_empty()) && w.logical_depth_from(self).is_some()
        });
        if !damaged { return Ok(()); }
        self.0.frame_clock.request_phase(crate::frame_pacing::GdkFramePhases::phase(crate::frame_pacing::GdkFramePhase::Paint)).map_err(clock_err)
    }

    fn set_map_frozen(&self, frozen: bool) -> Result<(), GdkWindowError> {
        if self.0.map_frozen.replace(frozen) == frozen { return Ok(()); }
        if frozen { self.0.frame_clock.freeze().map_err(clock_err) } else { self.thaw_frame_clock() }
    }

    fn connect_toplevel_clock(&self) {
        use crate::frame_pacing::GdkFramePhase as Phase;
        let clock = &self.0.frame_clock;
        let live = |w: &Weak<GdkWindowInner>| w.upgrade().map(GdkWindow).filter(|w| !w.is_destroyed());
        let weak = Rc::downgrade(&self.0);
        clock.connect_phase(Phase::BeforePaint, move |c| { if live(&weak).is_some() { predict_presentation(c); } });
        let weak = Rc::downgrade(&self.0);
        clock.connect_phase(Phase::AfterPaint, move |c| {
            if let (Some(_), Some(t)) = (live(&weak), c.get_current_timings()) { c.complete_timings(&t); }
        });
        let weak = Rc::downgrade(&self.0);
        clock.connect_phase(Phase::FlushEvents, move |c| {
            if let Some(w) = live(&weak) {
                w.pause_frame_events();
                let _ = c.request_phase(crate::frame_pacing::GdkFramePhases::phase(Phase::ResumeEvents));
            }
        });
        let weak = Rc::downgrade(&self.0);
        clock.connect_phase(Phase::ResumeEvents, move |_| {
            if let Some(w) = weak.upgrade().map(GdkWindow) { w.resume_frame_events(); }
        });
    }

    fn frame_event_queues(&self) -> Option<crate::gdk_event::GdkEventQueues> {
        self.0.display.native_desktop().and_then(|d| d.bound_event_queues())
    }

    fn pause_frame_events(&self) {
        let Some(queues) = self.frame_event_queues() else { return };
        let display = self.get_display();
        queues.flush_display(&display);
        if !self.0.events_paused.get() && queues.pause_display(&display) { self.0.events_paused.set(true); }
    }

    fn resume_frame_events(&self) {
        if !self.0.events_paused.replace(false) { return; }
        if let Some(queues) = self.frame_event_queues() { queues.unpause_display(&self.get_display()); }
    }

    fn native_logical_mask(&self, events: GdkEventMask) -> GdkEventMask {
        let kind = self.0.window_type.get();
        if kind == GdkNativeWindowType::Foreign { return events; }
        let mut selected = self.get_events().difference(GdkEventMask::POINTER_MOTION_HINT).union(NATIVE_ROUTING_EVENTS);
        if self.is_toplevel_kind() || selected.contains(GdkEventMask::BUTTON_PRESS) {
            selected = selected.union(NATIVE_TOPLEVEL_EVENTS);
        }
        selected
    }

    fn delivers_master_input(&self) -> bool {
        self.0.display.native_desktop().is_some_and(|d| d.delivers_master_input())
    }

    fn native_selection(&self, events: GdkEventMask) -> (X11EventMask, Option<GdkEventMask>) {
        let foreign = self.0.window_type.get() == GdkNativeWindowType::Foreign;
        let backend = GdkEventMask::STRUCTURE.union(GdkEventMask::PROPERTY_CHANGE);
        let selected = self.native_logical_mask(events);
        if !self.delivers_master_input() {
            return (selected.union(backend).core_selection_for_window(foreign).0, None);
        }
        let core = selected.difference(XI2_HANDLED_EVENTS).union(backend).core_selection_for_window(foreign).0;
        (core, Some(selected.intersection(XI2_HANDLED_EVENTS)))
    }

    fn begin_motion_hint_rearm(&self, device: &GdkDevice) -> Result<crate::gdk_event::GdkMotionRearm, GdkWindowError> {
        let hint_err = |e| wmsg(ErrorKind::Io, format!("gdk window: motion hints: {:?}", Rc::new(e)));
        self.0.display.open_native_desktop()?.motion_hints().map_err(hint_err)?.begin_rearm(device).map_err(hint_err)
    }

    async fn apply_event_mask(&self, events: GdkEventMask, merge_native: bool) -> Result<(), GdkWindowError> {
        let hint = GdkEventMask::POINTER_MOTION_HINT;
        self.live()?;
        let rearm = if self.get_events().contains(hint) || events.contains(hint) {
            let device = self.core_pointer()?;
            self.validate_policy_device(device)?;
            Some(self.begin_motion_hint_rearm(device)?)
        } else { None };
        self.commit_event_mask(events, merge_native).await?;
        if let Some(rearm) = &rearm {
            rearm.finish_for_window(self).await.map_err(|e| wmsg(ErrorKind::Io, format!("gdk window: motion hints: {:?}", Rc::new(e))))?;
        }
        Ok(())
    }

    async fn commit_event_mask(&self, events: GdkEventMask, merge_native: bool) -> Result<(), GdkWindowError> {
        self.0.event_mask.set(events);
        self.0.applied_selection.set(None);
        let selection = self.native_selection(events);
        let (mut native, masters) = selection;
        if merge_native {
            let mut merged = native.bits() | self.get_native_events().await?.bits();
            if self.0.window_type.get() != GdkNativeWindowType::Foreign { merged &= !X11EventMask::POINTER_MOTION_HINT.bits(); }
            if masters.is_some() { merged &= !XI2_HANDLED_CORE_BITS; }
            native = X11EventMask::from_bits(merged).map_err(x11_err)?;
        }
        if let Some(masters) = masters { self.select_input_device_events(XI_ALL_MASTER_DEVICES, masters).await?; }
        self.sent(X11CoreWindowOperation::SetEvents(native)).await?;
        self.0.applied_selection.set(Some(selection));
        Ok(())
    }

    pub(crate) async fn select_core_device_events(&self, device: &GdkDevice, events: X11EventMask) -> Result<X11Request, GdkWindowError> {
        const POINTER_BITS: u32 = (1 << 2) | (1 << 3) | (1 << 6) | X11EventMask::POINTER_MOTION_HINT.bits()
            | (1 << 8) | (1 << 9) | (1 << 10) | (1 << 11) | (1 << 12) | (1 << 13);
        const KEYBOARD_BITS: u32 = (1 << 0) | (1 << 1) | (1 << 21);
        self.live()?;
        if device.is_retired() { return Err(werr(ErrorKind::Stale, "gdk window: stale device")); }
        if device.get_display() != self.get_display() { return Err(wrong_display()); }
        let core = &self.0.display.0;
        let (pointer, keyboard) = (core.core_pointer.as_ref() == Some(device), core.core_keyboard.as_ref() == Some(device));
        if !device.core_pair_authority() || (!pointer && !keyboard) {
            return Err(werr(ErrorKind::Unsupported, "gdk window: unsupported device"));
        }
        let prev = self.get_native_events().await?;
        let mask = if pointer { POINTER_BITS } else { KEYBOARD_BITS };
        let merged = X11EventMask::from_bits((prev.bits() & !mask) | (events.bits() & mask)).map_err(x11_err)?;
        self.set_native_events(merged).await
    }
}

pub(crate) struct GdkNativeWindowCreated { pub window: GdkWindow, pub request: X11Request }

impl GdkWindowDisplay {
    async fn create_child(&self, parent: &GdkWindow, geometry: X11WindowGeometry, events: X11EventMask, input_only: bool, logical: Option<GdkEventMask>) -> Result<GdkNativeWindowCreated, GdkWindowError> {
        parent.live()?;
        if !Rc::ptr_eq(&self.0, &parent.0.display.0) { return Err(wrong_display()); }
        if !input_only && parent.0.input_only { return Err(wrong_type()); }
        let p = parent.native_window();
        let op = if input_only {
            X11Operation::CreateChildInput { parent: p, geometry, events }
        } else {
            X11Operation::CreateChildOutput { parent: p, geometry, events }
        };
        let created = self.create_and_adopt(op, parent.get_scale_factor(), GdkNativeWindowType::Child, logical).await?;
        created.window.0.native_position.set(Some((geometry.x, geometry.y)));
        created.window.0.raster.last_configured.set(Some((geometry, created.request)));
        Ok(created)
    }

    pub(crate) async fn create_child_logical(&self, parent: &GdkWindow, geometry: crate::geometry::GdkRectangle, events: GdkEventMask, input_only: bool) -> Result<GdkNativeWindowCreated, GdkWindowError> {
        let native = logical_child_geometry(parent, geometry)?;
        let logical = (events.bits() != 0).then_some(events);
        self.create_child(parent, native, events.core_selection().0, input_only, logical).await
    }

    pub(crate) async fn create_input_only_with_policy(&self, parent: X11PeerWindow, geometry: X11WindowGeometry, events: X11EventMask, scale: ScaleFactor, override_redirect: bool) -> Result<GdkWindow, GdkWindowError> {
        let op = X11Operation::CreateInput { parent, geometry, events, override_redirect };
        self.create_and_adopt(op, scale, root_child_type(override_redirect), raw_logical_mask(events)).await.map(|c| c.window)
    }

    pub(crate) async fn create_temporary_output(&self, parent: X11PeerWindow, geometry: X11WindowGeometry, events: X11EventMask, scale: ScaleFactor) -> Result<GdkNativeWindowCreated, GdkWindowError> {
        let op = X11Operation::CreateOutput { parent, geometry, events, override_redirect: true };
        self.create_and_adopt(op, scale, GdkNativeWindowType::Temporary, raw_logical_mask(events)).await
    }

    pub(crate) async fn create_output_with_visual(&self, parent: X11PeerWindow, geometry: X11WindowGeometry, events: X11EventMask, scale: ScaleFactor, visual: crate::x11::X11Visual, override_redirect: bool) -> Result<GdkNativeWindowCreated, GdkWindowError> {
        let op = X11Operation::CreateOutputWithVisual { parent, geometry, events, visual, override_redirect };
        self.create_and_adopt(op, scale, root_child_type(override_redirect), raw_logical_mask(events)).await
    }

    pub(crate) async fn create_output_with_events(&self, parent: X11PeerWindow, geometry: X11WindowGeometry, events: GdkEventMask, scale: ScaleFactor, visual: crate::x11::X11Visual, override_redirect: bool) -> Result<GdkNativeWindowCreated, GdkWindowError> {
        let op = X11Operation::CreateOutputWithVisual { parent, geometry, events: events.core_selection().0, visual, override_redirect };
        self.create_and_adopt(op, scale, root_child_type(override_redirect), Some(events)).await
    }

    async fn create_and_adopt(&self, operation: X11Operation, scale: ScaleFactor, kind: GdkNativeWindowType, logical: Option<GdkEventMask>) -> Result<GdkNativeWindowCreated, GdkWindowError> {
        self.ensure_open()?;
        let (window, request) = match self.submit(operation).await? {
            X11OperationResult::InputWindowCreated { window, request }
            | X11OperationResult::ChildWindowCreated { window, request }
            | X11OperationResult::Created { window, request, .. } => (window, request),
            _ => return Err(wrong_reply()),
        };
        let mut lease = NativeCreateLease { worker: self.0.worker.clone(), window: Some(window) };
        let window = self.adopt_typed(window, scale, kind).await?;
        window.0.input_shape_specified.set(Some(false));
        lease.window = None;
        if let Some(events) = logical
            && let Err(error) = window.commit_event_mask(events, false).await {
                if let Ok(Some(retire)) = window.destroy_queued() { drop(retire); }
                return Err(error);
            }
        Ok(GdkNativeWindowCreated { window, request })
    }
}

fn raw_logical_mask(events: X11EventMask) -> Option<GdkEventMask> {
    (events.bits() != 0).then(|| GdkEventMask::from_core_selection(events))
}

fn logical_child_geometry(parent: &GdkWindow, geometry: crate::geometry::GdkRectangle) -> Result<X11WindowGeometry, GdkWindowError> {
    let scale = parent.get_scale_factor();
    Ok(X11WindowGeometry {
        x: native_coordinate(scale, f64::from(geometry.x))?,
        y: native_coordinate(scale, f64::from(geometry.y))?,
        width: native_extent(scale, f64::from(geometry.width))?,
        height: native_extent(scale, f64::from(geometry.height))?,
    })
}

fn root_child_type(override_redirect: bool) -> GdkNativeWindowType {
    if override_redirect { GdkNativeWindowType::Temporary } else { GdkNativeWindowType::Toplevel }
}

struct NativeCreateLease { worker: X11Worker, window: Option<X11Window> }
impl Drop for NativeCreateLease {
    fn drop(&mut self) { if let Some(w) = self.window.take() { let _ = self.worker.retire_window(w); } }
}

enum GdkWindowGroupLeader { ThisWindow, Other(GdkWindow), Cyclic(WeakGdkWindow) }
impl GdkWindowGroupLeader {
    fn leader(&self) -> Option<GdkWindow> {
        match self { Self::ThisWindow => None, Self::Other(l) => Some(l.clone()), Self::Cyclic(l) => l.upgrade() }
    }
}

impl GdkWindow {
    pub fn get_group(&self) -> Option<GdkWindow> {
        if self.is_destroyed() || self.get_display().is_closed() || self.0.window_type.get() == GdkNativeWindowType::Child {
            return None;
        }
        match self.0.group_leader.borrow().as_ref()? {
            GdkWindowGroupLeader::ThisWindow => Some(self.clone()),
            g => g.leader(),
        }
    }

    async fn default_group(&self) -> Result<Option<GdkWindow>, GdkWindowError> {
        let Some(display) = self.0.display.native_desktop() else { return Ok(None); };
        if display.identity() != self.get_display() { return Err(wrong_display()); }
        let group = display.get_default_group().await.map_err(|e| wmsg(ErrorKind::InvalidArgument, format!("gdk window: default group: {:?}", Box::new(e))))?;
        self.live()?;
        self.same_display(&group)?;
        Ok(Some(group))
    }

    pub async fn set_group(&self, group: Option<&GdkWindow>) -> Result<(), GdkWindowError> {
        self.live()?;
        if self.0.window_type.get() == GdkNativeWindowType::Child { return Err(wrong_type()); }
        let selected = match group {
            Some(g) => { self.same_display(g)?; g.live()?; g.clone() }
            None => self.default_group().await?.ok_or_else(wrong_display)?,
        };
        let leader = if self.shares_object_with(&selected) { GdkWindowGroupLeader::ThisWindow }
            else if selected.group_chain_reaches(self) { GdkWindowGroupLeader::Cyclic(selected.downgrade()) }
            else { GdkWindowGroupLeader::Other(selected.clone()) };
        self.0.group_leader.replace(Some(leader));
        self.set_native_group(&selected).await
    }

    fn group_chain_reaches(&self, target: &GdkWindow) -> bool {
        let mut visited: Vec<GdkWindow> = Vec::new();
        let mut next = Some(self.clone());
        while let Some(group) = next {
            if group.shares_object_with(target) { return true; }
            if visited.iter().any(|k| k.shares_object_with(&group)) { return false; }
            next = group.0.group_leader.borrow().as_ref().and_then(|l| l.leader());
            visited.push(group);
        }
        false
    }

    async fn synchronize_group_hint(&self) -> Result<(), GdkWindowError> {
        if self.0.window_type.get() == GdkNativeWindowType::Child { return Ok(()); }
        let selected = match self.get_group().filter(|g| !g.is_destroyed()) {
            Some(g) => Some(g),
            None => self.default_group().await?,
        };
        match selected { Some(s) => self.set_native_group(&s).await, None => Ok(()) }
    }
}
#[derive(Default)]
struct WindowDevicePolicies {
    events: RefCell<Vec<(WeakGdkDevice, GdkEventMask)>>,
    cursors: RefCell<Vec<(WeakGdkDevice, GdkCursor)>>,
}

fn is_device(source: &WeakGdkDevice, device: &GdkDevice) -> bool {
    source.upgrade().as_ref() == Some(device)
}

impl GdkWindow {
    fn validate_policy_device(&self, device: &GdkDevice) -> Result<(), GdkWindowError> {
        self.live()?;
        if device.get_display() != self.get_display() { return Err(wrong_display()); }
        if device.is_retired() { return Err(werr(ErrorKind::Stale, "gdk window: stale device")); }
        if !device.core_input_authority() && device.get_native_input_id().is_none() {
            return Err(werr(ErrorKind::Unsupported, "gdk window: unsupported device"));
        }
        Ok(())
    }

    pub(crate) fn get_device_events(&self, device: &GdkDevice) -> Result<GdkEventMask, GdkWindowError> {
        if device.get_display() != self.get_display() { return Err(wrong_display()); }
        if self.is_destroyed() || device.is_retired() { return Ok(GdkEventMask::default()); }
        Ok(self.0.device_policies.events.borrow().iter().find(|(s, _)| is_device(s, device)).map_or_else(GdkEventMask::default, |(_, m)| *m))
    }

    pub(crate) async fn set_device_events(&self, device: &GdkDevice, events: GdkEventMask) -> Result<(), GdkWindowError> {
        self.validate_policy_device(device)?;
        let previous = self.get_device_events(device)?;
        let hint = GdkEventMask::POINTER_MOTION_HINT;
        let core = &self.0.display.0;
        let core_pointer = core.core_pointer.as_ref() == Some(device) && device.core_pair_authority();
        let rearm = if core_pointer && (self.get_events().contains(hint) || previous.contains(hint) || events.contains(hint)) {
            Some(self.begin_motion_hint_rearm(device)?)
        } else { None };
        {
            let mut policies = self.0.device_policies.events.borrow_mut();
            policies.retain(|(s, _)| s.upgrade().is_some_and(|d| !d.is_retired()));
            policies.retain(|(s, _)| !is_device(s, device));
            if events.bits() != 0 { policies.push((device.downgrade(), events)); }
        }
        let core_keyboard = core.core_keyboard.as_ref() == Some(device) && device.core_pair_authority();
        let client_master = self.event_device_manager().filter(|_| self.delivers_master_input()).and_then(|m| m.client_master_id(device));
        if let Some(id) = client_master {
            self.select_input_device_events(id, self.native_logical_mask(events)).await?;
        } else if core_pointer || core_keyboard {
            let foreign = self.0.window_type.get() == GdkNativeWindowType::Foreign;
            let backend = GdkEventMask::STRUCTURE.union(GdkEventMask::PROPERTY_CHANGE);
            let selection = self.native_logical_mask(events).union(backend).core_selection_for_window(foreign).0;
            self.select_core_device_events(device, selection).await?;
        } else if let Some(id) = device.get_native_input_id() {
            self.select_input_device_events(id.value(), self.native_logical_mask(events)).await?;
        } else {
            return Err(werr(ErrorKind::InvalidArgument, "gdk window: device: unsupported"));
        }
        if let Some(rearm) = &rearm {
            rearm.finish_for_window(self).await.map_err(|e| wmsg(ErrorKind::Io, format!("gdk window: motion hints: {:?}", Rc::new(e))))?;
        }
        Ok(())
    }

    fn validate_cursor_device(&self, device: &GdkDevice) -> Result<(), GdkWindowError> {
        if device.get_device_type() != GdkDeviceType::Master || device.get_source() == GdkInputSource::Keyboard {
            return Err(werr(ErrorKind::Unsupported, "gdk window: unsupported device"));
        }
        Ok(())
    }

    fn get_device_cursor(&self, device: &GdkDevice) -> Result<Option<GdkCursor>, GdkWindowError> {
        if device.get_display() != self.get_display() { return Err(wrong_display()); }
        self.validate_cursor_device(device)?;
        if device.is_retired() { return Ok(None); }
        Ok(self.0.device_policies.cursors.borrow().iter().find(|(s, _)| is_device(s, device)).map(|(_, c)| c.clone()))
    }

    pub async fn set_device_cursor(&self, device: &GdkDevice, cursor: Option<&GdkCursor>) -> Result<(), GdkWindowError> {
        self.validate_policy_device(device)?;
        self.validate_cursor_device(device)?;
        if cursor.is_some_and(|c| c.get_display() != &self.get_display()) { return Err(wrong_display()); }
        self.0.cursor_epoch.set(self.0.cursor_epoch.get().wrapping_add(1));
        {
            let mut policies = self.0.device_policies.cursors.borrow_mut();
            policies.retain(|(s, _)| !is_device(s, device));
            if let Some(cursor) = cursor { policies.push((device.downgrade(), cursor.clone())); }
        }
        if self.0.display.0.core_pointer.as_ref() == Some(device) {
            self.install_current_cursor().await
        } else {
            Err(werr(ErrorKind::InvalidArgument, "gdk window: device: unsupported"))
        }
    }


    fn invalidate_composite_parent(&self) -> Result<(), GdkWindowError> {
        if let Some(parent) = self.logical_parent_window() {
            parent.live()?;
            parent.0.raster.full_damage.set(true);
        }
        Ok(())
    }

    pub(crate) fn embedding_at_root(&self) -> bool {
        self.0.logical_parent.get().is_none() || self.0.logical_parent.get() == Some(self.0.screen_root)
    }
}

const X11_NOTIFY_ANCESTOR: u8 = 0;
const X11_NOTIFY_VIRTUAL: u8 = 1;
const X11_NOTIFY_INFERIOR: u8 = 2;
const X11_NOTIFY_NONLINEAR: u8 = 3;
const X11_NOTIFY_NONLINEAR_VIRTUAL: u8 = 4;
const X11_NOTIFY_POINTER: u8 = 5;
const X11_NOTIFY_GRAB: u8 = 1;
const X11_NOTIFY_UNGRAB: u8 = 2;
const X11_NOTIFY_WHILE_GRABBED: u8 = 3;
const X11_NOTIFY_PASSIVE_GRAB: u8 = 4;
const X11_NOTIFY_PASSIVE_UNGRAB: u8 = 5;
const X11_SCROLL_UP_BUTTON: u8 = 4;
const X11_SCROLL_DOWN_BUTTON: u8 = 5;
const X11_SCROLL_LEFT_BUTTON: u8 = 6;
const X11_SCROLL_RIGHT_BUTTON: u8 = 7;
const X11_VISIBILITY_NOTIFY: u8 = 15;
const X11_VISIBILITY_WINDOW_OFFSET: usize = 4;
const X11_VISIBILITY_STATE_OFFSET: usize = 8;
const GDK_KEY_VOID_SYMBOL: u32 = 0x00ff_ffff;
const GDK_KEY_ESCAPE: u32 = 0xff1b;
const GDK_KEY_RETURN: u32 = 0xff0d;
const GDK_KEY_KP_ENTER: u32 = 0xff8d;
const GDK_CONTROL_MASK: u32 = 1 << 2;
const GDK_PROPERTY_NEW_VALUE: u32 = 0;
const GDK_PROPERTY_DELETE: u32 = 1;
const CONTROL_CHARACTER_MASK: u32 = 0x1f;
const ASCII_DELETE: u32 = 0x7f;
pub(crate) const GDK_WINDOW_STATE_ICONIFIED: u32 = 1 << 1;
pub(crate) const GDK_WINDOW_STATE_STICKY: u32 = 1 << 3;
pub const GDK_WINDOW_STATE_FULLSCREEN: u32 = 1 << 4;
pub(crate) const GDK_WINDOW_STATE_ABOVE: u32 = 1 << 5;
pub(crate) const GDK_WINDOW_STATE_BELOW: u32 = 1 << 6;
pub(crate) const GDK_WINDOW_STATE_FOCUSED: u32 = 1 << 7;

#[derive(Default)]
struct GdkToplevelHints {
    modal: Cell<bool>,
    skip_taskbar: Cell<bool>,
    skip_pager: Cell<bool>,
    icon_name_set: Cell<bool>,
}

#[derive(Default)]
struct GdkToplevelFocus {
    has_focus: Cell<bool>,
    has_focus_window: Cell<bool>,
    has_pointer_focus: Cell<bool>,
    has_pointer: Cell<bool>,
}

impl GdkToplevelFocus {
    fn has(&self) -> bool { self.has_focus.get() || self.has_pointer_focus.get() }
}

fn grab_notify_mode(mode: u8) -> bool {
    matches!(mode, X11_NOTIFY_GRAB | X11_NOTIFY_UNGRAB | X11_NOTIFY_PASSIVE_GRAB | X11_NOTIFY_PASSIVE_UNGRAB)
}

pub(crate) struct GdkNativeTranslation<'a> {
    pub(crate) queues: &'a crate::gdk_event::GdkEventQueues,
    pub(crate) keymap: Option<crate::gdk_keymap::GdkKeymap>,
    pub(crate) release_repeats: bool,
    pub(crate) window_manager: bool,
}

fn key_text(keyval: u32, state: u32) -> Vec<u8> {
    let Some(character) = (keyval != GDK_KEY_VOID_SYMBOL).then(|| crate::keysym::keyval_to_unicode(keyval)).flatten() else {
        return match keyval {
            GDK_KEY_ESCAPE => b"\x1b".to_vec(),
            GDK_KEY_RETURN | GDK_KEY_KP_ENTER => b"\r".to_vec(),
            _ => Vec::new(),
        };
    };
    let mut code = u32::from(character);
    if state & GDK_CONTROL_MASK != 0 {
        code = match character {
            '@'..='~' | ' ' => code & CONTROL_CHARACTER_MASK,
            '2' => return vec![0],
            '3'..='7' => code - (u32::from('3') - 0x1b),
            '8' => ASCII_DELETE,
            '/' => u32::from('_') & CONTROL_CHARACTER_MASK,
            _ => code,
        };
    }
    char::from_u32(code).map(|c| c.to_string().into_bytes()).unwrap_or_default()
}

impl GdkWindow {
    fn reports_structure(&self) -> bool {
        if self.0.window_type.get() != GdkNativeWindowType::Child || self.get_events().contains(GdkEventMask::STRUCTURE) {
            return true;
        }
        self.logical_parent_window().is_some_and(|p| p.get_events().contains(GdkEventMask::SUBSTRUCTURE))
    }

    pub(crate) async fn translate_native_event(&self, event: &X11Event, context: &GdkNativeTranslation<'_>, serial: Option<crate::x11::X11EventSerial>) -> Result<Vec<crate::gdk_event::GdkEvent>, GdkWindowError> {
        use crate::gdk_event::{GdkEvent, GdkEventPayload};
        let destroy = matches!(event.kind, X11EventKind::Destroy { .. });
        let was_destroyed = self.is_destroyed();
        if was_destroyed && !destroy { return Ok(Vec::new()); }
        let event = if was_destroyed {
            event.clone()
        } else {
            match self.filter_native_event(event.clone(), serial)? {
                Some(ev) => ev,
                None => return Ok(Vec::new()),
            }
        };
        let own = |id: u32| id == self.native_window().id();
        let any = |kind| GdkEvent::native(self, kind, GdkEventPayload::Any, None, event.synthetic);
        let mut events = Vec::new();
        match &event.kind {
            X11EventKind::Input(input) => {
                if let Some(t) = self.translate_input(&event, input, context)? { events.push(t); }
            }
            X11EventKind::Crossing(crossing) => {
                if let Some(t) = self.translate_crossing_event(&event)? {
                    if !context.window_manager && crossing.detail != X11_NOTIFY_INFERIOR {
                        self.crossing_focus(crossing.entered, crossing.focus, &mut events)?;
                    }
                    events.push(t);
                }
            }
            X11EventKind::Focus { focused, detail, mode, .. } => self.handle_focus(*focused, *detail, *mode, context, &mut events)?,
            X11EventKind::Destroy { .. } => {
                if !was_destroyed { events.push(any(GdkEventType::Destroy)?); }
                if !event.synthetic {
                    self.0.native_retirement_queued.set(true);
                    self.forget_native_identity();
                }
            }
            X11EventKind::Unmap { event_window, .. } => {
                if own(*event_window) { self.unmapped(context).await?; }
                if self.reports_structure() { events.push(any(GdkEventType::Unmap)?); }
            }
            X11EventKind::Map { event_window, .. } => {
                if own(*event_window) && self.0.state_flags.get() & GDK_WINDOW_STATE_ICONIFIED != 0 {
                    context.queues.synthesize_window_state(self, GDK_WINDOW_STATE_ICONIFIED, 0)?;
                }
                if self.reports_structure() { events.push(any(GdkEventType::Map)?); }
            }
            X11EventKind::Configure { event_window, geometry, override_redirect, .. } => {
                if own(*event_window) && self.0.window_type.get() != GdkNativeWindowType::Child {
                    if self.follows_output_scale() && self.refresh_output_scale().await? { return Ok(events); }
                    let area = self.configure_area(*geometry, event.synthetic || *override_redirect).await?;
                    events.push(GdkEvent::native(self, GdkEventType::Configure, GdkEventPayload::Configure(area), None, event.synthetic)?);
                }
            }
            X11EventKind::PropertyChanged { atom, time_ms, state, .. } => {
                let name = self.atom_name(*atom).await?;
                if self.is_toplevel_kind() && matches!(name.as_str(), "_NET_WM_STATE" | "_NET_WM_DESKTOP") {
                    self.refresh_wm_state(context).await?;
                }
                if self.get_events().contains(GdkEventMask::PROPERTY_CHANGE) {
                    let payload = GdkEventPayload::Property {
                        atom: Some(self.gdk_atom(&name)?),
                        time: *time_ms,
                        state: match state {
                            crate::x11::X11PropertyState::NewValue => GDK_PROPERTY_NEW_VALUE,
                            crate::x11::X11PropertyState::Deleted => GDK_PROPERTY_DELETE,
                        },
                    };
                    events.push(GdkEvent::native(self, GdkEventType::PropertyNotify, payload, None, event.synthetic)?);
                }
            }
            X11EventKind::SelectionCleared { time_ms, selection, .. } => {
                let display = self.native_desktop_display()?;
                if display.release_selection_owner(*selection, self.native_window().id()) {
                    let payload = self.selection_payload(*selection, None, None, *time_ms, None).await?;
                    events.push(GdkEvent::native(self, GdkEventType::SelectionClear, payload, None, event.synthetic)?);
                }
            }
            X11EventKind::SelectionRequested(req) => {
                let prop = req.property.unwrap_or(req.target);
                let payload = self.selection_payload(req.selection, Some(req.target), Some(prop), req.time_ms, Some(req.requestor_window)).await?;
                events.push(GdkEvent::native(self, GdkEventType::SelectionRequest, payload, None, event.synthetic)?);
            }
            X11EventKind::SelectionNotified(reply) => {
                let payload = self.selection_payload(reply.selection, Some(reply.target), reply.property, reply.time_ms, None).await?;
                events.push(GdkEvent::native(self, GdkEventType::SelectionNotify, payload, None, event.synthetic)?);
            }
            X11EventKind::SelectionOwnerChanged(change) => {
                let name = self.atom_name(change.selection.id()).await?;
                let selection = self.gdk_atom(&name)?;
                events.push(GdkEvent::native_owner_change(self, *change, selection, event.synthetic)?);
            }
            X11EventKind::CloseRequested { .. } => events.push(any(GdkEventType::Delete)?),
            X11EventKind::TakeFocusRequested { time_ms, .. } => {
                if self.get_accept_focus().await? {
                    let time = X11FocusTime::timestamp(*time_ms).map_err(x11_err)?;
                    self.set_input_focus(time).await?;
                }
            }
            X11EventKind::Opaque { event_type, bytes } if *event_type == X11_VISIBILITY_NOTIFY => {
                let window = u32::from_le_bytes(bytes[X11_VISIBILITY_WINDOW_OFFSET..X11_VISIBILITY_WINDOW_OFFSET + 4].try_into().expect("four-byte window field"));
                if own(window) {
                    let payload = GdkEventPayload::Visibility { state: u32::from(bytes[X11_VISIBILITY_STATE_OFFSET]) };
                    events.push(GdkEvent::native(self, GdkEventType::VisibilityNotify, payload, None, event.synthetic)?);
                }
            }
            _ => {}
        }
        Ok(events)
    }

    fn native_desktop_display(&self) -> Result<crate::gdk_desktop::GdkNativeDisplay, GdkWindowError> {
        self.0.display.native_desktop().ok_or_else(|| werr(ErrorKind::Native, "gdk window: unbound native display"))
    }

    async fn atom_name(&self, atom: u32) -> Result<String, GdkWindowError> {
        match self.execute(X11Operation::AtomNameId(atom)).await? {
            X11OperationResult::AtomName(name) => String::from_utf8(name.as_bytes().to_vec()).map_err(|_| wrong_reply()),
            _ => Err(wrong_reply()),
        }
    }

    fn gdk_atom(&self, name: &str) -> Result<crate::gdk_values::GdkAtom, GdkWindowError> {
        self.native_desktop_display()?.intern_device_atom(name).ok_or_else(wrong_reply)
    }

    async fn selection_payload(&self, selection: u32, target: Option<u32>, property: Option<u32>, time: u32, requestor: Option<u32>) -> Result<crate::gdk_event::GdkEventPayload, GdkWindowError> {
        let mut atoms = Vec::new();
        for atom in [Some(selection), target, property] {
            atoms.push(match atom {
                Some(a) => Some(self.gdk_atom(&self.atom_name(a).await?)?),
                None => None,
            });
        }
        let requestor = requestor.map(|id| crate::gdk_device::GdkDeviceWindow::new(&self.get_display(), u64::from(id))).transpose().map_err(dev_err)?;
        let property = atoms.pop().flatten();
        let target = atoms.pop().flatten();
        Ok(crate::gdk_event::GdkEventPayload::Selection { selection: atoms.pop().flatten(), target, property, time, requestor })
    }

    fn translate_input(&self, event: &X11Event, input: &crate::x11::X11InputEvent, context: &GdkNativeTranslation<'_>) -> Result<Option<crate::gdk_event::GdkEvent>, GdkWindowError> {
        use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkPointerEvent, GdkScrollDirection};
        use crate::x11::X11InputKind as K;
        let pointer = || -> Result<GdkPointerEvent, GdkWindowError> {
            let local = self.get_scale_factor();
            let root = self.0.display.native_screen(input.root).map_or(local, |s| s.get_root_scale_factor());
            Ok(GdkPointerEvent {
                time: input.time_ms,
                position: GdkEventPoint { x: local.physical_to_logical(i64::from(input.x)), y: local.physical_to_logical(i64::from(input.y)) },
                root: GdkEventPoint { x: root.physical_to_logical(i64::from(input.root_x)), y: root.physical_to_logical(i64::from(input.root_y)) },
                state: u32::from(input.state),
                axes: None,
                device: Some(self.core_pointer()?.clone()),
            })
        };
        let device = self.core_pointer()?.clone();
        let (kind, payload, device) = match input.kind {
            K::Motion => return self.translate_motion_event(event),
            K::KeyPress | K::KeyRelease => {
                if input.kind == K::KeyRelease && context.release_repeats { return Ok(None); }
                let kind = if input.kind == K::KeyPress { GdkEventType::KeyPress } else { GdkEventType::KeyRelease };
                (kind, key_payload(context.keymap.as_ref(), input), self.0.display.0.core_keyboard.clone())
            }
            K::ButtonPress => match input.detail {
                X11_SCROLL_UP_BUTTON..=X11_SCROLL_RIGHT_BUTTON => {
                    let direction = match input.detail {
                        X11_SCROLL_UP_BUTTON => GdkScrollDirection::Up,
                        X11_SCROLL_DOWN_BUTTON => GdkScrollDirection::Down,
                        X11_SCROLL_LEFT_BUTTON => GdkScrollDirection::Left,
                        _ => GdkScrollDirection::Right,
                    };
                    (GdkEventType::Scroll, GdkEventPayload::Scroll { pointer: pointer()?, direction, delta: GdkEventPoint::default(), is_stop: false }, Some(device))
                }
                button => (GdkEventType::ButtonPress, GdkEventPayload::Button { pointer: pointer()?, button: u32::from(button) }, Some(device)),
            },
            K::ButtonRelease => match input.detail {
                X11_SCROLL_UP_BUTTON..=X11_SCROLL_RIGHT_BUTTON => return Ok(None),
                button => (GdkEventType::ButtonRelease, GdkEventPayload::Button { pointer: pointer()?, button: u32::from(button) }, Some(device)),
            },
        };
        let mut translated = GdkEvent::native(self, kind, payload, device.clone(), event.synthetic)?;
        if let Some(d) = &device { translated.set_source_device(d).map_err(event_err)?; }
        if matches!(input.kind, K::KeyPress | K::KeyRelease) { translated.set_scancode(u16::from(input.detail)); }
        Ok(Some(translated))
    }

    fn crossing_focus(&self, entered: bool, focus: bool, events: &mut Vec<crate::gdk_event::GdkEvent>) -> Result<(), GdkWindowError> {
        if !self.is_toplevel_kind() { return Ok(()); }
        let state = &self.0.toplevel_focus;
        state.has_pointer.set(entered);
        if !focus || state.has_focus_window.get() { return Ok(()); }
        let had = state.has();
        state.has_pointer_focus.set(entered);
        if state.has() != had {
            events.push(crate::gdk_event::GdkEvent::native_focus(self, self.0.display.0.core_keyboard.clone(), entered)?);
        }
        Ok(())
    }

    fn handle_focus(&self, focus_in: bool, detail: u8, mode: u8, context: &GdkNativeTranslation<'_>, events: &mut Vec<crate::gdk_event::GdkEvent>) -> Result<(), GdkWindowError> {
        if !self.is_toplevel_kind() { return Ok(()); }
        let state = &self.0.toplevel_focus;
        let had = state.has();
        let grab = grab_notify_mode(mode);
        match detail {
            X11_NOTIFY_ANCESTOR | X11_NOTIFY_VIRTUAL | X11_NOTIFY_NONLINEAR | X11_NOTIFY_NONLINEAR_VIRTUAL => {
                if matches!(detail, X11_NOTIFY_ANCESTOR | X11_NOTIFY_VIRTUAL) && state.has_pointer.get() && !context.window_manager && !grab {
                    state.has_pointer_focus.set(!focus_in);
                }
                if !grab { state.has_focus_window.set(focus_in); }
                if mode != X11_NOTIFY_WHILE_GRABBED { state.has_focus.set(focus_in); }
            }
            X11_NOTIFY_POINTER if !context.window_manager && !grab => state.has_pointer_focus.set(focus_in),
            _ => {}
        }
        if state.has() != had {
            events.push(crate::gdk_event::GdkEvent::native_focus(self, self.0.display.0.core_keyboard.clone(), state.has())?);
        }
        Ok(())
    }

    pub(crate) fn has_toplevel_focus_window(&self) -> bool { self.0.toplevel_focus.has_focus_window.get() }

    pub(crate) fn mapped_focus_state(&self) -> (bool, bool) {
        (self.is_logically_mapped(), self.0.toplevel_focus.has_focus_window.get() || (self.0.state_flags.get() & GDK_WINDOW_STATE_FOCUSED != 0))
    }

    async fn unmapped(&self, context: &GdkNativeTranslation<'_>) -> Result<(), GdkWindowError> {
        if self.0.state_flags.get() & GDK_WINDOW_STATE_WITHDRAWN == 0 && !self.window_manager_supports(b"_NET_WM_STATE_HIDDEN").await? {
            context.queues.synthesize_window_state(self, 0, GDK_WINDOW_STATE_ICONIFIED)?;
        }
        self.get_display().end_window_grabs_on_hide(&self.downgrade());
        Ok(())
    }

    pub(crate) async fn window_manager_supports(&self, hint: &[u8]) -> Result<bool, GdkWindowError> {
        if !self.window_manager_running().await? { return Ok(false); }
        let Some(atom) = self.atom(hint, true).await? else { return Ok(false); };
        let supported = property_bytes(self.read_property(None, b"_NET_SUPPORTED").await?, 32, Some(WINDOW_ATOM_ATOM))?;
        Ok(supported.is_some_and(|b| property_words(&b).contains(&atom.id())))
    }

    pub(crate) async fn window_manager_running(&self) -> Result<bool, GdkWindowError> {
        let name = b"_NET_SUPPORTING_WM_CHECK";
        let Some(check) = self.root_word(name, WINDOW_NATIVE_WINDOW_ATOM).await? else { return Ok(false); };
        let X11OperationResult::Desktop(X11DesktopResult::PeerWindow(peer)) =
            self.execute(X11Operation::Desktop(X11DesktopOperation::PeerWindow { id: check })).await? else { return Err(wrong_reply()); };
        let Ok(property) = self.read_property(Some(peer), name).await else { return Ok(false); };
        let own = property_bytes(property, 32, Some(WINDOW_NATIVE_WINDOW_ATOM))?;
        Ok(own.is_some_and(|b| property_words(&b).first() == Some(&check)))
    }

    async fn refresh_wm_state(&self, context: &GdkNativeTranslation<'_>) -> Result<(), GdkWindowError> {
        if self.0.window_type.get() != GdkNativeWindowType::Toplevel { return Ok(()); }
        let atoms = self.words(b"_NET_WM_STATE", WINDOW_ATOM_ATOM).await.ok().flatten().unwrap_or_default();
        let mut present = [false; 6];
        for (slot, name) in present.iter_mut().zip([
            X11WmStateHint::Sticky.atom_name(), X11WmStateHint::MaximizedVertical.atom_name(),
            X11WmStateHint::MaximizedHorizontal.atom_name(), X11WmStateHint::Fullscreen.atom_name(),
            WINDOW_HIDDEN_STATE_ATOM, b"_NET_WM_STATE_FOCUSED",
        ]) {
            *slot = self.atom(name, true).await?.is_some_and(|a| atoms.contains(&a.id()));
        }
        let [sticky, vertical, horizontal, fullscreen, hidden, focused] = present;
        let focused = focused || !self.window_manager_supports(b"_NET_WM_STATE_FOCUSED").await?;
        let all_desktops = self.words(b"_NET_WM_DESKTOP", WINDOW_CARDINAL_ATOM).await.ok().flatten().and_then(|w| w.first().copied()) == Some(WINDOW_ALL_DESKTOPS);
        let was_sticky = self.0.state_flags.get() & GDK_WINDOW_STATE_STICKY != 0;
        let sticky = if was_sticky { sticky && all_desktops } else { sticky || all_desktops };
        let (mut set, mut unset) = (0, 0);
        for (on, flag) in [
            (sticky, GDK_WINDOW_STATE_STICKY), (fullscreen, GDK_WINDOW_STATE_FULLSCREEN),
            (vertical && horizontal, GDK_WINDOW_STATE_MAXIMIZED), (focused, GDK_WINDOW_STATE_FOCUSED),
            (hidden, GDK_WINDOW_STATE_ICONIFIED),
        ] {
            if on { set |= flag; } else { unset |= flag; }
        }
        context.queues.synthesize_window_state(self, unset, set)
    }

    async fn configure_area(&self, geometry: X11WindowGeometry, event_position: bool) -> Result<crate::geometry::GdkRectangle, GdkWindowError> {
        let (scale, root_scale) = (self.get_scale_factor(), self.get_root_scale_factor());
        let (x, y) = if event_position {
            (root_scale.physical_to_logical(i64::from(geometry.x)), root_scale.physical_to_logical(i64::from(geometry.y)))
        } else {
            let o = self.get_origin().await?;
            (o.x, o.y)
        };
        Ok(crate::geometry::GdkRectangle {
            x: x.trunc() as i32,
            y: y.trunc() as i32,
            width: scale.physical_to_logical(i64::from(geometry.width)).ceil() as i32,
            height: scale.physical_to_logical(i64::from(geometry.height)).ceil() as i32,
        })
    }
}

fn key_payload(keymap: Option<&crate::gdk_keymap::GdkKeymap>, input: &crate::x11::X11InputEvent) -> crate::gdk_event::GdkEventPayload {
    let mut state = u32::from(input.state);
    let keycode = u32::from(input.detail);
    let (mut keyval, mut group, mut is_modifier) = (GDK_KEY_VOID_SYMBOL, 0, false);
    if let Some(keymap) = keymap {
        group = keymap.group_for_state(state);
        let mut extra = state;
        if let Some(tr) = keymap.translate_keyboard_state(keycode, state, group) {
            keyval = tr.keyval;
            extra &= !tr.consumed_modifiers;
        }
        keymap.add_virtual_modifiers(&mut extra);
        state |= extra;
        is_modifier = keymap.key_is_modifier(keycode);
    }
    crate::gdk_event::GdkEventPayload::Key {
        time: input.time_ms, state, keyval, hardware_keycode: u16::from(input.detail),
        group, is_modifier, text: key_text(keyval, state),
    }
}

const XI_ALL_MASTER_DEVICES: u16 = 1;
const XI2_HANDLED_EVENTS: GdkEventMask = GdkEventMask::KEY_PRESS
    .union(GdkEventMask::KEY_RELEASE).union(GdkEventMask::BUTTON_PRESS).union(GdkEventMask::BUTTON_RELEASE)
    .union(GdkEventMask::SCROLL).union(GdkEventMask::SMOOTH_SCROLL).union(GdkEventMask::ENTER_NOTIFY)
    .union(GdkEventMask::LEAVE_NOTIFY).union(GdkEventMask::POINTER_MOTION).union(GdkEventMask::POINTER_MOTION_HINT)
    .union(GdkEventMask::BUTTON1_MOTION).union(GdkEventMask::BUTTON2_MOTION).union(GdkEventMask::BUTTON3_MOTION)
    .union(GdkEventMask::BUTTON_MOTION).union(GdkEventMask::FOCUS_CHANGE).union(GdkEventMask::TOUCH);
const XI2_HANDLED_CORE_BITS: u32 = 0x3fff | (1 << 21);
const NATIVE_ROUTING_EVENTS: GdkEventMask = GdkEventMask::EXPOSURE
    .union(GdkEventMask::VISIBILITY_NOTIFY).union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY);
const NATIVE_TOPLEVEL_EVENTS: GdkEventMask = GdkEventMask::TOUCH.union(GdkEventMask::TOUCHPAD_GESTURE)
    .union(GdkEventMask::POINTER_MOTION).union(GdkEventMask::BUTTON_PRESS)
    .union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::SCROLL);
const XI_KEY_PRESS: u16 = 2;
const XI_KEY_RELEASE: u16 = 3;
const XI_BUTTON_PRESS: u16 = 4;
const XI_BUTTON_RELEASE: u16 = 5;
const XI_MOTION: u16 = 6;
const XI_ENTER: u16 = 7;
const XI_LEAVE: u16 = 8;
const XI_FOCUS_IN: u16 = 9;
const XI_FOCUS_OUT: u16 = 10;
const XI_TOUCH_BEGIN: u16 = 18;
const XI_TOUCH_UPDATE: u16 = 19;
const XI_TOUCH_END: u16 = 20;
const XI_HEADER_DEVICE: usize = 10;
const XI_HEADER_TIME: usize = 12;
const XI_HEADER_DETAIL: usize = 16;
const XI_HEADER_ROOT: usize = 20;
const XI_HEADER_EVENT: usize = 24;
const XI_HEADER_CHILD: usize = 28;
const XI_CROSSING_MODE: usize = 18;
const XI_CROSSING_DETAIL: usize = 19;
const XI_ROOT_X: usize = 0;
const XI_ROOT_Y: usize = 4;
const XI_EVENT_X: usize = 8;
const XI_EVENT_Y: usize = 12;
const XI_DEVICE_BUTTONS_LEN: usize = 16;
const XI_DEVICE_VALUATORS_LEN: usize = 18;
const XI_DEVICE_SOURCE: usize = 20;
const XI_DEVICE_FLAGS: usize = 24;
const XI_DEVICE_EFFECTIVE_MODS: usize = 40;
const XI_DEVICE_EFFECTIVE_GROUP: usize = 47;
const XI_DEVICE_MASKS: usize = 48;
const XI_CROSSING_SAME_SCREEN: usize = 16;
const XI_CROSSING_FOCUS: usize = 17;
const XI_CROSSING_BUTTONS_LEN: usize = 18;
const XI_CROSSING_EFFECTIVE_MODS: usize = 32;
const XI_CROSSING_EFFECTIVE_GROUP: usize = 39;
const XI_CROSSING_BUTTONS: usize = 40;
const XI_POINTER_EMULATED: u32 = 1 << 16;
const XI_TOUCH_EMULATING_POINTER: u32 = 1 << 17;
const XI_FIXED16_DENOMINATOR: f64 = 65_536.0;
const XI_FIXED32_DENOMINATOR: f64 = 4_294_967_296.0;
const XI_VALUATOR_BYTES: usize = 8;
const XI_STATE_BUTTONS: usize = 3;
const XI_GROUP_SHIFT: u32 = 13;

fn xi_u16(bytes: &[u8], off: usize) -> Option<u16> { Some(u16::from_le_bytes(bytes.get(off..off + 2)?.try_into().ok()?)) }
fn xi_u32(bytes: &[u8], off: usize) -> Option<u32> { Some(u32::from_le_bytes(bytes.get(off..off + 4)?.try_into().ok()?)) }
fn xi_fixed16(bytes: &[u8], off: usize) -> Option<f64> { Some(f64::from(xi_u32(bytes, off)? as i32) / XI_FIXED16_DENOMINATOR) }
fn xi_mask_bit(mask: &[u8], bit: usize) -> bool { mask.get(bit / 8).is_some_and(|b| b & (1 << (bit % 8)) != 0) }

fn xi_state(modifiers: u32, buttons: &[u8], group: u8) -> u32 {
    use crate::gdk_event::{GDK_BUTTON1_MASK, GDK_BUTTON2_MASK, GDK_BUTTON3_MASK};
    let mut state = modifiers;
    for (button, mask) in [GDK_BUTTON1_MASK, GDK_BUTTON2_MASK, GDK_BUTTON3_MASK].into_iter().enumerate().take(XI_STATE_BUTTONS) {
        if xi_mask_bit(buttons, button + 1) { state |= mask; }
    }
    state | (u32::from(group) << XI_GROUP_SHIFT)
}

fn input_event_bits(events: GdkEventMask) -> u32 {
    let bit = |ev: u16| 1_u32 << ev;
    let has = |m: GdkEventMask| events.contains(m);
    let mut bits = 0;
    if has(GdkEventMask::POINTER_MOTION) || has(GdkEventMask::POINTER_MOTION_HINT) || has(GdkEventMask::SMOOTH_SCROLL) { bits |= bit(XI_MOTION); }
    if has(GdkEventMask::BUTTON_MOTION) || has(GdkEventMask::BUTTON1_MOTION) || has(GdkEventMask::BUTTON2_MOTION) || has(GdkEventMask::BUTTON3_MOTION) {
        bits |= bit(XI_BUTTON_PRESS) | bit(XI_BUTTON_RELEASE) | bit(XI_MOTION);
    }
    if has(GdkEventMask::SCROLL) { bits |= bit(XI_BUTTON_PRESS) | bit(XI_BUTTON_RELEASE); }
    for (mask, ev) in [
        (GdkEventMask::BUTTON_PRESS, XI_BUTTON_PRESS), (GdkEventMask::BUTTON_RELEASE, XI_BUTTON_RELEASE),
        (GdkEventMask::KEY_PRESS, XI_KEY_PRESS), (GdkEventMask::KEY_RELEASE, XI_KEY_RELEASE),
        (GdkEventMask::ENTER_NOTIFY, XI_ENTER), (GdkEventMask::LEAVE_NOTIFY, XI_LEAVE),
    ] {
        if has(mask) { bits |= bit(ev); }
    }
    if has(GdkEventMask::FOCUS_CHANGE) { bits |= bit(XI_FOCUS_IN) | bit(XI_FOCUS_OUT); }
    if has(GdkEventMask::TOUCH) { bits |= bit(XI_TOUCH_BEGIN) | bit(XI_TOUCH_UPDATE) | bit(XI_TOUCH_END); }
    bits
}

fn reset_scroll_sources(source: &GdkDevice) {
    if source.get_device_type() == GdkDeviceType::Master {
        for slave in source.list_slave_devices() { slave.reset_scroll_valuators(); }
    } else {
        source.reset_scroll_valuators();
    }
}

pub(crate) fn input_event_window(generic: &crate::x11::X11GenericEvent) -> Option<u32> {
    matches!(generic.event_type(), XI_KEY_PRESS..=XI_FOCUS_OUT | XI_TOUCH_BEGIN..=XI_TOUCH_END)
        .then(|| xi_u32(generic.header(), XI_HEADER_EVENT)).flatten()
}

impl GdkWindow {
    async fn select_input_device_events(&self, device: u16, events: GdkEventMask) -> Result<(), GdkWindowError> {
        let X11OperationResult::Desktop(X11DesktopResult::PeerWindow(window)) =
            self.execute(X11Operation::Desktop(X11DesktopOperation::PeerWindow { id: self.native_window().id() })).await?
        else { return Err(wrong_reply()); };
        let mask = crate::x11::input::X11InputEventMask { device, events: input_event_bits(events) };
        let op = X11NativeDesktopOperation::InputSelectEvents { window, masks: vec![mask] };
        match self.execute(X11Operation::Desktop(X11DesktopOperation::Native(op))).await? {
            X11OperationResult::Desktop(X11DesktopResult::Native(X11NativeDesktopResult::InputEventsSelected(_))) => Ok(()),
            _ => Err(wrong_reply()),
        }
    }

    pub(crate) async fn translate_input_device_event(&self, generic: &crate::x11::X11GenericEvent, context: &GdkNativeTranslation<'_>) -> Result<Vec<crate::gdk_event::GdkEvent>, GdkWindowError> {
        use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkPointerEvent, GdkScrollDirection};
        if self.is_destroyed() { return Ok(Vec::new()); }
        let (header, body) = (generic.header(), generic.additional());
        let invalid = || werr(ErrorKind::InvalidArgument, "gdk window: invalid event");
        let evtype = generic.event_type();
        let manager = self.event_device_manager().ok_or_else(|| werr(ErrorKind::Unsupported, "gdk window: unsupported device"))?;
        let lookup = |off: usize, bytes: &[u8]| xi_u16(bytes, off).and_then(|id| manager.event_device_by_value(id));
        let Some(device) = lookup(XI_HEADER_DEVICE, header) else { return Ok(Vec::new()); };
        let time = xi_u32(header, XI_HEADER_TIME).ok_or_else(invalid)?;
        let detail = xi_u32(header, XI_HEADER_DETAIL).ok_or_else(invalid)?;
        let scale = self.get_scale_factor();
        let root = xi_u32(header, XI_HEADER_ROOT).ok_or_else(invalid)?;
        let root_scale = self.0.display.native_screen(root).map_or(scale, |s| s.get_root_scale_factor());
        let point = |x: usize, y: usize, factor: ScaleFactor| -> Result<GdkEventPoint, ToolkitError> {
            let (x, y) = (xi_fixed16(body, x).ok_or_else(invalid)?, xi_fixed16(body, y).ok_or_else(invalid)?);
            Ok(GdkEventPoint { x: x * f64::from(factor.denominator()) / f64::from(factor.numerator()), y: y * f64::from(factor.denominator()) / f64::from(factor.numerator()) })
        };
        let position = point(XI_EVENT_X, XI_EVENT_Y, scale)?;
        let root_position = point(XI_ROOT_X, XI_ROOT_Y, root_scale)?;
        let mut events = Vec::new();
        if matches!(evtype, XI_ENTER | XI_LEAVE | XI_FOCUS_IN | XI_FOCUS_OUT) {
            let source = lookup(XI_HEADER_DETAIL, header).unwrap_or_else(|| device.clone());
            let mode = *header.get(XI_CROSSING_MODE).ok_or_else(invalid)?;
            let notify = *header.get(XI_CROSSING_DETAIL).ok_or_else(invalid)?;
            if matches!(evtype, XI_FOCUS_IN | XI_FOCUS_OUT) {
                self.handle_focus(evtype == XI_FOCUS_IN, notify, mode, context, &mut events)?;
                return Ok(events);
            }
            if evtype == XI_ENTER && notify != X11_NOTIFY_INFERIOR && mode != X11_NOTIFY_PASSIVE_UNGRAB && self.0.window_type.get() == GdkNativeWindowType::Toplevel {
                reset_scroll_sources(&source);
            }
            let buttons_len = usize::from(xi_u16(body, XI_CROSSING_BUTTONS_LEN).ok_or_else(invalid)?);
            let buttons = body.get(XI_CROSSING_BUTTONS..XI_CROSSING_BUTTONS + buttons_len * 4).ok_or_else(invalid)?;
            let state = xi_state(xi_u32(body, XI_CROSSING_EFFECTIVE_MODS).ok_or_else(invalid)?, buttons, *body.get(XI_CROSSING_EFFECTIVE_GROUP).ok_or_else(invalid)?);
            let child = xi_u32(header, XI_HEADER_CHILD).ok_or_else(invalid)?;
            let subwindow = (child != 0).then(|| crate::gdk_device::GdkDeviceWindow::new(&self.get_display(), u64::from(child))).transpose().map_err(dev_err)?;
            let crossing_mode = match mode {
                X11_NOTIFY_GRAB | X11_NOTIFY_PASSIVE_GRAB => X11_NOTIFY_GRAB,
                X11_NOTIFY_UNGRAB | X11_NOTIFY_PASSIVE_UNGRAB => X11_NOTIFY_UNGRAB,
                _ => 0,
            };
            if device.get_device_type() == GdkDeviceType::Master {
                let same_screen = body.get(XI_CROSSING_SAME_SCREEN).is_some_and(|v| *v != 0);
                let _ = device.observe_crossing(evtype == XI_ENTER, u64::from(self.native_window().id()), u32::from(crossing_mode), u32::from(notify), same_screen);
            }
            let payload = GdkEventPayload::Crossing {
                pointer: GdkPointerEvent { time, position, root: root_position, state, axes: None, device: Some(device.clone()) },
                subwindow, mode: u32::from(crossing_mode), detail: u32::from(notify),
                focus: body.get(XI_CROSSING_FOCUS).is_some_and(|f| *f != 0),
            };
            let kind = if evtype == XI_ENTER { GdkEventType::EnterNotify } else { GdkEventType::LeaveNotify };
            let mut event = GdkEvent::native(self, kind, payload, Some(device), false)?;
            event.set_source_device(&source).map_err(event_err)?;
            events.push(event);
            return Ok(events);
        }
        let source = lookup(XI_DEVICE_SOURCE, body).unwrap_or_else(|| device.clone());
        let flags = xi_u32(body, XI_DEVICE_FLAGS).ok_or_else(invalid)?;
        let buttons_len = usize::from(xi_u16(body, XI_DEVICE_BUTTONS_LEN).ok_or_else(invalid)?) * 4;
        let valuators_len = usize::from(xi_u16(body, XI_DEVICE_VALUATORS_LEN).ok_or_else(invalid)?) * 4;
        let buttons = body.get(XI_DEVICE_MASKS..XI_DEVICE_MASKS + buttons_len).ok_or_else(invalid)?;
        let valuator_mask = body.get(XI_DEVICE_MASKS + buttons_len..XI_DEVICE_MASKS + buttons_len + valuators_len).ok_or_else(invalid)?;
        let mut values = body[XI_DEVICE_MASKS + buttons_len + valuators_len..].chunks_exact(XI_VALUATOR_BYTES)
            .map(|v| f64::from(xi_u32(v, 0).unwrap_or(0) as i32) + f64::from(xi_u32(v, 4).unwrap_or(0)) / XI_FIXED32_DENOMINATOR);
        let valuators: Vec<Option<f64>> = (0..valuators_len * 8).map(|bit| xi_mask_bit(valuator_mask, bit).then(|| values.next()).flatten()).collect();
        let mut state = xi_state(xi_u32(body, XI_DEVICE_EFFECTIVE_MODS).ok_or_else(invalid)?, buttons, *body.get(XI_DEVICE_EFFECTIVE_GROUP).ok_or_else(invalid)?);
        let window_size = if matches!(evtype, XI_BUTTON_PRESS..=XI_MOTION | XI_TOUCH_BEGIN..=XI_TOUCH_END) {
            let g = self.get_geometry().await?;
            [g.width, g.height]
        } else { [0.0, 0.0] };
        let screen_size = self.0.display.native_screen(self.0.screen_root).map_or([0.0, 0.0], |s| [s.get_width(), s.get_height()]);
        let axes = || device.translate_event_axes(&valuators, [position.x, position.y], window_size, screen_size);
        let pointer = |state: u32, axes: Option<Vec<f64>>| GdkPointerEvent { time, position, root: root_position, state, axes, device: Some(device.clone()) };
        let button = u8::try_from(detail).unwrap_or(0);
        let smooth = if evtype == XI_MOTION && device.get_device_type() != GdkDeviceType::Slave { source.scroll_valuators_changed(&valuators) } else { None };
        let (kind, payload) = match evtype {
            XI_KEY_PRESS | XI_KEY_RELEASE => {
                let group = *body.get(XI_DEVICE_EFFECTIVE_GROUP).ok_or_else(invalid)?;
                let input = crate::x11::X11InputEvent {
                    kind: crate::x11::X11InputKind::KeyPress, detail: button, time_ms: time, root,
                    window: self.native_window().id(), child: 0, root_x: 0, root_y: 0, x: 0, y: 0,
                    state: (state & u32::from(u16::MAX)) as u16, same_screen: true,
                };
                let mut payload = key_payload(context.keymap.as_ref(), &input);
                if let GdkEventPayload::Key { group: slot, .. } = &mut payload { *slot = group; }
                (if evtype == XI_KEY_PRESS { GdkEventType::KeyPress } else { GdkEventType::KeyRelease }, payload)
            }
            XI_BUTTON_PRESS | XI_BUTTON_RELEASE if (X11_SCROLL_UP_BUTTON..=X11_SCROLL_RIGHT_BUTTON).contains(&button) => {
                if evtype == XI_BUTTON_RELEASE { return Ok(events); }
                let direction = match button {
                    X11_SCROLL_UP_BUTTON => GdkScrollDirection::Up,
                    X11_SCROLL_DOWN_BUTTON => GdkScrollDirection::Down,
                    X11_SCROLL_LEFT_BUTTON => GdkScrollDirection::Left,
                    _ => GdkScrollDirection::Right,
                };
                (GdkEventType::Scroll, GdkEventPayload::Scroll { pointer: pointer(state, None), direction, delta: GdkEventPoint::default(), is_stop: false })
            }
            XI_BUTTON_PRESS | XI_BUTTON_RELEASE => {
                let kind = if evtype == XI_BUTTON_PRESS { GdkEventType::ButtonPress } else { GdkEventType::ButtonRelease };
                (kind, GdkEventPayload::Button { pointer: pointer(state, Some(axes())), button: detail })
            }
            XI_MOTION if smooth.is_some() => {
                let [x, y] = smooth.unwrap_or([0.0; 2]);
                (GdkEventType::Scroll, GdkEventPayload::Scroll { pointer: pointer(state, None), direction: GdkScrollDirection::Smooth, delta: GdkEventPoint { x, y }, is_stop: x == 0.0 && y == 0.0 })
            }
            XI_MOTION => (GdkEventType::MotionNotify, GdkEventPayload::Motion { pointer: pointer(state, Some(axes())), is_hint: false }),
            XI_TOUCH_BEGIN | XI_TOUCH_UPDATE | XI_TOUCH_END => {
                if evtype != XI_TOUCH_END { state |= crate::gdk_event::GDK_BUTTON1_MASK; }
                let kind = match evtype { XI_TOUCH_BEGIN => GdkEventType::TouchBegin, XI_TOUCH_UPDATE => GdkEventType::TouchUpdate, _ => GdkEventType::TouchEnd };
                let seq = self.0.display.touch_sequence(&device, detail, evtype == XI_TOUCH_END);
                (kind, GdkEventPayload::Touch { pointer: pointer(state, Some(axes())), sequence: Some(seq), emulating_pointer: flags & XI_TOUCH_EMULATING_POINTER != 0 })
            }
            _ => return Ok(events),
        };
        let mut event = GdkEvent::native(self, kind, payload, Some(device), false)?;
        event.set_source_device(&source).map_err(event_err)?;
        if matches!(event.get_event_type(), GdkEventType::ButtonPress | GdkEventType::ButtonRelease | GdkEventType::MotionNotify) {
            event.set_device_tool(source.get_tool());
        }
        if matches!(evtype, XI_KEY_PRESS | XI_KEY_RELEASE) { event.set_scancode(u16::from(button)); }
        if flags & XI_POINTER_EMULATED != 0 && matches!(evtype, XI_BUTTON_PRESS..=XI_MOTION) { event.set_pointer_emulated(true); }
        events.push(event);
        Ok(events)
    }
}

pub(crate) fn rounded_rect_scanlines(width: u32, height: u32, radii: [f64; 4]) -> Vec<PixelRect> {
    rounded_spans(width, height, radii, false)
}

// For alpha surfaces only remove pixels whose distance to the arc is at least
// half a pixel outside. This is the zero-coverage boundary in clip_rounded_pixels.
fn corner_inset(dy_edge: f64, radius: f64, alpha: bool) -> u32 {
    if radius <= 0.5 || dy_edge >= radius { return 0; }
    let dy = radius - dy_edge;
    if alpha {
        let outer = radius + 0.5;
        (radius - (outer * outer - dy * dy).sqrt() - 0.5).ceil().max(0.0) as u32
    } else {
        (radius - (radius * radius - dy * dy).max(0.0).sqrt()).round().max(0.0) as u32
    }
}

fn rounded_spans(width: u32, height: u32, radii: [f64; 4], alpha: bool) -> Vec<PixelRect> {
    if width == 0 || height == 0 { return Vec::new(); }
    let [tl, tr, br, bl] = normalized_corner_radii(f64::from(width), f64::from(height), radii);
    let h = f64::from(height);
    let mut rects: Vec<PixelRect> = Vec::new();
    let inset = |dy, radius| corner_inset(dy, radius, alpha);
    for y in 0..height {
        let cy = f64::from(y) + 0.5;
        let x0 = inset(cy, tl).max(inset(h - cy, bl)).min(width);
        let x1 = width.saturating_sub(inset(cy, tr).max(inset(h - cy, br)));
        if x1 <= x0 { continue; }
        let (run_w, x0_i, y_i) = (x1 - x0, i64::from(x0), i64::from(y));
        if let Some(last) = rects.last_mut()
            && last.x() == x0_i && last.width() == run_w && last.y() + i64::from(last.height()) == y_i
                && let Ok(merged) = PixelRect::new(last.x(), last.y(), last.width(), last.height() + 1) {
                    *last = merged;
                    continue;
                }
        if let Ok(rect) = PixelRect::new(x0_i, y_i, run_w, 1) { rects.push(rect); }
    }
    rects
}

pub fn rounded_corner_cuts(width: u32, height: u32, radii: [f64; 4]) -> Vec<PixelRect> {
    if width == 0 || height == 0 { return Vec::new(); }
    let [tl, tr, br, bl] = normalized_corner_radii(f64::from(width), f64::from(height), radii);
    let h = f64::from(height);
    // GPU clear rectangles must preserve the same fringe as the native shape.
    let inset = |dy, radius| corner_inset(dy, radius, true);
    let mut cuts = Vec::new();
    let push_merged = |cuts: &mut Vec<PixelRect>, x: u32, y: u32, w: u32| {
        if w == 0 { return; }
        let (xi, yi) = (i64::from(x), i64::from(y));
        if let Some(last) = cuts.last_mut()
            && last.x() == xi
            && last.width() == w
            && last.y() + i64::from(last.height()) == yi
            && let Ok(merged) = PixelRect::new(last.x(), last.y(), last.width(), last.height() + 1)
        {
            *last = merged;
            return;
        }
        if let Ok(rect) = PixelRect::new(xi, yi, w, 1) { cuts.push(rect); }
    };
    for y in 0..height {
        let cy = f64::from(y) + 0.5;
        let x0 = inset(cy, tl).max(inset(h - cy, bl)).min(width);
        let x1 = width.saturating_sub(inset(cy, tr).max(inset(h - cy, br)));
        if x1 <= x0 {
            push_merged(&mut cuts, 0, y, width);
        } else {
            push_merged(&mut cuts, 0, y, x0);
            push_merged(&mut cuts, x1, y, width - x1);
        }
    }
    cuts
}

#[cfg(test)]
#[path = "../drawing_tests/unit/gdk_window_popup_clip.rs"]
mod popup_clip_tests;

pub(crate) fn same_pointer_motion(previous: &X11Event, next: &X11Event) -> bool {
    use crate::x11::X11InputKind::Motion;
    let (X11EventKind::Input(a), X11EventKind::Input(b)) = (&previous.kind, &next.kind) else { return false; };
    a.kind == Motion && b.kind == Motion && a.window == b.window && a.root == b.root
        && a.child == b.child && a.state == b.state && a.detail == b.detail
        && a.same_screen == b.same_screen && previous.synthetic == next.synthetic
}

#[cfg(test)]
#[path = "../tests/unit/gdk_window_input.rs"]
mod input_tests;

#[cfg(test)]
#[path = "../drawing_tests/unit/gdk_window_resize.rs"]
mod resize_tests;

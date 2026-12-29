//! Module: hex_toolkit::wayland
//! Purpose: Native Linux Wayland client backend implementing xdg-shell toplevels & popups,
//! server-side decorations (`zxdg_decoration_manager_v1`), pointer/scroll/keyboard (`libxkbcommon`),
//! HiDPI outputs, theme & custom cursors (`libwayland-cursor`), `wl_data_device` clipboard,
//! `wl_shm` CPU presentation fallback, and raw `(wl_display, wl_surface)` handles for direct
//! Vulkan (`VK_KHR_wayland_surface`) and OpenGL (`libwayland-egl`) GPU rendering.

#![allow(unsafe_code)]

use crate::clipboard::{AsyncPipeStream, PriorityPipeScheduler};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
pub(crate) mod ffi;
mod shadow;
mod shm;

use crate::accelerator::{
    ACCEL_ALT, ACCEL_CONTROL, ACCEL_MOD3, ACCEL_MOD4, ACCEL_MOD5, ACCEL_SHIFT,
};
use crate::geometry::{PixelDimensions, PixelRect};
use crate::identity::OwnerId;
use crate::scaling::ScaleFactor;
use crate::surface::{CpuSurface, RgbaPixel};
use crate::x11::outputs::{
    X11DesktopSettings, X11Output, X11OutputIcc, X11OutputIccState, X11OutputId,
    X11OutputProfileSource, X11OutputScaleSource, X11OutputSnapshot, X11OutputWatch,
    X11RandrMonitor,
};
use crate::x11::{
    X11Atom, X11AtomName, X11CoordinateObservation, X11CoreGrabObservation, X11CoreGrabStatus,
    X11CoreWindowOperation, X11CoreWindowResult, X11CrossingEvent, X11CursorCapabilities,
    X11CursorImage, X11CursorLease, X11CursorPolicy, X11DesktopOperation, X11DesktopResult,
    X11Error, X11Event, X11EventKind, X11EventMask, X11FocusDestination, X11FocusRevert,
    X11FocusState, X11GeometryObservation, X11GraphicsContext, X11InputEvent, X11InputKind,
    X11NativeDesktopOperation, X11NativeDesktopResult, X11ObservedFocus, X11ObservedMessage,
    X11PeerWindow, X11PixmapFormat, X11PointerObservation, X11PropertyData, X11PropertyReply,
    X11PropertyState, X11Request, X11RequestSerial, X11ResizeEdge, X11Screen, X11ScreenMetadata,
    X11ServerMessage, X11Setup, X11ShapeKind, X11SyncReport, X11TreeObservation, X11Visual,
    X11Window, X11WindowAttributes, X11WindowControl, X11WindowGeometry, X11WindowMapState,
    X11WmStateHint,
};
use crate::x11_keyboard::{
    X11CoreKeymap, X11CoreModifierMap, X11KeyboardMappingRequest, X11KeyboardRange,
    X11ModifierMappingRequest,
};
use crate::x11_worker::{
    MAX_X11_WORKER_POLL_MESSAGES, X11MessagePollReport, X11MessagePollStop, X11Operation,
    X11OperationResult, X11WorkerError,
};
use ffi::{
    MAP_FAILED, MAP_PRIVATE, POLLIN, PROT_READ, PollFd, WL_DATA_DEVICE_EVENT_DATA_OFFER,
    WL_DATA_DEVICE_EVENT_DROP, WL_DATA_DEVICE_EVENT_ENTER, WL_DATA_DEVICE_EVENT_LEAVE,
    WL_DATA_DEVICE_EVENT_MOTION, WL_DATA_DEVICE_EVENT_SELECTION,
    WL_DATA_DEVICE_MANAGER_CREATE_DATA_SOURCE, WL_DATA_DEVICE_MANAGER_GET_DATA_DEVICE,
    WL_DATA_DEVICE_RELEASE, WL_DATA_DEVICE_SET_SELECTION, WL_DATA_DEVICE_START_DRAG,
    WL_DATA_OFFER_ACCEPT, WL_DATA_OFFER_DESTROY, WL_DATA_OFFER_EVENT_ACTION,
    WL_DATA_OFFER_EVENT_OFFER, WL_DATA_OFFER_EVENT_SOURCE_ACTIONS, WL_DATA_OFFER_FINISH,
    WL_DATA_OFFER_RECEIVE, WL_DATA_OFFER_SET_ACTIONS, WL_DATA_SOURCE_DESTROY,
    WL_DATA_SOURCE_EVENT_ACTION, WL_DATA_SOURCE_EVENT_CANCELLED,
    WL_DATA_SOURCE_EVENT_DND_DROP_PERFORMED, WL_DATA_SOURCE_EVENT_DND_FINISHED,
    WL_DATA_SOURCE_EVENT_SEND, WL_DATA_SOURCE_EVENT_TARGET, WL_DATA_SOURCE_OFFER,
    WL_DATA_SOURCE_SET_ACTIONS, WL_KEYBOARD_KEY_STATE_PRESSED, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1,
    WL_OUTPUT_MODE_CURRENT, WL_POINTER_AXIS_HORIZONTAL_SCROLL, WL_POINTER_AXIS_VERTICAL_SCROLL,
    WL_POINTER_BUTTON_STATE_PRESSED, WL_SEAT_CAPABILITY_KEYBOARD, WL_SEAT_CAPABILITY_POINTER,
    WaylandClientLib, WaylandCursorLib, WlArgument, WlCursorTheme, WlDispatcherFunc, WlDisplay,
    WlInterface, WlMessage, WlProxy, XDG_POPUP_INTERFACE, XDG_POSITIONER_ANCHOR_TOP_LEFT,
    XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_X, XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_Y,
    XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_X, XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_Y,
    XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT, XDG_POSITIONER_INTERFACE, XDG_SURFACE_INTERFACE,
    XDG_TOPLEVEL_INTERFACE, XDG_TOPLEVEL_STATE_ACTIVATED, XDG_TOPLEVEL_STATE_FULLSCREEN,
    XDG_TOPLEVEL_STATE_MAXIMIZED, XDG_WM_BASE_INTERFACE, XKB_KEYMAP_FORMAT_TEXT_V1,
    XKB_STATE_MODS_EFFECTIVE, XkbLib, ZWLR_LAYER_SHELL_LAYER_TOP, ZWLR_LAYER_SHELL_V1_INTERFACE,
    ZWLR_LAYER_SURFACE_ANCHOR_BOTTOM, ZWLR_LAYER_SURFACE_ANCHOR_LEFT,
    ZWLR_LAYER_SURFACE_ANCHOR_RIGHT, ZWLR_LAYER_SURFACE_ANCHOR_TOP,
    ZWLR_LAYER_SURFACE_V1_INTERFACE, ZXDG_DECORATION_MANAGER_V1_INTERFACE,
    ZXDG_OUTPUT_MANAGER_V1_INTERFACE, ZXDG_OUTPUT_V1_INTERFACE,
    ZXDG_TOPLEVEL_DECORATION_V1_INTERFACE, ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE,
    adopt_nonblocking_fd, close, create_nonblocking_pipe, mmap, munmap, poll, wl_fixed_to_f64,
};
use shm::{ShmSlot, ShmSurface};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{CStr, CString, c_int, c_void};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::ptr;
use std::sync::{Arc, Mutex};

const ROOT_WINDOW_ID: u32 = 1;
const VISUAL_RGB24_ID: u32 = 0x21;
const VISUAL_ARGB32_ID: u32 = 0x22;
const FIRST_WINDOW_ID: u32 = 0x0020_0001;
const FIRST_ATOM_ID: u32 = 0x0100;
const SCROLL_STEP: f64 = 10.0;
const MAX_SCROLL_STEPS: u32 = 8;
const WAYLAND_MAX_DRAIN_PASSES: usize = 64;
const WAYLAND_PIPE_CHUNKS_PER_TURN: usize = 4;
const WL_DATA_DEVICE_V3: u32 = 3;

fn wl_err(kind: ErrorKind, prefix: &str, msg: &str) -> X11Error {
    ToolkitError::message(ErrorDomain::Native, kind, format!("{prefix}{msg}"))
}
fn err_unsupported(msg: &str) -> X11Error { wl_err(ErrorKind::Unsupported, "x11: unsupported: ", msg) }
fn err_invalid(msg: &str) -> X11Error { wl_err(ErrorKind::InvalidArgument, "x11: invalid: ", msg) }
fn err_limit(msg: &str) -> X11Error { wl_err(ErrorKind::Overflow, "x11: limit: ", msg) }
fn would_block() -> X11Error {
    ToolkitError::from(std::io::Error::new(std::io::ErrorKind::WouldBlock, "no pending Wayland event"))
}

unsafe fn wl_destroy_if(wl: &WaylandClientLib, proxy: *mut WlProxy, opcode: u32) {
    if !proxy.is_null() { unsafe { wl.call_destroy(proxy, opcode) }; }
}
unsafe fn wl_add_disp(wl: &WaylandClientLib, proxy: *mut WlProxy, f: WlDispatcherFunc, data: *const c_void) {
    if !proxy.is_null() { unsafe { (wl.proxy_add_dispatcher)(proxy, f, data, ptr::null_mut()) }; }
}
unsafe fn wl_create_disp(
    wl: &WaylandClientLib,
    parent: *mut WlProxy,
    opcode: u32,
    iface: *const WlInterface,
    args: &mut [WlArgument],
    f: WlDispatcherFunc,
    data: *const c_void,
) -> *mut WlProxy {
    let p = unsafe { wl.create(parent, opcode, iface, args) };
    unsafe { wl_add_disp(wl, p, f, data) };
    p
}
fn cstr_owned(p: *const std::ffi::c_char) -> Option<String> {
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

/// Raw native Wayland display/surface pointer pair for GPU presentation (Vulkan/EGL).
#[derive(Clone, Copy, Debug)]
pub(crate) struct WaylandSurfaceHandles {
    pub display: *mut c_void,
    pub surface: *mut c_void,
}
unsafe impl Send for WaylandSurfaceHandles {}
unsafe impl Sync for WaylandSurfaceHandles {}

#[derive(Default)]
struct WaylandSurfaceRegistryInner {
    handles: HashMap<u32, WaylandSurfaceHandles>,
    gpu_bound: HashSet<u32>,
    shadowed: HashSet<u32>,
    server_decorations: bool,
    frame_depth: usize,
}

#[derive(Clone, Default)]
pub(crate) struct WaylandSurfaceRegistry {
    inner: Arc<Mutex<WaylandSurfaceRegistryInner>>,
}

// Virtual children share a wl_surface. Never attach the partially painted
// parent while a tree of child uploads is in flight, even on buffer release.
pub(crate) struct WaylandFrameBatch(WaylandSurfaceRegistry);

impl Drop for WaylandFrameBatch {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.inner.lock() { state.frame_depth -= 1; }
    }
}

impl WaylandSurfaceRegistry {
    pub(crate) fn begin_frame(&self) -> Option<WaylandFrameBatch> {
        self.inner.lock().ok()?.frame_depth += 1;
        Some(WaylandFrameBatch(self.clone()))
    }
    fn in_frame(&self) -> bool { self.inner.lock().is_ok_and(|s| s.frame_depth != 0) }
    fn insert(&self, id: u32, display: *mut WlDisplay, surface: *mut WlProxy) {
        if let Ok(mut g) = self.inner.lock() {
            g.handles.insert(id, WaylandSurfaceHandles { display: display.cast(), surface: surface.cast() });
            g.gpu_bound.remove(&id);
        }
    }
    pub fn remove(&self, id: u32) {
        if let Ok(mut g) = self.inner.lock() {
            g.handles.remove(&id);
            g.gpu_bound.remove(&id);
            g.shadowed.remove(&id);
        }
    }
    pub fn get(&self, id: u32) -> Option<WaylandSurfaceHandles> {
        self.inner.lock().ok()?.handles.get(&id).copied()
    }
    pub(crate) fn mark_gpu_bound(&self, id: u32) {
        if let Ok(mut g) = self.inner.lock() { g.gpu_bound.insert(id); }
    }
    pub(crate) fn clear_gpu_bound(&self, id: u32) {
        if let Ok(mut g) = self.inner.lock() { g.gpu_bound.remove(&id); }
    }
    pub(crate) fn is_gpu_bound(&self, id: u32) -> bool {
        self.inner.lock().is_ok_and(|g| g.gpu_bound.contains(&id))
    }
    pub(crate) fn set_shadow(&self, id: u32, shown: bool) {
        if let Ok(mut g) = self.inner.lock() {
            if shown { g.shadowed.insert(id); } else { g.shadowed.remove(&id); }
        }
    }
    fn has_shadow(&self, id: u32) -> bool { self.inner.lock().is_ok_and(|g| g.shadowed.contains(&id)) }
    pub(crate) fn set_server_decorations(&self, supported: bool) {
        if let Ok(mut g) = self.inner.lock() { g.server_decorations = supported; }
    }
    pub(crate) fn supports_server_decorations(&self) -> bool {
        self.inner.lock().is_ok_and(|g| g.server_decorations)
    }
}

/// Resolves the next physical surface size `(width, height)` after an `xdg_surface.configure`.
fn resolve_configured_physical_size(current: (u16, u16), pending_logical: (i32, i32), scale: i32) -> (u16, u16) {
    let f = scale.max(1);
    let dim = |p: i32, cur: u16| if p > 0 { p.saturating_mul(f).clamp(1, i32::from(u16::MAX)) as u16 } else { cur.max(1) };
    (dim(pending_logical.0, current.0), dim(pending_logical.1, current.1))
}

pub(crate) type WaylandStreamOpen =
    Arc<dyn Fn(&str) -> ToolkitResult<Box<dyn Read + Send>> + Send + Sync>;
pub(crate) type WaylandSendHandler = Arc<dyn Fn(u64, String, AsyncPipeStream) + Send + Sync>;

#[derive(Clone, Default)]
pub(crate) struct WaylandClipboardBridge {
    inner: Arc<Mutex<WaylandClipboardShared>>,
}

#[derive(Default)]
struct WaylandClipboardShared {
    offer_mimes: Vec<String>,
    offer_generation: u64,
    pending_read_streams:
        VecDeque<(String, std::sync::mpsc::SyncSender<ToolkitResult<AsyncPipeStream>>)>,
    local_mimes: Vec<String>,
    local_generation: u64,
    local_stream_open: Option<WaylandStreamOpen>,
    local_send_handler: Option<WaylandSendHandler>,
    owns_selection: bool,
    pending_claim: Option<(u64, Vec<String>)>,
    pending_release: bool,
}

impl WaylandClipboardBridge {
    pub(crate) fn available_mimes(&self) -> Vec<String> {
        let Ok(s) = self.inner.lock() else { return Vec::new() };
        if s.owns_selection { s.local_mimes.clone() } else { s.offer_mimes.clone() }
    }

    pub(crate) fn owns_selection(&self) -> bool {
        self.inner.lock().is_ok_and(|s| s.owns_selection)
    }

    pub(crate) fn owns_generation(&self, generation: u64) -> bool {
        self.inner
            .lock()
            .is_ok_and(|s| s.owns_selection && s.local_generation == generation)
    }

    pub(crate) fn set_local_offer(
        &self,
        mimes: Vec<String>,
        stream_open: Option<WaylandStreamOpen>,
        send_handler: Option<WaylandSendHandler>,
    ) -> u64 {
        let Ok(mut s) = self.inner.lock() else { return 0 };
        s.local_generation = s.local_generation.saturating_add(1).max(1);
        let generation = s.local_generation;
        s.local_mimes = mimes.clone();
        s.local_stream_open = stream_open;
        s.local_send_handler = send_handler;
        s.pending_claim = Some((generation, mimes));
        s.pending_release = false;
        s.owns_selection = true;
        generation
    }

    pub(crate) fn release_local_selection(&self) {
        if let Ok(mut s) = self.inner.lock() {
            s.local_generation = s.local_generation.saturating_add(1);
            s.local_mimes.clear();
            s.local_stream_open = None;
            s.local_send_handler = None;
            s.owns_selection = false;
            s.pending_claim = None;
            s.pending_release = true;
        }
    }

    pub(crate) fn request_read_stream(
        &self,
        mime: String,
    ) -> std::sync::mpsc::Receiver<ToolkitResult<AsyncPipeStream>> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if let Ok(mut s) = self.inner.lock() {
            s.pending_read_streams.push_back((mime, tx));
        }
        rx
    }
}

pub const WL_DND_ACTION_NONE: u32 = ffi::WL_DATA_DEVICE_MANAGER_DND_ACTION_NONE;
pub const WL_DND_ACTION_COPY: u32 = ffi::WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY;
pub const WL_DND_ACTION_MOVE: u32 = ffi::WL_DATA_DEVICE_MANAGER_DND_ACTION_MOVE;
pub const WL_DND_ACTION_ASK: u32 = ffi::WL_DATA_DEVICE_MANAGER_DND_ACTION_ASK;

#[derive(Clone, Debug, PartialEq)]
pub enum WaylandDndEvent {
    Enter {
        window_id: u32,
        serial: u32,
        x: f64,
        y: f64,
        mimes: Vec<String>,
        source_actions: u32,
        selected_action: u32,
    },
    Motion {
        window_id: u32,
        time_ms: u32,
        x: f64,
        y: f64,
    },
    Drop {
        window_id: u32,
    },
    Leave {
        window_id: u32,
    },
    SourceTarget {
        mime: Option<String>,
    },
    SourceAction {
        action: u32,
    },
    SourceDropPerformed,
    SourceFinished,
    SourceCancelled,
}

enum WaylandDndCommand {
    StartDrag {
        origin_window_id: u32,
        icon_window_id: Option<u32>,
        mimes: Vec<String>,
        actions: u32,
        generation: u64,
    },
    CancelDrag,
    AcceptOffer {
        serial: u32,
        mime: Option<String>,
    },
    SetOfferActions {
        dnd_actions: u32,
        preferred_action: u32,
    },
    ReceiveOfferStream {
        mime: String,
        reply: std::sync::mpsc::SyncSender<ToolkitResult<AsyncPipeStream>>,
    },
    FinishOffer {
        success: bool,
    },
}

#[derive(Default)]
struct WaylandDndShared {
    commands: VecDeque<WaylandDndCommand>,
    events: VecDeque<WaylandDndEvent>,
    event_callback: Option<Arc<dyn Fn(WaylandDndEvent) + Send + Sync>>,
    listeners: Vec<(u64, Arc<dyn Fn(WaylandDndEvent) + Send + Sync>)>,
    next_listener_id: u64,
    drag_generation: u64,
    source_stream_open: Option<WaylandStreamOpen>,
    source_send_handler: Option<WaylandSendHandler>,
}

#[derive(Clone, Default)]
pub(crate) struct WaylandDndBridge {
    inner: Arc<Mutex<WaylandDndShared>>,
}

impl WaylandDndBridge {
    pub(crate) fn start_drag(
        &self,
        origin_window_id: u32,
        icon_window_id: Option<u32>,
        mimes: Vec<String>,
        actions: u32,
        stream_open: Option<WaylandStreamOpen>,
        send_handler: Option<WaylandSendHandler>,
    ) -> u64 {
        let Ok(mut s) = self.inner.lock() else { return 0 };
        s.drag_generation = s.drag_generation.saturating_add(1).max(1);
        let generation = s.drag_generation;
        s.source_stream_open = stream_open;
        s.source_send_handler = send_handler;
        s.commands.push_back(WaylandDndCommand::StartDrag {
            origin_window_id,
            icon_window_id,
            mimes,
            actions,
            generation,
        });
        generation
    }

    pub(crate) fn cancel_active_drag(&self) {
        if let Ok(mut s) = self.inner.lock() {
            s.drag_generation = s.drag_generation.saturating_add(1);
            s.source_stream_open = None;
            s.source_send_handler = None;
            s.commands.push_back(WaylandDndCommand::CancelDrag);
        }
    }

    pub(crate) fn accept_offer(&self, serial: u32, mime: Option<String>) {
        if let Ok(mut s) = self.inner.lock() {
            s.commands
                .push_back(WaylandDndCommand::AcceptOffer { serial, mime });
        }
    }

    pub(crate) fn set_offer_actions(&self, dnd_actions: u32, preferred_action: u32) {
        if let Ok(mut s) = self.inner.lock() {
            s.commands.push_back(WaylandDndCommand::SetOfferActions {
                dnd_actions,
                preferred_action,
            });
        }
    }

    pub(crate) fn receive_offer_stream(
        &self,
        mime: String,
    ) -> std::sync::mpsc::Receiver<ToolkitResult<AsyncPipeStream>> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if let Ok(mut s) = self.inner.lock() {
            s.commands
                .push_back(WaylandDndCommand::ReceiveOfferStream { mime, reply: tx });
        }
        rx
    }

    pub(crate) fn finish_offer(&self, success: bool) {
        if let Ok(mut s) = self.inner.lock() {
            s.commands
                .push_back(WaylandDndCommand::FinishOffer { success });
        }
    }

    pub(crate) fn poll_events(&self) -> Vec<WaylandDndEvent> {
        let Ok(mut s) = self.inner.lock() else { return Vec::new() };
        s.events.drain(..).collect()
    }

    pub(crate) fn set_event_callback(
        &self,
        callback: Option<Arc<dyn Fn(WaylandDndEvent) + Send + Sync>>,
    ) {
        if let Ok(mut s) = self.inner.lock() {
            s.event_callback = callback;
        }
    }

    pub(crate) fn add_event_listener(
        &self,
        callback: Arc<dyn Fn(WaylandDndEvent) + Send + Sync>,
    ) -> u64 {
        let Ok(mut s) = self.inner.lock() else { return 0 };
        s.next_listener_id = s.next_listener_id.saturating_add(1).max(1);
        let id = s.next_listener_id;
        s.listeners.push((id, callback));
        id
    }

    pub(crate) fn remove_event_listener(&self, id: u64) -> bool {
        let Ok(mut s) = self.inner.lock() else { return false };
        let before = s.listeners.len();
        s.listeners.retain(|(existing, _)| *existing != id);
        s.listeners.len() != before
    }

    #[cfg(test)]
    pub(crate) fn emit_event(&self, event: WaylandDndEvent) {
        self.emit(event);
    }

    fn emit(&self, event: WaylandDndEvent) {
        let (cb, listeners) = if let Ok(mut s) = self.inner.lock() {
            if s.events.len() >= 1024 {
                s.events.pop_front();
            }
            s.events.push_back(event.clone());
            let listeners: Vec<_> = s.listeners.iter().map(|(_, f)| Arc::clone(f)).collect();
            (s.event_callback.clone(), listeners)
        } else {
            (None, Vec::new())
        };
        if let Some(cb) = cb {
            cb(event.clone());
        }
        for listener in listeners {
            listener(event.clone());
        }
    }
}

pub fn probe_wayland_display(name: Option<&str>) -> bool {
    let Ok(wl) = WaylandClientLib::load() else { return false };
    let Ok(cname) = name.map(CString::new).transpose() else { return false };
    let ptr = unsafe { (wl.display_connect)(cname.as_ref().map_or(ptr::null(), |s| s.as_ptr())) };
    if ptr.is_null() { return false; }
    unsafe { (wl.display_disconnect)(ptr) };
    true
}

struct WlOutputInfo {
    global_name: u32,
    proxy: *mut WlProxy,
    logical_proxy: *mut WlProxy,
    x: i32, y: i32, width: i32, height: i32,
    width_mm: i32, height_mm: i32, refresh_mhz: i32, scale: i32,
    logical: [i32; 4],
    subpixel: u8,
    make: Option<String>, model: Option<String>, name: Option<String>,
}

struct WlSurfaceRole {
    wl_surface: *mut WlProxy,
    xdg_surface: *mut WlProxy,
    xdg_toplevel: *mut WlProxy,
    xdg_popup: *mut WlProxy,
    decoration: *mut WlProxy,
    layer_surface: *mut WlProxy,
    exclusive: i32,
    layer_output: *mut WlProxy,
    grabbed: bool,
    layer_parent: Option<u32>,
    popup_parent: Option<u32>,
    configured: bool,
    unmapping: bool,
    pending_w: i32, pending_h: i32,
    activated: bool, maximized: bool, fullscreen: bool,
    shm: ShmSurface,
    shadow: Option<shadow::Shadow>,
    scale: i32,
    title: CString, app_id: CString,
    min_size: (i32, i32), max_size: (i32, i32),
}

impl WlSurfaceRole {
    fn new(wl_surface: *mut WlProxy, scale: i32) -> Self {
        Self {
            wl_surface, xdg_surface: ptr::null_mut(), xdg_toplevel: ptr::null_mut(),
            xdg_popup: ptr::null_mut(), decoration: ptr::null_mut(), layer_surface: ptr::null_mut(),
            exclusive: 0, layer_output: ptr::null_mut(), grabbed: false, layer_parent: None, popup_parent: None,
            configured: false, unmapping: false, pending_w: 0, pending_h: 0,
            activated: false, maximized: false, fullscreen: false, shm: ShmSurface::default(),
            shadow: None, scale, title: CString::default(), app_id: CString::default(),
            min_size: (0, 0), max_size: (0, 0),
        }
    }
    fn publish_title(&self, wl: &WaylandClientLib) {
        if !self.xdg_toplevel.is_null() {
            unsafe { wl.call(self.xdg_toplevel, 2, &mut [WlArgument::str_ptr(self.title.as_ptr())]) };
        }
    }
    fn publish_app_id(&self, wl: &WaylandClientLib) {
        if !self.xdg_toplevel.is_null() {
            unsafe { wl.call(self.xdg_toplevel, 3, &mut [WlArgument::str_ptr(self.app_id.as_ptr())]) };
        }
    }
}

struct WindowEntry {
    transient_for: Option<u32>,
    _id: u32,
    parent: u32,
    geometry: X11WindowGeometry,
    events: X11EventMask,
    input_only: bool, pass_through: bool, override_redirect: bool,
    menu: bool, alpha: bool, mapped: bool,
    cursor: Option<u32>,
    children: Vec<u32>,
    role: Option<WlSurfaceRole>,
}

impl WindowEntry {
    fn new(id: u32, parent: u32, geometry: X11WindowGeometry, events: X11EventMask,
           input_only: bool, override_redirect: bool, alpha: bool, mapped: bool) -> Self {
        Self {
            transient_for: None, _id: id, parent, geometry, events, input_only,
            pass_through: false, override_redirect, menu: false, alpha, mapped,
            cursor: None, children: Vec::new(), role: None,
        }
    }
}

enum CursorKind {
    Named(String),
    Custom { width: u32, height: u32, hot_x: i32, hot_y: i32, pixels: Vec<RgbaPixel>, slot: Option<ShmSlot> },
}

struct ActiveOffer {
    proxy: *mut WlProxy,
    mimes: Vec<String>,
    source_actions: u32,
    dnd_action: u32,
}

#[derive(Default)]
struct KeyRepeat {
    rate: u32,
    delay_ms: u32,
    held: Option<(X11InputEvent, std::time::Instant, std::time::Instant)>,
}

impl KeyRepeat {
    fn configure(&mut self, rate: i32, delay: i32) {
        self.held = None;
        self.rate = rate.max(0) as u32;
        self.delay_ms = delay.max(0) as u32;
    }
    fn key(&mut self, event: X11InputEvent, repeatable: bool, sym: u32, now: std::time::Instant) {
        if event.kind == X11InputKind::KeyPress {
            let mods = u32::from(event.state);
            let history = match char::from_u32(sym) {
                Some('z' | 'Z') => true,
                Some('y' | 'Y') => mods & ACCEL_SHIFT == 0,
                _ => false,
            };
            let editing = matches!(event.detail, 22 | 110..=117 | 119)
                || (history && mods & (ACCEL_MOD3 | ACCEL_MOD5) == 0);
            let shortcut = mods & ACCEL_MOD4 != 0
                || (mods & ACCEL_ALT != 0 && crate::accelerator::alt_word_direction(sym, mods).is_none())
                || (mods & ACCEL_CONTROL != 0 && !editing);
            self.held = (self.rate != 0 && repeatable && !shortcut)
                .then(|| (event, now, now + std::time::Duration::from_millis(self.delay_ms.into())));
        } else if self.held.is_some_and(|(key, ..)| key.detail == event.detail) {
            self.held = None;
        }
    }
    fn due(&mut self, now: std::time::Instant, focus: Option<u32>, mods: u16) -> Option<X11InputEvent> {
        let (mut key, start, next) = self.held?;
        let changed = u32::from(key.state ^ mods);
        if focus != Some(key.window)
            || changed & (ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD4) != 0
            || (u32::from(key.state) & ACCEL_CONTROL != 0 && changed & ACCEL_SHIFT != 0)
        {
            self.held = None;
            return None;
        }
        if now < next { return None; }
        let period = std::time::Duration::from_secs_f64(1.0 / f64::from(self.rate));
        let deadline = next + period;
        self.held = Some((key, start, if deadline > now { deadline } else { now + period }));
        key.time_ms = key.time_ms.wrapping_add(now.duration_since(start).as_millis() as u32);
        key.state = mods;
        Some(key)
    }
}

struct WaylandState {
    wl: WaylandClientLib,
    cursor_lib: Option<WaylandCursorLib>,
    xkb_lib: Option<XkbLib>,
    xkb_ctx: *mut c_void, xkb_keymap: *mut c_void, xkb_state: *mut c_void,
    xkb_mod_indices: [Option<u32>; 8],
    display: *mut WlDisplay, registry: *mut WlProxy, compositor: *mut WlProxy,
    subcompositor: *mut WlProxy, shm: *mut WlProxy, seat: *mut WlProxy,
    pointer: *mut WlProxy, keyboard: *mut WlProxy, xdg_wm_base: *mut WlProxy,
    decoration_mgr: *mut WlProxy, layer_shell: *mut WlProxy,
    data_device_mgr: *mut WlProxy, data_device: *mut WlProxy, active_data_source: *mut WlProxy,
    active_drag_source: *mut WlProxy, active_drag_generation: u64, active_selection_generation: u64,
    cursor_surface: *mut WlProxy, cursor_theme: *mut WlCursorTheme, cursor_theme_scale: i32,
    owner: OwnerId,
    next_window_id: u32, next_gc_id: u32, next_cursor_id: u32, next_seq: u64,
    closed: bool,
    outputs: Vec<WlOutputInfo>,
    windows: HashMap<u32, WindowEntry>,
    surface_to_win: HashMap<usize, u32>,
    xdg_surface_to_win: HashMap<usize, u32>,
    xdg_toplevel_to_win: HashMap<usize, u32>,
    xdg_popup_to_win: HashMap<usize, u32>,
    layer_surface_to_win: HashMap<usize, u32>,
    cursors: HashMap<u32, CursorKind>,
    cursor_policy: X11CursorPolicy,
    gcs: HashMap<u32, u32>,
    atoms_by_name: HashMap<Vec<u8>, u32>,
    atoms_by_id: HashMap<u32, Vec<u8>>,
    next_atom_id: u32,
    pointer_surface_win: Option<u32>, pointer_hover_win: Option<u32>,
    pointer_x: f64, pointer_y: f64, pointer_enter_serial: u32,
    pointer_presses: HashMap<u8, (u32, u32, u32)>,
    last_input_serial: u32, last_time_ms: u32,
    pointer_drag_target: Option<u32>,
    pointer_buttons_mask: u16, keyboard_mods_mask: u16,
    key_repeat: KeyRepeat,
    keyboard_focus_win: Option<u32>, keyboard_grab_win: Option<u32>,
    pointer_grab_win: Option<u32>, last_press_win: Option<u32>,
    active_cursor_id: Option<u32>,
    axis_accum_v: f64, axis_accum_h: f64, axis_notches: [i32; 2],
    offers: HashMap<usize, ActiveOffer>,
    selection_offer: Option<usize>,
    dnd_offer: Option<usize>,
    dnd_surface_win: Option<u32>,
    dnd_enter_serial: u32,
    dnd_dropped: bool,
    pipe_scheduler: PriorityPipeScheduler,
    pending_events: VecDeque<X11Event>,
    surfaces: WaylandSurfaceRegistry,
    clipboard: WaylandClipboardBridge,
    dnd: WaylandDndBridge,
    output_watch: Option<X11OutputWatch>,
    announced_outputs: Vec<([i32; 4], i32)>,
    xdg_output_mgr: *mut WlProxy,
}

impl WaylandState {
    fn next_request(&mut self, opcode: u8) -> X11Request {
        self.next_seq = self.next_seq.saturating_add(1);
        X11Request { sequence: self.next_seq, opcode }
    }
    fn surface_scale(&self, win_id: u32) -> i32 {
        self.windows.get(&win_id).and_then(|w| w.role.as_ref()).map_or(1, |r| r.scale.max(1))
    }
    fn pointer_pixels_on(&self, surface_win: u32, sx: f64, sy: f64) -> (i32, i32) {
        let s = f64::from(self.surface_scale(surface_win));
        ((sx * s).round() as i32, (sy * s).round() as i32)
    }
    fn pointer_pixels(&self) -> (i32, i32) {
        let s = f64::from(self.pointer_surface_win.map_or(1, |id| self.surface_scale(id)));
        ((self.pointer_x * s).round() as i32, (self.pointer_y * s).round() as i32)
    }
    fn current_modifiers(&self) -> u16 { self.keyboard_mods_mask | self.pointer_buttons_mask }
    fn insert_custom_cursor(&mut self, image: &X11CursorImage) -> u32 {
        let id = self.next_cursor_id;
        self.next_cursor_id += 1;
        let ([w, h], [hx, hy]) = (image.dimensions(), image.hotspot());
        self.cursors.insert(id, CursorKind::Custom {
            width: u32::from(w), height: u32::from(h), hot_x: i32::from(hx), hot_y: i32::from(hy),
            pixels: image.pixels().to_vec(), slot: None,
        });
        id
    }
    fn push_input(&mut self, kind: X11InputKind, detail: u8, time_ms: u32, window: u32,
                  (rx, ry): (i16, i16), (x, y): (i16, i16), state: u16) {
        self.push_event(X11EventKind::Input(X11InputEvent {
            kind, detail, time_ms, root: ROOT_WINDOW_ID, window, child: 0,
            root_x: rx, root_y: ry, x, y, state, same_screen: true,
        }));
    }
    fn geometry_obs(&mut self, window: X11PeerWindow, id: u32) -> X11GeometryObservation {
        let (geometry, depth) = self.windows.get(&id)
            .map(|w| (w.geometry, if w.alpha { 32 } else { 24 }))
            .unwrap_or((X11WindowGeometry { x: 0, y: 0, width: 1, height: 1 }, 24));
        X11GeometryObservation {
            window, request: self.next_request(14),
            root: X11PeerWindow::from_parts(self.owner, ROOT_WINDOW_ID), depth, geometry, border_width: 0,
        }
    }
    fn tree_obs(&mut self, window: X11PeerWindow, id: u32) -> X11TreeObservation {
        let owner = self.owner;
        let (parent, children) = self.windows.get(&id).map(|w| (
            (w.parent != 0).then(|| X11PeerWindow::from_parts(owner, w.parent)),
            w.children.iter().map(|&c| X11PeerWindow::from_parts(owner, c)).collect(),
        )).unwrap_or((None, Vec::new()));
        X11TreeObservation {
            window, request: self.next_request(15),
            root: X11PeerWindow::from_parts(owner, ROOT_WINDOW_ID), parent, children,
        }
    }
    fn attributes_obs(&mut self, window: X11PeerWindow, id: u32) -> X11WindowAttributes {
        let request = self.next_request(3);
        let e = self.windows.get(&id);
        let mask = e.map_or(0, |e| e.events.bits());
        X11WindowAttributes {
            window, request,
            visual_id: if e.is_some_and(|e| e.alpha) { VISUAL_ARGB32_ID } else { VISUAL_RGB24_ID },
            input_only: e.is_some_and(|e| e.input_only), bit_gravity: 0, window_gravity: 1,
            backing_store: 0, backing_planes: 0, backing_pixel: 0, save_under: false, map_is_installed: true,
            map_state: if e.is_some_and(|e| e.mapped) { X11WindowMapState::Viewable } else { X11WindowMapState::Unmapped },
            override_redirect: e.is_some_and(|e| e.override_redirect), colormap: 1,
            all_event_masks: mask, your_event_mask: mask, do_not_propagate_mask: 0,
        }
    }
    fn pointer_obs(&mut self, window: X11PeerWindow, child: Option<u32>,
                   (rx, ry): (i16, i16), (x, y): (i16, i16)) -> X11PointerObservation {
        let owner = self.owner;
        X11PointerObservation {
            window, request: self.next_request(38),
            root: X11PeerWindow::from_parts(owner, ROOT_WINDOW_ID),
            child: child.map(|id| X11PeerWindow::from_parts(owner, id)),
            same_screen: true, root_x: rx, root_y: ry, x, y, modifiers: self.current_modifiers(),
        }
    }
    fn poll_events<T>(&mut self, maximum: usize, map: impl Fn(X11Event) -> T) -> Result<X11MessagePollReport<T>, X11Error> {
        if maximum == 0 || maximum > MAX_X11_WORKER_POLL_MESSAGES {
            return Err(err_limit("worker message poll count"));
        }
        let (mut messages, mut polls) = (Vec::with_capacity(maximum), 0);
        for _ in 0..maximum {
            polls += 1;
            if let Some(ev) = self.pending_events.pop_front() { messages.push(map(ev)); } else { break; }
        }
        let stop = if messages.len() == maximum { X11MessagePollStop::MessageLimit } else { X11MessagePollStop::NoCompleteMessage };
        Ok(X11MessagePollReport { maximum, polls, messages, stop, failure: None })
    }

    fn push_event(&mut self, kind: X11EventKind) {
        let root = |state: &Self, window: u32| {
            let surface = state.surface_ancestor_and_offset(window).map_or(window, |a| a.0);
            state.root_origin(surface)
        };
        let kind = match kind {
            X11EventKind::Input(mut e) => {
                let (x, y) = root(self, e.window);
                e.root_x = (i32::from(e.root_x) + x) as i16;
                e.root_y = (i32::from(e.root_y) + y) as i16;
                X11EventKind::Input(e)
            }
            X11EventKind::Crossing(mut e) => {
                let (x, y) = root(self, e.window);
                e.root_x = (i32::from(e.root_x) + x) as i16;
                e.root_y = (i32::from(e.root_y) + y) as i16;
                X11EventKind::Crossing(e)
            }
            kind => kind,
        };
        let seq = (self.next_seq & 0xffff) as u16;
        self.pending_events.push_back(X11Event { sequence: Some(seq), synthetic: false, kind });
    }

    fn screen_dimensions(&self) -> (u16, u16, u16, u16) {
        let Some(out) = self.outputs.first() else { return (1920, 1080, 508, 286) };
        let far = |side: usize| self.outputs.iter().map(|o| { let b = self.output_bounds(o); b[side] + b[side + 2] }).max().unwrap_or(0);
        (far(0).clamp(640, i32::from(u16::MAX)) as u16, far(1).clamp(480, i32::from(u16::MAX)) as u16,
         out.width_mm.clamp(100, i32::from(u16::MAX)) as u16, out.height_mm.clamp(100, i32::from(u16::MAX)) as u16)
    }

    fn watch_logical_output(&mut self, output: *mut WlProxy) {
        if self.xdg_output_mgr.is_null() { return; }
        let state: *mut Self = self;
        let logical = unsafe {
            wl_create_disp(&self.wl, self.xdg_output_mgr, 1, &ZXDG_OUTPUT_V1_INTERFACE,
                &mut [WlArgument::new_id(), WlArgument::obj(output.cast())], xdg_output_dispatcher, state.cast())
        };
        if let Some(out) = self.outputs.iter_mut().find(|o| o.proxy == output) { out.logical_proxy = logical; }
    }

    fn outputs_changed(&mut self) {
        let scale = self.common_scale();
        let now: Vec<_> = self.outputs.iter().map(|out| (self.output_bounds(out), scale)).collect();
        if std::mem::replace(&mut self.announced_outputs, now.clone()) == now { return; }
        let (width, height, ..) = self.screen_dimensions();
        if let Some(root) = self.windows.get_mut(&ROOT_WINDOW_ID) {
            (root.geometry.width, root.geometry.height) = (width, height);
        }
        if let Some(watch) = self.output_watch { self.push_event(watch.screen_change()); }
        for id in self.windows.keys().copied().collect::<Vec<_>>() { self.rescale_surface(id, scale); }
    }

    fn rescale_surface(&mut self, win_id: u32, scale: i32) {
        let Some(entry) = self.windows.get_mut(&win_id) else { return };
        let Some(role) = entry.role.as_mut().filter(|r| r.scale != scale) else { return };
        let previous = std::mem::replace(&mut role.scale, scale).max(1);
        let configured = role.configured;
        if configured {
            let edge = |e: u16| (i32::from(e) / previous * scale).clamp(1, i32::from(u16::MAX)) as u16;
            entry.geometry.width = edge(entry.geometry.width);
            entry.geometry.height = edge(entry.geometry.height);
        }
        self.apply_surface_scale_and_geometry(win_id, configured);
        self.sync_shadow(win_id);
        if self.pointer_surface_win == Some(win_id) {
            let cursor = self.active_cursor_id.take();
            self.apply_wayland_cursor(cursor);
        }
        if configured { self.announce_geometry(win_id, true); }
    }

    fn announce_geometry(&mut self, win_id: u32, expose: bool) {
        let Some(entry) = self.windows.get(&win_id) else { return };
        let (geometry, override_redirect) = (entry.geometry, entry.override_redirect);
        self.push_event(X11EventKind::Configure {
            event_window: win_id, window: win_id, above_sibling: 0, geometry, border_width: 0, override_redirect,
        });
        if expose {
            self.push_event(X11EventKind::Expose {
                window: win_id, x: 0, y: 0, width: geometry.width, height: geometry.height, remaining: 0,
            });
        }
    }

    fn common_scale(&self) -> i32 { self.outputs.iter().map(|o| o.scale.max(1)).max().unwrap_or(1) }

    fn output_bounds(&self, out: &WlOutputInfo) -> [i32; 4] {
        match out.logical {
            [_, _, 0, _] | [_, _, _, 0] => [out.x, out.y, out.width.max(1), out.height.max(1)],
            logical => logical.map(|edge| edge.saturating_mul(self.common_scale())),
        }
    }

    fn intern_atom_bytes(&mut self, bytes: &[u8]) -> u32 {
        if let Some(&id) = self.atoms_by_name.get(bytes) { return id; }
        let id = self.next_atom_id;
        self.next_atom_id = self.next_atom_id.saturating_add(1);
        self.atoms_by_name.insert(bytes.to_vec(), id);
        self.atoms_by_id.insert(id, bytes.to_vec());
        id
    }

    fn seed_predefined_atoms(&mut self) {
        for &(id, name) in &[
            (1, &b"PRIMARY"[..]), (2, b"SECONDARY"), (4, b"ATOM"), (6, b"CARDINAL"), (31, b"STRING"),
            (33, b"WINDOW"), (39, b"WM_NAME"), (67, b"WM_CLASS"), (40, b"WM_NORMAL_HINTS"),
        ] {
            self.atoms_by_name.insert(name.to_vec(), id);
            self.atoms_by_id.insert(id, name.to_vec());
        }
        for name in [
            &b"UTF8_STRING"[..], b"WM_PROTOCOLS", b"WM_DELETE_WINDOW", b"WM_TAKE_FOCUS", b"_NET_WM_NAME",
            b"_NET_WM_STATE", b"_NET_WM_STATE_FOCUSED", b"_NET_WM_STATE_MAXIMIZED_HORZ",
            b"_NET_WM_STATE_MAXIMIZED_VERT", b"_NET_WM_STATE_FULLSCREEN", b"_NET_WM_WINDOW_TYPE",
            b"_NET_WM_WINDOW_TYPE_NORMAL", b"_NET_WM_WINDOW_TYPE_DIALOG", b"_NET_WM_WINDOW_TYPE_POPUP_MENU",
            b"_NET_WM_WINDOW_TYPE_TOOLTIP", b"_NET_SUPPORTED", b"CLIPBOARD", b"TARGETS",
        ] {
            self.intern_atom_bytes(name);
        }
    }

    fn root_origin(&self, surface: u32) -> (i32, i32) {
        self.windows.get(&surface)
            .filter(|e| e.role.as_ref().is_some_and(|r| {
                !r.layer_surface.is_null() || !r.xdg_popup.is_null() || r.layer_parent.is_some()
            }))
            .map_or((0, 0), |e| (i32::from(e.geometry.x), i32::from(e.geometry.y)))
    }

    fn surface_ancestor_and_offset(&self, mut win_id: u32) -> Option<(u32, i32, i32)> {
        let (mut ox, mut oy) = (0i32, 0i32);
        for _ in 0..64 {
            let entry = self.windows.get(&win_id)?;
            if entry.role.is_some() { return Some((win_id, ox, oy)); }
            ox += i32::from(entry.geometry.x);
            oy += i32::from(entry.geometry.y);
            if entry.parent == ROOT_WINDOW_ID || entry.parent == 0 { return None; }
            win_id = entry.parent;
        }
        None
    }

    fn surface_ancestor_clip_rect(&self, win_id: u32) -> Option<(u32, i32, i32, i32, i32, i32, i32)> {
        let (mut chain, mut cur, mut anc_id) = (Vec::new(), win_id, None);
        for _ in 0..64 {
            let entry = self.windows.get(&cur)?;
            if !entry.mapped { return Some((cur, 0, 0, 0, 0, 0, 0)); }
            chain.push((cur, entry.geometry));
            if entry.role.is_some() { anc_id = Some(cur); break; }
            if entry.parent == ROOT_WINDOW_ID || entry.parent == 0 { return None; }
            cur = entry.parent;
        }
        let (anc_id, (_, anc_geom)) = (anc_id?, *chain.last()?);
        let (mut ox, mut oy, mut cx0, mut cy0) = (0i32, 0i32, 0i32, 0i32);
        let (mut cx1, mut cy1) = (i32::from(anc_geom.width), i32::from(anc_geom.height));
        for &(_, g) in chain.iter().rev().skip(1) {
            ox += i32::from(g.x); oy += i32::from(g.y);
            cx0 = cx0.max(ox); cy0 = cy0.max(oy);
            cx1 = cx1.min(ox + i32::from(g.width)); cy1 = cy1.min(oy + i32::from(g.height));
        }
        Some((anc_id, ox, oy, cx0, cy0, cx1, cy1))
    }

    fn pointer_target(&self, surface: u32, x: i32, y: i32) -> (u32, i32, i32) {
        if let Some(id) = self.pointer_drag_target
            && let Some((ancestor, dx, dy)) = self.surface_ancestor_and_offset(id)
            && ancestor == surface
        {
            return (id, x - dx, y - dy);
        }
        self.hit_test(surface, x, y)
    }

    fn hit_test(&self, surface_win: u32, px: i32, py: i32) -> (u32, i32, i32) {
        self.child_at(surface_win, px, py).unwrap_or((surface_win, px, py))
    }

    fn child_at(&self, parent: u32, x: i32, y: i32) -> Option<(u32, i32, i32)> {
        self.windows.get(&parent)?.children.iter().rev().find_map(|&id| {
            let child = self.windows.get(&id).filter(|c| c.mapped)?;
            let (x, y) = (x - i32::from(child.geometry.x), y - i32::from(child.geometry.y));
            if x < 0 || y < 0 || x >= i32::from(child.geometry.width) || y >= i32::from(child.geometry.height) {
                return None;
            }
            self.child_at(id, x, y).or((!child.pass_through).then_some((id, x, y)))
        })
    }

    fn effective_cursor_for(&self, mut win_id: u32) -> Option<u32> {
        for _ in 0..64 {
            let entry = self.windows.get(&win_id)?;
            if entry.cursor.is_some() { return entry.cursor; }
            if entry.parent == ROOT_WINDOW_ID || entry.parent == 0 { return None; }
            win_id = entry.parent;
        }
        None
    }

    fn apply_wayland_cursor(&mut self, cursor_id: Option<u32>) {
        if self.pointer.is_null() || self.compositor.is_null() || self.shm.is_null() { return; }
        if self.active_cursor_id == cursor_id && cursor_id.is_some() { return; }
        self.active_cursor_id = cursor_id;
        if self.cursor_surface.is_null() {
            self.cursor_surface = unsafe { self.wl.create(self.compositor, 0, self.wl.wl_surface_interface, &mut [WlArgument::new_id()]) };
            if self.cursor_surface.is_null() { return; }
        }
        let base_scale = self.pointer_surface_win.and_then(|id| self.windows.get(&id))
            .and_then(|w| w.role.as_ref()).map_or_else(|| self.common_scale(), |r| r.scale.max(1));
        let scale = if unsafe { (self.wl.proxy_get_version)(self.cursor_surface) } >= 3 { base_scale } else { 1 };
        if let Some(CursorKind::Custom { width, height, hot_x, hot_y, pixels, slot }) =
            cursor_id.and_then(|id| self.cursors.get_mut(&id))
        {
            let (w, h) = (width.next_multiple_of(scale as u32), height.next_multiple_of(scale as u32));
            if slot.as_ref().is_some_and(|s| (s.width, s.height) != (w, h))
                && let Some(mut old) = slot.take()
            {
                old.destroy(&self.wl);
            }
            if slot.is_none() {
                let Ok(mut image) = ShmSlot::create(&self.wl, self.shm, w, h, true) else { return };
                if (w, h) == (*width, *height) {
                    image.write_rgba(pixels, true);
                } else {
                    let mut padded = vec![RgbaPixel::TRANSPARENT; (w * h) as usize];
                    for (row, dest) in pixels.chunks(*width as usize).zip(padded.chunks_mut(w as usize)) {
                        dest[..row.len()].copy_from_slice(row);
                    }
                    image.write_rgba(&padded, true);
                }
                *slot = Some(image);
            }
            if let Some(image) = slot {
                let (buf, hot) = (image.buffer, [*hot_x, *hot_y]);
                self.present_cursor(buf, scale, hot);
            }
            return;
        }
        let cursor_name = cursor_id.and_then(|cid| self.cursors.get(&cid))
            .and_then(|k| match k { CursorKind::Named(n) => Some(n.clone()), _ => None })
            .unwrap_or_else(|| "left_ptr".to_owned());
        let Some(clib) = self.cursor_lib.as_ref() else { return };
        if self.cursor_theme.is_null() || self.cursor_theme_scale != scale {
            if !self.cursor_theme.is_null() { unsafe { (clib.theme_destroy)(self.cursor_theme) }; }
            let (logical, _) = crate::gdk_desktop::wayland_cursor_size(std::env::var_os("XCURSOR_SIZE").as_deref());
            self.cursor_theme = unsafe { (clib.theme_load)(ptr::null(), logical * scale, self.shm) };
            self.cursor_theme_scale = scale;
        }
        if self.cursor_theme.is_null() { return; }
        let candidates: &[&str] = match cursor_name.as_str() {
            "col-resize" | "ew-resize" | "sb_h_double_arrow" => &["col-resize", "ew-resize", "sb_h_double_arrow", "left_ptr"],
            "row-resize" | "ns-resize" | "sb_v_double_arrow" => &["row-resize", "ns-resize", "sb_v_double_arrow", "left_ptr"],
            "text" | "xterm" => &["text", "xterm", "left_ptr"],
            "pointer" | "hand2" => &["pointer", "hand2", "left_ptr"],
            other => &[other, "left_ptr"],
        };
        for &cand in candidates {
            let Ok(cname) = CString::new(cand) else { continue };
            let cursor = unsafe { (clib.theme_get_cursor)(self.cursor_theme, cname.as_ptr()) };
            if cursor.is_null() { continue; }
            unsafe {
                if (*cursor).image_count == 0 || (*cursor).images.is_null() { continue; }
                let img = *(*cursor).images;
                if img.is_null() { continue; }
                let buf = (clib.image_get_buffer)(img);
                if buf.is_null() { continue; }
                let divisible = (*img).width % scale as u32 == 0 && (*img).height % scale as u32 == 0;
                self.present_cursor(buf.cast(), if divisible { scale } else { 1 }, [(*img).hotspot_x as i32, (*img).hotspot_y as i32]);
                return;
            }
        }
    }

    fn present_cursor(&self, buffer: *mut WlProxy, scale: i32, [x, y]: [i32; 2]) {
        unsafe {
            if (self.wl.proxy_get_version)(self.cursor_surface) >= 3 {
                self.wl.call(self.cursor_surface, 8, &mut [WlArgument::int(scale)]);
            }
            self.wl.call(self.cursor_surface, 1, &mut [WlArgument::obj(buffer.cast()), WlArgument::int(0), WlArgument::int(0)]);
            self.wl.call(self.cursor_surface, 2, &mut [WlArgument::int(0), WlArgument::int(0), WlArgument::int(i32::MAX), WlArgument::int(i32::MAX)]);
            self.wl.call(self.cursor_surface, 6, &mut []);
            self.wl.call(self.pointer, 0, &mut [
                WlArgument::uint(self.pointer_enter_serial), WlArgument::obj(self.cursor_surface.cast()),
                WlArgument::int(x / scale), WlArgument::int(y / scale),
            ]);
        }
    }

    fn move_pointer(&mut self, to: Option<u32>, (px, py): (i32, i32)) {
        let (ancestor, virt, inferior, nonlinear, nonlinear_virt) = (0u8, 1u8, 2u8, 3u8, 4u8);
        let from = std::mem::replace(&mut self.pointer_hover_win, to);
        let [left, entered] = [from, to].map(|w| self.nested_in(w));
        let shared = |w: &u32| left.contains(w) && entered.contains(w);
        let [end, middle] = if left.first().is_some_and(shared) || entered.first().is_some_and(shared) {
            [ancestor, virt]
        } else {
            [nonlinear, nonlinear_virt]
        };
        let detail = |i: usize, w: &u32| match i { 0 if shared(w) => inferior, 0 => end, _ => middle };
        let crossed = |path: &[u32]| -> Vec<(u32, u8)> {
            path.iter().enumerate().filter(|(i, w)| *i == 0 || !shared(w)).map(|(i, w)| (*w, detail(i, w))).collect()
        };
        let steps: Vec<_> = crossed(&left).into_iter().map(|s| (false, s))
            .chain(crossed(&entered).into_iter().rev().map(|s| (true, s))).collect();
        for (entered, (window, detail)) in steps {
            let (surface, ox, oy) = self.surface_ancestor_and_offset(window).unwrap_or((window, 0, 0));
            self.push_event(X11EventKind::Crossing(X11CrossingEvent {
                entered, detail, time_ms: self.last_time_ms, root: ROOT_WINDOW_ID, window, child: 0,
                root_x: px as i16, root_y: py as i16, x: (px - ox) as i16, y: (py - oy) as i16,
                state: self.current_modifiers(), mode: 0, focus: self.keyboard_focus_win == Some(surface), same_screen: true,
            }));
        }
    }

    fn nested_in(&self, mut next: Option<u32>) -> Vec<u32> {
        let mut path = Vec::new();
        while let Some((id, entry)) = next.and_then(|id| Some((id, self.windows.get(&id)?))) {
            path.push(id);
            next = (entry.role.is_none() && entry.parent != ROOT_WINDOW_ID && path.len() < 64).then_some(entry.parent);
        }
        path
    }

    fn pointer_left(&mut self) {
        let pos = self.pointer_pixels();
        self.move_pointer(None, pos);
        self.pointer_surface_win = None;
        self.pointer_presses.clear();
        self.pointer_drag_target = None;
        self.pointer_buttons_mask = 0;
    }

    fn update_pointer_hover(&mut self, surface_win: u32, sx: f64, sy: f64) {
        let (px, py) = self.pointer_pixels_on(surface_win, sx, sy);
        let (target_win, ..) = self.hit_test(surface_win, px, py);
        if self.pointer_hover_win != Some(target_win) {
            self.move_pointer(Some(target_win), (px, py));
            let cursor = self.effective_cursor_for(target_win);
            self.apply_wayland_cursor(cursor);
        }
    }

    fn popup_positioner(&self, geom: X11WindowGeometry, origin: (i16, i16)) -> *mut WlProxy {
        let scale = self.common_scale().max(1);
        let pos = unsafe { self.wl.create(self.xdg_wm_base, 1, &XDG_POSITIONER_INTERFACE, &mut [WlArgument::new_id()]) };
        if pos.is_null() { return pos; }
        let lw = (i32::from(geom.width) / scale).max(1);
        let lh = (i32::from(geom.height) / scale).max(1);
        let lx = (i32::from(geom.x) - i32::from(origin.0)) / scale;
        let ly = (i32::from(geom.y) - i32::from(origin.1)) / scale;
        let adj = XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_X | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_SLIDE_Y
            | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_X | XDG_POSITIONER_CONSTRAINT_ADJUSTMENT_FLIP_Y;
        unsafe {
            self.wl.call(pos, 1, &mut [WlArgument::int(lw), WlArgument::int(lh)]);
            self.wl.call(pos, 2, &mut [WlArgument::int(lx), WlArgument::int(ly), WlArgument::int(1), WlArgument::int(1)]);
            self.wl.call(pos, 3, &mut [WlArgument::uint(XDG_POSITIONER_ANCHOR_TOP_LEFT)]);
            self.wl.call(pos, 4, &mut [WlArgument::uint(XDG_POSITIONER_GRAVITY_BOTTOM_RIGHT)]);
            self.wl.call(pos, 5, &mut [WlArgument::uint(adj)]);
        }
        pos
    }

    fn place_popup(&self, win_id: u32) {
        let place = self.windows.get(&win_id).and_then(|e| {
            let role = e.role.as_ref()?;
            let parent = role.popup_parent.or(role.layer_parent)?;
            let (ox, oy) = self.root_origin(parent);
            let origin = (
                ox.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                oy.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
            );
            (role.configured && !role.xdg_popup.is_null()).then_some((role.xdg_popup, e.geometry, origin))
        });
        let Some((popup, geometry, origin)) = place else { return };
        if unsafe { (self.wl.proxy_get_version)(popup) } < 3 { return; }
        let pos = self.popup_positioner(geometry, origin);
        if !pos.is_null() {
            unsafe {
                self.wl.call(popup, 2, &mut [WlArgument::obj(pos.cast()), WlArgument::uint(0)]);
                self.wl.call_destroy(pos, 0);
            }
        }
    }

    fn create_surface_role(
        &mut self,
        win_id: u32,
        is_popup: bool,
        geom: X11WindowGeometry,
        self_ptr: *mut WaylandState,
    ) -> Result<(), X11Error> {
        if self.compositor.is_null() || self.xdg_wm_base.is_null() {
            return Err(err_unsupported("Wayland compositor lacks wl_compositor or xdg_wm_base"));
        }
        let scale = self.common_scale();
        let wl_surface = unsafe {
            wl_create_disp(&self.wl, self.compositor, 0, self.wl.wl_surface_interface,
                &mut [WlArgument::new_id()], wl_surface_dispatcher, self_ptr.cast())
        };
        if wl_surface.is_null() {
            return Err(err_unsupported("wl_compositor.create_surface failed"));
        }
        let xdg_surface = unsafe {
            wl_create_disp(&self.wl, self.xdg_wm_base, 2, &XDG_SURFACE_INTERFACE,
                &mut [WlArgument::new_id(), WlArgument::obj(wl_surface.cast())], xdg_surface_dispatcher, self_ptr.cast())
        };
        if xdg_surface.is_null() {
            unsafe { self.wl.call_destroy(wl_surface, 0) };
            return Err(err_unsupported("xdg_wm_base.get_xdg_surface failed"));
        }
        let (mut xdg_toplevel, mut xdg_popup, mut decoration, mut popup_panel, mut popup_parent) =
            (ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), None, None);
        if is_popup {
            let resolve_surface = |pid: u32| self.surface_ancestor_and_offset(pid).map_or(pid, |a| a.0);
            let layer_of = |pid: u32| {
                let sid = resolve_surface(pid);
                let w = self.windows.get(&sid)?;
                let r = w.role.as_ref().filter(|r| !r.layer_surface.is_null())?;
                Some((r.layer_surface, w.geometry, sid))
            };
            let transient = self.windows.get(&win_id).and_then(|e| e.transient_for).map(resolve_surface);
            let parent_layer = transient.or(self.pointer_surface_win).and_then(layer_of);
            let parent_xdg = match parent_layer {
                Some((_, g, sid)) => Some((ptr::null_mut(), sid, (g.x, g.y))),
                None => transient.or(self.keyboard_focus_win).or(self.pointer_surface_win)
                    .map(resolve_surface)
                    .and_then(|pid| Some((pid, self.windows.get(&pid)?.role.as_ref()?)))
                    .filter(|(_, r)| !r.xdg_surface.is_null())
                    .map(|(pid, r)| {
                        let (ox, oy) = self.root_origin(pid);
                        let origin = (
                            ox.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                            oy.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        );
                        (r.xdg_surface, pid, origin)
                    })
                    .or_else(|| self.windows.iter().find_map(|(&pid, w)| {
                        w.role.as_ref().filter(|r| !r.xdg_toplevel.is_null()).map(|r| (r.xdg_surface, pid, (0, 0)))
                    })),
            };
            popup_panel = parent_layer.map(|(_, _, id)| id);
            if let Some((parent_xdg, parent_id, origin)) = parent_xdg {
                let pos = self.popup_positioner(geom, origin);
                if !pos.is_null() {
                    unsafe {
                        xdg_popup = wl_create_disp(&self.wl, xdg_surface, 2, &XDG_POPUP_INTERFACE, &mut [
                            WlArgument::new_id(), WlArgument::obj(parent_xdg.cast()), WlArgument::obj(pos.cast()),
                        ], xdg_popup_dispatcher, self_ptr.cast());
                        self.wl.call_destroy(pos, 0);
                        if let Some((layer, _, _)) = parent_layer.filter(|_| !xdg_popup.is_null()) {
                            self.wl.call(layer, 5, &mut [WlArgument::obj(xdg_popup.cast())]);
                        }
                    }
                    if !xdg_popup.is_null() {
                        popup_parent = Some(parent_id);
                    }
                }
            }
        }
        if xdg_popup.is_null() {
            xdg_toplevel = unsafe {
                wl_create_disp(&self.wl, xdg_surface, 1, &XDG_TOPLEVEL_INTERFACE,
                    &mut [WlArgument::new_id()], xdg_toplevel_dispatcher, self_ptr.cast())
            };
            if xdg_toplevel.is_null() {
                unsafe { self.wl.call_destroy(xdg_surface, 0); self.wl.call_destroy(wl_surface, 0); }
                return Err(err_unsupported("xdg_surface.get_toplevel failed"));
            }
            if !self.decoration_mgr.is_null() {
                decoration = unsafe {
                    self.wl.create(self.decoration_mgr, 1, &ZXDG_TOPLEVEL_DECORATION_V1_INTERFACE,
                        &mut [WlArgument::new_id(), WlArgument::obj(xdg_toplevel.cast())])
                };
                if !decoration.is_null() {
                    unsafe { self.wl.call(decoration, 1, &mut [WlArgument::uint(ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE)]) };
                }
            }
        }
        self.surface_to_win.insert(wl_surface as usize, win_id);
        self.xdg_surface_to_win.insert(xdg_surface as usize, win_id);
        if !xdg_toplevel.is_null() { self.xdg_toplevel_to_win.insert(xdg_toplevel as usize, win_id); }
        if !xdg_popup.is_null() { self.xdg_popup_to_win.insert(xdg_popup as usize, win_id); }
        self.surfaces.insert(win_id, self.display, wl_surface);
        if let Some(entry) = self.windows.get_mut(&win_id) {
            let mut role = WlSurfaceRole::new(wl_surface, scale);
            role.xdg_surface = xdg_surface;
            role.xdg_toplevel = xdg_toplevel;
            role.xdg_popup = xdg_popup;
            role.decoration = decoration;
            role.layer_parent = popup_panel;
            role.popup_parent = popup_parent;
            entry.role = Some(role);
        }
        if self.windows.get(&win_id).is_some_and(|w| w.transient_for.is_some()) {
            self.sync_toplevel_parent(win_id);
        }
        if !xdg_toplevel.is_null() {
            for (&child, entry) in &self.windows {
                if entry.transient_for == Some(win_id) { self.sync_toplevel_parent(child); }
            }
        }
        self.apply_surface_scale_and_geometry(win_id, false);
        Ok(())
    }

    fn output_for(&self, geometry: X11WindowGeometry) -> Option<(*mut WlProxy, [i32; 4])> {
        let (x, y) = (i32::from(geometry.x), i32::from(geometry.y));
        self.outputs.iter().find(|out| {
            let [ox, oy, w, h] = self.output_bounds(out);
            x >= ox && y >= oy && x < ox + w && y < oy + h
        }).or(self.outputs.first()).map(|out| (out.proxy, self.output_bounds(out)))
    }

    fn make_layer_role(&mut self, win_id: u32, self_ptr: *mut WaylandState) -> bool {
        if self.layer_shell.is_null() || self.compositor.is_null() { return false; }
        let Some(entry) = self.windows.get(&win_id) else { return false };
        if entry.mapped || entry.role.is_none() { return false; }
        let (geometry, exclusive) = (entry.geometry, entry.role.as_ref().map_or(0, |r| r.exclusive));
        let output = self.output_for(geometry).map_or(ptr::null_mut(), |o| o.0);
        self.destroy_surface_role(win_id);
        let scale = self.common_scale();
        let wl_surface = unsafe {
            wl_create_disp(&self.wl, self.compositor, 0, self.wl.wl_surface_interface,
                &mut [WlArgument::new_id()], wl_surface_dispatcher, self_ptr.cast())
        };
        if wl_surface.is_null() { return false; }
        let layer_surface = unsafe {
            wl_create_disp(&self.wl, self.layer_shell, 0, &ZWLR_LAYER_SURFACE_V1_INTERFACE, &mut [
                WlArgument::new_id(), WlArgument::obj(wl_surface.cast()), WlArgument::obj(output.cast()),
                WlArgument::uint(ZWLR_LAYER_SHELL_LAYER_TOP), WlArgument::str_ptr(c"hexface-panel".as_ptr()),
            ], layer_surface_dispatcher, self_ptr.cast())
        };
        if layer_surface.is_null() {
            unsafe { self.wl.call_destroy(wl_surface, 0) };
            return false;
        }
        self.surface_to_win.insert(wl_surface as usize, win_id);
        self.layer_surface_to_win.insert(layer_surface as usize, win_id);
        self.surfaces.insert(win_id, self.display, wl_surface);
        if let Some(entry) = self.windows.get_mut(&win_id) {
            let mut role = WlSurfaceRole::new(wl_surface, scale);
            role.layer_surface = layer_surface;
            role.exclusive = exclusive;
            role.layer_output = output;
            entry.role = Some(role);
        }
        self.apply_surface_scale_and_geometry(win_id, false);
        true
    }

    fn commit_layer(&self, win_id: u32) {
        let Some(role) = self.windows.get(&win_id).and_then(|e| e.role.as_ref()) else { return };
        if role.layer_surface.is_null() || !role.configured { return; }
        self.place_layer(win_id);
        unsafe { self.wl.call(role.wl_surface, 6, &mut []) };
    }

    fn place_layer(&self, win_id: u32) {
        let Some(entry) = self.windows.get(&win_id) else { return };
        let Some(role) = entry.role.as_ref().filter(|r| !r.layer_surface.is_null()) else { return };
        let (g, scale) = (entry.geometry, role.scale.max(1));
        let [ox, oy, ow, oh] = self.outputs.iter().find(|o| o.proxy == role.layer_output)
            .map(|o| self.output_bounds(o))
            .or_else(|| self.output_for(g).map(|o| o.1))
            .unwrap_or([0, 0, i32::from(g.width), i32::from(g.height)]);
        let (x, y, w, h) = (i32::from(g.x) - ox, i32::from(g.y) - oy, i32::from(g.width), i32::from(g.height));
        let (wide, tall) = (x <= 0 && x + w >= ow, y <= 0 && y + h >= oh);
        let (anchor, size, margin) = if wide && y + h >= oh {
            (ZWLR_LAYER_SURFACE_ANCHOR_BOTTOM | ZWLR_LAYER_SURFACE_ANCHOR_LEFT | ZWLR_LAYER_SURFACE_ANCHOR_RIGHT, (0, h), [0; 4])
        } else if wide && y <= 0 {
            (ZWLR_LAYER_SURFACE_ANCHOR_TOP | ZWLR_LAYER_SURFACE_ANCHOR_LEFT | ZWLR_LAYER_SURFACE_ANCHOR_RIGHT, (0, h), [0; 4])
        } else if tall && x <= 0 {
            (ZWLR_LAYER_SURFACE_ANCHOR_LEFT | ZWLR_LAYER_SURFACE_ANCHOR_TOP | ZWLR_LAYER_SURFACE_ANCHOR_BOTTOM, (w, 0), [0; 4])
        } else if tall && x + w >= ow {
            (ZWLR_LAYER_SURFACE_ANCHOR_RIGHT | ZWLR_LAYER_SURFACE_ANCHOR_TOP | ZWLR_LAYER_SURFACE_ANCHOR_BOTTOM, (w, 0), [0; 4])
        } else {
            (ZWLR_LAYER_SURFACE_ANCHOR_TOP | ZWLR_LAYER_SURFACE_ANCHOR_LEFT, (w, h), [y, 0, 0, x])
        };
        unsafe {
            self.wl.call(role.layer_surface, 0, &mut [WlArgument::uint((size.0 / scale).max(0) as u32), WlArgument::uint((size.1 / scale).max(0) as u32)]);
            self.wl.call(role.layer_surface, 1, &mut [WlArgument::uint(anchor)]);
            self.wl.call(role.layer_surface, 2, &mut [WlArgument::int(role.exclusive)]);
            self.wl.call(role.layer_surface, 3, &mut margin.map(|m| WlArgument::int(m / scale)));
        }
    }

    fn set_toplevel_title(&mut self, id: u32, title: &str) {
        if let Some(role) = self.windows.get_mut(&id).and_then(|w| w.role.as_mut())
            && let Ok(title) = CString::new(title)
        {
            role.title = title;
            role.publish_title(&self.wl);
        }
    }

    fn sync_toplevel_parent(&self, id: u32) {
        let Some(window) = self.windows.get(&id) else { return };
        let Some(role) = &window.role else { return };
        if role.xdg_toplevel.is_null() { return; }
        let parent = match window.transient_for {
            Some(p) if p != id => {
                let Some(pr) = self.windows.get(&p).and_then(|w| w.role.as_ref()) else { return };
                if pr.xdg_toplevel.is_null() { return; }
                pr.xdg_toplevel
            }
            Some(_) => return,
            None => ptr::null_mut(),
        };
        unsafe { self.wl.call(role.xdg_toplevel, 1, &mut [WlArgument::obj(parent.cast())]) };
    }

    fn update_keyboard_focus(&mut self, window: u32, focused: bool) {
        if (self.keyboard_focus_win == Some(window)) == focused { return; }
        self.key_repeat.held = None;
        if let Some(previous) = self.keyboard_focus_win.take() {
            self.push_event(X11EventKind::Focus { window: previous, focused: false, detail: 3, mode: 0 });
        }
        if focused {
            self.keyboard_focus_win = Some(window);
            self.push_event(X11EventKind::Focus { window, focused: true, detail: 3, mode: 0 });
        }
    }

    fn apply_surface_scale_and_geometry(&self, win_id: u32, set_window_geometry: bool) {
        let Some(entry) = self.windows.get(&win_id) else { return };
        let Some(role) = entry.role.as_ref() else { return };
        let scale = role.scale.max(1);
        unsafe {
            if !role.wl_surface.is_null() && (self.wl.proxy_get_version)(role.wl_surface) >= 3 {
                self.wl.call(role.wl_surface, 8, &mut [WlArgument::int(scale)]);
            }
            if set_window_geometry && !role.xdg_surface.is_null() {
                let (lw, lh) = ((i32::from(entry.geometry.width) / scale).max(1), (i32::from(entry.geometry.height) / scale).max(1));
                self.wl.call(role.xdg_surface, 3, &mut [WlArgument::int(0), WlArgument::int(0), WlArgument::int(lw), WlArgument::int(lh)]);
            }
        }
    }

    fn request_states(&mut self, win_id: u32, atoms: &[u8]) {
        let [full, tall] = [&b"_NET_WM_STATE_FULLSCREEN"[..], b"_NET_WM_STATE_MAXIMIZED_VERT"]
            .map(|n| self.intern_atom_bytes(n).to_le_bytes())
            .map(|a| atoms.chunks_exact(4).any(|g| g == a));
        let Some(role) = self.windows.get(&win_id).and_then(|e| e.role.as_ref()) else { return };
        if role.xdg_toplevel.is_null() { return; }
        if tall { unsafe { self.wl.call(role.xdg_toplevel, 9, &mut []) }; }
        if full { unsafe { self.wl.call(role.xdg_toplevel, 11, &mut [WlArgument::obj(ptr::null_mut())]) }; }
    }

    fn sync_shadow(&mut self, win_id: u32) {
        let globals = shadow::Globals { compositor: self.compositor, subcompositor: self.subcompositor, shm: self.shm };
        let shown = self.surfaces.has_shadow(win_id);
        let Some(entry) = self.windows.get_mut(&win_id) else { return };
        let geometry = entry.geometry;
        let Some(role) = entry.role.as_mut() else { return };
        let shown = shown && !role.xdg_toplevel.is_null() && !globals.subcompositor.is_null()
            && !globals.shm.is_null() && !role.maximized && !role.fullscreen;
        if !shown {
            if let Some(shadow) = role.shadow.take() { shadow.destroy(&self.wl); }
            return;
        }
        let scale = role.scale.max(1);
        let size = [geometry.width, geometry.height].map(|e| (i32::from(e) / scale).max(1));
        role.shadow.get_or_insert_with(|| shadow::Shadow::new(&self.wl, &globals, role.wl_surface))
            .draw(&self.wl, &globals, (size[0], size[1], scale, role.activated));
    }

    fn synthesize_property_reply(&mut self, win_id: u32, prop_name: &[u8]) -> Option<X11PropertyReply> {
        let owner = self.owner;
        let (prop_type, words) = match prop_name {
            b"WM_TRANSIENT_FOR" | b"_NET_ACTIVE_WINDOW" => {
                let id = if prop_name == b"WM_TRANSIENT_FOR" {
                    self.windows.get(&win_id)?.transient_for?
                } else {
                    self.keyboard_focus_win?
                };
                (33, vec![id])
            }
            b"_NET_WM_STATE" => {
                let (max, full, act) = self.windows.get(&win_id).and_then(|e| e.role.as_ref())
                    .map(|r| (r.maximized, r.fullscreen, r.activated))?;
                let mut words = Vec::new();
                if max {
                    words.push(self.intern_atom_bytes(b"_NET_WM_STATE_MAXIMIZED_HORZ"));
                    words.push(self.intern_atom_bytes(b"_NET_WM_STATE_MAXIMIZED_VERT"));
                }
                if full { words.push(self.intern_atom_bytes(b"_NET_WM_STATE_FULLSCREEN")); }
                if act { words.push(self.intern_atom_bytes(b"_NET_WM_STATE_FOCUSED")); }
                (4, words)
            }
            b"_NET_SUPPORTED" if win_id == ROOT_WINDOW_ID => (4, [
                &b"_NET_ACTIVE_WINDOW"[..], b"_NET_WM_STATE", b"_NET_WM_STATE_MAXIMIZED_HORZ",
                b"_NET_WM_STATE_MAXIMIZED_VERT", b"_NET_WM_STATE_FULLSCREEN", b"_NET_WM_STATE_FOCUSED",
            ].into_iter().map(|n| self.intern_atom_bytes(n)).collect()),
            _ => return None,
        };
        Some(X11PropertyReply {
            property_type: Some(X11Atom::from_parts(owner, prop_type)), format: 32,
            data: Some(X11PropertyData::from_words(words).ok()?), bytes_after: 0, deleted: false,
            request: self.next_request(20),
        })
    }

    fn press_outside(&mut self, win_id: u32) {
        let (time_ms, mods) = (self.last_time_ms, self.current_modifiers());
        for kind in [X11InputKind::ButtonPress, X11InputKind::ButtonRelease] {
            self.push_input(kind, 1, time_ms, win_id, (-1, -1), (-1, -1), mods);
        }
    }

    fn popup_dismissed(&mut self, win_id: u32) {
        if self.windows.get(&win_id).and_then(|e| e.role.as_ref()).is_some_and(|r| r.grabbed) {
            self.press_outside(win_id);
        }
        if let Some(entry) = self.windows.get_mut(&win_id) { entry.mapped = false; }
        if self.pointer_grab_win == Some(win_id) { self.pointer_grab_win = None; }
        self.push_event(X11EventKind::Unmap { event_window: win_id, window: win_id, from_configure: false });
    }

    fn close_popups(&mut self, parent: u32) {
        while let Some(popup) = self.windows.iter()
            .find(|&(&id, e)| id != parent && e.role.as_ref().is_some_and(|r| !r.xdg_popup.is_null()
                && (r.layer_parent == Some(parent) || r.popup_parent == Some(parent) || e.transient_for == Some(parent))))
            .map(|(&id, _)| id)
        {
            self.close_popups(popup);
            self.popup_dismissed(popup);
            self.destroy_surface_role(popup);
        }
    }

    fn dismiss_other_menus(&mut self, win_id: u32) {
        let panel = self.windows.get(&win_id).and_then(|e| e.role.as_ref()?.layer_parent);
        if panel.is_none() || self.last_press_win != panel { return; }
        let others: Vec<u32> = self.windows.iter()
            .filter(|&(&id, e)| id != win_id && e.role.as_ref().is_some_and(|r| r.grabbed && r.layer_parent == panel))
            .map(|(&id, _)| id).collect();
        for id in others { self.popup_dismissed(id); }
    }

    fn grab_keyboard(&mut self, win_id: u32) {
        if self.keyboard_grab_win == Some(win_id) { return; }
        self.release_keyboard_grab();
        self.keyboard_grab_win = Some(win_id);
        let panel = self.windows.get(&win_id).and_then(|e| e.role.as_ref()?.layer_parent);
        self.settle_panel_keyboard(panel);
        self.push_event(X11EventKind::Focus { window: win_id, focused: true, detail: 3, mode: 0 });
    }

    fn release_keyboard_grab(&mut self) {
        if let Some(win_id) = self.keyboard_grab_win.take() {
            let panel = self.windows.get(&win_id).and_then(|e| e.role.as_ref()?.layer_parent);
            self.settle_panel_keyboard(panel);
            self.push_event(X11EventKind::Focus { window: win_id, focused: false, detail: 3, mode: 0 });
        }
    }

    fn settle_panel_keyboard(&mut self, panel: Option<u32>) {
        let Some(role) = panel.and_then(|id| self.windows.get(&id)?.role.as_ref()) else { return };
        if role.layer_surface.is_null() { return; }
        let holds = |id: u32| self.windows.get(&id).and_then(|e| e.role.as_ref()).is_some_and(|r| r.layer_parent == panel);
        let interactivity = u32::from(self.keyboard_grab_win.is_some_and(holds));
        if interactivity == 0
            && self.windows.values().filter_map(|e| e.role.as_ref()).any(|r| r.grabbed && r.layer_parent == panel)
        {
            return;
        }
        unsafe {
            self.wl.call(role.layer_surface, 4, &mut [WlArgument::uint(interactivity)]);
            self.wl.call(role.wl_surface, 6, &mut []);
        }
        if interactivity == 0 && let Some(panel) = panel { self.update_keyboard_focus(panel, false); }
    }

    fn unmapping(&self, win_id: Option<&u32>) -> bool {
        win_id.and_then(|id| self.windows.get(id)?.role.as_ref()).is_some_and(|r| r.unmapping)
    }

    fn destroy_surface_role(&mut self, win_id: u32) {
        if self.keyboard_grab_win == Some(win_id) { self.release_keyboard_grab(); }
        let panel = self.windows.get(&win_id).and_then(|e| e.role.as_ref()?.layer_parent);
        self.surfaces.remove(win_id);
        if let Some(mut role) = self.windows.get_mut(&win_id).and_then(|e| e.role.take()) {
            role.shm.destroy_slots(&self.wl);
            if let Some(shadow) = role.shadow.take() { shadow.destroy(&self.wl); }
            self.surface_to_win.remove(&(role.wl_surface as usize));
            self.xdg_surface_to_win.remove(&(role.xdg_surface as usize));
            if !role.xdg_toplevel.is_null() { self.xdg_toplevel_to_win.remove(&(role.xdg_toplevel as usize)); }
            if !role.xdg_popup.is_null() { self.xdg_popup_to_win.remove(&(role.xdg_popup as usize)); }
            if !role.layer_surface.is_null() { self.layer_surface_to_win.remove(&(role.layer_surface as usize)); }
            unsafe {
                for (p, op) in [
                    (role.layer_surface, 7), (role.decoration, 0), (role.xdg_popup, 0),
                    (role.xdg_toplevel, 0), (role.xdg_surface, 0), (role.wl_surface, 0),
                ] {
                    wl_destroy_if(&self.wl, p, op);
                }
            }
        }
        self.settle_panel_keyboard(panel);
        if self.pointer_surface_win == Some(win_id) {
            self.pointer_surface_win = None;
            self.pointer_hover_win = None;
        }
        if self.keyboard_focus_win == Some(win_id) { self.keyboard_focus_win = None; }
        if self.pointer_grab_win == Some(win_id) { self.pointer_grab_win = None; }
    }

    fn process_clipboard_bridge(&mut self, self_ptr: *mut WaylandState) {
        let (pending_claim, pending_release, pending_reads) = {
            let Ok(mut s) = self.clipboard.inner.lock() else { return };
            (
                s.pending_claim.take(),
                std::mem::replace(&mut s.pending_release, false),
                std::mem::take(&mut s.pending_read_streams),
            )
        };
        if pending_release && !self.data_device.is_null() {
            self.pipe_scheduler
                .cancel_generation(self.active_selection_generation);
            self.active_selection_generation = 0;
            unsafe {
                self.wl.call(
                    self.data_device,
                    WL_DATA_DEVICE_SET_SELECTION,
                    &mut [WlArgument::obj(ptr::null_mut()), WlArgument::uint(self.last_input_serial)],
                );
                wl_destroy_if(
                    &self.wl,
                    std::mem::replace(&mut self.active_data_source, ptr::null_mut()),
                    WL_DATA_SOURCE_DESTROY,
                );
            }
        }
        if let Some((generation, mimes)) = pending_claim
            && !self.data_device_mgr.is_null()
            && !self.data_device.is_null()
        {
            self.pipe_scheduler
                .cancel_generation(self.active_selection_generation);
            self.active_selection_generation = generation;
            unsafe {
                wl_destroy_if(
                    &self.wl,
                    std::mem::replace(&mut self.active_data_source, ptr::null_mut()),
                    WL_DATA_SOURCE_DESTROY,
                );
                let src = wl_create_disp(
                    &self.wl,
                    self.data_device_mgr,
                    WL_DATA_DEVICE_MANAGER_CREATE_DATA_SOURCE,
                    self.wl.wl_data_source_interface,
                    &mut [WlArgument::new_id()],
                    wl_data_source_dispatcher,
                    self_ptr.cast(),
                );
                if !src.is_null() {
                    for mime in &mimes {
                        if let Ok(cmime) = CString::new(mime.as_str()) {
                            self.wl.call(
                                src,
                                WL_DATA_SOURCE_OFFER,
                                &mut [WlArgument::str_ptr(cmime.as_ptr())],
                            );
                        }
                    }
                    self.wl.call(
                        self.data_device,
                        WL_DATA_DEVICE_SET_SELECTION,
                        &mut [WlArgument::obj(src.cast()), WlArgument::uint(self.last_input_serial)],
                    );
                    self.active_data_source = src;
                    (self.wl.display_flush)(self.display);
                }
            }
        }
        for (mime, reply_tx) in pending_reads {
            let res = self.open_offer_read_stream(self.selection_offer, &mime);
            let _ = reply_tx.send(res);
        }
    }

    fn open_offer_read_stream(
        &mut self,
        offer_key: Option<usize>,
        mime: &str,
    ) -> ToolkitResult<AsyncPipeStream> {
        let key = offer_key.ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "wayland: no active offer")
        })?;
        let offer_proxy = self
            .offers
            .get(&key)
            .ok_or_else(|| {
                ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "wayland: offer expired")
            })?
            .proxy;
        let cmime = CString::new(mime).map_err(|_| {
            ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "wayland: invalid mime")
        })?;
        let (read_fd, write_fd) = create_nonblocking_pipe()?;
        unsafe {
            self.wl.call(
                offer_proxy,
                WL_DATA_OFFER_RECEIVE,
                &mut [WlArgument::str_ptr(cmime.as_ptr()), WlArgument::fd(write_fd.as_raw_fd())],
            );
            (self.wl.display_flush)(self.display);
        }
        drop(write_fd);
        AsyncPipeStream::from_owned_read_fd(read_fd)
    }

    fn process_dnd_bridge(&mut self, self_ptr: *mut WaylandState) {
        let commands: Vec<WaylandDndCommand> = {
            let Ok(mut s) = self.dnd.inner.lock() else { return };
            s.commands.drain(..).collect()
        };
        if commands.is_empty() {
            return;
        }
        for cmd in commands {
            match cmd {
                WaylandDndCommand::StartDrag {
                    origin_window_id,
                    icon_window_id,
                    mimes,
                    actions,
                    generation,
                } => {
                    if self.data_device_mgr.is_null() || self.data_device.is_null() {
                        continue;
                    }
                    let origin_surface = self
                        .windows
                        .get(&origin_window_id)
                        .and_then(|w| w.role.as_ref())
                        .map(|r| r.wl_surface)
                        .unwrap_or(ptr::null_mut());
                    if origin_surface.is_null() {
                        continue;
                    }
                    let icon_surface = icon_window_id
                        .and_then(|id| self.windows.get(&id)?.role.as_ref().map(|r| r.wl_surface))
                        .unwrap_or(ptr::null_mut());
                    self.pipe_scheduler
                        .cancel_generation(self.active_drag_generation);
                    self.active_drag_generation = generation;
                    unsafe {
                        wl_destroy_if(
                            &self.wl,
                            std::mem::replace(&mut self.active_drag_source, ptr::null_mut()),
                            WL_DATA_SOURCE_DESTROY,
                        );
                        let src = wl_create_disp(
                            &self.wl,
                            self.data_device_mgr,
                            WL_DATA_DEVICE_MANAGER_CREATE_DATA_SOURCE,
                            self.wl.wl_data_source_interface,
                            &mut [WlArgument::new_id()],
                            wl_data_source_dispatcher,
                            self_ptr.cast(),
                        );
                        if !src.is_null() {
                            for mime in &mimes {
                                if let Ok(cmime) = CString::new(mime.as_str()) {
                                    self.wl.call(
                                        src,
                                        WL_DATA_SOURCE_OFFER,
                                        &mut [WlArgument::str_ptr(cmime.as_ptr())],
                                    );
                                }
                            }
                            if self.wl.proxy_version(src) >= WL_DATA_DEVICE_V3 {
                                self.wl.call(
                                    src,
                                    WL_DATA_SOURCE_SET_ACTIONS,
                                    &mut [WlArgument::uint(actions)],
                                );
                            }
                            self.wl.call(
                                self.data_device,
                                WL_DATA_DEVICE_START_DRAG,
                                &mut [
                                    WlArgument::obj(src.cast()),
                                    WlArgument::obj(origin_surface.cast()),
                                    WlArgument::obj(icon_surface.cast()),
                                    WlArgument::uint(self.last_input_serial),
                                ],
                            );
                            self.active_drag_source = src;
                            (self.wl.display_flush)(self.display);
                        }
                    }
                }
                WaylandDndCommand::CancelDrag => {
                    self.pipe_scheduler
                        .cancel_generation(self.active_drag_generation);
                    self.active_drag_generation = 0;
                    unsafe {
                        wl_destroy_if(
                            &self.wl,
                            std::mem::replace(&mut self.active_drag_source, ptr::null_mut()),
                            WL_DATA_SOURCE_DESTROY,
                        );
                        (self.wl.display_flush)(self.display);
                    }
                }
                WaylandDndCommand::AcceptOffer { serial, mime } => {
                    let Some(offer) = self.dnd_offer.and_then(|k| self.offers.get(&k)) else {
                        continue;
                    };
                    let cmime = mime.and_then(|m| CString::new(m).ok());
                    let ptr = cmime.as_ref().map_or(ptr::null(), |s| s.as_ptr());
                    unsafe {
                        self.wl.call(
                            offer.proxy,
                            WL_DATA_OFFER_ACCEPT,
                            &mut [WlArgument::uint(serial), WlArgument::str_ptr(ptr)],
                        );
                        (self.wl.display_flush)(self.display);
                    }
                }
                WaylandDndCommand::SetOfferActions {
                    dnd_actions,
                    preferred_action,
                } => {
                    let Some(offer) = self.dnd_offer.and_then(|k| self.offers.get(&k)) else {
                        continue;
                    };
                    unsafe {
                        if self.wl.proxy_version(offer.proxy) >= WL_DATA_DEVICE_V3 {
                            self.wl.call(
                                offer.proxy,
                                WL_DATA_OFFER_SET_ACTIONS,
                                &mut [
                                    WlArgument::uint(dnd_actions),
                                    WlArgument::uint(preferred_action),
                                ],
                            );
                            (self.wl.display_flush)(self.display);
                        }
                    }
                }
                WaylandDndCommand::ReceiveOfferStream { mime, reply } => {
                    let res = self.open_offer_read_stream(self.dnd_offer, &mime);
                    let _ = reply.send(res);
                }
                WaylandDndCommand::FinishOffer { success } => {
                    let Some(key) = self.dnd_offer.take() else {
                        self.dnd_dropped = false;
                        continue;
                    };
                    self.dnd_dropped = false;
                    if let Some(offer) = self.offers.remove(&key) {
                        unsafe {
                            if success && self.wl.proxy_version(offer.proxy) >= WL_DATA_DEVICE_V3 {
                                self.wl.call(offer.proxy, WL_DATA_OFFER_FINISH, &mut []);
                            }
                            self.wl.call_destroy(offer.proxy, WL_DATA_OFFER_DESTROY);
                            (self.wl.display_flush)(self.display);
                        }
                    }
                }
            }
        }
    }

    fn build_x11_setup(&self) -> X11Setup {
        let (width, height, width_mm, height_mm) = self.screen_dimensions();
        let vis = |id, depth| X11Visual {
            id, class: 4, depth, bits_per_rgb: 8, colormap_entries: 256,
            red_mask: 0x00ff_0000, green_mask: 0x0000_ff00, blue_mask: 0x0000_00ff,
        };
        let (v24, v32) = (vis(VISUAL_RGB24_ID, 24), vis(VISUAL_ARGB32_ID, 32));
        X11Setup {
            release: 1, resource_id_base: FIRST_WINDOW_ID, resource_id_mask: 0x001f_ffff,
            maximum_request_words: u16::MAX, vendor: b"HexTk Wayland".to_vec(),
            image_little_endian: true, bitmap_least_significant_first: true,
            bitmap_scanline_unit: 32, bitmap_scanline_pad: 32, minimum_keycode: 8, maximum_keycode: 255,
            formats: vec![
                X11PixmapFormat { depth: 24, bits_per_pixel: 32, scanline_pad: 32 },
                X11PixmapFormat { depth: 32, bits_per_pixel: 32, scanline_pad: 32 },
            ],
            screens: vec![X11Screen {
                root: ROOT_WINDOW_ID, default_colormap: 1, white_pixel: 0x00ff_ffff,
                black_pixel: 0, width, height, visual: v24,
            }],
            screen_metadata: vec![X11ScreenMetadata { width_mm, height_mm, visuals: vec![v24, v32] }],
        }
    }

    fn empty_icc() -> X11OutputIcc {
        X11OutputIcc {
            source: X11OutputProfileSource::SingleOutputRoot, atom: None, property_type: 0,
            format: 0, bytes_after: 0, bytes: Arc::from([]), state: X11OutputIccState::Absent,
        }
    }

    fn build_desktop_settings(&self) -> X11DesktopSettings {
        X11DesktopSettings {
            selection: None, property: None, manager: None, final_manager: None, serial: None,
            window_scale: ScaleFactor::new(self.common_scale().max(1) as u32, 1).ok(),
            stable_owner: true, bytes: Arc::from([]), error: None, requests: Vec::new(), entries: Vec::new(),
        }
    }

    fn build_output_snapshot(&self) -> X11OutputSnapshot {
        let root = X11PeerWindow::from_parts(self.owner, ROOT_WINDOW_ID);
        let (sw, sh, smw, smh) = self.screen_dimensions();
        let (mut outputs, mut monitors) = (Vec::new(), Vec::new());
        let identity = [65_536, 0, 0, 0, 65_536, 0, 0, 0, 65_536];
        let mut push_out = |crtc: u32, name: String, primary: bool, bounds: PixelRect, mm: (u32, u32),
                            refresh: i32, subpixel: u8, make: Option<String>, model: Option<String>,
                            scale: ScaleFactor, scale_source: X11OutputScaleSource| {
            outputs.push(X11Output {
                id: X11OutputId::from_parts(self.owner, ROOT_WINDOW_ID, crtc), name: name.clone(),
                crtc, primary, bounds, millimeters: mm, refresh_rate_millihz: refresh, subpixel,
                manufacturer: make, model, rotation: 1, current_transform: identity, scale,
                scale_source, desktop_default: None, icc: Self::empty_icc(),
            });
            monitors.push(X11RandrMonitor {
                name, primary, automatic: true, bounds, millimeters: mm, outputs: vec![crtc],
            });
        };
        if self.outputs.is_empty() {
            let bounds = PixelRect::new(0, 0, u32::from(sw), u32::from(sh)).expect("positive fallback output bounds");
            push_out(1, "wayland-0".to_owned(), true, bounds, (u32::from(smw), u32::from(smh)),
                60_000, 0, None, Some("Wayland Display".to_owned()), ScaleFactor::default(), X11OutputScaleSource::DefaultPolicy);
        } else {
            let cs = self.common_scale();
            let scale = ScaleFactor::new(cs as u32, 1).unwrap_or_default();
            let src = if cs > 1 { X11OutputScaleSource::DesktopDefault } else { X11OutputScaleSource::DefaultPolicy };
            for (idx, out) in self.outputs.iter().enumerate() {
                let [x, y, w, h] = self.output_bounds(out);
                let bounds = PixelRect::new(i64::from(x), i64::from(y), w as u32, h as u32)
                    .unwrap_or_else(|_| PixelRect::new(0, 0, 1920, 1080).unwrap());
                let name = out.name.clone().unwrap_or_else(|| format!("wayland-{idx}"));
                let mm = (out.width_mm.max(0) as u32, out.height_mm.max(0) as u32);
                push_out(out.global_name, name, idx == 0, bounds, mm, out.refresh_mhz.max(0),
                    out.subpixel, out.make.clone(), out.model.clone(), scale, src);
            }
        }
        X11OutputSnapshot {
            root, version: (1, 5), first_event: 0, timestamp: self.last_time_ms,
            config_timestamp: self.last_time_ms, stable_topology: true,
            screen_millimeters: Some((smw, smh)), desktop: Some(self.build_desktop_settings()),
            outputs, monitors: Some(monitors),
        }
    }

    fn key_symbol(&self, code: u8, level: u32) -> u32 {
        if let Some(xkb) = &self.xkb_lib && !self.xkb_keymap.is_null() {
            let mut syms = ptr::null();
            let count = unsafe { (xkb.keymap_key_get_syms_by_level)(self.xkb_keymap, code.into(), 0, level, &mut syms) };
            return if count > 0 && !syms.is_null() { unsafe { *syms } } else { 0 };
        }
        match level { 0 => fallback_evdev_keysym(code).0, 1 => fallback_evdev_keysym(code).1, _ => 0 }
    }

    fn build_core_keymap(&self, req: X11KeyboardMappingRequest) -> X11CoreKeymap {
        let (first, columns) = (req.first_keycode(), 4u8);
        let mut symbols = Vec::with_capacity(usize::from(req.keycode_count()) * usize::from(columns));
        for offset in 0..req.keycode_count() {
            for level in 0..columns { symbols.push(self.key_symbol(first + offset, level.into())); }
        }
        X11CoreKeymap::from_parts(req, columns, symbols)
    }

    fn build_modifier_map(&self, req: X11ModifierMappingRequest) -> X11CoreModifierMap {
        X11CoreModifierMap::from_parts(req.range(), 2, vec![50, 62, 66, 0, 37, 105, 64, 0, 77, 0, 0, 0, 133, 134, 108, 0])
    }
}

unsafe extern "C" fn wl_registry_dispatcher(
    impl_ptr: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    let state = unsafe { &mut *(impl_ptr as *mut WaylandState) };
    let registry = target.cast::<WlProxy>();
    if opcode != 0 { return 0; }
    let (name, iface_ptr, version) = unsafe { ((*args.add(0)).u, (*args.add(1)).s, (*args.add(2)).u) };
    if iface_ptr.is_null() { return 0; }
    let iface_name = unsafe { CStr::from_ptr(iface_ptr) }.to_string_lossy();
    let sptr: *const c_void = (state as *mut WaylandState).cast();
    match iface_name.as_ref() {
        "wl_compositor" if state.compositor.is_null() => {
            state.compositor = unsafe { state.wl.bind(registry, name, state.wl.wl_compositor_interface, version.min(5)) };
        }
        "wl_subcompositor" if state.subcompositor.is_null() => {
            state.subcompositor = unsafe { state.wl.bind(registry, name, state.wl.wl_subcompositor_interface, version.min(1)) };
        }
        "wl_shm" if state.shm.is_null() => {
            state.shm = unsafe { state.wl.bind(registry, name, state.wl.wl_shm_interface, version.min(1)) };
        }
        "wl_seat" if state.seat.is_null() => {
            state.seat = unsafe { state.wl.bind(registry, name, state.wl.wl_seat_interface, version.min(7)) };
            unsafe { wl_add_disp(&state.wl, state.seat, wl_seat_dispatcher, sptr) };
        }
        "xdg_wm_base" if state.xdg_wm_base.is_null() => {
            state.xdg_wm_base = unsafe { state.wl.bind(registry, name, &XDG_WM_BASE_INTERFACE, version.min(5)) };
            unsafe { wl_add_disp(&state.wl, state.xdg_wm_base, xdg_wm_base_ping_dispatcher, sptr) };
        }
        "zxdg_decoration_manager_v1" if state.decoration_mgr.is_null() => {
            state.decoration_mgr = unsafe { state.wl.bind(registry, name, &ZXDG_DECORATION_MANAGER_V1_INTERFACE, version.min(1)) };
        }
        "zxdg_output_manager_v1" if state.xdg_output_mgr.is_null() => {
            state.xdg_output_mgr = unsafe { state.wl.bind(registry, name, &ZXDG_OUTPUT_MANAGER_V1_INTERFACE, version.min(3)) };
            for output in state.outputs.iter().map(|o| o.proxy).collect::<Vec<_>>() { state.watch_logical_output(output); }
        }
        "zwlr_layer_shell_v1" if state.layer_shell.is_null() => {
            state.layer_shell = unsafe { state.wl.bind(registry, name, &ZWLR_LAYER_SHELL_V1_INTERFACE, version.min(3)) };
        }
        "wl_data_device_manager" if state.data_device_mgr.is_null() => {
            state.data_device_mgr = unsafe { state.wl.bind(registry, name, state.wl.wl_data_device_manager_interface, version.min(3)) };
        }
        "wl_output" => {
            let proxy = unsafe { state.wl.bind(registry, name, state.wl.wl_output_interface, version.min(4)) };
            if !proxy.is_null() {
                state.outputs.push(WlOutputInfo {
                    global_name: name, proxy, logical_proxy: ptr::null_mut(),
                    x: 0, y: 0, width: 1920, height: 1080, width_mm: 508, height_mm: 286,
                    refresh_mhz: 60_000, scale: 1, logical: [0; 4], subpixel: 0,
                    make: None, model: None, name: None,
                });
                unsafe { wl_add_disp(&state.wl, proxy, wl_output_dispatcher, sptr) };
                state.watch_logical_output(proxy);
            }
        }
        _ => {}
    }
    0
}

unsafe extern "C" fn xdg_wm_base_ping_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if opcode == 0 && !imp.is_null() {
        let state = unsafe { &mut *(imp as *mut WaylandState) };
        unsafe { state.wl.call(target.cast(), 3, &mut [WlArgument::uint((*args.add(0)).u)]) };
    }
    0
}

unsafe extern "C" fn wl_output_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    let Some(out) = state.outputs.iter_mut().find(|o| o.proxy == target.cast()) else { return 0 };
    match opcode {
        0 => unsafe {
            out.x = (*args.add(0)).i; out.y = (*args.add(1)).i;
            out.width_mm = (*args.add(2)).i; out.height_mm = (*args.add(3)).i;
            out.subpixel = (*args.add(4)).i.clamp(0, 255) as u8;
            if let Some(m) = cstr_owned((*args.add(5)).s) { out.make = Some(m); }
            if let Some(m) = cstr_owned((*args.add(6)).s) { out.model = Some(m); }
        },
        1 => unsafe {
            if ((*args.add(0)).u & WL_OUTPUT_MODE_CURRENT) != 0 || out.width <= 0 {
                out.width = (*args.add(1)).i; out.height = (*args.add(2)).i; out.refresh_mhz = (*args.add(3)).i;
            }
        },
        2 => state.outputs_changed(),
        3 => out.scale = unsafe { (*args.add(0)).i }.max(1),
        4 => if let Some(n) = cstr_owned(unsafe { (*args.add(0)).s }) { out.name = Some(n); },
        _ => {}
    }
    0
}

unsafe extern "C" fn xdg_output_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    let Some(out) = state.outputs.iter_mut().find(|o| o.logical_proxy == target.cast()) else { return 0 };
    match opcode {
        0 | 1 => {
            let at = opcode as usize * 2;
            out.logical[at] = unsafe { (*args.add(0)).i };
            out.logical[at + 1] = unsafe { (*args.add(1)).i };
        }
        2 => state.outputs_changed(),
        _ => {}
    }
    0
}

unsafe extern "C" fn wl_surface_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() || opcode != 2 { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    if let Some(&win_id) = state.surface_to_win.get(&(target as usize)) {
        state.rescale_surface(win_id, unsafe { (*args.add(0)).i }.max(1));
    }
    0
}

unsafe extern "C" fn xdg_surface_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if opcode != 0 || imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    if state.unmapping(state.xdg_surface_to_win.get(&(target as usize))) { return 0; }
    unsafe { state.wl.call(target.cast(), 4, &mut [WlArgument::uint((*args.add(0)).u)]) };
    if let Some(&win_id) = state.xdg_surface_to_win.get(&(target as usize)) { surface_configured(state, win_id); }
    0
}

unsafe extern "C" fn layer_surface_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if opcode != 0 || imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    let (serial, width, height) = unsafe { ((*args.add(0)).u, (*args.add(1)).u, (*args.add(2)).u) };
    if state.unmapping(state.layer_surface_to_win.get(&(target as usize))) { return 0; }
    unsafe { state.wl.call(target.cast(), 6, &mut [WlArgument::uint(serial)]) };
    let Some(&win_id) = state.layer_surface_to_win.get(&(target as usize)) else { return 0 };
    if let Some(role) = state.windows.get_mut(&win_id).and_then(|e| e.role.as_mut()) {
        (role.pending_w, role.pending_h) = (width as i32, height as i32);
    }
    surface_configured(state, win_id);
    0
}

fn surface_configured(state: &mut WaylandState, win_id: u32) {
    let (override_redirect, resized, first) = {
        let Some(entry) = state.windows.get_mut(&win_id) else { return };
        let Some(role) = entry.role.as_mut() else { return };
        let pending = (std::mem::take(&mut role.pending_w), std::mem::take(&mut role.pending_h));
        let previous = (entry.geometry.width, entry.geometry.height);
        let (nw, nh) = resolve_configured_physical_size(previous, pending, role.scale.max(1));
        (entry.geometry.width, entry.geometry.height) = (nw, nh);
        let first = !std::mem::replace(&mut role.configured, true);
        (entry.override_redirect, first || previous != (nw, nh), first)
    };
    if !resized && !override_redirect { return; }
    state.apply_surface_scale_and_geometry(win_id, true);
    state.sync_shadow(win_id);
    // GdkWindow tracks newly exposed strips on subsequent size changes.
    state.announce_geometry(win_id, first);
}

unsafe extern "C" fn xdg_toplevel_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    let Some(&win_id) = state.xdg_toplevel_to_win.get(&(target as usize)) else { return 0 };
    match opcode {
        0 => {
            let (w, h, arr) = unsafe { ((*args.add(0)).i, (*args.add(1)).i, (*args.add(2)).a) };
            let (mut activated, mut maximized, mut fullscreen) = (false, false, false);
            if !arr.is_null() && !unsafe { (*arr).data }.is_null() {
                let slice = unsafe { std::slice::from_raw_parts((*arr).data.cast::<u32>(), (*arr).size / 4) };
                for &st in slice {
                    match st {
                        XDG_TOPLEVEL_STATE_ACTIVATED => activated = true,
                        XDG_TOPLEVEL_STATE_MAXIMIZED => maximized = true,
                        XDG_TOPLEVEL_STATE_FULLSCREEN => fullscreen = true,
                        _ => {}
                    }
                }
            }
            let (mut focus_changed, mut wm_state_changed) = (None, false);
            if let Some(role) = state.windows.get_mut(&win_id).and_then(|e| e.role.as_mut()) {
                (role.pending_w, role.pending_h) = (w, h);
                if role.activated != activated { role.activated = activated; focus_changed = Some(activated); wm_state_changed = true; }
                if role.maximized != maximized { role.maximized = maximized; wm_state_changed = true; }
                if role.fullscreen != fullscreen { role.fullscreen = fullscreen; wm_state_changed = true; }
            }
            if wm_state_changed {
                state.sync_shadow(win_id);
                let (atom, time_ms) = (state.intern_atom_bytes(b"_NET_WM_STATE"), state.last_time_ms);
                state.push_event(X11EventKind::PropertyChanged { window: win_id, atom, time_ms, state: X11PropertyState::NewValue });
            }
            if let Some(focused) = focus_changed { state.update_keyboard_focus(win_id, focused); }
        }
        1 => {
            let (owner, time_ms) = (state.owner, state.last_time_ms);
            state.push_event(X11EventKind::CloseRequested { window: X11Window::from_parts(owner, win_id), time_ms });
        }
        _ => {}
    }
    0
}

unsafe extern "C" fn xdg_popup_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    let Some(&win_id) = state.xdg_popup_to_win.get(&(target as usize)) else { return 0 };
    match opcode {
        0 => {
            let (x, y, w, h) = unsafe { ((*args.add(0)).i, (*args.add(1)).i, (*args.add(2)).i, (*args.add(3)).i) };
            let origin = state.windows.get(&win_id)
                .and_then(|e| e.role.as_ref().and_then(|r| r.popup_parent.or(r.layer_parent)))
                .map_or((0, 0), |p| state.root_origin(p));
            if let Some(entry) = state.windows.get_mut(&win_id) && let Some(role) = entry.role.as_mut() {
                let scale = role.scale.max(1);
                entry.geometry.x = (x * scale + origin.0).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
                entry.geometry.y = (y * scale + origin.1).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
                (role.pending_w, role.pending_h) = (w, h);
            }
        }
        1 => state.popup_dismissed(win_id),
        _ => {}
    }
    0
}

unsafe extern "C" fn wl_seat_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if opcode != 0 || imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    let caps = unsafe { (*args.add(0)).u };
    if caps & WL_SEAT_CAPABILITY_KEYBOARD == 0 {
        state.key_repeat.held = None;
        unsafe { wl_destroy_if(&state.wl, std::mem::replace(&mut state.keyboard, ptr::null_mut()), 0) };
    }
    if caps & WL_SEAT_CAPABILITY_POINTER == 0 {
        state.pointer_left();
        unsafe { wl_destroy_if(&state.wl, std::mem::replace(&mut state.pointer, ptr::null_mut()), 1) };
    }
    if (caps & WL_SEAT_CAPABILITY_POINTER) != 0 && state.pointer.is_null() {
        state.pointer = unsafe {
            wl_create_disp(&state.wl, target.cast(), 0, state.wl.wl_pointer_interface, &mut [WlArgument::new_id()], wl_pointer_dispatcher, imp)
        };
    }
    if (caps & WL_SEAT_CAPABILITY_KEYBOARD) != 0 && state.keyboard.is_null() {
        state.keyboard = unsafe {
            wl_create_disp(&state.wl, target.cast(), 1, state.wl.wl_keyboard_interface, &mut [WlArgument::new_id()], wl_keyboard_dispatcher, imp)
        };
    }
    0
}

unsafe extern "C" fn wl_pointer_dispatcher(
    imp: *const c_void, _target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    match opcode {
        0 => {
            let (serial, surface, sx, sy) = unsafe {
                ((*args.add(0)).u, (*args.add(1)).o, wl_fixed_to_f64((*args.add(2)).f), wl_fixed_to_f64((*args.add(3)).f))
            };
            (state.pointer_enter_serial, state.last_input_serial, state.pointer_x, state.pointer_y) = (serial, serial, sx, sy);
            if let Some(&win_id) = state.surface_to_win.get(&(surface as usize)) {
                state.pointer_surface_win = Some(win_id);
                state.active_cursor_id = None;
                state.update_pointer_hover(win_id, sx, sy);
            }
        }
        1 => { state.last_input_serial = unsafe { (*args.add(0)).u }; state.pointer_left(); }
        2 => {
            let (time_ms, sx, sy) = unsafe { ((*args.add(0)).u, wl_fixed_to_f64((*args.add(1)).f), wl_fixed_to_f64((*args.add(2)).f)) };
            (state.last_time_ms, state.pointer_x, state.pointer_y) = (time_ms, sx, sy);
            if let Some(surface_win) = state.pointer_surface_win {
                if state.pointer_drag_target.is_none() { state.update_pointer_hover(surface_win, sx, sy); }
                let (px, py) = state.pointer_pixels_on(surface_win, sx, sy);
                let (target_win, lx, ly) = state.pointer_target(surface_win, px, py);
                let mods = state.current_modifiers();
                state.push_input(X11InputKind::Motion, 0, time_ms, target_win, (px as i16, py as i16), (lx as i16, ly as i16), mods);
            }
        }
        3 => {
            let (serial, time_ms, linux_btn, pressed) = unsafe {
                ((*args.add(0)).u, (*args.add(1)).u, (*args.add(2)).u, (*args.add(3)).u == WL_POINTER_BUTTON_STATE_PRESSED)
            };
            (state.last_input_serial, state.last_time_ms) = (serial, time_ms);
            let x_btn: u8 = match linux_btn { 0x110 => 1, 0x112 => 2, 0x111 => 3, 0x113 => 8, 0x114 => 9, _ => return 0 };
            let mods_before = state.current_modifiers();
            let bit: u16 = match x_btn { 1 => 1 << 8, 2 => 1 << 9, 3 => 1 << 10, _ => 0 };
            if pressed {
                state.pointer_buttons_mask |= bit;
                state.last_press_win = state.pointer_surface_win;
                if let Some(id) = state.pointer_surface_win { state.pointer_presses.insert(x_btn, (id, time_ms, serial)); }
            } else {
                state.pointer_buttons_mask &= !bit;
            }
            if let Some(surface_win) = state.pointer_surface_win {
                let (px, py) = state.pointer_pixels_on(surface_win, state.pointer_x, state.pointer_y);
                let (target_win, lx, ly) = state.pointer_target(surface_win, px, py);
                state.pointer_drag_target = (state.pointer_buttons_mask != 0).then_some(target_win);
                let kind = if pressed { X11InputKind::ButtonPress } else { X11InputKind::ButtonRelease };
                state.push_input(kind, x_btn, time_ms, target_win, (px as i16, py as i16), (lx as i16, ly as i16), mods_before);
                if !pressed && state.pointer_buttons_mask == 0 {
                    state.update_pointer_hover(surface_win, state.pointer_x, state.pointer_y);
                }
            }
        }
        4 => {
            let (time_ms, axis, value) = unsafe { ((*args.add(0)).u, (*args.add(1)).u, wl_fixed_to_f64((*args.add(2)).f)) };
            state.last_time_ms = time_ms;
            let (accum, notches, [back, forward]) = match axis {
                WL_POINTER_AXIS_VERTICAL_SCROLL => (&mut state.axis_accum_v, &mut state.axis_notches[0], [4u8, 5]),
                WL_POINTER_AXIS_HORIZONTAL_SCROLL => (&mut state.axis_accum_h, &mut state.axis_notches[1], [6u8, 7]),
                _ => return 0,
            };
            let n = match std::mem::take(notches) {
                0 => { *accum += value; let n = (*accum / SCROLL_STEP).trunc(); *accum -= n * SCROLL_STEP; n as i32 }
                notches => { *accum = 0.0; notches }
            };
            let (btn, steps) = (if n < 0 { back } else { forward }, n.unsigned_abs().min(MAX_SCROLL_STEPS));
            if steps > 0 && let Some(surface_win) = state.pointer_surface_win {
                let (px, py) = state.pointer_pixels_on(surface_win, state.pointer_x, state.pointer_y);
                let (target_win, lx, ly) = state.hit_test(surface_win, px, py);
                let mods = state.current_modifiers();
                for _ in 0..steps {
                    for kind in [X11InputKind::ButtonPress, X11InputKind::ButtonRelease] {
                        state.push_input(kind, btn, time_ms, target_win, (px as i16, py as i16), (lx as i16, ly as i16), mods);
                    }
                }
            }
        }
        5 => state.axis_notches = [0; 2],
        7 => (state.axis_accum_v, state.axis_accum_h) = (0.0, 0.0),
        8 => if let Some(slot) = state.axis_notches.get_mut(unsafe { (*args.add(0)).u } as usize) {
            *slot = unsafe { (*args.add(1)).i };
        },
        _ => {}
    }
    0
}

unsafe extern "C" fn wl_keyboard_dispatcher(
    imp: *const c_void, _target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    match opcode {
        0 => {
            state.key_repeat.held = None;
            let (format, fd, size) = unsafe { ((*args.add(0)).u, (*args.add(1)).h, (*args.add(2)).u as usize) };
            if format == WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 && size > 0 && fd >= 0 {
                let mapped = unsafe { mmap(ptr::null_mut(), size, PROT_READ, MAP_PRIVATE, fd, 0) };
                if !mapped.is_null() && mapped != MAP_FAILED {
                    if let Some(xkb) = state.xkb_lib.as_ref() && !state.xkb_ctx.is_null() {
                        let km = unsafe { (xkb.keymap_new_from_string)(state.xkb_ctx, mapped.cast(), XKB_KEYMAP_FORMAT_TEXT_V1, 0) };
                        if !km.is_null() {
                            unsafe {
                                if !state.xkb_state.is_null() { (xkb.state_unref)(state.xkb_state); }
                                if !state.xkb_keymap.is_null() { (xkb.keymap_unref)(state.xkb_keymap); }
                                state.xkb_keymap = km;
                                state.xkb_state = (xkb.state_new)(km);
                                for (i, name) in [c"Shift", c"Lock", c"Control", c"Mod1", c"Mod2", c"Mod3", c"Mod4", c"Mod5"].iter().enumerate() {
                                    let idx = (xkb.keymap_mod_get_index)(km, name.as_ptr());
                                    state.xkb_mod_indices[i] = (idx != u32::MAX).then_some(idx);
                                }
                            }
                        }
                    }
                    unsafe { munmap(mapped, size) };
                }
            }
            if fd >= 0 { unsafe { close(fd) }; }
        }
        1 | 2 => {
            let (serial, surface) = unsafe { ((*args.add(0)).u, (*args.add(1)).o) };
            state.last_input_serial = serial;
            if let Some(&win_id) = state.surface_to_win.get(&(surface as usize)) {
                state.update_keyboard_focus(win_id, opcode == 1);
            }
        }
        3 => {
            let (serial, time_ms, evdev_key, pressed) = unsafe {
                ((*args.add(0)).u, (*args.add(1)).u, (*args.add(2)).u, (*args.add(3)).u == WL_KEYBOARD_KEY_STATE_PRESSED)
            };
            (state.last_input_serial, state.last_time_ms, state.last_press_win) = (serial, time_ms, None);
            let kc = evdev_key.saturating_add(8).min(255) as u8;
            if let Some(focus_win) = state.keyboard_grab_win.or(state.keyboard_focus_win).or(state.pointer_surface_win) {
                let (mods, px, py) = (state.current_modifiers(), state.pointer_x.round() as i16, state.pointer_y.round() as i16);
                let event = X11InputEvent {
                    kind: if pressed { X11InputKind::KeyPress } else { X11InputKind::KeyRelease },
                    detail: kc, time_ms, root: ROOT_WINDOW_ID, window: focus_win, child: 0,
                    root_x: px, root_y: py, x: px, y: py, state: mods, same_screen: true,
                };
                let repeatable = pressed && match state.xkb_lib.as_ref() {
                    Some(xkb) if !state.xkb_keymap.is_null() => unsafe { (xkb.keymap_key_repeats)(state.xkb_keymap, u32::from(kc)) != 0 },
                    _ => matches!(kc, 10..=36 | 38..=49 | 51..=61 | 65 | 110..=117 | 119),
                };
                let sym = if repeatable && u32::from(mods) & (ACCEL_CONTROL | ACCEL_ALT) != 0 { state.key_symbol(kc, 0) } else { 0 };
                state.key_repeat.key(event, repeatable, sym, std::time::Instant::now());
                state.push_event(X11EventKind::Input(event));
            }
        }
        4 => {
            let (serial, dep, lat, lock, grp) = unsafe {
                ((*args.add(0)).u, (*args.add(1)).u, (*args.add(2)).u, (*args.add(3)).u, (*args.add(4)).u)
            };
            state.last_input_serial = serial;
            if let Some(xkb) = state.xkb_lib.as_ref() && !state.xkb_state.is_null() {
                unsafe { (xkb.state_update_mask)(state.xkb_state, dep, lat, lock, 0, 0, grp) };
                let mut mask = 0u16;
                for (bit, idx) in state.xkb_mod_indices.iter().enumerate().filter_map(|(b, i)| (*i).map(|i| (b, i))) {
                    if unsafe { (xkb.state_mod_index_is_active)(state.xkb_state, idx, XKB_STATE_MODS_EFFECTIVE) } > 0 {
                        mask |= 1u16 << bit;
                    }
                }
                state.keyboard_mods_mask = mask;
            } else {
                state.keyboard_mods_mask = ((dep | lat | lock) & 0xff) as u16;
            }
        }
        5 => state.key_repeat.configure(unsafe { (*args).i }, unsafe { (*args.add(1)).i }),
        _ => {}
    }
    0
}

unsafe extern "C" fn wl_data_device_dispatcher(
    imp: *const c_void, _target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    match opcode {
        WL_DATA_DEVICE_EVENT_DATA_OFFER => {
            let offer = unsafe { (*args.add(0)).o }.cast::<WlProxy>();
            if !offer.is_null() {
                state.offers.insert(
                    offer as usize,
                    ActiveOffer {
                        proxy: offer,
                        mimes: Vec::new(),
                        source_actions: 0,
                        dnd_action: 0,
                    },
                );
                unsafe { wl_add_disp(&state.wl, offer, wl_data_offer_dispatcher, imp) };
            }
        }
        WL_DATA_DEVICE_EVENT_ENTER => {
            let (serial, surface, x_fixed, y_fixed, offer) = unsafe {
                (
                    (*args.add(0)).u,
                    (*args.add(1)).o.cast::<WlProxy>(),
                    (*args.add(2)).f,
                    (*args.add(3)).f,
                    (*args.add(4)).o.cast::<WlProxy>(),
                )
            };
            if let Some(old_key) = state.dnd_offer.take()
                && old_key != (offer as usize)
                && state.selection_offer != Some(old_key)
                && let Some(old) = state.offers.remove(&old_key)
            {
                unsafe { state.wl.call_destroy(old.proxy, WL_DATA_OFFER_DESTROY) };
            }
            state.dnd_enter_serial = serial;
            state.dnd_dropped = false;
            let win_id = state.surface_to_win.get(&(surface as usize)).copied();
            state.dnd_surface_win = win_id;
            let (mimes, source_actions, selected_action) = if offer.is_null() {
                (Vec::new(), 0, 0)
            } else {
                let key = offer as usize;
                state.dnd_offer = Some(key);
                state
                    .offers
                    .get(&key)
                    .map(|o| (o.mimes.clone(), o.source_actions, o.dnd_action))
                    .unwrap_or_default()
            };
            if let Some(window_id) = win_id {
                state.dnd.emit(WaylandDndEvent::Enter {
                    window_id,
                    serial,
                    x: wl_fixed_to_f64(x_fixed),
                    y: wl_fixed_to_f64(y_fixed),
                    mimes,
                    source_actions,
                    selected_action,
                });
            }
        }
        WL_DATA_DEVICE_EVENT_LEAVE => {
            if let Some(window_id) = state.dnd_surface_win.take() {
                state.dnd.emit(WaylandDndEvent::Leave { window_id });
            }
            if !state.dnd_dropped
                && let Some(old_key) = state.dnd_offer.take()
                && state.selection_offer != Some(old_key)
                && let Some(old) = state.offers.remove(&old_key)
            {
                unsafe { state.wl.call_destroy(old.proxy, WL_DATA_OFFER_DESTROY) };
            }
        }
        WL_DATA_DEVICE_EVENT_MOTION => {
            let (time_ms, x_fixed, y_fixed) =
                unsafe { ((*args.add(0)).u, (*args.add(1)).f, (*args.add(2)).f) };
            state.last_time_ms = time_ms;
            if let Some(window_id) = state.dnd_surface_win {
                state.dnd.emit(WaylandDndEvent::Motion {
                    window_id,
                    time_ms,
                    x: wl_fixed_to_f64(x_fixed),
                    y: wl_fixed_to_f64(y_fixed),
                });
            }
        }
        WL_DATA_DEVICE_EVENT_DROP => {
            state.dnd_dropped = true;
            if let Some(window_id) = state.dnd_surface_win {
                state.dnd.emit(WaylandDndEvent::Drop { window_id });
            }
        }
        WL_DATA_DEVICE_EVENT_SELECTION => {
            let offer = unsafe { (*args.add(0)).o }.cast::<WlProxy>();
            if let Some(old_key) = state.selection_offer.take()
                && old_key != (offer as usize)
                && state.dnd_offer != Some(old_key)
                && let Some(old) = state.offers.remove(&old_key)
            {
                unsafe { state.wl.call_destroy(old.proxy, WL_DATA_OFFER_DESTROY) };
            }
            let mimes = if offer.is_null() {
                Vec::new()
            } else {
                let key = offer as usize;
                state.selection_offer = Some(key);
                state.offers.get(&key).map(|o| o.mimes.clone()).unwrap_or_default()
            };
            if let Ok(mut cb) = state.clipboard.inner.lock() {
                cb.offer_mimes = mimes;
                cb.offer_generation = cb.offer_generation.saturating_add(1);
            }
        }
        _ => {}
    }
    0
}

unsafe extern "C" fn wl_data_offer_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    let key = target as usize;
    match opcode {
        WL_DATA_OFFER_EVENT_OFFER => {
            let Some(mime) = cstr_owned(unsafe { (*args.add(0)).s }) else { return 0 };
            if let Some(offer) = state.offers.get_mut(&key) && !offer.mimes.contains(&mime) {
                offer.mimes.push(mime.clone());
            }
            if state.selection_offer == Some(key)
                && let Ok(mut cb) = state.clipboard.inner.lock()
                && !cb.offer_mimes.contains(&mime)
            {
                cb.offer_mimes.push(mime);
            }
        }
        WL_DATA_OFFER_EVENT_SOURCE_ACTIONS => {
            if let Some(offer) = state.offers.get_mut(&key) {
                offer.source_actions = unsafe { (*args.add(0)).u };
            }
        }
        WL_DATA_OFFER_EVENT_ACTION => {
            if let Some(offer) = state.offers.get_mut(&key) {
                offer.dnd_action = unsafe { (*args.add(0)).u };
            }
        }
        _ => {}
    }
    0
}

unsafe extern "C" fn wl_data_source_dispatcher(
    imp: *const c_void, target: *mut c_void, opcode: u32, _msg: *const WlMessage, args: *mut WlArgument,
) -> c_int {
    if imp.is_null() { return 0; }
    let state = unsafe { &mut *(imp as *mut WaylandState) };
    let is_drag = state.active_drag_source == target.cast();
    let is_selection = state.active_data_source == target.cast();
    match opcode {
        WL_DATA_SOURCE_EVENT_TARGET => {
            if is_drag {
                let mime = cstr_owned(unsafe { (*args.add(0)).s });
                state.dnd.emit(WaylandDndEvent::SourceTarget { mime });
            }
        }
        WL_DATA_SOURCE_EVENT_SEND => {
            let (mime_ptr, raw_fd) = unsafe { ((*args.add(0)).s, (*args.add(1)).h) };
            let Ok(owned_fd) = adopt_nonblocking_fd(raw_fd) else {
                if raw_fd >= 0 { unsafe { close(raw_fd) }; }
                return 0;
            };
            let Ok(write_stream) = AsyncPipeStream::from_owned_write_fd(owned_fd) else {
                return 0;
            };
            let Some(mime) = cstr_owned(mime_ptr) else {
                return 0;
            };
            if is_drag {
                let (generation, open, send_handler) = state
                    .dnd
                    .inner
                    .lock()
                    .map(|d| {
                        (
                            d.drag_generation,
                            d.source_stream_open.clone(),
                            d.source_send_handler.clone(),
                        )
                    })
                    .unwrap_or((0, None, None));
                if let Some(open) = open
                    && let Ok(reader) = open(&mime)
                {
                    state.pipe_scheduler.enqueue(generation, write_stream, reader);
                } else if let Some(handler) = send_handler {
                    handler(generation, mime, write_stream);
                }
            } else if is_selection {
                let (generation, stream_open, send_handler) = state
                    .clipboard
                    .inner
                    .lock()
                    .map(|cb| {
                        (
                            cb.local_generation,
                            cb.local_stream_open.clone(),
                            cb.local_send_handler.clone(),
                        )
                    })
                    .unwrap_or((0, None, None));
                if let Some(open) = stream_open {
                    if let Ok(reader) = open(&mime) {
                        state.pipe_scheduler.enqueue(generation, write_stream, reader);
                    }
                } else if let Some(handler) = send_handler {
                    handler(generation, mime, write_stream);
                }
            }
        }
        WL_DATA_SOURCE_EVENT_CANCELLED => {
            if is_drag {
                state.pipe_scheduler.cancel_generation(state.active_drag_generation);
                state.active_drag_generation = 0;
                unsafe {
                    wl_destroy_if(
                        &state.wl,
                        std::mem::replace(&mut state.active_drag_source, ptr::null_mut()),
                        WL_DATA_SOURCE_DESTROY,
                    );
                }
                state.dnd.emit(WaylandDndEvent::SourceCancelled);
            } else if is_selection {
                state
                    .pipe_scheduler
                    .cancel_generation(state.active_selection_generation);
                state.active_selection_generation = 0;
                unsafe {
                    wl_destroy_if(
                        &state.wl,
                        std::mem::replace(&mut state.active_data_source, ptr::null_mut()),
                        WL_DATA_SOURCE_DESTROY,
                    );
                }
                if let Ok(mut cb) = state.clipboard.inner.lock() {
                    cb.owns_selection = false;
                    cb.local_generation = cb.local_generation.saturating_add(1);
                }
            }
        }
        WL_DATA_SOURCE_EVENT_DND_DROP_PERFORMED => {
            if is_drag {
                state.dnd.emit(WaylandDndEvent::SourceDropPerformed);
            }
        }
        WL_DATA_SOURCE_EVENT_DND_FINISHED => {
            if is_drag {
                state.pipe_scheduler.cancel_generation(state.active_drag_generation);
                state.active_drag_generation = 0;
                unsafe {
                    wl_destroy_if(
                        &state.wl,
                        std::mem::replace(&mut state.active_drag_source, ptr::null_mut()),
                        WL_DATA_SOURCE_DESTROY,
                    );
                }
                state.dnd.emit(WaylandDndEvent::SourceFinished);
            }
        }
        WL_DATA_SOURCE_EVENT_ACTION => {
            if is_drag {
                let action = unsafe { (*args.add(0)).u };
                state.dnd.emit(WaylandDndEvent::SourceAction { action });
            }
        }
        _ => {}
    }
    0
}

pub(crate) struct WaylandConnection {
    state: Box<WaylandState>,
}
unsafe impl Send for WaylandConnection {}

impl Drop for WaylandConnection {
    fn drop(&mut self) {
        for id in self.state.windows.keys().copied().collect::<Vec<_>>() { self.state.destroy_surface_role(id); }
        let s = &mut *self.state;
        for cursor in s.cursors.values_mut() {
            if let CursorKind::Custom { slot, .. } = cursor && let Some(mut sl) = slot.take() { sl.destroy(&s.wl); }
        }
        unsafe {
            if let Some(clib) = s.cursor_lib.as_ref() && !s.cursor_theme.is_null() { (clib.theme_destroy)(s.cursor_theme); }
            if let Some(xkb) = s.xkb_lib.as_ref() {
                if !s.xkb_state.is_null() { (xkb.state_unref)(s.xkb_state); }
                if !s.xkb_keymap.is_null() { (xkb.keymap_unref)(s.xkb_keymap); }
                if !s.xkb_ctx.is_null() { (xkb.context_unref)(s.xkb_ctx); }
            }
            for (p, op) in [
                (s.cursor_surface, 0),
                (s.active_drag_source, WL_DATA_SOURCE_DESTROY),
                (s.active_data_source, WL_DATA_SOURCE_DESTROY),
                (s.data_device, WL_DATA_DEVICE_RELEASE),
                (s.pointer, 1),
                (s.keyboard, 0), (s.subcompositor, 0), (s.decoration_mgr, 0), (s.xdg_wm_base, 0),
            ] {
                wl_destroy_if(&s.wl, p, op);
            }
            if !s.display.is_null() { (s.wl.display_disconnect)(s.display); s.display = ptr::null_mut(); }
        }
    }
}

impl WaylandConnection {
    pub fn connect(
        display_name: Option<&str>,
        surfaces: WaylandSurfaceRegistry,
        clipboard: WaylandClipboardBridge,
        dnd: WaylandDndBridge,
    ) -> Result<Self, X11Error> {
        let wl = WaylandClientLib::load().map_err(|_| err_unsupported("libwayland-client.so.0 unavailable"))?;
        let cname = display_name.and_then(|s| (!s.is_empty()).then(|| CString::new(s).ok()).flatten());
        let display = unsafe { (wl.display_connect)(cname.as_ref().map_or(ptr::null(), |s| s.as_ptr())) };
        if display.is_null() { return Err(err_unsupported("wl_display_connect failed")); }
        let xkb_lib = XkbLib::load();
        let xkb_ctx = xkb_lib.as_ref().map_or(ptr::null_mut(), |lib| unsafe { (lib.context_new)(0) });
        let mut state = Box::new(WaylandState {
            wl, cursor_lib: WaylandCursorLib::load(), xkb_lib, xkb_ctx,
            xkb_keymap: ptr::null_mut(), xkb_state: ptr::null_mut(), xkb_mod_indices: [None; 8],
            display, registry: ptr::null_mut(), compositor: ptr::null_mut(), subcompositor: ptr::null_mut(),
            shm: ptr::null_mut(), seat: ptr::null_mut(), pointer: ptr::null_mut(), keyboard: ptr::null_mut(),
            xdg_wm_base: ptr::null_mut(), decoration_mgr: ptr::null_mut(), layer_shell: ptr::null_mut(),
            data_device_mgr: ptr::null_mut(), data_device: ptr::null_mut(), active_data_source: ptr::null_mut(),
            active_drag_source: ptr::null_mut(), active_drag_generation: 0, active_selection_generation: 0,
            cursor_surface: ptr::null_mut(), cursor_theme: ptr::null_mut(), cursor_theme_scale: 1,
            owner: OwnerId::new(), next_window_id: FIRST_WINDOW_ID, next_gc_id: 1, next_cursor_id: 1,
            next_seq: 1, closed: false, outputs: Vec::new(), windows: HashMap::new(),
            surface_to_win: HashMap::new(), xdg_surface_to_win: HashMap::new(),
            xdg_toplevel_to_win: HashMap::new(), xdg_popup_to_win: HashMap::new(),
            layer_surface_to_win: HashMap::new(), cursors: HashMap::new(),
            cursor_policy: X11CursorPolicy::default(), gcs: HashMap::new(),
            atoms_by_name: HashMap::new(), atoms_by_id: HashMap::new(), next_atom_id: FIRST_ATOM_ID,
            pointer_surface_win: None, pointer_hover_win: None, pointer_x: 0.0, pointer_y: 0.0,
            pointer_enter_serial: 0, pointer_presses: HashMap::new(), last_input_serial: 0, last_time_ms: 1,
            pointer_drag_target: None, pointer_buttons_mask: 0, keyboard_mods_mask: 0,
            key_repeat: KeyRepeat::default(), keyboard_focus_win: None, keyboard_grab_win: None,
            pointer_grab_win: None, last_press_win: None, active_cursor_id: None,
            axis_accum_v: 0.0, axis_accum_h: 0.0, axis_notches: [0; 2],
            offers: HashMap::new(), selection_offer: None, dnd_offer: None, dnd_surface_win: None,
            dnd_enter_serial: 0, dnd_dropped: false, pipe_scheduler: PriorityPipeScheduler::new(),
            pending_events: VecDeque::new(),
            surfaces, clipboard, dnd, output_watch: None, announced_outputs: Vec::new(), xdg_output_mgr: ptr::null_mut(),
        });
        state.seed_predefined_atoms();
        state.windows.insert(ROOT_WINDOW_ID, WindowEntry::new(
            ROOT_WINDOW_ID, 0, X11WindowGeometry { x: 0, y: 0, width: 1920, height: 1080 },
            X11EventMask::from_bits(0).expect("empty event mask"), false, false, false, true,
        ));
        let state_ptr: *mut WaylandState = &mut *state;
        unsafe {
            state.registry = wl_create_disp(&state.wl, display.cast(), 1, state.wl.wl_registry_interface,
                &mut [WlArgument::new_id()], wl_registry_dispatcher, state_ptr.cast());
            if state.registry.is_null() { return Err(err_unsupported("wl_display.get_registry failed")); }
            (state.wl.display_roundtrip)(display);
            if !state.data_device_mgr.is_null() && !state.seat.is_null() {
                state.data_device = wl_create_disp(
                    &state.wl,
                    state.data_device_mgr,
                    WL_DATA_DEVICE_MANAGER_GET_DATA_DEVICE,
                    state.wl.wl_data_device_interface,
                    &mut [WlArgument::new_id(), WlArgument::obj(state.seat.cast())],
                    wl_data_device_dispatcher,
                    state_ptr.cast(),
                );
            }
            (state.wl.display_roundtrip)(display);
            (state.wl.display_roundtrip)(display);
        }
        let (sw, sh, _, _) = state.screen_dimensions();
        if let Some(root) = state.windows.get_mut(&ROOT_WINDOW_ID) {
            (root.geometry.width, root.geometry.height) = (sw, sh);
        }
        state.surfaces.set_server_decorations(!state.decoration_mgr.is_null());
        if state.compositor.is_null() || state.xdg_wm_base.is_null() {
            return Err(err_unsupported("Wayland compositor missing wl_compositor or xdg_wm_base"));
        }
        Ok(Self { state })
    }

    pub fn setup(&self) -> X11Setup { self.state.build_x11_setup() }

    pub fn is_closed(&self) -> bool {
        self.state.closed || self.state.display.is_null()
            || unsafe { (self.state.wl.display_get_error)(self.state.display) != 0 }
    }

    pub(crate) fn display_fd(&self) -> Option<c_int> {
        if self.state.closed || self.state.display.is_null() {
            return None;
        }
        let fd = unsafe { (self.state.wl.display_get_fd)(self.state.display) };
        (fd >= 0).then_some(fd)
    }

    pub(crate) fn next_wait_timeout(&self) -> Option<std::time::Duration> {
        if self.state.pipe_scheduler.active_count() > 0 {
            return Some(std::time::Duration::from_millis(1));
        }
        self.state
            .key_repeat
            .held
            .map(|(_, _, next)| next.saturating_duration_since(std::time::Instant::now()))
    }

    fn drain_display_once(wl: &WaylandClientLib, disp: *mut WlDisplay, closed: &mut bool) -> usize {
        if *closed || disp.is_null() {
            return 0;
        }
        let mut drained = 0usize;
        unsafe {
            let _ = (wl.display_flush)(disp);
            while (wl.display_prepare_read)(disp) != 0 {
                let n = (wl.display_dispatch_pending)(disp);
                if n < 0 {
                    *closed = true;
                    return drained;
                }
                drained += n as usize;
            }
            let mut pfd = PollFd { fd: (wl.display_get_fd)(disp), events: POLLIN, revents: 0 };
            if poll(&mut pfd, 1, 0) > 0 && (pfd.revents & POLLIN) != 0 {
                if (wl.display_read_events)(disp) < 0 {
                    *closed = true;
                    return drained;
                }
                let n = (wl.display_dispatch_pending)(disp);
                if n < 0 {
                    *closed = true;
                    return drained;
                }
                drained += (n as usize).max(1);
            } else {
                (wl.display_cancel_read)(disp);
            }
        }
        drained
    }

    pub(crate) fn pump_wayland_nonblocking(&mut self) {
        if self.is_closed() { self.state.closed = true; return; }

        // Priority 1: Always drain wl_display queue completely before any bridge or pipe work.
        for _ in 0..WAYLAND_MAX_DRAIN_PASSES {
            if Self::drain_display_once(&self.state.wl, self.state.display, &mut self.state.closed) == 0 {
                break;
            }
            if self.state.closed { return; }
        }

        // Priority 2: Process non-blocking clipboard and DnD control operations.
        let state_ptr: *mut WaylandState = &mut *self.state;
        self.state.process_clipboard_bridge(state_ptr);
        self.state.process_dnd_bridge(state_ptr);

        // Priority 3: Advance background O_NONBLOCK pipe transfers, yielding back to wl_display.
        if self.state.pipe_scheduler.active_count() > 0 && !self.state.closed {
            let wl = &self.state.wl;
            let disp = self.state.display;
            let closed = &mut self.state.closed;
            let _ = self.state.pipe_scheduler.pump_step_with_priority(
                || Self::drain_display_once(wl, disp, closed),
                WAYLAND_PIPE_CHUNKS_PER_TURN,
            );
            if self.state.closed { return; }
        } else {
            let _ = Self::drain_display_once(&self.state.wl, self.state.display, &mut self.state.closed);
            if self.state.closed { return; }
        }

        let focus = self.state.keyboard_grab_win.or(self.state.keyboard_focus_win);
        let mods = self.state.current_modifiers();
        if let Some(event) = self.state.key_repeat.due(std::time::Instant::now(), focus, mods) {
            self.state.push_event(X11EventKind::Input(event));
        }
        if self.state.surfaces.in_frame() { return; }
        let mut committed = false;
        let state = &mut *self.state;
        for (&id, entry) in &mut state.windows {
            if let Some(role) = &mut entry.role && entry.mapped && role.configured && !state.surfaces.is_gpu_bound(id) {
                if role.shm.retry_pending(&state.wl, state.shm, role.wl_surface, role.scale).unwrap_or(false) {
                    committed = true;
                }
                if let Some(shadow) = role.shadow.as_mut() && shadow.retry(&state.wl, state.shm) {
                    committed = true;
                }
            }
        }
        if committed && !state.display.is_null() {
            unsafe { let _ = (state.wl.display_flush)(state.display); }
        }
    }

    pub(crate) fn drain_observed_events(&mut self) -> Vec<X11ObservedMessage> {
        self.pump_wayland_nonblocking();
        self.state
            .pending_events
            .drain(..)
            .map(X11ObservedMessage::unqualified_event)
            .collect()
    }

    pub fn execute(&mut self, operation: X11Operation) -> (Result<X11OperationResult, X11WorkerError>, bool) {
        self.pump_wayland_nonblocking();
        let res = self.run_op(operation);
        if !self.state.display.is_null() { unsafe { let _ = (self.state.wl.display_flush)(self.state.display); } }
        let terminal = self.is_closed();
        (res.map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("x11 worker: connection: {:?}", Arc::new(e)))), terminal)
    }

    fn alloc_window(
        &mut self, parent: u32, geometry: X11WindowGeometry, events: X11EventMask,
        input_only: bool, override_redirect: bool, alpha: bool,
    ) -> Result<(X11Window, X11Request), X11Error> {
        let id = self.state.next_window_id;
        self.state.next_window_id = self.state.next_window_id.saturating_add(1);
        self.state.windows.insert(id, WindowEntry::new(id, parent, geometry, events, input_only, override_redirect, alpha, false));
        if let Some(p) = self.state.windows.get_mut(&parent) { p.children.push(id); }
        if parent == ROOT_WINDOW_ID && !input_only && !override_redirect {
            let state_ptr: *mut WaylandState = &mut *self.state;
            self.state.create_surface_role(id, override_redirect, geometry, state_ptr)?;
        }
        let req = self.state.next_request(1);
        Ok((X11Window::from_parts(self.state.owner, id), req))
    }

    fn run_op(&mut self, op: X11Operation) -> Result<X11OperationResult, X11Error> {
        use X11Operation as O;
        use X11OperationResult as R;
        let owner = self.state.owner;
        match op {
            O::ConfigureCursorPolicy(current) => Ok(R::CursorPolicyChanged {
                previous: std::mem::replace(&mut self.state.cursor_policy, current), current,
            }),
            O::QueryCursorCapabilities => Ok(R::CursorCapabilities(X11CursorCapabilities {
                policy: self.state.cursor_policy, argb: true, animation: false,
            })),
            O::CreateCursor(image) => Ok(R::CursorCreated(X11CursorLease::from_parts(owner, self.state.insert_custom_cursor(&image)))),
            O::CreateGlyphCursor(glyph) => {
                let id = self.state.next_cursor_id;
                self.state.next_cursor_id += 1;
                self.state.cursors.insert(id, CursorKind::Named(x11_glyph_to_cursor_name(glyph).to_owned()));
                Ok(R::CursorCreated(X11CursorLease::from_parts(owner, id)))
            }
            O::CreateAnimatedCursor(frames) => {
                let id = if let Some(first) = frames.first() {
                    self.state.insert_custom_cursor(&first.image)
                } else {
                    let id = self.state.next_cursor_id;
                    self.state.next_cursor_id += 1;
                    self.state.cursors.insert(id, CursorKind::Named("left_ptr".to_owned()));
                    id
                };
                Ok(R::CursorCreated(X11CursorLease::from_parts(owner, id)))
            }
            O::RetireCursor(lease) => {
                if let Some(CursorKind::Custom { mut slot, .. }) = self.state.cursors.remove(&lease.id())
                    && let Some(mut s) = slot.take()
                {
                    s.destroy(&self.state.wl);
                }
                Ok(R::CursorRetired)
            }
            O::ReplaceCursor { .. } => Ok(R::CursorReplaced(false)),
            O::InstallOwnedCursor { window, cursor } => {
                let cid = cursor.map(X11CursorLease::id);
                if let Some(entry) = self.state.windows.get_mut(&window.id()) { entry.cursor = cid; }
                if self.state.pointer_hover_win == Some(window.id()) { self.state.apply_wayland_cursor(cid); }
                Ok(R::CursorInstalled)
            }
            O::QueryInputDevices | O::GrabInputDevice { .. } | O::UngrabCurrentInputDevice { .. }
            | O::QueryInputDetails(_) | O::QueryInputTool { .. } | O::QueryInputPointer { .. }
            | O::WarpInputPointer { .. } | O::AcquireDragGrab { .. } | O::RetireDragGrab(_)
            | O::ChangeDragCursor { .. } => Err(err_unsupported("XInput2/X11 drag-grab not applicable on Wayland")),
            O::GrabPointerWithCursor { window, .. } | O::GrabPointerWithCursorConfined { window, .. } => {
                self.state.pointer_grab_win = Some(window.id());
                if !self.state.seat.is_null() && self.state.last_input_serial != 0
                    && let Some(role) = self.state.windows.get_mut(&window.id()).and_then(|w| w.role.as_mut())
                    && !role.configured && !role.grabbed && !role.xdg_popup.is_null()
                {
                    role.grabbed = true;
                    unsafe {
                        self.state.wl.call(role.xdg_popup, 1, &mut [
                            WlArgument::obj(self.state.seat.cast()), WlArgument::uint(self.state.last_input_serial),
                        ]);
                    }
                }
                Ok(R::PointerCursorGrab(X11CoreGrabObservation {
                    window, pointer: true, status: X11CoreGrabStatus::Success, request: self.state.next_request(26),
                }))
            }
            O::WindowHint { window, operation } => {
                use crate::x11::X11WindowHintOperation::{Delete, Replace};
                match &operation {
                    Replace { name, data, .. } if name.as_bytes() == b"_NET_WM_NAME" => {
                        if let Ok(title) = std::str::from_utf8(data.encoded()) { self.state.set_toplevel_title(window.id(), title); }
                        return Ok(R::WindowHintSet);
                    }
                    Delete { name } if name.as_bytes() == b"_NET_WM_NAME" => {
                        self.state.set_toplevel_title(window.id(), "");
                        return Ok(R::WindowHintSet);
                    }
                    _ => {}
                }
                let dock = self.state.intern_atom_bytes(b"_NET_WM_WINDOW_TYPE_DOCK").to_le_bytes();
                let menus = [&b"_NET_WM_WINDOW_TYPE_POPUP_MENU"[..], b"_NET_WM_WINDOW_TYPE_DROPDOWN_MENU", b"_NET_WM_WINDOW_TYPE_MENU"]
                    .map(|n| self.state.intern_atom_bytes(n).to_le_bytes());
                if let Replace { name, data, .. } = &operation {
                    match name.as_bytes() {
                        b"_NET_WM_WINDOW_TYPE" => {
                            let head = data.encoded().get(..4);
                            if let Some(entry) = self.state.windows.get_mut(&window.id()) {
                                entry.menu = head.is_some_and(|w| menus.iter().any(|m| m == w));
                            }
                            if head == Some(dock.as_slice()) {
                                let state_ptr: *mut WaylandState = &mut *self.state;
                                self.state.make_layer_role(window.id(), state_ptr);
                            }
                        }
                        b"_NET_WM_STATE" => self.state.request_states(window.id(), data.encoded()),
                        _ => {}
                    }
                }
                let parent = match operation {
                    Replace { name, data, .. } if name.as_bytes() == b"WM_TRANSIENT_FOR" => {
                        Some(data.encoded().try_into().ok().map(u32::from_le_bytes))
                    }
                    Delete { name } if name.as_bytes() == b"WM_TRANSIENT_FOR" => Some(None),
                    _ => None,
                };
                if let Some(parent) = parent
                    && let Some(entry) = self.state.windows.get_mut(&window.id())
                    && entry.transient_for != parent
                {
                    entry.transient_for = parent;
                    self.state.sync_toplevel_parent(window.id());
                }
                Ok(R::WindowHintSet)
            }
            O::Desktop(d_op) => self.run_desktop_op(d_op).map(R::Desktop),
            O::WindowCore { window, operation } => self.run_window_core(window, operation).map(R::WindowCore),
            O::Create { geometry, events } => {
                let (window, request) = self.alloc_window(ROOT_WINDOW_ID, geometry, events, false, false, false)?;
                Ok(R::Created { window, request, screen: self.state.build_x11_setup().screens[0] })
            }
            O::CreateOutput { parent, geometry, events, override_redirect } => {
                let (window, request) = self.alloc_window(parent.id(), geometry, events, false, override_redirect, false)?;
                Ok(R::Created { window, request, screen: self.state.build_x11_setup().screens[0] })
            }
            O::CreateOutputWithVisual { parent, geometry, events, visual, override_redirect } => {
                let (window, request) = self.alloc_window(parent.id(), geometry, events, false, override_redirect, visual.depth == 32)?;
                Ok(R::Created { window, request, screen: self.state.build_x11_setup().screens[0] })
            }
            O::CreateChildOutput { parent, geometry, events } => {
                let (window, request) = self.alloc_window(parent.id(), geometry, events, false, false, false)?;
                Ok(R::ChildWindowCreated { window, request })
            }
            O::CreateChildInput { parent, geometry, events } => {
                let (window, request) = self.alloc_window(parent.id(), geometry, events, true, false, false)?;
                Ok(R::ChildWindowCreated { window, request })
            }
            O::CreateInput { parent, geometry, events, override_redirect } => {
                let (window, request) = self.alloc_window(parent.id(), geometry, events, true, override_redirect, false)?;
                Ok(R::InputWindowCreated { window, request })
            }
            O::Map(window) => {
                let id = window.id();
                if let Some(geometry) = self.state.windows.get(&id)
                    .filter(|e| e.parent == ROOT_WINDOW_ID && e.override_redirect && !e.input_only && e.role.is_none())
                    .map(|e| e.geometry)
                {
                    let state_ptr: *mut WaylandState = &mut *self.state;
                    self.state.create_surface_role(id, true, geometry, state_ptr)?;
                }
                let moved = self.state.windows.get(&id).and_then(|e| {
                    let role = e.role.as_ref().filter(|r| !r.layer_surface.is_null() && !r.configured)?;
                    (self.state.output_for(e.geometry)?.0 != role.layer_output).then_some(())
                });
                if moved.is_some() {
                    let state_ptr: *mut WaylandState = &mut *self.state;
                    self.state.make_layer_role(id, state_ptr);
                }
                self.state.place_layer(id);
                if !self.state.seat.is_null() && self.state.last_input_serial != 0
                    && self.state.windows.get(&id).filter(|e| e.menu).and_then(|e| e.role.as_ref())
                        .is_some_and(|r| r.layer_parent.is_some() && !r.configured && !r.grabbed)
                {
                    self.state.dismiss_other_menus(id);
                    self.state.grab_keyboard(id);
                    let (seat, serial) = (self.state.seat, self.state.last_input_serial);
                    if let Some(role) = self.state.windows.get_mut(&id).and_then(|e| e.role.as_mut()).filter(|r| !r.xdg_popup.is_null()) {
                        role.grabbed = true;
                        unsafe { self.state.wl.call(role.xdg_popup, 1, &mut [WlArgument::obj(seat.cast()), WlArgument::uint(serial)]); }
                    }
                }
                if let Some(entry) = self.state.windows.get(&id) && !entry.mapped
                    && let Some(role) = &entry.role && role.configured && !role.xdg_toplevel.is_null()
                {
                    role.publish_title(&self.state.wl);
                    role.publish_app_id(&self.state.wl);
                    self.state.sync_toplevel_parent(id);
                }
                let (mut needs_commit, mut override_redirect, mut was_configured) = (ptr::null_mut(), false, false);
                if let Some(entry) = self.state.windows.get_mut(&id) {
                    entry.mapped = true;
                    override_redirect = entry.override_redirect;
                    if let Some(role) = entry.role.as_ref() {
                        (needs_commit, was_configured) = (role.wl_surface, role.configured);
                    }
                }
                if !needs_commit.is_null() {
                    self.state.apply_surface_scale_and_geometry(id, was_configured);
                    self.state.sync_shadow(id);
                    unsafe {
                        self.state.wl.call(needs_commit, 6, &mut []);
                        let _ = (self.state.wl.display_roundtrip)(self.state.display);
                    }
                }
                let (geom, now_configured) = self.state.windows.get(&id)
                    .map(|e| (e.geometry, e.role.as_ref().is_some_and(|r| r.configured)))
                    .unwrap_or((X11WindowGeometry { x: 0, y: 0, width: 1, height: 1 }, false));
                self.state.push_event(X11EventKind::Map { event_window: id, window: id, override_redirect });
                if !needs_commit.is_null() && (was_configured || !now_configured) {
                    self.state.push_event(X11EventKind::Expose {
                        window: id, x: 0, y: 0, width: geom.width, height: geom.height, remaining: 0,
                    });
                }
                Ok(R::Mapped(self.state.next_request(8)))
            }
            O::Configure { window, geometry } => {
                let id = window.id();
                let (mut sync_surface, mut set_geom, mut moved) = (false, false, false);
                if let Some(entry) = self.state.windows.get_mut(&id) {
                    moved = entry.geometry != geometry;
                    entry.geometry = geometry;
                    if let Some(role) = entry.role.as_ref() { (sync_surface, set_geom) = (true, role.configured); }
                }
                if moved { self.state.place_popup(id); }
                if sync_surface {
                    self.state.apply_surface_scale_and_geometry(id, set_geom);
                    self.state.sync_shadow(id);
                    self.state.commit_layer(id);
                }
                Ok(R::Configured(self.state.next_request(12)))
            }
            O::Destroy(window) => {
                let id = window.id();
                self.state.destroy_surface_role(id);
                if let Some(entry) = self.state.windows.remove(&id)
                    && let Some(parent) = self.state.windows.get_mut(&entry.parent)
                {
                    parent.children.retain(|&c| c != id);
                }
                Ok(R::Destroyed(self.state.next_request(4)))
            }
            O::Synchronize => {
                unsafe { let _ = (self.state.wl.display_roundtrip)(self.state.display); }
                Ok(R::Synchronized(X11SyncReport { request: self.state.next_request(43), errors: Vec::new(), omitted: 0 }))
            }
            O::RequestSerialSnapshot => Ok(R::RequestSerial(X11RequestSerial::from_parts(owner, self.state.next_seq))),
            O::ReadImage { window, rectangle } => {
                let (w, h) = (u32::from(rectangle.width).max(1), u32::from(rectangle.height).max(1));
                let dims = PixelDimensions::new(w, h).map_err(|_| err_invalid("readback dimensions"))?;
                let mut surf = CpuSurface::new(dims, RgbaPixel::BLACK).map_err(|_| err_invalid("readback surface"))?;
                if let Some((anc_id, ox, oy)) = self.state.surface_ancestor_and_offset(window.id())
                    && let Some(role) = self.state.windows.get(&anc_id).and_then(|e| e.role.as_ref())
                {
                    let (bw, bh, pixels) = role.shm.backing_pixels();
                    if bw > 0 && bh > 0 && !pixels.is_empty() {
                        for row in 0..h {
                            let sy = oy + i32::from(rectangle.y) + row as i32;
                            if sy < 0 || sy >= bh as i32 { continue; }
                            for col in 0..w {
                                let sx = ox + i32::from(rectangle.x) + col as i32;
                                if sx >= 0 && sx < bw as i32
                                    && let Some(&px) = pixels.get((sy as usize) * (bw as usize) + sx as usize)
                                {
                                    let _ = surf.set_pixel(col, row, px);
                                }
                            }
                        }
                    }
                }
                Ok(R::ImageReadback(Box::new(Ok(surf))))
            }
            O::SetInputFocus { destination, .. } => {
                self.state.keyboard_focus_win = match destination {
                    X11FocusDestination::Owned(w) => Some(w.id()),
                    X11FocusDestination::Peer(w) => Some(w.id()),
                    X11FocusDestination::None | X11FocusDestination::PointerRoot => None,
                };
                Ok(R::InputFocusSent(self.state.next_request(42)))
            }
            O::GetInputFocus => Ok(R::InputFocusObserved(X11FocusState {
                focus: self.state.keyboard_focus_win.map_or(X11ObservedFocus::PointerRoot, |id| {
                    X11ObservedFocus::Window(X11PeerWindow::from_parts(owner, id))
                }),
                revert_to: X11FocusRevert::Parent,
            })),
            O::ReadNextMessage => self.state.pending_events.pop_front().map(|e| R::Message(X11ServerMessage::Event(e))).ok_or_else(would_block),
            O::ReadObservedMessage => self.state.pending_events.pop_front().map(|e| R::ObservedMessage(X11ObservedMessage::unqualified_event(e))).ok_or_else(would_block),
            O::PollMessages { maximum } => self.state.poll_events(maximum, X11ServerMessage::Event).map(R::MessagesPolled),
            O::PollObservedMessages { maximum } => self.state.poll_events(maximum, X11ObservedMessage::unqualified_event).map(R::ObservedMessagesPolled),
            O::KeyboardMapping => {
                let range = X11KeyboardRange::from_setup(&self.state.build_x11_setup()).map_err(|_| err_invalid("keyboard range"))?;
                let req = X11KeyboardMappingRequest::all(range).map_err(|_| err_invalid("keyboard request"))?;
                Ok(R::KeyboardMapped(self.state.build_core_keymap(req)))
            }
            O::GetKeyboardMapping(req) => Ok(R::KeyboardMapped(self.state.build_core_keymap(req))),
            O::ModifierMapping => {
                let range = X11KeyboardRange::from_setup(&self.state.build_x11_setup()).map_err(|_| err_invalid("modifier range"))?;
                Ok(R::ModifiersMapped(self.state.build_modifier_map(X11ModifierMappingRequest::new(range))))
            }
            O::GetModifierMapping(req) => Ok(R::ModifiersMapped(self.state.build_modifier_map(req))),
            O::QueryGpuProtocol { .. } | O::QueryDri3Modifiers { .. } | O::SelectPresentEvents { .. }
            | O::DeselectPresentEvents(_) | O::QueryPresentCapabilities(_) | O::NotifyPresentMsc { .. } => {
                Err(err_unsupported("X11 DRI3/Present extensions not applicable on Wayland"))
            }
            O::DiscoverOutputs(_) | O::DiscoverOutputsOnScreen { .. } => Ok(R::OutputsDiscovered(self.state.build_output_snapshot())),
            O::SetOutputScale { .. } | O::ClearOutputScale(_) => Ok(R::OutputScaleSet),
            O::ObserveDesktopSettings { .. } => Ok(R::DesktopSettings(self.state.build_desktop_settings())),
            O::WatchOutputs => {
                let watch = X11OutputWatch::from_parts(owner, ROOT_WINDOW_ID, 0);
                self.state.output_watch = Some(watch);
                Ok(R::OutputWatchInstalled(watch))
            }
            O::UnwatchOutputs(_) => { self.state.output_watch = None; Ok(R::OutputWatchRemoved) }
            O::CurrentOutputWatch => Ok(R::OutputWatchCurrent(self.state.output_watch)),
            O::ObserveOutputEvent { event, .. } => Ok(R::OutputEventObserved { event, current: false }),
            O::ReadScreenIccProfile => Ok(R::ScreenIccProfileRead(crate::x11::X11ScreenIccState::Absent)),
            O::SubscribeScreenIccProfile | O::UnsubscribeScreenIccProfile(_) | O::ObserveScreenIccEvent { .. } => {
                Err(err_unsupported("X11 ICC property watch not used on Wayland"))
            }
            O::CurrentScreenIccSubscription => Ok(R::ScreenIccSubscriptionCurrent(None)),
            O::InternAtom { name, only_if_exists } => {
                let id = if only_if_exists { self.state.atoms_by_name.get(name.as_bytes()).copied() }
                    else { Some(self.state.intern_atom_bytes(name.as_bytes())) };
                Ok(R::AtomInterned(id.map(|id| X11Atom::from_parts(owner, id))))
            }
            O::AtomNameId(id) => Ok(R::AtomName(self.state.atoms_by_id.get(&id)
                .and_then(|b| X11AtomName::new(b.clone()).ok())
                .unwrap_or_else(|| X11AtomName::new(b"UNKNOWN".to_vec()).unwrap()))),
            O::ChangeProperty { .. } => Ok(R::PropertyChanged(self.state.next_request(18))),
            O::SetTitle { window, title } => { self.state.set_toplevel_title(window.id(), title.as_str()); Ok(R::TitleSet) }
            O::SetWindowClass { window, class } => {
                if let Some(role) = self.state.windows.get_mut(&window.id()).and_then(|e| e.role.as_mut()) {
                    let (inst, cls) = class.components();
                    let id = if cls.is_empty() { inst } else { cls };
                    if let Ok(app_id) = CString::new(String::from_utf8_lossy(id).as_ref()) {
                        role.app_id = app_id;
                        role.publish_app_id(&self.state.wl);
                    }
                }
                Ok(R::WindowClassSet(self.state.next_request(18)))
            }
            O::RegisterDeleteWindow(_) => Ok(R::DeleteWindowRegistered(self.state.next_request(18))),
            O::DeleteWindowMessage(window) => {
                self.state.push_event(X11EventKind::CloseRequested { window, time_ms: self.state.last_time_ms });
                Ok(R::DeleteWindowSent(self.state.next_request(25)))
            }
            O::ConfigureWmInputModel { .. } => Ok(R::WmInputModelSet),
            O::ConfigureClientDecoration { .. } => Ok(R::ClientDecorationSet(self.state.next_request(18))),
            O::ConfigureCloseButton { .. } => Ok(R::CloseButtonSet(self.state.next_request(18))),
            O::ConfigureAcceptFocus { .. } => Ok(R::AcceptFocusSet(self.state.next_request(18))),
            O::SetNormalSizeHints { window, hints } => {
                if let Some(role) = self.state.windows.get_mut(&window.id()).and_then(|e| e.role.as_mut())
                    && !role.xdg_toplevel.is_null()
                {
                    let scale = role.scale.max(1);
                    if let Some(min) = hints.minimum() {
                        let (mw, mh) = ((min.width() as i32 / scale).max(0), (min.height() as i32 / scale).max(0));
                        role.min_size = (mw, mh);
                        unsafe { self.state.wl.call(role.xdg_toplevel, 8, &mut [WlArgument::int(mw), WlArgument::int(mh)]); }
                    }
                    if let Some(max) = hints.maximum() {
                        let (mw, mh) = ((max.width() as i32 / scale).max(0), (max.height() as i32 / scale).max(0));
                        role.max_size = (mw, mh);
                        unsafe { self.state.wl.call(role.xdg_toplevel, 7, &mut [WlArgument::int(mw), WlArgument::int(mh)]); }
                    }
                }
                Ok(R::NormalSizeHintsSet(self.state.next_request(18)))
            }
            O::RequestWindowControl { window, action } => {
                if let Some(role) = self.state.windows.get(&window.id()).and_then(|e| e.role.as_ref())
                    && !role.xdg_toplevel.is_null()
                {
                    let wl = &self.state.wl;
                    unsafe {
                        match action {
                            X11WindowControl::State { state: X11WmStateHint::MaximizedHorizontal | X11WmStateHint::MaximizedVertical, enabled } => {
                                wl.call(role.xdg_toplevel, if enabled { 9 } else { 10 }, &mut []);
                            }
                            X11WindowControl::State { state: X11WmStateHint::Fullscreen, enabled } => {
                                if enabled { wl.call(role.xdg_toplevel, 11, &mut [WlArgument::obj(ptr::null_mut())]); }
                                else { wl.call(role.xdg_toplevel, 12, &mut []); }
                            }
                            X11WindowControl::Maximize => wl.call(role.xdg_toplevel, 9, &mut []),
                            X11WindowControl::Restore => wl.call(role.xdg_toplevel, 10, &mut []),
                            X11WindowControl::Minimize => wl.call(role.xdg_toplevel, 13, &mut []),
                            X11WindowControl::Move { button, time, .. } | X11WindowControl::Resize { button, time, .. } => {
                                if let Some(&(id, press_time, serial)) = self.state.pointer_presses.get(&button)
                                    && id == window.id() && !self.state.seat.is_null()
                                    && (time.value() == 0 || time.value() == press_time)
                                {
                                    let mut args = [WlArgument::obj(self.state.seat.cast()), WlArgument::uint(serial), WlArgument::uint(0)];
                                    if let X11WindowControl::Resize { direction, .. } = action {
                                        args[2] = WlArgument::uint(resize_edge_to_xdg(direction));
                                        wl.call(role.xdg_toplevel, 6, &mut args);
                                    } else {
                                        wl.call(role.xdg_toplevel, 5, &mut args[..2]);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Ok(R::WindowControlSent(true))
            }
            O::CreateGraphicsContext(window) => {
                let id = self.state.next_gc_id;
                self.state.next_gc_id += 1;
                self.state.gcs.insert(id, window.id());
                let depth = self.state.windows.get(&window.id()).map_or(24, |w| if w.alpha { 32 } else { 24 });
                Ok(R::GraphicsContextCreated {
                    context: X11GraphicsContext::from_parts(owner, id, ROOT_WINDOW_ID, depth),
                    request: self.state.next_request(55),
                })
            }
            O::FreeGraphicsContext(gc) => { self.state.gcs.remove(&gc.id()); Ok(R::GraphicsContextFreed(self.state.next_request(60))) }
            O::UploadSurface { window, surface, position, .. } => {
                if self.state.shm.is_null() { return Err(err_unsupported("Wayland wl_shm unavailable")); }
                let (anc_id, ox, oy, cx0, cy0, cx1, cy1) = self.state
                    .surface_ancestor_clip_rect(window.id())
                    .ok_or_else(|| err_invalid("unknown Wayland window"))?;
                // Protocol invariant: never attach a wl_shm buffer to a wl_surface owned by a GPU swapchain.
                if self.state.surfaces.is_gpu_bound(anc_id) { return Ok(R::SurfaceUploaded(None)); }
                let src_dims = surface.dimensions();
                let (dst_x, dst_y) = (ox + i32::from(position.x), oy + i32::from(position.y));
                let (ix0, iy0) = (dst_x.max(cx0), dst_y.max(cy0));
                let (ix1, iy1) = ((dst_x + src_dims.width() as i32).min(cx1), (dst_y + src_dims.height() as i32).min(cy1));
                if ix1 <= ix0 || iy1 <= iy0 { return Ok(R::SurfaceUploaded(None)); }
                let (clipped_w, clipped_h, full_src) = ((ix1 - ix0) as u32, (iy1 - iy0) as u32, surface.pixels());
                let clipped_buf;
                let (upload_pixels, upload_w, upload_h, upload_x, upload_y) =
                    if ix0 == dst_x && iy0 == dst_y && clipped_w == src_dims.width() && clipped_h == src_dims.height() {
                        (full_src, src_dims.width(), src_dims.height(), dst_x, dst_y)
                    } else {
                        let (sx0, sy0, stride) = ((ix0 - dst_x) as usize, (iy0 - dst_y) as usize, src_dims.width() as usize);
                        let mut cropped = Vec::with_capacity((clipped_w * clipped_h) as usize);
                        for row in 0..(clipped_h as usize) {
                            let start = (sy0 + row) * stride + sx0;
                            cropped.extend_from_slice(&full_src[start..start + clipped_w as usize]);
                        }
                        clipped_buf = cropped;
                        (clipped_buf.as_slice(), clipped_w, clipped_h, ix0, iy0)
                    };
                let (shm_proxy, s) = (self.state.shm, &mut *self.state);
                let entry = s.windows.get_mut(&anc_id).ok_or_else(|| err_invalid("unknown Wayland ancestor"))?;
                let (win_w, win_h) = (u32::from(entry.geometry.width).max(1), u32::from(entry.geometry.height).max(1));
                let alpha = entry.alpha || entry.override_redirect || s.surfaces.has_shadow(anc_id);
                let role = entry.role.as_mut().ok_or_else(|| err_invalid("Wayland window has no surface role"))?;
                role.shm.present_rect(
                    &s.wl, shm_proxy, role.wl_surface, win_w, win_h, role.scale, alpha,
                    !role.configured || s.surfaces.in_frame(), window.id() != anc_id && !entry.override_redirect,
                    upload_pixels, upload_w, upload_h, upload_x, upload_y,
                ).map_err(|_| err_unsupported("wl_shm surface presentation failed"))?;
                Ok(R::SurfaceUploaded(Some(self.state.next_request(72))))
            }
        }
    }

    fn run_desktop_op(&mut self, op: X11DesktopOperation) -> Result<X11DesktopResult, X11Error> {
        use X11DesktopOperation as DO;
        use X11DesktopResult as D;
        let owner = self.state.owner;
        let root = X11PeerWindow::from_parts(owner, ROOT_WINDOW_ID);
        match op {
            DO::Setup => Ok(D::Setup { setup: self.state.build_x11_setup(), selected_screen: 0, roots: vec![root] }),
            DO::Flush => { unsafe { let _ = (self.state.wl.display_flush)(self.state.display); } Ok(D::Flushed) }
            DO::PeerWindow { id } => Ok(D::PeerWindow(X11PeerWindow::from_parts(owner, id))),
            DO::RootGeometry { .. } => {
                let (w, h, _, _) = self.state.screen_dimensions();
                Ok(D::Geometry(X11GeometryObservation {
                    window: root, request: self.state.next_request(14), root, depth: 24,
                    geometry: X11WindowGeometry { x: 0, y: 0, width: w, height: h }, border_width: 0,
                }))
            }
            DO::PeerGeometry { window } => Ok(D::Geometry(self.state.geometry_obs(window, window.id()))),
            DO::RootTree { .. } => Ok(D::Tree(self.state.tree_obs(root, ROOT_WINDOW_ID))),
            DO::PeerTree { window } => Ok(D::Tree(self.state.tree_obs(window, window.id()))),
            DO::PeerAttributes { window } => Ok(D::Attributes(self.state.attributes_obs(window, window.id()))),
            DO::RootPointer { .. } | DO::PeerPointer { .. } => {
                let (px, py) = self.state.pointer_pixels();
                let (ox, oy) = self.state.pointer_surface_win.map_or((0, 0), |w| self.state.root_origin(w));
                let pos = ((px + ox) as i16, (py + oy) as i16);
                let child = self.state.pointer_surface_win;
                Ok(D::Pointer(self.state.pointer_obs(root, child, pos, pos)))
            }
            DO::PointerWindowSnapshot { .. } => {
                let (px, py) = self.state.pointer_pixels();
                let (ox, oy) = self.state.pointer_surface_win.map_or((0, 0), |w| self.state.root_origin(w));
                let pos = ((px + ox) as i16, (py + oy) as i16);
                let child = self.state.pointer_hover_win;
                Ok(D::PointerWindowSnapshot(vec![self.state.pointer_obs(root, child, pos, pos)]))
            }
            DO::ReadProperty { window, name } => Ok(D::Property(
                self.state.synthesize_property_reply(window.map_or(ROOT_WINDOW_ID, |w| w.id()), name.as_bytes())
            )),
            DO::SelectionOwner { .. } => Ok(D::SelectionOwner(None)),
            DO::Extension { .. } => Ok(D::Extension { present: false, opcode: 0, first_event: 0, first_error: 0 }),
            DO::UngrabPointer { .. } => { self.state.pointer_grab_win = None; Ok(D::Sent(self.state.next_request(27))) }
            DO::UngrabKeyboard { .. } => { self.state.release_keyboard_grab(); Ok(D::Sent(self.state.next_request(25))) }
            DO::Bell | DO::Warp { .. } | DO::ClientMessage { .. } | DO::SelectedClientMessage { .. } => {
                Ok(D::Sent(self.state.next_request(25)))
            }
            DO::Native(native_op) => self.run_native_desktop_op(native_op).map(D::Native),
        }
    }

    fn run_native_desktop_op(&mut self, op: X11NativeDesktopOperation) -> Result<X11NativeDesktopResult, X11Error> {
        use X11NativeDesktopOperation as NO;
        use X11NativeDesktopResult as N;
        let owner = self.state.owner;
        match op {
            NO::ErrorTrap { .. } => Ok(N::ErrorTrap(0)),
            NO::Withdraw { window, .. } => {
                if let Some(entry) = self.state.windows.get_mut(&window.id()) { entry.mapped = false; }
                Ok(N::Done)
            }
            NO::XineramaScreens { .. } => Ok(N::XineramaScreens(
                self.state.build_output_snapshot().outputs.into_iter().map(|o| o.bounds).collect(),
            )),
            NO::WindowCursor { window, image } => {
                let cid = image.map(|img| self.state.insert_custom_cursor(&img));
                if let Some(entry) = self.state.windows.get_mut(&window.id()) { entry.cursor = cid; }
                if self.state.pointer_hover_win == Some(window.id()) { self.state.apply_wayland_cursor(cid); }
                Ok(N::Done)
            }
            NO::ShapeRectangles { .. } => Ok(N::ShapeRectangles(Vec::new())),
            NO::AtomFromId { id } => Ok(N::Atom(X11Atom::from_parts(owner, id))),
            NO::KeyboardGrab { window, .. } => {
                self.state.grab_keyboard(window.id());
                Ok(N::Grab(X11CoreGrabObservation { window, pointer: false, status: X11CoreGrabStatus::Success, request: self.state.next_request(31) }))
            }
            NO::PointerGrab { window, .. } => {
                self.state.pointer_grab_win = Some(window.id());
                Ok(N::Grab(X11CoreGrabObservation { window, pointer: true, status: X11CoreGrabStatus::Success, request: self.state.next_request(26) }))
            }
            NO::CursorLimit { .. } => Ok(N::CursorLimit { width: 64, height: 64 }),
            NO::XkbMap => Ok(N::XkbMap(None)),
            NO::XkbSelectEvents => Ok(N::XkbEvents(false)),
            NO::PeerPropertyChange { window, property, data, .. }
                if matches!(self.state.atoms_by_id.get(&property.id()).map(Vec::as_slice), Some(b"_NET_WM_STRUT_PARTIAL" | b"_NET_WM_STRUT")) =>
            {
                let words: Vec<i32> = data.encoded().chunks_exact(4).take(4)
                    .map(|w| i32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
                let id = window.id();
                if let Some(role) = self.state.windows.get_mut(&id).and_then(|e| e.role.as_mut()) {
                    role.exclusive = words.into_iter().max().unwrap_or(0).max(0) / role.scale.max(1);
                }
                self.state.commit_layer(id);
                Ok(N::Done)
            }
            NO::XkbDetectableAutorepeat => Ok(N::XkbAutorepeat(false)),
            NO::ShapeQuery { .. } => Ok(N::Shaped { bounding: false, clip: false }),
            NO::PropertyGet { window, property, .. } => {
                let name = self.state.atoms_by_id.get(&property.id()).cloned();
                let reply = name.as_deref()
                    .and_then(|bytes| self.state.synthesize_property_reply(window.id(), bytes))
                    .unwrap_or_else(|| X11PropertyReply {
                        property_type: None, format: 0, data: None, bytes_after: 0, deleted: false,
                        request: self.state.next_request(20),
                    });
                Ok(N::Property(reply))
            }
            NO::ChildShapes { window, kind: X11ShapeKind::Input, merge: false, .. } => {
                if let Some(entry) = self.state.windows.get_mut(&window.id()) { entry.pass_through = true; }
                Ok(N::Done)
            }
            NO::ShapeSet { window, kind, .. } => {
                if let Some(entry) = self.state.windows.get_mut(&window.id()) { entry.pass_through &= kind != X11ShapeKind::Input; }
                self.state.sync_shadow(window.id());
                Ok(N::Done)
            }
            NO::Version(_) => Ok(N::Version(None)),
            NO::StoreClipboard { .. } => Ok(N::ClipboardStore(false)),
            _ => Ok(N::Done),
        }
    }

    fn run_window_core(&mut self, window: X11Window, op: X11CoreWindowOperation) -> Result<X11CoreWindowResult, X11Error> {
        use X11CoreWindowOperation as CO;
        use X11CoreWindowResult as C;
        let (owner, id) = (self.state.owner, window.id());
        let peer = X11PeerWindow::from_parts(owner, id);
        match op {
            CO::SyncRendering => { unsafe { let _ = (self.state.wl.display_roundtrip)(self.state.display); } Ok(C::Done) }
            CO::Unmap => {
                self.state.close_popups(id);
                if self.state.windows.get(&id).and_then(|e| e.role.as_ref()).is_some_and(|r| !r.xdg_popup.is_null()) {
                    self.state.destroy_surface_role(id);
                }
                let mut detached = false;
                if let Some(entry) = self.state.windows.get_mut(&id) {
                    entry.mapped = false;
                    if let Some(role) = entry.role.as_mut() && !role.wl_surface.is_null() {
                        (detached, role.unmapping) = (true, true);
                        unsafe {
                            self.state.wl.call(role.wl_surface, 1, &mut [WlArgument::obj(ptr::null_mut()), WlArgument::int(0), WlArgument::int(0)]);
                            self.state.wl.call(role.wl_surface, 6, &mut []);
                        }
                    }
                }
                if detached {
                    unsafe { (self.state.wl.display_roundtrip)(self.state.display) };
                    if let Some(role) = self.state.windows.get_mut(&id).and_then(|e| e.role.as_mut()) { role.unmapping = false; }
                }
                Ok(C::Sent(self.state.next_request(10)))
            }
            CO::Move { x, y } => {
                let mut moved = false;
                if let Some(entry) = self.state.windows.get_mut(&id) {
                    moved = entry.geometry.x != x || entry.geometry.y != y;
                    (entry.geometry.x, entry.geometry.y) = (x, y);
                }
                if moved { self.state.place_popup(id); }
                Ok(C::Sent(self.state.next_request(12)))
            }
            CO::Resize { width, height } => {
                let (mut sync_surface, mut set_geom) = (false, false);
                if let Some(entry) = self.state.windows.get_mut(&id) {
                    (entry.geometry.width, entry.geometry.height) = (width.max(1), height.max(1));
                    if let Some(role) = entry.role.as_ref() { (sync_surface, set_geom) = (true, role.configured); }
                }
                if sync_surface {
                    self.state.apply_surface_scale_and_geometry(id, set_geom);
                    self.state.sync_shadow(id);
                }
                Ok(C::Sent(self.state.next_request(12)))
            }
            CO::Reparent { parent, x, y } => {
                if let Some(op) = self.state.windows.get(&id).map(|e| e.parent)
                    && let Some(p) = self.state.windows.get_mut(&op)
                {
                    p.children.retain(|&c| c != id);
                }
                if let Some(entry) = self.state.windows.get_mut(&id) {
                    (entry.parent, entry.geometry.x, entry.geometry.y) = (parent.id(), x, y);
                }
                if let Some(p) = self.state.windows.get_mut(&parent.id()) && !p.children.contains(&id) { p.children.push(id); }
                Ok(C::Sent(self.state.next_request(7)))
            }
            CO::Stack { sibling, mode } => {
                let above = matches!(mode, crate::x11::X11StackMode::Above);
                if let Some(p) = self.state.windows.get(&id).map(|e| e.parent).and_then(|p| self.state.windows.get_mut(&p))
                    && p.children.contains(&id)
                {
                    p.children.retain(|&c| c != id);
                    let edge = if above { p.children.len() } else { 0 };
                    let at = sibling.and_then(|s| p.children.iter().position(|&c| c == s.id())).map_or(edge, |i| i + usize::from(above));
                    p.children.insert(at, id);
                }
                Ok(C::Sent(self.state.next_request(12)))
            }
            CO::Geometry => Ok(C::Geometry(self.state.geometry_obs(peer, id))),
            CO::Screen => Ok(C::Screen(self.state.build_x11_setup().screens[0])),
            CO::Visual => {
                let alpha = self.state.windows.get(&id).is_some_and(|w| w.alpha);
                let visuals = &self.state.build_x11_setup().screen_metadata[0].visuals;
                Ok(C::Visual(visuals[usize::from(alpha)]))
            }
            CO::Tree => Ok(C::Tree(self.state.tree_obs(peer, id))),
            CO::Attributes => Ok(C::Attributes(self.state.attributes_obs(peer, id))),
            CO::Pointer => {
                let (_, ox, oy) = self.state.surface_ancestor_and_offset(id).unwrap_or((id, 0, 0));
                let (rx, ry) = self.state.pointer_pixels();
                let child = self.state.pointer_hover_win;
                Ok(C::Pointer(self.state.pointer_obs(peer, child, (rx as i16, ry as i16), ((rx - ox) as i16, (ry - oy) as i16))))
            }
            CO::Translate { destination, x, y } => {
                let dst_id = destination.map_or(ROOT_WINDOW_ID, X11PeerWindow::id);
                let root_xy = |state: &WaylandState, win: u32| {
                    let (surface, x, y) = state.surface_ancestor_and_offset(win).unwrap_or((win, 0, 0));
                    let (ox, oy) = state.root_origin(surface);
                    (x + ox, y + oy)
                };
                let (sx, sy) = root_xy(&self.state, id);
                let (dx, dy) = if dst_id == ROOT_WINDOW_ID { (0, 0) } else { root_xy(&self.state, dst_id) };
                Ok(C::Coordinates(X11CoordinateObservation {
                    source: peer, destination: X11PeerWindow::from_parts(owner, dst_id),
                    request: self.state.next_request(40), child: None, same_screen: true,
                    x: (i32::from(x) + sx - dx) as i16, y: (i32::from(y) + sy - dy) as i16,
                }))
            }
            CO::SetOverrideRedirect(v) => {
                let mut was_toplevel = false;
                if let Some(entry) = self.state.windows.get_mut(&id) {
                    entry.override_redirect = v;
                    was_toplevel = v && !entry.mapped && entry.role.as_ref().is_some_and(|r| !r.xdg_toplevel.is_null());
                }
                if was_toplevel { self.state.destroy_surface_role(id); }
                Ok(C::Sent(self.state.next_request(2)))
            }
            CO::SetEvents(mask) => {
                if let Some(entry) = self.state.windows.get_mut(&id) { entry.events = mask; }
                Ok(C::Sent(self.state.next_request(2)))
            }
            _ => Ok(C::Sent(self.state.next_request(12))),
        }
    }
}

fn resize_edge_to_xdg(edge: X11ResizeEdge) -> u32 {
    match edge {
        X11ResizeEdge::North => 1, X11ResizeEdge::South => 2, X11ResizeEdge::West => 4,
        X11ResizeEdge::NorthWest => 5, X11ResizeEdge::SouthWest => 6, X11ResizeEdge::East => 8,
        X11ResizeEdge::NorthEast => 9, X11ResizeEdge::SouthEast => 10,
    }
}

fn x11_glyph_to_cursor_name(glyph: u16) -> &'static str {
    match glyph {
        152 => "text", 60 => "pointer", 108 => "col-resize", 116 => "row-resize",
        34 => "crosshair", 52 => "move", 150 => "wait", _ => "left_ptr",
    }
}

fn fallback_evdev_keysym(x11_kc: u8) -> (u32, u32) {
    let letter = |b: u8| (u32::from(b), u32::from(b.to_ascii_uppercase()));
    match x11_kc {
        9 => (0xff1b, 0xff1b), 19 => (0x30, 0x29), 20 => (0x2d, 0x5f), 21 => (0x3d, 0x2b),
        22 => (0xff08, 0xff08), 23 => (0xff09, 0xfe20), 36 => (0xff0d, 0xff0d), 65 => (0x20, 0x20),
        82 => (0xffad, 0xffad), 86 => (0xffab, 0xffab), 110 => (0xff50, 0xff50), 111 => (0xff52, 0xff52),
        112 => (0xff55, 0xff55), 113 => (0xff51, 0xff51), 114 => (0xff53, 0xff53), 115 => (0xff57, 0xff57),
        116 => (0xff54, 0xff54), 117 => (0xff56, 0xff56), 119 => (0xffff, 0xffff),
        24..=33 => letter(b"qwertyuiop"[(x11_kc - 24) as usize]),
        38..=46 => letter(b"asdfghjkl"[(x11_kc - 38) as usize]),
        52..=58 => letter(b"zxcvbnm"[(x11_kc - 52) as usize]),
        _ => (0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::ffi::WaylandClientLib;
    use super::probe_wayland_display;
    use std::ffi::CStr;

    #[test]
    fn wayland_client_interfaces_resolve_to_valid_structs() {
        let Ok(wl) = WaylandClientLib::load() else {
            return;
        };
        unsafe {
            let check = |ptr: *const super::ffi::WlInterface, expected: &str| {
                assert!(!ptr.is_null(), "interface {expected} pointer was null");
                let name = CStr::from_ptr((*ptr).name).to_str().expect("utf8 iface name");
                assert_eq!(name, expected);
            };
            check(wl.wl_registry_interface, "wl_registry");
            check(wl.wl_compositor_interface, "wl_compositor");
            check(wl.wl_shm_interface, "wl_shm");
            check(wl.wl_shm_pool_interface, "wl_shm_pool");
            check(wl.wl_buffer_interface, "wl_buffer");
            check(wl.wl_surface_interface, "wl_surface");
            check(wl.wl_seat_interface, "wl_seat");
            check(wl.wl_pointer_interface, "wl_pointer");
            check(wl.wl_keyboard_interface, "wl_keyboard");
            check(wl.wl_output_interface, "wl_output");
            check(
                wl.wl_data_device_manager_interface,
                "wl_data_device_manager",
            );
            check(wl.wl_data_device_interface, "wl_data_device");
            check(wl.wl_data_source_interface, "wl_data_source");
            check(wl.wl_data_offer_interface, "wl_data_offer");
        }
        // Non-existent socket cleanly returns false without crashing.
        assert!(!probe_wayland_display(Some("hextk-nonexistent-wayland-socket-999")));
    }

    #[test]
    fn wayland_configure_never_double_scales_physical_geometry() {
        // 1420x860 logical at scale 2 => 2840x1720 physical.
        // Compositor sends (0, 0) ("client chooses size"): must stay 2840x1720, NOT 5680x3440!
        assert_eq!(
            super::resolve_configured_physical_size((2840, 1720), (0, 0), 2),
            (2840, 1720)
        );
        // Compositor sends explicit logical size 1200x700 at scale 2 => 2400x1400 physical.
        assert_eq!(
            super::resolve_configured_physical_size((2840, 1720), (1200, 700), 2),
            (2400, 1400)
        );
        // Subsequent unmaximize configure with (0, 0) keeps current physical size untouched.
        assert_eq!(
            super::resolve_configured_physical_size((2400, 1400), (0, 0), 2),
            (2400, 1400)
        );
        // Scale 1x preserves exact logical dimensions.
        assert_eq!(
            super::resolve_configured_physical_size((1420, 860), (1024, 768), 1),
            (1024, 768)
        );
    }

    #[test]
    fn wayland_surface_registry_tracks_server_decorations() {
        let reg = super::WaylandSurfaceRegistry::default();
        assert!(!reg.supports_server_decorations());
        reg.set_server_decorations(true);
        assert!(reg.supports_server_decorations());
        reg.set_server_decorations(false);
        assert!(!reg.supports_server_decorations());
    }
}

#[cfg(test)]
mod frame_batch_tests {
    use super::*;

    #[test]
    fn nested_frames_defer_release_until_outer_drop() {
        let surfaces = WaylandSurfaceRegistry::default();
        let outer = surfaces.begin_frame().unwrap();
        let inner = surfaces.begin_frame().unwrap();
        drop(inner);
        assert!(surfaces.in_frame());
        drop(outer);
        assert!(!surfaces.in_frame());
    }
}

#[test]
fn key_repeat_obeys_delay_release_focus_and_rate() {
    use std::time::{Duration, Instant};
    let mut repeat = KeyRepeat::default();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut key = X11InputEvent {
        kind: X11InputKind::KeyPress, detail: 116, window: 8, root: 1, child: 0,
        time_ms: 10, root_x: 0, root_y: 0, x: 0, y: 0, state: 0, same_screen: true,
    };
    repeat.configure(25, 400);
    repeat.key(key, true, 0, now);
    assert!(repeat.due(at(399), Some(8), 0).is_none());
    let event = repeat.due(at(400), Some(8), 1).unwrap();
    assert_eq!((event.time_ms, event.state), (410, 1));
    assert!(repeat.due(at(439), Some(8), 0).is_none());
    assert!(repeat.due(at(440), Some(8), 0).is_some());
    assert!(repeat.due(at(900), Some(8), 0).is_some());
    assert!(repeat.due(at(901), Some(8), 0).is_none());
    repeat.key(X11InputEvent { kind: X11InputKind::KeyRelease, ..key }, false, 0, at(902));
    assert!(repeat.due(at(960), Some(8), 0).is_none());
    for detail in [22, 38, 65, 111, 113, 114, 116, 119] {
        key.detail = detail;
        repeat.key(key, true, 0, now);
        assert!(repeat.due(at(400), Some(8), 0).is_some());
        assert!(repeat.due(at(450), None, 0).is_none());
        assert!(repeat.due(at(500), Some(8), 0).is_none());
    }
    key.detail = 38;
    repeat.key(key, false, 0, now);
    assert!(repeat.due(at(400), Some(8), 0).is_none());
    repeat.key(X11InputEvent { state: 4, ..key }, true, 0, now);
    assert!(repeat.due(at(400), Some(8), 4).is_none());
    repeat.key(X11InputEvent { state: 4, detail: 22, ..key }, true, 0, now);
    assert!(repeat.due(at(400), Some(8), 4).is_some());
    for (detail, sym) in [(113, 0xff51), (114, 0xff53)] {
        key.detail = detail;
        key.state = ACCEL_ALT as u16;
        repeat.key(key, true, sym, now);
        assert!(repeat.due(at(400), Some(8), key.state).is_some());
        assert!(repeat.due(at(440), Some(8), key.state | ACCEL_SHIFT as u16).is_some());
        assert!(repeat.due(at(480), Some(8), 0).is_none());
    }
    repeat.key(key, true, 0xff52, now);
    assert!(repeat.due(at(400), Some(8), key.state).is_none());
    repeat.configure(0, 400);
    repeat.key(key, true, 0, now);
    assert!(repeat.due(at(500), Some(8), 0).is_none());
}

#[test]
fn history_shortcuts_repeat_until_the_chord_changes() {
    use crate::accelerator::ACCEL_LOCK;
    use std::time::{Duration, Instant};
    let mut repeat = KeyRepeat::default();
    repeat.configure(25, 400);
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    // A remapped key should follow its symbol, not its physical position.
    let mut key = X11InputEvent {
        kind: X11InputKind::KeyPress, detail: 38, window: 8, root: 1, child: 0,
        time_ms: 10, root_x: 0, root_y: 0, x: 0, y: 0, state: 0, same_screen: true,
    };
    for (symbol, extra) in [('z', 0), ('y', 0), ('z', ACCEL_SHIFT), ('Y', ACCEL_LOCK)] {
        key.state = (ACCEL_CONTROL | extra) as u16;
        repeat.key(key, true, symbol.into(), now);
        assert!(repeat.due(at(399), Some(8), key.state).is_none());
        for ms in [400, 440] {
            let event = repeat.due(at(ms), Some(8), key.state).unwrap();
            assert_eq!((event.detail, event.state), (key.detail, key.state));
        }
        assert!(repeat.due(at(480), Some(8), 0).is_none());
        assert!(repeat.due(at(520), Some(8), key.state).is_none());
    }
    for (symbol, extra) in [('s', 0), ('v', 0), ('y', ACCEL_SHIFT), ('z', ACCEL_ALT), ('z', ACCEL_MOD4)] {
        key.state = (ACCEL_CONTROL | extra) as u16;
        repeat.key(key, true, symbol.into(), now);
        assert!(repeat.due(at(400), Some(8), key.state).is_none());
    }
    key.state = (ACCEL_CONTROL | ACCEL_SHIFT) as u16;
    repeat.key(key, true, 'z'.into(), now);
    assert!(repeat.due(at(400), Some(8), ACCEL_CONTROL as u16).is_none());
}

#[test]
fn wayland_dnd_bridge_fans_out_to_multiple_listeners_and_caps_queue() {
    let bridge = WaylandDndBridge::default();
    let seen_a = Arc::new(Mutex::new(Vec::new()));
    let seen_b = Arc::new(Mutex::new(Vec::new()));
    let seen_cb = Arc::new(Mutex::new(Vec::new()));

    let a_clone = Arc::clone(&seen_a);
    let id_a = bridge.add_event_listener(Arc::new(move |ev| {
        a_clone.lock().unwrap().push(ev);
    }));
    let b_clone = Arc::clone(&seen_b);
    let id_b = bridge.add_event_listener(Arc::new(move |ev| {
        b_clone.lock().unwrap().push(ev);
    }));
    let cb_clone = Arc::clone(&seen_cb);
    bridge.set_event_callback(Some(Arc::new(move |ev| {
        cb_clone.lock().unwrap().push(ev);
    })));
    assert_ne!(id_a, 0);
    assert_ne!(id_b, 0);
    assert_ne!(id_a, id_b);

    let seq = vec![
        WaylandDndEvent::Enter {
            window_id: 7,
            serial: 99,
            x: 12.5,
            y: 34.25,
            mimes: vec!["text/uri-list".to_owned()],
            source_actions: WL_DND_ACTION_COPY,
            selected_action: WL_DND_ACTION_COPY,
        },
        WaylandDndEvent::Motion {
            window_id: 7,
            time_ms: 120,
            x: 20.0,
            y: 40.0,
        },
        WaylandDndEvent::Drop { window_id: 7 },
        WaylandDndEvent::Leave { window_id: 7 },
    ];
    for ev in &seq {
        bridge.emit_event(ev.clone());
    }

    assert_eq!(*seen_a.lock().unwrap(), seq);
    assert_eq!(*seen_b.lock().unwrap(), seq);
    assert_eq!(*seen_cb.lock().unwrap(), seq);
    assert_eq!(bridge.poll_events(), seq);
    assert!(bridge.poll_events().is_empty());

    assert!(bridge.remove_event_listener(id_a));
    assert!(!bridge.remove_event_listener(id_a));
    bridge.emit_event(WaylandDndEvent::Leave { window_id: 7 });
    assert_eq!(seen_a.lock().unwrap().len(), 4);
    assert_eq!(seen_b.lock().unwrap().len(), 5);
    assert_eq!(seen_cb.lock().unwrap().len(), 5);
    let _ = bridge.poll_events();

    assert!(bridge.remove_event_listener(id_b));
    bridge.set_event_callback(None);
    for i in 0..1200u32 {
        bridge.emit_event(WaylandDndEvent::Motion {
            window_id: 7,
            time_ms: i,
            x: f64::from(i),
            y: 0.0,
        });
    }
    let drained = bridge.poll_events();
    assert_eq!(drained.len(), 1024);
    assert_eq!(
        drained.first(),
        Some(&WaylandDndEvent::Motion {
            window_id: 7,
            time_ms: 176,
            x: 176.0,
            y: 0.0,
        })
    );
}

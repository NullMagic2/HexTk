//! Safe Win32 native display backend, surface registry, and worker protocol bridge.
//!
//! Mirrors `crate::wayland` by translating HexTk's `X11Operation` / `X11Setup`
//! protocol into native Windows handles and services while keeping all `unsafe`
//! Win32 FFI strictly isolated inside `crate::win32::ffi`.

#![deny(unsafe_code)]
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

pub(crate) mod chrome;
pub(crate) mod clipboard;
pub(crate) mod cursor;
pub(crate) mod dcomp;
pub(crate) mod dnd;
pub(crate) mod ffi;
pub(crate) mod fonts;
pub(crate) mod gdi;
pub(crate) mod ime;
pub(crate) mod input;
pub(crate) mod monitors;
pub(crate) mod shell;
pub(crate) mod spatial_audio;
pub(crate) mod theme_sync;
pub(crate) mod wasapi;

pub(crate) use clipboard::Win32ClipboardBridge;
pub(crate) use dnd::Win32DndBridge;
pub(crate) use ffi::Win32WakeHandle;
pub(crate) use ime::Win32ImeBridge;
pub(crate) use theme_sync::Win32ThemeSyncBridge;

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelDimensions;
use crate::identity::OwnerId;
use crate::scaling::ScaleFactor;
use crate::surface::{CpuSurface, RgbaPixel};
use crate::x11::outputs::{X11OutputSnapshot, X11OutputWatch};
use crate::x11::xsettings::X11DesktopSettings;
use crate::x11::{
    X11Atom, X11AtomName, X11ClientDecoration, X11CoordinateObservation, X11CoreGrabObservation,
    X11CoreGrabStatus, X11CoreWindowOperation, X11CoreWindowResult, X11CrossingEvent,
    X11CursorCapabilities, X11CursorLease, X11CursorPolicy, X11DesktopOperation, X11DesktopResult,
    X11Error, X11Event, X11EventKind, X11EventMask, X11FocusDestination, X11FocusRevert,
    X11FocusState, X11GeometryObservation, X11GraphicsContext, X11InputEvent, X11InputKind,
    X11MappingChange, X11MappingKind, X11NativeDesktopOperation, X11NativeDesktopResult,
    X11ObservedFocus, X11ObservedMessage, X11PeerWindow, X11PixmapFormat, X11PointerObservation,
    X11PropertyData, X11PropertyReply, X11PropertyState, X11Request, X11RequestSerial, X11Screen,
    X11ScreenMetadata, X11ServerMessage, X11Setup, X11StackMode, X11SyncReport,
    X11TreeObservation, X11Visual, X11Window, X11WindowAttributes, X11WindowControl,
    X11WindowGeometry, X11WindowHintOperation, X11WindowMapState, X11WmStateHint,
};
use crate::x11_keyboard::{
    X11CoreKeymap, X11CoreModifierMap, X11KeyboardMappingRequest, X11KeyboardRange,
    X11ModifierMappingRequest,
};
use crate::x11_worker::{
    MAX_X11_WORKER_POLL_MESSAGES, X11MessagePollReport, X11MessagePollStop, X11Operation,
    X11OperationResult, X11WorkerError,
};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Waker;
use std::time::Duration;

const ROOT_WINDOW_ID: u32 = 1;
const FIRST_WINDOW_ID: u32 = 2;
const FIRST_GC_ID: u32 = 0x0010_0000;
const FIRST_CURSOR_ID: u32 = 1;
const VISUAL_RGB24_ID: u32 = 0x21;
const VISUAL_ARGB32_ID: u32 = 0x22;
const FIRST_CUSTOM_ATOM_ID: u32 = 100;

/// Raw native Win32 handles (`HINSTANCE` + `HWND`) needed to attach a Vulkan, WGL,
/// DirectComposition, or GDI surface to a HexTk window.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Win32SurfaceHandles {
    pub hinstance: usize,
    pub hwnd: usize,
}

#[derive(Clone, Copy, Debug, Default)]
struct Win32SurfaceEntry {
    handles: Win32SurfaceHandles,
    gpu_bound: bool,
}

#[derive(Default)]
struct Win32SurfaceRegistryState {
    entries: BTreeMap<u32, Win32SurfaceEntry>,
}

/// Thread-safe registry mapping HexTk window IDs to their native Win32 handles.
#[derive(Clone, Default)]
pub(crate) struct Win32SurfaceRegistry(Arc<Mutex<Win32SurfaceRegistryState>>);

impl Win32SurfaceRegistry {
    fn lock(&self) -> MutexGuard<'_, Win32SurfaceRegistryState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn register(&self, id: u32, handles: Win32SurfaceHandles) {
        self.lock().entries.insert(id, Win32SurfaceEntry { handles, gpu_bound: false });
    }

    pub(crate) fn remove(&self, id: u32) -> Option<Win32SurfaceHandles> {
        self.lock().entries.remove(&id).map(|e| e.handles)
    }

    pub(crate) fn get(&self, id: u32) -> Option<Win32SurfaceHandles> {
        self.lock().entries.get(&id).map(|e| e.handles)
    }

    pub(crate) fn mark_gpu_bound(&self, id: u32) {
        if let Some(entry) = self.lock().entries.get_mut(&id) {
            entry.gpu_bound = true;
        }
    }

    pub(crate) fn clear_gpu_bound(&self, id: u32) {
        if let Some(entry) = self.lock().entries.get_mut(&id) {
            entry.gpu_bound = false;
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_gpu_bound(&self, id: u32) -> bool {
        self.lock().entries.get(&id).is_some_and(|e| e.gpu_bound)
    }
}

/// Probes whether native Win32 display services (`user32.dll` + `gdi32.dll`) are
/// available in the current process. Always returns `false` on non-Windows targets.
pub fn probe_win32_display() -> bool {
    #[cfg(target_os = "windows")]
    {
        ffi::Win32Api::load().is_ok()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Role classification used to compute native Win32 `WS_*` / `WS_EX_*` flags.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Win32WindowRole {
    Toplevel,
    Popup,
    Tool,
    Child,
}

/// Computes native Win32 `(style, ex_style)` flags for a HexTk window role and flags.
pub(crate) const fn compute_win32_styles(
    role: Win32WindowRole,
    decorated: bool,
    alpha: bool,
    topmost: bool,
) -> (ffi::Dword, ffi::Dword) {
    let top_flag = if topmost { ffi::WS_EX_TOPMOST } else { 0 };
    match role {
        Win32WindowRole::Toplevel => {
            // Both SSD and CSD toplevels use WS_OVERLAPPEDWINDOW so native Aero Snap,
            // Win+Arrow, DWM drop shadows, Win11 rounded corners, and HTMAXBUTTON Snap
            // Layouts remain active; CSD windows strip the OS frame in WM_NCCALCSIZE.
            let _ = decorated;
            let style = ffi::WS_OVERLAPPEDWINDOW | ffi::WS_CLIPCHILDREN | ffi::WS_CLIPSIBLINGS;
            let ex = ffi::WS_EX_APPWINDOW | top_flag;
            (style, ex)
        }
        Win32WindowRole::Popup => {
            let style = ffi::WS_POPUP | ffi::WS_CLIPCHILDREN | ffi::WS_CLIPSIBLINGS;
            let layered = if alpha { ffi::WS_EX_LAYERED } else { 0 };
            let ex = ffi::WS_EX_TOOLWINDOW | ffi::WS_EX_NOACTIVATE | ffi::WS_EX_TOPMOST | layered;
            (style, ex)
        }
        Win32WindowRole::Tool => {
            let style = if decorated {
                ffi::WS_OVERLAPPED
                    | ffi::WS_CAPTION
                    | ffi::WS_SYSMENU
                    | ffi::WS_THICKFRAME
                    | ffi::WS_CLIPCHILDREN
                    | ffi::WS_CLIPSIBLINGS
            } else {
                ffi::WS_POPUP | ffi::WS_CLIPCHILDREN | ffi::WS_CLIPSIBLINGS
            };
            let ex = ffi::WS_EX_TOOLWINDOW | top_flag;
            (style, ex)
        }
        Win32WindowRole::Child => (ffi::WS_CHILD | ffi::WS_CLIPCHILDREN | ffi::WS_CLIPSIBLINGS, 0),
    }
}

struct Win32WindowEntry {
    parent: u32,
    transient_for: Option<u32>,
    geometry: X11WindowGeometry,
    events: X11EventMask,
    role: Win32WindowRole,
    decorated: bool,
    topmost: bool,
    input_only: bool,
    override_redirect: bool,
    alpha: bool,
    mapped: bool,
    maximized: bool,
    minimized: bool,
    fullscreen: bool,
    in_size_move: bool,
    title: String,
    app_id: String,
    constraints: ffi::Win32SizeConstraints,
    chrome: chrome::Win32ChromeConfig,
    hwnd: usize,
    cursor: Option<u32>,
    children: Vec<u32>,
    pre_fullscreen_geometry: Option<X11WindowGeometry>,
    gdi_surface: Option<gdi::Win32GdiSurface>,
}

impl Win32WindowEntry {
    fn new(
        parent: u32,
        geometry: X11WindowGeometry,
        events: X11EventMask,
        role: Win32WindowRole,
        input_only: bool,
        override_redirect: bool,
        alpha: bool,
    ) -> Self {
        let decorated = matches!(role, Win32WindowRole::Toplevel) && !override_redirect;
        let mut chrome = chrome::Win32ChromeConfig::default();
        chrome.csd_enabled = !decorated && matches!(role, Win32WindowRole::Toplevel);
        chrome.dark_mode = crate::theme::current_theme().variant.is_dark();
        Self {
            parent,
            transient_for: None,
            geometry,
            events,
            role,
            decorated,
            topmost: false,
            input_only,
            override_redirect,
            alpha,
            mapped: false,
            maximized: false,
            minimized: false,
            fullscreen: false,
            in_size_move: false,
            title: String::new(),
            app_id: String::new(),
            constraints: ffi::Win32SizeConstraints::default(),
            chrome,
            hwnd: 0,
            cursor: None,
            children: Vec::new(),
            pre_fullscreen_geometry: None,
            gdi_surface: None,
        }
    }

    const fn uses_layered_alpha(&self) -> bool {
        matches!(self.role, Win32WindowRole::Popup) && self.alpha
    }

    const fn is_csd(&self) -> bool {
        self.chrome.csd_enabled && matches!(self.role, Win32WindowRole::Toplevel)
    }

    const fn styles(&self) -> (ffi::Dword, ffi::Dword) {
        if self.fullscreen && matches!(self.role, Win32WindowRole::Toplevel) {
            return (
                ffi::WS_POPUP | ffi::WS_CLIPCHILDREN | ffi::WS_CLIPSIBLINGS,
                ffi::WS_EX_APPWINDOW | if self.topmost { ffi::WS_EX_TOPMOST } else { 0 },
            );
        }
        compute_win32_styles(self.role, self.decorated, self.alpha, self.topmost)
    }
}

struct Win32CursorRecord {
    spec: cursor::Win32CursorSpec,
    hcursor: usize,
    owned: bool,
}

pub(crate) struct Win32Connection {
    owner: OwnerId,
    #[cfg(target_os = "windows")]
    host: Option<ffi::Win32Host>,
    screen_width: u16,
    screen_height: u16,
    screen_dpi: u32,
    monitors: Vec<monitors::Win32MonitorInfo>,
    keymap_table: [[u32; 4]; 256],
    next_window_id: u32,
    next_gc_id: u32,
    next_cursor_id: u32,
    next_seq: u64,
    next_atom_id: u32,
    atoms_by_name: HashMap<Vec<u8>, u32>,
    atoms_by_id: HashMap<u32, Vec<u8>>,
    windows: HashMap<u32, Win32WindowEntry>,
    cursors: HashMap<u32, Win32CursorRecord>,
    gcs: HashMap<u32, u32>,
    cursor_policy: X11CursorPolicy,
    keyboard_focus_win: Option<u32>,
    pointer_surface_win: Option<u32>,
    pointer_hover_win: Option<u32>,
    pointer_grab_win: Option<u32>,
    pointer_pos: (i16, i16),
    pointer_root_pos: (i16, i16),
    pointer_state: u16,
    active_cursor_id: Option<u32>,
    wheel: input::WheelAccumulator,
    char_surrogates: ime::Utf16SurrogateAccumulator,
    clipboard: Win32ClipboardBridge,
    ime: Win32ImeBridge,
    dnd: Win32DndBridge,
    theme_sync: Win32ThemeSyncBridge,
    output_watch: Option<X11OutputWatch>,
    last_time_ms: u32,
    pending_events: VecDeque<X11Event>,
    surfaces: Win32SurfaceRegistry,
    closed: bool,
}

fn err_unsupported(msg: &'static str) -> X11Error {
    ToolkitError::new(ErrorDomain::Native, ErrorKind::Unsupported, msg)
}

fn err_invalid(msg: &'static str) -> X11Error {
    ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, msg)
}

fn err_would_block() -> X11Error {
    ToolkitError::new(ErrorDomain::Native, ErrorKind::Io, "win32: would block")
}

fn default_keymap_table() -> [[u32; 4]; 256] {
    let mut table = [[0u32; 4]; 256];
    for kc in 8u16..=255 {
        table[kc as usize] = input::default_x11_keysyms(kc as u8);
    }
    table
}

impl Win32Connection {
    fn new_core(
        screen_width: u16,
        screen_height: u16,
        screen_dpi: u32,
        surfaces: Win32SurfaceRegistry,
        clipboard: Win32ClipboardBridge,
        ime: Win32ImeBridge,
        dnd: Win32DndBridge,
        theme_sync: Win32ThemeSyncBridge,
    ) -> Self {
        let mut conn = Self {
            owner: OwnerId::new(),
            #[cfg(target_os = "windows")]
            host: None,
            screen_width: screen_width.max(1),
            screen_height: screen_height.max(1),
            screen_dpi: screen_dpi.max(48),
            monitors: vec![monitors::Win32MonitorInfo::fallback(screen_width, screen_height, screen_dpi)],
            keymap_table: default_keymap_table(),
            next_window_id: FIRST_WINDOW_ID,
            next_gc_id: FIRST_GC_ID,
            next_cursor_id: FIRST_CURSOR_ID,
            next_seq: 1,
            next_atom_id: FIRST_CUSTOM_ATOM_ID,
            atoms_by_name: HashMap::new(),
            atoms_by_id: HashMap::new(),
            windows: HashMap::new(),
            cursors: HashMap::new(),
            gcs: HashMap::new(),
            cursor_policy: X11CursorPolicy::default(),
            keyboard_focus_win: None,
            pointer_surface_win: None,
            pointer_hover_win: None,
            pointer_grab_win: None,
            pointer_pos: (0, 0),
            pointer_root_pos: (0, 0),
            pointer_state: 0,
            active_cursor_id: None,
            wheel: input::WheelAccumulator::default(),
            char_surrogates: ime::Utf16SurrogateAccumulator::default(),
            clipboard,
            ime,
            dnd,
            theme_sync,
            output_watch: None,
            last_time_ms: 0,
            pending_events: VecDeque::new(),
            surfaces,
            closed: false,
        };
        conn.seed_predefined_atoms();
        let mut root = Win32WindowEntry::new(
            0,
            X11WindowGeometry { x: 0, y: 0, width: conn.screen_width, height: conn.screen_height },
            X11EventMask::DEFAULT,
            Win32WindowRole::Toplevel,
            false,
            false,
            false,
        );
        root.mapped = true;
        conn.windows.insert(ROOT_WINDOW_ID, root);
        conn
    }

    #[cfg(test)]
    pub(crate) fn new_headless(
        width: u16,
        height: u16,
        dpi: u32,
        surfaces: Win32SurfaceRegistry,
    ) -> Self {
        Self::new_core(
            width,
            height,
            dpi,
            surfaces,
            Win32ClipboardBridge::default(),
            Win32ImeBridge::default(),
            Win32DndBridge::default(),
            Win32ThemeSyncBridge::default(),
        )
    }

    #[cfg(test)]
    pub(crate) fn set_monitors(&mut self, monitors: Vec<monitors::Win32MonitorInfo>) {
        self.apply_monitor_list(monitors);
    }

    fn apply_monitor_list(&mut self, monitors: Vec<monitors::Win32MonitorInfo>) {
        if monitors.is_empty() {
            return;
        }
        let (vw, vh, ..) = monitors::virtual_desktop_extents(
            &monitors,
            self.screen_width,
            self.screen_height,
            self.screen_dpi,
        );
        self.screen_width = vw;
        self.screen_height = vh;
        if let Some(primary) = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()) {
            self.screen_dpi = primary.dpi_x.max(primary.dpi_y).max(48);
        }
        if let Some(root) = self.windows.get_mut(&ROOT_WINDOW_ID) {
            root.geometry.width = vw;
            root.geometry.height = vh;
        }
        self.monitors = monitors;
    }

    fn refresh_monitors_from_os(&mut self) {
        #[cfg(target_os = "windows")]
        if let Some(host) = &self.host {
            let list = host.enumerate_monitors();
            if !list.is_empty() {
                self.apply_monitor_list(list);
            }
        }
    }

    fn refresh_keymap_from_os(&mut self) {
        #[cfg(target_os = "windows")]
        if let Some(host) = &self.host {
            self.keymap_table = host.probe_active_keymap();
        }
    }

    pub(crate) fn connect(
        _display_name: Option<&str>,
        surfaces: Win32SurfaceRegistry,
        clipboard: Win32ClipboardBridge,
        ime: Win32ImeBridge,
        dnd: Win32DndBridge,
        theme_sync: Win32ThemeSyncBridge,
        event_watch: Arc<Mutex<Option<Waker>>>,
    ) -> Result<(Self, Win32WakeHandle), X11Error> {
        #[cfg(target_os = "windows")]
        {
            let api = ffi::Win32Api::load()?;
            api.enable_per_monitor_dpi();
            let (w, h, dpi) = api.primary_screen_metrics();
            let wake = Win32WakeHandle::create(&api)?;
            let host = ffi::Win32Host::new(api, wake.clone())?;
            host.set_modal_waker(event_watch);
            host.set_clipboard_bridge(clipboard.clone());
            let mut conn = Self::new_core(w, h, dpi, surfaces, clipboard, ime, dnd, theme_sync);
            conn.host = Some(host);
            conn.refresh_monitors_from_os();
            conn.refresh_keymap_from_os();
            conn.theme_sync.refresh_from_os(true);
            Ok((conn, wake))
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (surfaces, clipboard, ime, dnd, theme_sync, event_watch);
            Err(err_unsupported("win32: backend requires Windows"))
        }
    }

    fn seed_predefined_atoms(&mut self) {
        for &(id, name) in &[
            (1, &b"PRIMARY"[..]),
            (2, b"SECONDARY"),
            (4, b"ATOM"),
            (6, b"CARDINAL"),
            (31, b"STRING"),
            (33, b"WINDOW"),
            (39, b"WM_NAME"),
            (40, b"WM_NORMAL_HINTS"),
            (67, b"WM_CLASS"),
        ] {
            self.atoms_by_name.insert(name.to_vec(), id);
            self.atoms_by_id.insert(id, name.to_vec());
        }
        for name in [
            &b"UTF8_STRING"[..],
            b"WM_PROTOCOLS",
            b"WM_DELETE_WINDOW",
            b"WM_TAKE_FOCUS",
            b"_NET_WM_NAME",
            b"_NET_WM_STATE",
            b"_NET_WM_STATE_FOCUSED",
            b"_NET_WM_STATE_MAXIMIZED_HORZ",
            b"_NET_WM_STATE_MAXIMIZED_VERT",
            b"_NET_WM_STATE_FULLSCREEN",
            b"_NET_WM_STATE_ABOVE",
            b"_NET_WM_WINDOW_TYPE",
            b"_NET_WM_WINDOW_TYPE_NORMAL",
            b"_NET_WM_WINDOW_TYPE_DIALOG",
            b"_NET_WM_WINDOW_TYPE_POPUP_MENU",
            b"_NET_WM_WINDOW_TYPE_DROPDOWN_MENU",
            b"_NET_WM_WINDOW_TYPE_MENU",
            b"_NET_WM_WINDOW_TYPE_TOOLTIP",
            b"_NET_WM_WINDOW_TYPE_UTILITY",
            b"_NET_SUPPORTED",
            b"CLIPBOARD",
            b"TARGETS",
        ] {
            self.intern_atom_bytes(name);
        }
    }

    fn intern_atom_bytes(&mut self, bytes: &[u8]) -> u32 {
        if let Some(&id) = self.atoms_by_name.get(bytes) {
            return id;
        }
        let id = self.next_atom_id;
        self.next_atom_id = self.next_atom_id.saturating_add(1);
        self.atoms_by_name.insert(bytes.to_vec(), id);
        self.atoms_by_id.insert(id, bytes.to_vec());
        id
    }

    pub(crate) fn build_setup(width: u16, height: u16, dpi: u32) -> X11Setup {
        let dpi = dpi.max(48);
        let px_to_mm = |px: u16| -> u16 {
            ((u64::from(px) * 254 + u64::from(dpi) * 5) / (u64::from(dpi) * 10))
                .clamp(1, u64::from(u16::MAX)) as u16
        };
        let vis = |id, depth| X11Visual {
            id,
            class: 4,
            depth,
            bits_per_rgb: 8,
            colormap_entries: 256,
            red_mask: 0x00ff_0000,
            green_mask: 0x0000_ff00,
            blue_mask: 0x0000_00ff,
        };
        let (v24, v32) = (vis(VISUAL_RGB24_ID, 24), vis(VISUAL_ARGB32_ID, 32));
        X11Setup {
            release: 1,
            resource_id_base: FIRST_WINDOW_ID,
            resource_id_mask: 0x001f_ffff,
            maximum_request_words: u16::MAX,
            vendor: b"HexTk Win32".to_vec(),
            image_little_endian: true,
            bitmap_least_significant_first: true,
            bitmap_scanline_unit: 32,
            bitmap_scanline_pad: 32,
            minimum_keycode: 8,
            maximum_keycode: 255,
            formats: vec![
                X11PixmapFormat { depth: 24, bits_per_pixel: 32, scanline_pad: 32 },
                X11PixmapFormat { depth: 32, bits_per_pixel: 32, scanline_pad: 32 },
            ],
            screens: vec![X11Screen {
                root: ROOT_WINDOW_ID,
                default_colormap: 1,
                white_pixel: 0x00ff_ffff,
                black_pixel: 0,
                width,
                height,
                visual: v24,
            }],
            screen_metadata: vec![X11ScreenMetadata {
                width_mm: px_to_mm(width),
                height_mm: px_to_mm(height),
                visuals: vec![v24, v32],
            }],
        }
    }

    pub(crate) fn setup(&self) -> X11Setup {
        Self::build_setup(self.screen_width, self.screen_height, self.screen_dpi)
    }

    fn dpi_scale_factor(&self) -> ScaleFactor {
        monitors::dpi_to_scale_factor(self.screen_dpi)
    }

    fn next_request(&mut self, opcode: u8) -> X11Request {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1).max(1);
        X11Request { sequence: seq, opcode }
    }

    fn push_event(&mut self, kind: X11EventKind) {
        let seq = (self.next_seq & 0xffff) as u16;
        self.pending_events.push_back(X11Event { sequence: Some(seq), synthetic: false, kind });
    }

    fn emit_configure(&mut self, win_id: u32, expose: bool) {
        let Some((geometry, override_redirect)) =
            self.windows.get(&win_id).map(|w| (w.geometry, w.override_redirect))
        else {
            return;
        };
        self.push_event(X11EventKind::Configure {
            event_window: win_id,
            window: win_id,
            above_sibling: 0,
            geometry,
            border_width: 0,
            override_redirect,
        });
        if expose {
            self.push_event(X11EventKind::Expose {
                window: win_id,
                x: 0,
                y: 0,
                width: geometry.width,
                height: geometry.height,
                remaining: 0,
            });
        }
    }

    fn emit_wm_state_changed(&mut self, win_id: u32) {
        let atom = self.intern_atom_bytes(b"_NET_WM_STATE");
        self.push_event(X11EventKind::PropertyChanged {
            window: win_id,
            atom,
            time_ms: self.last_time_ms,
            state: X11PropertyState::NewValue,
        });
    }

    fn surface_ancestor_and_offset(&self, mut win_id: u32) -> Option<(u32, i32, i32)> {
        let (mut ox, mut oy) = (0i32, 0i32);
        for _ in 0..64 {
            let entry = self.windows.get(&win_id)?;
            if entry.parent == ROOT_WINDOW_ID {
                return Some((win_id, ox, oy));
            }
            ox += i32::from(entry.geometry.x);
            oy += i32::from(entry.geometry.y);
            if entry.parent == 0 {
                return None;
            }
            win_id = entry.parent;
        }
        None
    }

    fn surface_ancestor_clip_rect(&self, win_id: u32) -> Option<(u32, i32, i32, i32, i32, i32, i32)> {
        let mut chain = Vec::new();
        let mut cur = win_id;
        let mut anc_id = None;
        for _ in 0..64 {
            let entry = self.windows.get(&cur)?;
            if !entry.mapped {
                return Some((cur, 0, 0, 0, 0, 0, 0));
            }
            chain.push((cur, entry.geometry));
            if entry.parent == ROOT_WINDOW_ID {
                anc_id = Some(cur);
                break;
            }
            if entry.parent == 0 {
                return None;
            }
            cur = entry.parent;
        }
        let anc_id = anc_id?;
        let anc_geom = chain.last()?.1;
        let (mut ox, mut oy, mut cx0, mut cy0) = (0i32, 0i32, 0i32, 0i32);
        let (mut cx1, mut cy1) = (i32::from(anc_geom.width), i32::from(anc_geom.height));
        for &(_, g) in chain.iter().rev().skip(1) {
            ox += i32::from(g.x);
            oy += i32::from(g.y);
            cx0 = cx0.max(ox);
            cy0 = cy0.max(oy);
            cx1 = cx1.min(ox + i32::from(g.width));
            cy1 = cy1.min(oy + i32::from(g.height));
        }
        Some((anc_id, ox, oy, cx0, cy0, cx1, cy1))
    }

    fn hit_test(&self, surface_win: u32, px: i32, py: i32) -> (u32, i32, i32) {
        self.child_at(surface_win, px, py).unwrap_or((surface_win, px, py))
    }

    fn child_at(&self, parent: u32, x: i32, y: i32) -> Option<(u32, i32, i32)> {
        self.windows.get(&parent)?.children.iter().rev().find_map(|&id| {
            let child = self.windows.get(&id).filter(|c| c.mapped)?;
            let (cx, cy) = (x - i32::from(child.geometry.x), y - i32::from(child.geometry.y));
            if cx < 0 || cy < 0 || cx >= i32::from(child.geometry.width) || cy >= i32::from(child.geometry.height) {
                return None;
            }
            self.child_at(id, cx, cy).or(Some((id, cx, cy)))
        })
    }

    fn nested_in(&self, mut next: Option<u32>) -> Vec<u32> {
        let mut path = Vec::new();
        while let Some((id, entry)) = next.and_then(|id| Some((id, self.windows.get(&id)?))) {
            path.push(id);
            next = (entry.parent != ROOT_WINDOW_ID && entry.parent != 0 && path.len() < 64)
                .then_some(entry.parent);
        }
        path
    }

    fn effective_cursor_for(&self, mut win_id: u32) -> Option<u32> {
        for _ in 0..64 {
            let entry = self.windows.get(&win_id)?;
            if entry.cursor.is_some() {
                return entry.cursor;
            }
            if entry.parent == ROOT_WINDOW_ID || entry.parent == 0 {
                return None;
            }
            win_id = entry.parent;
        }
        None
    }

    fn register_cursor(&mut self, spec: cursor::Win32CursorSpec) -> u32 {
        let id = self.next_cursor_id;
        self.next_cursor_id = self.next_cursor_id.saturating_add(1);
        #[cfg(target_os = "windows")]
        let (hcursor, owned) = match (&self.host, &spec) {
            (Some(host), cursor::Win32CursorSpec::Standard(idc)) => (host.create_standard_cursor(*idc), false),
            (Some(host), cursor::Win32CursorSpec::Custom { width, height, hotspot_x, hotspot_y, bgra }) => {
                (host.create_rgba_cursor(*width, *height, *hotspot_x, *hotspot_y, bgra), true)
            }
            (None, _) => (0, false),
        };
        #[cfg(not(target_os = "windows"))]
        let (hcursor, owned) = (0usize, false);
        self.cursors.insert(id, Win32CursorRecord { spec, hcursor, owned });
        id
    }

    fn retire_cursor(&mut self, id: u32) {
        if let Some(rec) = self.cursors.remove(&id) {
            let _ = (&rec.spec, rec.hcursor, rec.owned);
            #[cfg(target_os = "windows")]
            if rec.owned && rec.hcursor != 0
                && let Some(host) = &self.host
            {
                host.destroy_cursor(rec.hcursor);
            }
        }
    }

    fn apply_win32_cursor(&mut self, surface_win: u32, cursor_id: Option<u32>) {
        if self.active_cursor_id == cursor_id && cursor_id.is_some() {
            return;
        }
        self.active_cursor_id = cursor_id;
        #[cfg(target_os = "windows")]
        if let Some(host) = &self.host {
            let hcur = cursor_id
                .and_then(|cid| self.cursors.get(&cid))
                .map_or(0, |r| r.hcursor);
            host.set_window_cursor(surface_win, hcur);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = surface_win;
    }

    fn move_pointer(
        &mut self,
        surface_win: u32,
        to: Option<u32>,
        (rx, ry): (i16, i16),
        (px, py): (i32, i32),
        state: u16,
        time_ms: u32,
    ) {
        let (ancestor, virt, inferior, nonlinear, nonlinear_virt) = (0u8, 1u8, 2u8, 3u8, 4u8);
        let from = std::mem::replace(&mut self.pointer_hover_win, to);
        if from == to {
            return;
        }
        let [left, entered] = [from, to].map(|w| self.nested_in(w));
        let shared = |w: &u32| left.contains(w) && entered.contains(w);
        let [end, middle] = if left.first().is_some_and(shared) || entered.first().is_some_and(shared) {
            [ancestor, virt]
        } else {
            [nonlinear, nonlinear_virt]
        };
        let detail = |i: usize, w: &u32| match i {
            0 if shared(w) => inferior,
            0 => end,
            _ => middle,
        };
        let crossed = |path: &[u32]| -> Vec<(u32, u8)> {
            path.iter()
                .enumerate()
                .filter(|(i, w)| *i == 0 || !shared(w))
                .map(|(i, w)| (*w, detail(i, w)))
                .collect()
        };
        let steps: Vec<_> = crossed(&left)
            .into_iter()
            .map(|s| (false, s))
            .chain(crossed(&entered).into_iter().rev().map(|s| (true, s)))
            .collect();
        for (is_enter, (window, detail)) in steps {
            let (surface, ox, oy) = self.surface_ancestor_and_offset(window).unwrap_or((window, 0, 0));
            self.push_event(X11EventKind::Crossing(X11CrossingEvent {
                entered: is_enter,
                detail,
                time_ms,
                root: ROOT_WINDOW_ID,
                window,
                child: 0,
                root_x: rx,
                root_y: ry,
                x: (px - ox).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                y: (py - oy).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                state,
                mode: 0,
                focus: self.keyboard_focus_win == Some(surface),
                same_screen: true,
            }));
        }
        if let Some(target) = to {
            let cid = self.effective_cursor_for(target);
            self.apply_win32_cursor(surface_win, cid);
        }
    }

    fn push_input(
        &mut self,
        kind: X11InputKind,
        detail: u8,
        time_ms: u32,
        window: u32,
        (rx, ry): (i16, i16),
        (x, y): (i16, i16),
        state: u16,
    ) {
        self.push_event(X11EventKind::Input(X11InputEvent {
            kind,
            detail,
            time_ms,
            root: ROOT_WINDOW_ID,
            window,
            child: 0,
            root_x: rx,
            root_y: ry,
            x,
            y,
            state,
            same_screen: true,
        }));
    }

    fn resolve_pointer_target(&self, surface_win: u32, px: i32, py: i32) -> (u32, i16, i16) {
        if let Some(grab_win) = self.pointer_grab_win {
            let (anc, ox, oy) = self.surface_ancestor_and_offset(grab_win).unwrap_or((grab_win, 0, 0));
            if anc == surface_win {
                return (
                    grab_win,
                    (px - ox).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                    (py - oy).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                );
            }
            return (
                grab_win,
                px.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                py.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
            );
        }
        let (target, tx, ty) = self.hit_test(surface_win, px, py);
        (
            target,
            tx.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
            ty.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
        )
    }

    /// Translates a raw `Win32Event` emitted by `hex_wnd_proc` into HexTk's event stream.
    pub(crate) fn translate_win32_event(&mut self, event: ffi::Win32Event) {
        use ffi::Win32Event as E;
        match event {
            E::CloseRequested { win_id, time_ms } => {
                self.last_time_ms = time_ms;
                self.push_event(X11EventKind::CloseRequested {
                    window: X11Window::from_parts(self.owner, win_id),
                    time_ms,
                });
            }
            E::Moved { win_id, x, y } => {
                let changed = self.windows.get_mut(&win_id).is_some_and(|w| {
                    let prev = (w.geometry.x, w.geometry.y);
                    w.geometry.x = x;
                    w.geometry.y = y;
                    prev != (x, y)
                });
                if changed {
                    self.emit_configure(win_id, false);
                }
            }
            E::Resized { win_id, width, height, maximized, minimized } => {
                let mut state_changed = false;
                if let Some(w) = self.windows.get_mut(&win_id) {
                    if !minimized {
                        w.geometry.width = width.max(1);
                        w.geometry.height = height.max(1);
                    }
                    state_changed = w.maximized != maximized || w.minimized != minimized;
                    w.maximized = maximized;
                    w.minimized = minimized;
                }
                if state_changed {
                    self.sync_window_chrome(win_id);
                    self.emit_wm_state_changed(win_id);
                }
                self.emit_configure(win_id, !minimized);
            }
            E::Expose { win_id, x, y, width, height } => {
                if !self.surfaces.is_gpu_bound(win_id)
                    && let Some(entry) = self.windows.get(&win_id)
                    && let Some(gdi) = &entry.gdi_surface
                {
                    gdi.repaint_rect(
                        entry.hwnd,
                        (i32::from(entry.geometry.x), i32::from(entry.geometry.y)),
                        i32::from(x.max(0)),
                        i32::from(y.max(0)),
                        u32::from(width),
                        u32::from(height),
                    );
                }
                self.push_event(X11EventKind::Expose {
                    window: win_id,
                    x: x.max(0) as u16,
                    y: y.max(0) as u16,
                    width,
                    height,
                    remaining: 0,
                });
            }
            E::Focus { win_id, focused } => {
                if focused {
                    self.keyboard_focus_win = Some(win_id);
                } else if self.keyboard_focus_win == Some(win_id) {
                    self.keyboard_focus_win = None;
                }
                self.push_event(X11EventKind::Focus { window: win_id, focused, detail: 3, mode: 0 });
                self.emit_wm_state_changed(win_id);
            }
            E::DpiChanged { win_id, dpi, x, y, width, height } => {
                let dpi = dpi.max(48);
                self.screen_dpi = dpi;
                if let Some(w) = self.windows.get_mut(&win_id) {
                    w.geometry = X11WindowGeometry {
                        x,
                        y,
                        width: width.max(1),
                        height: height.max(1),
                    };
                }
                if let Some(mon) = monitors::monitor_for_rect(
                    &self.monitors,
                    i32::from(x),
                    i32::from(y),
                    i32::from(width),
                    i32::from(height),
                ) {
                    let mon_id = mon.id;
                    if let Some(m) = self.monitors.iter_mut().find(|m| m.id == mon_id) {
                        m.dpi_x = dpi;
                        m.dpi_y = dpi;
                    }
                }
                if let Some(watch) = self.output_watch {
                    self.push_event(watch.screen_change());
                }
                self.emit_configure(win_id, true);
            }
            E::DisplayChanged => {
                self.refresh_monitors_from_os();
                if let Some(watch) = self.output_watch {
                    self.push_event(watch.screen_change());
                }
            }
            E::EnterSizeMove { win_id } => {
                if let Some(w) = self.windows.get_mut(&win_id) {
                    w.in_size_move = true;
                }
            }
            E::ModalTick { win_id } => {
                if let Some((w, h)) = self
                    .windows
                    .get(&win_id)
                    .filter(|e| e.mapped && e.in_size_move && !e.minimized)
                    .map(|e| (e.geometry.width, e.geometry.height))
                {
                    self.push_event(X11EventKind::Expose {
                        window: win_id,
                        x: 0,
                        y: 0,
                        width: w,
                        height: h,
                        remaining: 0,
                    });
                }
            }
            E::ExitSizeMove { win_id } => {
                if let Some(w) = self.windows.get_mut(&win_id) {
                    w.in_size_move = false;
                }
                self.emit_configure(win_id, true);
            }
            E::PointerMove { win_id, x, y, root_x, root_y, state, time_ms } => {
                self.last_time_ms = time_ms;
                self.pointer_surface_win = Some(win_id);
                self.pointer_pos = (x, y);
                self.pointer_root_pos = (root_x, root_y);
                self.pointer_state = state;
                let (hover_win, ..) = self.hit_test(win_id, i32::from(x), i32::from(y));
                self.move_pointer(win_id, Some(hover_win), (root_x, root_y), (i32::from(x), i32::from(y)), state, time_ms);
                let (target, tx, ty) = self.resolve_pointer_target(win_id, i32::from(x), i32::from(y));
                self.push_input(X11InputKind::Motion, 0, time_ms, target, (root_x, root_y), (tx, ty), state);
            }
            E::PointerLeave { win_id, time_ms } => {
                self.last_time_ms = time_ms;
                let (rx, ry) = self.pointer_root_pos;
                let (px, py) = self.pointer_pos;
                let state = self.pointer_state;
                self.move_pointer(win_id, None, (rx, ry), (i32::from(px), i32::from(py)), state, time_ms);
                if self.pointer_surface_win == Some(win_id) {
                    self.pointer_surface_win = None;
                }
                self.wheel.reset();
            }
            E::PointerButton { win_id, button, pressed, x, y, root_x, root_y, state, time_ms } => {
                self.last_time_ms = time_ms;
                self.pointer_surface_win = Some(win_id);
                self.pointer_pos = (x, y);
                self.pointer_root_pos = (root_x, root_y);
                let btn_bit = input::pointer_button_mask(button);
                let effective_state = if pressed {
                    state | btn_bit
                } else {
                    state & !btn_bit
                };
                self.pointer_state = effective_state;
                #[cfg(target_os = "windows")]
                if let Some(host) = &self.host {
                    if pressed {
                        if let Some(hwnd) = self.windows.get(&win_id).map(|w| w.hwnd).filter(|&h| h != 0) {
                            host.set_capture(hwnd);
                        }
                    } else if self.pointer_grab_win.is_none()
                        && (effective_state & (input::BTN_MASK_1 | input::BTN_MASK_2 | input::BTN_MASK_3)) == 0
                    {
                        host.release_capture();
                    }
                }
                let (target, tx, ty) = self.resolve_pointer_target(win_id, i32::from(x), i32::from(y));
                let kind = if pressed { X11InputKind::ButtonPress } else { X11InputKind::ButtonRelease };
                self.push_input(kind, button, time_ms, target, (root_x, root_y), (tx, ty), effective_state);
            }
            E::Wheel { win_id, horizontal, delta, x, y, root_x, root_y, state, time_ms } => {
                self.last_time_ms = time_ms;
                self.pointer_pos = (x, y);
                self.pointer_root_pos = (root_x, root_y);
                self.pointer_state = state;
                let (target, tx, ty) = self.resolve_pointer_target(win_id, i32::from(x), i32::from(y));
                for scroll_btn in self.wheel.push(horizontal, delta) {
                    self.push_input(X11InputKind::ButtonPress, scroll_btn, time_ms, target, (root_x, root_y), (tx, ty), state);
                    self.push_input(X11InputKind::ButtonRelease, scroll_btn, time_ms, target, (root_x, root_y), (tx, ty), state);
                }
            }
            E::Key { win_id, pressed, vk, scancode, extended, state, time_ms } => {
                self.last_time_ms = time_ms;
                let kc = input::win32_key_to_x11_keycode(vk, scancode, extended);
                if kc == 0 {
                    return;
                }
                let target = self.keyboard_focus_win.unwrap_or(win_id);
                let (rx, ry) = self.pointer_root_pos;
                let (px, py) = self.pointer_pos;
                let kind = if pressed { X11InputKind::KeyPress } else { X11InputKind::KeyRelease };
                self.push_input(kind, kc, time_ms, target, (rx, ry), (px, py), state);
            }
            E::InputLangChanged => {
                self.char_surrogates.reset();
                self.refresh_keymap_from_os();
                self.push_event(X11EventKind::MappingChanged(X11MappingChange {
                    kind: X11MappingKind::Keyboard,
                    first_keycode: 8,
                    count: 248,
                }));
            }
            E::ImeStartComposition { win_id } => {
                self.char_surrogates.reset();
                self.ime.emit(ime::Win32ImeEvent::PreeditStart { win_id });
            }
            E::ImeComposition { win_id, hwnd, lparam } => {
                #[cfg(target_os = "windows")]
                if let Some(host) = &self.host {
                    let (preedit, result) = host.read_ime_composition(hwnd, lparam);
                    if let Some(preedit) = preedit {
                        self.ime.emit(ime::Win32ImeEvent::PreeditChanged { win_id, preedit });
                    }
                    if let Some(text) = result {
                        self.ime.emit(ime::Win32ImeEvent::Commit { win_id, text });
                    }
                }
                #[cfg(not(target_os = "windows"))]
                let _ = (win_id, hwnd, lparam);
            }
            E::ImeEndComposition { win_id } => {
                self.ime.emit(ime::Win32ImeEvent::PreeditEnd { win_id });
            }
            E::CharInput { win_id, utf16_unit } => {
                if let Some(ch) = self.char_surrogates.push(utf16_unit) {
                    self.ime.emit(ime::Win32ImeEvent::Commit { win_id, text: ch.to_string() });
                }
            }
            E::SettingChanged => {
                let _ = self.theme_sync.on_setting_change(None);
                let dark = self.theme_sync.current_snapshot().variant.is_dark();
                self.sync_all_windows_dark_mode(dark);
            }
            E::DwmColorizationChanged { argb } => {
                let _ = self.theme_sync.on_dwm_colorization_changed(argb);
            }
            E::Destroyed { win_id } => {
                self.surfaces.remove(win_id);
                if let Some(w) = self.windows.get_mut(&win_id) {
                    w.hwnd = 0;
                    w.mapped = false;
                }
                if self.keyboard_focus_win == Some(win_id) {
                    self.keyboard_focus_win = None;
                }
                if self.pointer_surface_win == Some(win_id) {
                    self.pointer_surface_win = None;
                }
                if self.pointer_hover_win == Some(win_id) {
                    self.pointer_hover_win = None;
                }
                if self.pointer_grab_win == Some(win_id) {
                    self.pointer_grab_win = None;
                }
                self.push_event(X11EventKind::Destroy { event_window: win_id, window: win_id });
            }
        }
    }

    pub(crate) fn pump_events(&mut self) {
        #[cfg(target_os = "windows")]
        {
            let events = self.host.as_ref().map_or_else(Vec::new, ffi::Win32Host::pump_messages);
            for ev in events {
                self.translate_win32_event(ev);
            }
            for cmd in self.ime.drain_commands() {
                if let Some(host) = &self.host {
                    match cmd {
                        ime::Win32ImeCommand::SetCursorLocation { win_id, rect } => {
                            if let Some(hwnd) = self.windows.get(&win_id).map(|w| w.hwnd).filter(|&h| h != 0) {
                                host.set_ime_caret_rect(hwnd, rect.x, rect.y, rect.width, rect.height);
                            }
                        }
                        ime::Win32ImeCommand::Cancel { win_id } => {
                            if let Some(hwnd) = self.windows.get(&win_id).map(|w| w.hwnd).filter(|&h| h != 0) {
                                host.cancel_ime_composition(hwnd);
                            }
                        }
                    }
                }
            }
            if let Some(drag) = self.dnd.pop_outbound_drag()
                && let Some(host) = &self.host
            {
                host.run_outbound_drag(drag, &self.dnd);
            }
        }
    }

    pub(crate) fn wait_for_work(&self, timeout: Duration) {
        #[cfg(target_os = "windows")]
        if let Some(host) = &self.host {
            let ms = timeout.as_millis().min(u128::from(ffi::Dword::MAX - 1)) as ffi::Dword;
            host.wait_for_messages(ms);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = timeout;
    }

    pub(crate) fn drain_observed_events(&mut self) -> Vec<crate::x11::X11ObservedMessage> {
        self.pump_events();
        self.pending_events
            .drain(..)
            .map(crate::x11::X11ObservedMessage::unqualified_event)
            .collect()
    }

    fn ensure_native_hwnd(&mut self, win_id: u32) -> Result<usize, X11Error> {
        #[cfg(target_os = "windows")]
        {
            let Some(existing) = self.windows.get(&win_id) else {
                return Err(err_invalid("win32: unknown window"));
            };
            if existing.hwnd != 0 || existing.input_only || existing.parent != ROOT_WINDOW_ID {
                return Ok(existing.hwnd);
            }
            let Some(host) = &self.host else {
                return Ok(0);
            };
            let (style, ex_style) = existing.styles();
            let is_csd = existing.is_csd();
            let chrome_cfg = existing.chrome.clone();
            let is_popup = matches!(existing.role, Win32WindowRole::Popup);
            let maximized = existing.maximized;
            let fullscreen = existing.fullscreen;
            let title = existing.title.clone();
            let geom = existing.geometry;
            let owner_hwnd = existing
                .transient_for
                .and_then(|tid| self.windows.get(&tid))
                .map_or(0, |t| t.hwnd);
            let constraints = existing.constraints;
            let hwnd = host.create_window(
                win_id,
                &title,
                style,
                ex_style,
                is_csd,
                i32::from(geom.x),
                i32::from(geom.y),
                i32::from(geom.width),
                i32::from(geom.height),
                owner_hwnd,
            )?;
            host.set_constraints(win_id, constraints);
            host.set_window_chrome(win_id, hwnd, chrome_cfg, is_popup, maximized, fullscreen);
            host.register_drop_target(hwnd, win_id, self.dnd.clone());
            if self.clipboard.owner_hwnd().is_none() {
                let _ = self.clipboard.attach_window(hwnd);
            }
            let hinstance = host.hinstance();
            if let Some(entry) = self.windows.get_mut(&win_id) {
                entry.hwnd = hwnd;
            }
            self.surfaces.register(win_id, Win32SurfaceHandles { hinstance, hwnd });
            Ok(hwnd)
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(self.windows.get(&win_id).map_or(0, |w| w.hwnd))
        }
    }

    fn destroy_native_hwnd(&mut self, win_id: u32) {
        let hwnd = self.windows.get_mut(&win_id).map_or(0, |w| std::mem::replace(&mut w.hwnd, 0));
        self.surfaces.remove(win_id);
        #[cfg(target_os = "windows")]
        if hwnd != 0
            && let Some(host) = &self.host
        {
            if self.clipboard.owner_hwnd() == Some(hwnd) {
                self.clipboard.detach_window(hwnd);
            }
            host.revoke_drop_target(hwnd);
            host.destroy_window(hwnd);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = hwnd;
    }

    fn alloc_window(
        &mut self,
        parent: u32,
        geometry: X11WindowGeometry,
        events: X11EventMask,
        input_only: bool,
        override_redirect: bool,
        alpha: bool,
    ) -> Result<(X11Window, X11Request), X11Error> {
        let id = self.next_window_id;
        self.next_window_id = self.next_window_id.saturating_add(1);
        let role = if parent != ROOT_WINDOW_ID {
            Win32WindowRole::Child
        } else if override_redirect {
            Win32WindowRole::Popup
        } else {
            Win32WindowRole::Toplevel
        };
        self.windows.insert(
            id,
            Win32WindowEntry::new(parent, geometry, events, role, input_only, override_redirect, alpha),
        );
        if let Some(p) = self.windows.get_mut(&parent) {
            p.children.push(id);
        }
        if parent == ROOT_WINDOW_ID && !input_only && !override_redirect {
            self.ensure_native_hwnd(id)?;
        }
        let req = self.next_request(1);
        Ok((X11Window::from_parts(self.owner, id), req))
    }

    fn window_root_offset(&self, mut win_id: u32) -> (i32, i32) {
        let (mut ox, mut oy) = (0i32, 0i32);
        for _ in 0..64 {
            let Some(entry) = self.windows.get(&win_id) else { break };
            if win_id == ROOT_WINDOW_ID {
                break;
            }
            ox += i32::from(entry.geometry.x);
            oy += i32::from(entry.geometry.y);
            if entry.parent == ROOT_WINDOW_ID || entry.parent == 0 {
                break;
            }
            win_id = entry.parent;
        }
        (ox, oy)
    }

    fn current_cursor_pos(&self) -> (i16, i16) {
        #[cfg(target_os = "windows")]
        if let Some(host) = &self.host {
            return host.api().cursor_pos();
        }
        (0, 0)
    }

    fn geometry_obs(&mut self, window: X11PeerWindow, id: u32) -> X11GeometryObservation {
        let (geometry, depth) = self
            .windows
            .get(&id)
            .map(|w| (w.geometry, if w.alpha { 32 } else { 24 }))
            .unwrap_or((X11WindowGeometry { x: 0, y: 0, width: 1, height: 1 }, 24));
        X11GeometryObservation {
            window,
            request: self.next_request(14),
            root: X11PeerWindow::from_parts(self.owner, ROOT_WINDOW_ID),
            depth,
            geometry,
            border_width: 0,
        }
    }

    fn tree_obs(&mut self, window: X11PeerWindow, id: u32) -> X11TreeObservation {
        let owner = self.owner;
        let (parent, children) = self
            .windows
            .get(&id)
            .map(|w| {
                (
                    (w.parent != 0).then(|| X11PeerWindow::from_parts(owner, w.parent)),
                    w.children.iter().map(|&c| X11PeerWindow::from_parts(owner, c)).collect(),
                )
            })
            .unwrap_or((None, Vec::new()));
        X11TreeObservation {
            window,
            request: self.next_request(15),
            root: X11PeerWindow::from_parts(owner, ROOT_WINDOW_ID),
            parent,
            children,
        }
    }

    fn attributes_obs(&mut self, window: X11PeerWindow, id: u32) -> X11WindowAttributes {
        let request = self.next_request(3);
        let e = self.windows.get(&id);
        let mask = e.map_or(0, |e| e.events.bits());
        X11WindowAttributes {
            window,
            request,
            visual_id: if e.is_some_and(|e| e.alpha) { VISUAL_ARGB32_ID } else { VISUAL_RGB24_ID },
            input_only: e.is_some_and(|e| e.input_only),
            bit_gravity: 0,
            window_gravity: 1,
            backing_store: 0,
            backing_planes: 0,
            backing_pixel: 0,
            save_under: false,
            map_is_installed: true,
            map_state: if e.is_some_and(|e| e.mapped && !e.minimized) {
                X11WindowMapState::Viewable
            } else {
                X11WindowMapState::Unmapped
            },
            override_redirect: e.is_some_and(|e| e.override_redirect),
            colormap: 1,
            all_event_masks: mask,
            your_event_mask: mask,
            do_not_propagate_mask: 0,
        }
    }

    fn pointer_obs(
        &mut self,
        window: X11PeerWindow,
        (rx, ry): (i16, i16),
        (x, y): (i16, i16),
    ) -> X11PointerObservation {
        X11PointerObservation {
            window,
            request: self.next_request(38),
            root: X11PeerWindow::from_parts(self.owner, ROOT_WINDOW_ID),
            child: self.pointer_hover_win.map(|id| X11PeerWindow::from_parts(self.owner, id)),
            same_screen: true,
            root_x: rx,
            root_y: ry,
            x,
            y,
            modifiers: self.pointer_state,
        }
    }

    fn synthesize_property_reply(&mut self, win_id: u32, name: &[u8]) -> Option<X11PropertyReply> {
        let owner = self.owner;
        match name {
            b"_NET_WM_STATE" => {
                let w = self.windows.get(&win_id)?;
                let (focused, maximized, fullscreen, topmost) = (
                    self.keyboard_focus_win == Some(win_id),
                    w.maximized,
                    w.fullscreen,
                    w.topmost,
                );
                let mut atoms = Vec::new();
                if focused {
                    atoms.push(self.intern_atom_bytes(b"_NET_WM_STATE_FOCUSED"));
                }
                if maximized {
                    atoms.push(self.intern_atom_bytes(b"_NET_WM_STATE_MAXIMIZED_HORZ"));
                    atoms.push(self.intern_atom_bytes(b"_NET_WM_STATE_MAXIMIZED_VERT"));
                }
                if fullscreen {
                    atoms.push(self.intern_atom_bytes(b"_NET_WM_STATE_FULLSCREEN"));
                }
                if topmost {
                    atoms.push(self.intern_atom_bytes(b"_NET_WM_STATE_ABOVE"));
                }
                let atom_type = self.intern_atom_bytes(b"ATOM");
                Some(X11PropertyReply {
                    property_type: Some(X11Atom::from_parts(owner, atom_type)),
                    format: 32,
                    data: X11PropertyData::from_words(atoms).ok(),
                    bytes_after: 0,
                    deleted: false,
                    request: self.next_request(20),
                })
            }
            b"_NET_WM_NAME" | b"WM_NAME" => {
                let title = self.windows.get(&win_id)?.title.as_bytes().to_vec();
                let utf8 = self.intern_atom_bytes(b"UTF8_STRING");
                Some(X11PropertyReply {
                    property_type: Some(X11Atom::from_parts(owner, utf8)),
                    format: 8,
                    data: X11PropertyData::from_bytes(title).ok(),
                    bytes_after: 0,
                    deleted: false,
                    request: self.next_request(20),
                })
            }
            _ => None,
        }
    }

    fn build_desktop_settings(&self) -> X11DesktopSettings {
        X11DesktopSettings {
            selection: None,
            property: None,
            manager: None,
            final_manager: None,
            serial: None,
            window_scale: Some(self.dpi_scale_factor()),
            stable_owner: true,
            bytes: Arc::from([]),
            error: None,
            requests: Vec::new(),
            entries: Vec::new(),
        }
    }

    fn build_output_snapshot(&self) -> X11OutputSnapshot {
        monitors::build_output_snapshot(
            self.owner,
            ROOT_WINDOW_ID,
            self.last_time_ms,
            &self.monitors,
            self.screen_width,
            self.screen_height,
            self.screen_dpi,
            self.build_desktop_settings(),
        )
    }

    fn build_core_keymap(&self, req: X11KeyboardMappingRequest) -> X11CoreKeymap {
        let (first, columns) = (req.first_keycode(), 4u8);
        let mut symbols = Vec::with_capacity(usize::from(req.keycode_count()) * usize::from(columns));
        for offset in 0..req.keycode_count() {
            let row = self.keymap_table[usize::from(first.saturating_add(offset))];
            symbols.extend_from_slice(&row);
        }
        X11CoreKeymap::from_parts(req, columns, symbols)
    }

    fn build_modifier_map(&self, req: X11ModifierMappingRequest) -> X11CoreModifierMap {
        X11CoreModifierMap::from_parts(
            req.range(),
            2,
            vec![50, 62, 66, 0, 37, 105, 64, 0, 77, 0, 0, 0, 133, 134, 108, 0],
        )
    }

    fn poll_events<T>(
        &mut self,
        maximum: usize,
        map: impl Fn(X11Event) -> T,
    ) -> Result<X11MessagePollReport<T>, X11Error> {
        if maximum == 0 || maximum > MAX_X11_WORKER_POLL_MESSAGES {
            return Err(ToolkitError::message(
                ErrorDomain::Native,
                ErrorKind::Overflow,
                "win32: limit: worker message poll count",
            ));
        }
        let mut messages = Vec::with_capacity(maximum);
        let mut polls = 0usize;
        for _ in 0..maximum {
            polls += 1;
            if let Some(ev) = self.pending_events.pop_front() {
                messages.push(map(ev));
            } else {
                break;
            }
        }
        let stop = if messages.len() == maximum {
            X11MessagePollStop::MessageLimit
        } else {
            X11MessagePollStop::NoCompleteMessage
        };
        Ok(X11MessagePollReport { maximum, polls, messages, stop, failure: None })
    }

    fn apply_window_title(&mut self, win_id: u32, title: &str) {
        let hwnd = self.windows.get_mut(&win_id).map_or(0, |w| {
            w.title.clear();
            w.title.push_str(title);
            w.hwnd
        });
        #[cfg(target_os = "windows")]
        if hwnd != 0
            && let Some(host) = &self.host
        {
            host.set_title(hwnd, title);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = hwnd;
    }

    fn apply_window_geometry(&self, win_id: u32) {
        #[cfg(target_os = "windows")]
        if let (Some(host), Some(entry)) = (&self.host, self.windows.get(&win_id))
            && entry.hwnd != 0
        {
            let (style, ex_style) = entry.styles();
            host.set_geometry(
                entry.hwnd,
                style,
                ex_style,
                entry.is_csd() || entry.fullscreen,
                i32::from(entry.geometry.x),
                i32::from(entry.geometry.y),
                i32::from(entry.geometry.width),
                i32::from(entry.geometry.height),
            );
        }
        #[cfg(not(target_os = "windows"))]
        let _ = win_id;
    }

    fn sync_window_chrome(&self, win_id: u32) {
        #[cfg(target_os = "windows")]
        if let (Some(host), Some(entry)) = (&self.host, self.windows.get(&win_id)) {
            host.set_window_chrome(
                win_id,
                entry.hwnd,
                entry.chrome.clone(),
                matches!(entry.role, Win32WindowRole::Popup),
                entry.maximized,
                entry.fullscreen,
            );
        }
        #[cfg(not(target_os = "windows"))]
        let _ = win_id;
    }

    fn sync_all_windows_dark_mode(&mut self, dark_mode: bool) {
        let mut to_sync = Vec::new();
        for (&id, entry) in &mut self.windows {
            if entry.chrome.dark_mode != dark_mode {
                entry.chrome.dark_mode = dark_mode;
                if entry.hwnd != 0 {
                    to_sync.push(id);
                }
            }
        }
        for id in to_sync {
            self.sync_window_chrome(id);
        }
    }

    fn apply_show_cmd(&self, win_id: u32, cmd: i32) {
        #[cfg(target_os = "windows")]
        if let (Some(host), Some(entry)) = (&self.host, self.windows.get(&win_id))
            && entry.hwnd != 0
        {
            host.show_window(entry.hwnd, cmd);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (win_id, cmd);
    }

    fn apply_window_control(&mut self, win_id: u32, action: X11WindowControl) -> bool {
        let Some(entry) = self.windows.get_mut(&win_id) else { return false };
        match action {
            X11WindowControl::Maximize
            | X11WindowControl::State {
                state: X11WmStateHint::MaximizedHorizontal | X11WmStateHint::MaximizedVertical,
                enabled: true,
            } => {
                entry.maximized = true;
                entry.minimized = false;
                self.apply_show_cmd(win_id, ffi::SW_SHOWMAXIMIZED);
                self.sync_window_chrome(win_id);
                self.emit_wm_state_changed(win_id);
                true
            }
            X11WindowControl::Restore
            | X11WindowControl::State {
                state: X11WmStateHint::MaximizedHorizontal | X11WmStateHint::MaximizedVertical,
                enabled: false,
            } => {
                entry.maximized = false;
                entry.minimized = false;
                self.apply_show_cmd(win_id, ffi::SW_RESTORE);
                self.sync_window_chrome(win_id);
                self.emit_wm_state_changed(win_id);
                true
            }
            X11WindowControl::Minimize => {
                entry.minimized = true;
                self.apply_show_cmd(win_id, ffi::SW_SHOWMINIMIZED);
                self.emit_wm_state_changed(win_id);
                true
            }
            X11WindowControl::State { state: X11WmStateHint::Fullscreen, enabled } => {
                if enabled && !entry.fullscreen {
                    entry.pre_fullscreen_geometry = Some(entry.geometry);
                    entry.fullscreen = true;
                    entry.geometry = X11WindowGeometry {
                        x: 0,
                        y: 0,
                        width: self.screen_width,
                        height: self.screen_height,
                    };
                    #[cfg(target_os = "windows")]
                    if let (Some(host), Some(e)) = (&self.host, self.windows.get(&win_id))
                        && e.hwnd != 0
                    {
                        let (st, ex) = e.styles();
                        host.set_window_styles(e.hwnd, st, ex);
                    }
                    self.apply_window_geometry(win_id);
                    self.sync_window_chrome(win_id);
                    self.emit_wm_state_changed(win_id);
                    self.emit_configure(win_id, true);
                } else if !enabled && entry.fullscreen {
                    entry.fullscreen = false;
                    if let Some(prev) = entry.pre_fullscreen_geometry.take() {
                        entry.geometry = prev;
                    }
                    #[cfg(target_os = "windows")]
                    if let (Some(host), Some(e)) = (&self.host, self.windows.get(&win_id))
                        && e.hwnd != 0
                    {
                        let (st, ex) = e.styles();
                        host.set_window_styles(e.hwnd, st, ex);
                    }
                    self.apply_window_geometry(win_id);
                    self.sync_window_chrome(win_id);
                    self.emit_wm_state_changed(win_id);
                    self.emit_configure(win_id, true);
                }
                true
            }
            X11WindowControl::Move { .. } => {
                let hwnd = entry.hwnd;
                #[cfg(target_os = "windows")]
                if hwnd != 0
                    && let Some(host) = &self.host
                {
                    return host.begin_native_move(hwnd);
                }
                #[cfg(not(target_os = "windows"))]
                let _ = hwnd;
                true
            }
            X11WindowControl::Resize { direction, .. } => {
                let hwnd = entry.hwnd;
                let ht = chrome::resize_edge_to_ht(direction);
                #[cfg(target_os = "windows")]
                if hwnd != 0
                    && let Some(host) = &self.host
                {
                    return host.begin_native_resize(hwnd, ht);
                }
                #[cfg(not(target_os = "windows"))]
                let _ = (hwnd, ht);
                true
            }
            X11WindowControl::WindowMenu { root_x, root_y, .. }
            | X11WindowControl::WindowMenuForDevice { root_x, root_y, .. } => {
                let hwnd = entry.hwnd;
                #[cfg(target_os = "windows")]
                if hwnd != 0
                    && let Some(host) = &self.host
                {
                    return host.show_native_window_menu(hwnd, root_x, root_y);
                }
                #[cfg(not(target_os = "windows"))]
                let _ = (hwnd, root_x, root_y);
                true
            }
            X11WindowControl::WindowMenuSupport { .. } => true,
            X11WindowControl::State { state: X11WmStateHint::Above, enabled } => {
                entry.topmost = enabled;
                self.emit_wm_state_changed(win_id);
                true
            }
            X11WindowControl::Activate { .. } => {
                let hwnd = entry.hwnd;
                #[cfg(target_os = "windows")]
                if hwnd != 0
                    && let Some(host) = &self.host
                {
                    host.show_window(hwnd, ffi::SW_SHOW);
                    host.set_focus(hwnd);
                }
                #[cfg(not(target_os = "windows"))]
                let _ = hwnd;
                true
            }
            X11WindowControl::Close { time } => {
                self.push_event(X11EventKind::CloseRequested {
                    window: X11Window::from_parts(self.owner, win_id),
                    time_ms: time.value(),
                });
                true
            }
            _ => true,
        }
    }

    pub(crate) fn execute(
        &mut self,
        op: X11Operation,
    ) -> (Result<X11OperationResult, X11WorkerError>, bool) {
        if self.closed {
            return (
                Err(ToolkitError::new(
                    ErrorDomain::Native,
                    ErrorKind::Unavailable,
                    "win32: connection closed",
                )),
                true,
            );
        }
        self.pump_events();
        let res = self.run_op(op);
        (
            res.map_err(|e| {
                ToolkitError::message(
                    ErrorDomain::Native,
                    ErrorKind::Io,
                    format!("x11 worker: connection: {:?}", Arc::new(e)),
                )
            }),
            self.closed,
        )
    }

    fn run_op(&mut self, op: X11Operation) -> Result<X11OperationResult, X11Error> {
        use X11Operation as O;
        use X11OperationResult as R;
        let owner = self.owner;
        match op {
            O::ConfigureCursorPolicy(current) => Ok(R::CursorPolicyChanged {
                previous: std::mem::replace(&mut self.cursor_policy, current),
                current,
            }),
            O::QueryCursorCapabilities => Ok(R::CursorCapabilities(X11CursorCapabilities {
                policy: self.cursor_policy,
                argb: true,
                animation: false,
            })),
            O::CreateCursor(image) => {
                let id = self.register_cursor(cursor::cursor_image_to_spec(&image));
                Ok(R::CursorCreated(X11CursorLease::from_parts(owner, id)))
            }
            O::CreateGlyphCursor(glyph) => {
                let id = self.register_cursor(cursor::Win32CursorSpec::Standard(
                    cursor::x11_glyph_to_win32_idc(glyph),
                ));
                Ok(R::CursorCreated(X11CursorLease::from_parts(owner, id)))
            }
            O::CreateAnimatedCursor(frames) => {
                let spec = frames
                    .first()
                    .map(|f| cursor::cursor_image_to_spec(&f.image))
                    .unwrap_or(cursor::Win32CursorSpec::Standard(ffi::IDC_ARROW));
                let id = self.register_cursor(spec);
                Ok(R::CursorCreated(X11CursorLease::from_parts(owner, id)))
            }
            O::RetireCursor(lease) => {
                self.retire_cursor(lease.id());
                Ok(R::CursorRetired)
            }
            O::ReplaceCursor { .. } => Ok(R::CursorReplaced(false)),
            O::InstallOwnedCursor { window, cursor } => {
                let cid = cursor.map(X11CursorLease::id);
                if let Some(entry) = self.windows.get_mut(&window.id()) {
                    entry.cursor = cid;
                }
                if self.pointer_hover_win == Some(window.id())
                    && let Some(surface) = self.pointer_surface_win
                {
                    let eff = self.effective_cursor_for(window.id());
                    self.apply_win32_cursor(surface, eff);
                }
                Ok(R::CursorInstalled)
            }
            O::QueryInputDevices
            | O::GrabInputDevice { .. }
            | O::UngrabCurrentInputDevice { .. }
            | O::QueryInputDetails(_)
            | O::QueryInputTool { .. }
            | O::QueryInputPointer { .. }
            | O::WarpInputPointer { .. }
            | O::AcquireDragGrab { .. }
            | O::RetireDragGrab(_)
            | O::ChangeDragCursor { .. } => {
                Err(err_unsupported("XInput2/X11 drag-grab not applicable on Win32"))
            }
            O::GrabPointerWithCursor { window, image, .. }
            | O::GrabPointerWithCursorConfined { window, image, .. } => {
                self.pointer_grab_win = Some(window.id());
                let cid = self.register_cursor(cursor::cursor_image_to_spec(&image));
                let surface = self.surface_ancestor_and_offset(window.id()).map_or(window.id(), |a| a.0);
                self.apply_win32_cursor(surface, Some(cid));
                #[cfg(target_os = "windows")]
                if let (Some(host), Some(hwnd)) = (
                    &self.host,
                    self.windows.get(&surface).map(|w| w.hwnd).filter(|&h| h != 0),
                ) {
                    host.set_capture(hwnd);
                }
                Ok(R::PointerCursorGrab(X11CoreGrabObservation {
                    window,
                    pointer: true,
                    status: X11CoreGrabStatus::Success,
                    request: self.next_request(26),
                }))
            }
            O::WindowHint { window, operation } => {
                use X11WindowHintOperation::{Delete, Replace};
                match operation {
                    Replace { name, data, .. } if name.as_bytes() == b"_NET_WM_NAME" => {
                        if let Ok(title) = std::str::from_utf8(data.encoded()) {
                            self.apply_window_title(window.id(), title);
                        }
                    }
                    Delete { name } if name.as_bytes() == b"_NET_WM_NAME" => {
                        self.apply_window_title(window.id(), "");
                    }
                    Replace { name, data, .. } if name.as_bytes() == b"_NET_WM_WINDOW_TYPE" => {
                        let popup_atoms = [
                            self.intern_atom_bytes(b"_NET_WM_WINDOW_TYPE_POPUP_MENU"),
                            self.intern_atom_bytes(b"_NET_WM_WINDOW_TYPE_DROPDOWN_MENU"),
                            self.intern_atom_bytes(b"_NET_WM_WINDOW_TYPE_MENU"),
                            self.intern_atom_bytes(b"_NET_WM_WINDOW_TYPE_TOOLTIP"),
                        ];
                        let tool_atom = self.intern_atom_bytes(b"_NET_WM_WINDOW_TYPE_UTILITY");
                        if let Some(first) = data.encoded().get(..4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes)
                            && let Some(entry) = self.windows.get_mut(&window.id())
                        {
                            if popup_atoms.contains(&first) {
                                entry.role = Win32WindowRole::Popup;
                            } else if first == tool_atom {
                                entry.role = Win32WindowRole::Tool;
                            }
                        }
                    }
                    Replace { name, data, .. } if name.as_bytes() == b"WM_TRANSIENT_FOR" => {
                        let parent = data.encoded().try_into().ok().map(u32::from_le_bytes);
                        if let Some(entry) = self.windows.get_mut(&window.id()) {
                            entry.transient_for = parent;
                        }
                    }
                    Delete { name } if name.as_bytes() == b"WM_TRANSIENT_FOR" => {
                        if let Some(entry) = self.windows.get_mut(&window.id()) {
                            entry.transient_for = None;
                        }
                    }
                    _ => {}
                }
                Ok(R::WindowHintSet)
            }
            O::Desktop(d_op) => self.run_desktop_op(d_op).map(R::Desktop),
            O::WindowCore { window, operation } => self.run_window_core(window, operation).map(R::WindowCore),
            O::Create { geometry, events } => {
                let (window, request) = self.alloc_window(ROOT_WINDOW_ID, geometry, events, false, false, false)?;
                Ok(R::Created { window, request, screen: self.setup().screens[0] })
            }
            O::CreateOutput { parent, geometry, events, override_redirect } => {
                let (window, request) = self.alloc_window(parent.id(), geometry, events, false, override_redirect, false)?;
                Ok(R::Created { window, request, screen: self.setup().screens[0] })
            }
            O::CreateOutputWithVisual { parent, geometry, events, visual, override_redirect } => {
                let (window, request) = self.alloc_window(parent.id(), geometry, events, false, override_redirect, visual.depth == 32)?;
                Ok(R::Created { window, request, screen: self.setup().screens[0] })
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
                if self.windows.get(&id).is_some_and(|w| w.parent == ROOT_WINDOW_ID && !w.input_only && w.hwnd == 0) {
                    self.ensure_native_hwnd(id)?;
                }
                let (override_redirect, show_cmd, geom) = if let Some(entry) = self.windows.get_mut(&id) {
                    entry.mapped = true;
                    let cmd = if matches!(entry.role, Win32WindowRole::Popup) {
                        ffi::SW_SHOWNOACTIVATE
                    } else if entry.maximized {
                        ffi::SW_SHOWMAXIMIZED
                    } else {
                        ffi::SW_SHOWNORMAL
                    };
                    (entry.override_redirect, cmd, entry.geometry)
                } else {
                    return Err(err_invalid("win32: unknown window"));
                };
                self.apply_show_cmd(id, show_cmd);
                self.push_event(X11EventKind::Map { event_window: id, window: id, override_redirect });
                self.push_event(X11EventKind::Expose {
                    window: id,
                    x: 0,
                    y: 0,
                    width: geom.width,
                    height: geom.height,
                    remaining: 0,
                });
                Ok(R::Mapped(self.next_request(8)))
            }
            O::Configure { window, geometry } => {
                let id = window.id();
                if let Some(entry) = self.windows.get_mut(&id) {
                    entry.geometry = geometry;
                }
                self.apply_window_geometry(id);
                Ok(R::Configured(self.next_request(12)))
            }
            O::Destroy(window) => {
                let id = window.id();
                self.destroy_native_hwnd(id);
                if let Some(entry) = self.windows.remove(&id)
                    && let Some(parent) = self.windows.get_mut(&entry.parent)
                {
                    parent.children.retain(|&c| c != id);
                }
                if self.keyboard_focus_win == Some(id) {
                    self.keyboard_focus_win = None;
                }
                Ok(R::Destroyed(self.next_request(4)))
            }
            O::Synchronize => {
                self.pump_events();
                Ok(R::Synchronized(X11SyncReport {
                    request: self.next_request(43),
                    errors: Vec::new(),
                    omitted: 0,
                }))
            }
            O::RequestSerialSnapshot => Ok(R::RequestSerial(X11RequestSerial::from_parts(owner, self.next_seq))),
            O::ReadImage { window, rectangle } => {
                let (w, h) = (u32::from(rectangle.width).max(1), u32::from(rectangle.height).max(1));
                if let Some((anc_id, ox, oy)) = self.surface_ancestor_and_offset(window.id())
                    && let Some(gdi) = self.windows.get(&anc_id).and_then(|e| e.gdi_surface.as_ref())
                    && let Some(surf) = gdi.read_rect_rgba(ox + i32::from(rectangle.x), oy + i32::from(rectangle.y), w, h)
                {
                    return Ok(R::ImageReadback(Box::new(Ok(surf))));
                }
                let dims = PixelDimensions::new(w, h).map_err(|_| err_invalid("readback dimensions"))?;
                let surf = CpuSurface::new(dims, RgbaPixel::BLACK).map_err(|_| err_invalid("readback surface"))?;
                Ok(R::ImageReadback(Box::new(Ok(surf))))
            }
            O::SetInputFocus { destination, .. } => {
                let target = match destination {
                    X11FocusDestination::Owned(w) => Some(w.id()),
                    X11FocusDestination::Peer(w) => Some(w.id()),
                    X11FocusDestination::None | X11FocusDestination::PointerRoot => None,
                };
                self.keyboard_focus_win = target;
                #[cfg(target_os = "windows")]
                if let (Some(host), Some(hwnd)) = (
                    &self.host,
                    target.and_then(|id| self.windows.get(&id)).map(|w| w.hwnd).filter(|&h| h != 0),
                ) {
                    host.set_focus(hwnd);
                }
                Ok(R::InputFocusSent(self.next_request(42)))
            }
            O::GetInputFocus => Ok(R::InputFocusObserved(X11FocusState {
                focus: self.keyboard_focus_win.map_or(X11ObservedFocus::PointerRoot, |id| {
                    X11ObservedFocus::Window(X11PeerWindow::from_parts(owner, id))
                }),
                revert_to: X11FocusRevert::Parent,
            })),
            O::ReadNextMessage => self
                .pending_events
                .pop_front()
                .map(|e| R::Message(X11ServerMessage::Event(e)))
                .ok_or_else(err_would_block),
            O::ReadObservedMessage => self
                .pending_events
                .pop_front()
                .map(|e| R::ObservedMessage(X11ObservedMessage::unqualified_event(e)))
                .ok_or_else(err_would_block),
            O::PollMessages { maximum } => self.poll_events(maximum, X11ServerMessage::Event).map(R::MessagesPolled),
            O::PollObservedMessages { maximum } => self
                .poll_events(maximum, X11ObservedMessage::unqualified_event)
                .map(R::ObservedMessagesPolled),
            O::KeyboardMapping => {
                let range = X11KeyboardRange::from_setup(&self.setup()).map_err(|_| err_invalid("keyboard range"))?;
                let req = X11KeyboardMappingRequest::all(range).map_err(|_| err_invalid("keyboard request"))?;
                Ok(R::KeyboardMapped(self.build_core_keymap(req)))
            }
            O::GetKeyboardMapping(req) => Ok(R::KeyboardMapped(self.build_core_keymap(req))),
            O::ModifierMapping => {
                let range = X11KeyboardRange::from_setup(&self.setup()).map_err(|_| err_invalid("modifier range"))?;
                Ok(R::ModifiersMapped(self.build_modifier_map(X11ModifierMappingRequest::new(range))))
            }
            O::GetModifierMapping(req) => Ok(R::ModifiersMapped(self.build_modifier_map(req))),
            O::QueryGpuProtocol { .. }
            | O::QueryDri3Modifiers { .. }
            | O::SelectPresentEvents { .. }
            | O::DeselectPresentEvents(_)
            | O::QueryPresentCapabilities(_)
            | O::NotifyPresentMsc { .. } => {
                Err(err_unsupported("X11 DRI3/Present extensions not applicable on Win32"))
            }
            O::DiscoverOutputs(_) | O::DiscoverOutputsOnScreen { .. } => {
                self.refresh_monitors_from_os();
                Ok(R::OutputsDiscovered(self.build_output_snapshot()))
            }
            O::SetOutputScale { .. } | O::ClearOutputScale(_) => Ok(R::OutputScaleSet),
            O::ObserveDesktopSettings { .. } => Ok(R::DesktopSettings(self.build_desktop_settings())),
            O::WatchOutputs => {
                let watch = X11OutputWatch::from_parts(owner, ROOT_WINDOW_ID, 0);
                self.output_watch = Some(watch);
                Ok(R::OutputWatchInstalled(watch))
            }
            O::UnwatchOutputs(_) => {
                self.output_watch = None;
                Ok(R::OutputWatchRemoved)
            }
            O::CurrentOutputWatch => Ok(R::OutputWatchCurrent(self.output_watch)),
            O::ObserveOutputEvent { event, .. } => Ok(R::OutputEventObserved { event, current: false }),
            O::ReadScreenIccProfile => {
                Ok(R::ScreenIccProfileRead(monitors::primary_screen_icc_state(&self.monitors)))
            }
            O::SubscribeScreenIccProfile
            | O::UnsubscribeScreenIccProfile(_)
            | O::ObserveScreenIccEvent { .. } => {
                Err(err_unsupported("X11 ICC property watch not used on Win32"))
            }
            O::CurrentScreenIccSubscription => Ok(R::ScreenIccSubscriptionCurrent(None)),
            O::InternAtom { name, only_if_exists } => {
                let id = if only_if_exists {
                    self.atoms_by_name.get(name.as_bytes()).copied()
                } else {
                    Some(self.intern_atom_bytes(name.as_bytes()))
                };
                Ok(R::AtomInterned(id.map(|id| X11Atom::from_parts(owner, id))))
            }
            O::AtomNameId(id) => Ok(R::AtomName(
                self.atoms_by_id
                    .get(&id)
                    .and_then(|b| X11AtomName::new(b.clone()).ok())
                    .unwrap_or_else(|| X11AtomName::new(b"UNKNOWN".to_vec()).unwrap()),
            )),
            O::ChangeProperty { .. } => Ok(R::PropertyChanged(self.next_request(18))),
            O::SetTitle { window, title } => {
                self.apply_window_title(window.id(), title.as_str());
                Ok(R::TitleSet)
            }
            O::SetWindowClass { window, class } => {
                if let Some(entry) = self.windows.get_mut(&window.id()) {
                    let (inst, cls) = class.components();
                    let id = if cls.is_empty() { inst } else { cls };
                    entry.app_id = String::from_utf8_lossy(id).into_owned();
                }
                Ok(R::WindowClassSet(self.next_request(18)))
            }
            O::RegisterDeleteWindow(_) => Ok(R::DeleteWindowRegistered(self.next_request(18))),
            O::DeleteWindowMessage(window) => {
                self.push_event(X11EventKind::CloseRequested { window, time_ms: self.last_time_ms });
                Ok(R::DeleteWindowSent(self.next_request(25)))
            }
            O::ConfigureWmInputModel { .. } => Ok(R::WmInputModelSet),
            O::ConfigureClientDecoration { window, policy } => {
                let id = window.id();
                if let Some(entry) = self.windows.get_mut(&id) {
                    let server = matches!(policy, X11ClientDecoration::ServerDefault);
                    entry.decorated = server;
                    entry.chrome.csd_enabled = !server && matches!(entry.role, Win32WindowRole::Toplevel);
                }
                self.sync_window_chrome(id);
                Ok(R::ClientDecorationSet(self.next_request(18)))
            }
            O::ConfigureCloseButton { .. } => Ok(R::CloseButtonSet(self.next_request(18))),
            O::ConfigureAcceptFocus { .. } => Ok(R::AcceptFocusSet(self.next_request(18))),
            O::SetNormalSizeHints { window, hints } => {
                let constraints = ffi::Win32SizeConstraints {
                    min_size: hints.minimum().map(|s| (s.width() as i32, s.height() as i32)),
                    max_size: hints.maximum().map(|s| (s.width() as i32, s.height() as i32)),
                };
                if let Some(entry) = self.windows.get_mut(&window.id()) {
                    entry.constraints = constraints;
                }
                #[cfg(target_os = "windows")]
                if let Some(host) = &self.host {
                    host.set_constraints(window.id(), constraints);
                }
                Ok(R::NormalSizeHintsSet(self.next_request(18)))
            }
            O::RequestWindowControl { window, action } => {
                Ok(R::WindowControlSent(self.apply_window_control(window.id(), action)))
            }
            O::CreateGraphicsContext(window) => {
                let id = self.next_gc_id;
                self.next_gc_id = self.next_gc_id.saturating_add(1);
                self.gcs.insert(id, window.id());
                let depth = self.windows.get(&window.id()).map_or(24, |w| if w.alpha { 32 } else { 24 });
                Ok(R::GraphicsContextCreated {
                    context: X11GraphicsContext::from_parts(owner, id, ROOT_WINDOW_ID, depth),
                    request: self.next_request(55),
                })
            }
            O::FreeGraphicsContext(gc) => {
                self.gcs.remove(&gc.id());
                Ok(R::GraphicsContextFreed(self.next_request(60)))
            }
            O::UploadSurface { window, surface, position, .. } => {
                let (anc_id, ox, oy, cx0, cy0, cx1, cy1) = self
                    .surface_ancestor_clip_rect(window.id())
                    .ok_or_else(|| err_invalid("win32: unknown window for upload"))?;
                // Protocol invariant: never blit GDI onto an HWND currently owned by a GPU swapchain.
                if self.surfaces.is_gpu_bound(anc_id) {
                    return Ok(R::SurfaceUploaded(None));
                }
                let dims = surface.dimensions();
                let dst_x = ox + i32::from(position.x);
                let dst_y = oy + i32::from(position.y);
                let Some(entry) = self.windows.get_mut(&anc_id) else {
                    return Err(err_invalid("win32: unknown ancestor window"));
                };
                let (win_w, win_h) = (
                    u32::from(entry.geometry.width).max(1),
                    u32::from(entry.geometry.height).max(1),
                );
                let layered_alpha = entry.uses_layered_alpha();
                let hwnd = entry.hwnd;
                let win_pos = (i32::from(entry.geometry.x), i32::from(entry.geometry.y));
                let gdi = entry
                    .gdi_surface
                    .get_or_insert_with(|| gdi::Win32GdiSurface::new(layered_alpha));
                let presented = gdi.present_rect(
                    #[cfg(target_os = "windows")]
                    self.host.as_ref(),
                    hwnd,
                    win_pos,
                    win_w,
                    win_h,
                    layered_alpha,
                    surface.pixels(),
                    dims.width(),
                    dims.height(),
                    dst_x,
                    dst_y,
                    (cx0, cy0, cx1, cy1),
                );
                if presented.is_none() {
                    return Ok(R::SurfaceUploaded(None));
                }
                Ok(R::SurfaceUploaded(Some(self.next_request(72))))
            }
        }
    }

    fn run_desktop_op(&mut self, op: X11DesktopOperation) -> Result<X11DesktopResult, X11Error> {
        use X11DesktopOperation as DO;
        use X11DesktopResult as D;
        let owner = self.owner;
        let root = X11PeerWindow::from_parts(owner, ROOT_WINDOW_ID);
        match op {
            DO::Setup => Ok(D::Setup { setup: self.setup(), selected_screen: 0, roots: vec![root] }),
            DO::Flush => {
                self.pump_events();
                Ok(D::Flushed)
            }
            DO::PeerWindow { id } => Ok(D::PeerWindow(X11PeerWindow::from_parts(owner, id))),
            DO::RootGeometry { .. } => Ok(D::Geometry(X11GeometryObservation {
                window: root,
                request: self.next_request(14),
                root,
                depth: 24,
                geometry: X11WindowGeometry {
                    x: 0,
                    y: 0,
                    width: self.screen_width,
                    height: self.screen_height,
                },
                border_width: 0,
            })),
            DO::PeerGeometry { window } => Ok(D::Geometry(self.geometry_obs(window, window.id()))),
            DO::RootTree { .. } => Ok(D::Tree(self.tree_obs(root, ROOT_WINDOW_ID))),
            DO::PeerTree { window } => Ok(D::Tree(self.tree_obs(window, window.id()))),
            DO::PeerAttributes { window } => Ok(D::Attributes(self.attributes_obs(window, window.id()))),
            DO::RootPointer { .. } | DO::PeerPointer { .. } => {
                let pos = self.current_cursor_pos();
                Ok(D::Pointer(self.pointer_obs(root, pos, pos)))
            }
            DO::PointerWindowSnapshot { .. } => {
                let pos = self.current_cursor_pos();
                Ok(D::PointerWindowSnapshot(vec![self.pointer_obs(root, pos, pos)]))
            }
            DO::ReadProperty { window, name } => Ok(D::Property(
                self.synthesize_property_reply(window.map_or(ROOT_WINDOW_ID, |w| w.id()), name.as_bytes()),
            )),
            DO::SelectionOwner { .. } => Ok(D::SelectionOwner(None)),
            DO::Extension { .. } => Ok(D::Extension { present: false, opcode: 0, first_event: 0, first_error: 0 }),
            DO::UngrabPointer { .. } => {
                self.pointer_grab_win = None;
                #[cfg(target_os = "windows")]
                if let Some(host) = &self.host {
                    host.release_capture();
                }
                Ok(D::Sent(self.next_request(27)))
            }
            DO::UngrabKeyboard { .. }
            | DO::Bell
            | DO::Warp { .. }
            | DO::ClientMessage { .. }
            | DO::SelectedClientMessage { .. } => Ok(D::Sent(self.next_request(25))),
            DO::Native(native_op) => self.run_native_desktop_op(native_op).map(D::Native),
        }
    }

    fn run_native_desktop_op(
        &mut self,
        op: X11NativeDesktopOperation,
    ) -> Result<X11NativeDesktopResult, X11Error> {
        use X11NativeDesktopOperation as NO;
        use X11NativeDesktopResult as N;
        let owner = self.owner;
        match op {
            NO::ErrorTrap { .. } => Ok(N::ErrorTrap(0)),
            NO::Withdraw { window, .. } => {
                if let Some(entry) = self.windows.get_mut(&window.id()) {
                    entry.mapped = false;
                }
                self.apply_show_cmd(window.id(), ffi::SW_HIDE);
                Ok(N::Done)
            }
            NO::XineramaScreens { .. } => Ok(N::XineramaScreens(
                self.build_output_snapshot().outputs.into_iter().map(|o| o.bounds).collect(),
            )),
            NO::ShapeRectangles { .. } => Ok(N::ShapeRectangles(Vec::new())),
            NO::AtomFromId { id } => Ok(N::Atom(X11Atom::from_parts(owner, id))),
            NO::KeyboardGrab { window, .. } => Ok(N::Grab(X11CoreGrabObservation {
                window,
                pointer: false,
                status: X11CoreGrabStatus::Success,
                request: self.next_request(31),
            })),
            NO::PointerGrab { window, .. } => {
                self.pointer_grab_win = Some(window.id());
                #[cfg(target_os = "windows")]
                if let Some(host) = &self.host {
                    let surface = self.surface_ancestor_and_offset(window.id()).map_or(window.id(), |a| a.0);
                    if let Some(hwnd) = self.windows.get(&surface).map(|w| w.hwnd).filter(|&h| h != 0) {
                        host.set_capture(hwnd);
                    }
                }
                Ok(N::Grab(X11CoreGrabObservation {
                    window,
                    pointer: true,
                    status: X11CoreGrabStatus::Success,
                    request: self.next_request(26),
                }))
            }
            NO::WindowCursor { window, image } => {
                let cid = image.map(|img| self.register_cursor(cursor::cursor_image_to_spec(&img)));
                if let Some(entry) = self.windows.get_mut(&window.id()) {
                    entry.cursor = cid;
                }
                if self.pointer_hover_win == Some(window.id())
                    && let Some(surface) = self.pointer_surface_win
                {
                    let eff = self.effective_cursor_for(window.id());
                    self.apply_win32_cursor(surface, eff);
                }
                Ok(N::Done)
            }
            NO::CursorLimit { .. } => Ok(N::CursorLimit { width: 64, height: 64 }),
            NO::XkbMap => Ok(N::XkbMap(None)),
            NO::XkbSelectEvents => Ok(N::XkbEvents(false)),
            NO::XkbDetectableAutorepeat => Ok(N::XkbAutorepeat(false)),
            NO::ShapeQuery { .. } => Ok(N::Shaped { bounding: false, clip: false }),
            NO::PropertyGet { window, property, .. } => {
                let name = self.atoms_by_id.get(&property.id()).cloned();
                let reply = name
                    .as_deref()
                    .and_then(|bytes| self.synthesize_property_reply(window.id(), bytes))
                    .unwrap_or_else(|| X11PropertyReply {
                        property_type: None,
                        format: 0,
                        data: None,
                        bytes_after: 0,
                        deleted: false,
                        request: self.next_request(20),
                    });
                Ok(N::Property(reply))
            }
            NO::Version(_) => Ok(N::Version(None)),
            NO::StoreClipboard { .. } => Ok(N::ClipboardStore(false)),
            _ => Ok(N::Done),
        }
    }

    fn run_window_core(
        &mut self,
        window: X11Window,
        op: X11CoreWindowOperation,
    ) -> Result<X11CoreWindowResult, X11Error> {
        use X11CoreWindowOperation as CO;
        use X11CoreWindowResult as C;
        let (owner, id) = (self.owner, window.id());
        let peer = X11PeerWindow::from_parts(owner, id);
        match op {
            CO::SyncRendering => {
                self.pump_events();
                Ok(C::Done)
            }
            CO::Unmap => {
                if let Some(entry) = self.windows.get_mut(&id) {
                    entry.mapped = false;
                }
                self.apply_show_cmd(id, ffi::SW_HIDE);
                self.push_event(X11EventKind::Unmap { event_window: id, window: id, from_configure: false });
                Ok(C::Sent(self.next_request(10)))
            }
            CO::Move { x, y } => {
                if let Some(entry) = self.windows.get_mut(&id) {
                    entry.geometry.x = x;
                    entry.geometry.y = y;
                }
                self.apply_window_geometry(id);
                Ok(C::Sent(self.next_request(12)))
            }
            CO::Resize { width, height } => {
                if let Some(entry) = self.windows.get_mut(&id) {
                    entry.geometry.width = width.max(1);
                    entry.geometry.height = height.max(1);
                }
                self.apply_window_geometry(id);
                Ok(C::Sent(self.next_request(12)))
            }
            CO::Reparent { parent, x, y } => {
                if let Some(old_parent) = self.windows.get(&id).map(|e| e.parent)
                    && let Some(p) = self.windows.get_mut(&old_parent)
                {
                    p.children.retain(|&c| c != id);
                }
                if let Some(entry) = self.windows.get_mut(&id) {
                    entry.parent = parent.id();
                    entry.geometry.x = x;
                    entry.geometry.y = y;
                }
                if let Some(p) = self.windows.get_mut(&parent.id())
                    && !p.children.contains(&id)
                {
                    p.children.push(id);
                }
                Ok(C::Sent(self.next_request(7)))
            }
            CO::Stack { sibling, mode } => {
                let above = matches!(mode, X11StackMode::Above);
                if let Some(p) = self
                    .windows
                    .get(&id)
                    .map(|e| e.parent)
                    .and_then(|p| self.windows.get_mut(&p))
                    && p.children.contains(&id)
                {
                    p.children.retain(|&c| c != id);
                    let edge = if above { p.children.len() } else { 0 };
                    let at = sibling
                        .and_then(|s| p.children.iter().position(|&c| c == s.id()))
                        .map_or(edge, |i| i + usize::from(above));
                    p.children.insert(at, id);
                }
                Ok(C::Sent(self.next_request(12)))
            }
            CO::Geometry => Ok(C::Geometry(self.geometry_obs(peer, id))),
            CO::Screen => Ok(C::Screen(self.setup().screens[0])),
            CO::Visual => {
                let alpha = self.windows.get(&id).is_some_and(|w| w.alpha);
                let visuals = &self.setup().screen_metadata[0].visuals;
                Ok(C::Visual(visuals[usize::from(alpha)]))
            }
            CO::Tree => Ok(C::Tree(self.tree_obs(peer, id))),
            CO::Attributes => Ok(C::Attributes(self.attributes_obs(peer, id))),
            CO::Pointer => {
                let (ox, oy) = self.window_root_offset(id);
                let (rx, ry) = self.current_cursor_pos();
                Ok(C::Pointer(self.pointer_obs(
                    peer,
                    (rx, ry),
                    ((i32::from(rx) - ox) as i16, (i32::from(ry) - oy) as i16),
                )))
            }
            CO::Translate { destination, x, y } => {
                let dst_id = destination.map_or(ROOT_WINDOW_ID, X11PeerWindow::id);
                let (sx, sy) = self.window_root_offset(id);
                let (dx, dy) = if dst_id == ROOT_WINDOW_ID { (0, 0) } else { self.window_root_offset(dst_id) };
                Ok(C::Coordinates(X11CoordinateObservation {
                    source: peer,
                    destination: X11PeerWindow::from_parts(owner, dst_id),
                    request: self.next_request(40),
                    child: None,
                    same_screen: true,
                    x: (i32::from(x) + sx - dx) as i16,
                    y: (i32::from(y) + sy - dy) as i16,
                }))
            }
            CO::SetOverrideRedirect(v) => {
                if let Some(entry) = self.windows.get_mut(&id) {
                    entry.override_redirect = v;
                    if v && entry.parent == ROOT_WINDOW_ID {
                        entry.role = Win32WindowRole::Popup;
                    }
                }
                Ok(C::Sent(self.next_request(2)))
            }
            CO::SetEvents(mask) => {
                if let Some(entry) = self.windows.get_mut(&id) {
                    entry.events = mask;
                }
                Ok(C::Sent(self.next_request(2)))
            }
            _ => Ok(C::Sent(self.next_request(12))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ffi::{
        Rect, WS_CHILD, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP, Win32Event, decode_wide, encode_wide,
    };
    use super::{
        Win32Connection, Win32SurfaceHandles, Win32SurfaceRegistry, Win32WindowRole,
        compute_win32_styles,
    };
    use crate::geometry::PixelDimensions;
    use crate::x11::{
        X11CoreWindowOperation, X11CoreWindowResult, X11DesktopOperation, X11DesktopResult,
        X11EventKind, X11EventMask, X11NormalSizeHints, X11ServerMessage, X11StackMode,
        X11WindowControl, X11WindowGeometry, X11WindowMapState, X11WindowTitle, X11WmStateHint,
    };
    use crate::x11_worker::{X11Operation, X11OperationResult};

    #[test]
    fn wide_string_round_trip_handles_unicode_surrogates_and_embedded_nul() {
        let sample = "HexTk · Excluir permanentemente · 日本語 · 🚀";
        let wide = encode_wide(sample);
        assert_eq!(*wide.last().unwrap(), 0);
        assert_eq!(decode_wide(&wide), sample);

        let with_nul = encode_wide("alpha\0beta");
        assert_eq!(decode_wide(&with_nul), "alphabeta");
    }

    #[test]
    fn win32_surface_registry_tracks_handles_and_gpu_binding() {
        let reg = Win32SurfaceRegistry::default();
        let handles = Win32SurfaceHandles { hinstance: 0x1000, hwnd: 0x2000 };
        reg.register(7, handles);
        assert_eq!(reg.get(7), Some(handles));
        assert!(!reg.is_gpu_bound(7));

        reg.mark_gpu_bound(7);
        assert!(reg.is_gpu_bound(7));
        reg.clear_gpu_bound(7);
        assert!(!reg.is_gpu_bound(7));

        assert_eq!(reg.remove(7), Some(handles));
        assert_eq!(reg.get(7), None);
    }

    #[test]
    fn win32_setup_builds_valid_rgb24_and_argb32_screen_metadata() {
        let setup = Win32Connection::build_setup(1920, 1080, 96);
        assert_eq!(setup.vendor, b"HexTk Win32");
        assert_eq!(setup.screens.len(), 1);
        assert_eq!(setup.screens[0].width, 1920);
        assert_eq!(setup.screens[0].height, 1080);
        assert_eq!(setup.screen_metadata[0].visuals.len(), 2);
        assert!(setup.screen_metadata[0].visuals[1].is_rgba_8888());
        assert_eq!(setup.screen_metadata[0].width_mm, 508);
        assert_eq!(setup.screen_metadata[0].height_mm, 286);

        let r = Rect { left: 10, top: 20, right: 310, bottom: 220 };
        assert_eq!((r.width(), r.height()), (300, 200));
    }

    #[test]
    fn compute_win32_styles_maps_roles_decorations_and_alpha() {
        let (style, ex) = compute_win32_styles(Win32WindowRole::Toplevel, true, false, false);
        assert_eq!(style & WS_OVERLAPPEDWINDOW, WS_OVERLAPPEDWINDOW);
        assert_ne!(ex & WS_EX_APPWINDOW, 0);
        assert_eq!(ex & WS_EX_TOPMOST, 0);

        let (csd, csd_ex) = compute_win32_styles(Win32WindowRole::Toplevel, false, true, true);
        // CSD toplevels retain WS_OVERLAPPEDWINDOW so Aero Snap, Win+Arrow, DWM shadows,
        // and Win11 rounded corners work while WM_NCCALCSIZE removes the OS frame.
        assert_eq!(csd & WS_OVERLAPPEDWINDOW, WS_OVERLAPPEDWINDOW);
        assert_ne!(csd_ex & WS_EX_TOPMOST, 0);

        let (pop, pop_ex) = compute_win32_styles(Win32WindowRole::Popup, false, true, false);
        assert_ne!(pop & WS_POPUP, 0);
        assert_ne!(pop_ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED), 0);

        let (child, child_ex) = compute_win32_styles(Win32WindowRole::Child, false, false, false);
        assert_ne!(child & WS_CHILD, 0);
        assert_eq!(child_ex, 0);
    }

    #[test]
    fn win32_window_lifecycle_tree_stacking_and_controls() {
        let mut conn = Win32Connection::new_headless(1920, 1080, 144, Win32SurfaceRegistry::default());
        let geom = X11WindowGeometry { x: 100, y: 80, width: 800, height: 600 };
        let (res, closed) = conn.execute(X11Operation::Create { geometry: geom, events: X11EventMask::DEFAULT });
        assert!(!closed);
        let X11OperationResult::Created { window: win, .. } = res.unwrap() else { panic!("expected Created") };

        // Map, set title, and configure size hints
        assert!(conn.execute(X11Operation::SetTitle {
            window: win,
            title: X11WindowTitle::new("HexTk Win32".to_owned()).unwrap(),
        }).0.is_ok());
        assert!(conn.execute(X11Operation::SetNormalSizeHints {
            window: win,
            hints: X11NormalSizeHints::new(
                Some(PixelDimensions::new(320, 240).unwrap()),
                Some(PixelDimensions::new(1600, 900).unwrap()),
            ).unwrap(),
        }).0.is_ok());
        assert!(conn.execute(X11Operation::Map(win)).0.is_ok());

        // Attributes reflect Viewable state
        let Ok(X11OperationResult::WindowCore(X11CoreWindowResult::Attributes(attrs))) =
            conn.execute(X11Operation::WindowCore { window: win, operation: X11CoreWindowOperation::Attributes }).0
        else { panic!("expected Attributes") };
        assert_eq!(attrs.map_state, X11WindowMapState::Viewable);

        // Child windows + stacking order
        let child_geom = X11WindowGeometry { x: 10, y: 10, width: 100, height: 100 };
        let Ok(X11OperationResult::ChildWindowCreated { window: c1, .. }) =
            conn.execute(X11Operation::CreateChildOutput { parent: win, geometry: child_geom, events: X11EventMask::DEFAULT }).0
        else { panic!("expected ChildWindowCreated") };
        let Ok(X11OperationResult::ChildWindowCreated { window: c2, .. }) =
            conn.execute(X11Operation::CreateChildOutput { parent: win, geometry: child_geom, events: X11EventMask::DEFAULT }).0
        else { panic!("expected ChildWindowCreated") };
        assert!(conn.execute(X11Operation::WindowCore {
            window: c1,
            operation: X11CoreWindowOperation::Stack { sibling: None, mode: X11StackMode::Above },
        }).0.is_ok());
        let Ok(X11OperationResult::WindowCore(X11CoreWindowResult::Tree(tree))) =
            conn.execute(X11Operation::WindowCore { window: win, operation: X11CoreWindowOperation::Tree }).0
        else { panic!("expected Tree") };
        let child_ids: Vec<u32> = tree.children.iter().map(|c| c.id()).collect();
        assert_eq!(child_ids, vec![c2.id(), c1.id()]);

        // Fullscreen & restore round-trip preserves pre-fullscreen geometry
        assert!(conn.execute(X11Operation::RequestWindowControl {
            window: win,
            action: X11WindowControl::State { state: X11WmStateHint::Fullscreen, enabled: true },
        }).0.is_ok());
        let Ok(X11OperationResult::WindowCore(X11CoreWindowResult::Geometry(fs_geom))) =
            conn.execute(X11Operation::WindowCore { window: win, operation: X11CoreWindowOperation::Geometry }).0
        else { panic!("expected Geometry") };
        assert_eq!((fs_geom.geometry.width, fs_geom.geometry.height), (1920, 1080));

        assert!(conn.execute(X11Operation::RequestWindowControl {
            window: win,
            action: X11WindowControl::State { state: X11WmStateHint::Fullscreen, enabled: false },
        }).0.is_ok());
        let Ok(X11OperationResult::WindowCore(X11CoreWindowResult::Geometry(restored))) =
            conn.execute(X11Operation::WindowCore { window: win, operation: X11CoreWindowOperation::Geometry }).0
        else { panic!("expected Geometry") };
        assert_eq!(restored.geometry, geom);

        // Outputs & DesktopSettings report 144 DPI -> exact 3/2 (150%) fractional scale factor
        let Ok(X11OperationResult::OutputsDiscovered(snap)) =
            conn.execute(X11Operation::DiscoverOutputs(Default::default())).0
        else { panic!("expected OutputsDiscovered") };
        assert_eq!(snap.outputs.len(), 1);
        assert_eq!(snap.outputs[0].name, "win32-0");
        assert_eq!((snap.outputs[0].scale.numerator(), snap.outputs[0].scale.denominator()), (3, 2));

        // Destroy cleans up
        assert!(conn.execute(X11Operation::Destroy(win)).0.is_ok());
        let Ok(X11OperationResult::Desktop(X11DesktopResult::Tree(root_tree))) =
            conn.execute(X11Operation::Desktop(X11DesktopOperation::RootTree { screen: 0 })).0
        else { panic!("expected RootTree") };
        assert!(root_tree.children.is_empty());
    }

    #[test]
    fn win32_modal_size_move_and_event_translation_emit_live_repaints() {
        let mut conn = Win32Connection::new_headless(1920, 1080, 96, Win32SurfaceRegistry::default());
        let geom = X11WindowGeometry { x: 0, y: 0, width: 640, height: 480 };
        let Ok(X11OperationResult::Created { window: win, .. }) =
            conn.execute(X11Operation::Create { geometry: geom, events: X11EventMask::DEFAULT }).0
        else { panic!("expected Created") };
        assert!(conn.execute(X11Operation::Map(win)).0.is_ok());
        // Drain initial Map + Expose
        let _ = conn.execute(X11Operation::PollMessages { maximum: 8 });

        // Simulate Win32 modal drag/resize loop: WM_ENTERSIZEMOVE -> WM_SIZE -> WM_TIMER -> WM_EXITSIZEMOVE
        conn.translate_win32_event(Win32Event::EnterSizeMove { win_id: win.id() });
        conn.translate_win32_event(Win32Event::Resized {
            win_id: win.id(),
            width: 900,
            height: 700,
            maximized: false,
            minimized: false,
        });
        conn.translate_win32_event(Win32Event::ModalTick { win_id: win.id() });
        conn.translate_win32_event(Win32Event::ExitSizeMove { win_id: win.id() });
        conn.translate_win32_event(Win32Event::CloseRequested { win_id: win.id(), time_ms: 42 });

        let Ok(X11OperationResult::MessagesPolled(report)) =
            conn.execute(X11Operation::PollMessages { maximum: 16 }).0
        else { panic!("expected MessagesPolled") };

        let kinds: Vec<X11EventKind> = report
            .messages
            .into_iter()
            .filter_map(|m| match m {
                X11ServerMessage::Event(e) => Some(e.kind),
                _ => None,
            })
            .collect();

        // Resized -> Configure + Expose; ModalTick -> live Expose; ExitSizeMove -> Configure + Expose; CloseRequested
        assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Configure { geometry, .. } if geometry.width == 900 && geometry.height == 700)));
        let expose_count = kinds.iter().filter(|k| matches!(k, X11EventKind::Expose { width: 900, height: 700, .. })).count();
        assert_eq!(expose_count, 3);
        assert!(matches!(kinds.last(), Some(X11EventKind::CloseRequested { window, time_ms: 42 }) if *window == win));
    }

    #[test]
    fn win32_multi_monitor_dpi_transition_and_output_watch_emit_screen_change() {
        use super::monitors::Win32MonitorInfo;
        let mut conn = Win32Connection::new_headless(1920, 1080, 96, Win32SurfaceRegistry::default());
        conn.set_monitors(vec![
            Win32MonitorInfo {
                id: 1,
                device_name: r"\\.\DISPLAY1".to_owned(),
                primary: true,
                bounds: [0, 0, 1920, 1080],
                work_area: [0, 0, 1920, 1040],
                dpi_x: 96,
                dpi_y: 96,
                refresh_mhz: 60_000,
                width_mm: 508,
                height_mm: 286,
                icc_path: None,
            },
            Win32MonitorInfo {
                id: 2,
                device_name: r"\\.\DISPLAY2".to_owned(),
                primary: false,
                bounds: [1920, 0, 3840, 2160],
                work_area: [1920, 0, 3840, 2100],
                dpi_x: 144,
                dpi_y: 144,
                refresh_mhz: 120_000,
                width_mm: 677,
                height_mm: 381,
                icc_path: None,
            },
        ]);
        let Ok(X11OperationResult::OutputWatchInstalled(watch)) =
            conn.execute(X11Operation::WatchOutputs).0
        else { panic!("expected OutputWatchInstalled") };
        let Ok(X11OperationResult::Created { window: win, .. }) = conn.execute(X11Operation::Create {
            geometry: X11WindowGeometry { x: 100, y: 100, width: 800, height: 600 },
            events: X11EventMask::DEFAULT,
        }).0 else { panic!("expected Created") };

        // Simulate dragging the window onto the 150% 4K monitor (WM_DPICHANGED = 144 DPI)
        conn.translate_win32_event(Win32Event::DpiChanged {
            win_id: win.id(),
            dpi: 144,
            x: 2000,
            y: 120,
            width: 1200,
            height: 900,
        });

        let Ok(X11OperationResult::MessagesPolled(report)) =
            conn.execute(X11Operation::PollMessages { maximum: 8 }).0
        else { panic!("expected MessagesPolled") };
        let events: Vec<_> = report
            .messages
            .into_iter()
            .filter_map(|m| match m {
                X11ServerMessage::Event(e) => Some(e),
                _ => None,
            })
            .collect();
        assert!(events.iter().any(|e| watch.matches(e)));
        assert!(events.iter().any(|e| matches!(
            e.kind,
            X11EventKind::Configure { geometry, .. } if geometry.width == 1200 && geometry.height == 900
        )));

        let Ok(X11OperationResult::OutputsDiscovered(snap)) =
            conn.execute(X11Operation::DiscoverOutputs(Default::default())).0
        else { panic!("expected OutputsDiscovered") };
        assert_eq!(snap.outputs.len(), 2);
        assert_eq!((snap.outputs[1].scale.numerator(), snap.outputs[1].scale.denominator()), (3, 2));
        assert_eq!(snap.outputs[1].refresh_rate_millihz, 120_000);
    }

    #[test]
    fn win32_input_routing_crossings_wheel_keyboard_and_cursors() {
        use super::input::{MOD_CONTROL, VK_LEFT};
        use crate::surface::RgbaPixel;
        use crate::x11::{X11CursorImage, X11InputKind, X11MappingKind};

        let mut conn = Win32Connection::new_headless(1920, 1080, 96, Win32SurfaceRegistry::default());
        let Ok(X11OperationResult::Created { window: top, .. }) = conn.execute(X11Operation::Create {
            geometry: X11WindowGeometry { x: 0, y: 0, width: 800, height: 600 },
            events: X11EventMask::DEFAULT,
        }).0 else { panic!("expected Created") };
        let Ok(X11OperationResult::ChildWindowCreated { window: child, .. }) = conn.execute(
            X11Operation::CreateChildOutput {
                parent: top,
                geometry: X11WindowGeometry { x: 100, y: 50, width: 200, height: 100 },
                events: X11EventMask::DEFAULT,
            },
        ).0 else { panic!("expected ChildWindowCreated") };
        assert!(conn.execute(X11Operation::Map(top)).0.is_ok());
        assert!(conn.execute(X11Operation::Map(child)).0.is_ok());

        // Install glyph cursor on child and custom RGBA cursor on top
        let Ok(X11OperationResult::CursorCreated(ibeam)) =
            conn.execute(X11Operation::CreateGlyphCursor(152)).0
        else { panic!("expected CursorCreated") };
        let rgba_img = X11CursorImage::new(2, 2, [0, 0], &[RgbaPixel::WHITE; 4]).unwrap();
        let Ok(X11OperationResult::CursorCreated(custom)) =
            conn.execute(X11Operation::CreateCursor(rgba_img)).0
        else { panic!("expected CursorCreated") };
        assert!(conn.execute(X11Operation::InstallOwnedCursor { window: child, cursor: Some(ibeam) }).0.is_ok());
        assert!(conn.execute(X11Operation::InstallOwnedCursor { window: top, cursor: Some(custom) }).0.is_ok());
        let _ = conn.execute(X11Operation::PollMessages { maximum: 16 });

        // Move pointer into child at (120, 70) -> child-local (20, 20), plus Enter crossings
        conn.translate_win32_event(Win32Event::PointerMove {
            win_id: top.id(),
            x: 120,
            y: 70,
            root_x: 120,
            root_y: 70,
            state: 0,
            time_ms: 10,
        });
        assert_eq!(conn.active_cursor_id, Some(ibeam.id()));

        // High-res vertical scroll down (-120) -> Button 5 Press+Release on child
        conn.translate_win32_event(Win32Event::Wheel {
            win_id: top.id(),
            horizontal: false,
            delta: -120,
            x: 120,
            y: 70,
            root_x: 120,
            root_y: 70,
            state: 0,
            time_ms: 20,
        });

        // Keyboard focus + Ctrl+Left + InputLangChanged
        conn.translate_win32_event(Win32Event::Focus { win_id: top.id(), focused: true });
        conn.translate_win32_event(Win32Event::Key {
            win_id: top.id(),
            pressed: true,
            vk: VK_LEFT,
            scancode: 0x4B,
            extended: true,
            state: MOD_CONTROL,
            time_ms: 30,
        });
        conn.translate_win32_event(Win32Event::InputLangChanged);
        conn.translate_win32_event(Win32Event::PointerLeave { win_id: top.id(), time_ms: 40 });

        let Ok(X11OperationResult::MessagesPolled(report)) =
            conn.execute(X11Operation::PollMessages { maximum: 16 }).0
        else { panic!("expected MessagesPolled") };
        let kinds: Vec<_> = report
            .messages
            .into_iter()
            .filter_map(|m| match m {
                X11ServerMessage::Event(e) => Some(e.kind),
                _ => None,
            })
            .collect();

        assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Crossing(c) if c.entered && c.window == child.id())));
        assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Input(i) if i.kind == X11InputKind::Motion && i.window == child.id() && i.x == 20 && i.y == 20)));
        assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Input(i) if i.kind == X11InputKind::ButtonPress && i.detail == 5 && i.window == child.id())));
        assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Input(i) if i.kind == X11InputKind::KeyPress && i.detail == 113 && i.state == MOD_CONTROL)));
        assert!(kinds.iter().any(|k| matches!(k, X11EventKind::MappingChanged(m) if m.kind == X11MappingKind::Keyboard)));
        assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Crossing(c) if !c.entered && c.window == child.id())));

        assert!(conn.execute(X11Operation::RetireCursor(custom)).0.is_ok());
        assert!(conn.execute(X11Operation::RetireCursor(ibeam)).0.is_ok());
    }

    #[test]
    fn win32_gdi_upload_surface_partial_damage_readback_and_gpu_skip() {
        use crate::surface::{CpuSurface, RgbaPixel};
        use crate::x11::{X11ImagePosition, X11PeerWindow};

        let surfaces = Win32SurfaceRegistry::default();
        let mut conn = Win32Connection::new_headless(800, 600, 96, surfaces.clone());
        let Ok(X11OperationResult::Created { window: win, .. }) = conn.execute(X11Operation::Create {
            geometry: X11WindowGeometry { x: 0, y: 0, width: 16, height: 16 },
            events: X11EventMask::DEFAULT,
        }).0 else { panic!("expected Created") };
        assert!(conn.execute(X11Operation::Map(win)).0.is_ok());
        let Ok(X11OperationResult::GraphicsContextCreated { context: gc, .. }) =
            conn.execute(X11Operation::CreateGraphicsContext(win)).0
        else { panic!("expected GraphicsContextCreated") };

        // Full green background upload
        let bg = CpuSurface::new(PixelDimensions::new(16, 16).unwrap(), RgbaPixel::new(10, 180, 40, 255)).unwrap();
        let Ok(X11OperationResult::SurfaceUploaded(Some(_))) = conn.execute(X11Operation::UploadSurface {
            window: win,
            context: gc,
            surface: bg,
            position: X11ImagePosition { x: 0, y: 0 },
        }).0 else { panic!("expected SurfaceUploaded(Some)") };

        // Partial 4x4 red damage upload at (4, 6)
        let patch = CpuSurface::new(PixelDimensions::new(4, 4).unwrap(), RgbaPixel::new(220, 30, 50, 255)).unwrap();
        let Ok(X11OperationResult::SurfaceUploaded(Some(_))) = conn.execute(X11Operation::UploadSurface {
            window: win,
            context: gc,
            surface: patch.clone(),
            position: X11ImagePosition { x: 4, y: 6 },
        }).0 else { panic!("expected partial SurfaceUploaded(Some)") };

        // ReadImage returns exact composited pixels from GDI DIB backing
        let Ok(X11OperationResult::Desktop(X11DesktopResult::PeerWindow(peer))) =
            conn.execute(X11Operation::Desktop(X11DesktopOperation::PeerWindow { id: win.id() })).0
        else { panic!("expected PeerWindow") };
        let _ = peer as X11PeerWindow;
        let Ok(X11OperationResult::ImageReadback(rb)) = conn.execute(X11Operation::ReadImage {
            window: peer,
            rectangle: X11WindowGeometry { x: 0, y: 0, width: 16, height: 16 },
        }).0 else { panic!("expected ImageReadback") };
        let img = rb.unwrap();
        assert_eq!(img.pixel(0, 0), Some(RgbaPixel::new(10, 180, 40, 255)));
        assert_eq!(img.pixel(5, 7), Some(RgbaPixel::new(220, 30, 50, 255)));

        // When marked GPU-bound (Vulkan swapchain active), GDI CPU upload skips cleanly
        surfaces.register(win.id(), Win32SurfaceHandles { hinstance: 1, hwnd: 2 });
        surfaces.mark_gpu_bound(win.id());
        let Ok(X11OperationResult::SurfaceUploaded(None)) = conn.execute(X11Operation::UploadSurface {
            window: win,
            context: gc,
            surface: patch,
            position: X11ImagePosition { x: 0, y: 0 },
        }).0 else { panic!("expected SurfaceUploaded(None) when GPU-bound") };
    }

    #[test]
    fn win32_csd_chrome_decoration_controls_and_dark_mode_sync() {
        use crate::x11::{X11ClientDecoration, X11FocusTime, X11PeerWindow, X11ResizeEdge};

        let mut conn = Win32Connection::new_headless(1920, 1080, 144, Win32SurfaceRegistry::default());
        let Ok(X11OperationResult::Created { window: win, .. }) = conn.execute(X11Operation::Create {
            geometry: X11WindowGeometry { x: 80, y: 60, width: 960, height: 640 },
            events: X11EventMask::DEFAULT,
        }).0 else { panic!("expected Created") };
        assert!(!conn.windows.get(&win.id()).unwrap().is_csd());

        // Switching to client decorations enables CSD chrome while preserving WS_OVERLAPPEDWINDOW
        assert!(conn.execute(X11Operation::ConfigureClientDecoration {
            window: win,
            policy: X11ClientDecoration::Client,
        }).0.is_ok());
        assert!(conn.windows.get(&win.id()).unwrap().is_csd());
        assert_eq!(
            conn.windows.get(&win.id()).unwrap().styles().0 & WS_OVERLAPPEDWINDOW,
            WS_OVERLAPPEDWINDOW
        );

        // Native move, resize, and window-menu controls all report supported / dispatched
        let root = X11PeerWindow::from_parts(conn.owner, super::ROOT_WINDOW_ID);
        for action in [
            X11WindowControl::Move { root_x: 200, root_y: 80, button: 1, time: X11FocusTime::timestamp(10).unwrap() },
            X11WindowControl::Resize {
                root_x: 1038,
                root_y: 698,
                direction: X11ResizeEdge::SouthEast,
                button: 1,
                time: X11FocusTime::timestamp(11).unwrap(),
            },
            X11WindowControl::WindowMenuSupport { root },
            X11WindowControl::WindowMenu { root, root_x: 220, root_y: 90 },
        ] {
            assert!(matches!(
                conn.execute(X11Operation::RequestWindowControl { window: win, action }).0,
                Ok(X11OperationResult::WindowControlSent(true))
            ));
        }

        // Fullscreen drops overlapped frame to bare WS_POPUP and restores on exit
        assert!(conn.execute(X11Operation::RequestWindowControl {
            window: win,
            action: X11WindowControl::State { state: X11WmStateHint::Fullscreen, enabled: true },
        }).0.is_ok());
        assert_ne!(conn.windows.get(&win.id()).unwrap().styles().0 & WS_POPUP, 0);

        // Dark mode sync updates all tracked windows
        conn.sync_all_windows_dark_mode(true);
        assert!(conn.windows.get(&win.id()).unwrap().chrome.dark_mode);
        conn.sync_all_windows_dark_mode(false);
        assert!(!conn.windows.get(&win.id()).unwrap().chrome.dark_mode);
    }
}

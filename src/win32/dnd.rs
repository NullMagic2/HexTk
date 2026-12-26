//! Win32 OLE COM Drag-and-Drop (`IDropTarget`, `IDropSource`, `IDataObject`) bridge.
//!
//! Translates between Windows OLE `FORMATETC`/`STGMEDIUM` payloads (`CF_HDROP`, `CF_UNICODETEXT`,
//! `PNG`, `CF_HTML`) and HexTk MIME drag offers (`text/uri-list`, `text/plain;charset=utf-8`,
//! `image/png`, `text/html`). All `unsafe` COM vtable & `ole32.dll` calls are strictly
//! isolated inside `ole_com`.

#![deny(unsafe_code)]
#![allow(dead_code)]

use crate::gdk_drag::{GdkDragAction, GdkDragActions};
use std::collections::{BTreeMap, VecDeque};
use std::mem::size_of;
use std::sync::{Arc, Mutex, PoisonError};

// OLE DropEffect flags
pub(crate) const DROPEFFECT_NONE: u32 = 0;
pub(crate) const DROPEFFECT_COPY: u32 = 1;
pub(crate) const DROPEFFECT_MOVE: u32 = 2;
pub(crate) const DROPEFFECT_LINK: u32 = 4;

// OLE key-state modifier flags (grfKeyState)
pub(crate) const MK_LBUTTON: u32 = 0x0001;
pub(crate) const MK_RBUTTON: u32 = 0x0002;
pub(crate) const MK_SHIFT: u32 = 0x0004;
pub(crate) const MK_CONTROL: u32 = 0x0008;
pub(crate) const MK_ALT: u32 = 0x0020;

// OLE FORMATETC / STGMEDIUM & HRESULT constants
pub(crate) const DVASPECT_CONTENT: u32 = 1;
pub(crate) const TYMED_HGLOBAL: u32 = 1;
pub(crate) const S_OK: i32 = 0;
pub(crate) const S_FALSE: i32 = 1;
pub(crate) const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
pub(crate) const E_NOTIMPL: i32 = 0x8000_4001u32 as i32;
pub(crate) const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
pub(crate) const DV_E_FORMATETC: i32 = 0x8004_0064u32 as i32;
pub(crate) const DRAGDROP_S_DROP: i32 = 0x0004_0100;
pub(crate) const DRAGDROP_S_CANCEL: i32 = 0x0004_0101;
pub(crate) const DRAGDROP_S_USEDEFAULTCURSORS: i32 = 0x0004_0102;
pub(crate) const GMEM_MOVEABLE: u32 = 0x0002;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}
const _: () = assert!(size_of::<Guid>() == 16);

pub(crate) const IID_IUNKNOWN: Guid = Guid {
    data1: 0x0000_0000,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
pub(crate) const IID_IDROPTARGET: Guid = Guid {
    data1: 0x0000_0122,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
pub(crate) const IID_IDROPSOURCE: Guid = Guid {
    data1: 0x0000_0121,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
pub(crate) const IID_IDATAOBJECT: Guid = Guid {
    data1: 0x0000_010E,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct PointL {
    pub x: i32,
    pub y: i32,
}
const _: () = assert!(size_of::<PointL>() == 8);

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct FormatEtc {
    pub cf_format: u16,
    pub ptd: *mut std::ffi::c_void,
    pub dw_aspect: u32,
    pub lindex: i32,
    pub tymed: u32,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<FormatEtc>() == 32);

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct StgMedium {
    pub tymed: u32,
    pub data: *mut std::ffi::c_void,
    pub punk_for_release: *mut std::ffi::c_void,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<StgMedium>() == 24);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct DropFiles {
    pub p_files: u32,
    pub pt: super::ffi::Point,
    pub f_nc: i32,
    pub f_wide: i32,
}
const _: () = assert!(size_of::<DropFiles>() == 20);

/// Maps HexTk `GdkDragActions` to Windows OLE `DROPEFFECT_*` bitmask.
pub fn gdk_actions_to_ole_effect(actions: GdkDragActions) -> u32 {
    let mut out = DROPEFFECT_NONE;
    if actions.contains(GdkDragAction::Copy) {
        out |= DROPEFFECT_COPY;
    }
    if actions.contains(GdkDragAction::Move) {
        out |= DROPEFFECT_MOVE;
    }
    if actions.contains(GdkDragAction::Link) {
        out |= DROPEFFECT_LINK;
    }
    out
}

/// Maps Windows OLE `DROPEFFECT_*` bitmask to HexTk `GdkDragActions`.
pub fn ole_effect_to_gdk_actions(effect: u32) -> GdkDragActions {
    let mut out = Vec::new();
    if effect & DROPEFFECT_COPY != 0 {
        out.push(GdkDragAction::Copy);
    }
    if effect & DROPEFFECT_MOVE != 0 {
        out.push(GdkDragAction::Move);
    }
    if effect & DROPEFFECT_LINK != 0 {
        out.push(GdkDragAction::Link);
    }
    GdkDragActions::new(out)
}

/// Maps a single selected OLE `DROPEFFECT_*` to `Option<GdkDragAction>`.
pub const fn ole_effect_to_gdk_action(effect: u32) -> Option<GdkDragAction> {
    if effect & DROPEFFECT_COPY != 0 {
        Some(GdkDragAction::Copy)
    } else if effect & DROPEFFECT_MOVE != 0 {
        Some(GdkDragAction::Move)
    } else if effect & DROPEFFECT_LINK != 0 {
        Some(GdkDragAction::Link)
    } else {
        None
    }
}

/// Resolves the active Windows Explorer drop effect from allowed effects, held modifiers
/// (`Ctrl` = Copy, `Shift` = Move, `Ctrl+Shift`/`Alt` = Link), and widget preference.
pub fn resolve_drop_effect(
    allowed_effects: u32,
    key_state: u32,
    preferred: Option<GdkDragAction>,
) -> u32 {
    if allowed_effects == DROPEFFECT_NONE {
        return DROPEFFECT_NONE;
    }
    let ctrl = key_state & MK_CONTROL != 0;
    let shift = key_state & MK_SHIFT != 0;
    let alt = key_state & MK_ALT != 0;
    if ((ctrl && shift) || alt) && allowed_effects & DROPEFFECT_LINK != 0 {
        return DROPEFFECT_LINK;
    }
    if ctrl && allowed_effects & DROPEFFECT_COPY != 0 {
        return DROPEFFECT_COPY;
    }
    if shift && allowed_effects & DROPEFFECT_MOVE != 0 {
        return DROPEFFECT_MOVE;
    }
    if let Some(pref) = preferred {
        let mask = match pref {
            GdkDragAction::Copy => DROPEFFECT_COPY,
            GdkDragAction::Move => DROPEFFECT_MOVE,
            GdkDragAction::Link => DROPEFFECT_LINK,
            _ => DROPEFFECT_NONE,
        };
        if allowed_effects & mask != 0 {
            return mask;
        }
    }
    if allowed_effects & DROPEFFECT_COPY != 0 {
        DROPEFFECT_COPY
    } else if allowed_effects & DROPEFFECT_MOVE != 0 {
        DROPEFFECT_MOVE
    } else if allowed_effects & DROPEFFECT_LINK != 0 {
        DROPEFFECT_LINK
    } else {
        DROPEFFECT_NONE
    }
}

fn percent_encode_uri_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 16);
    for b in path.bytes() {
        let keep = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn percent_decode_uri(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Converts a Windows file path (`C:\Users\Me\a b.png` or `\\server\share\f.txt`) to RFC 8089 `file://` URI.
pub(crate) fn windows_path_to_file_uri(path: &str) -> String {
    let trimmed = path.trim();
    if let Some(unc) = trimmed.strip_prefix(r"\\") {
        let slashed = unc.replace('\\', "/");
        format!("file://{}", percent_encode_uri_path(&slashed))
    } else {
        let slashed = trimmed.replace('\\', "/");
        let prefixed = if slashed.starts_with('/') { slashed } else { format!("/{slashed}") };
        format!("file://{}", percent_encode_uri_path(&prefixed))
    }
}

/// Converts an RFC 8089 `file://` URI back into a Windows filesystem path.
pub(crate) fn file_uri_to_windows_path(uri: &str) -> Option<String> {
    let rest = uri.trim().strip_prefix("file://")?;
    let decoded = percent_decode_uri(rest);
    if let Some(local) = decoded.strip_prefix("localhost/") {
        return Some(local.replace('/', "\\"));
    }
    // Drive path: file:///C:/Users/... -> /C:/Users/... -> C:\Users\...
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(decoded[1..].replace('/', "\\"));
    }
    // UNC path: file://server/share/file -> \\server\share\file
    if !decoded.starts_with('/') {
        return Some(format!(r"\\{}", decoded.replace('/', "\\")));
    }
    Some(decoded.replace('/', "\\"))
}

/// Encodes a `text/uri-list` payload into a Windows `CF_HDROP` (`DROPFILES` + UTF-16LE double-NUL) buffer.
pub(crate) fn encode_hdrop_from_uri_list(uri_list: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(size_of::<DropFiles>() + uri_list.len() * 2 + 4);
    let header_bytes = size_of::<DropFiles>() as u32;
    out.extend_from_slice(&header_bytes.to_le_bytes()); // pFiles
    out.extend_from_slice(&0i32.to_le_bytes());         // pt.x
    out.extend_from_slice(&0i32.to_le_bytes());         // pt.y
    out.extend_from_slice(&0i32.to_le_bytes());         // fNC
    out.extend_from_slice(&1i32.to_le_bytes());         // fWide = TRUE
    for line in uri_list.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let path = file_uri_to_windows_path(line).unwrap_or_else(|| line.to_owned());
        for unit in path.encode_utf16().filter(|&u| u != 0) {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes()); // double-NUL terminator
    out
}

/// Decodes a Windows `CF_HDROP` (`DROPFILES`) byte buffer into a CRLF `text/uri-list` string.
pub(crate) fn decode_hdrop_to_uri_list(raw: &[u8]) -> Option<String> {
    if raw.len() < size_of::<DropFiles>() {
        return None;
    }
    let p_files = u32::from_le_bytes(raw[0..4].try_into().ok()?) as usize;
    let f_wide = i32::from_le_bytes(raw[16..20].try_into().ok()?);
    if p_files > raw.len() {
        return None;
    }
    let body = &raw[p_files..];
    let mut uris = Vec::new();
    if f_wide != 0 {
        let mut units = Vec::with_capacity(body.len() / 2);
        for chunk in body.chunks_exact(2) {
            units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
        for part in units.split(|&u| u == 0) {
            if part.is_empty() {
                break;
            }
            let path = String::from_utf16_lossy(part);
            uris.push(windows_path_to_file_uri(&path));
        }
    } else {
        for part in body.split(|&b| b == 0) {
            if part.is_empty() {
                break;
            }
            let path = String::from_utf8_lossy(part);
            uris.push(windows_path_to_file_uri(&path));
        }
    }
    if uris.is_empty() {
        return None;
    }
    let mut joined = uris.join("\r\n");
    joined.push_str("\r\n");
    Some(joined)
}

/// Drag-and-drop event delivered from Windows OLE `IDropTarget` / `DoDragDrop` to HexTk.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Win32DndEvent {
    Enter {
        win_id: u32,
        x: i32,
        y: i32,
        mimes: Vec<String>,
        allowed_actions: GdkDragActions,
    },
    Motion {
        win_id: u32,
        x: i32,
        y: i32,
        allowed_actions: GdkDragActions,
        key_state: u32,
    },
    Leave {
        win_id: u32,
    },
    Drop {
        win_id: u32,
        x: i32,
        y: i32,
        mimes: Vec<String>,
        action: Option<GdkDragAction>,
    },
    SourceFinished {
        action: Option<GdkDragAction>,
    },
    SourceCancelled,
}

/// Outbound drag source request queued from the UI thread onto the Win32 worker thread.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Win32OutboundDrag {
    pub payloads: BTreeMap<String, Vec<u8>>,
    pub allowed_actions: GdkDragActions,
}

type DndListener = Arc<dyn Fn(Win32DndEvent) + Send + Sync>;

#[derive(Default)]
struct Win32DndBridgeState {
    events: VecDeque<Win32DndEvent>,
    outbound_drags: VecDeque<Win32OutboundDrag>,
    active_offer_payloads: BTreeMap<String, Vec<u8>>,
    accepted_mime: Option<String>,
    preferred_action: Option<GdkDragAction>,
    listeners: Vec<(u64, DndListener)>,
    next_listener_id: u64,
}

/// Thread-safe bridge connecting Windows OLE COM drag-and-drop with HexTk's `gdk_drag`.
#[derive(Clone, Default)]
pub struct Win32DndBridge {
    inner: Arc<Mutex<Win32DndBridgeState>>,
}

impl Win32DndBridge {
    pub fn set_offer_acceptance(&self, mime: Option<String>, preferred_action: Option<GdkDragAction>) {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.accepted_mime = mime;
        st.preferred_action = preferred_action;
    }

    pub(crate) fn preferred_action(&self) -> Option<GdkDragAction> {
        let st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.preferred_action
    }

    pub(crate) fn set_active_offer_payloads(&self, payloads: BTreeMap<String, Vec<u8>>) {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.active_offer_payloads = payloads;
    }

    pub fn read_offer_data(&self, mime: &str) -> Option<Vec<u8>> {
        let st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.active_offer_payloads.get(mime).cloned()
    }

    pub fn start_drag(&self, payloads: BTreeMap<String, Vec<u8>>, allowed_actions: GdkDragActions) {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.outbound_drags.push_back(Win32OutboundDrag { payloads, allowed_actions });
    }

    pub(crate) fn pop_outbound_drag(&self) -> Option<Win32OutboundDrag> {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.outbound_drags.pop_front()
    }

    pub(crate) fn emit(&self, event: Win32DndEvent) {
        let listeners = {
            let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if matches!(event, Win32DndEvent::Leave { .. }) {
                st.active_offer_payloads.clear();
                st.accepted_mime = None;
                st.preferred_action = None;
            }
            if st.events.len() >= 1024 {
                st.events.pop_front();
            }
            st.events.push_back(event.clone());
            st.listeners.iter().map(|(_, cb)| Arc::clone(cb)).collect::<Vec<_>>()
        };
        for cb in listeners {
            cb(event.clone());
        }
    }

    pub fn poll_events(&self) -> Vec<Win32DndEvent> {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.events.drain(..).collect()
    }

    pub fn add_event_listener(&self, listener: DndListener) -> u64 {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        st.next_listener_id = st.next_listener_id.saturating_add(1).max(1);
        let id = st.next_listener_id;
        st.listeners.push((id, listener));
        id
    }

    pub fn remove_event_listener(&self, id: u64) -> bool {
        let mut st = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let before = st.listeners.len();
        st.listeners.retain(|(existing, _)| *existing != id);
        st.listeners.len() != before
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
pub(crate) mod ole_com {
    use super::super::ffi::{
        Bool32, CF_HDROP, CF_UNICODETEXT, Dword, Hglobal, Hresult, Hwnd, Point, Uint, decode_wide,
        encode_wide,
    };
    use super::{
        DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DROPEFFECT_NONE,
        DV_E_FORMATETC, DVASPECT_CONTENT, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, FormatEtc,
        GMEM_MOVEABLE, Guid, IID_IDATAOBJECT, IID_IDROPSOURCE, IID_IDROPTARGET, IID_IUNKNOWN,
        MK_LBUTTON, PointL, S_FALSE, S_OK, StgMedium, TYMED_HGLOBAL, Win32DndBridge, Win32DndEvent,
        Win32OutboundDrag, decode_hdrop_to_uri_list, encode_hdrop_from_uri_list,
        gdk_actions_to_ole_effect, ole_effect_to_gdk_action, ole_effect_to_gdk_actions,
        resolve_drop_effect,
    };
    use libloading::Library;
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicU32, Ordering};

    // COM IDataObject vtable (first 5 methods needed for GetData + QueryGetData)
    #[repr(C)]
    struct IDataObjectVtbl {
        query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> Hresult,
        get_data_here: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> Hresult,
        query_get_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc) -> Hresult,
        get_canonical_format_etc: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut FormatEtc) -> Hresult,
        set_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *const StgMedium, Bool32) -> Hresult,
        enum_format_etc: unsafe extern "system" fn(*mut c_void, Dword, *mut *mut c_void) -> Hresult,
        d_advise: unsafe extern "system" fn(*mut c_void, *const FormatEtc, Dword, *mut c_void, *mut Dword) -> Hresult,
        d_unadvise: unsafe extern "system" fn(*mut c_void, Dword) -> Hresult,
        enum_d_advise: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
    }

    #[repr(C)]
    struct IDropTargetVtbl {
        query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        drag_enter: unsafe extern "system" fn(*mut c_void, *mut c_void, Dword, PointL, *mut Dword) -> Hresult,
        drag_over: unsafe extern "system" fn(*mut c_void, Dword, PointL, *mut Dword) -> Hresult,
        drag_leave: unsafe extern "system" fn(*mut c_void) -> Hresult,
        drop: unsafe extern "system" fn(*mut c_void, *mut c_void, Dword, PointL, *mut Dword) -> Hresult,
    }

    #[repr(C)]
    struct IDropSourceVtbl {
        query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        query_continue_drag: unsafe extern "system" fn(*mut c_void, Bool32, Dword) -> Hresult,
        give_feedback: unsafe extern "system" fn(*mut c_void, Dword) -> Hresult,
    }

    pub(crate) struct OleApi {
        _ole32: Library,
        _kernel32: Library,
        _user32: Library,
        ole_initialize: unsafe extern "system" fn(*mut c_void) -> Hresult,
        ole_uninitialize: unsafe extern "system" fn(),
        register_drag_drop: unsafe extern "system" fn(Hwnd, *mut c_void) -> Hresult,
        revoke_drag_drop: unsafe extern "system" fn(Hwnd) -> Hresult,
        do_drag_drop: unsafe extern "system" fn(*mut c_void, *mut c_void, Dword, *mut Dword) -> Hresult,
        release_stg_medium: unsafe extern "system" fn(*mut StgMedium),
        global_alloc: unsafe extern "system" fn(Uint, usize) -> Hglobal,
        global_lock: unsafe extern "system" fn(Hglobal) -> *mut c_void,
        global_unlock: unsafe extern "system" fn(Hglobal) -> Bool32,
        global_size: unsafe extern "system" fn(Hglobal) -> usize,
        register_clipboard_format_w: unsafe extern "system" fn(*const u16) -> Uint,
        screen_to_client: unsafe extern "system" fn(Hwnd, *mut Point) -> Bool32,
        cf_png: u16,
        cf_html: u16,
        initialized: bool,
    }

    impl OleApi {
        pub(crate) fn load_and_init() -> Option<Self> {
            let ole32 = unsafe { Library::new("ole32.dll") }.ok()?;
            let kernel32 = unsafe { Library::new("kernel32.dll") }.ok()?;
            let user32 = unsafe { Library::new("user32.dll") }.ok()?;
            unsafe {
                let ole_initialize: unsafe extern "system" fn(*mut c_void) -> Hresult =
                    *ole32.get(b"OleInitialize\0").ok()?;
                let ole_uninitialize = *ole32.get(b"OleUninitialize\0").ok()?;
                let register_drag_drop = *ole32.get(b"RegisterDragDrop\0").ok()?;
                let revoke_drag_drop = *ole32.get(b"RevokeDragDrop\0").ok()?;
                let do_drag_drop = *ole32.get(b"DoDragDrop\0").ok()?;
                let release_stg_medium = *ole32.get(b"ReleaseStgMedium\0").ok()?;
                let global_alloc = *kernel32.get(b"GlobalAlloc\0").ok()?;
                let global_lock = *kernel32.get(b"GlobalLock\0").ok()?;
                let global_unlock = *kernel32.get(b"GlobalUnlock\0").ok()?;
                let global_size = *kernel32.get(b"GlobalSize\0").ok()?;
                let register_clipboard_format_w: unsafe extern "system" fn(*const u16) -> Uint =
                    *user32.get(b"RegisterClipboardFormatW\0").ok()?;
                let screen_to_client = *user32.get(b"ScreenToClient\0").ok()?;

                let hr = ole_initialize(ptr::null_mut());
                let initialized = hr == S_OK || hr == S_FALSE;
                let png_w = encode_wide("PNG");
                let html_w = encode_wide("HTML Format");
                let cf_png = register_clipboard_format_w(png_w.as_ptr()) as u16;
                let cf_html = register_clipboard_format_w(html_w.as_ptr()) as u16;
                Some(Self {
                    _ole32: ole32,
                    _kernel32: kernel32,
                    _user32: user32,
                    ole_initialize,
                    ole_uninitialize,
                    register_drag_drop,
                    revoke_drag_drop,
                    do_drag_drop,
                    release_stg_medium,
                    global_alloc,
                    global_lock,
                    global_unlock,
                    global_size,
                    register_clipboard_format_w,
                    screen_to_client,
                    cf_png,
                    cf_html,
                    initialized,
                })
            }
        }

        fn read_hglobal_bytes(&self, hglobal: Hglobal) -> Option<Vec<u8>> {
            if hglobal.is_null() {
                return None;
            }
            let size = unsafe { (self.global_size)(hglobal) };
            if size == 0 {
                return None;
            }
            let ptr = unsafe { (self.global_lock)(hglobal) };
            if ptr.is_null() {
                return None;
            }
            let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec();
            let _ = unsafe { (self.global_unlock)(hglobal) };
            Some(bytes)
        }

        fn alloc_hglobal_bytes(&self, data: &[u8]) -> Hglobal {
            let hglobal = unsafe { (self.global_alloc)(GMEM_MOVEABLE, data.len().max(1)) };
            if hglobal.is_null() {
                return ptr::null_mut();
            }
            let dst = unsafe { (self.global_lock)(hglobal) };
            if !dst.is_null() && !data.is_empty() {
                unsafe { ptr::copy_nonoverlapping(data.as_ptr(), dst as *mut u8, data.len()) };
                let _ = unsafe { (self.global_unlock)(hglobal) };
            }
            hglobal
        }

        unsafe fn extract_payloads(&self, data_obj: *mut c_void) -> BTreeMap<String, Vec<u8>> {
            let mut map = BTreeMap::new();
            if data_obj.is_null() {
                return map;
            }
            let vtbl = unsafe { &**(data_obj as *const *const IDataObjectVtbl) };
            let try_format = |cf: u16| -> Option<Vec<u8>> {
                if cf == 0 {
                    return None;
                }
                let fe = FormatEtc {
                    cf_format: cf,
                    ptd: ptr::null_mut(),
                    dw_aspect: DVASPECT_CONTENT,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL,
                };
                let mut med = StgMedium { tymed: 0, data: ptr::null_mut(), punk_for_release: ptr::null_mut() };
                if unsafe { (vtbl.get_data)(data_obj, &fe, &mut med) } != S_OK {
                    return None;
                }
                let bytes = if med.tymed == TYMED_HGLOBAL {
                    self.read_hglobal_bytes(med.data)
                } else {
                    None
                };
                unsafe { (self.release_stg_medium)(&mut med) };
                bytes
            };

            if let Some(raw) = try_format(CF_HDROP as u16)
                && let Some(uris) = decode_hdrop_to_uri_list(&raw)
            {
                map.insert("text/uri-list".to_owned(), uris.into_bytes());
            }
            if let Some(raw) = try_format(CF_UNICODETEXT as u16) {
                let mut units = Vec::with_capacity(raw.len() / 2);
                for chunk in raw.chunks_exact(2) {
                    units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
                }
                let text = decode_wide(&units);
                map.insert("text/plain;charset=utf-8".to_owned(), text.into_bytes());
            }
            if let Some(raw) = try_format(self.cf_png) {
                map.insert("image/png".to_owned(), raw);
            }
            if let Some(raw) = try_format(self.cf_html) {
                map.insert("text/html".to_owned(), raw);
            }
            map
        }

        pub(crate) fn register_window(&self, hwnd: usize, win_id: u32, bridge: Win32DndBridge) -> bool {
            if !self.initialized || hwnd == 0 {
                return false;
            }
            let target = Box::into_raw(Box::new(ComDropTarget {
                vtbl: &DROP_TARGET_VTBL,
                ref_count: AtomicU32::new(1),
                hwnd: hwnd as Hwnd,
                win_id,
                bridge,
                api: self as *const OleApi,
            }));
            let hr = unsafe { (self.register_drag_drop)(hwnd as Hwnd, target.cast()) };
            // Release our initial ref (OLE holds its own ref if RegisterDragDrop succeeded).
            unsafe { drop_target_release(target.cast()) };
            hr == S_OK
        }

        pub(crate) fn revoke_window(&self, hwnd: usize) {
            if self.initialized && hwnd != 0 {
                let _ = unsafe { (self.revoke_drag_drop)(hwnd as Hwnd) };
            }
        }

        pub(crate) fn run_outbound_drag(&self, drag: Win32OutboundDrag, bridge: &Win32DndBridge) {
            if !self.initialized {
                bridge.emit(Win32DndEvent::SourceCancelled);
                return;
            }
            let mut formats: Vec<(u16, Vec<u8>)> = Vec::new();
            for (mime, data) in &drag.payloads {
                match mime.as_str() {
                    "text/plain;charset=utf-8" | "text/plain" | "UTF8_STRING" => {
                        let s = String::from_utf8_lossy(data);
                        let wide = encode_wide(&s);
                        let mut bytes = Vec::with_capacity(wide.len() * 2);
                        for u in wide {
                            bytes.extend_from_slice(&u.to_le_bytes());
                        }
                        formats.push((CF_UNICODETEXT as u16, bytes));
                    }
                    "text/uri-list" => {
                        let s = String::from_utf8_lossy(data);
                        formats.push((CF_HDROP as u16, encode_hdrop_from_uri_list(&s)));
                    }
                    "image/png" if self.cf_png != 0 => formats.push((self.cf_png, data.clone())),
                    "text/html" if self.cf_html != 0 => formats.push((self.cf_html, data.clone())),
                    other => {
                        let w = encode_wide(other);
                        let cf = unsafe { (self.register_clipboard_format_w)(w.as_ptr()) } as u16;
                        if cf != 0 {
                            formats.push((cf, data.clone()));
                        }
                    }
                }
            }

            let data_obj = Box::into_raw(Box::new(ComDataObject {
                vtbl: &DATA_OBJECT_VTBL,
                ref_count: AtomicU32::new(1),
                formats,
                api: self as *const OleApi,
            }));
            let drop_src = Box::into_raw(Box::new(ComDropSource {
                vtbl: &DROP_SOURCE_VTBL,
                ref_count: AtomicU32::new(1),
            }));
            let allowed = gdk_actions_to_ole_effect(drag.allowed_actions);
            let mut effect: Dword = DROPEFFECT_NONE;
            let hr = unsafe {
                (self.do_drag_drop)(data_obj.cast(), drop_src.cast(), allowed, &mut effect)
            };
            unsafe {
                data_object_release(data_obj.cast());
                drop_source_release(drop_src.cast());
            }
            if hr == DRAGDROP_S_DROP {
                bridge.emit(Win32DndEvent::SourceFinished { action: ole_effect_to_gdk_action(effect) });
            } else {
                bridge.emit(Win32DndEvent::SourceCancelled);
            }
        }
    }

    impl Drop for OleApi {
        fn drop(&mut self) {
            if self.initialized {
                let _ = self.ole_initialize;
                unsafe { (self.ole_uninitialize)() };
            }
        }
    }

    #[repr(C)]
    struct ComDropTarget {
        vtbl: *const IDropTargetVtbl,
        ref_count: AtomicU32,
        hwnd: Hwnd,
        win_id: u32,
        bridge: Win32DndBridge,
        api: *const OleApi,
    }

    static DROP_TARGET_VTBL: IDropTargetVtbl = IDropTargetVtbl {
        query_interface: drop_target_qi,
        add_ref: drop_target_add_ref,
        release: drop_target_release,
        drag_enter: drop_target_enter,
        drag_over: drop_target_over,
        drag_leave: drop_target_leave,
        drop: drop_target_drop,
    };

    unsafe extern "system" fn drop_target_qi(this: *mut c_void, riid: *const Guid, out: *mut *mut c_void) -> Hresult {
        if out.is_null() || riid.is_null() {
            return E_INVALIDARG;
        }
        let id = unsafe { *riid };
        if id == IID_IUNKNOWN || id == IID_IDROPTARGET {
            unsafe {
                *out = this;
                drop_target_add_ref(this);
            }
            S_OK
        } else {
            unsafe { *out = ptr::null_mut() };
            E_NOINTERFACE
        }
    }

    unsafe extern "system" fn drop_target_add_ref(this: *mut c_void) -> u32 {
        let obj = unsafe { &*(this as *const ComDropTarget) };
        obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn drop_target_release(this: *mut c_void) -> u32 {
        let obj = unsafe { &*(this as *const ComDropTarget) };
        let prev = obj.ref_count.fetch_sub(1, Ordering::Release);
        if prev == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            drop(unsafe { Box::from_raw(this as *mut ComDropTarget) });
        }
        prev.saturating_sub(1)
    }

    fn client_xy(api: &OleApi, hwnd: Hwnd, pt: PointL) -> (i32, i32) {
        let mut p = Point { x: pt.x, y: pt.y };
        let _ = unsafe { (api.screen_to_client)(hwnd, &mut p) };
        (p.x, p.y)
    }

    unsafe extern "system" fn drop_target_enter(
        this: *mut c_void,
        data_obj: *mut c_void,
        key_state: Dword,
        pt: PointL,
        effect: *mut Dword,
    ) -> Hresult {
        let obj = unsafe { &*(this as *const ComDropTarget) };
        let api = unsafe { &*obj.api };
        let payloads = unsafe { api.extract_payloads(data_obj) };
        let mimes: Vec<String> = payloads.keys().cloned().collect();
        obj.bridge.set_active_offer_payloads(payloads);
        let allowed = if effect.is_null() { DROPEFFECT_NONE } else { unsafe { *effect } };
        let (x, y) = client_xy(api, obj.hwnd, pt);
        obj.bridge.emit(Win32DndEvent::Enter {
            win_id: obj.win_id,
            x,
            y,
            mimes,
            allowed_actions: ole_effect_to_gdk_actions(allowed),
        });
        if !effect.is_null() {
            unsafe { *effect = resolve_drop_effect(allowed, key_state, obj.bridge.preferred_action()) };
        }
        S_OK
    }

    unsafe extern "system" fn drop_target_over(
        this: *mut c_void,
        key_state: Dword,
        pt: PointL,
        effect: *mut Dword,
    ) -> Hresult {
        let obj = unsafe { &*(this as *const ComDropTarget) };
        let api = unsafe { &*obj.api };
        let allowed = if effect.is_null() { DROPEFFECT_NONE } else { unsafe { *effect } };
        let (x, y) = client_xy(api, obj.hwnd, pt);
        obj.bridge.emit(Win32DndEvent::Motion {
            win_id: obj.win_id,
            x,
            y,
            allowed_actions: ole_effect_to_gdk_actions(allowed),
            key_state,
        });
        if !effect.is_null() {
            unsafe { *effect = resolve_drop_effect(allowed, key_state, obj.bridge.preferred_action()) };
        }
        S_OK
    }

    unsafe extern "system" fn drop_target_leave(this: *mut c_void) -> Hresult {
        let obj = unsafe { &*(this as *const ComDropTarget) };
        obj.bridge.emit(Win32DndEvent::Leave { win_id: obj.win_id });
        S_OK
    }

    unsafe extern "system" fn drop_target_drop(
        this: *mut c_void,
        data_obj: *mut c_void,
        key_state: Dword,
        pt: PointL,
        effect: *mut Dword,
    ) -> Hresult {
        let obj = unsafe { &*(this as *const ComDropTarget) };
        let api = unsafe { &*obj.api };
        let payloads = unsafe { api.extract_payloads(data_obj) };
        let mimes: Vec<String> = payloads.keys().cloned().collect();
        obj.bridge.set_active_offer_payloads(payloads);
        let allowed = if effect.is_null() { DROPEFFECT_NONE } else { unsafe { *effect } };
        let resolved = resolve_drop_effect(allowed, key_state, obj.bridge.preferred_action());
        if !effect.is_null() {
            unsafe { *effect = resolved };
        }
        let (x, y) = client_xy(api, obj.hwnd, pt);
        obj.bridge.emit(Win32DndEvent::Drop {
            win_id: obj.win_id,
            x,
            y,
            mimes,
            action: ole_effect_to_gdk_action(resolved),
        });
        S_OK
    }

    #[repr(C)]
    struct ComDropSource {
        vtbl: *const IDropSourceVtbl,
        ref_count: AtomicU32,
    }

    static DROP_SOURCE_VTBL: IDropSourceVtbl = IDropSourceVtbl {
        query_interface: drop_source_qi,
        add_ref: drop_source_add_ref,
        release: drop_source_release,
        query_continue_drag: drop_source_query_continue,
        give_feedback: drop_source_give_feedback,
    };

    unsafe extern "system" fn drop_source_qi(this: *mut c_void, riid: *const Guid, out: *mut *mut c_void) -> Hresult {
        if out.is_null() || riid.is_null() {
            return E_INVALIDARG;
        }
        let id = unsafe { *riid };
        if id == IID_IUNKNOWN || id == IID_IDROPSOURCE {
            unsafe {
                *out = this;
                drop_source_add_ref(this);
            }
            S_OK
        } else {
            unsafe { *out = ptr::null_mut() };
            E_NOINTERFACE
        }
    }

    unsafe extern "system" fn drop_source_add_ref(this: *mut c_void) -> u32 {
        let obj = unsafe { &*(this as *const ComDropSource) };
        obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn drop_source_release(this: *mut c_void) -> u32 {
        let obj = unsafe { &*(this as *const ComDropSource) };
        let prev = obj.ref_count.fetch_sub(1, Ordering::Release);
        if prev == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            drop(unsafe { Box::from_raw(this as *mut ComDropSource) });
        }
        prev.saturating_sub(1)
    }

    unsafe extern "system" fn drop_source_query_continue(
        _this: *mut c_void,
        escape_pressed: Bool32,
        key_state: Dword,
    ) -> Hresult {
        if escape_pressed != 0 {
            DRAGDROP_S_CANCEL
        } else if (key_state & MK_LBUTTON) == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    unsafe extern "system" fn drop_source_give_feedback(_this: *mut c_void, _effect: Dword) -> Hresult {
        DRAGDROP_S_USEDEFAULTCURSORS
    }

    #[repr(C)]
    struct ComDataObject {
        vtbl: *const IDataObjectVtbl,
        ref_count: AtomicU32,
        formats: Vec<(u16, Vec<u8>)>,
        api: *const OleApi,
    }

    static DATA_OBJECT_VTBL: IDataObjectVtbl = IDataObjectVtbl {
        query_interface: data_object_qi,
        add_ref: data_object_add_ref,
        release: data_object_release,
        get_data: data_object_get_data,
        get_data_here: data_object_not_impl_med,
        query_get_data: data_object_query_get_data,
        get_canonical_format_etc: data_object_not_impl_canon,
        set_data: data_object_not_impl_set,
        enum_format_etc: data_object_not_impl_enum,
        d_advise: data_object_not_impl_advise,
        d_unadvise: data_object_not_impl_unadvise,
        enum_d_advise: data_object_not_impl_enum_advise,
    };

    unsafe extern "system" fn data_object_qi(this: *mut c_void, riid: *const Guid, out: *mut *mut c_void) -> Hresult {
        if out.is_null() || riid.is_null() {
            return E_INVALIDARG;
        }
        let id = unsafe { *riid };
        if id == IID_IUNKNOWN || id == IID_IDATAOBJECT {
            unsafe {
                *out = this;
                data_object_add_ref(this);
            }
            S_OK
        } else {
            unsafe { *out = ptr::null_mut() };
            E_NOINTERFACE
        }
    }

    unsafe extern "system" fn data_object_add_ref(this: *mut c_void) -> u32 {
        let obj = unsafe { &*(this as *const ComDataObject) };
        obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn data_object_release(this: *mut c_void) -> u32 {
        let obj = unsafe { &*(this as *const ComDataObject) };
        let prev = obj.ref_count.fetch_sub(1, Ordering::Release);
        if prev == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            drop(unsafe { Box::from_raw(this as *mut ComDataObject) });
        }
        prev.saturating_sub(1)
    }

    unsafe extern "system" fn data_object_get_data(
        this: *mut c_void,
        fe: *const FormatEtc,
        med: *mut StgMedium,
    ) -> Hresult {
        if fe.is_null() || med.is_null() {
            return E_INVALIDARG;
        }
        let obj = unsafe { &*(this as *const ComDataObject) };
        let fe = unsafe { &*fe };
        if (fe.tymed & TYMED_HGLOBAL) == 0 {
            return DV_E_FORMATETC;
        }
        let Some((_, bytes)) = obj.formats.iter().find(|(cf, _)| *cf == fe.cf_format) else {
            return DV_E_FORMATETC;
        };
        let api = unsafe { &*obj.api };
        let hglobal = api.alloc_hglobal_bytes(bytes);
        if hglobal.is_null() {
            return E_INVALIDARG;
        }
        unsafe {
            *med = StgMedium { tymed: TYMED_HGLOBAL, data: hglobal, punk_for_release: ptr::null_mut() };
        }
        S_OK
    }

    unsafe extern "system" fn data_object_query_get_data(this: *mut c_void, fe: *const FormatEtc) -> Hresult {
        if fe.is_null() {
            return E_INVALIDARG;
        }
        let obj = unsafe { &*(this as *const ComDataObject) };
        let fe = unsafe { &*fe };
        if (fe.tymed & TYMED_HGLOBAL) != 0 && obj.formats.iter().any(|(cf, _)| *cf == fe.cf_format) {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    unsafe extern "system" fn data_object_not_impl_med(_: *mut c_void, _: *const FormatEtc, _: *mut StgMedium) -> Hresult { E_NOTIMPL }
    unsafe extern "system" fn data_object_not_impl_canon(_: *mut c_void, _: *const FormatEtc, _: *mut FormatEtc) -> Hresult { E_NOTIMPL }
    unsafe extern "system" fn data_object_not_impl_set(_: *mut c_void, _: *const FormatEtc, _: *const StgMedium, _: Bool32) -> Hresult { E_NOTIMPL }
    unsafe extern "system" fn data_object_not_impl_enum(_: *mut c_void, _: Dword, _: *mut *mut c_void) -> Hresult { E_NOTIMPL }
    unsafe extern "system" fn data_object_not_impl_advise(_: *mut c_void, _: *const FormatEtc, _: Dword, _: *mut c_void, _: *mut Dword) -> Hresult { E_NOTIMPL }
    unsafe extern "system" fn data_object_not_impl_unadvise(_: *mut c_void, _: Dword) -> Hresult { E_NOTIMPL }
    unsafe extern "system" fn data_object_not_impl_enum_advise(_: *mut c_void, _: *mut *mut c_void) -> Hresult { E_NOTIMPL }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ole_drop_effects_respect_windows_modifier_conventions() {
        let all = gdk_actions_to_ole_effect(GdkDragActions::new([
            GdkDragAction::Copy,
            GdkDragAction::Move,
            GdkDragAction::Link,
        ]));
        assert_eq!(all, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        assert_eq!(resolve_drop_effect(all, MK_CONTROL, None), DROPEFFECT_COPY);
        assert_eq!(resolve_drop_effect(all, MK_SHIFT, None), DROPEFFECT_MOVE);
        assert_eq!(resolve_drop_effect(all, MK_CONTROL | MK_SHIFT, None), DROPEFFECT_LINK);
        assert_eq!(resolve_drop_effect(all, MK_ALT, None), DROPEFFECT_LINK);
        assert_eq!(resolve_drop_effect(all, 0, Some(GdkDragAction::Move)), DROPEFFECT_MOVE);
        assert_eq!(ole_effect_to_gdk_action(DROPEFFECT_LINK), Some(GdkDragAction::Link));
    }

    #[test]
    fn hdrop_uri_list_round_trip_handles_spaces_unicode_and_unc() {
        let uri_list = "file:///C:/Users/Alice/My%20Docs/relat%C3%B3rio.pdf\r\nfile://fileserver/share/logo.png\r\n";
        let hdrop = encode_hdrop_from_uri_list(uri_list);
        assert!(hdrop.len() > size_of::<DropFiles>());
        let decoded = decode_hdrop_to_uri_list(&hdrop).unwrap();
        assert_eq!(decoded, uri_list);
    }

    #[test]
    fn win32_dnd_bridge_fans_out_events_and_clears_offer_on_leave() {
        let bridge = Win32DndBridge::default();
        let seen = Arc::new(Mutex::new(0usize));
        let seen_clone = Arc::clone(&seen);
        let id = bridge.add_event_listener(Arc::new(move |_| {
            *seen_clone.lock().unwrap() += 1;
        }));

        let mut payloads = BTreeMap::new();
        payloads.insert("text/uri-list".to_owned(), b"file:///C:/test.txt\r\n".to_vec());
        bridge.set_active_offer_payloads(payloads);
        bridge.emit(Win32DndEvent::Enter {
            win_id: 3,
            x: 20,
            y: 40,
            mimes: vec!["text/uri-list".to_owned()],
            allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
        });
        assert_eq!(bridge.read_offer_data("text/uri-list").unwrap(), b"file:///C:/test.txt\r\n");

        bridge.emit(Win32DndEvent::Leave { win_id: 3 });
        assert!(bridge.read_offer_data("text/uri-list").is_none());
        assert_eq!(*seen.lock().unwrap(), 2);
        assert!(bridge.remove_event_listener(id));
    }
}

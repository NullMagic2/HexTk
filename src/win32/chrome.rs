//! Native Win32 CSD chrome (`WM_NCCALCSIZE`, `WM_NCHITTEST` + Win11 Snap Layouts
//! `HTMAXBUTTON`), DWM drop shadows, rounded corners, dark titlebar, and `ITaskbarList3`
//! taskbar progress / attention alerts.
//!
//! All `unsafe` `dwmapi.dll` / `ole32.dll` / `user32.dll` calls are strictly isolated inside
//! `#[cfg(target_os = "windows")] mod native_chrome`.

#![deny(unsafe_code)]
#![allow(dead_code)]

use super::ffi::{
    DWMWCP_DEFAULT, DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWCP_ROUNDSMALL, HTCAPTION, HTCLIENT,
    HTMAXBUTTON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, Lresult, Rect, USER_DEFAULT_SCREEN_DPI,
};
use crate::x11::X11ResizeEdge;

/// Default logical resize border width (matches HexTk's `window.rs::csd_resize_edge`).
pub(crate) const DEFAULT_CSD_RESIZE_BORDER_PX: i32 = 5;
/// Default logical HeaderBar/titlebar drag band height when CSD is enabled without explicit rects.
pub(crate) const DEFAULT_CSD_CAPTION_HEIGHT_PX: i32 = 38;

/// DWM window attribute IDs beyond those already declared in `win32::ffi`.
pub(crate) const DWMWA_USE_IMMERSIVE_DARK_MODE_PRE_20H1: u32 = 19;
pub(crate) const DWMWA_BORDER_COLOR: u32 = 34;
pub(crate) const DWMWA_CAPTION_COLOR: u32 = 35;
pub(crate) const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
pub(crate) const DWMWA_COLOR_DEFAULT: u32 = 0xFFFF_FFFF;

/// `ITaskbarList3::SetProgressState` flags (`ShObjIdl_core.h`).
pub(crate) const TBPF_NOPROGRESS: u32 = 0x0000_0000;
pub(crate) const TBPF_INDETERMINATE: u32 = 0x0000_0001;
pub(crate) const TBPF_NORMAL: u32 = 0x0000_0002;
pub(crate) const TBPF_ERROR: u32 = 0x0000_0004;
pub(crate) const TBPF_PAUSED: u32 = 0x0000_0008;

/// `FlashWindowEx` flags (`WinUser.h`).
pub(crate) const FLASHW_STOP: u32 = 0x0000_0000;
pub(crate) const FLASHW_CAPTION: u32 = 0x0000_0001;
pub(crate) const FLASHW_TRAY: u32 = 0x0000_0002;
pub(crate) const FLASHW_ALL: u32 = FLASHW_CAPTION | FLASHW_TRAY;
pub(crate) const FLASHW_TIMERNOFG: u32 = 0x0000_000C;

/// Logical client-space rectangle used for CSD hit-test regions (buttons, caption bands, maximize).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Win32ChromeRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Win32ChromeRect {
    pub(crate) const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    /// Scales a logical rectangle into physical client pixels at `dpi`.
    pub(crate) fn scaled(self, dpi: u32) -> Self {
        let x0 = scale_logical_coord(self.x, dpi);
        let y0 = scale_logical_coord(self.y, dpi);
        let x1 = scale_logical_coord(self.x.saturating_add(self.width.max(0)), dpi);
        let y1 = scale_logical_coord(self.y.saturating_add(self.height.max(0)), dpi);
        Self {
            x: x0,
            y: y0,
            width: x1.saturating_sub(x0),
            height: y1.saturating_sub(y0),
        }
    }

    pub(crate) const fn contains(self, px: i32, py: i32) -> bool {
        self.width > 0
            && self.height > 0
            && px >= self.x
            && py >= self.y
            && px < self.x.saturating_add(self.width)
            && py < self.y.saturating_add(self.height)
    }
}

/// Windows 11 DWM corner rounding preference (`DWM_WINDOW_CORNER_PREFERENCE`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Win32CornerPreference {
    #[default]
    Default,
    DoNotRound,
    Round,
    RoundSmall,
}

impl Win32CornerPreference {
    pub(crate) const fn to_dwm_u32(self) -> u32 {
        match self {
            Self::Default => DWMWCP_DEFAULT,
            Self::DoNotRound => DWMWCP_DONOTROUND,
            Self::Round => DWMWCP_ROUND,
            Self::RoundSmall => DWMWCP_ROUNDSMALL,
        }
    }

    /// Chooses the appropriate native Windows 11 corner preference for a window's role & state.
    pub(crate) const fn for_window_state(
        is_popup: bool,
        maximized: bool,
        fullscreen: bool,
        corners_enabled: bool,
    ) -> Self {
        if !corners_enabled || maximized || fullscreen {
            Self::DoNotRound
        } else if is_popup {
            Self::RoundSmall
        } else {
            Self::Round
        }
    }
}

/// Per-window native CSD chrome and DWM appearance configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Win32ChromeConfig {
    /// Whether HexTk owns client-side decorations (`WM_NCCALCSIZE` + `WM_NCHITTEST`).
    pub csd_enabled: bool,
    /// Whether resize handles (`HTLEFT`..`HTBOTTOMRIGHT`) are active on CSD edges.
    pub resizable: bool,
    /// Logical resize handle width in 96-DPI pixels (default `5`).
    pub resize_border_logical_px: i32,
    /// Fallback top logical caption drag height when `caption_rects` is empty (default `38`).
    pub caption_height_logical_px: i32,
    /// Optional logical bounds of the CSD maximize/restore button for Windows 11 Snap Layouts (`HTMAXBUTTON`).
    pub maximize_button_rect: Option<Win32ChromeRect>,
    /// Interactive widget rectangles inside the titlebar that must receive `HTCLIENT` instead of `HTCAPTION`.
    pub interactive_rects: Vec<Win32ChromeRect>,
    /// Optional explicit logical caption drag rectangles; if empty, the top `caption_height_logical_px` strip is used.
    pub caption_rects: Vec<Win32ChromeRect>,
    /// Drives `DWMWA_USE_IMMERSIVE_DARK_MODE`.
    pub dark_mode: bool,
    /// Enables native Windows 11 rounded corners (`DWMWCP_ROUND` / `DWMWCP_ROUNDSMALL`).
    pub corners_enabled: bool,
    /// Optional Win32 `COLORREF` (`0x00BBGGRR`) override for `DWMWA_BORDER_COLOR`.
    pub border_color: Option<u32>,
}

impl Default for Win32ChromeConfig {
    fn default() -> Self {
        Self {
            csd_enabled: false,
            resizable: true,
            resize_border_logical_px: DEFAULT_CSD_RESIZE_BORDER_PX,
            caption_height_logical_px: DEFAULT_CSD_CAPTION_HEIGHT_PX,
            maximize_button_rect: None,
            interactive_rects: Vec::new(),
            caption_rects: Vec::new(),
            dark_mode: false,
            corners_enabled: true,
            border_color: None,
        }
    }
}

impl Win32ChromeConfig {
    pub(crate) fn csd_default(dark_mode: bool) -> Self {
        Self {
            csd_enabled: true,
            dark_mode,
            ..Self::default()
        }
    }
}

/// Windows taskbar progress indicator state (`ITaskbarList3`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Win32TaskbarProgressState {
    #[default]
    NoProgress,
    Indeterminate,
    Normal,
    Error,
    Paused,
}

impl Win32TaskbarProgressState {
    pub(crate) const fn to_tbpf_flags(self) -> u32 {
        match self {
            Self::NoProgress => TBPF_NOPROGRESS,
            Self::Indeterminate => TBPF_INDETERMINATE,
            Self::Normal => TBPF_NORMAL,
            Self::Error => TBPF_ERROR,
            Self::Paused => TBPF_PAUSED,
        }
    }
}

/// Windows taskbar progress value (`completed` out of `total`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Win32TaskbarProgress {
    pub state: Win32TaskbarProgressState,
    pub completed: u64,
    pub total: u64,
}

impl Win32TaskbarProgress {
    pub(crate) const fn normalized(self) -> Self {
        match self.state {
            Win32TaskbarProgressState::NoProgress | Win32TaskbarProgressState::Indeterminate => Self {
                state: self.state,
                completed: 0,
                total: 0,
            },
            Win32TaskbarProgressState::Normal
            | Win32TaskbarProgressState::Error
            | Win32TaskbarProgressState::Paused => {
                let total = if self.total == 0 { 100 } else { self.total };
                let completed = if self.completed > total { total } else { self.completed };
                Self { state: self.state, completed, total }
            }
        }
    }
}

/// Scales a signed logical coordinate at 96 DPI into physical pixels at `dpi`.
pub(crate) fn scale_logical_coord(logical: i32, dpi: u32) -> i32 {
    let dpi = i64::from(dpi.max(48));
    let base = i64::from(USER_DEFAULT_SCREEN_DPI);
    let num = i64::from(logical) * dpi;
    let rounded = if num >= 0 {
        (num + base / 2) / base
    } else {
        (num - base / 2) / base
    };
    rounded.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Scales a positive logical thickness (such as a resize border) into physical pixels (minimum 1).
pub(crate) fn scale_logical_thickness(logical: i32, dpi: u32) -> i32 {
    if logical <= 0 {
        return 0;
    }
    scale_logical_coord(logical, dpi).max(1)
}

/// Encodes sRGB `(r, g, b)` into a Win32 `COLORREF` (`0x00BBGGRR`) for DWM attributes.
pub(crate) const fn rgb_to_dwm_colorref(red: u8, green: u8, blue: u8) -> u32 {
    (red as u32) | ((green as u32) << 8) | ((blue as u32) << 16)
}

/// Maps HexTk's `X11ResizeEdge` to the native Win32 `HT*` hit-test code for `WM_NCLBUTTONDOWN`.
pub(crate) const fn resize_edge_to_ht(edge: X11ResizeEdge) -> Lresult {
    match edge {
        X11ResizeEdge::NorthWest => HTTOPLEFT,
        X11ResizeEdge::North => HTTOP,
        X11ResizeEdge::NorthEast => HTTOPRIGHT,
        X11ResizeEdge::East => HTRIGHT,
        X11ResizeEdge::SouthEast => HTBOTTOMRIGHT,
        X11ResizeEdge::South => HTBOTTOM,
        X11ResizeEdge::SouthWest => HTBOTTOMLEFT,
        X11ResizeEdge::West => HTLEFT,
    }
}

/// Computes the adjusted client rectangle returned from `WM_NCCALCSIZE` for a CSD toplevel.
///
/// - When restored or fullscreen, the full window rectangle becomes client area (0px OS frame).
/// - When maximized, Windows extends the outer frame past the monitor work-area edges by
///   `SM_CXFRAME + SM_CXPADDEDBORDER` horizontally and `SM_CYFRAME + SM_CXPADDEDBORDER`
///   vertically; insetting by those exact metrics prevents maximized CSD content from bleeding
///   onto adjacent monitors or behind the taskbar.
pub(crate) fn compute_csd_nccalcsize_rect(
    window_rect: Rect,
    maximized: bool,
    fullscreen: bool,
    frame_x: i32,
    frame_y: i32,
    padded_border: i32,
) -> Rect {
    if !maximized || fullscreen {
        return window_rect;
    }
    let inset_x = frame_x.max(0).saturating_add(padded_border.max(0));
    let inset_y = frame_y.max(0).saturating_add(padded_border.max(0));
    let left = window_rect.left.saturating_add(inset_x);
    let right = window_rect.right.saturating_sub(inset_x);
    let top = window_rect.top.saturating_add(inset_y);
    let bottom = window_rect.bottom.saturating_sub(inset_y);
    if right > left && bottom > top {
        Rect { left, top, right, bottom }
    } else {
        window_rect
    }
}

/// Resolves `WM_NCHITTEST` for a HexTk CSD window in client-local physical pixels.
///
/// Order of precedence:
/// 1. Outside client bounds or CSD disabled → `HTCLIENT`
/// 2. Resize edges & corners (when `resizable && !maximized && !fullscreen`), DPI-scaled from
///    `config.resize_border_logical_px` (checked before caption so top-edge resize works)
/// 3. Maximize button rect (`HTMAXBUTTON`) → triggers native Windows 11 Snap Layouts flyout
/// 4. Interactive titlebar controls (`config.interactive_rects`) → `HTCLIENT`
/// 5. Caption drag regions (`config.caption_rects`, or fallback top `caption_height_logical_px`) → `HTCAPTION`
/// 6. Interior client area → `HTCLIENT`
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_csd_hit_test(
    client_x: i32,
    client_y: i32,
    width: i32,
    height: i32,
    dpi: u32,
    maximized: bool,
    fullscreen: bool,
    config: &Win32ChromeConfig,
) -> Lresult {
    if !config.csd_enabled || width <= 0 || height <= 0 {
        return HTCLIENT;
    }
    if client_x < 0 || client_y < 0 || client_x >= width || client_y >= height {
        return HTCLIENT;
    }

    // 1. DPI-scaled resize edges & corners (suppressed when maximized, fullscreen, or fixed-size).
    if config.resizable && !maximized && !fullscreen {
        let border = scale_logical_thickness(config.resize_border_logical_px, dpi);
        if border > 0 && width > border * 2 && height > border * 2 {
            let left = client_x < border;
            let right = client_x >= width - border;
            let top = client_y < border;
            let bottom = client_y >= height - border;
            match (left, right, top, bottom) {
                (true, false, true, false) => return HTTOPLEFT,
                (false, true, true, false) => return HTTOPRIGHT,
                (true, false, false, true) => return HTBOTTOMLEFT,
                (false, true, false, true) => return HTBOTTOMRIGHT,
                (true, false, false, false) => return HTLEFT,
                (false, true, false, false) => return HTRIGHT,
                (false, false, true, false) => return HTTOP,
                (false, false, false, true) => return HTBOTTOM,
                _ => {}
            }
        }
    }

    // 2. Windows 11 Snap Layouts hover target on the CSD maximize/restore button.
    if !fullscreen
        && let Some(max_rect) = config.maximize_button_rect
        && max_rect.scaled(dpi).contains(client_x, client_y)
    {
        return HTMAXBUTTON;
    }

    // 3. Interactive titlebar controls (buttons, entries, tabs, menus) must stay HTCLIENT.
    for rect in &config.interactive_rects {
        if rect.scaled(dpi).contains(client_x, client_y) {
            return HTCLIENT;
        }
    }

    // 4. Explicit caption drag rectangles or fallback top HeaderBar strip.
    if !fullscreen {
        if !config.caption_rects.is_empty() {
            for rect in &config.caption_rects {
                if rect.scaled(dpi).contains(client_x, client_y) {
                    return HTCAPTION;
                }
            }
        } else {
            let cap_h = scale_logical_thickness(config.caption_height_logical_px, dpi);
            if cap_h > 0 && client_y < cap_h {
                return HTCAPTION;
            }
        }
    }

    HTCLIENT
}

/// Applies native DWM styling (immersive dark mode, Win11 corner rounding, CSD shadow frame,
/// optional border color) to `hwnd` on Windows. No-op on non-Windows targets.
pub(crate) fn apply_window_dwm_chrome(
    hwnd: usize,
    config: &Win32ChromeConfig,
    is_popup: bool,
    maximized: bool,
    fullscreen: bool,
) {
    #[cfg(target_os = "windows")]
    native_chrome::apply_dwm_chrome(hwnd, config, is_popup, maximized, fullscreen);
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, config, is_popup, maximized, fullscreen);
}

/// Updates the Windows taskbar progress indicator on `hwnd` via `ITaskbarList3`.
pub(crate) fn set_window_taskbar_progress(hwnd: usize, progress: Win32TaskbarProgress) -> bool {
    let normalized = progress.normalized();
    #[cfg(target_os = "windows")]
    {
        native_chrome::set_taskbar_progress(hwnd, normalized)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, normalized);
        false
    }
}

/// Flashes a window's taskbar button (`count == 0` stops flashing).
pub(crate) fn flash_window_taskbar(hwnd: usize, count: u32) -> bool {
    #[cfg(target_os = "windows")]
    {
        native_chrome::flash_window(hwnd, count)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, count);
        false
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod native_chrome {
    use super::*;
    use crate::win32::ffi::{
        Bool32, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, Dword, Hresult,
        Hwnd, Margins, Uint,
    };
    use libloading::Library;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // CLSID_TaskbarList: {56FDF344-FD6D-11D0-958A-006097C9A090}
    const CLSID_TASKBAR_LIST: Guid = Guid {
        data1: 0x56FD_F344,
        data2: 0xFD6D,
        data3: 0x11D0,
        data4: [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90],
    };
    // IID_ITaskbarList3: {EA1AFB91-9E28-4B86-90E9-9E9F8A5EEFAF}
    const IID_ITASKBAR_LIST3: Guid = Guid {
        data1: 0xEA1A_FB91,
        data2: 0x9E28,
        data3: 0x4B86,
        data4: [0x90, 0xE9, 0x9E, 0x9F, 0x8A, 0x5E, 0xEF, 0xAF],
    };

    const CLSCTX_INPROC_SERVER: Dword = 0x1;
    const COINIT_APARTMENTTHREADED: Dword = 0x2;

    #[repr(C)]
    struct FlashWInfo {
        cb_size: Uint,
        hwnd: Hwnd,
        dw_flags: Dword,
        u_count: Uint,
        dw_timeout: Dword,
    }

    #[repr(C)]
    struct ITaskbarList3Vtbl {
        // IUnknown
        query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        // ITaskbarList
        hr_init: unsafe extern "system" fn(*mut c_void) -> Hresult,
        add_tab: unsafe extern "system" fn(*mut c_void, Hwnd) -> Hresult,
        delete_tab: unsafe extern "system" fn(*mut c_void, Hwnd) -> Hresult,
        activate_tab: unsafe extern "system" fn(*mut c_void, Hwnd) -> Hresult,
        set_active_alt: unsafe extern "system" fn(*mut c_void, Hwnd) -> Hresult,
        // ITaskbarList2
        mark_fullscreen_window: unsafe extern "system" fn(*mut c_void, Hwnd, Bool32) -> Hresult,
        // ITaskbarList3
        set_progress_value: unsafe extern "system" fn(*mut c_void, Hwnd, u64, u64) -> Hresult,
        set_progress_state: unsafe extern "system" fn(*mut c_void, Hwnd, Dword) -> Hresult,
    }

    #[repr(C)]
    struct ComObject {
        vtbl: *const ITaskbarList3Vtbl,
    }

    pub(super) fn apply_dwm_chrome(
        hwnd_raw: usize,
        config: &Win32ChromeConfig,
        is_popup: bool,
        maximized: bool,
        fullscreen: bool,
    ) {
        if hwnd_raw == 0 {
            return;
        }
        let Ok(dwm) = (unsafe { Library::new("dwmapi.dll") }) else {
            return;
        };
        let hwnd = hwnd_raw as Hwnd;

        type DwmSetAttr = unsafe extern "system" fn(Hwnd, Dword, *const c_void, Dword) -> Hresult;
        type DwmExtendFrame = unsafe extern "system" fn(Hwnd, *const Margins) -> Hresult;

        if let Ok(set_attr) = unsafe { dwm.get::<DwmSetAttr>(b"DwmSetWindowAttribute\0") } {
            let dark_val: Bool32 = i32::from(config.dark_mode);
            let hr = unsafe {
                set_attr(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    (&dark_val as *const Bool32).cast(),
                    size_of::<Bool32>() as Dword,
                )
            };
            if hr < 0 {
                // Fallback for Windows 10 builds 18985..19041 (pre-20H1 attribute 19).
                let _ = unsafe {
                    set_attr(
                        hwnd,
                        DWMWA_USE_IMMERSIVE_DARK_MODE_PRE_20H1,
                        (&dark_val as *const Bool32).cast(),
                        size_of::<Bool32>() as Dword,
                    )
                };
            }

            let corner = Win32CornerPreference::for_window_state(
                is_popup,
                maximized,
                fullscreen,
                config.corners_enabled,
            )
            .to_dwm_u32();
            let _ = unsafe {
                set_attr(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&corner as *const Dword).cast(),
                    size_of::<Dword>() as Dword,
                )
            };

            if let Some(color) = config.border_color {
                let _ = unsafe {
                    set_attr(
                        hwnd,
                        DWMWA_BORDER_COLOR,
                        (&color as *const Dword).cast(),
                        size_of::<Dword>() as Dword,
                    )
                };
            }
        }

        // Extend 1px bottom margin on non-fullscreen CSD toplevels so Windows draws a crisp
        // native DWM drop shadow around the borderless client area without a white top seam.
        if let Ok(extend) = unsafe { dwm.get::<DwmExtendFrame>(b"DwmExtendFrameIntoClientArea\0") } {
            let margins = if config.csd_enabled && !fullscreen && !is_popup {
                Margins {
                    cx_left_width: 0,
                    cx_right_width: 0,
                    cy_top_height: 0,
                    cy_bottom_height: 1,
                }
            } else {
                Margins::default()
            };
            let _ = unsafe { extend(hwnd, &margins) };
        }
    }

    pub(super) fn set_taskbar_progress(hwnd_raw: usize, progress: Win32TaskbarProgress) -> bool {
        if hwnd_raw == 0 {
            return false;
        }
        let Ok(ole32) = (unsafe { Library::new("ole32.dll") }) else {
            return false;
        };
        type CoInitEx = unsafe extern "system" fn(*mut c_void, Dword) -> Hresult;
        type CoCreateInst =
            unsafe extern "system" fn(*const Guid, *mut c_void, Dword, *const Guid, *mut *mut c_void) -> Hresult;
        let Ok(co_create) = (unsafe { ole32.get::<CoCreateInst>(b"CoCreateInstance\0") }) else {
            return false;
        };
        if let Ok(co_init) = unsafe { ole32.get::<CoInitEx>(b"CoInitializeEx\0") } {
            let _ = unsafe { co_init(ptr::null_mut(), COINIT_APARTMENTTHREADED) };
        }
        let mut obj: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            co_create(
                &CLSID_TASKBAR_LIST,
                ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ITASKBAR_LIST3,
                &mut obj,
            )
        };
        if hr < 0 || obj.is_null() {
            return false;
        }
        let com = obj as *mut ComObject;
        let vtbl = unsafe { &*(*com).vtbl };
        let ok = unsafe {
            let hwnd = hwnd_raw as Hwnd;
            let init_hr = (vtbl.hr_init)(obj);
            if init_hr < 0 {
                false
            } else {
                let state_hr = (vtbl.set_progress_state)(obj, hwnd, progress.state.to_tbpf_flags());
                let val_hr = if matches!(
                    progress.state,
                    Win32TaskbarProgressState::Normal
                        | Win32TaskbarProgressState::Error
                        | Win32TaskbarProgressState::Paused
                ) {
                    (vtbl.set_progress_value)(obj, hwnd, progress.completed, progress.total)
                } else {
                    0
                };
                state_hr >= 0 && val_hr >= 0
            }
        };
        unsafe {
            let _ = (vtbl.release)(obj);
        }
        ok
    }

    pub(super) fn flash_window(hwnd_raw: usize, count: u32) -> bool {
        if hwnd_raw == 0 {
            return false;
        }
        let Ok(user32) = (unsafe { Library::new("user32.dll") }) else {
            return false;
        };
        type FlashWindowExFn = unsafe extern "system" fn(*const FlashWInfo) -> Bool32;
        let Ok(flash) = (unsafe { user32.get::<FlashWindowExFn>(b"FlashWindowEx\0") }) else {
            return false;
        };
        let info = FlashWInfo {
            cb_size: size_of::<FlashWInfo>() as Uint,
            hwnd: hwnd_raw as Hwnd,
            dw_flags: if count == 0 { FLASHW_STOP } else { FLASHW_ALL | FLASHW_TIMERNOFG },
            u_count: count,
            dw_timeout: 0,
        };
        let _ = unsafe { flash(&info) };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csd_hit_test_scales_resize_edges_and_supports_win11_snap_layouts_across_dpis() {
        let mut cfg = Win32ChromeConfig::csd_default(true);
        cfg.caption_height_logical_px = 40;
        cfg.maximize_button_rect = Some(Win32ChromeRect::new(720, 4, 36, 32));
        cfg.interactive_rects.push(Win32ChromeRect::new(12, 6, 80, 28));

        // 100% DPI (96): border = 5px, window = 800x600
        assert_eq!(resolve_csd_hit_test(2, 2, 800, 600, 96, false, false, &cfg), HTTOPLEFT);
        assert_eq!(resolve_csd_hit_test(797, 2, 800, 600, 96, false, false, &cfg), HTTOPRIGHT);
        assert_eq!(resolve_csd_hit_test(2, 597, 800, 600, 96, false, false, &cfg), HTBOTTOMLEFT);
        assert_eq!(resolve_csd_hit_test(797, 597, 800, 600, 96, false, false, &cfg), HTBOTTOMRIGHT);
        assert_eq!(resolve_csd_hit_test(400, 2, 800, 600, 96, false, false, &cfg), HTTOP);
        assert_eq!(resolve_csd_hit_test(400, 597, 800, 600, 96, false, false, &cfg), HTBOTTOM);
        assert_eq!(resolve_csd_hit_test(2, 300, 800, 600, 96, false, false, &cfg), HTLEFT);
        assert_eq!(resolve_csd_hit_test(797, 300, 800, 600, 96, false, false, &cfg), HTRIGHT);

        // Win11 Snap Layouts maximize button
        assert_eq!(resolve_csd_hit_test(735, 20, 800, 600, 96, false, false, &cfg), HTMAXBUTTON);
        // Interactive titlebar control stays HTCLIENT
        assert_eq!(resolve_csd_hit_test(40, 20, 800, 600, 96, false, false, &cfg), HTCLIENT);
        // Empty titlebar background drags the window
        assert_eq!(resolve_csd_hit_test(300, 20, 800, 600, 96, false, false, &cfg), HTCAPTION);
        // Content body is HTCLIENT
        assert_eq!(resolve_csd_hit_test(300, 200, 800, 600, 96, false, false, &cfg), HTCLIENT);

        // 150% DPI (144): border = 8px, window = 1200x900, maximize rect scaled to x=1080..1134, y=6..54
        assert_eq!(scale_logical_thickness(5, 144), 8);
        assert_eq!(resolve_csd_hit_test(7, 300, 1200, 900, 144, false, false, &cfg), HTLEFT);
        assert_eq!(resolve_csd_hit_test(1100, 24, 1200, 900, 144, false, false, &cfg), HTMAXBUTTON);
        assert_eq!(resolve_csd_hit_test(60, 24, 1200, 900, 144, false, false, &cfg), HTCLIENT);
        assert_eq!(resolve_csd_hit_test(500, 30, 1200, 900, 144, false, false, &cfg), HTCAPTION);

        // 200% DPI (192): border = 10px, window = 1600x1200
        assert_eq!(scale_logical_thickness(5, 192), 10);
        assert_eq!(resolve_csd_hit_test(9, 9, 1600, 1200, 192, false, false, &cfg), HTTOPLEFT);
        assert_eq!(resolve_csd_hit_test(1470, 30, 1600, 1200, 192, false, false, &cfg), HTMAXBUTTON);
    }

    #[test]
    fn csd_hit_test_suppresses_resize_when_maximized_or_fullscreen() {
        let mut cfg = Win32ChromeConfig::csd_default(false);
        cfg.maximize_button_rect = Some(Win32ChromeRect::new(720, 4, 36, 32));

        // Maximized: top-left pixel is NOT HTTOPLEFT; it is HTCAPTION (drag-to-restore)
        assert_eq!(resolve_csd_hit_test(1, 1, 800, 600, 96, true, false, &cfg), HTCAPTION);
        assert_eq!(resolve_csd_hit_test(730, 15, 800, 600, 96, true, false, &cfg), HTMAXBUTTON);

        // Fullscreen: everything is HTCLIENT (no accidental drag or snap flyout)
        assert_eq!(resolve_csd_hit_test(1, 1, 800, 600, 96, false, true, &cfg), HTCLIENT);
        assert_eq!(resolve_csd_hit_test(730, 15, 800, 600, 96, false, true, &cfg), HTCLIENT);
        assert_eq!(resolve_csd_hit_test(300, 15, 800, 600, 96, false, true, &cfg), HTCLIENT);
    }

    #[test]
    fn csd_nccalcsize_insets_maximized_bounds_without_bleeding_across_monitors() {
        let raw = Rect { left: -8, top: -8, right: 1928, bottom: 1048 };
        // Restored: full rect preserved (0px non-client border)
        assert_eq!(compute_csd_nccalcsize_rect(raw, false, false, 4, 4, 4), raw);
        // Maximized: inset by frame(4) + padded(4) = 8px on all sides -> exact work area
        assert_eq!(
            compute_csd_nccalcsize_rect(raw, true, false, 4, 4, 4),
            Rect { left: 0, top: 0, right: 1920, bottom: 1040 }
        );
        // Fullscreen: never inset even if maximized flag is set
        assert_eq!(compute_csd_nccalcsize_rect(raw, true, true, 4, 4, 4), raw);
    }

    #[test]
    fn dwm_corner_preference_and_resize_edges_map_accurately() {
        assert_eq!(Win32CornerPreference::for_window_state(false, false, false, true), Win32CornerPreference::Round);
        assert_eq!(Win32CornerPreference::for_window_state(true, false, false, true), Win32CornerPreference::RoundSmall);
        assert_eq!(Win32CornerPreference::for_window_state(false, true, false, true), Win32CornerPreference::DoNotRound);
        assert_eq!(Win32CornerPreference::for_window_state(false, false, true, true), Win32CornerPreference::DoNotRound);
        assert_eq!(Win32CornerPreference::for_window_state(false, false, false, false), Win32CornerPreference::DoNotRound);

        assert_eq!(resize_edge_to_ht(X11ResizeEdge::NorthWest), HTTOPLEFT);
        assert_eq!(resize_edge_to_ht(X11ResizeEdge::North), HTTOP);
        assert_eq!(resize_edge_to_ht(X11ResizeEdge::NorthEast), HTTOPRIGHT);
        assert_eq!(resize_edge_to_ht(X11ResizeEdge::East), HTRIGHT);
        assert_eq!(resize_edge_to_ht(X11ResizeEdge::SouthEast), HTBOTTOMRIGHT);
        assert_eq!(resize_edge_to_ht(X11ResizeEdge::South), HTBOTTOM);
        assert_eq!(resize_edge_to_ht(X11ResizeEdge::SouthWest), HTBOTTOMLEFT);
        assert_eq!(resize_edge_to_ht(X11ResizeEdge::West), HTLEFT);

        assert_eq!(rgb_to_dwm_colorref(0x12, 0x34, 0x56), 0x0056_3412);
    }

    #[test]
    fn taskbar_progress_normalizes_bounds_and_flags() {
        let clamped = Win32TaskbarProgress {
            state: Win32TaskbarProgressState::Normal,
            completed: 150,
            total: 100,
        }
        .normalized();
        assert_eq!((clamped.completed, clamped.total, clamped.state.to_tbpf_flags()), (100, 100, TBPF_NORMAL));

        let zero_total = Win32TaskbarProgress {
            state: Win32TaskbarProgressState::Error,
            completed: 42,
            total: 0,
        }
        .normalized();
        assert_eq!((zero_total.completed, zero_total.total, zero_total.state.to_tbpf_flags()), (42, 100, TBPF_ERROR));

        let indet = Win32TaskbarProgress {
            state: Win32TaskbarProgressState::Indeterminate,
            completed: 50,
            total: 100,
        }
        .normalized();
        assert_eq!((indet.completed, indet.total, indet.state.to_tbpf_flags()), (0, 0, TBPF_INDETERMINATE));
    }
}

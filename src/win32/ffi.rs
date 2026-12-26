//! Isolated Win32 FFI types, constants, UTF-16 codecs, and dynamic DLL entry points.
//!
//! All `unsafe` Win32 ABI calls live inside this module; the rest of `crate::win32`
//! stays `#![deny(unsafe_code)]`.

#![allow(unsafe_code)]
#![allow(dead_code)]

#[cfg(target_os = "windows")]
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
#[cfg(target_os = "windows")]
use libloading::Library;
use std::ffi::c_void;
use std::mem::size_of;

pub(crate) type Hwnd = *mut c_void;
pub(crate) type Hinstance = *mut c_void;
pub(crate) type Hmodule = *mut c_void;
pub(crate) type Hdc = *mut c_void;
pub(crate) type Hbitmap = *mut c_void;
pub(crate) type Hbrush = *mut c_void;
pub(crate) type Hcursor = *mut c_void;
pub(crate) type Hicon = *mut c_void;
pub(crate) type Hmenu = *mut c_void;
pub(crate) type Hmonitor = *mut c_void;
pub(crate) type Himc = *mut c_void;
pub(crate) type Hglobal = *mut c_void;
pub(crate) type Hrgn = *mut c_void;
pub(crate) type Handle = *mut c_void;
pub(crate) type Atom = u16;
pub(crate) type Bool32 = i32;
pub(crate) type Dword = u32;
pub(crate) type Word = u16;
pub(crate) type Long = i32;
pub(crate) type Uint = u32;
pub(crate) type Lresult = isize;
pub(crate) type Wparam = usize;
pub(crate) type Lparam = isize;
pub(crate) type Hresult = i32;
pub(crate) type ColorRef = u32;
pub(crate) type WndProc =
    unsafe extern "system" fn(Hwnd, Uint, Wparam, Lparam) -> Lresult;
pub(crate) type MonitorEnumProc =
    unsafe extern "system" fn(Hmonitor, Hdc, *mut Rect, Lparam) -> Bool32;

// Window class styles
pub(crate) const CS_VREDRAW: Uint = 0x0001;
pub(crate) const CS_HREDRAW: Uint = 0x0002;
pub(crate) const CS_DBLCLKS: Uint = 0x0008;
pub(crate) const CS_OWNDC: Uint = 0x0020;

// Window styles
pub(crate) const WS_OVERLAPPED: Dword = 0x0000_0000;
pub(crate) const WS_POPUP: Dword = 0x8000_0000;
pub(crate) const WS_CHILD: Dword = 0x4000_0000;
pub(crate) const WS_MINIMIZE: Dword = 0x2000_0000;
pub(crate) const WS_VISIBLE: Dword = 0x1000_0000;
pub(crate) const WS_DISABLED: Dword = 0x0800_0000;
pub(crate) const WS_CLIPSIBLINGS: Dword = 0x0400_0000;
pub(crate) const WS_CLIPCHILDREN: Dword = 0x0200_0000;
pub(crate) const WS_MAXIMIZE: Dword = 0x0100_0000;
pub(crate) const WS_CAPTION: Dword = 0x00C0_0000;
pub(crate) const WS_BORDER: Dword = 0x0080_0000;
pub(crate) const WS_SYSMENU: Dword = 0x0008_0000;
pub(crate) const WS_THICKFRAME: Dword = 0x0004_0000;
pub(crate) const WS_MINIMIZEBOX: Dword = 0x0002_0000;
pub(crate) const WS_MAXIMIZEBOX: Dword = 0x0001_0000;
pub(crate) const WS_OVERLAPPEDWINDOW: Dword = WS_OVERLAPPED
    | WS_CAPTION
    | WS_SYSMENU
    | WS_THICKFRAME
    | WS_MINIMIZEBOX
    | WS_MAXIMIZEBOX;

// Extended window styles
pub(crate) const WS_EX_TOPMOST: Dword = 0x0000_0008;
pub(crate) const WS_EX_ACCEPTFILES: Dword = 0x0000_0010;
pub(crate) const WS_EX_TRANSPARENT: Dword = 0x0000_0020;
pub(crate) const WS_EX_TOOLWINDOW: Dword = 0x0000_0080;
pub(crate) const WS_EX_APPWINDOW: Dword = 0x0004_0000;
pub(crate) const WS_EX_LAYERED: Dword = 0x0008_0000;
pub(crate) const WS_EX_NOREDIRECTIONBITMAP: Dword = 0x0020_0000;
pub(crate) const WS_EX_NOACTIVATE: Dword = 0x0800_0000;

// Window messages
pub(crate) const WM_CREATE: Uint = 0x0001;
pub(crate) const WM_DESTROY: Uint = 0x0002;
pub(crate) const WM_MOVE: Uint = 0x0003;
pub(crate) const WM_SIZE: Uint = 0x0005;
pub(crate) const WM_ACTIVATE: Uint = 0x0006;
pub(crate) const WM_SETFOCUS: Uint = 0x0007;
pub(crate) const WM_KILLFOCUS: Uint = 0x0008;
pub(crate) const WM_PAINT: Uint = 0x000F;
pub(crate) const WM_CLOSE: Uint = 0x0010;
pub(crate) const WM_QUIT: Uint = 0x0012;
pub(crate) const WM_ERASEBKGND: Uint = 0x0014;
pub(crate) const WM_SHOWWINDOW: Uint = 0x0018;
pub(crate) const WM_SETTINGCHANGE: Uint = 0x001A;
pub(crate) const WM_SETCURSOR: Uint = 0x0020;
pub(crate) const WM_MOUSEACTIVATE: Uint = 0x0021;
pub(crate) const WM_GETMINMAXINFO: Uint = 0x0024;
pub(crate) const WM_WINDOWPOSCHANGED: Uint = 0x0047;
pub(crate) const WM_NCCALCSIZE: Uint = 0x0083;
pub(crate) const WM_NCHITTEST: Uint = 0x0084;
pub(crate) const WM_NCDESTROY: Uint = 0x0082;
pub(crate) const WM_NCLBUTTONDOWN: Uint = 0x00A1;
pub(crate) const WM_NCRBUTTONUP: Uint = 0x00A5;
pub(crate) const WM_KEYDOWN: Uint = 0x0100;
pub(crate) const WM_KEYUP: Uint = 0x0101;
pub(crate) const WM_CHAR: Uint = 0x0102;
pub(crate) const WM_SYSKEYDOWN: Uint = 0x0104;
pub(crate) const WM_SYSKEYUP: Uint = 0x0105;
pub(crate) const WM_IME_STARTCOMPOSITION: Uint = 0x010D;
pub(crate) const WM_IME_ENDCOMPOSITION: Uint = 0x010E;
pub(crate) const WM_IME_COMPOSITION: Uint = 0x010F;
pub(crate) const WM_SYSCOMMAND: Uint = 0x0112;
pub(crate) const WM_TIMER: Uint = 0x0113;
pub(crate) const WM_MOUSEMOVE: Uint = 0x0200;
pub(crate) const WM_LBUTTONDOWN: Uint = 0x0201;
pub(crate) const WM_LBUTTONUP: Uint = 0x0202;
pub(crate) const WM_RBUTTONDOWN: Uint = 0x0204;
pub(crate) const WM_RBUTTONUP: Uint = 0x0205;
pub(crate) const WM_MBUTTONDOWN: Uint = 0x0207;
pub(crate) const WM_MBUTTONUP: Uint = 0x0208;
pub(crate) const WM_MOUSEWHEEL: Uint = 0x020A;
pub(crate) const WM_XBUTTONDOWN: Uint = 0x020B;
pub(crate) const WM_XBUTTONUP: Uint = 0x020C;
pub(crate) const WM_INPUTLANGCHANGE: Uint = 0x0051;
pub(crate) const WM_DISPLAYCHANGE: Uint = 0x007E;
pub(crate) const WM_MOUSEHWHEEL: Uint = 0x020E;
pub(crate) const WM_ENTERSIZEMOVE: Uint = 0x0231;
pub(crate) const WM_EXITSIZEMOVE: Uint = 0x0232;
pub(crate) const WM_MOUSELEAVE: Uint = 0x02A3;
pub(crate) const WM_DPICHANGED: Uint = 0x02E0;
pub(crate) const WM_RENDERFORMAT: Uint = 0x0305;
pub(crate) const WM_RENDERALLFORMATS: Uint = 0x0306;
pub(crate) const WM_DESTROYCLIPBOARD: Uint = 0x0307;
pub(crate) const WM_CLIPBOARDUPDATE: Uint = 0x031D;
pub(crate) const WM_DWMCOLORIZATIONCOLORCHANGED: Uint = 0x0320;
pub(crate) const WM_APP: Uint = 0x8000;
pub(crate) const WM_HEXTK_WAKE: Uint = WM_APP + 1;
pub(crate) const MODAL_RESIZE_TIMER_ID: usize = 0x4858_544B;
pub(crate) const MODAL_RESIZE_TIMER_MS: Uint = 16;
pub(crate) const MONITORINFOF_PRIMARY: Dword = 0x0000_0001;
pub(crate) const ENUM_CURRENT_SETTINGS: Dword = 0xFFFF_FFFF;
pub(crate) const MAPVK_VSC_TO_VK_EX: Uint = 3;
pub(crate) const TOUNICODE_NO_STATE_CHANGE: Uint = 0x04;
pub(crate) const XBUTTON1: Word = 0x0001;
pub(crate) const XBUTTON2: Word = 0x0002;

// Size states
pub(crate) const SIZE_RESTORED: Wparam = 0;
pub(crate) const SIZE_MINIMIZED: Wparam = 1;
pub(crate) const SIZE_MAXIMIZED: Wparam = 2;

// Registry constants (for font enumeration and system theme reads)
pub(crate) const HKEY_CURRENT_USER: usize = 0x8000_0001;
pub(crate) const HKEY_LOCAL_MACHINE: usize = 0x8000_0002;
pub(crate) const KEY_READ: Dword = 0x0002_0019;
pub(crate) const REG_SZ: Dword = 1;
pub(crate) const REG_EXPAND_SZ: Dword = 2;
pub(crate) const ERROR_SUCCESS: Long = 0;
pub(crate) const ERROR_NO_MORE_ITEMS: Long = 259;

// Cross-platform event emitted by the Win32 `wnd_proc` into safe `Win32Connection` state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Win32Event {
    CloseRequested { win_id: u32, time_ms: u32 },
    Moved { win_id: u32, x: i16, y: i16 },
    Resized { win_id: u32, width: u16, height: u16, maximized: bool, minimized: bool },
    Expose { win_id: u32, x: i16, y: i16, width: u16, height: u16 },
    Focus { win_id: u32, focused: bool },
    DpiChanged { win_id: u32, dpi: u32, x: i16, y: i16, width: u16, height: u16 },
    DisplayChanged,
    EnterSizeMove { win_id: u32 },
    ExitSizeMove { win_id: u32 },
    ModalTick { win_id: u32 },
    PointerMove { win_id: u32, x: i16, y: i16, root_x: i16, root_y: i16, state: u16, time_ms: u32 },
    PointerLeave { win_id: u32, time_ms: u32 },
    PointerButton {
        win_id: u32,
        button: u8,
        pressed: bool,
        x: i16,
        y: i16,
        root_x: i16,
        root_y: i16,
        state: u16,
        time_ms: u32,
    },
    Wheel {
        win_id: u32,
        horizontal: bool,
        delta: i16,
        x: i16,
        y: i16,
        root_x: i16,
        root_y: i16,
        state: u16,
        time_ms: u32,
    },
    Key {
        win_id: u32,
        pressed: bool,
        vk: u16,
        scancode: u8,
        extended: bool,
        state: u16,
        time_ms: u32,
    },
    InputLangChanged,
    ImeStartComposition { win_id: u32 },
    ImeComposition { win_id: u32, hwnd: usize, lparam: isize },
    ImeEndComposition { win_id: u32 },
    CharInput { win_id: u32, utf16_unit: u16 },
    SettingChanged,
    DwmColorizationChanged { argb: u32 },
    Destroyed { win_id: u32 },
}

/// Optional size bounds enforced in `WM_GETMINMAXINFO`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Win32SizeConstraints {
    pub min_size: Option<(i32, i32)>,
    pub max_size: Option<(i32, i32)>,
}

// ShowWindow, SetWindowPos, PeekMessage, MsgWaitForMultipleObjects
pub(crate) const SW_HIDE: i32 = 0;
pub(crate) const SW_SHOWNORMAL: i32 = 1;
pub(crate) const SW_SHOWMINIMIZED: i32 = 2;
pub(crate) const SW_SHOWMAXIMIZED: i32 = 3;
pub(crate) const SW_SHOWNOACTIVATE: i32 = 4;
pub(crate) const SW_SHOW: i32 = 5;
pub(crate) const SW_RESTORE: i32 = 9;

pub(crate) const SWP_NOSIZE: Uint = 0x0001;
pub(crate) const SWP_NOMOVE: Uint = 0x0002;
pub(crate) const SWP_NOZORDER: Uint = 0x0004;
pub(crate) const SWP_NOACTIVATE: Uint = 0x0010;
pub(crate) const SWP_FRAMECHANGED: Uint = 0x0020;
pub(crate) const SWP_SHOWWINDOW: Uint = 0x0040;
pub(crate) const SWP_HIDEWINDOW: Uint = 0x0080;

pub(crate) const PM_REMOVE: Uint = 0x0001;
pub(crate) const QS_ALLINPUT: Dword = 0x04FF;
pub(crate) const MWMO_INPUTAVAILABLE: Dword = 0x0004;
pub(crate) const INFINITE: Dword = 0xFFFF_FFFF;
pub(crate) const CW_USEDEFAULT: i32 = i32::MIN;

// SystemMetrics & DPI
pub(crate) const SM_CXSCREEN: i32 = 0;
pub(crate) const SM_CYSCREEN: i32 = 1;
pub(crate) const SM_CXFRAME: i32 = 32;
pub(crate) const SM_CYFRAME: i32 = 33;
pub(crate) const SM_CXVIRTUALSCREEN: i32 = 78;
pub(crate) const SM_CYVIRTUALSCREEN: i32 = 79;
pub(crate) const SM_CXPADDEDBORDER: i32 = 92;
pub(crate) const USER_DEFAULT_SCREEN_DPI: u32 = 96;
pub(crate) const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
pub(crate) const PROCESS_PER_MONITOR_DPI_AWARE: i32 = 2;
pub(crate) const MDT_EFFECTIVE_DPI: i32 = 0;

// Window style slots, system menu & WM_SYSCOMMAND codes
pub(crate) const GWL_STYLE: i32 = -16;
pub(crate) const GWL_EXSTYLE: i32 = -20;
pub(crate) const TPM_RIGHTBUTTON: Uint = 0x0002;
pub(crate) const TPM_RETURNCMD: Uint = 0x0100;
pub(crate) const MF_BYCOMMAND: Uint = 0x0000;
pub(crate) const MF_ENABLED: Uint = 0x0000;
pub(crate) const MF_GRAYED: Uint = 0x0001;
pub(crate) const SC_SIZE: Wparam = 0xF000;
pub(crate) const SC_MOVE: Wparam = 0xF010;
pub(crate) const SC_MINIMIZE: Wparam = 0xF020;
pub(crate) const SC_MAXIMIZE: Wparam = 0xF030;
pub(crate) const SC_CLOSE: Wparam = 0xF060;
pub(crate) const SC_RESTORE: Wparam = 0xF120;

// GDI & Layered Window
pub(crate) const BI_RGB: Dword = 0;
pub(crate) const DIB_RGB_COLORS: Uint = 0;
pub(crate) const SRCCOPY: Dword = 0x00CC_0020;
pub(crate) const AC_SRC_OVER: u8 = 0x00;
pub(crate) const AC_SRC_ALPHA: u8 = 0x01;
pub(crate) const ULW_ALPHA: Dword = 0x0000_0002;

// DWM attributes
pub(crate) const DWMWA_USE_IMMERSIVE_DARK_MODE: Dword = 20;
pub(crate) const DWMWA_WINDOW_CORNER_PREFERENCE: Dword = 33;
pub(crate) const DWMWCP_DEFAULT: Dword = 0;
pub(crate) const DWMWCP_DONOTROUND: Dword = 1;
pub(crate) const DWMWCP_ROUND: Dword = 2;
pub(crate) const DWMWCP_ROUNDSMALL: Dword = 3;

// Hit-test results
pub(crate) const HTCLIENT: Lresult = 1;
pub(crate) const HTCAPTION: Lresult = 2;
pub(crate) const HTMAXBUTTON: Lresult = 9;
pub(crate) const HTLEFT: Lresult = 10;
pub(crate) const HTRIGHT: Lresult = 11;
pub(crate) const HTTOP: Lresult = 12;
pub(crate) const HTTOPLEFT: Lresult = 13;
pub(crate) const HTTOPRIGHT: Lresult = 14;
pub(crate) const HTBOTTOM: Lresult = 15;
pub(crate) const HTBOTTOMLEFT: Lresult = 16;
pub(crate) const HTBOTTOMRIGHT: Lresult = 17;

// Standard cursors (MAKEINTRESOURCEW values)
pub(crate) const IDC_ARROW: usize = 32512;
pub(crate) const IDC_IBEAM: usize = 32513;
pub(crate) const IDC_WAIT: usize = 32514;
pub(crate) const IDC_CROSS: usize = 32515;
pub(crate) const IDC_SIZENWSE: usize = 32642;
pub(crate) const IDC_SIZENESW: usize = 32643;
pub(crate) const IDC_SIZEWE: usize = 32644;
pub(crate) const IDC_SIZENS: usize = 32645;
pub(crate) const IDC_SIZEALL: usize = 32646;
pub(crate) const IDC_NO: usize = 32648;
pub(crate) const IDC_HAND: usize = 32649;

// Standard clipboard formats
pub(crate) const CF_DIB: Uint = 8;
pub(crate) const CF_UNICODETEXT: Uint = 13;
pub(crate) const CF_HDROP: Uint = 15;

// TrackMouseEvent
pub(crate) const TME_LEAVE: Dword = 0x0000_0002;
pub(crate) const GWLP_USERDATA: i32 = -21;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Point {
    pub x: Long,
    pub y: Long,
}
const _: () = assert!(size_of::<Point>() == 8);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Size {
    pub cx: Long,
    pub cy: Long,
}
const _: () = assert!(size_of::<Size>() == 8);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Rect {
    pub left: Long,
    pub top: Long,
    pub right: Long,
    pub bottom: Long,
}
const _: () = assert!(size_of::<Rect>() == 16);

impl Rect {
    pub(crate) const fn width(self) -> i32 { self.right.saturating_sub(self.left) }
    pub(crate) const fn height(self) -> i32 { self.bottom.saturating_sub(self.top) }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Msg {
    pub hwnd: Hwnd,
    pub message: Uint,
    pub wparam: Wparam,
    pub lparam: Lparam,
    pub time: Dword,
    pub pt: Point,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Msg>() == 48);

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct WndClassExW {
    pub cb_size: Uint,
    pub style: Uint,
    pub lpfn_wnd_proc: Option<WndProc>,
    pub cb_cls_extra: i32,
    pub cb_wnd_extra: i32,
    pub h_instance: Hinstance,
    pub h_icon: Hicon,
    pub h_cursor: Hcursor,
    pub hbr_background: Hbrush,
    pub lpsz_menu_name: *const u16,
    pub lpsz_class_name: *const u16,
    pub h_icon_sm: Hicon,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<WndClassExW>() == 80);

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct PaintStruct {
    pub hdc: Hdc,
    pub f_erase: Bool32,
    pub rc_paint: Rect,
    pub f_restore: Bool32,
    pub f_inc_update: Bool32,
    pub rgb_reserved: [u8; 32],
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<PaintStruct>() == 72);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct MinMaxInfo {
    pub pt_reserved: Point,
    pub pt_max_size: Point,
    pub pt_max_position: Point,
    pub pt_min_track_size: Point,
    pub pt_max_track_size: Point,
}
const _: () = assert!(size_of::<MinMaxInfo>() == 40);

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct WindowPos {
    pub hwnd: Hwnd,
    pub hwnd_insert_after: Hwnd,
    pub x: i32,
    pub y: i32,
    pub cx: i32,
    pub cy: i32,
    pub flags: Uint,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<WindowPos>() == 40);

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct NcCalcSizeParams {
    pub rgrc: [Rect; 3],
    pub lppos: *mut WindowPos,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<NcCalcSizeParams>() == 56);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct MonitorInfo {
    pub cb_size: Dword,
    pub rc_monitor: Rect,
    pub rc_work: Rect,
    pub dw_flags: Dword,
}
const _: () = assert!(size_of::<MonitorInfo>() == 40);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct BitmapInfoHeader {
    pub bi_size: Dword,
    pub bi_width: Long,
    pub bi_height: Long,
    pub bi_planes: Word,
    pub bi_bit_count: Word,
    pub bi_compression: Dword,
    pub bi_size_image: Dword,
    pub bi_x_pels_per_meter: Long,
    pub bi_y_pels_per_meter: Long,
    pub bi_clr_used: Dword,
    pub bi_clr_important: Dword,
}
const _: () = assert!(size_of::<BitmapInfoHeader>() == 40);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct RgbQuad {
    pub rgb_blue: u8,
    pub rgb_green: u8,
    pub rgb_red: u8,
    pub rgb_reserved: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct BitmapInfo {
    pub bmi_header: BitmapInfoHeader,
    pub bmi_colors: [RgbQuad; 1],
}
const _: () = assert!(size_of::<BitmapInfo>() == 44);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct BlendFunction {
    pub blend_op: u8,
    pub blend_flags: u8,
    pub source_constant_alpha: u8,
    pub alpha_format: u8,
}
const _: () = assert!(size_of::<BlendFunction>() == 4);

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct TrackMouseEvent {
    pub cb_size: Dword,
    pub dw_flags: Dword,
    pub hwnd_track: Hwnd,
    pub dw_hover_time: Dword,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<TrackMouseEvent>() == 24);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Margins {
    pub cx_left_width: i32,
    pub cx_right_width: i32,
    pub cy_top_height: i32,
    pub cy_bottom_height: i32,
}
const _: () = assert!(size_of::<Margins>() == 16);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct CompositionForm {
    pub dw_style: Dword,
    pub pt_current_pos: Point,
    pub rc_area: Rect,
}
const _: () = assert!(size_of::<CompositionForm>() == 28);

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct MonitorInfoExW {
    pub info: MonitorInfo,
    pub sz_device: [u16; 32],
}
const _: () = assert!(size_of::<MonitorInfoExW>() == 104);

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct DevModeW {
    pub dm_device_name: [u16; 32],
    pub dm_spec_version: Word,
    pub dm_driver_version: Word,
    pub dm_size: Word,
    pub dm_driver_extra: Word,
    pub dm_fields: Dword,
    pub dm_position: Point,
    pub dm_display_orientation: Dword,
    pub dm_display_fixed_output: Dword,
    pub dm_color: i16,
    pub dm_duplex: i16,
    pub dm_y_resolution: i16,
    pub dm_tt_option: i16,
    pub dm_collate: i16,
    pub dm_form_name: [u16; 32],
    pub dm_log_pixels: Word,
    pub dm_bits_per_pel: Dword,
    pub dm_pels_width: Dword,
    pub dm_pels_height: Dword,
    pub dm_display_flags: Dword,
    pub dm_display_frequency: Dword,
    pub dm_icm_method: Dword,
    pub dm_icm_intent: Dword,
    pub dm_media_type: Dword,
    pub dm_dither_type: Dword,
    pub dm_reserved1: Dword,
    pub dm_reserved2: Dword,
    pub dm_panning_width: Dword,
    pub dm_panning_height: Dword,
}
const _: () = assert!(size_of::<DevModeW>() == 220);

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct IconInfo {
    pub f_icon: Bool32,
    pub x_hotspot: Dword,
    pub y_hotspot: Dword,
    pub hbm_mask: Hbitmap,
    pub hbm_color: Hbitmap,
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<IconInfo>() == 32);

/// Encodes UTF-8 text as a NUL-terminated UTF-16 buffer for Win32 `*W` APIs, stripping
/// interior NULs so callers never truncate strings unexpectedly.
pub(crate) fn encode_wide(text: &str) -> Vec<u16> {
    let mut out: Vec<u16> = text.encode_utf16().filter(|&u| u != 0).collect();
    out.push(0);
    out
}

/// Decodes a NUL-terminated (or slice-bounded) UTF-16 buffer returned by Win32 `*W` APIs.
pub(crate) fn decode_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(target_os = "windows")]
mod dynamic {
    use super::*;
    use std::cell::RefCell;
    use std::collections::{BTreeMap, VecDeque};
    use std::ptr;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::task::Waker;

    type Hkey = *mut c_void;

    unsafe fn sym<T: Copy>(lib: &Library, name: &'static [u8]) -> Result<T, ToolkitError> {
        unsafe { lib.get::<T>(name) }.map(|s| *s).map_err(|e| {
            ToolkitError::message(
                ErrorDomain::Native,
                ErrorKind::NotFound,
                format!("win32 ffi: missing symbol {:?}: {e}", String::from_utf8_lossy(name)),
            )
        })
    }

    unsafe fn opt_sym<T: Copy>(lib: &Library, name: &'static [u8]) -> Option<T> {
        unsafe { lib.get::<T>(name) }.ok().map(|s| *s)
    }

    pub(crate) struct Kernel32Fns {
        pub get_module_handle_w: unsafe extern "system" fn(*const u16) -> Hmodule,
        pub get_current_thread_id: unsafe extern "system" fn() -> Dword,
        pub get_last_error: unsafe extern "system" fn() -> Dword,
        pub create_event_w: unsafe extern "system" fn(*const c_void, Bool32, Bool32, *const u16) -> Handle,
        pub set_event: unsafe extern "system" fn(Handle) -> Bool32,
        pub reset_event: unsafe extern "system" fn(Handle) -> Bool32,
        pub close_handle: unsafe extern "system" fn(Handle) -> Bool32,
        pub get_user_default_locale_name: Option<unsafe extern "system" fn(*mut u16, i32) -> i32>,
    }

    pub(crate) struct User32Fns {
        pub register_class_ex_w: unsafe extern "system" fn(*const WndClassExW) -> Atom,
        pub unregister_class_w: unsafe extern "system" fn(*const u16, Hinstance) -> Bool32,
        pub create_window_ex_w: unsafe extern "system" fn(
            Dword, *const u16, *const u16, Dword,
            i32, i32, i32, i32,
            Hwnd, Hmenu, Hinstance, *mut c_void,
        ) -> Hwnd,
        pub destroy_window: unsafe extern "system" fn(Hwnd) -> Bool32,
        pub show_window: unsafe extern "system" fn(Hwnd, i32) -> Bool32,
        pub set_window_pos: unsafe extern "system" fn(Hwnd, Hwnd, i32, i32, i32, i32, Uint) -> Bool32,
        pub set_window_text_w: unsafe extern "system" fn(Hwnd, *const u16) -> Bool32,
        pub adjust_window_rect_ex: unsafe extern "system" fn(*mut Rect, Dword, Bool32, Dword) -> Bool32,
        pub get_client_rect: unsafe extern "system" fn(Hwnd, *mut Rect) -> Bool32,
        pub get_window_rect: unsafe extern "system" fn(Hwnd, *mut Rect) -> Bool32,
        pub client_to_screen: unsafe extern "system" fn(Hwnd, *mut Point) -> Bool32,
        pub screen_to_client: unsafe extern "system" fn(Hwnd, *mut Point) -> Bool32,
        pub invalidate_rect: unsafe extern "system" fn(Hwnd, *const Rect, Bool32) -> Bool32,
        pub begin_paint: unsafe extern "system" fn(Hwnd, *mut PaintStruct) -> Hdc,
        pub end_paint: unsafe extern "system" fn(Hwnd, *const PaintStruct) -> Bool32,
        pub get_dc: unsafe extern "system" fn(Hwnd) -> Hdc,
        pub release_dc: unsafe extern "system" fn(Hwnd, Hdc) -> i32,
        pub def_window_proc_w: WndProc,
        pub peek_message_w: unsafe extern "system" fn(*mut Msg, Hwnd, Uint, Uint, Uint) -> Bool32,
        pub translate_message: unsafe extern "system" fn(*const Msg) -> Bool32,
        pub dispatch_message_w: unsafe extern "system" fn(*const Msg) -> Lresult,
        pub post_message_w: unsafe extern "system" fn(Hwnd, Uint, Wparam, Lparam) -> Bool32,
        pub post_thread_message_w: unsafe extern "system" fn(Dword, Uint, Wparam, Lparam) -> Bool32,
        pub msg_wait_for_multiple_objects_ex:
            unsafe extern "system" fn(Dword, *const Handle, Dword, Dword, Dword) -> Dword,
        pub get_system_metrics: unsafe extern "system" fn(i32) -> i32,
        pub get_system_metrics_for_dpi: Option<unsafe extern "system" fn(i32, Uint) -> i32>,
        pub get_system_menu: unsafe extern "system" fn(Hwnd, Bool32) -> Hmenu,
        pub track_popup_menu:
            unsafe extern "system" fn(Hmenu, Uint, i32, i32, i32, Hwnd, *const Rect) -> Bool32,
        pub enable_menu_item: unsafe extern "system" fn(Hmenu, Uint, Uint) -> Bool32,
        pub enum_display_monitors:
            unsafe extern "system" fn(Hdc, *const Rect, MonitorEnumProc, Lparam) -> Bool32,
        pub get_monitor_info_w: unsafe extern "system" fn(Hmonitor, *mut MonitorInfo) -> Bool32,
        pub enum_display_settings_w:
            Option<unsafe extern "system" fn(*const u16, Dword, *mut DevModeW) -> Bool32>,
        pub load_cursor_w: unsafe extern "system" fn(Hinstance, *const u16) -> Hcursor,
        pub set_cursor: unsafe extern "system" fn(Hcursor) -> Hcursor,
        pub create_icon_indirect: unsafe extern "system" fn(*const IconInfo) -> Hicon,
        pub destroy_icon: unsafe extern "system" fn(Hicon) -> Bool32,
        pub set_capture: unsafe extern "system" fn(Hwnd) -> Hwnd,
        pub release_capture: unsafe extern "system" fn() -> Bool32,
        pub set_focus: unsafe extern "system" fn(Hwnd) -> Hwnd,
        pub set_timer: unsafe extern "system" fn(Hwnd, usize, Uint, *const c_void) -> usize,
        pub kill_timer: unsafe extern "system" fn(Hwnd, usize) -> Bool32,
        pub is_zoomed: unsafe extern "system" fn(Hwnd) -> Bool32,
        pub is_iconic: unsafe extern "system" fn(Hwnd) -> Bool32,
        pub get_message_time: unsafe extern "system" fn() -> Long,
        pub get_key_state: unsafe extern "system" fn(i32) -> i16,
        pub get_keyboard_layout: unsafe extern "system" fn(Dword) -> Handle,
        pub map_virtual_key_ex_w: unsafe extern "system" fn(Uint, Uint, Handle) -> Uint,
        pub to_unicode_ex:
            unsafe extern "system" fn(Uint, Uint, *const u8, *mut u16, i32, Uint, Handle) -> i32,
        pub track_mouse_event: unsafe extern "system" fn(*mut TrackMouseEvent) -> Bool32,
        pub set_window_long_ptr_w: unsafe extern "system" fn(Hwnd, i32, isize) -> isize,
        pub get_window_long_ptr_w: unsafe extern "system" fn(Hwnd, i32) -> isize,
        pub get_cursor_pos: unsafe extern "system" fn(*mut Point) -> Bool32,
        pub update_layered_window: Option<
            unsafe extern "system" fn(
                Hwnd, Hdc, *const Point, *const Size, Hdc, *const Point, ColorRef,
                *const BlendFunction, Dword,
            ) -> Bool32,
        >,
        pub set_process_dpi_awareness_context:
            Option<unsafe extern "system" fn(isize) -> Bool32>,
        pub get_dpi_for_system: Option<unsafe extern "system" fn() -> Uint>,
        pub get_dpi_for_window: Option<unsafe extern "system" fn(Hwnd) -> Uint>,
    }

    pub(crate) struct Gdi32Fns {
        pub create_compatible_dc: unsafe extern "system" fn(Hdc) -> Hdc,
        pub create_dc_w:
            Option<unsafe extern "system" fn(*const u16, *const u16, *const u16, *const c_void) -> Hdc>,
        pub delete_dc: unsafe extern "system" fn(Hdc) -> Bool32,
        pub select_object: unsafe extern "system" fn(Hdc, Handle) -> Handle,
        pub delete_object: unsafe extern "system" fn(Handle) -> Bool32,
        pub create_bitmap: unsafe extern "system" fn(i32, i32, Uint, Uint, *const c_void) -> Hbitmap,
        pub create_dib_section: unsafe extern "system" fn(
            Hdc, *const BitmapInfo, Uint, *mut *mut c_void, Handle, Dword,
        ) -> Hbitmap,
        pub bit_blt: unsafe extern "system" fn(
            Hdc, i32, i32, i32, i32, Hdc, i32, i32, Dword,
        ) -> Bool32,
        pub gdi_flush: unsafe extern "system" fn() -> Bool32,
        pub get_icm_profile_w:
            Option<unsafe extern "system" fn(Hdc, *mut Dword, *mut u16) -> Bool32>,
    }

    pub(crate) struct DwmapiFns {
        pub extend_frame_into_client_area:
            Option<unsafe extern "system" fn(Hwnd, *const Margins) -> Hresult>,
        pub set_window_attribute:
            Option<unsafe extern "system" fn(Hwnd, Dword, *const c_void, Dword) -> Hresult>,
        pub flush: Option<unsafe extern "system" fn() -> Hresult>,
    }

    pub(crate) struct ShcoreFns {
        pub set_process_dpi_awareness: Option<unsafe extern "system" fn(i32) -> Hresult>,
        pub get_dpi_for_monitor:
            Option<unsafe extern "system" fn(Hmonitor, i32, *mut Uint, *mut Uint) -> Hresult>,
    }

    pub(crate) struct Advapi32Fns {
        pub reg_open_key_ex_w:
            Option<unsafe extern "system" fn(Hkey, *const u16, Dword, Dword, *mut Hkey) -> Long>,
        pub reg_enum_value_w: Option<
            unsafe extern "system" fn(
                Hkey, Dword, *mut u16, *mut Dword, *mut Dword, *mut Dword, *mut u8, *mut Dword,
            ) -> Long,
        >,
        pub reg_close_key: Option<unsafe extern "system" fn(Hkey) -> Long>,
    }

    /// Dynamically loaded Win32 system DLLs and resolved entry points.
    pub(crate) struct Win32Api {
        _kernel32_lib: Library,
        _user32_lib: Library,
        _gdi32_lib: Library,
        _dwmapi_lib: Option<Library>,
        _shcore_lib: Option<Library>,
        _advapi32_lib: Option<Library>,
        pub kernel32: Kernel32Fns,
        pub user32: User32Fns,
        pub gdi32: Gdi32Fns,
        pub dwmapi: DwmapiFns,
        pub shcore: ShcoreFns,
        pub advapi32: Advapi32Fns,
    }

    impl Win32Api {
        pub(crate) fn load() -> Result<Self, ToolkitError> {
            let open = |dll: &str| {
                unsafe { Library::new(dll) }.map_err(|e| {
                    ToolkitError::message(
                        ErrorDomain::Native,
                        ErrorKind::Unavailable,
                        format!("win32 ffi: failed to load {dll}: {e}"),
                    )
                })
            };
            let kernel32_lib = open("kernel32.dll")?;
            let user32_lib = open("user32.dll")?;
            let gdi32_lib = open("gdi32.dll")?;
            let dwmapi_lib = unsafe { Library::new("dwmapi.dll") }.ok();
            let shcore_lib = unsafe { Library::new("shcore.dll") }.ok();
            let advapi32_lib = unsafe { Library::new("advapi32.dll") }.ok();

            let kernel32 = unsafe {
                Kernel32Fns {
                    get_module_handle_w: sym(&kernel32_lib, b"GetModuleHandleW\0")?,
                    get_current_thread_id: sym(&kernel32_lib, b"GetCurrentThreadId\0")?,
                    get_last_error: sym(&kernel32_lib, b"GetLastError\0")?,
                    create_event_w: sym(&kernel32_lib, b"CreateEventW\0")?,
                    set_event: sym(&kernel32_lib, b"SetEvent\0")?,
                    reset_event: sym(&kernel32_lib, b"ResetEvent\0")?,
                    close_handle: sym(&kernel32_lib, b"CloseHandle\0")?,
                    get_user_default_locale_name: opt_sym(
                        &kernel32_lib,
                        b"GetUserDefaultLocaleName\0",
                    ),
                }
            };
            let user32 = unsafe {
                User32Fns {
                    register_class_ex_w: sym(&user32_lib, b"RegisterClassExW\0")?,
                    unregister_class_w: sym(&user32_lib, b"UnregisterClassW\0")?,
                    create_window_ex_w: sym(&user32_lib, b"CreateWindowExW\0")?,
                    destroy_window: sym(&user32_lib, b"DestroyWindow\0")?,
                    show_window: sym(&user32_lib, b"ShowWindow\0")?,
                    set_window_pos: sym(&user32_lib, b"SetWindowPos\0")?,
                    set_window_text_w: sym(&user32_lib, b"SetWindowTextW\0")?,
                    adjust_window_rect_ex: sym(&user32_lib, b"AdjustWindowRectEx\0")?,
                    get_client_rect: sym(&user32_lib, b"GetClientRect\0")?,
                    get_window_rect: sym(&user32_lib, b"GetWindowRect\0")?,
                    client_to_screen: sym(&user32_lib, b"ClientToScreen\0")?,
                    screen_to_client: sym(&user32_lib, b"ScreenToClient\0")?,
                    invalidate_rect: sym(&user32_lib, b"InvalidateRect\0")?,
                    begin_paint: sym(&user32_lib, b"BeginPaint\0")?,
                    end_paint: sym(&user32_lib, b"EndPaint\0")?,
                    get_dc: sym(&user32_lib, b"GetDC\0")?,
                    release_dc: sym(&user32_lib, b"ReleaseDC\0")?,
                    def_window_proc_w: sym(&user32_lib, b"DefWindowProcW\0")?,
                    peek_message_w: sym(&user32_lib, b"PeekMessageW\0")?,
                    translate_message: sym(&user32_lib, b"TranslateMessage\0")?,
                    dispatch_message_w: sym(&user32_lib, b"DispatchMessageW\0")?,
                    post_message_w: sym(&user32_lib, b"PostMessageW\0")?,
                    post_thread_message_w: sym(&user32_lib, b"PostThreadMessageW\0")?,
                    msg_wait_for_multiple_objects_ex: sym(
                        &user32_lib,
                        b"MsgWaitForMultipleObjectsEx\0",
                    )?,
                    get_system_metrics: sym(&user32_lib, b"GetSystemMetrics\0")?,
                    get_system_metrics_for_dpi: opt_sym(&user32_lib, b"GetSystemMetricsForDpi\0"),
                    get_system_menu: sym(&user32_lib, b"GetSystemMenu\0")?,
                    track_popup_menu: sym(&user32_lib, b"TrackPopupMenu\0")?,
                    enable_menu_item: sym(&user32_lib, b"EnableMenuItem\0")?,
                    enum_display_monitors: sym(&user32_lib, b"EnumDisplayMonitors\0")?,
                    get_monitor_info_w: sym(&user32_lib, b"GetMonitorInfoW\0")?,
                    enum_display_settings_w: opt_sym(&user32_lib, b"EnumDisplaySettingsW\0"),
                    load_cursor_w: sym(&user32_lib, b"LoadCursorW\0")?,
                    set_cursor: sym(&user32_lib, b"SetCursor\0")?,
                    create_icon_indirect: sym(&user32_lib, b"CreateIconIndirect\0")?,
                    destroy_icon: sym(&user32_lib, b"DestroyIcon\0")?,
                    set_capture: sym(&user32_lib, b"SetCapture\0")?,
                    release_capture: sym(&user32_lib, b"ReleaseCapture\0")?,
                    set_focus: sym(&user32_lib, b"SetFocus\0")?,
                    set_timer: sym(&user32_lib, b"SetTimer\0")?,
                    kill_timer: sym(&user32_lib, b"KillTimer\0")?,
                    is_zoomed: sym(&user32_lib, b"IsZoomed\0")?,
                    is_iconic: sym(&user32_lib, b"IsIconic\0")?,
                    get_message_time: sym(&user32_lib, b"GetMessageTime\0")?,
                    get_key_state: sym(&user32_lib, b"GetKeyState\0")?,
                    get_keyboard_layout: sym(&user32_lib, b"GetKeyboardLayout\0")?,
                    map_virtual_key_ex_w: sym(&user32_lib, b"MapVirtualKeyExW\0")?,
                    to_unicode_ex: sym(&user32_lib, b"ToUnicodeEx\0")?,
                    track_mouse_event: sym(&user32_lib, b"TrackMouseEvent\0")?,
                    set_window_long_ptr_w: sym(&user32_lib, b"SetWindowLongPtrW\0")?,
                    get_window_long_ptr_w: sym(&user32_lib, b"GetWindowLongPtrW\0")?,
                    get_cursor_pos: sym(&user32_lib, b"GetCursorPos\0")?,
                    update_layered_window: opt_sym(&user32_lib, b"UpdateLayeredWindow\0"),
                    set_process_dpi_awareness_context: opt_sym(
                        &user32_lib,
                        b"SetProcessDpiAwarenessContext\0",
                    ),
                    get_dpi_for_system: opt_sym(&user32_lib, b"GetDpiForSystem\0"),
                    get_dpi_for_window: opt_sym(&user32_lib, b"GetDpiForWindow\0"),
                }
            };
            let gdi32 = unsafe {
                Gdi32Fns {
                    create_compatible_dc: sym(&gdi32_lib, b"CreateCompatibleDC\0")?,
                    create_dc_w: opt_sym(&gdi32_lib, b"CreateDCW\0"),
                    delete_dc: sym(&gdi32_lib, b"DeleteDC\0")?,
                    select_object: sym(&gdi32_lib, b"SelectObject\0")?,
                    delete_object: sym(&gdi32_lib, b"DeleteObject\0")?,
                    create_bitmap: sym(&gdi32_lib, b"CreateBitmap\0")?,
                    create_dib_section: sym(&gdi32_lib, b"CreateDIBSection\0")?,
                    bit_blt: sym(&gdi32_lib, b"BitBlt\0")?,
                    gdi_flush: sym(&gdi32_lib, b"GdiFlush\0")?,
                    get_icm_profile_w: opt_sym(&gdi32_lib, b"GetICMProfileW\0"),
                }
            };
            let dwmapi = DwmapiFns {
                extend_frame_into_client_area: dwmapi_lib
                    .as_ref()
                    .and_then(|l| unsafe { opt_sym(l, b"DwmExtendFrameIntoClientArea\0") }),
                set_window_attribute: dwmapi_lib
                    .as_ref()
                    .and_then(|l| unsafe { opt_sym(l, b"DwmSetWindowAttribute\0") }),
                flush: dwmapi_lib
                    .as_ref()
                    .and_then(|l| unsafe { opt_sym(l, b"DwmFlush\0") }),
            };
            let shcore = ShcoreFns {
                set_process_dpi_awareness: shcore_lib
                    .as_ref()
                    .and_then(|l| unsafe { opt_sym(l, b"SetProcessDpiAwareness\0") }),
                get_dpi_for_monitor: shcore_lib
                    .as_ref()
                    .and_then(|l| unsafe { opt_sym(l, b"GetDpiForMonitor\0") }),
            };
            let advapi32 = Advapi32Fns {
                reg_open_key_ex_w: advapi32_lib
                    .as_ref()
                    .and_then(|l| unsafe { opt_sym(l, b"RegOpenKeyExW\0") }),
                reg_enum_value_w: advapi32_lib
                    .as_ref()
                    .and_then(|l| unsafe { opt_sym(l, b"RegEnumValueW\0") }),
                reg_close_key: advapi32_lib
                    .as_ref()
                    .and_then(|l| unsafe { opt_sym(l, b"RegCloseKey\0") }),
            };
            Ok(Self {
                _kernel32_lib: kernel32_lib,
                _user32_lib: user32_lib,
                _gdi32_lib: gdi32_lib,
                _dwmapi_lib: dwmapi_lib,
                _shcore_lib: shcore_lib,
                _advapi32_lib: advapi32_lib,
                kernel32,
                user32,
                gdi32,
                dwmapi,
                shcore,
                advapi32,
            })
        }

        pub(crate) fn enable_per_monitor_dpi(&self) {
            if let Some(f) = self.user32.set_process_dpi_awareness_context {
                let _ = unsafe { f(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
                return;
            }
            if let Some(f) = self.shcore.set_process_dpi_awareness {
                let _ = unsafe { f(PROCESS_PER_MONITOR_DPI_AWARE) };
            }
        }

        pub(crate) fn primary_screen_metrics(&self) -> (u16, u16, u32) {
            let w = unsafe { (self.user32.get_system_metrics)(SM_CXSCREEN) }
                .clamp(1, i32::from(u16::MAX)) as u16;
            let h = unsafe { (self.user32.get_system_metrics)(SM_CYSCREEN) }
                .clamp(1, i32::from(u16::MAX)) as u16;
            let dpi = self
                .user32
                .get_dpi_for_system
                .map(|f| unsafe { f() })
                .filter(|&d| d >= 48)
                .unwrap_or(USER_DEFAULT_SCREEN_DPI);
            (w, h, dpi)
        }

        pub(crate) fn module_instance(&self) -> usize {
            unsafe { (self.kernel32.get_module_handle_w)(ptr::null()) as usize }
        }

        pub(crate) fn current_thread_id(&self) -> Dword {
            unsafe { (self.kernel32.get_current_thread_id)() }
        }

        pub(crate) fn cursor_pos(&self) -> (i16, i16) {
            let mut pt = Point::default();
            if unsafe { (self.user32.get_cursor_pos)(&mut pt) } != 0 {
                (pt.x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                 pt.y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16)
            } else {
                (0, 0)
            }
        }
    }

    pub(crate) fn enumerate_windows_registry_fonts() -> Vec<String> {
        let Ok(api) = Win32Api::load() else { return Vec::new() };
        let (Some(open_key), Some(enum_val), Some(close_key)) = (
            api.advapi32.reg_open_key_ex_w,
            api.advapi32.reg_enum_value_w,
            api.advapi32.reg_close_key,
        ) else {
            return Vec::new();
        };
        let subkey = encode_wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts");
        let mut out = Vec::new();
        for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            let mut key: Hkey = ptr::null_mut();
            let rc = unsafe { open_key(root as Hkey, subkey.as_ptr(), 0, KEY_READ, &mut key) };
            if rc != ERROR_SUCCESS || key.is_null() {
                continue;
            }
            let mut idx: Dword = 0;
            let mut name_buf = vec![0u16; 512];
            let mut data_buf = vec![0u8; 2048];
            loop {
                let mut name_len = name_buf.len() as Dword;
                let mut data_len = data_buf.len() as Dword;
                let mut val_type: Dword = 0;
                let res = unsafe {
                    enum_val(
                        key,
                        idx,
                        name_buf.as_mut_ptr(),
                        &mut name_len,
                        ptr::null_mut(),
                        &mut val_type,
                        data_buf.as_mut_ptr(),
                        &mut data_len,
                    )
                };
                if res == ERROR_NO_MORE_ITEMS {
                    break;
                }
                idx = idx.saturating_add(1);
                if res != ERROR_SUCCESS || (val_type != REG_SZ && val_type != REG_EXPAND_SZ) {
                    continue;
                }
                let units = (data_len as usize) / 2;
                let mut wide = Vec::with_capacity(units);
                for chunk in data_buf[..units * 2].chunks_exact(2) {
                    wide.push(u16::from_le_bytes([chunk[0], chunk[1]]));
                }
                let text = decode_wide(&wide);
                if !text.is_empty() {
                    out.push(text);
                }
            }
            let _ = unsafe { close_key(key) };
        }
        out
    }

    pub(crate) fn user_default_locale_name() -> Option<String> {
        let api = Win32Api::load().ok()?;
        let get_locale = api.kernel32.get_user_default_locale_name?;
        let mut buf = [0u16; 85];
        let len = unsafe { get_locale(buf.as_mut_ptr(), buf.len() as i32) };
        (len > 0).then(|| decode_wide(&buf[..(len as usize).min(buf.len())]))
    }

    struct WakeInner {
        handle: usize,
        set_event: unsafe extern "system" fn(Handle) -> Bool32,
        reset_event: unsafe extern "system" fn(Handle) -> Bool32,
        close_handle: unsafe extern "system" fn(Handle) -> Bool32,
    }

    impl Drop for WakeInner {
        fn drop(&mut self) {
            if self.handle != 0 {
                let _ = unsafe { (self.close_handle)(self.handle as Handle) };
            }
        }
    }

    /// Thread-safe handle to a Win32 manual-reset event object used to wake
    /// `MsgWaitForMultipleObjectsEx` on the native worker thread.
    #[derive(Clone)]
    pub(crate) struct Win32WakeHandle(Arc<WakeInner>);

    impl Win32WakeHandle {
        pub(crate) fn create(api: &Win32Api) -> Result<Self, ToolkitError> {
            let h = unsafe { (api.kernel32.create_event_w)(ptr::null(), 1, 0, ptr::null()) };
            if h.is_null() {
                return Err(ToolkitError::new(
                    ErrorDomain::Native,
                    ErrorKind::Unavailable,
                    "win32: CreateEventW failed",
                ));
            }
            Ok(Self(Arc::new(WakeInner {
                handle: h as usize,
                set_event: api.kernel32.set_event,
                reset_event: api.kernel32.reset_event,
                close_handle: api.kernel32.close_handle,
            })))
        }

        pub(crate) fn signal(&self) {
            let _ = unsafe { (self.0.set_event)(self.0.handle as Handle) };
        }

        pub(crate) fn reset(&self) {
            let _ = unsafe { (self.0.reset_event)(self.0.handle as Handle) };
        }

        pub(crate) fn raw_handle(&self) -> Handle {
            self.0.handle as Handle
        }
    }

    /// Thread-local callback bridge owned by the Win32 worker thread for `wnd_proc` dispatch.
    struct ThreadWndState {
        def_proc: Option<WndProc>,
        set_timer: Option<unsafe extern "system" fn(Hwnd, usize, Uint, *const c_void) -> usize>,
        kill_timer: Option<unsafe extern "system" fn(Hwnd, usize) -> Bool32>,
        begin_paint: Option<unsafe extern "system" fn(Hwnd, *mut PaintStruct) -> Hdc>,
        end_paint: Option<unsafe extern "system" fn(Hwnd, *const PaintStruct) -> Bool32>,
        set_window_pos: Option<unsafe extern "system" fn(Hwnd, Hwnd, i32, i32, i32, i32, Uint) -> Bool32>,
        get_message_time: Option<unsafe extern "system" fn() -> Long>,
        client_to_screen: Option<unsafe extern "system" fn(Hwnd, *mut Point) -> Bool32>,
        screen_to_client: Option<unsafe extern "system" fn(Hwnd, *mut Point) -> Bool32>,
        track_mouse_event: Option<unsafe extern "system" fn(*mut TrackMouseEvent) -> Bool32>,
        get_key_state: Option<unsafe extern "system" fn(i32) -> i16>,
        set_cursor: Option<unsafe extern "system" fn(Hcursor) -> Hcursor>,
        get_client_rect: Option<unsafe extern "system" fn(Hwnd, *mut Rect) -> Bool32>,
        is_zoomed: Option<unsafe extern "system" fn(Hwnd) -> Bool32>,
        get_dpi_for_window: Option<unsafe extern "system" fn(Hwnd) -> Uint>,
        get_system_metrics: Option<unsafe extern "system" fn(i32) -> i32>,
        get_system_metrics_for_dpi: Option<unsafe extern "system" fn(i32, Uint) -> i32>,
        post_message_w: Option<unsafe extern "system" fn(Hwnd, Uint, Wparam, Lparam) -> Bool32>,
        get_system_menu: Option<unsafe extern "system" fn(Hwnd, Bool32) -> Hmenu>,
        track_popup_menu:
            Option<unsafe extern "system" fn(Hmenu, Uint, i32, i32, i32, Hwnd, *const Rect) -> Bool32>,
        enable_menu_item: Option<unsafe extern "system" fn(Hmenu, Uint, Uint) -> Bool32>,
        hwnd_to_id: BTreeMap<usize, u32>,
        constraints: BTreeMap<u32, Win32SizeConstraints>,
        window_cursors: BTreeMap<u32, usize>,
        window_chrome: BTreeMap<u32, super::super::chrome::Win32ChromeConfig>,
        fullscreen_windows: std::collections::BTreeSet<u32>,
        mouse_tracked: std::collections::BTreeSet<usize>,
        events: VecDeque<Win32Event>,
        modal_waker: Option<Arc<Mutex<Option<Waker>>>>,
        clipboard: Option<super::super::clipboard::Win32ClipboardBridge>,
    }

    impl ThreadWndState {
        const fn new() -> Self {
            Self {
                def_proc: None,
                set_timer: None,
                kill_timer: None,
                begin_paint: None,
                end_paint: None,
                set_window_pos: None,
                get_message_time: None,
                client_to_screen: None,
                screen_to_client: None,
                track_mouse_event: None,
                get_key_state: None,
                set_cursor: None,
                get_client_rect: None,
                is_zoomed: None,
                get_dpi_for_window: None,
                get_system_metrics: None,
                get_system_metrics_for_dpi: None,
                post_message_w: None,
                get_system_menu: None,
                track_popup_menu: None,
                enable_menu_item: None,
                hwnd_to_id: BTreeMap::new(),
                constraints: BTreeMap::new(),
                window_cursors: BTreeMap::new(),
                window_chrome: BTreeMap::new(),
                fullscreen_windows: std::collections::BTreeSet::new(),
                mouse_tracked: std::collections::BTreeSet::new(),
                events: VecDeque::new(),
                modal_waker: None,
                clipboard: None,
            }
        }

        fn system_metric(&self, index: i32, dpi: u32) -> i32 {
            if let Some(f) = self.get_system_metrics_for_dpi {
                unsafe { f(index, dpi) }
            } else if let Some(f) = self.get_system_metrics {
                unsafe { f(index) }
            } else {
                0
            }
        }

        fn window_dpi(&self, hwnd: Hwnd) -> u32 {
            self.get_dpi_for_window
                .map(|f| unsafe { f(hwnd) })
                .filter(|&d| d >= 48)
                .unwrap_or(USER_DEFAULT_SCREEN_DPI)
        }

        fn sample_modifiers(&self) -> u16 {
            let Some(gks) = self.get_key_state else { return 0 };
            let down = |vk: i32| (unsafe { gks(vk) } as u16) & 0x8000 != 0;
            let toggled = |vk: i32| (unsafe { gks(vk) } as u16) & 0x0001 != 0;
            let ralt = down(super::super::input::VK_RMENU as i32);
            let lctrl = down(super::super::input::VK_LCONTROL as i32);
            let rctrl = down(super::super::input::VK_RCONTROL as i32);
            let lalt = down(super::super::input::VK_LMENU as i32);
            let altgr = ralt && lctrl && !rctrl;
            let mods = super::super::input::Win32Modifiers {
                shift: down(super::super::input::VK_SHIFT as i32),
                caps_lock: toggled(super::super::input::VK_CAPITAL as i32),
                control: (lctrl || rctrl) && !altgr,
                alt: lalt || (ralt && !altgr),
                num_lock: toggled(super::super::input::VK_NUMLOCK as i32),
                super_key: down(super::super::input::VK_LWIN as i32) || down(super::super::input::VK_RWIN as i32),
                altgr,
                button1: down(0x01), // VK_LBUTTON
                button2: down(0x04), // VK_MBUTTON
                button3: down(0x02), // VK_RBUTTON
            };
            mods.to_x11_state()
        }

        fn client_and_root(&self, hwnd: Hwnd, lparam: Lparam) -> (i16, i16, i16, i16) {
            let cx = (lparam as u32 & 0xFFFF) as i16;
            let cy = ((lparam as u32 >> 16) & 0xFFFF) as i16;
            let mut pt = Point { x: i32::from(cx), y: i32::from(cy) };
            if let Some(c2s) = self.client_to_screen {
                let _ = unsafe { c2s(hwnd, &mut pt) };
            }
            (
                cx,
                cy,
                pt.x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                pt.y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
            )
        }
    }

    thread_local! {
        static WND_STATE: RefCell<ThreadWndState> = const { RefCell::new(ThreadWndState::new()) };
    }

    unsafe extern "system" fn hex_wnd_proc(
        hwnd: Hwnd,
        msg: Uint,
        wparam: Wparam,
        lparam: Lparam,
    ) -> Lresult {
        let mut handled: Option<Lresult> = None;
        let mut pending_sys_menu: Option<(
            unsafe extern "system" fn(Hwnd, Bool32) -> Hmenu,
            unsafe extern "system" fn(Hmenu, Uint, i32, i32, i32, Hwnd, *const Rect) -> Bool32,
            unsafe extern "system" fn(Hwnd, Uint, Wparam, Lparam) -> Bool32,
            Option<unsafe extern "system" fn(Hmenu, Uint, Uint) -> Bool32>,
            bool,
            i32,
            i32,
        )> = None;
        let def_proc = WND_STATE.with(|cell| {
            let mut st = cell.borrow_mut();
            let def = st.def_proc;
            let Some(&win_id) = st.hwnd_to_id.get(&(hwnd as usize)) else {
                return def;
            };
            let get_msg_time = st.get_message_time;
            let msg_time = || get_msg_time.map_or(0, |f| unsafe { f() } as u32);
            match msg {
                WM_ERASEBKGND => {
                    handled = Some(1);
                }
                WM_CLOSE => {
                    let time_ms = msg_time();
                    st.events.push_back(Win32Event::CloseRequested { win_id, time_ms });
                    handled = Some(0);
                }
                WM_MOVE => {
                    let x = (lparam as u32 & 0xFFFF) as i16;
                    let y = ((lparam as u32 >> 16) & 0xFFFF) as i16;
                    st.events.push_back(Win32Event::Moved { win_id, x, y });
                }
                WM_SIZE => {
                    let width = ((lparam as u32) & 0xFFFF).max(1) as u16;
                    let height = (((lparam as u32) >> 16) & 0xFFFF).max(1) as u16;
                    st.events.push_back(Win32Event::Resized {
                        win_id,
                        width,
                        height,
                        maximized: wparam == SIZE_MAXIMIZED,
                        minimized: wparam == SIZE_MINIMIZED,
                    });
                }
                WM_PAINT => {
                    if let (Some(bp), Some(ep)) = (st.begin_paint, st.end_paint) {
                        let mut ps: PaintStruct = unsafe { std::mem::zeroed() };
                        let _ = unsafe { bp(hwnd, &mut ps) };
                        let r = ps.rc_paint;
                        let _ = unsafe { ep(hwnd, &ps) };
                        let w = r.width().clamp(0, i32::from(u16::MAX)) as u16;
                        let h = r.height().clamp(0, i32::from(u16::MAX)) as u16;
                        if w > 0 && h > 0 {
                            st.events.push_back(Win32Event::Expose {
                                win_id,
                                x: r.left.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                                y: r.top.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                                width: w,
                                height: h,
                            });
                        }
                        handled = Some(0);
                    }
                }
                WM_SETFOCUS => {
                    st.events.push_back(Win32Event::Focus { win_id, focused: true });
                }
                WM_KILLFOCUS => {
                    st.events.push_back(Win32Event::Focus { win_id, focused: false });
                }
                WM_GETMINMAXINFO => {
                    if lparam != 0
                        && let Some(c) = st.constraints.get(&win_id)
                    {
                        let mmi = unsafe { &mut *(lparam as *mut MinMaxInfo) };
                        if let Some((mw, mh)) = c.min_size {
                            if mw > 0 { mmi.pt_min_track_size.x = mw; }
                            if mh > 0 { mmi.pt_min_track_size.y = mh; }
                        }
                        if let Some((mw, mh)) = c.max_size {
                            if mw > 0 { mmi.pt_max_track_size.x = mw; }
                            if mh > 0 { mmi.pt_max_track_size.y = mh; }
                        }
                        handled = Some(0);
                    }
                }
                WM_ENTERSIZEMOVE => {
                    if let Some(set_timer) = st.set_timer {
                        let _ = unsafe { set_timer(hwnd, MODAL_RESIZE_TIMER_ID, MODAL_RESIZE_TIMER_MS, ptr::null()) };
                    }
                    st.events.push_back(Win32Event::EnterSizeMove { win_id });
                }
                WM_EXITSIZEMOVE => {
                    if let Some(kill_timer) = st.kill_timer {
                        let _ = unsafe { kill_timer(hwnd, MODAL_RESIZE_TIMER_ID) };
                    }
                    st.events.push_back(Win32Event::ExitSizeMove { win_id });
                }
                WM_TIMER if wparam == MODAL_RESIZE_TIMER_ID => {
                    st.events.push_back(Win32Event::ModalTick { win_id });
                    if let Some(slot) = &st.modal_waker
                        && let Some(waker) = slot.lock().unwrap_or_else(PoisonError::into_inner).take()
                    {
                        waker.wake();
                    }
                    handled = Some(0);
                }
                WM_DPICHANGED => {
                    let dpi = (wparam & 0xFFFF) as u32;
                    if lparam != 0 {
                        let r = unsafe { *(lparam as *const Rect) };
                        if let Some(swp) = st.set_window_pos {
                            let _ = unsafe {
                                swp(hwnd, ptr::null_mut(), r.left, r.top, r.width(), r.height(), SWP_NOZORDER | SWP_NOACTIVATE)
                            };
                        }
                        st.events.push_back(Win32Event::DpiChanged {
                            win_id,
                            dpi: dpi.max(48),
                            x: r.left.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                            y: r.top.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                            width: r.width().clamp(1, i32::from(u16::MAX)) as u16,
                            height: r.height().clamp(1, i32::from(u16::MAX)) as u16,
                        });
                        handled = Some(0);
                    }
                }
                WM_DISPLAYCHANGE => {
                    st.events.push_back(Win32Event::DisplayChanged);
                }
                WM_SETTINGCHANGE => {
                    let relevant = if lparam == 0 {
                        true
                    } else {
                        let ptr_w = lparam as *const u16;
                        let mut len = 0usize;
                        while len < 128 && unsafe { *ptr_w.add(len) } != 0 {
                            len += 1;
                        }
                        let area = decode_wide(unsafe { std::slice::from_raw_parts(ptr_w, len) });
                        area.is_empty()
                            || area.eq_ignore_ascii_case("ImmersiveColorSet")
                            || area.eq_ignore_ascii_case("VisualEffects")
                            || area.eq_ignore_ascii_case("HighContrast")
                            || area.eq_ignore_ascii_case("WindowsThemeElement")
                            || area.eq_ignore_ascii_case("UserPreferencesMask")
                    };
                    if relevant {
                        st.events.push_back(Win32Event::SettingChanged);
                    }
                }
                WM_DWMCOLORIZATIONCOLORCHANGED => {
                    st.events.push_back(Win32Event::DwmColorizationChanged { argb: wparam as u32 });
                }
                WM_NCCALCSIZE => {
                    if wparam != 0
                        && lparam != 0
                        && st.window_chrome.get(&win_id).is_some_and(|c| c.csd_enabled)
                    {
                        let maximized = st.is_zoomed.is_some_and(|f| unsafe { f(hwnd) } != 0);
                        let fullscreen = st.fullscreen_windows.contains(&win_id);
                        let dpi = st.window_dpi(hwnd);
                        let frame_x = st.system_metric(SM_CXFRAME, dpi);
                        let frame_y = st.system_metric(SM_CYFRAME, dpi);
                        let padded = st.system_metric(SM_CXPADDEDBORDER, dpi);
                        let params = unsafe { &mut *(lparam as *mut NcCalcSizeParams) };
                        params.rgrc[0] = super::super::chrome::compute_csd_nccalcsize_rect(
                            params.rgrc[0],
                            maximized,
                            fullscreen,
                            frame_x,
                            frame_y,
                            padded,
                        );
                        handled = Some(0);
                    }
                }
                WM_NCHITTEST => {
                    if let Some(chrome) = st.window_chrome.get(&win_id)
                        && chrome.csd_enabled
                    {
                        let sx = (lparam as u32 & 0xFFFF) as i16 as i32;
                        let sy = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
                        let mut pt = Point { x: sx, y: sy };
                        if let Some(s2c) = st.screen_to_client {
                            let _ = unsafe { s2c(hwnd, &mut pt) };
                        }
                        let mut rc = Rect::default();
                        if let Some(gcr) = st.get_client_rect {
                            let _ = unsafe { gcr(hwnd, &mut rc) };
                        }
                        let dpi = st.window_dpi(hwnd);
                        let maximized = st.is_zoomed.is_some_and(|f| unsafe { f(hwnd) } != 0);
                        let fullscreen = st.fullscreen_windows.contains(&win_id);
                        handled = Some(super::super::chrome::resolve_csd_hit_test(
                            pt.x,
                            pt.y,
                            rc.width(),
                            rc.height(),
                            dpi,
                            maximized,
                            fullscreen,
                            chrome,
                        ));
                    }
                }
                WM_NCRBUTTONUP => {
                    if wparam == HTCAPTION as Wparam
                        && st.window_chrome.get(&win_id).is_some_and(|c| c.csd_enabled)
                        && let (Some(get_menu), Some(track), Some(post)) =
                            (st.get_system_menu, st.track_popup_menu, st.post_message_w)
                    {
                        let sx = (lparam as u32 & 0xFFFF) as i16 as i32;
                        let sy = ((lparam as u32 >> 16) & 0xFFFF) as i16 as i32;
                        let zoomed = st.is_zoomed.is_some_and(|f| unsafe { f(hwnd) } != 0);
                        pending_sys_menu = Some((get_menu, track, post, st.enable_menu_item, zoomed, sx, sy));
                        handled = Some(0);
                    }
                }
                WM_INPUTLANGCHANGE => {
                    st.events.push_back(Win32Event::InputLangChanged);
                }
                WM_SETCURSOR => {
                    if (lparam & 0xFFFF) as Lresult == HTCLIENT
                        && let (Some(set_cur), Some(&hcur)) = (st.set_cursor, st.window_cursors.get(&win_id))
                        && hcur != 0
                    {
                        let _ = unsafe { set_cur(hcur as Hcursor) };
                        handled = Some(1);
                    }
                }
                WM_MOUSEMOVE => {
                    if st.mouse_tracked.insert(hwnd as usize)
                        && let Some(tme_fn) = st.track_mouse_event
                    {
                        let mut tme = TrackMouseEvent {
                            cb_size: size_of::<TrackMouseEvent>() as Dword,
                            dw_flags: TME_LEAVE,
                            hwnd_track: hwnd,
                            dw_hover_time: 0,
                        };
                        let _ = unsafe { tme_fn(&mut tme) };
                    }
                    let (x, y, root_x, root_y) = st.client_and_root(hwnd, lparam);
                    let state = st.sample_modifiers();
                    let time_ms = msg_time();
                    st.events.push_back(Win32Event::PointerMove {
                        win_id,
                        x,
                        y,
                        root_x,
                        root_y,
                        state,
                        time_ms,
                    });
                    handled = Some(0);
                }
                WM_MOUSELEAVE => {
                    st.mouse_tracked.remove(&(hwnd as usize));
                    let time_ms = msg_time();
                    st.events.push_back(Win32Event::PointerLeave { win_id, time_ms });
                    handled = Some(0);
                }
                WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_RBUTTONDOWN
                | WM_RBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
                    let (button, pressed, is_x) = match msg {
                        WM_LBUTTONDOWN => (1, true, false),
                        WM_LBUTTONUP => (1, false, false),
                        WM_MBUTTONDOWN => (2, true, false),
                        WM_MBUTTONUP => (2, false, false),
                        WM_RBUTTONDOWN => (3, true, false),
                        WM_RBUTTONUP => (3, false, false),
                        WM_XBUTTONDOWN => {
                            let xb = ((wparam >> 16) & 0xFFFF) as Word;
                            (if xb == XBUTTON2 { 9 } else { 8 }, true, true)
                        }
                        _ => {
                            let xb = ((wparam >> 16) & 0xFFFF) as Word;
                            (if xb == XBUTTON2 { 9 } else { 8 }, false, true)
                        }
                    };
                    let (x, y, root_x, root_y) = st.client_and_root(hwnd, lparam);
                    let state = st.sample_modifiers();
                    let time_ms = msg_time();
                    st.events.push_back(Win32Event::PointerButton {
                        win_id,
                        button,
                        pressed,
                        x,
                        y,
                        root_x,
                        root_y,
                        state,
                        time_ms,
                    });
                    handled = Some(if is_x { 1 } else { 0 });
                }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    let delta = ((wparam >> 16) & 0xFFFF) as u16 as i16;
                    let root_x = (lparam as u32 & 0xFFFF) as i16;
                    let root_y = ((lparam as u32 >> 16) & 0xFFFF) as i16;
                    let mut pt = Point { x: i32::from(root_x), y: i32::from(root_y) };
                    if let Some(s2c) = st.screen_to_client {
                        let _ = unsafe { s2c(hwnd, &mut pt) };
                    }
                    let state = st.sample_modifiers();
                    let time_ms = msg_time();
                    st.events.push_back(Win32Event::Wheel {
                        win_id,
                        horizontal: msg == WM_MOUSEHWHEEL,
                        delta,
                        x: pt.x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        y: pt.y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        root_x,
                        root_y,
                        state,
                        time_ms,
                    });
                    handled = Some(0);
                }
                WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
                    let vk = (wparam & 0xFFFF) as u16;
                    let scancode = ((lparam >> 16) & 0xFF) as u8;
                    let extended = (lparam & (1 << 24)) != 0;
                    let pressed = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
                    let state = st.sample_modifiers();
                    let time_ms = msg_time();
                    st.events.push_back(Win32Event::Key {
                        win_id,
                        pressed,
                        vk,
                        scancode,
                        extended,
                        state,
                        time_ms,
                    });
                    // Allow Alt+F4 and system menu chords to reach DefWindowProcW.
                    let is_sys_f4 = matches!(msg, WM_SYSKEYDOWN | WM_SYSKEYUP) && vk == 0x73;
                    if !is_sys_f4 && matches!(msg, WM_KEYDOWN | WM_KEYUP) {
                        handled = Some(0);
                    }
                }
                WM_IME_STARTCOMPOSITION => {
                    st.events.push_back(Win32Event::ImeStartComposition { win_id });
                }
                WM_IME_COMPOSITION => {
                    st.events.push_back(Win32Event::ImeComposition {
                        win_id,
                        hwnd: hwnd as usize,
                        lparam,
                    });
                }
                WM_IME_ENDCOMPOSITION => {
                    st.events.push_back(Win32Event::ImeEndComposition { win_id });
                }
                WM_CHAR => {
                    st.events.push_back(Win32Event::CharInput {
                        win_id,
                        utf16_unit: (wparam & 0xFFFF) as u16,
                    });
                    handled = Some(0);
                }
                WM_RENDERFORMAT => {
                    if let Some(cb) = st.clipboard.clone() {
                        let _ = cb.handle_render_format(wparam as u32);
                    }
                    handled = Some(0);
                }
                WM_RENDERALLFORMATS => {
                    if let Some(cb) = st.clipboard.clone() {
                        let _ = cb.handle_render_all_formats();
                    }
                    handled = Some(0);
                }
                WM_DESTROYCLIPBOARD => {
                    if let Some(cb) = st.clipboard.clone() {
                        cb.on_destroy_clipboard();
                    }
                    handled = Some(0);
                }
                WM_CLIPBOARDUPDATE => {
                    if let Some(cb) = st.clipboard.clone() {
                        cb.on_clipboard_update(0, None, None);
                    }
                    handled = Some(0);
                }
                WM_NCDESTROY => {
                    st.hwnd_to_id.remove(&(hwnd as usize));
                    st.mouse_tracked.remove(&(hwnd as usize));
                    st.constraints.remove(&win_id);
                    st.window_cursors.remove(&win_id);
                    st.window_chrome.remove(&win_id);
                    st.fullscreen_windows.remove(&win_id);
                    st.events.push_back(Win32Event::Destroyed { win_id });
                }
                _ => {}
            }
            def
        });
        if let Some((get_menu, track, post, enable_opt, zoomed, sx, sy)) = pending_sys_menu {
            let hmenu = unsafe { get_menu(hwnd, 0) };
            if !hmenu.is_null() {
                if let Some(enable) = enable_opt {
                    let _ = unsafe {
                        enable(
                            hmenu,
                            SC_RESTORE as Uint,
                            MF_BYCOMMAND | if zoomed { MF_ENABLED } else { MF_GRAYED },
                        )
                    };
                    let _ = unsafe {
                        enable(
                            hmenu,
                            SC_MAXIMIZE as Uint,
                            MF_BYCOMMAND | if zoomed { MF_GRAYED } else { MF_ENABLED },
                        )
                    };
                }
                let cmd = unsafe {
                    track(hmenu, TPM_RETURNCMD | TPM_RIGHTBUTTON, sx, sy, 0, hwnd, ptr::null())
                };
                if cmd > 0 {
                    let _ = unsafe { post(hwnd, WM_SYSCOMMAND, cmd as Wparam, 0) };
                }
            }
            return 0;
        }
        if let Some(res) = handled {
            return res;
        }
        if let Some(def) = def_proc {
            unsafe { def(hwnd, msg, wparam, lparam) }
        } else {
            0
        }
    }

    const CLASS_NAME: &str = "HexTkWindow";

    struct MonitorEnumCtx<'a> {
        api: &'a Win32Api,
        out: Vec<super::super::monitors::Win32MonitorInfo>,
    }

    unsafe extern "system" fn enum_monitor_cb(
        hmon: Hmonitor,
        _hdc: Hdc,
        _rc: *mut Rect,
        lparam: Lparam,
    ) -> Bool32 {
        let ctx = unsafe { &mut *(lparam as *mut MonitorEnumCtx<'_>) };
        let mut mi: MonitorInfoExW = unsafe { std::mem::zeroed() };
        mi.info.cb_size = size_of::<MonitorInfoExW>() as Dword;
        if unsafe { (ctx.api.user32.get_monitor_info_w)(hmon, (&mut mi.info) as *mut MonitorInfo) } == 0 {
            return 1;
        }
        let device_name = decode_wide(&mi.sz_device);
        let rc = mi.info.rc_monitor;
        let work = mi.info.rc_work;
        let (mut dpi_x, mut dpi_y) = (USER_DEFAULT_SCREEN_DPI, USER_DEFAULT_SCREEN_DPI);
        if let Some(get_dpi) = ctx.api.shcore.get_dpi_for_monitor {
            let (mut dx, mut dy) = (0u32, 0u32);
            if unsafe { get_dpi(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) } == 0 && dx >= 48 && dy >= 48 {
                dpi_x = dx;
                dpi_y = dy;
            }
        }
        let mut refresh_mhz = 60_000i32;
        if let Some(enum_settings) = ctx.api.user32.enum_display_settings_w {
            let mut dm: DevModeW = unsafe { std::mem::zeroed() };
            dm.dm_size = size_of::<DevModeW>() as Word;
            if unsafe { enum_settings(mi.sz_device.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) } != 0
                && dm.dm_display_frequency >= 10
            {
                refresh_mhz = (dm.dm_display_frequency as i32).saturating_mul(1_000);
            }
        }
        let mut icc_path = None;
        if let (Some(create_dc), Some(get_icm)) =
            (ctx.api.gdi32.create_dc_w, ctx.api.gdi32.get_icm_profile_w)
        {
            let driver = encode_wide("DISPLAY");
            let hdc = unsafe { create_dc(driver.as_ptr(), mi.sz_device.as_ptr(), ptr::null(), ptr::null()) };
            if !hdc.is_null() {
                let mut len: Dword = 512;
                let mut buf = vec![0u16; len as usize];
                if unsafe { get_icm(hdc, &mut len, buf.as_mut_ptr()) } != 0 {
                    let path = decode_wide(&buf);
                    if !path.is_empty() {
                        icc_path = Some(path);
                    }
                }
                let _ = unsafe { (ctx.api.gdi32.delete_dc)(hdc) };
            }
        }
        let w = rc.width().max(1);
        let h = rc.height().max(1);
        let (width_mm, height_mm) =
            super::super::monitors::pixels_to_millimeters(w as u32, h as u32, dpi_x, dpi_y);
        let id = (ctx.out.len() as u32) + 1;
        ctx.out.push(super::super::monitors::Win32MonitorInfo {
            id,
            device_name,
            primary: (mi.info.dw_flags & MONITORINFOF_PRIMARY) != 0,
            bounds: [rc.left, rc.top, w, h],
            work_area: [work.left, work.top, work.width().max(1), work.height().max(1)],
            dpi_x,
            dpi_y,
            refresh_mhz,
            width_mm,
            height_mm,
            icc_path,
        });
        1
    }

    /// Native Win32 HWND host owned exclusively by the Win32 worker thread.
    pub(crate) struct Win32Host {
        api: Win32Api,
        hinstance: Hinstance,
        class_wide: Vec<u16>,
        wake: Win32WakeHandle,
        imm: Option<super::super::ime::native_imm::Imm32Api>,
        ole: Option<super::super::dnd::ole_com::OleApi>,
    }

    impl Win32Host {
        pub(crate) fn new(api: Win32Api, wake: Win32WakeHandle) -> Result<Self, ToolkitError> {
            let hinstance = api.module_instance() as Hinstance;
            let class_wide = encode_wide(CLASS_NAME);
            let cursor = unsafe { (api.user32.load_cursor_w)(ptr::null_mut(), IDC_ARROW as *const u16) };
            let wc = WndClassExW {
                cb_size: size_of::<WndClassExW>() as Uint,
                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS | CS_OWNDC,
                lpfn_wnd_proc: Some(hex_wnd_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinstance,
                h_icon: ptr::null_mut(),
                h_cursor: cursor,
                hbr_background: ptr::null_mut(),
                lpsz_menu_name: ptr::null(),
                lpsz_class_name: class_wide.as_ptr(),
                h_icon_sm: ptr::null_mut(),
            };
            let _ = unsafe { (api.user32.register_class_ex_w)(&wc) };
            WND_STATE.with(|cell| {
                let mut st = cell.borrow_mut();
                st.def_proc = Some(api.user32.def_window_proc_w);
                st.set_timer = Some(api.user32.set_timer);
                st.kill_timer = Some(api.user32.kill_timer);
                st.begin_paint = Some(api.user32.begin_paint);
                st.end_paint = Some(api.user32.end_paint);
                st.set_window_pos = Some(api.user32.set_window_pos);
                st.get_message_time = Some(api.user32.get_message_time);
                st.client_to_screen = Some(api.user32.client_to_screen);
                st.screen_to_client = Some(api.user32.screen_to_client);
                st.track_mouse_event = Some(api.user32.track_mouse_event);
                st.get_key_state = Some(api.user32.get_key_state);
                st.set_cursor = Some(api.user32.set_cursor);
                st.get_client_rect = Some(api.user32.get_client_rect);
                st.is_zoomed = Some(api.user32.is_zoomed);
                st.get_dpi_for_window = api.user32.get_dpi_for_window;
                st.get_system_metrics = Some(api.user32.get_system_metrics);
                st.get_system_metrics_for_dpi = api.user32.get_system_metrics_for_dpi;
                st.post_message_w = Some(api.user32.post_message_w);
                st.get_system_menu = Some(api.user32.get_system_menu);
                st.track_popup_menu = Some(api.user32.track_popup_menu);
                st.enable_menu_item = Some(api.user32.enable_menu_item);
            });
            let imm = super::super::ime::native_imm::Imm32Api::load();
            let ole = super::super::dnd::ole_com::OleApi::load_and_init();
            Ok(Self { api, hinstance, class_wide, wake, imm, ole })
        }

        pub(crate) fn api(&self) -> &Win32Api { &self.api }
        pub(crate) fn hinstance(&self) -> usize { self.hinstance as usize }

        pub(crate) fn read_ime_composition(
            &self,
            hwnd: usize,
            lparam: isize,
        ) -> (Option<crate::im_context::ImPreedit>, Option<String>) {
            self.imm.as_ref().map_or((None, None), |imm| imm.read_composition(hwnd, lparam))
        }

        pub(crate) fn set_ime_caret_rect(&self, hwnd: usize, x: i32, y: i32, w: i32, h: i32) {
            if let Some(imm) = &self.imm {
                imm.set_caret_rect(hwnd, x, y, w, h);
            }
        }

        pub(crate) fn cancel_ime_composition(&self, hwnd: usize) {
            if let Some(imm) = &self.imm {
                imm.cancel_composition(hwnd);
            }
        }

        pub(crate) fn register_drop_target(
            &self,
            hwnd: usize,
            win_id: u32,
            bridge: super::super::dnd::Win32DndBridge,
        ) {
            if let Some(ole) = &self.ole {
                let _ = ole.register_window(hwnd, win_id, bridge);
            }
        }

        pub(crate) fn revoke_drop_target(&self, hwnd: usize) {
            if let Some(ole) = &self.ole {
                ole.revoke_window(hwnd);
            }
        }

        pub(crate) fn run_outbound_drag(
            &self,
            drag: super::super::dnd::Win32OutboundDrag,
            bridge: &super::super::dnd::Win32DndBridge,
        ) {
            if let Some(ole) = &self.ole {
                ole.run_outbound_drag(drag, bridge);
            } else {
                bridge.emit(super::super::dnd::Win32DndEvent::SourceCancelled);
            }
        }

        pub(crate) fn enumerate_monitors(&self) -> Vec<super::super::monitors::Win32MonitorInfo> {
            let mut ctx = MonitorEnumCtx { api: &self.api, out: Vec::new() };
            let _ = unsafe {
                (self.api.user32.enum_display_monitors)(
                    ptr::null_mut(),
                    ptr::null(),
                    enum_monitor_cb,
                    (&mut ctx as *mut MonitorEnumCtx<'_>) as Lparam,
                )
            };
            ctx.out
        }

        pub(crate) fn probe_active_keymap(&self) -> [[u32; 4]; 256] {
            let mut table = [[0u32; 4]; 256];
            for kc in 8u16..=255 {
                table[kc as usize] = super::super::input::default_x11_keysyms(kc as u8);
            }
            let hkl = unsafe { (self.api.user32.get_keyboard_layout)(0) };
            let levels: [[u8; 256]; 4] = {
                let mut l0 = [0u8; 256];
                let mut l1 = [0u8; 256];
                let mut l2 = [0u8; 256];
                let mut l3 = [0u8; 256];
                l1[super::super::input::VK_SHIFT as usize] = 0x80;
                l2[super::super::input::VK_CONTROL as usize] = 0x80;
                l2[super::super::input::VK_MENU as usize] = 0x80;
                l3[super::super::input::VK_SHIFT as usize] = 0x80;
                l3[super::super::input::VK_CONTROL as usize] = 0x80;
                l3[super::super::input::VK_MENU as usize] = 0x80;
                let _ = &mut l0;
                [l0, l1, l2, l3]
            };
            // Probe printable/OEM/ABNT2 scancodes using current Windows HKL without modifying dead-key state.
            let mut scancodes: Vec<(u8, u8)> = (0x02u8..=0x35u8).map(|sc| (sc, sc + 8)).collect();
            scancodes.push((0x56, 94)); // ISO / ABNT2 OEM_102
            scancodes.push((0x73, 97)); // ABNT2 C1 ('/' '?')
            for (sc, x11_kc) in scancodes {
                // Skip non-printable control/modifier keys whose fixed X11 keysyms should stay untouched.
                if matches!(x11_kc, 22 | 23 | 36 | 37 | 50 | 62 | 64 | 65 | 66) {
                    continue;
                }
                let vk = unsafe { (self.api.user32.map_virtual_key_ex_w)(u32::from(sc), MAPVK_VSC_TO_VK_EX, hkl) };
                if vk == 0 {
                    continue;
                }
                let mut row = table[x11_kc as usize];
                for (lvl, kstate) in levels.iter().enumerate() {
                    let mut buf = [0u16; 4];
                    let rc = unsafe {
                        (self.api.user32.to_unicode_ex)(
                            vk,
                            u32::from(sc),
                            kstate.as_ptr(),
                            buf.as_mut_ptr(),
                            buf.len() as i32,
                            TOUNICODE_NO_STATE_CHANGE,
                            hkl,
                        )
                    };
                    if rc == 1 || rc == -1 {
                        if let Some(ch) = char::from_u32(u32::from(buf[0])) {
                            row[lvl] = super::super::input::unicode_char_to_keysym(ch, rc < 0);
                        }
                    }
                }
                table[x11_kc as usize] = row;
            }
            table
        }

        pub(crate) fn set_capture(&self, hwnd: usize) {
            if hwnd != 0 {
                let _ = unsafe { (self.api.user32.set_capture)(hwnd as Hwnd) };
            }
        }

        pub(crate) fn release_capture(&self) {
            let _ = unsafe { (self.api.user32.release_capture)() };
        }

        pub(crate) fn create_standard_cursor(&self, idc: usize) -> usize {
            unsafe { (self.api.user32.load_cursor_w)(ptr::null_mut(), idc as *const u16) as usize }
        }

        pub(crate) fn create_rgba_cursor(
            &self,
            width: u32,
            height: u32,
            hot_x: u32,
            hot_y: u32,
            bgra: &[u8],
        ) -> usize {
            if width == 0 || height == 0 || bgra.len() != (width as usize) * (height as usize) * 4 {
                return 0;
            }
            let bmi = BitmapInfo {
                bmi_header: BitmapInfoHeader {
                    bi_size: size_of::<BitmapInfoHeader>() as Dword,
                    bi_width: width as Long,
                    bi_height: -(height as Long), // top-down DIB
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: BI_RGB,
                    bi_size_image: 0,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                bmi_colors: [RgbQuad::default()],
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let hdc = unsafe { (self.api.user32.get_dc)(ptr::null_mut()) };
            let hbm_color = unsafe {
                (self.api.gdi32.create_dib_section)(hdc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0)
            };
            if !hdc.is_null() {
                let _ = unsafe { (self.api.user32.release_dc)(ptr::null_mut(), hdc) };
            }
            if hbm_color.is_null() || bits.is_null() {
                return 0;
            }
            unsafe {
                ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
            }
            let hbm_mask = unsafe {
                (self.api.gdi32.create_bitmap)(width as i32, height as i32, 1, 1, ptr::null())
            };
            let info = IconInfo {
                f_icon: 0, // cursor
                x_hotspot: hot_x,
                y_hotspot: hot_y,
                hbm_mask,
                hbm_color,
            };
            let hcur = unsafe { (self.api.user32.create_icon_indirect)(&info) };
            let _ = unsafe { (self.api.gdi32.delete_object)(hbm_color) };
            if !hbm_mask.is_null() {
                let _ = unsafe { (self.api.gdi32.delete_object)(hbm_mask) };
            }
            hcur as usize
        }

        pub(crate) fn destroy_cursor(&self, hcursor: usize) {
            if hcursor != 0 {
                let _ = unsafe { (self.api.user32.destroy_icon)(hcursor as Hicon) };
            }
        }

        pub(crate) fn set_window_cursor(&self, win_id: u32, hcursor: usize) {
            WND_STATE.with(|cell| {
                let mut st = cell.borrow_mut();
                if hcursor == 0 {
                    st.window_cursors.remove(&win_id);
                } else {
                    st.window_cursors.insert(win_id, hcursor);
                }
            });
            if hcursor != 0 {
                let _ = unsafe { (self.api.user32.set_cursor)(hcursor as Hcursor) };
            }
        }

        pub(crate) fn set_modal_waker(&self, waker: Arc<Mutex<Option<Waker>>>) {
            WND_STATE.with(|cell| cell.borrow_mut().modal_waker = Some(waker));
        }

        pub(crate) fn set_clipboard_bridge(&self, bridge: super::super::clipboard::Win32ClipboardBridge) {
            WND_STATE.with(|cell| cell.borrow_mut().clipboard = Some(bridge));
        }

        pub(crate) fn create_window(
            &self,
            win_id: u32,
            title: &str,
            style: Dword,
            ex_style: Dword,
            csd: bool,
            x: i32,
            y: i32,
            client_w: i32,
            client_h: i32,
            owner_hwnd: usize,
        ) -> Result<usize, ToolkitError> {
            let mut rect = Rect { left: 0, top: 0, right: client_w.max(1), bottom: client_h.max(1) };
            if !csd {
                let _ = unsafe { (self.api.user32.adjust_window_rect_ex)(&mut rect, style, 0, ex_style) };
            }
            let title_wide = encode_wide(title);
            let hwnd = unsafe {
                (self.api.user32.create_window_ex_w)(
                    ex_style,
                    self.class_wide.as_ptr(),
                    title_wide.as_ptr(),
                    style,
                    x,
                    y,
                    rect.width().max(1),
                    rect.height().max(1),
                    owner_hwnd as Hwnd,
                    ptr::null_mut(),
                    self.hinstance,
                    ptr::null_mut(),
                )
            };
            if hwnd.is_null() {
                let code = unsafe { (self.api.kernel32.get_last_error)() };
                return Err(ToolkitError::message(
                    ErrorDomain::Native,
                    ErrorKind::Native,
                    format!("win32: CreateWindowExW failed (error {code})"),
                ));
            }
            WND_STATE.with(|cell| {
                cell.borrow_mut().hwnd_to_id.insert(hwnd as usize, win_id);
            });
            Ok(hwnd as usize)
        }

        pub(crate) fn destroy_window(&self, hwnd: usize) {
            if hwnd == 0 { return; }
            WND_STATE.with(|cell| {
                let mut st = cell.borrow_mut();
                st.mouse_tracked.remove(&hwnd);
                if let Some(id) = st.hwnd_to_id.remove(&hwnd) {
                    st.constraints.remove(&id);
                    st.window_cursors.remove(&id);
                    st.window_chrome.remove(&id);
                    st.fullscreen_windows.remove(&id);
                }
            });
            let _ = unsafe { (self.api.user32.destroy_window)(hwnd as Hwnd) };
        }

        pub(crate) fn show_window(&self, hwnd: usize, cmd: i32) {
            if hwnd != 0 {
                let _ = unsafe { (self.api.user32.show_window)(hwnd as Hwnd, cmd) };
            }
        }

        pub(crate) fn set_title(&self, hwnd: usize, title: &str) {
            if hwnd == 0 { return; }
            let wide = encode_wide(title);
            let _ = unsafe { (self.api.user32.set_window_text_w)(hwnd as Hwnd, wide.as_ptr()) };
        }

        pub(crate) fn set_geometry(
            &self,
            hwnd: usize,
            style: Dword,
            ex_style: Dword,
            csd: bool,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
        ) {
            if hwnd == 0 { return; }
            let mut rect = Rect { left: 0, top: 0, right: w.max(1), bottom: h.max(1) };
            if !csd {
                let _ = unsafe { (self.api.user32.adjust_window_rect_ex)(&mut rect, style, 0, ex_style) };
            }
            let _ = unsafe {
                (self.api.user32.set_window_pos)(
                    hwnd as Hwnd,
                    ptr::null_mut(),
                    x,
                    y,
                    rect.width().max(1),
                    rect.height().max(1),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }

        pub(crate) fn set_focus(&self, hwnd: usize) {
            if hwnd != 0 {
                let _ = unsafe { (self.api.user32.set_focus)(hwnd as Hwnd) };
            }
        }

        pub(crate) fn set_constraints(&self, win_id: u32, constraints: Win32SizeConstraints) {
            WND_STATE.with(|cell| {
                cell.borrow_mut().constraints.insert(win_id, constraints);
            });
        }

        pub(crate) fn set_window_chrome(
            &self,
            win_id: u32,
            hwnd: usize,
            chrome: super::super::chrome::Win32ChromeConfig,
            is_popup: bool,
            maximized: bool,
            fullscreen: bool,
        ) {
            WND_STATE.with(|cell| {
                let mut st = cell.borrow_mut();
                st.window_chrome.insert(win_id, chrome.clone());
                if fullscreen {
                    st.fullscreen_windows.insert(win_id);
                } else {
                    st.fullscreen_windows.remove(&win_id);
                }
            });
            if hwnd != 0 {
                super::super::chrome::apply_window_dwm_chrome(
                    hwnd,
                    &chrome,
                    is_popup,
                    maximized,
                    fullscreen,
                );
                let _ = unsafe {
                    (self.api.user32.set_window_pos)(
                        hwnd as Hwnd,
                        ptr::null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    )
                };
            }
        }

        pub(crate) fn set_window_styles(&self, hwnd: usize, style: Dword, ex_style: Dword) {
            if hwnd == 0 {
                return;
            }
            let _ = unsafe { (self.api.user32.set_window_long_ptr_w)(hwnd as Hwnd, GWL_STYLE, style as isize) };
            let _ = unsafe { (self.api.user32.set_window_long_ptr_w)(hwnd as Hwnd, GWL_EXSTYLE, ex_style as isize) };
            let _ = unsafe {
                (self.api.user32.set_window_pos)(
                    hwnd as Hwnd,
                    ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                )
            };
        }

        pub(crate) fn begin_native_move(&self, hwnd: usize) -> bool {
            if hwnd == 0 {
                return false;
            }
            let _ = unsafe { (self.api.user32.release_capture)() };
            unsafe { (self.api.user32.post_message_w)(hwnd as Hwnd, WM_SYSCOMMAND, SC_MOVE | 0x0002, 0) != 0 }
        }

        pub(crate) fn begin_native_resize(&self, hwnd: usize, ht_edge: Lresult) -> bool {
            if hwnd == 0 {
                return false;
            }
            let _ = unsafe { (self.api.user32.release_capture)() };
            unsafe { (self.api.user32.post_message_w)(hwnd as Hwnd, WM_NCLBUTTONDOWN, ht_edge as Wparam, 0) != 0 }
        }

        pub(crate) fn show_native_window_menu(&self, hwnd: usize, screen_x: i32, screen_y: i32) -> bool {
            if hwnd == 0 {
                return false;
            }
            let h = hwnd as Hwnd;
            let hmenu = unsafe { (self.api.user32.get_system_menu)(h, 0) };
            if hmenu.is_null() {
                return false;
            }
            let zoomed = unsafe { (self.api.user32.is_zoomed)(h) } != 0;
            let _ = unsafe {
                (self.api.user32.enable_menu_item)(
                    hmenu,
                    SC_RESTORE as Uint,
                    MF_BYCOMMAND | if zoomed { MF_ENABLED } else { MF_GRAYED },
                )
            };
            let _ = unsafe {
                (self.api.user32.enable_menu_item)(
                    hmenu,
                    SC_MAXIMIZE as Uint,
                    MF_BYCOMMAND | if zoomed { MF_GRAYED } else { MF_ENABLED },
                )
            };
            let cmd = unsafe {
                (self.api.user32.track_popup_menu)(
                    hmenu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    screen_x,
                    screen_y,
                    0,
                    h,
                    ptr::null(),
                )
            };
            if cmd > 0 {
                let _ = unsafe { (self.api.user32.post_message_w)(h, WM_SYSCOMMAND, cmd as Wparam, 0) };
            }
            true
        }

        pub(crate) fn pump_messages(&self) -> Vec<Win32Event> {
            let mut msg: Msg = unsafe { std::mem::zeroed() };
            let mut guard = 0usize;
            while guard < 256
                && unsafe { (self.api.user32.peek_message_w)(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0
            {
                let _ = unsafe { (self.api.user32.translate_message)(&msg) };
                let _ = unsafe { (self.api.user32.dispatch_message_w)(&msg) };
                guard += 1;
            }
            WND_STATE.with(|cell| cell.borrow_mut().events.drain(..).collect())
        }

        pub(crate) fn wait_for_messages(&self, timeout_ms: Dword) {
            let handle = self.wake.raw_handle();
            let _ = unsafe {
                (self.api.user32.msg_wait_for_multiple_objects_ex)(
                    1,
                    &handle,
                    timeout_ms,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            self.wake.reset();
        }
    }

    /// Top-down 32-bit BGRA `CreateDIBSection` + memory DC for partial-damage GDI presentation.
    pub(crate) struct Win32DibSurface {
        get_dc: unsafe extern "system" fn(Hwnd) -> Hdc,
        release_dc: unsafe extern "system" fn(Hwnd, Hdc) -> i32,
        update_layered_window: Option<
            unsafe extern "system" fn(
                Hwnd, Hdc, *const Point, *const Size, Hdc, *const Point, ColorRef,
                *const BlendFunction, Dword,
            ) -> Bool32,
        >,
        create_compatible_dc: unsafe extern "system" fn(Hdc) -> Hdc,
        delete_dc: unsafe extern "system" fn(Hdc) -> Bool32,
        select_object: unsafe extern "system" fn(Hdc, Handle) -> Handle,
        delete_object: unsafe extern "system" fn(Handle) -> Bool32,
        create_dib_section: unsafe extern "system" fn(
            Hdc, *const BitmapInfo, Uint, *mut *mut c_void, Handle, Dword,
        ) -> Hbitmap,
        bit_blt: unsafe extern "system" fn(
            Hdc, i32, i32, i32, i32, Hdc, i32, i32, Dword,
        ) -> Bool32,
        gdi_flush: unsafe extern "system" fn() -> Bool32,
        mem_dc: Hdc,
        hbitmap: Hbitmap,
        old_obj: Handle,
        bits: *mut u8,
        width: u32,
        height: u32,
    }

    impl Win32DibSurface {
        pub(crate) fn new(api: &Win32Api) -> Self {
            Self {
                get_dc: api.user32.get_dc,
                release_dc: api.user32.release_dc,
                update_layered_window: api.user32.update_layered_window,
                create_compatible_dc: api.gdi32.create_compatible_dc,
                delete_dc: api.gdi32.delete_dc,
                select_object: api.gdi32.select_object,
                delete_object: api.gdi32.delete_object,
                create_dib_section: api.gdi32.create_dib_section,
                bit_blt: api.gdi32.bit_blt,
                gdi_flush: api.gdi32.gdi_flush,
                mem_dc: ptr::null_mut(),
                hbitmap: ptr::null_mut(),
                old_obj: ptr::null_mut(),
                bits: ptr::null_mut(),
                width: 0,
                height: 0,
            }
        }

        fn release_resources(&mut self) {
            unsafe {
                if !self.mem_dc.is_null() && !self.old_obj.is_null() {
                    let _ = (self.select_object)(self.mem_dc, self.old_obj);
                    self.old_obj = ptr::null_mut();
                }
                if !self.hbitmap.is_null() {
                    let _ = (self.delete_object)(self.hbitmap);
                    self.hbitmap = ptr::null_mut();
                }
                if !self.mem_dc.is_null() {
                    let _ = (self.delete_dc)(self.mem_dc);
                    self.mem_dc = ptr::null_mut();
                }
            }
            self.bits = ptr::null_mut();
            self.width = 0;
            self.height = 0;
        }

        pub(crate) fn ensure_size(&mut self, width: u32, height: u32) -> bool {
            let (w, h) = (width.max(1), height.max(1));
            if self.width == w && self.height == h && !self.mem_dc.is_null() && !self.bits.is_null() {
                return true;
            }
            self.release_resources();
            let screen_dc = unsafe { (self.get_dc)(ptr::null_mut()) };
            let mem_dc = unsafe { (self.create_compatible_dc)(screen_dc) };
            if !screen_dc.is_null() {
                let _ = unsafe { (self.release_dc)(ptr::null_mut(), screen_dc) };
            }
            if mem_dc.is_null() {
                return false;
            }
            let bmi = BitmapInfo {
                bmi_header: BitmapInfoHeader {
                    bi_size: size_of::<BitmapInfoHeader>() as Dword,
                    bi_width: w as Long,
                    bi_height: -(h as Long), // top-down DIB
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: BI_RGB,
                    bi_size_image: 0,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                bmi_colors: [RgbQuad::default()],
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let hbm = unsafe {
                (self.create_dib_section)(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0)
            };
            if hbm.is_null() || bits.is_null() {
                let _ = unsafe { (self.delete_dc)(mem_dc) };
                return false;
            }
            let old_obj = unsafe { (self.select_object)(mem_dc, hbm) };
            self.mem_dc = mem_dc;
            self.hbitmap = hbm;
            self.old_obj = old_obj;
            self.bits = bits as *mut u8;
            self.width = w;
            self.height = h;
            true
        }

        pub(crate) fn copy_bgra_rect(
            &mut self,
            src_bgra: &[u8],
            src_stride_px: u32,
            x: u32,
            y: u32,
            w: u32,
            h: u32,
        ) {
            if self.bits.is_null() || w == 0 || h == 0 {
                return;
            }
            let dst_stride = (self.width as usize) * 4;
            let src_stride = (src_stride_px as usize) * 4;
            let row_bytes = (w as usize) * 4;
            let max_bytes = (self.width as usize) * (self.height as usize) * 4;
            for row in 0..(h as usize) {
                let yy = (y as usize) + row;
                let s_off = yy * src_stride + (x as usize) * 4;
                let d_off = yy * dst_stride + (x as usize) * 4;
                if s_off + row_bytes > src_bgra.len() || d_off + row_bytes > max_bytes {
                    break;
                }
                unsafe {
                    ptr::copy_nonoverlapping(src_bgra.as_ptr().add(s_off), self.bits.add(d_off), row_bytes);
                }
            }
        }

        pub(crate) fn bit_blt_rect(&self, hwnd: usize, x: i32, y: i32, w: i32, h: i32) {
            if hwnd == 0 || self.mem_dc.is_null() || w <= 0 || h <= 0 {
                return;
            }
            let win_dc = unsafe { (self.get_dc)(hwnd as Hwnd) };
            if win_dc.is_null() {
                return;
            }
            let _ = unsafe { (self.bit_blt)(win_dc, x, y, w, h, self.mem_dc, x, y, SRCCOPY) };
            let _ = unsafe { (self.gdi_flush)() };
            let _ = unsafe { (self.release_dc)(hwnd as Hwnd, win_dc) };
        }

        pub(crate) fn update_layered(&self, hwnd: usize, x: i32, y: i32) {
            if hwnd == 0 || self.mem_dc.is_null() {
                return;
            }
            let Some(ulw) = self.update_layered_window else {
                self.bit_blt_rect(hwnd, 0, 0, self.width as i32, self.height as i32);
                return;
            };
            let pt_dst = Point { x, y };
            let size = Size { cx: self.width as Long, cy: self.height as Long };
            let pt_src = Point { x: 0, y: 0 };
            let blend = BlendFunction {
                blend_op: AC_SRC_OVER,
                blend_flags: 0,
                source_constant_alpha: 255,
                alpha_format: AC_SRC_ALPHA,
            };
            let _ = unsafe {
                ulw(
                    hwnd as Hwnd,
                    ptr::null_mut(),
                    &pt_dst,
                    &size,
                    self.mem_dc,
                    &pt_src,
                    0,
                    &blend,
                    ULW_ALPHA,
                )
            };
        }
    }

    impl Drop for Win32DibSurface {
        fn drop(&mut self) {
            self.release_resources();
        }
    }

    impl Drop for Win32Host {
        fn drop(&mut self) {
            let _ = unsafe { (self.api.user32.unregister_class_w)(self.class_wide.as_ptr(), self.hinstance) };
            WND_STATE.with(|cell| {
                let mut st = cell.borrow_mut();
                st.hwnd_to_id.clear();
                st.mouse_tracked.clear();
                st.constraints.clear();
                st.window_cursors.clear();
                st.window_chrome.clear();
                st.fullscreen_windows.clear();
                st.events.clear();
                st.modal_waker = None;
                st.clipboard = None;
            });
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) use dynamic::{
    Win32Api, Win32DibSurface, Win32Host, Win32WakeHandle, enumerate_windows_registry_fonts,
    user_default_locale_name,
};

#[cfg(not(target_os = "windows"))]
#[derive(Clone, Default)]
pub(crate) struct Win32WakeHandle;

#[cfg(not(target_os = "windows"))]
impl Win32WakeHandle {
    pub(crate) fn signal(&self) {}
}


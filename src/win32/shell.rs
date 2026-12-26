//! Native Windows Shell launcher (`ShellExecuteW`) and COM Common Item Dialogs
//! (`IFileOpenDialog` / `IFileSaveDialog`).
//!
//! Dynamically loads `shell32.dll` and `ole32.dll` via `libloading` with zero extra
//! Cargo dependencies. All `unsafe` Win32/COM calls are isolated inside
//! `#[cfg(target_os = "windows")] mod native_shell`.

#![deny(unsafe_code)]
#![allow(dead_code)]

use super::ffi::encode_wide;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::mem::size_of;
use std::path::PathBuf;

// `ShellExecuteW` error return codes (values <= 32 indicate failure).
pub(crate) const SE_ERR_FNF: usize = 2;
pub(crate) const SE_ERR_PNF: usize = 3;
pub(crate) const SE_ERR_ACCESSDENIED: usize = 5;
pub(crate) const SE_ERR_OOM: usize = 8;
pub(crate) const ERROR_BAD_FORMAT: usize = 11;
pub(crate) const SE_ERR_SHARE: usize = 26;
pub(crate) const SE_ERR_ASSOCINCOMPLETE: usize = 27;
pub(crate) const SE_ERR_DDETIMEOUT: usize = 28;
pub(crate) const SE_ERR_DDEFAIL: usize = 29;
pub(crate) const SE_ERR_DDEBUSY: usize = 30;
pub(crate) const SE_ERR_NOASSOC: usize = 31;
pub(crate) const SE_ERR_DLLNOTFOUND: usize = 32;

// Common Item Dialog option flags (`FILEOPENDIALOGOPTIONS`, `shobjidl_core.h`).
pub(crate) const FOS_OVERWRITEPROMPT: u32 = 0x0000_0002;
pub(crate) const FOS_PICKFOLDERS: u32 = 0x0000_0020;
pub(crate) const FOS_FORCEFILESYSTEM: u32 = 0x0000_0040;
pub(crate) const FOS_ALLOWMULTISELECT: u32 = 0x0000_0200;

/// `SIGDN_FILESYSPATH` (`shobjidl_core.h`).
pub(crate) const SIGDN_FILESYSPATH: u32 = 0x8005_8000;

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

/// `CLSID_FileOpenDialog` (`{DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7}`).
pub(crate) const CLSID_FILE_OPEN_DIALOG: Guid = Guid {
    data1: 0xDC1C_5A9C,
    data2: 0xE88A,
    data3: 0x4DDE,
    data4: [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7],
};

/// `CLSID_FileSaveDialog` (`{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}`).
pub(crate) const CLSID_FILE_SAVE_DIALOG: Guid = Guid {
    data1: 0xC0B4_E2F3,
    data2: 0xBA21,
    data3: 0x4773,
    data4: [0x8D, 0xBA, 0x33, 0x5E, 0xC9, 0x46, 0xEB, 0x8B],
};

/// `IID_IFileOpenDialog` (`{D57C7288-D4AD-4768-BE02-9D969532D960}`).
pub(crate) const IID_IFILE_OPEN_DIALOG: Guid = Guid {
    data1: 0xD57C_7288,
    data2: 0xD4AD,
    data3: 0x4768,
    data4: [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60],
};

/// `IID_IFileSaveDialog` (`{84BCCD23-5FDE-4CDB-AEA4-AF64B83D78AB}`).
pub(crate) const IID_IFILE_SAVE_DIALOG: Guid = Guid {
    data1: 0x84BC_CD23,
    data2: 0x5FDE,
    data3: 0x4CDB,
    data4: [0xAE, 0xA4, 0xAF, 0x64, 0xB8, 0x3D, 0x78, 0xAB],
};

/// Selection mode for native Windows Common Item Dialogs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Win32FileDialogMode {
    OpenFile,
    OpenMultiple,
    SelectFolder,
    SaveFile,
}

/// File type filter pair (`name` = display label, `pattern` = semicolon-delimited glob spec).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Win32FileFilter {
    pub name: String,
    pub pattern: String,
}

/// Cross-platform request describing a native Windows file open/save/folder dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Win32FileDialogRequest {
    pub owner_hwnd: usize,
    pub mode: Win32FileDialogMode,
    pub title: Option<String>,
    pub default_name: Option<String>,
    pub filters: Vec<Win32FileFilter>,
}

/// UTF-16 NUL-terminated filter buffers corresponding to one `COMDLG_FILTERSPEC` entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct EncodedFileFilterSpec {
    pub name_wide: Vec<u16>,
    pub spec_wide: Vec<u16>,
}

fn shell_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, kind, msg)
}

#[cfg(target_os = "windows")]
fn shell_msg(kind: ErrorKind, msg: impl Into<String>) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Native, kind, msg)
}

fn percent_decode_strict(input: &str) -> Result<String, ToolkitError> {
    let hex_val = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0usize;
    while i < raw.len() {
        if raw[i] == b'%' {
            if i + 2 >= raw.len() {
                return Err(shell_err(ErrorKind::InvalidText, "win32 shell: truncated percent-encoding"));
            }
            let (Some(hi), Some(lo)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2])) else {
                return Err(shell_err(ErrorKind::InvalidText, "win32 shell: invalid percent-encoding"));
            };
            let byte = (hi << 4) | lo;
            if byte == 0 {
                return Err(shell_err(ErrorKind::InvalidText, "win32 shell: NUL byte in file URI"));
            }
            out.push(byte);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(out)
        .map_err(|_| shell_err(ErrorKind::InvalidText, "win32 shell: non-UTF-8 file URI"))?;
    if decoded.chars().any(char::is_control) {
        return Err(shell_err(ErrorKind::InvalidText, "win32 shell: control character in file URI"));
    }
    Ok(decoded)
}

fn decode_file_uri_to_windows_path(uri: &str) -> Result<String, ToolkitError> {
    let after_scheme = uri
        .get(7..)
        .ok_or_else(|| shell_err(ErrorKind::InvalidText, "win32 shell: malformed file URI"))?;
    // Strip optional query/fragment component.
    let without_frag = after_scheme.split(['?', '#']).next().unwrap_or(after_scheme);
    let (authority, path_part) = if let Some(after_slash) = without_frag.strip_prefix('/') {
        ("", after_slash)
    } else if let Some((host, tail)) = without_frag.split_once('/') {
        if host.eq_ignore_ascii_case("localhost") {
            ("", tail)
        } else {
            (host, tail)
        }
    } else {
        return Err(shell_err(ErrorKind::InvalidText, "win32 shell: incomplete file URI path"));
    };

    let decoded_path = percent_decode_strict(path_part)?;
    if !authority.is_empty() {
        let decoded_host = percent_decode_strict(authority)?;
        if decoded_host.is_empty() || decoded_path.is_empty() {
            return Err(shell_err(ErrorKind::InvalidText, "win32 shell: invalid UNC file URI"));
        }
        let win_tail = decoded_path.replace('/', "\\");
        return Ok(format!(r"\\{decoded_host}\{win_tail}"));
    }

    let stripped = decoded_path.strip_prefix('/').unwrap_or(&decoded_path);
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && (bytes[1] == b':' || bytes[1] == b'|') {
        let mut win = String::with_capacity(stripped.len());
        win.push(bytes[0] as char);
        win.push(':');
        win.push_str(&stripped[2..].replace('/', "\\"));
        return Ok(win);
    }
    if stripped.is_empty() {
        return Err(shell_err(ErrorKind::InvalidText, "win32 shell: empty file URI path"));
    }
    Ok(format!("/{}", stripped))
}

/// Validates and normalizes a URI or filesystem path for `ShellExecuteW`.
///
/// Rejects empty strings, NULs, and control characters; converts RFC 8089 `file://` URIs
/// (drive paths and UNC shares) to native Windows paths while preserving `http://`,
/// `https://`, `mailto:`, custom schemes, and Windows filesystem paths.
pub(crate) fn normalize_shell_target(uri: &str) -> Result<String, ToolkitError> {
    if uri.contains('\0') || uri.chars().any(char::is_control) {
        return Err(shell_err(ErrorKind::InvalidText, "win32 shell: control character in target"));
    }
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return Err(shell_err(ErrorKind::InvalidText, "win32 shell: empty target"));
    }
    if trimmed.as_bytes().get(..7).is_some_and(|p| p.eq_ignore_ascii_case(b"file://")) {
        return decode_file_uri_to_windows_path(trimmed);
    }
    Ok(trimmed.to_owned())
}

/// Maps a Windows `ShellExecuteW` error return value (`<= 32`) into a HexTk [`ErrorKind`].
pub(crate) const fn shell_execute_error_kind(code: usize) -> ErrorKind {
    match code {
        0 | SE_ERR_OOM | SE_ERR_DDETIMEOUT => ErrorKind::Unavailable,
        SE_ERR_FNF | SE_ERR_PNF | SE_ERR_DLLNOTFOUND => ErrorKind::NotFound,
        SE_ERR_ACCESSDENIED => ErrorKind::PermissionDenied,
        ERROR_BAD_FORMAT => ErrorKind::InvalidArgument,
        SE_ERR_SHARE | SE_ERR_DDEBUSY => ErrorKind::Busy,
        SE_ERR_NOASSOC | SE_ERR_ASSOCINCOMPLETE => ErrorKind::Unsupported,
        _ => ErrorKind::Native,
    }
}

/// Computes `FILEOPENDIALOGOPTIONS` bitflags for a [`Win32FileDialogMode`].
pub(crate) const fn compute_file_dialog_options(mode: Win32FileDialogMode) -> u32 {
    match mode {
        Win32FileDialogMode::OpenFile => FOS_FORCEFILESYSTEM,
        Win32FileDialogMode::OpenMultiple => FOS_FORCEFILESYSTEM | FOS_ALLOWMULTISELECT,
        Win32FileDialogMode::SelectFolder => FOS_FORCEFILESYSTEM | FOS_PICKFOLDERS,
        Win32FileDialogMode::SaveFile => FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT,
    }
}

/// Encodes [`Win32FileFilter`] items into NUL-terminated UTF-16 pairs suitable for
/// `IFileDialog::SetFileTypes` (`COMDLG_FILTERSPEC`).
pub(crate) fn encode_file_filter_specs(filters: &[Win32FileFilter]) -> Vec<EncodedFileFilterSpec> {
    filters
        .iter()
        .map(|f| {
            let name = if f.name.trim().is_empty() { "All Files" } else { f.name.trim() };
            let raw_spec = f.pattern.trim();
            let normalized_spec = if raw_spec.is_empty() {
                "*.*".to_owned()
            } else {
                raw_spec
                    .split([';', ','])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(";")
            };
            let final_spec = if normalized_spec.is_empty() { "*.*" } else { &normalized_spec };
            EncodedFileFilterSpec {
                name_wide: encode_wide(name),
                spec_wide: encode_wide(final_spec),
            }
        })
        .collect()
}

/// Opens a URI or file with the default Windows handler via `shell32.dll` `ShellExecuteW`.
pub(crate) fn open_uri_native(uri: &str, owner_hwnd: usize) -> Result<(), ToolkitError> {
    let target = normalize_shell_target(uri)?;
    #[cfg(target_os = "windows")]
    {
        native_shell::shell_execute_open(&target, owner_hwnd)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (target, owner_hwnd);
        Err(shell_err(ErrorKind::Unavailable, "win32 shell: unavailable on non-Windows platform"))
    }
}

/// Displays a native Windows Common Item Dialog (`IFileOpenDialog` / `IFileSaveDialog`).
///
/// Returns `Ok(None)` when the user cancels, `Ok(Some(paths))` when confirmed, and
/// `Err(ErrorKind::Unavailable)` on non-Windows platforms.
pub(crate) fn show_native_file_dialog(
    req: &Win32FileDialogRequest,
) -> Result<Option<Vec<PathBuf>>, ToolkitError> {
    #[cfg(target_os = "windows")]
    {
        native_shell::show_file_dialog(req)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = req;
        Err(ToolkitError::new(
            ErrorDomain::Dialog,
            ErrorKind::Unavailable,
            "win32 shell: native file dialog unavailable on non-Windows platform",
        ))
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod native_shell {
    use super::super::ffi::{Hinstance, Hresult, Hwnd, SW_SHOWNORMAL, decode_wide, encode_wide};
    use super::{
        CLSID_FILE_OPEN_DIALOG, CLSID_FILE_SAVE_DIALOG, Guid, IID_IFILE_OPEN_DIALOG,
        IID_IFILE_SAVE_DIALOG, SIGDN_FILESYSPATH, Win32FileDialogMode, Win32FileDialogRequest,
        compute_file_dialog_options, encode_file_filter_specs, shell_execute_error_kind, shell_msg,
    };
    use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
    use libloading::Library;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::ptr;

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const S_OK: Hresult = 0;
    const S_FALSE: Hresult = 1;
    const RPC_E_CHANGED_MODE: Hresult = 0x8001_0106u32 as i32;
    const HRESULT_ERROR_CANCELLED: Hresult = 0x8007_04C7u32 as i32;

    #[repr(C)]
    struct ComDlgFilterSpec {
        psz_name: *const u16,
        psz_spec: *const u16,
    }

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    struct IModalWindowVtbl {
        base: IUnknownVtbl,
        show: unsafe extern "system" fn(*mut c_void, Hwnd) -> Hresult,
    }

    #[repr(C)]
    struct IFileDialogVtbl {
        base: IModalWindowVtbl,
        set_file_types:
            unsafe extern "system" fn(*mut c_void, u32, *const ComDlgFilterSpec) -> Hresult,
        set_file_type_index: unsafe extern "system" fn(*mut c_void, u32) -> Hresult,
        get_file_type_index: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult,
        advise: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> Hresult,
        unadvise: unsafe extern "system" fn(*mut c_void, u32) -> Hresult,
        set_options: unsafe extern "system" fn(*mut c_void, u32) -> Hresult,
        get_options: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult,
        set_default_folder: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult,
        set_folder: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult,
        get_folder: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
        get_current_selection: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
        set_file_name: unsafe extern "system" fn(*mut c_void, *const u16) -> Hresult,
        get_file_name: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> Hresult,
        set_title: unsafe extern "system" fn(*mut c_void, *const u16) -> Hresult,
        set_ok_button_label: unsafe extern "system" fn(*mut c_void, *const u16) -> Hresult,
        set_file_name_label: unsafe extern "system" fn(*mut c_void, *const u16) -> Hresult,
        get_result: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
        add_place: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) -> Hresult,
        set_default_extension: unsafe extern "system" fn(*mut c_void, *const u16) -> Hresult,
        close: unsafe extern "system" fn(*mut c_void, Hresult) -> Hresult,
        set_client_guid: unsafe extern "system" fn(*mut c_void, *const Guid) -> Hresult,
        clear_client_data: unsafe extern "system" fn(*mut c_void) -> Hresult,
        set_filter: unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult,
    }

    #[repr(C)]
    struct IFileOpenDialogVtbl {
        base: IFileDialogVtbl,
        get_results: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
        get_selected_items: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
    }

    #[repr(C)]
    struct IShellItemVtbl {
        base: IUnknownVtbl,
        bind_to_handler: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const Guid,
            *const Guid,
            *mut *mut c_void,
        ) -> Hresult,
        get_parent: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
        get_display_name: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> Hresult,
        get_attributes: unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> Hresult,
        compare: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut i32) -> Hresult,
    }

    #[repr(C)]
    struct IShellItemArrayVtbl {
        base: IUnknownVtbl,
        bind_to_handler: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const Guid,
            *const Guid,
            *mut *mut c_void,
        ) -> Hresult,
        get_property_store:
            unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> Hresult,
        get_property_description_list: unsafe extern "system" fn(
            *mut c_void,
            *const c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> Hresult,
        get_attributes: unsafe extern "system" fn(*mut c_void, u32, u32, *mut u32) -> Hresult,
        get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hresult,
        get_item_at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hresult,
        enum_items: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        fn new(ptr: *mut c_void) -> Option<Self> {
            (!ptr.is_null()).then_some(Self(ptr))
        }

        fn raw(&self) -> *mut c_void {
            self.0
        }

        unsafe fn vtbl<V>(&self) -> &V {
            unsafe { &**(self.0 as *const *const V) }
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let vtbl = &**(self.0 as *const *const IUnknownVtbl);
                    let _ = (vtbl.release)(self.0);
                }
            }
        }
    }

    pub(crate) fn shell_execute_open(target: &str, owner_hwnd: usize) -> Result<(), ToolkitError> {
        let shell32 = unsafe { Library::new("shell32.dll") }.map_err(|e| {
            shell_msg(ErrorKind::Unavailable, format!("win32 shell: failed to load shell32.dll: {e}"))
        })?;
        let shell_execute_w: unsafe extern "system" fn(
            Hwnd,
            *const u16,
            *const u16,
            *const u16,
            *const u16,
            i32,
        ) -> Hinstance = unsafe {
            *shell32.get(b"ShellExecuteW\0").map_err(|e| {
                shell_msg(ErrorKind::NotFound, format!("win32 shell: ShellExecuteW missing: {e}"))
            })?
        };
        let verb = encode_wide("open");
        let file = encode_wide(target);
        let result = unsafe {
            shell_execute_w(
                owner_hwnd as Hwnd,
                verb.as_ptr(),
                file.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        let code = result as usize;
        if code > 32 {
            Ok(())
        } else {
            Err(shell_msg(
                shell_execute_error_kind(code),
                format!("win32 shell: ShellExecuteW failed with code {code}"),
            ))
        }
    }

    fn dialog_err(kind: ErrorKind, msg: impl Into<String>) -> ToolkitError {
        ToolkitError::message(ErrorDomain::Dialog, kind, msg)
    }

    unsafe fn shell_item_to_path(
        item: &ComPtr,
        co_task_mem_free: unsafe extern "system" fn(*mut c_void),
    ) -> Result<PathBuf, ToolkitError> {
        let mut raw_name: *mut u16 = ptr::null_mut();
        let hr = unsafe {
            let vtbl = item.vtbl::<IShellItemVtbl>();
            (vtbl.get_display_name)(item.raw(), SIGDN_FILESYSPATH, &mut raw_name)
        };
        if hr < 0 || raw_name.is_null() {
            return Err(dialog_err(
                ErrorKind::Native,
                format!("win32 shell: IShellItem::GetDisplayName failed (HRESULT=0x{:08x})", hr as u32),
            ));
        }
        let mut len = 0usize;
        unsafe {
            while *raw_name.add(len) != 0 && len < 32_768 {
                len += 1;
            }
            let text = decode_wide(std::slice::from_raw_parts(raw_name, len));
            co_task_mem_free(raw_name.cast());
            Ok(PathBuf::from(text))
        }
    }

    struct ComStaGuard {
        co_uninitialize: unsafe extern "system" fn(),
        should_uninit: bool,
    }

    impl Drop for ComStaGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { (self.co_uninitialize)() };
            }
        }
    }

    pub(crate) fn show_file_dialog(
        req: &Win32FileDialogRequest,
    ) -> Result<Option<Vec<PathBuf>>, ToolkitError> {
        let ole32 = unsafe { Library::new("ole32.dll") }.map_err(|e| {
            dialog_err(ErrorKind::Unavailable, format!("win32 shell: failed to load ole32.dll: {e}"))
        })?;
        let co_initialize_ex: unsafe extern "system" fn(*mut c_void, u32) -> Hresult = unsafe {
            *ole32.get(b"CoInitializeEx\0").map_err(|e| {
                dialog_err(ErrorKind::NotFound, format!("win32 shell: CoInitializeEx missing: {e}"))
            })?
        };
        let co_uninitialize: unsafe extern "system" fn() = unsafe {
            *ole32.get(b"CoUninitialize\0").map_err(|e| {
                dialog_err(ErrorKind::NotFound, format!("win32 shell: CoUninitialize missing: {e}"))
            })?
        };
        let co_create_instance: unsafe extern "system" fn(
            *const Guid,
            *mut c_void,
            u32,
            *const Guid,
            *mut *mut c_void,
        ) -> Hresult = unsafe {
            *ole32.get(b"CoCreateInstance\0").map_err(|e| {
                dialog_err(ErrorKind::NotFound, format!("win32 shell: CoCreateInstance missing: {e}"))
            })?
        };
        let co_task_mem_free: unsafe extern "system" fn(*mut c_void) = unsafe {
            *ole32.get(b"CoTaskMemFree\0").map_err(|e| {
                dialog_err(ErrorKind::NotFound, format!("win32 shell: CoTaskMemFree missing: {e}"))
            })?
        };

        let init_hr = unsafe {
            co_initialize_ex(ptr::null_mut(), COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
        };
        let _com_guard = if init_hr == S_OK || init_hr == S_FALSE {
            ComStaGuard { co_uninitialize, should_uninit: true }
        } else if init_hr == RPC_E_CHANGED_MODE {
            ComStaGuard { co_uninitialize, should_uninit: false }
        } else {
            return Err(dialog_err(
                ErrorKind::Unavailable,
                format!("win32 shell: CoInitializeEx failed (HRESULT=0x{:08x})", init_hr as u32),
            ));
        };

        let (clsid, iid) = match req.mode {
            Win32FileDialogMode::SaveFile => (&CLSID_FILE_SAVE_DIALOG, &IID_IFILE_SAVE_DIALOG),
            Win32FileDialogMode::OpenFile
            | Win32FileDialogMode::OpenMultiple
            | Win32FileDialogMode::SelectFolder => (&CLSID_FILE_OPEN_DIALOG, &IID_IFILE_OPEN_DIALOG),
        };

        let mut dlg_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            co_create_instance(clsid, ptr::null_mut(), CLSCTX_INPROC_SERVER, iid, &mut dlg_raw)
        };
        if hr < 0 {
            return Err(dialog_err(
                ErrorKind::Unavailable,
                format!("win32 shell: CoCreateInstance(IFileDialog) failed (HRESULT=0x{:08x})", hr as u32),
            ));
        }
        let dialog = ComPtr::new(dlg_raw)
            .ok_or_else(|| dialog_err(ErrorKind::Unavailable, "win32 shell: null IFileDialog"))?;

        unsafe {
            let vtbl = dialog.vtbl::<IFileDialogVtbl>();
            let mut existing_opts: u32 = 0;
            let _ = (vtbl.get_options)(dialog.raw(), &mut existing_opts);
            let opts = existing_opts | compute_file_dialog_options(req.mode);
            let _ = (vtbl.set_options)(dialog.raw(), opts);

            if let Some(title) = &req.title {
                let w = encode_wide(title);
                let _ = (vtbl.set_title)(dialog.raw(), w.as_ptr());
            }
            if let Some(default_name) = &req.default_name {
                let w = encode_wide(default_name);
                let _ = (vtbl.set_file_name)(dialog.raw(), w.as_ptr());
            }
            if req.mode != Win32FileDialogMode::SelectFolder && !req.filters.is_empty() {
                let encoded = encode_file_filter_specs(&req.filters);
                let specs: Vec<ComDlgFilterSpec> = encoded
                    .iter()
                    .map(|e| ComDlgFilterSpec {
                        psz_name: e.name_wide.as_ptr(),
                        psz_spec: e.spec_wide.as_ptr(),
                    })
                    .collect();
                let _ = (vtbl.set_file_types)(dialog.raw(), specs.len() as u32, specs.as_ptr());
            }

            let show_hr = (vtbl.base.show)(dialog.raw(), req.owner_hwnd as Hwnd);
            if show_hr == HRESULT_ERROR_CANCELLED {
                return Ok(None);
            }
            if show_hr < 0 {
                return Err(dialog_err(
                    ErrorKind::Native,
                    format!("win32 shell: IFileDialog::Show failed (HRESULT=0x{:08x})", show_hr as u32),
                ));
            }
        }

        if req.mode == Win32FileDialogMode::OpenMultiple {
            let mut arr_raw: *mut c_void = ptr::null_mut();
            let hr = unsafe {
                let vtbl = dialog.vtbl::<IFileOpenDialogVtbl>();
                (vtbl.get_results)(dialog.raw(), &mut arr_raw)
            };
            if hr < 0 {
                return Err(dialog_err(
                    ErrorKind::Native,
                    format!("win32 shell: GetResults failed (HRESULT=0x{:08x})", hr as u32),
                ));
            }
            let array = ComPtr::new(arr_raw)
                .ok_or_else(|| dialog_err(ErrorKind::Native, "win32 shell: null IShellItemArray"))?;
            let mut count: u32 = 0;
            let hr = unsafe {
                let vtbl = array.vtbl::<IShellItemArrayVtbl>();
                (vtbl.get_count)(array.raw(), &mut count)
            };
            if hr < 0 {
                return Err(dialog_err(
                    ErrorKind::Native,
                    format!("win32 shell: IShellItemArray::GetCount failed (HRESULT=0x{:08x})", hr as u32),
                ));
            }
            let mut paths = Vec::with_capacity(count as usize);
            for idx in 0..count {
                let mut item_raw: *mut c_void = ptr::null_mut();
                let hr = unsafe {
                    let vtbl = array.vtbl::<IShellItemArrayVtbl>();
                    (vtbl.get_item_at)(array.raw(), idx, &mut item_raw)
                };
                if hr < 0 {
                    continue;
                }
                if let Some(item) = ComPtr::new(item_raw) {
                    paths.push(unsafe { shell_item_to_path(&item, co_task_mem_free)? });
                }
            }
            return Ok(Some(paths));
        }

        let mut item_raw: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            let vtbl = dialog.vtbl::<IFileDialogVtbl>();
            (vtbl.get_result)(dialog.raw(), &mut item_raw)
        };
        if hr < 0 {
            return Err(dialog_err(
                ErrorKind::Native,
                format!("win32 shell: IFileDialog::GetResult failed (HRESULT=0x{:08x})", hr as u32),
            ));
        }
        let item = ComPtr::new(item_raw)
            .ok_or_else(|| dialog_err(ErrorKind::Native, "win32 shell: null IShellItem"))?;
        let path = unsafe { shell_item_to_path(&item, co_task_mem_free)? };
        Ok(Some(vec![path]))
    }
}

#[cfg(test)]
mod tests {
    use super::super::ffi::decode_wide;
    use super::*;

    #[test]
    fn normalize_shell_target_handles_web_mailto_file_unc_and_rejects_invalid() {
        assert_eq!(
            normalize_shell_target("https://example.com/docs?q=1#top").unwrap(),
            "https://example.com/docs?q=1#top"
        );
        assert_eq!(
            normalize_shell_target("mailto:alice@example.com?subject=Hi").unwrap(),
            "mailto:alice@example.com?subject=Hi"
        );
        assert_eq!(
            normalize_shell_target("file:///C:/Users/Alice/My%20Doc.pdf").unwrap(),
            r"C:\Users\Alice\My Doc.pdf"
        );
        assert_eq!(
            normalize_shell_target("file://server/share/a.txt").unwrap(),
            r"\\server\share\a.txt"
        );
        assert_eq!(
            normalize_shell_target("file://localhost/D:/Work/file%231.txt").unwrap(),
            r"D:\Work\file#1.txt"
        );
        assert_eq!(normalize_shell_target(r"C:\Temp\demo.txt").unwrap(), r"C:\Temp\demo.txt");
        assert_eq!(normalize_shell_target("éééé/doc.pdf").unwrap(), "éééé/doc.pdf");

        assert_eq!(normalize_shell_target("").unwrap_err().kind(), ErrorKind::InvalidText);
        assert_eq!(normalize_shell_target("   ").unwrap_err().kind(), ErrorKind::InvalidText);
        assert_eq!(
            normalize_shell_target("https://bad\0host").unwrap_err().kind(),
            ErrorKind::InvalidText
        );
        assert_eq!(
            normalize_shell_target("https://bad\nhost").unwrap_err().kind(),
            ErrorKind::InvalidText
        );
        assert_eq!(
            normalize_shell_target("file:///C:/bad%00.txt").unwrap_err().kind(),
            ErrorKind::InvalidText
        );
    }

    #[test]
    fn shell_execute_error_code_classification() {
        assert_eq!(shell_execute_error_kind(SE_ERR_FNF), ErrorKind::NotFound);
        assert_eq!(shell_execute_error_kind(SE_ERR_PNF), ErrorKind::NotFound);
        assert_eq!(shell_execute_error_kind(SE_ERR_DLLNOTFOUND), ErrorKind::NotFound);
        assert_eq!(shell_execute_error_kind(SE_ERR_ACCESSDENIED), ErrorKind::PermissionDenied);
        assert_eq!(shell_execute_error_kind(SE_ERR_NOASSOC), ErrorKind::Unsupported);
        assert_eq!(shell_execute_error_kind(SE_ERR_ASSOCINCOMPLETE), ErrorKind::Unsupported);
        assert_eq!(shell_execute_error_kind(SE_ERR_SHARE), ErrorKind::Busy);
        assert_eq!(shell_execute_error_kind(SE_ERR_DDEBUSY), ErrorKind::Busy);
        assert_eq!(shell_execute_error_kind(SE_ERR_OOM), ErrorKind::Unavailable);
        assert_eq!(shell_execute_error_kind(ERROR_BAD_FORMAT), ErrorKind::InvalidArgument);
        assert_eq!(shell_execute_error_kind(SE_ERR_DDEFAIL), ErrorKind::Native);
    }

    #[test]
    fn file_dialog_request_options_and_filter_spec_encoding() {
        assert_eq!(compute_file_dialog_options(Win32FileDialogMode::OpenFile), FOS_FORCEFILESYSTEM);
        assert_eq!(
            compute_file_dialog_options(Win32FileDialogMode::OpenMultiple),
            FOS_FORCEFILESYSTEM | FOS_ALLOWMULTISELECT
        );
        assert_eq!(
            compute_file_dialog_options(Win32FileDialogMode::SelectFolder),
            FOS_FORCEFILESYSTEM | FOS_PICKFOLDERS
        );
        assert_eq!(
            compute_file_dialog_options(Win32FileDialogMode::SaveFile),
            FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT
        );

        let req = Win32FileDialogRequest {
            owner_hwnd: 0,
            mode: Win32FileDialogMode::OpenFile,
            title: Some("Open Image".to_owned()),
            default_name: None,
            filters: vec![
                Win32FileFilter { name: "Images".to_owned(), pattern: "*.png, *.jpg; *.webp".to_owned() },
                Win32FileFilter { name: "".to_owned(), pattern: "".to_owned() },
            ],
        };
        let encoded = encode_file_filter_specs(&req.filters);
        assert_eq!(encoded.len(), 2);
        assert_eq!(decode_wide(&encoded[0].name_wide), "Images");
        assert_eq!(decode_wide(&encoded[0].spec_wide), "*.png;*.jpg;*.webp");
        assert_eq!(encoded[0].name_wide.last(), Some(&0));
        assert_eq!(encoded[0].spec_wide.last(), Some(&0));
        assert_eq!(decode_wide(&encoded[1].name_wide), "All Files");
        assert_eq!(decode_wide(&encoded[1].spec_wide), "*.*");
    }
}

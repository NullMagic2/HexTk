//! Windows font directory discovery, registry font enumeration, and generic family preferences.
//!
//! Feeds discovered TTF/OTF/TTC/OTC files directly into HexTk's cross-platform
//! `SystemFontIndex` (`harfrust` + `read-fonts`) without requiring `fontconfig`.

#![deny(unsafe_code)]
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::path::{Path, PathBuf};

/// Preferred Windows sans-serif UI fonts (Windows 11 Segoe UI Variable -> Windows 10 Segoe UI -> fallbacks).
pub(crate) const WINDOWS_SANS_PREFERRED: &[&str] = &[
    "Segoe UI",
    "Segoe UI Variable",
    "Segoe UI Variable Text",
    "Arial",
    "Calibri",
    "Tahoma",
    "Verdana",
    "Microsoft Sans Serif",
];

/// Preferred Windows serif fonts.
pub(crate) const WINDOWS_SERIF_PREFERRED: &[&str] = &[
    "Georgia",
    "Times New Roman",
    "Cambria",
    "Palatino Linotype",
    "Constantia",
];

/// Preferred Windows monospace fonts.
pub(crate) const WINDOWS_MONO_PREFERRED: &[&str] = &[
    "Cascadia Mono",
    "Cascadia Code",
    "Consolas",
    "Courier New",
    "Lucida Console",
];

/// Preferred Windows Unicode / symbol / CJK / color emoji fallback families.
pub(crate) const WINDOWS_FALLBACK_PREFERRED: &[&str] = &[
    "Segoe UI Symbol",
    "Segoe UI Emoji",
    "Yu Gothic UI",
    "Microsoft YaHei UI",
    "Microsoft JhengHei UI",
    "Malgun Gothic",
    "Nirmala UI",
    "Leelawadee UI",
    "Ebrima",
    "Gadugi",
    "Arial Unicode MS",
];

/// Returns standard Windows system and per-user font directories (`%WINDIR%\Fonts`
/// and `%LOCALAPPDATA%\Microsoft\Windows\Fonts`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn windows_font_directories() -> Vec<PathBuf> {
    let windir = std::env::var_os("WINDIR").map(PathBuf::from);
    let system_root = std::env::var_os("SystemRoot").map(PathBuf::from);
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let user_profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    windows_font_directories_from(
        windir.as_deref(),
        system_root.as_deref(),
        local_app_data.as_deref(),
        user_profile.as_deref(),
    )
}

pub(crate) fn windows_font_directories_from(
    windir: Option<&Path>,
    system_root: Option<&Path>,
    local_app_data: Option<&Path>,
    user_profile: Option<&Path>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(3);
    let mut push_unique = |p: PathBuf| {
        let key = p.to_string_lossy().to_ascii_lowercase();
        if !key.is_empty()
            && !dirs
                .iter()
                .any(|d: &PathBuf| d.to_string_lossy().to_ascii_lowercase() == key)
        {
            dirs.push(p);
        }
    };

    if let Some(root) = windir.or(system_root).filter(|p| !p.as_os_str().is_empty()) {
        push_unique(root.join("Fonts"));
    } else {
        push_unique(PathBuf::from(r"C:\Windows\Fonts"));
    }

    if let Some(local) = local_app_data.filter(|p| !p.as_os_str().is_empty()) {
        push_unique(local.join("Microsoft").join("Windows").join("Fonts"));
    } else if let Some(profile) = user_profile.filter(|p| !p.as_os_str().is_empty()) {
        push_unique(
            profile
                .join("AppData")
                .join("Local")
                .join("Microsoft")
                .join("Windows")
                .join("Fonts"),
        );
    }

    dirs
}

/// Normalizes a Windows font registry value (either a bare filename like `segoeui.ttf`
/// relative to `system_fonts_dir`, or a full path like `C:\Users\...\Font.otf`) into a `PathBuf`.
pub(crate) fn resolve_registry_font_path(value: &str, system_fonts_dir: &Path) -> Option<PathBuf> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let is_windows_abs = trimmed.starts_with(r"\\")
        || (bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/'));
    let path = if is_windows_abs || Path::new(trimmed).is_absolute() {
        PathBuf::from(trimmed)
    } else {
        system_fonts_dir.join(trimmed)
    };
    Some(path)
}

/// Enumerates font file paths registered under `HKLM` and `HKCU`
/// `SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts` on Windows.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn windows_registry_font_paths() -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let system_dir = windows_font_directories()
            .into_iter()
            .next()
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\Fonts"));
        let mut out = Vec::new();
        for raw in super::ffi::enumerate_windows_registry_fonts() {
            if let Some(path) = resolve_registry_font_path(&raw, &system_dir) {
                let key = path.to_string_lossy().to_ascii_lowercase();
                if !out
                    .iter()
                    .any(|p: &PathBuf| p.to_string_lossy().to_ascii_lowercase() == key)
                {
                    out.push(path);
                }
            }
        }
        out
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// Returns the user's Windows BCP-47 locale tag in lowercase (e.g. `"pt-br"`, `"en-us"`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn windows_default_language() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        super::ffi::user_default_locale_name()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{
        WINDOWS_FALLBACK_PREFERRED, WINDOWS_MONO_PREFERRED, WINDOWS_SANS_PREFERRED,
        WINDOWS_SERIF_PREFERRED, resolve_registry_font_path, windows_font_directories_from,
    };
    use std::path::{Path, PathBuf};

    #[test]
    fn windows_font_directories_resolve_system_and_user_paths_without_duplicates() {
        let dirs = windows_font_directories_from(
            Some(Path::new(r"C:\Windows")),
            Some(Path::new(r"c:\windows")),
            Some(Path::new(r"C:\Users\Alice\AppData\Local")),
            Some(Path::new(r"C:\Users\Alice")),
        );
        assert_eq!(dirs.len(), 2);
        assert_eq!(dirs[0], PathBuf::from(r"C:\Windows").join("Fonts"));
        assert_eq!(
            dirs[1],
            PathBuf::from(r"C:\Users\Alice\AppData\Local")
                .join("Microsoft")
                .join("Windows")
                .join("Fonts")
        );

        let fallback = windows_font_directories_from(None, None, None, Some(Path::new(r"C:\Users\Bob")));
        assert_eq!(fallback.len(), 2);
        assert_eq!(fallback[0], PathBuf::from(r"C:\Windows\Fonts"));
    }

    #[test]
    fn registry_font_path_resolves_relative_and_absolute_entries() {
        let sys = Path::new(r"C:\Windows\Fonts");
        assert_eq!(
            resolve_registry_font_path("segoeui.ttf", sys),
            Some(sys.join("segoeui.ttf"))
        );
        assert_eq!(
            resolve_registry_font_path(r"C:\Users\Alice\AppData\Local\Microsoft\Windows\Fonts\Inter.otf", sys),
            Some(PathBuf::from(
                r"C:\Users\Alice\AppData\Local\Microsoft\Windows\Fonts\Inter.otf"
            ))
        );
        assert_eq!(resolve_registry_font_path("   ", sys), None);
    }

    #[test]
    fn windows_preferred_family_tables_include_core_windows_fonts() {
        assert!(WINDOWS_SANS_PREFERRED.contains(&"Segoe UI"));
        assert!(WINDOWS_SERIF_PREFERRED.contains(&"Georgia"));
        assert!(WINDOWS_MONO_PREFERRED.contains(&"Consolas"));
        assert!(WINDOWS_FALLBACK_PREFERRED.contains(&"Segoe UI Emoji"));
    }
}

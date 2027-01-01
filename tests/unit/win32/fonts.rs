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

use super::{ErrorDomain, ErrorKind, GdkBackendKind, ToolkitError, resolve_allowed_backends};

#[test]
fn backend_resolution_respects_order_and_intersection() {
    #[cfg(target_os = "linux")]
    {
        assert_eq!(resolve_allowed_backends("*", None).unwrap(), vec![GdkBackendKind::Wayland, GdkBackendKind::X11]);
        assert_eq!(resolve_allowed_backends("*", Some("x11")).unwrap(), vec![GdkBackendKind::X11]);
        assert_eq!(resolve_allowed_backends("*", Some("wayland")).unwrap(), vec![GdkBackendKind::Wayland]);
        assert_eq!(resolve_allowed_backends("*", Some("x11,wayland")).unwrap(), vec![GdkBackendKind::X11, GdkBackendKind::Wayland]);
        assert_eq!(resolve_allowed_backends("x11", Some("wayland,x11")).unwrap(), vec![GdkBackendKind::X11]);
        assert_eq!(
            resolve_allowed_backends("wayland", Some("x11")),
            Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk program: no allowed backend"))
        );
        assert_eq!(
            resolve_allowed_backends("*", Some("win32")),
            Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk program: no allowed backend"))
        );
    }
    #[cfg(target_os = "windows")]
    {
        assert_eq!(resolve_allowed_backends("*", None).unwrap(), vec![GdkBackendKind::Win32]);
        assert_eq!(resolve_allowed_backends("*", Some("win32")).unwrap(), vec![GdkBackendKind::Win32]);
        assert_eq!(resolve_allowed_backends("win32", Some("wayland,win32")).unwrap(), vec![GdkBackendKind::Win32]);
    }
    assert_eq!(GdkBackendKind::Win32.as_str(), "win32");
    assert_eq!(
        resolve_allowed_backends("*", Some("unknown")),
        Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "gdk program: no allowed backend"))
    );
}

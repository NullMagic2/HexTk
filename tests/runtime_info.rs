//! Module: hex_toolkit.tests.runtime_info
//! Purpose: Verify Hexface, desktop session, native display and version reporting.
//! Created: 2026-12-29
//! Architecture: Process isolation keeps the host environment unchanged across tests.

#![deny(unsafe_code)]

use hex_toolkit::{DisplayBackend, HEXTK_VERSION, is_hexface, session_backend};

#[test]
fn version_is_the_linked_package_version() {
    assert_eq!(HEXTK_VERSION, env!("CARGO_PKG_VERSION"));
}

#[test]
fn unrealized_window_has_no_display_backend() {
    assert_eq!(hex_toolkit::Window::new().display_backend(), None);
}

#[test]
fn desktop_session() {
    if let Ok(expected) = std::env::var("HEXTK_TEST_DESKTOP") {
        assert_eq!(is_hexface(), expected == "Hexface");
        let backend = session_backend()
            .map(DisplayBackend::as_str)
            .unwrap_or("unknown");
        assert_eq!(backend, std::env::var("HEXTK_TEST_BACKEND").unwrap());
        return;
    }

    // Rust 2024 process environment mutation is unsafe with multiple threads.
    let check = |vars: &[(&str, &str)], hexface: bool, backend: &str| {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        for name in [
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_DESKTOP",
            "DESKTOP_SESSION",
            "XDG_SESSION_TYPE",
            "WAYLAND_DISPLAY",
            "WAYLAND_SOCKET",
            "DISPLAY",
        ] {
            cmd.env_remove(name);
        }
        let child = cmd
            .args(["--exact", "desktop_session"])
            .envs(vars.iter().copied())
            .env(
                "HEXTK_TEST_DESKTOP",
                if hexface { "Hexface" } else { "other" },
            )
            .env(
                "HEXTK_TEST_BACKEND",
                if cfg!(windows) { "win32" } else { backend },
            )
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{vars:?} {}",
            String::from_utf8_lossy(&child.stdout)
        );
    };
    check(&[], false, "unknown");
    check(
        &[
            ("XDG_CURRENT_DESKTOP", "Hexface:XFCE"),
            ("XDG_SESSION_TYPE", "wayland"),
            ("DISPLAY", ":1"),
        ],
        true,
        "wayland",
    );
    check(
        &[
            ("XDG_CURRENT_DESKTOP", "ubuntu:HEXFACE"),
            ("XDG_SESSION_TYPE", "X11"),
            ("WAYLAND_DISPLAY", "wayland-1"),
        ],
        true,
        "x11",
    );
    check(
        &[
            ("XDG_CURRENT_DESKTOP", "NotHexface"),
            ("XDG_SESSION_DESKTOP", "Hexface"),
            ("XDG_SESSION_TYPE", "tty"),
        ],
        false,
        "unknown",
    );
    check(
        &[
            ("XDG_CURRENT_DESKTOP", ""),
            ("XDG_SESSION_DESKTOP", "Hexface"),
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("DISPLAY", ":0"),
        ],
        true,
        "wayland",
    );
    check(
        &[("DESKTOP_SESSION", "hextk-xfce"), ("DISPLAY", ":0")],
        true,
        "x11",
    );
    check(
        &[("XDG_CURRENT_DESKTOP", "XFCE"), ("DISPLAY", "")],
        false,
        "unknown",
    );
    check(&[("WAYLAND_SOCKET", "3")], false, "wayland");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "run with XDG_SESSION_TYPE=wayland and GDK_BACKEND=x11 or wayland under a test display"]
fn native_connection_in_wayland_session() {
    use hex_toolkit::application::ApplicationRuntime;
    use hex_toolkit::toolkit_init::GtkInitialization;
    use std::time::Duration;

    let expected = match std::env::var("GDK_BACKEND").as_deref() {
        Ok("wayland") => DisplayBackend::Wayland,
        Ok("x11") => DisplayBackend::X11,
        _ => panic!("choose a test backend"),
    };
    let manager = hex_toolkit::GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let init = GtkInitialization::new(&runtime);
    let mut args = vec!["runtime-info".into()];
    let ready = runtime
        .context()
        .wait_future(init.init_check(&mut args), Duration::from_secs(5))
        .unwrap();
    assert!(ready);
    assert_eq!(session_backend(), Some(DisplayBackend::Wayland));
    let display = manager.get_default_display().unwrap();
    assert_eq!(display.backend(), expected);
    assert_eq!(display.is_wayland(), expected == DisplayBackend::Wayland);
    let window = hex_toolkit::Window::with_environment(&runtime.window_environment()).unwrap();
    window.set_accept_focus(false);
    window.widget().show().unwrap();
    let start = std::time::Instant::now();
    while !window.widget().get_mapped() {
        assert!(start.elapsed() < Duration::from_secs(5));
        runtime.main_loop().main_iteration_do(false).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(window.display_backend(), Some(expected));
    window.widget().destroy();
}

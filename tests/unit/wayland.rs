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

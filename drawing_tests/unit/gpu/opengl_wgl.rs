use super::*;

#[test]
fn wgl_pfd_layout_and_rgba8_flags() {
    let pfd = rgba8_wgl_pfd();
    assert_eq!(pfd.n_size, 40);
    assert_eq!(pfd.n_version, 1);
    assert_eq!(pfd.dw_flags, PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER);
    assert_eq!(pfd.i_pixel_type, PFD_TYPE_RGBA);
    assert_eq!(pfd.c_color_bits, 32);
    assert_eq!(pfd.c_alpha_bits, 8);
}

#[test]
fn wgl_proc_address_sentinel_validation() {
    assert!(!is_valid_wgl_proc(ptr::null()));
    assert!(!is_valid_wgl_proc(1usize as *const c_void));
    assert!(!is_valid_wgl_proc(2usize as *const c_void));
    assert!(!is_valid_wgl_proc(3usize as *const c_void));
    assert!(!is_valid_wgl_proc(usize::MAX as *const c_void));
    assert!(is_valid_wgl_proc(0x1000usize as *const c_void));
}

#[test]
fn gdi_generic_classified_as_software_renderer() {
    assert!(is_software_renderer("GDI Generic"));
    assert!(is_software_renderer("Microsoft Basic Render Driver"));
    assert!(!is_software_renderer("NVIDIA GeForce RTX 4070/PCIe/SSE2"));
}

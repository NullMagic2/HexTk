use super::*;

#[test]
fn x11_glyphs_and_names_resolve_to_native_win32_idc_cursors() {
    assert_eq!(x11_glyph_to_win32_idc(152), IDC_IBEAM);
    assert_eq!(x11_glyph_to_win32_idc(60), IDC_HAND);
    assert_eq!(x11_glyph_to_win32_idc(108), IDC_SIZEWE);
    assert_eq!(x11_glyph_to_win32_idc(116), IDC_SIZENS);
    assert_eq!(x11_glyph_to_win32_idc(68), IDC_ARROW);

    assert_eq!(cursor_name_to_win32_idc("col-resize"), IDC_SIZEWE);
    assert_eq!(cursor_name_to_win32_idc("text"), IDC_IBEAM);
    assert_eq!(cursor_name_to_win32_idc("pointer"), IDC_HAND);
    assert_eq!(cursor_name_to_win32_idc("not-allowed"), IDC_NO);
    assert_eq!(cursor_name_to_win32_idc("default"), IDC_ARROW);
}

#[test]
fn custom_rgba_cursor_swizzles_to_bgra_with_hotspot() {
    let pixels = [
        RgbaPixel::new(0xAA, 0xBB, 0xCC, 0xFF),
        RgbaPixel::new(0x11, 0x22, 0x33, 0x80),
        RgbaPixel::TRANSPARENT,
        RgbaPixel::WHITE,
    ];
    let img = X11CursorImage::new(2, 2, [1, 0], &pixels).unwrap();
    let Win32CursorSpec::Custom { width, height, hotspot_x, hotspot_y, bgra } = cursor_image_to_spec(&img) else {
        panic!("expected Custom cursor spec");
    };
    assert_eq!((width, height, hotspot_x, hotspot_y), (2, 2, 1, 0));
    assert_eq!(&bgra[0..4], &[0xCC, 0xBB, 0xAA, 0xFF]);
    assert_eq!(&bgra[4..8], &[0x33, 0x22, 0x11, 0x80]);
}

//! Win32 system cursor mapping and RGBA → BGRA custom cursor preparation.
//!
//! Keeps all `unsafe` Win32 `LoadCursorW` / `CreateIconIndirect` calls inside `crate::win32::ffi`
//! while providing cross-platform X11 cursor glyph & custom RGBA image conversion.

#![deny(unsafe_code)]
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use super::ffi::{
    IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT,
};
use crate::surface::RgbaPixel;
use crate::x11::X11CursorImage;

/// Platform-neutral specification of a Win32 cursor before realizing an `HCURSOR`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Win32CursorSpec {
    Standard(usize),
    Custom {
        width: u32,
        height: u32,
        hotspot_x: u32,
        hotspot_y: u32,
        /// Top-down 32-bit BGRA pixel buffer for `CreateDIBSection` + `CreateIconIndirect`.
        bgra: Vec<u8>,
    },
}

/// Maps an X11 cursor-font glyph index (matching `cursorfont.h` / GDK cursor glyphs) to a
/// native Windows `IDC_*` standard cursor resource identifier.
pub(crate) const fn x11_glyph_to_win32_idc(glyph: u16) -> usize {
    match glyph {
        152 => IDC_IBEAM,                               // xterm / text
        60 | 58 => IDC_HAND,                            // hand2 / hand1 / pointer
        34 | 130 => IDC_CROSS,                          // crosshair / tcross
        150 => IDC_WAIT,                                // watch / wait
        52 => IDC_SIZEALL,                              // fleur / move
        108 | 70 | 96 => IDC_SIZEWE,                    // sb_h_double_arrow / left/right side
        116 | 138 | 16 => IDC_SIZENS,                   // sb_v_double_arrow / top/bottom side
        134 | 14 => IDC_SIZENWSE,                       // top_left / bottom_right corner
        136 | 12 => IDC_SIZENESW,                       // top_right / bottom_left corner
        88 | 0 => IDC_NO,                               // pirate / X_cursor (not-allowed)
        _ => IDC_ARROW,
    }
}

/// Maps a CSS / XCursor name to a native Windows `IDC_*` standard cursor identifier.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn cursor_name_to_win32_idc(name: &str) -> usize {
    match name {
        "text" | "xterm" | "ibeam" => IDC_IBEAM,
        "pointer" | "hand2" | "hand1" | "grab" | "grabbing" => IDC_HAND,
        "crosshair" | "cross" => IDC_CROSS,
        "wait" | "progress" | "watch" => IDC_WAIT,
        "move" | "all-scroll" | "fleur" => IDC_SIZEALL,
        "ew-resize" | "col-resize" | "e-resize" | "w-resize" | "sb_h_double_arrow" => IDC_SIZEWE,
        "ns-resize" | "row-resize" | "n-resize" | "s-resize" | "sb_v_double_arrow" => IDC_SIZENS,
        "nwse-resize" | "nw-resize" | "se-resize" => IDC_SIZENWSE,
        "nesw-resize" | "ne-resize" | "sw-resize" => IDC_SIZENESW,
        "not-allowed" | "no-drop" => IDC_NO,
        _ => IDC_ARROW,
    }
}

/// Converts an `X11CursorImage` (straight RGBA pixels) into a top-down BGRA buffer suitable
/// for Windows `CreateDIBSection` + `CreateIconIndirect`.
pub(crate) fn cursor_image_to_spec(image: &X11CursorImage) -> Win32CursorSpec {
    let [w, h] = image.dimensions();
    let [hx, hy] = image.hotspot();
    let pixels = image.pixels();
    let bgra = rgba_to_bgra(pixels);
    Win32CursorSpec::Custom {
        width: u32::from(w),
        height: u32::from(h),
        hotspot_x: u32::from(hx),
        hotspot_y: u32::from(hy),
        bgra,
    }
}

/// Swizzles RGBA pixels into Win32 BGRA byte order.
pub(crate) fn rgba_to_bgra(pixels: &[RgbaPixel]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() * 4);
    for px in pixels {
        out.extend_from_slice(&[px.blue, px.green, px.red, px.alpha]);
    }
    out
}

#[cfg(test)]
mod tests {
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
}

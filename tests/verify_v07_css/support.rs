//! Module: hex_toolkit.tests.verify_v07_css.support
//! Purpose: Share CSS provider priorities and color comparison fixtures.
//! Created: 2026-11-13
//! Architecture: Helpers convert computed profiled colors to sRGB bytes and compare them with
//! a tolerance for rounding of fractional channels.

use hex_toolkit::ProfiledColor;

/// GTK_STYLE_PROVIDER_PRIORITY_APPLICATION.
pub const APPLICATION: u32 = 600;
/// GTK_STYLE_PROVIDER_PRIORITY_USER.
pub const USER: u32 = 800;
/// GTK_STYLE_PROVIDER_PRIORITY_FALLBACK.
pub const FALLBACK: u32 = 1;

pub fn px(color: ProfiledColor) -> [u8; 4] {
    let pixel = color.to_pixel();
    [pixel.red, pixel.green, pixel.blue, pixel.alpha]
}

#[track_caller]
pub fn assert_near(actual: [u8; 4], expected: [u8; 4], tolerance: u8) {
    let near = actual
        .iter()
        .zip(expected)
        .all(|(a, e)| a.abs_diff(e) <= tolerance);
    assert!(
        near,
        "expected {expected:?} within {tolerance}, got {actual:?}"
    );
}

//! Module: hex_toolkit.tests.verify_hex.h06b.support
//! Purpose: Share paint, callback and builder helpers of the second h06 widget batch.
//! Created: 2026-11-24
//! Architecture: Re-exports the first-round h06 helpers (logs, bus services, raster and
//! palette helpers) and adds builder lookups, a rendered-row reader and DejaVu text styles
//! used by the paint, builder and window groups of h06b.

#[allow(unused_imports)]
pub use crate::hex_h06_support::{
    BLACK, BLUE, GRAY, GREEN, Log, RED, WHITE, YELLOW, coverage, dejavu, dims, identity_scale,
    palette, picture, pixel, raster, raster_batch, rect, render, srgb, state_style, uniform_style,
};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget_paint::WidgetPaintStyle;

/// DejaVu Sans at 32 px: one font unit is 1/64 px; ascent 1901 and descent 483 units.
pub const TEXT_SIZE: f64 = 32.0;
pub const UNITS_PER_PIXEL: f64 = 64.0;
pub const LINE_HEIGHT: f64 = (1901.0 + 483.0) / UNITS_PER_PIXEL;

/// White box, white border and the given text color at TEXT_SIZE, no border.
pub fn text_style(text: RgbaPixel) -> WidgetPaintStyle {
    let mut style = uniform_style(WHITE, WHITE, text, 0);
    style.font_size = TEXT_SIZE;
    style
}

/// x positions of row y that have the given color.
pub fn row_columns(surface: &CpuSurface, y: u32, color: RgbaPixel) -> Vec<u32> {
    (0..surface.dimensions().width())
        .filter(|x| pixel(surface, *x, y) == color)
        .collect()
}

/// Number of pixels of the given color in the whole surface.
pub fn count(surface: &CpuSurface, color: RgbaPixel) -> usize {
    surface
        .pixels()
        .iter()
        .filter(|pixel| **pixel == color)
        .count()
}

/// Pixel columns whose centers fall inside [left, right).
pub fn columns(left: f64, right: f64) -> std::ops::Range<u32> {
    (left - 0.5).ceil() as u32..(right - 0.5).ceil() as u32
}

pub fn ui(objects: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><interface>{objects}</interface>")
}

/// The published concrete widget of one ID.
pub fn get<T: hex_toolkit::widget_object::WidgetObject + Clone>(
    builder: &hex_toolkit::builder::Builder,
    id: &str,
) -> T {
    builder
        .get_widget(id)
        .unwrap_or_else(|| panic!("{id} published"))
        .downcast_ref::<T>()
        .unwrap_or_else(|| panic!("{id} concrete type"))
        .clone()
}

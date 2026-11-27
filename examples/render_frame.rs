//! Module: hex_toolkit::examples::render_frame
//! Purpose: Exercise automatic renderer selection, color tags and fractional scale.
//! Created: 2026-10-05
//! Architecture: Reports headless pixel dimensions/backend for profiled fractional rendering.

use hex_toolkit::{FillMode, PixelDimensions, PixelRect, ProfiledColor, RenderFill,
    RenderSettings, Renderer, RgbProfile, RgbaPixel, ScaleFactor};

const LOGICAL_SIDE: u32 = 16;
const REGION_SIDE: u32 = 4;
const REGION_ORIGIN: i64 = 4;
const FRACTIONAL_NUMERATOR: u32 = 5;
const FRACTIONAL_DENOMINATOR: u32 = 4;

fn main() {
    let renderer = Renderer::default();
    let settings = RenderSettings {
        scale: ScaleFactor::new(FRACTIONAL_NUMERATOR, FRACTIONAL_DENOMINATOR).unwrap(),
        profile: RgbProfile::Srgb,
    };
    let background = ProfiledColor::from_pixel(RgbaPixel::BLACK, RgbProfile::Srgb);
    let fill = RenderFill {
        rectangle: PixelRect::new(REGION_ORIGIN, REGION_ORIGIN, REGION_SIDE, REGION_SIDE).unwrap(),
        color: ProfiledColor::from_pixel(RgbaPixel::WHITE, RgbProfile::DisplayP3),
        mode: FillMode::Replace,
    };
    let frame = renderer.render(PixelDimensions::new(LOGICAL_SIDE, LOGICAL_SIDE).unwrap(),
        background, &[fill], settings).expect("render headless frame");
    println!("Physical frame: {} x {}", frame.surface.dimensions().width(), frame.surface.dimensions().height());
    println!("Actual backend: {:?}; recording/raster workers: {}", frame.report.backend, frame.report.workers);
    println!("Device: {:?}; fallback: {:?}", frame.report.device_name, frame.report.fallback);
    println!("Profile: {:?}; scale: {}/{}", settings.profile, settings.scale.numerator(), settings.scale.denominator());
}

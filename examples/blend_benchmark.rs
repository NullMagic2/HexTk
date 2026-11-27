//! Module: hex_toolkit::examples::blend_benchmark
//! Purpose: Measure ordered linear-light blending through the automatic renderer.
//! Created: 2026-10-05
//! Architecture: Measures release headless completion/readback and reports backend identity,
//! not displayed frame rate.

use hex_toolkit::{FillMode, PixelDimensions, PixelRect, ProfiledColor, RenderFill,
    RenderSettings, Renderer, RgbProfile, RgbaPixel};
use serde_json::json;
use std::time::Instant;

const FRAME_WIDTH: u32 = 320;
const FRAME_HEIGHT: u32 = 180;
const LAYERS: usize = 8;
const OPACITY: f64 = 0.25;
const WARMUP_FRAMES: usize = 6;
const MEASURED_FRAMES: usize = 60;
const PERCENTILES: [usize; 3] = [50, 95, 99];
const PERCENTILE_DENOMINATOR: usize = 100;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

fn main() {
    let renderer = Renderer::new();
    let dimensions = PixelDimensions::new(FRAME_WIDTH, FRAME_HEIGHT).unwrap();
    let background = ProfiledColor::from_pixel(RgbaPixel::BLACK, RgbProfile::Srgb);
    let colors = [[1.0, 0.2, 0.1], [0.1, 0.8, 1.0]];
    let fills: Vec<_> = (0..LAYERS).map(|index| RenderFill {
        rectangle: PixelRect::new(0, 0, FRAME_WIDTH, FRAME_HEIGHT).unwrap(),
        color: ProfiledColor::new(colors[index % colors.len()], OPACITY,
            if index % colors.len() == 0 { RgbProfile::DisplayP3 } else { RgbProfile::Srgb }).unwrap(),
        mode: FillMode::SourceOver,
    }).collect();
    for _ in 0..WARMUP_FRAMES {
        renderer.render(dimensions, background, &fills, RenderSettings::default()).unwrap();
    }
    let mut samples = Vec::with_capacity(MEASURED_FRAMES);
    let mut last_report = None;
    let mut fixture = None;
    for _ in 0..MEASURED_FRAMES {
        let start = Instant::now();
        let frame = renderer.render(dimensions, background, &fills, RenderSettings::default()).unwrap();
        samples.push(start.elapsed().as_secs_f64() * MILLISECONDS_PER_SECOND);
        assert_eq!(frame.surface.pixel(0, 0), frame.surface.pixel(FRAME_WIDTH - 1, FRAME_HEIGHT - 1));
        fixture = frame.surface.pixel(0, 0);
        last_report = Some(frame.report);
    }
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    let quantiles = PERCENTILES.map(|percent|
        sorted[(sorted.len() * percent).div_ceil(PERCENTILE_DENOMINATOR) - 1]);
    let report = last_report.unwrap();
    let pixel = fixture.unwrap();
    println!("{}", serde_json::to_string_pretty(&json!({"schema_version": 1,
        "measurement": "serial headless ordered linear-light blending including CPU readback",
        "width": FRAME_WIDTH, "height": FRAME_HEIGHT, "layers": LAYERS,
        "warmup_frames": WARMUP_FRAMES, "measured_frames": MEASURED_FRAMES,
        "p50_ms": quantiles[0], "p95_ms": quantiles[1], "p99_ms": quantiles[2],
        "samples_ms": samples, "backend": format!("{:?}", report.backend),
        "technique": format!("{:?}", report.technique),
        "workers": report.workers, "device_name": report.device_name,
        "fallback": format!("{:?}", report.fallback), "profile": "release",
        "pixel_fixture": [pixel.red, pixel.green, pixel.blue, pixel.alpha]})).unwrap());
}

//! Module: hex_toolkit::examples::frame_benchmark
//! Purpose: Measure reproducible headless Vulkan frame completion latency.
//! Created: 2026-10-05
//! Architecture: Measures release driver completion/readback for this device/workload,
//! not displayed frame rate.

use hex_toolkit::{PixelDimensions, PixelRect, RgbaPixel, VulkanFillJob, VulkanRenderer};
use serde_json::json;
use std::time::Instant;

const FRAME_WIDTH: u32 = 1280;
const FRAME_HEIGHT: u32 = 720;
const TILE_SIDE: u32 = 96;
const TILE_COLUMNS: u32 = 8;
const TILE_ROWS: u32 = 4;
const TILE_X_SPACING: u32 = 150;
const TILE_Y_SPACING: u32 = 170;
const WARMUP_FRAMES: usize = 12;
const MEASURED_FRAMES: usize = 120;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;
const PERCENTILE_DENOMINATOR: usize = 100;
const MEDIAN_PERCENTILE: usize = 50;
const TAIL_PERCENTILE: usize = 95;
const EXTREME_PERCENTILE: usize = 99;

fn percentile(sorted: &[f64], percent: usize) -> f64 {
    let rank = (sorted.len() * percent).div_ceil(PERCENTILE_DENOMINATOR);
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)]
}

fn main() {
    let renderer = VulkanRenderer::new().expect("initialize Vulkan for measurement");
    let dimensions = PixelDimensions::new(FRAME_WIDTH, FRAME_HEIGHT).unwrap();
    let jobs: Vec<_> = (0..TILE_ROWS).flat_map(|row| (0..TILE_COLUMNS).map(move |column| {
        VulkanFillJob {
            rectangle: PixelRect::new(i64::from(column * TILE_X_SPACING),
                i64::from(row * TILE_Y_SPACING), TILE_SIDE, TILE_SIDE).unwrap(),
            pixel: RgbaPixel::WHITE,
        }
    })).collect();
    let mut workloads = Vec::new();
    for (name, fills) in [("background", &[][..]), ("32_disjoint_tiles", &jobs[..])] {
        for _ in 0..WARMUP_FRAMES {
            renderer.render(dimensions, RgbaPixel::BLACK, fills).expect("warm up render");
        }
        let mut samples = Vec::with_capacity(MEASURED_FRAMES);
        let interval = Instant::now();
        for _ in 0..MEASURED_FRAMES {
            let start = Instant::now();
            let frame = renderer.render(dimensions, RgbaPixel::BLACK, fills).expect("measure render");
            samples.push(start.elapsed().as_secs_f64() * MILLISECONDS_PER_SECOND);
            // Check an independent pixel fixture outside the timed interval.
            assert_eq!(frame.pixel(FRAME_WIDTH - 1, FRAME_HEIGHT - 1).unwrap(),
                RgbaPixel::BLACK);
            if !fills.is_empty() {
                assert_eq!(frame.pixel(0, 0).unwrap(), RgbaPixel::WHITE);
            }
        }
        let elapsed_ms = interval.elapsed().as_secs_f64() * MILLISECONDS_PER_SECOND;
        let mut sorted = samples.clone();
        sorted.sort_by(f64::total_cmp);
        workloads.push(json!({"name": name, "width": FRAME_WIDTH, "height": FRAME_HEIGHT,
            "fill_jobs": fills.len(), "warmup_frames": WARMUP_FRAMES,
            "measured_frames": MEASURED_FRAMES, "p50_ms": percentile(&sorted, MEDIAN_PERCENTILE),
            "p95_ms": percentile(&sorted, TAIL_PERCENTILE), "p99_ms": percentile(&sorted, EXTREME_PERCENTILE),
            "mean_ms": sorted.iter().sum::<f64>() / sorted.len() as f64,
            "min_ms": sorted[0], "max_ms": sorted[sorted.len() - 1],
            "total_interval_ms": elapsed_ms, "samples_ms": samples}));
    }
    println!("{}", serde_json::to_string_pretty(&json!({"schema_version": 1,
        "measurement": "serial headless completion including CPU readback; no native presentation",
        "device_name": renderer.info().device_name,
        "software_device": renderer.info().software_device,
        "api_version": renderer.info().api_version,
        "profile": "release", "workloads": workloads})).unwrap());
}

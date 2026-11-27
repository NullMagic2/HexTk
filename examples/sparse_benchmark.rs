//! Module: hex_toolkit::examples::sparse_benchmark
//! Purpose: Measure headless ordered shader painting with many small rectangles.
//! Created: 2026-10-05
//! Architecture: Measures shader fence completion/readback with explicit driver identity,
//! not displayed frame rate.

use hex_toolkit::{PixelDimensions, PixelRect, RgbaPixel, VulkanPaintJob, VulkanRenderer};
use serde_json::json;
use std::time::Instant;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;
const COLUMNS: u32 = 16;
const ROWS: u32 = 8;
const RECTANGLE_SIDE: u32 = 16;
const X_STRIDE: u32 = 36;
const Y_STRIDE: u32 = 40;
const OVERLAPPING_LAYERS: usize = 16;
const OPACITY: f32 = 0.5;
const WARMUP_FRAMES: usize = 6;
const MEASURED_FRAMES: usize = 60;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;
const PERCENTILES: [usize; 3] = [50, 95, 99];
const PERCENTILE_DENOMINATOR: usize = 100;
const CHECKSUM_OFFSET: u64 = 14_695_981_039_346_656_037;
const CHECKSUM_PRIME: u64 = 1_099_511_628_211;

fn main() {
    let renderer = VulkanRenderer::new().expect("initialize measured driver");
    let dimensions = PixelDimensions::new(WIDTH, HEIGHT).unwrap();
    let mut jobs: Vec<_> = (0..ROWS).flat_map(|row| (0..COLUMNS).map(move |column| {
        VulkanPaintJob::source_over(PixelRect::new(i64::from(column * X_STRIDE),
            i64::from(row * Y_STRIDE), RECTANGLE_SIDE, RECTANGLE_SIDE).unwrap(),
            [1.0, 0.0, 0.0], OPACITY).unwrap()
    })).collect();
    for index in 0..OVERLAPPING_LAYERS {
        jobs.push(VulkanPaintJob::source_over(jobs[index].rectangle, [0.0, 0.0, 1.0], OPACITY).unwrap());
    }
    for _ in 0..WARMUP_FRAMES {
        renderer.render_painted(dimensions, RgbaPixel::BLACK, &jobs).unwrap();
    }
    let mut samples = Vec::with_capacity(MEASURED_FRAMES);
    let mut final_frame = None;
    for _ in 0..MEASURED_FRAMES {
        let start = Instant::now();
        let frame = renderer.render_painted(dimensions, RgbaPixel::BLACK, &jobs).unwrap();
        samples.push(start.elapsed().as_secs_f64() * MILLISECONDS_PER_SECOND);
        assert_eq!(frame.pixel(WIDTH - 1, HEIGHT - 1), Some(RgbaPixel::BLACK));
        final_frame = Some(frame);
    }
    let frame = final_frame.unwrap();
    let checksum = frame.pixels().iter().fold(CHECKSUM_OFFSET, |mut hash, pixel| {
        for channel in [pixel.red, pixel.green, pixel.blue, pixel.alpha] {
            hash = (hash ^ u64::from(channel)).wrapping_mul(CHECKSUM_PRIME);
        }
        hash
    });
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    let quantiles = PERCENTILES.map(|percent|
        sorted[(sorted.len() * percent).div_ceil(PERCENTILE_DENOMINATOR) - 1]);
    println!("{}", serde_json::to_string_pretty(&json!({"schema_version": 1,
        "measurement": "serial headless sparse ordered compute painting including CPU readback",
        "width": WIDTH, "height": HEIGHT, "paint_jobs": jobs.len(),
        "warmup_frames": WARMUP_FRAMES, "measured_frames": MEASURED_FRAMES,
        "p50_ms": quantiles[0], "p95_ms": quantiles[1], "p99_ms": quantiles[2],
        "samples_ms": samples, "device_name": renderer.info().device_name,
        "software_device": renderer.info().software_device, "profile": "release",
        "output_checksum": checksum})).unwrap());
}

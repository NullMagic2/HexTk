//! Module: hex_toolkit.tests.vulkan_compute
//! Purpose: Verify actual ordered compute dispatch against independent pixel equations.
//! Created: 2026-10-05
//! Architecture: Real Vulkan compute checks independent f64 pixel fixtures. Selected f32
//! results allow one byte; this is not a global multilayer error guarantee.

use hex_toolkit::geometry::{MAX_PIXEL_DIMENSION, PixelDimensions, PixelRect};
use hex_toolkit::surface::{RgbaPixel, SurfaceError};
use hex_toolkit::vulkan::{COMPUTE_WORKGROUP_SIDE, MAX_VULKAN_PAINT_JOBS,
    VulkanError, VulkanPaintJob, VulkanPaintMode, VulkanRenderer};
use std::sync::Arc;
use std::thread;

const RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
const GREEN: RgbaPixel = RgbaPixel::new(0, 255, 0, 255);
const BLUE: RgbaPixel = RgbaPixel::new(0, 0, 255, 255);
const HALF_ALPHA: f32 = 0.5;
const BYTE_TOLERANCE: u8 = 1;

fn dimensions(width: u32, height: u32) -> PixelDimensions {
    PixelDimensions::new(width, height).unwrap()
}

fn rect(x: i64, y: i64, width: u32, height: u32) -> PixelRect {
    PixelRect::new(x, y, width, height).unwrap()
}

fn renderer() -> VulkanRenderer {
    let renderer = VulkanRenderer::new().expect("real Vulkan initialization required");
    eprintln!("Actual compute device: {}; software_device={}; compute_supported={}",
        renderer.info().device_name, renderer.info().software_device, renderer.info().compute_supported);
    assert!(renderer.info().compute_supported, "real compute capability required for shader acceptance");
    renderer
}

fn decode(byte: u8) -> f64 {
    let encoded = f64::from(byte) / 255.0;
    if encoded <= 0.04045 { encoded / 12.92 } else { ((encoded + 0.055) / 1.055).powf(2.4) }
}

fn encode(linear: f64) -> u8 {
    let bounded = linear.clamp(0.0, 1.0);
    let encoded = if bounded <= 0.0031308 { bounded * 12.92 }
        else { 1.055 * bounded.powf(1.0 / 2.4) - 0.055 };
    (encoded.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn reference(dimensions: PixelDimensions, background: RgbaPixel, jobs: &[VulkanPaintJob]) -> Vec<RgbaPixel> {
    let mut output = Vec::new();
    for y in 0..dimensions.height() {
        for x in 0..dimensions.width() {
            let mut pixel = background;
            for job in jobs {
                if i64::from(x) < job.rectangle.x() || i64::from(x) >= job.rectangle.right()
                    || i64::from(y) < job.rectangle.y() || i64::from(y) >= job.rectangle.bottom() { continue; }
                if job.mode == VulkanPaintMode::Replace { pixel = job.pixel; continue; }
                if job.alpha == 0.0 { continue; }
                let source_alpha = f64::from(job.alpha);
                let target_weight = f64::from(pixel.alpha) / 255.0 * (1.0 - source_alpha);
                let alpha = source_alpha + target_weight;
                let target = [pixel.red, pixel.green, pixel.blue].map(decode);
                let channels: [u8; 3] = std::array::from_fn(|index|
                    encode(f64::from(job.linear_color[index]) * (source_alpha / alpha)
                        + target[index] * (target_weight / alpha)));
                pixel = RgbaPixel::new(channels[0], channels[1], channels[2], (alpha * 255.0).round() as u8);
            }
            output.push(pixel);
        }
    }
    output
}

fn assert_pixels_close(actual: &[RgbaPixel], expected: &[RgbaPixel]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert!(actual.red.abs_diff(expected.red) <= BYTE_TOLERANCE, "red: {actual:?} vs {expected:?}");
        assert!(actual.green.abs_diff(expected.green) <= BYTE_TOLERANCE, "green: {actual:?} vs {expected:?}");
        assert!(actual.blue.abs_diff(expected.blue) <= BYTE_TOLERANCE, "blue: {actual:?} vs {expected:?}");
        assert!(actual.alpha.abs_diff(expected.alpha) <= BYTE_TOLERANCE, "alpha: {actual:?} vs {expected:?}");
    }
}

#[test]
fn actual_shader_background_covers_partial_edge_workgroups() {
    let renderer = renderer();
    let background = RgbaPixel::new(17, 89, 203, 47);
    let frame = renderer.render_painted(dimensions(9, 10), background, &[]).unwrap();
    assert_eq!(frame.pixels(), vec![background; 90]);
    assert_eq!(COMPUTE_WORKGROUP_SIDE, 8);
}

#[test]
fn ordered_overlapping_replacements_are_exact_and_order_dependent() {
    let renderer = renderer();
    let jobs = [VulkanPaintJob::replace(rect(0, 0, 3, 2), RED),
        VulkanPaintJob::replace(rect(1, 0, 1, 2), GREEN),
        VulkanPaintJob::replace(rect(1, 1, 2, 1), BLUE)];
    let frame = renderer.render_painted(dimensions(3, 2), RgbaPixel::BLACK, &jobs).unwrap();
    assert_eq!(frame.pixels(), &[RED, GREEN, RED, RED, BLUE, BLUE]);
    let reversed: Vec<_> = jobs.into_iter().rev().collect();
    assert_eq!(renderer.render_painted(dimensions(3, 2), RgbaPixel::BLACK, &reversed).unwrap().pixels(), &[RED; 6]);
}

#[test]
fn half_white_over_black_matches_known_linear_light_byte() {
    let renderer = renderer();
    let jobs = [VulkanPaintJob::source_over(rect(0, 0, 2, 2), [1.0; 3], HALF_ALPHA).unwrap()];
    let frame = renderer.render_painted(dimensions(2, 2), RgbaPixel::BLACK, &jobs).unwrap();
    assert_pixels_close(frame.pixels(), &[RgbaPixel::new(188, 188, 188, 255); 4]);
    assert_pixels_close(frame.pixels(), &reference(dimensions(2, 2), RgbaPixel::BLACK, &jobs));
}

#[test]
fn layered_mixed_paints_match_independent_quantized_reference() {
    let renderer = renderer();
    let jobs = [
        VulkanPaintJob::replace(rect(0, 0, 4, 3), RgbaPixel::new(19, 73, 241, 128)),
        VulkanPaintJob::source_over(rect(-1, 0, 4, 2), [0.73, 0.04, 0.21], 0.37).unwrap(),
        VulkanPaintJob::source_over(rect(1, 1, 4, 3), [0.03, 0.81, 0.42], 0.61).unwrap(),
        VulkanPaintJob::replace(rect(2, 1, 1, 1), RgbaPixel::new(201, 17, 93, 0)),
        VulkanPaintJob::source_over(rect(2, 1, 1, 1), [0.17, 0.23, 0.91], 0.12).unwrap(),
    ];
    let frame = renderer.render_painted(dimensions(4, 3), BLUE, &jobs).unwrap();
    assert_pixels_close(frame.pixels(), &reference(dimensions(4, 3), BLUE, &jobs));
}

#[test]
fn transparent_hidden_rgb_and_encoded_replacements_stay_exact() {
    let renderer = renderer();
    let hidden = RgbaPixel::new(31, 107, 233, 0);
    let jobs = [VulkanPaintJob::source_over(rect(0, 0, 2, 1), [1.0, 0.0, 0.0], 0.0).unwrap(),
        VulkanPaintJob { rectangle: rect(1, 0, 1, 1), pixel: GREEN,
            linear_color: [f32::NAN; 3], alpha: f32::NAN, mode: VulkanPaintMode::Replace }];
    let frame = renderer.render_painted(dimensions(2, 1), hidden, &jobs).unwrap();
    assert_eq!(frame.pixels(), &[hidden, GREEN]);
}

#[test]
fn opaque_and_minimum_normal_alpha_preserve_straight_source_color() {
    let renderer = renderer();
    let jobs = [VulkanPaintJob::source_over(rect(0, 0, 1, 1), [1.0, 0.0, 0.0], 1.0).unwrap(),
        VulkanPaintJob::source_over(rect(1, 0, 1, 1), [0.17, 0.23, 0.91], f32::MIN_POSITIVE).unwrap()];
    let frame = renderer.render_painted(dimensions(2, 1), RgbaPixel::TRANSPARENT, &jobs).unwrap();
    assert_eq!(frame.pixel(0, 0), Some(RED));
    assert_pixels_close(frame.pixels(), &reference(dimensions(2, 1), RgbaPixel::TRANSPARENT, &jobs));
    assert_eq!(frame.pixel(1, 0).unwrap().alpha, 0);
}

#[test]
fn out_of_gamut_source_is_clipped_after_blending() {
    let renderer = renderer();
    let jobs = [VulkanPaintJob::source_over(rect(0, 0, 1, 1), [1.2, -0.2, 0.3], HALF_ALPHA).unwrap()];
    let frame = renderer.render_painted(dimensions(1, 1), RgbaPixel::WHITE, &jobs).unwrap();
    assert_pixels_close(frame.pixels(), &reference(dimensions(1, 1), RgbaPixel::WHITE, &jobs));
    let pixel = frame.pixel(0, 0).unwrap();
    assert_eq!(pixel.red, 255);
    assert!(pixel.green.abs_diff(170) <= BYTE_TOLERANCE);
    assert!(pixel.green < 188, "clipping source before blending would incorrectly produce188");
}

#[test]
fn compute_clipping_ignores_empty_extreme_and_outside_jobs() {
    let renderer = renderer();
    let jobs = [VulkanPaintJob::replace(rect(-1, -1, 2, 2), RED),
        VulkanPaintJob::replace(rect(i64::MIN, i64::MIN, u32::MAX, u32::MAX), GREEN),
        VulkanPaintJob::replace(rect(i64::MAX, i64::MAX, 0, 0), GREEN)];
    let frame = renderer.render_painted(dimensions(3, 2), BLUE, &jobs).unwrap();
    assert_eq!(frame.pixels(), &[RED, BLUE, BLUE, BLUE, BLUE, BLUE]);
}

#[test]
fn malformed_source_over_payloads_are_rejected_even_when_bypassing_constructor() {
    let renderer = renderer();
    let valid = VulkanPaintJob::source_over(rect(0, 0, 1, 1), [0.1; 3], HALF_ALPHA).unwrap();
    for job in [VulkanPaintJob { alpha: f32::NAN, ..valid },
        VulkanPaintJob { alpha: -1.0, ..valid }, VulkanPaintJob { alpha: 2.0, ..valid },
        VulkanPaintJob { alpha: f32::MIN_POSITIVE / 2.0, ..valid },
        VulkanPaintJob { linear_color: [f32::INFINITY; 3], ..valid },
        VulkanPaintJob { linear_color: [17.0, 0.0, 0.0], ..valid }]
    {
        assert!(matches!(renderer.render_painted(dimensions(1, 1), BLUE, &[job]), Err(VulkanError::InvalidPaintColor)));
    }
    assert!(matches!(VulkanPaintJob::source_over(rect(0, 0, 1, 1), [0.0; 3], f32::MIN_POSITIVE / 2.0),
        Err(VulkanError::InvalidPaintColor)));
    assert_eq!(renderer.render_painted(dimensions(1, 1), RED, &[]).unwrap().pixels(), &[RED]);
}

#[test]
fn exact_job_limit_executes_and_excess_jobs_or_area_are_rejected() {
    let renderer = renderer();
    let jobs: Vec<_> = (0..MAX_VULKAN_PAINT_JOBS).map(|index|
        VulkanPaintJob::replace(rect(0, 0, 1, 1), if index % 2 == 0 { RED } else { GREEN })).collect();
    let frame = renderer.render_painted(dimensions(1, 1), BLUE, &jobs).unwrap();
    assert_eq!(frame.pixels(), &[GREEN]);
    let excess = vec![jobs[0]; MAX_VULKAN_PAINT_JOBS + 1];
    assert!(matches!(renderer.render_painted(dimensions(1, 1), BLUE, &excess), Err(VulkanError::TooManyPaintJobs)));
    assert!(matches!(renderer.render_painted(dimensions(MAX_PIXEL_DIMENSION, MAX_PIXEL_DIMENSION), BLUE, &[]),
        Err(VulkanError::Surface(SurfaceError::PixelLimitExceeded))));
}

#[test]
fn repeated_compute_frames_retain_old_readbacks() {
    let renderer = renderer();
    let first = renderer.render_painted(dimensions(9, 10), RED, &[]).unwrap();
    for background in [GREEN, BLUE] {
        let frame = renderer.render_painted(dimensions(3, 2), background, &[]).unwrap();
        assert_eq!(frame.pixels(), vec![background; 6]);
    }
    let larger = renderer.render_painted(dimensions(20, 10), BLUE, &[]).unwrap();
    assert_eq!(larger.pixels(), vec![BLUE; 200]);
    drop(renderer);
    assert_eq!(first.pixels(), vec![RED; 90]);
}

#[test]
fn concurrent_compute_calls_and_transfer_tickets_use_independent_resources() {
    let renderer = Arc::new(renderer());
    let transfer = renderer.submit(dimensions(3, 2), RED, &[]).unwrap();
    let mut workers = Vec::new();
    for background in [GREEN, BLUE, RgbaPixel::WHITE] {
        let renderer = Arc::clone(&renderer);
        workers.push(thread::spawn(move || {
            let job = VulkanPaintJob::source_over(rect(0, 0, 2, 2), [0.13, 0.57, 0.91], HALF_ALPHA).unwrap();
            let frame = renderer.render_painted(dimensions(3, 2), background, &[job]).unwrap();
            assert_pixels_close(frame.pixels(), &reference(dimensions(3, 2), background, &[job]));
        }));
    }
    for worker in workers { worker.join().unwrap(); }
    assert_eq!(transfer.wait().unwrap().pixels(), &[RED; 6]);
}

#[test]
fn sparse_tile_bins_preserve_overlapping_layer_order_and_empty_background() {
    let renderer = renderer();
    let dimensions = dimensions(128, 96);
    let background = RgbaPixel::new(27, 81, 153, 71);
    // Forty overlapping jobs cross four tile boundaries but leave eight tiles empty.
    let jobs: Vec<_> = (0..40).map(|index| {
        if index % 3 == 0 {
            VulkanPaintJob::replace(rect(28, 28, 10, 10), if index % 2 == 0 { RED } else { GREEN })
        } else {
            VulkanPaintJob::source_over(rect(28, 28, 10, 10),
                [0.13, 0.57, 0.91], if index % 2 == 0 { 0.25 } else { 0.75 }).unwrap()
        }
    }).collect();
    let frame = renderer.render_painted(dimensions, background, &jobs).unwrap();
    assert_pixels_close(frame.pixels(), &reference(dimensions, background, &jobs));
    assert_eq!(frame.pixel(100, 80), Some(background));
    let reversed: Vec<_> = jobs.iter().copied().rev().collect();
    let reversed_frame = renderer.render_painted(dimensions, background, &reversed).unwrap();
    assert_pixels_close(reversed_frame.pixels(), &reference(dimensions, background, &reversed));
    assert_ne!(frame.pixel(30, 30), reversed_frame.pixel(30, 30));
}

#[test]
fn tiled_edge_clipping_and_unused_workgroup_invocations_preserve_exact_bytes() {
    let renderer = renderer();
    let dimensions = dimensions(65, 67);
    let jobs = [VulkanPaintJob::replace(rect(-1, -1, 3, 3), RED),
        VulkanPaintJob::replace(rect(63, 65, 8, 8), GREEN),
        VulkanPaintJob::replace(rect(i64::MIN, 0, u32::MAX, 1), BLUE),
        VulkanPaintJob::replace(rect(i64::MAX, i64::MAX, 0, 0), BLUE)];
    let background = RgbaPixel::new(19, 93, 207, 0);
    let frame = renderer.render_painted(dimensions, background, &jobs).unwrap();
    assert_eq!(frame.pixels(), reference(dimensions, background, &jobs));
    assert_eq!(frame.pixel(32, 32), Some(background));
    assert_eq!(frame.pixel(64, 66), Some(GREEN));
}

#[test]
fn dense_and_sparse_frames_alternate_and_match_reference() {
    let renderer = renderer();
    let dimensions = dimensions(128, 96);
    let sparse = [VulkanPaintJob::replace(rect(0, 0, 1, 1), RED)];
    let first = renderer.render_painted(dimensions, BLUE, &sparse).unwrap();
    let dense = [VulkanPaintJob::replace(dimensions.bounds(), GREEN),
        VulkanPaintJob::source_over(dimensions.bounds(), [0.13, 0.57, 0.91], HALF_ALPHA).unwrap()];
    let flat = renderer.render_painted(dimensions, RED, &dense).unwrap();
    assert_pixels_close(flat.pixels(), &reference(dimensions, RED, &dense));
    let last = renderer.render_painted(dimensions, GREEN, &sparse).unwrap();
    assert_eq!(last.pixel(0, 0), Some(RED));
    assert_eq!(first.pixel(127, 95), Some(BLUE));
}

#[test]
fn changed_tile_grid_keeps_independent_owned_readbacks() {
    let renderer = renderer();
    let large_dimensions = dimensions(129, 65);
    let small_dimensions = dimensions(97, 65);
    let jobs = [VulkanPaintJob::replace(rect(30, 30, 4, 4), GREEN),
        VulkanPaintJob::source_over(rect(31, 31, 4, 4), [0.73, 0.04, 0.21], HALF_ALPHA).unwrap()];
    let first = renderer.render_painted(large_dimensions, RED, &jobs).unwrap();
    let second = renderer.render_painted(small_dimensions, BLUE, &jobs).unwrap();
    assert_pixels_close(second.pixels(), &reference(small_dimensions, BLUE, &jobs));
    drop(renderer);
    assert_pixels_close(first.pixels(), &reference(large_dimensions, RED, &jobs));
    assert_eq!(first.pixel(128, 64), Some(RED));
}

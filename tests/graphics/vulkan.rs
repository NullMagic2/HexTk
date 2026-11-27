//! Module: hex_toolkit.tests.vulkan
//! Purpose: Verify actual Vulkan worker transfers and coherent pixel readback.
//! Created: 2026-10-05
//! Architecture: Real Vulkan transfers check fixtures/lifetimes and identify software devices;
//! initialization failure fails these tests. Software execution does not certify hardware.

use hex_toolkit::geometry::{MAX_PIXEL_DIMENSION, PixelDimensions, PixelRect};
use hex_toolkit::surface::{RgbaPixel, SurfaceError};
use hex_toolkit::vulkan::{MAX_VULKAN_JOBS, VulkanError, VulkanFillJob, VulkanRenderer};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
const GREEN: RgbaPixel = RgbaPixel::new(0, 255, 0, 255);
const BLUE: RgbaPixel = RgbaPixel::new(0, 0, 255, 255);
const DISTINCT_CHANNELS: RgbaPixel = RgbaPixel::new(17, 89, 203, 47);
const POLL_BUDGET: Duration = Duration::from_secs(5);

fn dimensions(width: u32, height: u32) -> PixelDimensions {
    PixelDimensions::new(width, height).unwrap()
}

fn job(x: i64, y: i64, width: u32, height: u32, pixel: RgbaPixel) -> VulkanFillJob {
    VulkanFillJob { rectangle: PixelRect::new(x, y, width, height).unwrap(), pixel }
}

fn renderer() -> VulkanRenderer {
    let renderer = VulkanRenderer::new().expect("real Vulkan initialization is required for this test");
    eprintln!("Actual Vulkan device: {}; software_device={}",
        renderer.info().device_name, renderer.info().software_device);
    renderer
}

#[test]
fn actual_vulkan_initialization_reports_device_and_executes_background_transfer() {
    let renderer = renderer();
    assert!(!renderer.info().device_name.is_empty());
    assert!(renderer.info().api_version >= ash::vk::API_VERSION_1_0);
    let frame = renderer.render(dimensions(3, 2), DISTINCT_CHANNELS, &[]).unwrap();
    assert_eq!(frame.pixels(), &[DISTINCT_CHANNELS; 6]);
}

#[test]
fn actual_vulkan_clipped_rows_match_independent_cpu_pixel_fixture() {
    let renderer = renderer();
    let jobs = [job(-1, -1, 3, 3, RED), job(3, 2, 20, 20, GREEN)];
    let frame = renderer.render(dimensions(4, 3), BLUE, &jobs).unwrap();
    assert_eq!(frame.pixels(), &[
        RED, RED, BLUE, BLUE,
        RED, RED, BLUE, BLUE,
        BLUE, BLUE, BLUE, GREEN,
    ]);
}

#[test]
fn actual_vulkan_disjoint_quadrant_jobs_match_cpu_fixture() {
    let renderer = renderer();
    let jobs = [job(0, 0, 2, 2, RED), job(2, 0, 2, 2, GREEN),
        job(0, 2, 2, 2, BLUE), job(2, 2, 2, 2, DISTINCT_CHANNELS)];
    let frame = renderer.render(dimensions(4, 4), RgbaPixel::BLACK, &jobs).unwrap();
    assert_eq!(frame.pixels(), &[
        RED, RED, GREEN, GREEN,
        RED, RED, GREEN, GREEN,
        BLUE, BLUE, DISTINCT_CHANNELS, DISTINCT_CHANNELS,
        BLUE, BLUE, DISTINCT_CHANNELS, DISTINCT_CHANNELS,
    ]);
}

#[test]
fn actual_vulkan_transparent_fill_replaces_without_blending() {
    let renderer = renderer();
    let transparent = RgbaPixel::new(127, 63, 31, 0);
    let frame = renderer.render(dimensions(2, 1), RED, &[job(1, 0, 1, 1, transparent)]).unwrap();
    assert_eq!(frame.pixels(), &[RED, transparent]);
}

#[test]
fn overlapping_jobs_are_rejected_and_touching_jobs_execute() {
    let renderer = renderer();
    let error = renderer.render(dimensions(3, 2), BLUE,
        &[job(-1, 0, 3, 2, RED), job(1, 0, 1, 1, GREEN)]).unwrap_err();
    assert!(matches!(error, VulkanError::OverlappingJobs));
    let frame = renderer.render(dimensions(3, 2), BLUE,
        &[job(0, 0, 1, 2, RED), job(1, 0, 2, 2, GREEN)]).unwrap();
    assert_eq!(frame.pixels(), &[RED, GREEN, GREEN, RED, GREEN, GREEN]);
}

#[test]
fn empty_and_extreme_disjoint_jobs_leave_only_background() {
    let renderer = renderer();
    let jobs = [job(i64::MIN, i64::MIN, u32::MAX, u32::MAX, RED),
        job(i64::MAX, i64::MAX, 0, 0, GREEN), job(0, 0, 0, 1, RED)];
    let frame = renderer.render(dimensions(2, 2), DISTINCT_CHANNELS, &jobs).unwrap();
    assert_eq!(frame.pixels(), &[DISTINCT_CHANNELS; 4]);
}

#[test]
fn vulkan_job_and_surface_limits_reject_before_rendering() {
    let renderer = renderer();
    let excessive = vec![job(0, 0, 0, 0, RED); MAX_VULKAN_JOBS + 1];
    assert!(matches!(renderer.render(dimensions(1, 1), BLUE, &excessive), Err(VulkanError::TooManyJobs)));
    let oversized = dimensions(MAX_PIXEL_DIMENSION, MAX_PIXEL_DIMENSION);
    assert!(matches!(renderer.render(oversized, BLUE, &[]),
        Err(VulkanError::Surface(SurfaceError::PixelLimitExceeded))));
    let frame = renderer.render(dimensions(1, 1), GREEN, &[]).unwrap();
    assert_eq!(frame.pixels(), &[GREEN]);
}

#[test]
fn exact_maximum_vulkan_jobs_execute_in_one_frame() {
    let renderer = renderer();
    let jobs: Vec<_> = (0..MAX_VULKAN_JOBS).map(|index| {
        let pixel = if index % 2 == 0 { RED } else { GREEN };
        job(index as i64, 0, 1, 1, pixel)
    }).collect();
    let frame = renderer.render(dimensions(MAX_VULKAN_JOBS as u32, 1), BLUE, &jobs).unwrap();
    let expected: Vec<_> = (0..MAX_VULKAN_JOBS).map(|index| {
        if index % 2 == 0 { RED } else { GREEN }
    }).collect();
    assert_eq!(frame.pixels(), expected);
}

#[test]
fn repeated_and_smaller_frames_return_independent_owned_pixels() {
    let renderer = renderer();
    let jobs = [job(0, 0, 1, 1, RED), job(1, 0, 1, 1, GREEN),
        job(2, 0, 1, 1, BLUE), job(3, 0, 1, 1, DISTINCT_CHANNELS)];
    let first = renderer.render(dimensions(8, 8), RgbaPixel::BLACK, &jobs).unwrap();
    let second = renderer.render(dimensions(8, 8), RgbaPixel::WHITE, &jobs).unwrap();
    assert_eq!(second.pixel(7, 7), Some(RgbaPixel::WHITE));
    let smaller = renderer.render(dimensions(4, 4), BLUE, &[job(1, 1, 1, 1, GREEN)]).unwrap();
    assert_eq!(smaller.pixels().len(), 16);
    assert_eq!(smaller.pixel(1, 1), Some(GREEN));
    assert_eq!(smaller.pixel(3, 3), Some(BLUE));
    assert_eq!(first.pixel(7, 7), Some(RgbaPixel::BLACK));
    drop(renderer);
    // Owner teardown must preserve the original first-row color fixture.
    let mut expected = vec![RgbaPixel::BLACK; first.pixels().len()];
    expected[..jobs.len()].copy_from_slice(&[RED, GREEN, BLUE, DISTINCT_CHANNELS]);
    assert_eq!(first.pixels(), expected);
}

#[test]
fn three_submitted_tickets_enforce_backpressure() {
    let renderer = renderer();
    let first = renderer.submit(dimensions(4, 4), RED, &[]).unwrap();
    let second = renderer.submit(dimensions(4, 4), GREEN, &[]).unwrap();
    let third = renderer.submit(dimensions(4, 4), BLUE, &[]).unwrap();
    assert!(matches!(renderer.submit(dimensions(4, 4), RgbaPixel::WHITE, &[]), Err(VulkanError::Backpressure)));
    let completed_first = first.wait().unwrap();
    let fourth = renderer.submit(dimensions(4, 4), DISTINCT_CHANNELS, &[]).unwrap();
    // Read back out of submission order; occupied slots must never be overwritten.
    assert!(third.wait().unwrap().pixels().iter().all(|pixel| *pixel == BLUE));
    assert!(second.wait().unwrap().pixels().iter().all(|pixel| *pixel == GREEN));
    let completed_fourth = fourth.wait().unwrap();
    assert!(completed_fourth.pixels().iter().all(|pixel| *pixel == DISTINCT_CHANNELS));
    assert!(completed_first.pixels().iter().all(|pixel| *pixel == RED));
}

#[test]
fn fence_poll_returns_owned_pixels_once_without_a_blocking_wait() {
    let renderer = renderer();
    let mut ticket = renderer.submit(dimensions(3, 2), DISTINCT_CHANNELS, &[]).unwrap();
    let deadline = Instant::now() + POLL_BUDGET;
    let frame = loop {
        if let Some(frame) = ticket.try_complete().unwrap() { break frame; }
        assert!(Instant::now() < deadline, "actual Vulkan fence did not complete within the test budget");
        thread::yield_now();
    };
    assert_eq!(frame.pixels(), &[DISTINCT_CHANNELS; 6]);
    assert!(matches!(ticket.try_complete(), Err(VulkanError::TicketCompleted)));
}

#[test]
fn outstanding_tickets_keep_workers_and_driver_alive_after_renderer_drop() {
    let renderer = renderer();
    let first = renderer.submit(dimensions(2, 2), RED, &[]).unwrap();
    let second = renderer.submit(dimensions(2, 2), GREEN, &[]).unwrap();
    drop(renderer);
    assert_eq!(second.wait().unwrap().pixels(), &[GREEN; 4]);
    assert_eq!(first.wait().unwrap().pixels(), &[RED; 4]);
}

#[test]
fn discarded_ticket_does_not_block_the_next_frame() {
    let renderer = renderer();
    let ticket = renderer.submit(dimensions(4, 4), RED, &[]).unwrap();
    drop(ticket);
    let frame = renderer.render(dimensions(4, 4), BLUE, &[]).unwrap();
    assert!(frame.pixels().iter().all(|pixel| *pixel == BLUE));
}

#[test]
fn shared_renderer_handles_concurrent_frames_without_cross_buffer_writes() {
    let renderer = Arc::new(renderer());
    let mut workers = Vec::new();
    for background in [RED, GREEN, BLUE, DISTINCT_CHANNELS] {
        let renderer = Arc::clone(&renderer);
        workers.push(thread::spawn(move || {
            let frame = renderer.render(dimensions(3, 2), background,
                &[job(1, 1, 1, 1, RgbaPixel::WHITE)]).unwrap();
            assert_eq!(frame.pixels(), &[
                background, background, background,
                background, RgbaPixel::WHITE, background,
            ]);
            frame
        }));
    }
    for worker in workers { worker.join().unwrap(); }
}

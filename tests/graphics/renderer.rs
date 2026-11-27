//! Module: hex_toolkit::tests::renderer
//! Purpose: Verify actual renderer defaults, fallback, profile conversion and scaling.
//! Created: 2026-10-05
//! Architecture: Independent headless fixtures check backend identity, profiles and scaling;
//! software Vulkan remains distinct from hardware qualification.

use hex_toolkit::{FillMode, PixelDimensions, PixelRect, ProfiledColor, RenderBackend,
    RenderError, RenderFallback, RenderFill, RenderSettings, RenderTechnique,
    RenderedFrame, Renderer, RgbProfile, RgbaPixel, ScaleFactor, VulkanPaintJob,
    VulkanRenderer, MAX_RENDER_WORKERS, MAX_VULKAN_JOBS, MAX_VULKAN_PAINT_JOBS};

const LOGICAL_SIDE: u32 = 4;
const PHYSICAL_SIDE: u32 = 6;
const SCALE_NUMERATOR: u32 = 3;
const SCALE_DENOMINATOR: u32 = 2;
const HALF_OPACITY: f64 = 0.5;
const LINEAR_HALF_WHITE_BYTE: u8 = 188;
const RED_IN_P3: RgbaPixel = RgbaPixel::new(234, 51, 35, u8::MAX);
const TEST_LARGE_SIDE: u32 = 16384;

fn dimensions() -> PixelDimensions {
    PixelDimensions::new(LOGICAL_SIDE, LOGICAL_SIDE).unwrap()
}

fn profiled(pixel: RgbaPixel) -> ProfiledColor {
    ProfiledColor::from_pixel(pixel, RgbProfile::Srgb)
}

fn fill(x: i64, y: i64, width: u32, height: u32, color: ProfiledColor, mode: FillMode) -> RenderFill {
    RenderFill { rectangle: PixelRect::new(x, y, width, height).unwrap(), color, mode }
}

fn assert_compute_or_explicit_fallback(frame: &RenderedFrame) {
    let probe = VulkanRenderer::new().and_then(|renderer|
        renderer.render_painted(dimensions(), RgbaPixel::BLACK,
            &[VulkanPaintJob::replace(PixelRect::new(0, 0, 1, 1).unwrap(), RgbaPixel::WHITE)]));
    if probe.is_ok() {
        assert_eq!(frame.report.technique, RenderTechnique::VulkanCompute);
        assert!(matches!(frame.report.backend, RenderBackend::VulkanHardware | RenderBackend::VulkanSoftware));
        assert!(frame.report.fallback.is_none());
    } else {
        assert_eq!(frame.report.backend, RenderBackend::Cpu);
        assert!(frame.report.fallback.is_some());
    }
}

#[test]
fn renderer_defaults_choose_vulkan_when_a_device_is_available_and_report_actual_execution() {
    let available = VulkanRenderer::new().and_then(|renderer|
        renderer.render(dimensions(), RgbaPixel::WHITE, &[])).is_ok();
    let renderer = Renderer::default();
    let frame = renderer.render(dimensions(), profiled(RgbaPixel::WHITE), &[], RenderSettings::default()).unwrap();
    assert!(frame.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::WHITE));
    if available {
        assert!(matches!(frame.report.backend, RenderBackend::VulkanHardware | RenderBackend::VulkanSoftware));
        assert!(frame.report.device_name.is_some());
        assert!(frame.report.fallback.is_none());
    } else {
        assert_eq!(frame.report.backend, RenderBackend::Cpu);
        assert!(matches!(frame.report.fallback, Some(RenderFallback::VulkanUnavailable(_) | RenderFallback::VulkanFrameFailed(_))));
    }
}

#[test]
fn explicit_cpu_mode_uses_bounded_workers_and_reports_its_reason() {
    let frame = Renderer::software().render(dimensions(), profiled(RgbaPixel::BLACK), &[], RenderSettings::default()).unwrap();
    assert_eq!(frame.report.backend, RenderBackend::Cpu);
    assert_eq!(frame.report.fallback, Some(RenderFallback::SoftwareRequested));
    assert!(frame.report.device_name.is_none());
    let available = std::thread::available_parallelism().map_or(1, |value| value.get());
    assert_eq!(frame.report.workers, available.min(MAX_RENDER_WORKERS).min(LOGICAL_SIDE as usize));
    assert!(frame.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::BLACK));
}

#[test]
fn fractional_profiled_fills_match_independent_physical_pixel_fixture() {
    let red = profiled(RgbaPixel::new(u8::MAX, 0, 0, u8::MAX));
    let fills = [fill(1, 1, 1, 1, red, FillMode::Replace)];
    let settings = RenderSettings { scale: ScaleFactor::new(SCALE_NUMERATOR, SCALE_DENOMINATOR).unwrap(), profile: RgbProfile::DisplayP3 };
    let frame = Renderer::software().render(dimensions(), profiled(RgbaPixel::BLACK), &fills, settings).unwrap();
    assert_eq!(frame.surface.dimensions(), PixelDimensions::new(PHYSICAL_SIDE, PHYSICAL_SIDE).unwrap());
    assert_eq!(frame.settings, settings);
    for y in 0..PHYSICAL_SIDE {
        for x in 0..PHYSICAL_SIDE {
            let expected = if x == SCALE_DENOMINATOR && y == SCALE_DENOMINATOR { RED_IN_P3 } else { RgbaPixel::BLACK };
            assert_eq!(frame.surface.pixel(x, y), Some(expected));
        }
    }
}

#[test]
fn overlapping_fills_preserve_command_order_and_default_to_compute_when_supported() {
    let red = RgbaPixel::new(u8::MAX, 0, 0, u8::MAX);
    let green = RgbaPixel::new(0, u8::MAX, 0, u8::MAX);
    let fills = [fill(0, 0, LOGICAL_SIDE, LOGICAL_SIDE, profiled(red), FillMode::Replace),
        fill(1, 1, 1, 1, profiled(green), FillMode::Replace)];
    let renderer = Renderer::new();
    let frame = renderer.render(dimensions(), profiled(RgbaPixel::BLACK), &fills, RenderSettings::default()).unwrap();
    assert_compute_or_explicit_fallback(&frame);
    for y in 0..LOGICAL_SIDE {
        for x in 0..LOGICAL_SIDE {
            assert_eq!(frame.surface.pixel(x, y), Some(if x == 1 && y == 1 { green } else { red }));
        }
    }
}

#[test]
fn integrated_linear_blending_defaults_to_compute_and_preserves_known_light_value() {
    let white = ProfiledColor::new([1.0; 3], HALF_OPACITY, RgbProfile::Srgb).unwrap();
    let fills = [fill(0, 0, LOGICAL_SIDE, LOGICAL_SIDE, white, FillMode::SourceOver)];
    let frame = Renderer::new().render(dimensions(), profiled(RgbaPixel::BLACK), &fills, RenderSettings::default()).unwrap();
    assert_compute_or_explicit_fallback(&frame);
    let expected = RgbaPixel::new(LINEAR_HALF_WHITE_BYTE, LINEAR_HALF_WHITE_BYTE, LINEAR_HALF_WHITE_BYTE, u8::MAX);
    assert!(frame.surface.pixels().iter().all(|pixel| *pixel == expected));
}

#[test]
fn output_gamut_diagnostic_is_explicit_and_alpha_replacement_is_preserved() {
    let p3_red = ProfiledColor::new([1.0, 0.0, 0.0], 0.0, RgbProfile::DisplayP3).unwrap();
    let fills = [fill(0, 0, LOGICAL_SIDE, LOGICAL_SIDE, p3_red, FillMode::Replace)];
    let frame = Renderer::software().render(dimensions(), profiled(RgbaPixel::BLACK), &fills, RenderSettings::default()).unwrap();
    assert_eq!(frame.report.gamut_clipped_colors, 1);
    assert!(frame.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::new(u8::MAX, 0, 0, 0)));
}

#[test]
fn renderer_clips_negative_and_disjoint_fills_without_changing_other_pixels() {
    let fills = [fill(-1, -1, SCALE_DENOMINATOR, SCALE_DENOMINATOR, profiled(RgbaPixel::WHITE), FillMode::Replace),
        fill(i64::MIN, i64::MIN, 1, 1, profiled(RgbaPixel::WHITE), FillMode::Replace)];
    let frame = Renderer::software().render(dimensions(), profiled(RgbaPixel::BLACK), &fills, RenderSettings::default()).unwrap();
    for y in 0..LOGICAL_SIDE {
        for x in 0..LOGICAL_SIDE {
            assert_eq!(frame.surface.pixel(x,y), Some(if x == 0 && y == 0 { RgbaPixel::WHITE } else { RgbaPixel::BLACK }));
        }
    }
}

#[test]
fn renderer_rejects_collapsed_or_oversized_physical_dimensions_before_work() {
    let tiny = RenderSettings { scale: ScaleFactor::new(1, u32::MAX).unwrap(), ..RenderSettings::default() };
    assert!(matches!(Renderer::software().render(dimensions(), profiled(RgbaPixel::BLACK), &[], tiny), Err(RenderError::Geometry(_))));
    let huge = RenderSettings { scale: ScaleFactor::new(u32::MAX, 1).unwrap(), ..RenderSettings::default() };
    assert!(matches!(Renderer::software().render(dimensions(), profiled(RgbaPixel::BLACK), &[], huge), Err(RenderError::Scaling(_))));
    let area = PixelDimensions::new(TEST_LARGE_SIDE, TEST_LARGE_SIDE).unwrap();
    assert!(matches!(Renderer::software().render(area, profiled(RgbaPixel::BLACK), &[], RenderSettings::default()), Err(RenderError::Surface(_))));
}

#[test]
fn renderer_frames_remain_independent_after_subsequent_renders() {
    let renderer = Renderer::software();
    let first = renderer.render(dimensions(), profiled(RgbaPixel::WHITE), &[], RenderSettings::default()).unwrap();
    let second = renderer.render(dimensions(), profiled(RgbaPixel::BLACK), &[], RenderSettings::default()).unwrap();
    assert!(first.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::WHITE));
    assert!(second.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::BLACK));
}

#[test]
fn excess_transfer_commands_use_compute_without_losing_any_pixels() {
    let count = MAX_VULKAN_JOBS + 1;
    let dimensions = PixelDimensions::new(count as u32, 1).unwrap();
    let fills: Vec<_> = (0..count).map(|index|
        fill(index as i64, 0, 1, 1, profiled(RgbaPixel::WHITE), FillMode::Replace)).collect();
    let frame = Renderer::new().render(dimensions, profiled(RgbaPixel::BLACK), &fills, RenderSettings::default()).unwrap();
    assert_compute_or_explicit_fallback(&frame);
    assert!(frame.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::WHITE));
}

#[test]
fn exceeding_compute_job_budget_falls_back_without_truncating_commands() {
    let count = MAX_VULKAN_PAINT_JOBS + 1;
    let dimensions = PixelDimensions::new(count as u32, 1).unwrap();
    let fills: Vec<_> = (0..count).map(|index|
        fill(index as i64, 0, 1, 1, profiled(RgbaPixel::WHITE), FillMode::Replace)).collect();
    let frame = Renderer::new().render(dimensions, profiled(RgbaPixel::BLACK), &fills, RenderSettings::default()).unwrap();
    assert_eq!(frame.report.technique, RenderTechnique::CpuRaster);
    assert!(frame.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::WHITE));
    assert!(frame.report.fallback.is_some());
}

#[test]
fn subnormal_source_opacity_uses_cpu_to_preserve_transparent_hidden_color() {
    let source = ProfiledColor::new([0.5, 0.2, 0.8], f64::from_bits(1), RgbProfile::Srgb).unwrap();
    let fills = [fill(0, 0, LOGICAL_SIDE, LOGICAL_SIDE, source, FillMode::SourceOver)];
    let frame = Renderer::new().render(dimensions(), profiled(RgbaPixel::TRANSPARENT),
        &fills, RenderSettings::default()).unwrap();
    assert_eq!(frame.report.technique, RenderTechnique::CpuRaster);
    assert!(frame.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::new(128, 51, 204, 0)));
}

#[test]
fn compute_blending_preserves_fractional_geometry_and_unclipped_profile_math() {
    let settings = RenderSettings { scale: ScaleFactor::new(SCALE_NUMERATOR, SCALE_DENOMINATOR).unwrap(),
        profile: RgbProfile::Srgb };
    let p3_red = ProfiledColor::new([1.0, 0.0, 0.0], HALF_OPACITY, RgbProfile::DisplayP3).unwrap();
    let fills = [fill(1, 1, 1, 1, p3_red, FillMode::SourceOver)];
    let background = profiled(RgbaPixel::WHITE);
    let expected = p3_red.source_over(background, RgbProfile::Srgb).color.to_pixel();
    let frame = Renderer::new().render(dimensions(), background, &fills, settings).unwrap();
    assert_compute_or_explicit_fallback(&frame);
    assert_eq!(frame.surface.dimensions(), PixelDimensions::new(PHYSICAL_SIDE, PHYSICAL_SIDE).unwrap());
    for y in 0..PHYSICAL_SIDE {
        for x in 0..PHYSICAL_SIDE {
            let actual = frame.surface.pixel(x, y).unwrap();
            if x == SCALE_DENOMINATOR && y == SCALE_DENOMINATOR {
                assert!(actual.red.abs_diff(expected.red) <= 1);
                assert!(actual.green.abs_diff(expected.green) <= 1);
                assert!(actual.blue.abs_diff(expected.blue) <= 1);
                assert_eq!(actual.alpha, expected.alpha);
            } else { assert_eq!(actual, RgbaPixel::WHITE); }
        }
    }
}

#[test]
fn compute_blends_survive_capacity_growth_shrink_and_renderer_destruction() {
    const GROWN_SIDE: u32 = 8;
    const SHRUNK_SIDE: u32 = 2;
    let renderer = Renderer::new();
    let white = ProfiledColor::new([1.0; 3], HALF_OPACITY, RgbProfile::Srgb).unwrap();
    let red = ProfiledColor::new([1.0, 0.0, 0.0], HALF_OPACITY, RgbProfile::Srgb).unwrap();
    let blue = ProfiledColor::new([0.0, 0.0, 1.0], HALF_OPACITY, RgbProfile::Srgb).unwrap();
    let first = renderer.render(dimensions(), profiled(RgbaPixel::BLACK),
        &[fill(0, 0, LOGICAL_SIDE, LOGICAL_SIDE, white, FillMode::SourceOver)], RenderSettings::default()).unwrap();
    assert_compute_or_explicit_fallback(&first);
    let grown = renderer.render(PixelDimensions::new(GROWN_SIDE, GROWN_SIDE).unwrap(),
        profiled(RgbaPixel::new(0, 0, 255, 255)),
        &[fill(0, 0, GROWN_SIDE, GROWN_SIDE, red, FillMode::SourceOver)], RenderSettings::default()).unwrap();
    assert_compute_or_explicit_fallback(&grown);
    let shrunk = renderer.render(PixelDimensions::new(SHRUNK_SIDE, SHRUNK_SIDE).unwrap(),
        profiled(RgbaPixel::BLACK), &[fill(0, 0, SHRUNK_SIDE, SHRUNK_SIDE, blue, FillMode::SourceOver)],
        RenderSettings::default()).unwrap();
    assert_compute_or_explicit_fallback(&shrunk);
    drop(renderer);
    assert!(first.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::new(188, 188, 188, 255)));
    assert!(grown.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::new(188, 0, 188, 255)));
    assert!(shrunk.surface.pixels().iter().all(|pixel| *pixel == RgbaPixel::new(0, 0, 188, 255)));
}

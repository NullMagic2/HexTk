//! Module: hex_toolkit.tests.verify_hex.h04.gpu
//! Purpose: Prove lavapipe Vulkan detection, transfer ticket lifetimes, and that the shared
//! vector compute shader matches the CPU rasterizer for fill rules, coverage, ordered layers,
//! linear resolves, gradients, clips, affine clips, tiles and parallel recording bands.
//! Created: 2026-11-18
//! Architecture: Every scene is rendered by render_vector_cpu and by lavapipe through
//! VulkanRenderer or the automatic Renderer; single-precision results may differ by one byte.
//! Scenes stay small; the largest is 160x96 so several workgroup bands and tiles are used.

use crate::hex_h04_support::{
    BLUE, GPU_TOLERANCE, GREEN, RED, assert_pixels_close, assert_software_backend, automatic, cpu,
    dims, flatten, lavapipe, point, polygon, polygon_commands, rect, rectangle, scene, solid, srgb,
};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::renderer::{RenderBackend, RenderFallback, Renderer};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::PathFillRule;
use hex_toolkit::vector_render::{
    VectorClipRect, VectorClippedPaintFill, VectorCompositing, VectorCoverage, VectorFill,
    VectorGradientInterpolation, VectorGradientSpread, VectorGradientStop, VectorLinearGradient,
    VectorPaint, VectorPaintFill, VectorRadialGradient, VectorScene,
};
use hex_toolkit::vector_transform::VectorTransform;
use hex_toolkit::vulkan::{
    MAX_VECTOR_RECORDING_WORKERS, VECTOR_WORKGROUP_SIDE, VulkanError, VulkanFillJob,
    VulkanShaderKind,
};
use std::f64::consts::FRAC_PI_6;
use std::sync::Arc;

fn compare(renderer: &hex_toolkit::vulkan::VulkanRenderer, scene: &VectorScene) {
    let gpu = renderer.render_vector(scene).unwrap();
    assert_eq!(gpu.dimensions(), scene.dimensions());
    assert_pixels_close(gpu.pixels(), cpu(scene).pixels(), GPU_TOLERANCE);
}

fn translucent(pixel: RgbaPixel, alpha: f64) -> ProfiledColor {
    let color = srgb(pixel);
    ProfiledColor::new(color.channels(), alpha, RgbProfile::Srgb).unwrap()
}

fn stop(offset: f64, pixel: RgbaPixel) -> VectorGradientStop {
    VectorGradientStop {
        offset,
        color: srgb(pixel),
    }
}

fn paint_fill(
    path: Arc<hex_toolkit::vector_path::FlattenedPath>,
    paint: VectorPaint,
) -> VectorPaintFill {
    VectorPaintFill {
        path,
        paint,
        rule: PathFillRule::NonZero,
    }
}

#[test]
fn lavapipe_detection_reports_software_identity_and_prepares_shaders() {
    let renderer = lavapipe();
    let info = renderer.info().clone();
    assert!(info.device_name.to_ascii_lowercase().contains("llvmpipe"));
    assert!(info.api_version >= ash::vk::API_VERSION_1_1);
    assert!(renderer.is_available());
    renderer
        .prepare_shader(VulkanShaderKind::VectorFill)
        .unwrap();
    renderer
        .prepare_shader(VulkanShaderKind::OrderedPaint)
        .unwrap();
    let mut owner = renderer;
    assert!(
        !owner.recover_after_device_loss().unwrap(),
        "a live owner is kept"
    );
    assert_eq!(owner.info(), &info);
    drop(owner);
    let again = lavapipe();
    assert_eq!(
        again.info(),
        &info,
        "reprobing selects the same software device"
    );
    assert_eq!(VECTOR_WORKGROUP_SIDE, 8);
    assert_eq!(MAX_VECTOR_RECORDING_WORKERS, 4);
    let automatic = automatic();
    assert_eq!(automatic.vulkan_info(), Some(&info));
    automatic
        .prepare_vulkan_shader(VulkanShaderKind::VectorFill)
        .unwrap();
    let mut software = Renderer::software();
    assert!(software.vulkan_info().is_none());
    assert!(
        software
            .prepare_vulkan_shader(VulkanShaderKind::VectorFill)
            .is_err()
    );
    software.retry_vulkan().unwrap();
    assert_eq!(software.vulkan_info(), Some(&info));
}

#[test]
fn transfer_tickets_keep_readback_storage_through_discard_and_owner_drop() {
    let renderer = lavapipe();
    let jobs = [VulkanFillJob {
        rectangle: rect(1, 0, 1, 1),
        pixel: RED,
    }];
    let mut first = renderer.submit(dims(3, 1), BLUE, &jobs).unwrap();
    let second = renderer.submit(dims(2, 2), GREEN, &[]).unwrap();
    let third = renderer.submit(dims(1, 1), RED, &[]).unwrap();
    assert!(matches!(
        renderer.submit(dims(1, 1), RED, &[]),
        Err(VulkanError::Backpressure)
    ));
    second.discard().unwrap();
    let fourth = renderer.submit(dims(4, 1), GREEN, &jobs).unwrap();
    drop(renderer);
    assert_eq!(fourth.wait().unwrap().pixels(), [GREEN, RED, GREEN, GREEN]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let frame = loop {
        if let Some(frame) = first.try_complete().unwrap() {
            break frame;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    };
    assert_eq!(frame.pixels(), [BLUE, RED, BLUE]);
    assert!(matches!(
        first.try_complete(),
        Err(VulkanError::TicketCompleted)
    ));
    assert!(matches!(
        first.try_discard(),
        Err(VulkanError::TicketCompleted)
    ));
    let mut third = third;
    while !third.try_discard().unwrap() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
}

#[test]
fn vector_fill_shader_matches_cpu_rules_coverage_and_ordered_layers() {
    let renderer = lavapipe();
    let mut nested = polygon_commands(&[(0.0, 0.0), (12.0, 0.0), (12.0, 12.0), (0.0, 12.0)]);
    nested.extend(polygon_commands(&[
        (3.0, 3.0),
        (9.0, 3.0),
        (9.0, 9.0),
        (3.0, 9.0),
    ]));
    let nested = Arc::new(flatten(nested));
    for rule in [PathFillRule::NonZero, PathFillRule::EvenOdd] {
        for coverage in [VectorCoverage::Center, VectorCoverage::FourSamples] {
            let fill = VectorFill {
                path: nested.clone(),
                color: srgb(RED),
                rule,
            };
            compare(&renderer, &scene(14, 13, BLUE, coverage, &[fill]));
        }
    }
    let layers = [
        solid(polygon(&[(0.5, 0.25), (13.0, 2.0), (6.0, 12.5)]), RED),
        VectorFill {
            path: rectangle(2.25, 1.5, 7.5, 6.25),
            color: translucent(GREEN, 0.4),
            rule: PathFillRule::NonZero,
        },
        VectorFill {
            path: polygon(&[(4.0, 4.0), (14.0, 6.0), (4.0, 11.0)]),
            color: translucent(RgbaPixel::new(30, 90, 200, 255), 0.7),
            rule: PathFillRule::NonZero,
        },
    ];
    let background = RgbaPixel::new(17, 89, 203, 140);
    for coverage in [VectorCoverage::Center, VectorCoverage::FourSamples] {
        let prepared = scene(14, 13, background, coverage, &layers);
        compare(&renderer, &prepared);
        compare(
            &renderer,
            &prepared.with_compositing(VectorCompositing::LinearSamples),
        );
    }
    let reversed: Vec<_> = layers.iter().rev().cloned().collect();
    compare(
        &renderer,
        &scene(14, 13, background, VectorCoverage::FourSamples, &reversed),
    );
    let p3 = VectorScene::prepare(
        dims(6, 6),
        RgbaPixel::BLACK,
        RgbProfile::DisplayP3,
        VectorCoverage::FourSamples,
        &layers,
    )
    .unwrap();
    compare(&renderer, &p3);
}

#[test]
fn vector_compositing_preserves_uncovered_and_zero_alpha_bytes_exactly() {
    let renderer = automatic();
    let hidden = RgbaPixel::new(31, 107, 233, 0);
    let invisible = VectorFill {
        path: rectangle(0.0, 0.0, 2.0, 1.0),
        color: ProfiledColor::new([1.0, 0.0, 0.0], 0.0, RgbProfile::Srgb).unwrap(),
        rule: PathFillRule::NonZero,
    };
    let half = VectorFill {
        path: rectangle(2.0, 0.0, 1.0, 1.0),
        color: translucent(RgbaPixel::WHITE, 0.5),
        rule: PathFillRule::NonZero,
    };
    for compositing in [
        VectorCompositing::QuantizedLayers,
        VectorCompositing::LinearSamples,
    ] {
        let prepared = scene(
            4,
            1,
            hidden,
            VectorCoverage::FourSamples,
            &[invisible.clone(), half.clone()],
        )
        .with_compositing(compositing);
        let frame = renderer.render_vector(&prepared).unwrap();
        assert_software_backend(frame.report.backend);
        assert_eq!(frame.report.compositing, compositing);
        assert!(frame.report.fallback.is_none());
        let pixels = frame.surface().pixels();
        assert_eq!(pixels[0], hidden, "zero alpha leaves hidden RGB untouched");
        assert_eq!(pixels[3], hidden, "uncovered pixels keep their bytes");
        assert_eq!(pixels[2], RgbaPixel::new(255, 255, 255, 128));
        assert_eq!(frame.output_profile, RgbProfile::Srgb);
        assert_eq!(frame.coverage, VectorCoverage::FourSamples);
    }
}

#[test]
fn gradient_shaders_match_cpu_linear_radial_spread_and_hard_stop_sampling() {
    let renderer = lavapipe();
    let path = rectangle(0.0, 0.0, 16.0, 6.0);
    let stops = vec![
        stop(0.0, RED),
        stop(0.4, RED),
        stop(0.4, GREEN),
        stop(1.0, RgbaPixel::new(20, 40, 250, 128)),
    ];
    let mut fills = Vec::new();
    for spread in [
        VectorGradientSpread::Pad,
        VectorGradientSpread::Repeat,
        VectorGradientSpread::Reflect,
    ] {
        let linear =
            VectorLinearGradient::new(point(2.0, 1.0), point(8.0, 4.0), spread, stops.clone())
                .unwrap();
        fills.push(vec![paint_fill(
            path.clone(),
            VectorPaint::LinearGradient(linear),
        )]);
        let radial =
            VectorRadialGradient::new(point(8.0, 3.0), 3.5, spread, stops.clone()).unwrap();
        fills.push(vec![paint_fill(
            path.clone(),
            VectorPaint::RadialGradient(radial),
        )]);
    }
    let encoded = VectorLinearGradient::new(
        point(0.0, 0.0),
        point(16.0, 0.0),
        VectorGradientSpread::Pad,
        vec![stop(0.0, RgbaPixel::BLACK), stop(1.0, RgbaPixel::WHITE)],
    )
    .unwrap()
    .with_interpolation(VectorGradientInterpolation::EncodedSrgb)
    .unwrap();
    fills.push(vec![paint_fill(
        path.clone(),
        VectorPaint::LinearGradient(encoded),
    )]);
    let focal = VectorRadialGradient::new_two_circle(
        point(5.0, 3.0),
        0.5,
        point(9.0, 3.0),
        4.0,
        VectorGradientSpread::Pad,
        stops.clone(),
    )
    .unwrap();
    fills.push(vec![
        paint_fill(path.clone(), VectorPaint::Solid(srgb(BLUE))),
        paint_fill(
            polygon(&[(1.0, 0.5), (15.0, 1.0), (8.0, 5.5)]),
            VectorPaint::RadialGradient(focal),
        ),
    ]);
    let sheared =
        VectorRadialGradient::new(point(4.0, 3.0), 2.0, VectorGradientSpread::Reflect, stops)
            .unwrap()
            .transformed(VectorTransform::new(1.5, 0.5, 0.0, 1.0, 2.0, 0.0).unwrap())
            .unwrap();
    fills.push(vec![paint_fill(
        path.clone(),
        VectorPaint::RadialGradient(sheared),
    )]);
    for scene_fills in fills {
        for coverage in [VectorCoverage::Center, VectorCoverage::FourSamples] {
            let prepared = VectorScene::prepare_paints(
                dims(16, 6),
                RgbaPixel::BLACK,
                RgbProfile::Srgb,
                coverage,
                &scene_fills,
            )
            .unwrap();
            compare(&renderer, &prepared);
            compare(
                &renderer,
                &prepared.with_compositing(VectorCompositing::LinearSamples),
            );
        }
    }
}

#[test]
fn clip_and_affine_clip_shaders_match_cpu_sample_admission() {
    let renderer = lavapipe();
    let fills = [
        solid(rectangle(0.0, 0.0, 12.0, 8.0), RED)
            .with_clip(VectorClipRect::new(1.5, 0.25, 7.75, 6.5).unwrap()),
        solid(polygon(&[(2.0, 1.0), (11.0, 2.0), (5.0, 7.5)]), GREEN)
            .with_clip(VectorClipRect::new(4.0, 0.0, 4.0, 8.0).unwrap()),
        solid(rectangle(6.0, 2.0, 5.0, 5.0), BLUE).unclipped(),
    ];
    for coverage in [VectorCoverage::Center, VectorCoverage::FourSamples] {
        let prepared = VectorScene::prepare_clipped(
            dims(12, 8),
            RgbaPixel::WHITE,
            RgbProfile::Srgb,
            coverage,
            &fills,
        )
        .unwrap();
        compare(&renderer, &prepared);
    }
    let rotate = VectorTransform::rotation(FRAC_PI_6)
        .unwrap()
        .then(VectorTransform::translation(5.0, 1.0).unwrap())
        .unwrap();
    let clipped = VectorClippedPaintFill::from(
        solid(rectangle(0.0, 0.0, 8.0, 6.0), RED)
            .with_clip(VectorClipRect::new(1.0, 1.0, 6.0, 4.0).unwrap()),
    );
    let affine = clipped.transformed_affine(rotate).unwrap();
    let clip = affine.clip.unwrap();
    assert_eq!(clip.rectangle().bounds(), [1.0, 1.0, 6.0, 4.0]);
    assert!(clip.contains(rotate.apply(point(3.0, 2.0)).unwrap()));
    assert!(!clip.contains(rotate.apply(point(7.0, 2.0)).unwrap()));
    let prepared = VectorScene::prepare_transformed_paints(
        dims(12, 10),
        RgbaPixel::WHITE,
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &[affine],
    )
    .unwrap();
    let surface = cpu(&prepared);
    let inner = rotate.apply(point(3.0, 2.0)).unwrap();
    assert_eq!(surface.pixel(inner.x() as u32, inner.y() as u32), Some(RED));
    let outer = rotate.apply(point(7.0, 3.0)).unwrap();
    assert_eq!(
        surface.pixel(outer.x() as u32, outer.y() as u32),
        Some(RgbaPixel::WHITE),
        "the path covers it but the rotated clip does not"
    );
    compare(&renderer, &prepared);
}

#[test]
fn tiled_banded_scenes_reuse_resources_and_keep_earlier_frames_independent() {
    let renderer = lavapipe();
    let fills: Vec<_> = (0..30)
        .map(|index| {
            let x = f64::from(index * 5 % 150);
            let y = f64::from(index * 7 % 80);
            VectorFill {
                path: polygon(&[(x, y), (x + 13.5, y + 2.25), (x + 4.75, y + 15.0)]),
                color: translucent(
                    [RED, GREEN, BLUE][index as usize % 3],
                    0.35 + f64::from(index % 5) * 0.15,
                ),
                rule: if index % 2 == 0 {
                    PathFillRule::NonZero
                } else {
                    PathFillRule::EvenOdd
                },
            }
        })
        .collect();
    let large = scene(
        160,
        96,
        RgbaPixel::BLACK,
        VectorCoverage::FourSamples,
        &fills,
    );
    let first = renderer.render_vector(&large).unwrap();
    assert_pixels_close(first.pixels(), cpu(&large).pixels(), GPU_TOLERANCE);
    let small = scene(9, 7, GREEN, VectorCoverage::Center, &fills[..3]);
    compare(&renderer, &small);
    let empty = scene(
        33,
        17,
        RgbaPixel::new(1, 2, 3, 4),
        VectorCoverage::Center,
        &[],
    );
    let blank = renderer.render_vector(&empty).unwrap();
    assert!(
        blank
            .pixels()
            .iter()
            .all(|pixel| *pixel == RgbaPixel::new(1, 2, 3, 4))
    );
    let dense = scene(
        64,
        32,
        BLUE,
        VectorCoverage::Center,
        &[solid(rectangle(-10.0, -10.0, 100.0, 100.0), RED)],
    );
    let flat = renderer.render_vector(&dense).unwrap();
    assert!(flat.pixels().iter().all(|pixel| *pixel == RED));
    let again = renderer
        .render_vector(&large.with_compositing(VectorCompositing::LinearSamples))
        .unwrap();
    assert_eq!(again.dimensions(), dims(160, 96));
    drop(renderer);
    assert_pixels_close(
        first.pixels(),
        cpu(&scene(
            160,
            96,
            RgbaPixel::BLACK,
            VectorCoverage::FourSamples,
            &fills,
        ))
        .pixels(),
        GPU_TOLERANCE,
    );
}

#[test]
fn automatic_vector_selection_reports_actual_backend_and_explicit_cpu_identity() {
    let fills = [solid(polygon(&[(0.5, 0.5), (7.0, 1.0), (3.0, 6.5)]), RED)];
    let prepared = scene(8, 7, BLUE, VectorCoverage::FourSamples, &fills);
    let automatic = automatic();
    let gpu = automatic.render_vector(&prepared).unwrap();
    assert_eq!(gpu.report.backend, RenderBackend::VulkanSoftware);
    assert_eq!(
        gpu.report.device_name.as_deref(),
        Some(automatic.vulkan_info().unwrap().device_name.as_str())
    );
    let software = Renderer::software().render_vector(&prepared).unwrap();
    assert_eq!(software.report.backend, RenderBackend::Cpu);
    assert_eq!(
        software.report.fallback,
        Some(RenderFallback::SoftwareRequested)
    );
    assert!(software.report.device_name.is_none());
    assert_eq!(
        software.report.compositing,
        VectorCompositing::QuantizedLayers
    );
    assert_eq!(software.surface().pixels(), cpu(&prepared).pixels());
    assert_pixels_close(
        gpu.surface().pixels(),
        software.surface().pixels(),
        GPU_TOLERANCE,
    );
    let owned = software.into_surface();
    drop(prepared);
    assert_eq!(
        owned.dimensions(),
        dims(8, 7),
        "results outlive the prepared scene"
    );
}

#[test]
fn maximum_fill_and_edge_scenes_address_the_shared_shader_prefix() {
    let renderer = lavapipe();
    let fills: Vec<_> = (0..hex_toolkit::vector_render::MAX_VECTOR_FILL_JOBS)
        .map(|index| {
            let x = (index % 32) as f64;
            let y = (index / 32) as f64;
            let shade = (index % 251) as u8;
            solid(
                rectangle(x, y, 1.0, 1.0),
                RgbaPixel::new(shade, 255 - shade, 7, 255),
            )
        })
        .collect();
    let full = scene(32, 32, BLUE, VectorCoverage::Center, &fills);
    assert_eq!(
        full.jobs(),
        hex_toolkit::vector_render::MAX_VECTOR_FILL_JOBS
    );
    let gpu = renderer.render_vector(&full).unwrap();
    assert_eq!(
        gpu.pixels(),
        cpu(&full).pixels(),
        "opaque center coverage is exact"
    );
    assert_eq!(
        gpu.pixel(31, 31),
        Some(RgbaPixel::new(
            (1023 % 251) as u8,
            255 - (1023 % 251) as u8,
            7,
            255
        ))
    );
    let mut ring = vec![hex_toolkit::vector_path::PathCommand::Move(point(8.0, 0.5))];
    let edges = hex_toolkit::vector_render::MAX_VECTOR_GPU_EDGES;
    for index in 1..edges {
        let angle = std::f64::consts::TAU * index as f64 / edges as f64;
        ring.push(hex_toolkit::vector_path::PathCommand::Line(point(
            8.0 + 7.5 * angle.cos(),
            8.0 + 7.5 * angle.sin(),
        )));
    }
    let circle = Arc::new(flatten(ring));
    assert_eq!(circle.fill_edge_count(), edges);
    let disc = scene(
        16,
        16,
        BLUE,
        VectorCoverage::FourSamples,
        &[solid(circle, RED)],
    );
    assert_eq!(disc.edges(), edges);
    compare(&renderer, &disc);
}

#[test]
fn ordered_paint_pool_reuses_buffers_and_refusals_do_not_poison_the_owner() {
    let renderer = lavapipe();
    let replace =
        |x: i64, pixel| hex_toolkit::vulkan::VulkanPaintJob::replace(rect(x, 0, 1, 1), pixel);
    let first = renderer
        .render_painted(dims(3, 1), BLUE, &[replace(0, RED), replace(2, GREEN)])
        .unwrap();
    assert_eq!(first.pixels(), [RED, BLUE, GREEN]);
    let excess = vec![replace(0, RED); hex_toolkit::vulkan::MAX_VULKAN_PAINT_JOBS + 1];
    assert!(matches!(
        renderer.render_painted(dims(1, 1), BLUE, &excess),
        Err(VulkanError::TooManyPaintJobs)
    ));
    let bad = hex_toolkit::vulkan::VulkanPaintJob {
        alpha: f32::NAN,
        ..hex_toolkit::vulkan::VulkanPaintJob::source_over(rect(0, 0, 1, 1), [0.5; 3], 0.5).unwrap()
    };
    assert!(matches!(
        renderer.render_painted(dims(1, 1), BLUE, &[bad]),
        Err(VulkanError::InvalidPaintColor)
    ));
    assert!(
        renderer.is_available(),
        "input refusals keep the device usable"
    );
    for (width, height) in [(40, 9), (2, 2), (70, 33), (3, 1)] {
        let frame = renderer
            .render_painted(dims(width, height), GREEN, &[replace(1, RED)])
            .unwrap();
        assert_eq!(frame.pixels().len(), (width * height) as usize);
        assert_eq!(frame.pixel(1, 0), Some(RED));
        assert_eq!(frame.pixel(width - 1, height - 1), Some(GREEN));
    }
    drop(renderer);
    assert_eq!(
        first.pixels(),
        [RED, BLUE, GREEN],
        "readbacks own their pixels"
    );
}

#[test]
fn focal_spreads_encoded_radials_and_display_p3_gradients_match_cpu() {
    let renderer = lavapipe();
    let path = rectangle(0.0, 0.0, 12.0, 8.0);
    let stops = vec![
        stop(0.0, RgbaPixel::new(250, 30, 10, 255)),
        stop(0.3, RgbaPixel::new(20, 220, 40, 200)),
        stop(1.0, RgbaPixel::new(10, 40, 230, 255)),
    ];
    let mut paints = Vec::new();
    for spread in [VectorGradientSpread::Repeat, VectorGradientSpread::Reflect] {
        paints.push(VectorPaint::RadialGradient(
            VectorRadialGradient::new_two_circle(
                point(5.0, 4.0),
                0.5,
                point(6.0, 4.5),
                3.0,
                spread,
                stops.clone(),
            )
            .unwrap(),
        ));
    }
    let encoded_stops = vec![stop(0.0, RgbaPixel::BLACK), stop(1.0, RgbaPixel::WHITE)];
    paints.push(VectorPaint::RadialGradient(
        VectorRadialGradient::new(
            point(6.0, 4.0),
            5.0,
            VectorGradientSpread::Pad,
            encoded_stops,
        )
        .unwrap()
        .with_interpolation(VectorGradientInterpolation::EncodedSrgb)
        .unwrap(),
    ));
    let p3_stop = VectorGradientStop {
        offset: 1.0,
        color: ProfiledColor::new([0.0, 1.0, 0.0], 1.0, RgbProfile::DisplayP3).unwrap(),
    };
    paints.push(VectorPaint::LinearGradient(
        VectorLinearGradient::new(
            point(0.0, 0.0),
            point(12.0, 8.0),
            VectorGradientSpread::Pad,
            vec![stop(0.0, RED), p3_stop],
        )
        .unwrap(),
    ));
    for paint in paints {
        for output in [RgbProfile::Srgb, RgbProfile::DisplayP3] {
            let clipped = paint_fill(path.clone(), paint.clone())
                .with_clip(VectorClipRect::new(0.5, 0.25, 11.0, 7.5).unwrap());
            let prepared = VectorScene::prepare_clipped_paints(
                dims(12, 8),
                RgbaPixel::new(5, 5, 5, 255),
                output,
                VectorCoverage::FourSamples,
                &[clipped],
            )
            .unwrap();
            compare(&renderer, &prepared);
            compare(
                &renderer,
                &prepared.with_compositing(VectorCompositing::LinearSamples),
            );
        }
    }
}

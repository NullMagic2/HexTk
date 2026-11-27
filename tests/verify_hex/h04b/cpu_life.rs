//! Module: hex_toolkit.tests.verify_hex.h04b.cpu_life
//! Purpose: Prove prepared-scene and CPU raster lifecycles and bounds: binary32 storage widened
//! exactly, scenes that own their geometry and render identically across threads, repeats and
//! backends, ICC final output of transparent backgrounds, offscreen winding and clip extremes,
//! tile bins at tile borders, reusable stroke geometry, logical scenes and transformed gradients
//! through reuse, and renderer reports with structured export refusals.
//! Created: 2026-11-25
//! Architecture: CPU output is the reference; every scene is also rendered on lavapipe within
//! the documented single-precision tolerance. Exports use translucent scenes or curve work above
//! the cap, so they are refused before any exportable allocation.

use crate::hex_h04b_support::*;
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::renderer::{GpuRenderError, RenderBackend, RenderFallback, Renderer};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_cpu::{render_vector_cpu, render_vector_cpu_with_icc};
use hex_toolkit::vector_path::{FlattenedPath, PathCommand, PathFillRule};
use hex_toolkit::vector_render::{
    MAX_VECTOR_GPU_COORDINATE, VECTOR_TILE_SIDE, VectorClipRect, VectorCompositing, VectorCoverage,
    VectorFill, VectorGradientSpread, VectorGradientStop, VectorLinearGradient, VectorPaint,
    VectorPaintFill, VectorRadialGradient, VectorRenderError, VectorScene,
};
use hex_toolkit::vector_stroke::{
    StrokeCap, StrokeDash, StrokeGeometry, StrokeJoin, StrokeOptions,
};
use hex_toolkit::vector_transform::{LogicalVectorScene, VectorTransform};
use hex_toolkit::vulkan::dma_buf::{VulkanDmaBufError, VulkanDmaBufFormat, VulkanDmaBufIccOutput};
use std::sync::Arc;

fn point_at(x: f64, y: f64) -> hex_toolkit::vector_path::PathPoint {
    point(x, y)
}

fn stop(offset: f64, pixel: RgbaPixel) -> VectorGradientStop {
    VectorGradientStop {
        offset,
        color: srgb(pixel),
    }
}

fn stops() -> Vec<VectorGradientStop> {
    vec![stop(0.0, RED), stop(0.4, GREEN), stop(1.0, BLUE)]
}

fn gpu_matches_cpu(renderer: &hex_toolkit::vulkan::VulkanRenderer, scene: &VectorScene) {
    let gpu = renderer.render_vector(scene).unwrap();
    assert_pixels_close(gpu.pixels(), cpu(scene).pixels(), GPU_TOLERANCE);
}

#[test]
fn scenes_store_binary32_geometry_and_own_it_after_every_input_drops() {
    // 0.5 + 2^-30 is not a binary32 value: stored as 0.5, the edge passes through the pixel
    // center, which the inclusive predicates count as covered.
    let nudge = 0.5 + f64::powi(2.0, -30);
    let path = polygon(&[(nudge, nudge), (2.0, nudge), (2.0, 2.0), (nudge, 2.0)]);
    let prepared = scene(
        2,
        2,
        BLUE,
        VectorCoverage::Center,
        &[solid(Arc::clone(&path), RED)],
    );
    assert_eq!(
        Arc::strong_count(&path),
        1,
        "the scene keeps no path reference"
    );
    drop(path);
    let reference = render_vector_cpu(&prepared).unwrap();
    assert_eq!(
        reference.pixels(),
        [RED; 4],
        "stored binary32 vertices are widened exactly"
    );
    let renderer = lavapipe();
    assert_eq!(
        renderer.render_vector(&prepared).unwrap().pixels(),
        reference.pixels()
    );
    let shared = Arc::new(prepared);
    let threads: Vec<_> = (0..3)
        .map(|_| {
            let scene = Arc::clone(&shared);
            std::thread::spawn(move || render_vector_cpu(&scene).unwrap())
        })
        .collect();
    for thread in threads {
        assert_eq!(thread.join().unwrap().pixels(), reference.pixels());
    }
    assert_eq!(
        render_vector_cpu(&shared).unwrap().pixels(),
        reference.pixels(),
        "repeatable"
    );
    assert_no_gpu_node();
}

/// Clipped linear and radial gradients, translucent solids and an EvenOdd overlap.
fn kitchen_sink(background: RgbaPixel, compositing: VectorCompositing) -> VectorScene {
    let linear = VectorLinearGradient::new(
        point_at(0.0, 0.0),
        point_at(20.0, 4.0),
        VectorGradientSpread::Pad,
        stops(),
    )
    .unwrap();
    let radial = VectorRadialGradient::new(
        point_at(10.0, 8.0),
        5.0,
        VectorGradientSpread::Reflect,
        stops(),
    )
    .unwrap();
    let translucent = ProfiledColor::new([0.2, 0.9, 0.5], 0.4, RgbProfile::Srgb).unwrap();
    let fills = [
        VectorPaintFill {
            path: rectangle(0.0, 0.0, 20.0, 8.0),
            paint: VectorPaint::LinearGradient(linear),
            rule: PathFillRule::NonZero,
        }
        .with_clip(VectorClipRect::new(1.5, 0.0, 18.25, 16.0).unwrap()),
        VectorPaintFill {
            path: polygon(&[(2.0, 15.0), (10.0, 1.0), (18.0, 15.0)]),
            paint: VectorPaint::RadialGradient(radial),
            rule: PathFillRule::NonZero,
        }
        .unclipped(),
        VectorPaintFill {
            path: Arc::new(flatten(
                [
                    crate::hex_h04_support::polygon_commands(&[
                        (4.0, 4.0),
                        (16.0, 4.0),
                        (16.0, 12.0),
                        (4.0, 12.0),
                    ]),
                    crate::hex_h04_support::polygon_commands(&[
                        (8.0, 6.0),
                        (12.0, 6.0),
                        (12.0, 10.0),
                        (8.0, 10.0),
                    ]),
                ]
                .concat(),
            )),
            paint: VectorPaint::Solid(translucent),
            rule: PathFillRule::EvenOdd,
        }
        .unclipped(),
    ];
    VectorScene::prepare_clipped_paints(
        dims(20, 16),
        background,
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &fills,
    )
    .unwrap()
    .with_compositing(compositing)
}

#[test]
fn composite_scenes_render_identically_across_threads_repeats_and_backends() {
    let renderer = lavapipe();
    for compositing in [
        VectorCompositing::QuantizedLayers,
        VectorCompositing::LinearSamples,
    ] {
        for background in [
            RgbaPixel::new(30, 40, 50, 255),
            RgbaPixel::new(30, 40, 50, 90),
        ] {
            let prepared = Arc::new(kitchen_sink(background, compositing));
            let reference = render_vector_cpu(&prepared).unwrap();
            let threads: Vec<_> = (0..3)
                .map(|_| {
                    let scene = Arc::clone(&prepared);
                    std::thread::spawn(move || render_vector_cpu(&scene).unwrap())
                })
                .collect();
            for thread in threads {
                assert_eq!(thread.join().unwrap().pixels(), reference.pixels());
            }
            gpu_matches_cpu(&renderer, &prepared);
            gpu_matches_cpu(&renderer, &prepared);
            assert_eq!(
                render_vector_cpu(&prepared).unwrap().pixels(),
                reference.pixels()
            );
        }
    }
    assert_no_gpu_node();
}

#[test]
fn icc_final_output_converts_transparent_backgrounds_and_keeps_straight_alpha() {
    let profile = linear_icc();
    let background = RgbaPixel::new(40, 160, 220, 0);
    let expected_rgb = profile
        .from_color(ProfiledColor::from_pixel(background, RgbProfile::Srgb))
        .unwrap()
        .channels
        .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
    let renderer = lavapipe();
    let output = VulkanDmaBufIccOutput::new(&profile).unwrap();
    for compositing in [
        VectorCompositing::QuantizedLayers,
        VectorCompositing::LinearSamples,
    ] {
        let prepared = scene(
            6,
            4,
            background,
            VectorCoverage::FourSamples,
            &[solid(rectangle(0.0, 0.0, 2.0, 4.0), RED)],
        )
        .with_compositing(compositing);
        let final_cpu = render_vector_cpu_with_icc(&prepared, Arc::clone(&profile)).unwrap();
        let unpainted = final_cpu.pixel(5, 3).unwrap();
        assert_eq!(unpainted.alpha, 0, "straight alpha stays zero");
        assert_eq!(
            [unpainted.red, unpainted.green, unpainted.blue],
            expected_rgb,
            "hidden background RGB is encoded in the output profile, not dropped"
        );
        let painted = final_cpu.pixel(0, 0).unwrap();
        assert_eq!(painted.alpha, 255);
        let gpu = renderer.render_vector_gpu_icc(&prepared, &output).unwrap();
        assert_pixels_close(gpu.pixels(), final_cpu.pixels(), GPU_TOLERANCE);
    }
    assert_no_gpu_node();
}

#[test]
fn offscreen_winding_and_clip_extremes_follow_the_packed_bounds() {
    let renderer = lavapipe();
    let enclosing = scene(
        4,
        4,
        BLUE,
        VectorCoverage::Center,
        &[solid(rectangle(-100.0, -100.0, 200.0, 200.0), RED)],
    );
    assert_eq!(
        cpu(&enclosing).pixels(),
        [RED; 16],
        "edges entirely offscreen still wind"
    );
    gpu_matches_cpu(&renderer, &enclosing);
    let outside = scene(
        4,
        4,
        BLUE,
        VectorCoverage::FourSamples,
        &[solid(rectangle(10.0, 0.0, 2.0, 2.0), RED)],
    );
    assert_eq!(cpu(&outside).pixels(), [BLUE; 16]);
    gpu_matches_cpu(&renderer, &outside);
    let clipped = |clip: VectorClipRect| {
        VectorScene::prepare_clipped(
            dims(4, 4),
            BLUE,
            RgbProfile::Srgb,
            VectorCoverage::Center,
            &[solid(rectangle(-1.0, -1.0, 6.0, 6.0), RED).with_clip(clip)],
        )
        .unwrap()
    };
    let empty = clipped(VectorClipRect::new(1.0, 1.0, 1.0, 3.0).unwrap());
    assert_eq!(
        cpu(&empty).pixels(),
        [BLUE; 16],
        "an empty clip admits no sample"
    );
    let half_open = clipped(VectorClipRect::new(0.0, 0.0, 3.5, 4.0).unwrap());
    let surface = cpu(&half_open);
    assert_eq!(surface.pixel(2, 0), Some(RED));
    assert_eq!(
        surface.pixel(3, 0),
        Some(BLUE),
        "the maximum edge is exclusive"
    );
    let huge = clipped(
        VectorClipRect::new(
            -MAX_VECTOR_GPU_COORDINATE,
            -MAX_VECTOR_GPU_COORDINATE,
            MAX_VECTOR_GPU_COORDINATE,
            MAX_VECTOR_GPU_COORDINATE,
        )
        .unwrap(),
    );
    assert_eq!(cpu(&huge).pixels(), [RED; 16]);
    for prepared in [&empty, &half_open, &huge] {
        gpu_matches_cpu(&renderer, prepared);
    }
    assert!(matches!(
        VectorClipRect::new(0.0, 0.0, MAX_VECTOR_GPU_COORDINATE * 2.0, 1.0),
        Err(VectorRenderError::CoordinateLimit)
    ));
    assert!(matches!(
        VectorClipRect::new(2.0, 0.0, 1.0, 1.0),
        Err(VectorRenderError::InvalidClipBounds)
    ));
    assert_no_gpu_node();
}

#[test]
fn tile_bins_cover_fills_on_tile_borders_in_frames_wider_than_one_tile() {
    let side = f64::from(VECTOR_TILE_SIDE);
    let width = 3 * VECTOR_TILE_SIDE;
    let height = VECTOR_TILE_SIDE + 8;
    let mut fills: Vec<VectorFill> = (0..96)
        .map(|index| {
            let x = (index % 24) as f64 * 4.0;
            let y = (index / 24) as f64 * 10.0;
            solid(rectangle(x, y, 3.0, 3.0), [RED, GREEN, BLUE][index % 3])
        })
        .collect();
    // Slivers exactly on and straddling the tile borders.
    fills.push(solid(
        rectangle(side - 1.0, 0.0, 2.0, f64::from(height)),
        RGBA_YELLOW,
    ));
    fills.push(solid(rectangle(2.0 * side, 4.0, 0.25, 30.0), RGBA_YELLOW));
    fills.push(solid(
        polygon(&[
            (side, side),
            (2.0 * side, side - 6.0),
            (3.0 * side, f64::from(height)),
        ]),
        RED,
    ));
    let prepared = scene(
        width,
        height,
        RgbaPixel::new(5, 5, 5, 255),
        VectorCoverage::FourSamples,
        &fills,
    );
    let reference = cpu(&prepared);
    assert_eq!(reference.pixel(VECTOR_TILE_SIDE - 1, 39), Some(RGBA_YELLOW));
    assert_eq!(reference.pixel(VECTOR_TILE_SIDE, 39), Some(RGBA_YELLOW));
    let renderer = lavapipe();
    for _ in 0..2 {
        gpu_matches_cpu(&renderer, &prepared);
    }
    let rebuilt = scene(
        width,
        height,
        RgbaPixel::new(5, 5, 5, 255),
        VectorCoverage::FourSamples,
        &fills,
    );
    assert_eq!(
        rebuilt.storage_bytes(),
        prepared.storage_bytes(),
        "preparation is deterministic"
    );
    assert_eq!(cpu(&rebuilt).pixels(), reference.pixels());
    assert_no_gpu_node();
}

const RGBA_YELLOW: RgbaPixel = RgbaPixel::new(250, 230, 10, 255);

fn open_line(points: &[(f64, f64)]) -> FlattenedPath {
    let mut commands = vec![PathCommand::Move(point(points[0].0, points[0].1))];
    commands.extend(
        points[1..]
            .iter()
            .map(|(x, y)| PathCommand::Line(point(*x, *y))),
    );
    flatten(commands)
}

#[test]
fn stroke_geometry_is_owned_reusable_output_independent_of_source_and_options() {
    let dash = StrokeDash::new(&[3.0, 1.0], 0.5).unwrap();
    let options = StrokeOptions {
        width: 2.0,
        cap: StrokeCap::Round,
        join: StrokeJoin::Bevel,
        arc_tolerance: 0.01,
        dash: Some(dash.clone()),
        ..StrokeOptions::default()
    };
    let sources = [
        open_line(&[(1.0, 2.0), (14.0, 2.0), (14.0, 9.0)]),
        open_line(&[(2.0, 6.0), (9.0, 6.0)]),
        flatten(crate::hex_h04_support::polygon_commands(&[
            (3.0, 3.0),
            (12.0, 3.0),
            (12.0, 8.0),
        ])),
    ];
    let first: Vec<StrokeGeometry> = sources
        .iter()
        .map(|source| StrokeGeometry::prepare(source, &options).unwrap())
        .collect();
    let second: Vec<StrokeGeometry> = sources
        .iter()
        .map(|source| StrokeGeometry::prepare(source, &options).unwrap())
        .collect();
    drop(sources);
    assert_eq!(
        dash.intervals(),
        [3.0, 1.0],
        "options and dashes are reused unchanged"
    );
    let renderer = lavapipe();
    for (one, two) in first.into_iter().zip(second) {
        assert_eq!(
            one.flattened().contours(),
            two.flattened().contours(),
            "deterministic"
        );
        assert_eq!(one.fill_rule(), PathFillRule::NonZero);
        let color = srgb(RED);
        let painted = scene(
            16,
            12,
            BLUE,
            VectorCoverage::FourSamples,
            &[VectorFill::from_stroke(one, color)],
        );
        let flattened = Arc::new(two.into_flattened());
        let direct = scene(
            16,
            12,
            BLUE,
            VectorCoverage::FourSamples,
            &[VectorFill {
                path: flattened,
                color,
                rule: PathFillRule::NonZero,
            }],
        );
        assert_eq!(cpu(&painted).pixels(), cpu(&direct).pixels());
        assert!(
            cpu(&painted).pixels().contains(&RED),
            "the stroke leaves ink"
        );
        gpu_matches_cpu(&renderer, &painted);
    }
    let zero = StrokeOptions {
        width: 0.0,
        ..options.clone()
    };
    let none = StrokeGeometry::prepare(&open_line(&[(0.0, 0.0), (5.0, 0.0)]), &zero).unwrap();
    assert!(none.into_flattened().contours().is_empty());
    assert_no_gpu_node();
}

#[test]
fn logical_scenes_and_transformed_gradients_keep_user_space_through_reuse() {
    // Endpoints off the sample lattice: no sample lands exactly on a repeat seam, where binary64
    // rounding of equivalent parameter fields may pick either side.
    let linear = VectorLinearGradient::new(
        point_at(1.1, 0.9),
        point_at(7.3, 3.2),
        VectorGradientSpread::Repeat,
        stops(),
    )
    .unwrap();
    let radial =
        VectorRadialGradient::new(point_at(4.0, 3.0), 2.5, VectorGradientSpread::Pad, stops())
            .unwrap();
    let paints = |linear: VectorLinearGradient, radial: VectorRadialGradient| {
        [
            VectorPaintFill {
                path: rectangle(0.0, 0.0, 8.0, 3.0),
                paint: VectorPaint::LinearGradient(linear),
                rule: PathFillRule::NonZero,
            },
            VectorPaintFill {
                path: rectangle(0.0, 3.0, 8.0, 3.0),
                paint: VectorPaint::RadialGradient(radial),
                rule: PathFillRule::NonZero,
            },
        ]
    };
    let scale = ScaleFactor::new(2, 1).unwrap();
    let logical = LogicalVectorScene::prepare_paints(
        dims(8, 6),
        srgb(BLUE),
        scale,
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &paints(linear.clone(), radial.clone()),
    )
    .unwrap();
    // The same gradients transformed by the scale, with paths doubled, give the same frame.
    let doubled = VectorTransform::scaling(2.0, 2.0).unwrap();
    let physical_fills: Vec<VectorPaintFill> = paints(linear.clone(), radial.clone())
        .iter()
        .map(|fill| fill.transformed(doubled).unwrap())
        .collect();
    let physical = VectorScene::prepare_paints(
        dims(16, 12),
        BLUE,
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &physical_fills,
    )
    .unwrap();
    assert_eq!(logical.scene.dimensions(), dims(16, 12));
    assert_pixels_close(
        cpu(&logical.scene).pixels(),
        cpu(&physical).pixels(),
        GPU_TOLERANCE,
    );
    let linear_samples = logical.with_compositing(VectorCompositing::LinearSamples);
    assert_eq!(linear_samples.scale, scale);
    assert_eq!(linear_samples.logical_dimensions, dims(8, 6));
    assert!(!linear_samples.background_gamut_clipped);
    assert_eq!(
        linear_samples.scene.compositing(),
        VectorCompositing::LinearSamples
    );
    let physical_linear = physical.with_compositing(VectorCompositing::LinearSamples);
    assert_pixels_close(
        cpu(&linear_samples.scene).pixels(),
        cpu(&physical_linear).pixels(),
        GPU_TOLERANCE,
    );
    // Two steps equal one composed step; the originals stay untouched for reuse.
    let shear = VectorTransform::new(1.0, 0.0, 0.4, 1.0, 1.0, 0.5).unwrap();
    let composed = shear.then(doubled).unwrap();
    let stepwise: Vec<VectorPaintFill> = paints(linear.clone(), radial.clone())
        .iter()
        .map(|fill| {
            fill.transformed(shear)
                .unwrap()
                .transformed(doubled)
                .unwrap()
        })
        .collect();
    let once: Vec<VectorPaintFill> = paints(linear.clone(), radial.clone())
        .iter()
        .map(|fill| fill.transformed(composed).unwrap())
        .collect();
    let render = |fills: &[VectorPaintFill]| {
        cpu(&VectorScene::prepare_paints(
            dims(20, 12),
            BLUE,
            RgbProfile::Srgb,
            VectorCoverage::FourSamples,
            fills,
        )
        .unwrap())
    };
    assert_pixels_close(
        render(&stepwise).pixels(),
        render(&once).pixels(),
        GPU_TOLERANCE,
    );
    assert_eq!(linear.stops().len(), 3);
    assert_eq!(radial.stops().len(), 3);
    let renderer = lavapipe();
    gpu_matches_cpu(&renderer, &linear_samples.scene);
    assert_no_gpu_node();
}

#[test]
fn renderer_reports_compositing_and_structured_export_refusals_on_both_backends() {
    let translucent = scene(
        4,
        4,
        RgbaPixel::new(1, 2, 3, 4),
        VectorCoverage::Center,
        &[],
    );
    let opaque = kitchen_sink(BLUE, VectorCompositing::LinearSamples);
    let profile = srgb_icc();
    let output = VulkanDmaBufIccOutput::new(&profile).unwrap();
    let mut renderer = Renderer::software();
    let cpu_frame = renderer.render_vector(&opaque).unwrap();
    assert_eq!(
        cpu_frame.report.compositing,
        VectorCompositing::LinearSamples
    );
    assert!(matches!(
        renderer.render_vector_dma_buf(&opaque),
        Err(GpuRenderError::Unavailable(
            RenderFallback::SoftwareRequested
        ))
    ));
    assert!(matches!(
        renderer.render_vector_dma_buf_with_icc(&opaque, VulkanDmaBufFormat::Rgba8888, &output),
        Err(GpuRenderError::Unavailable(
            RenderFallback::SoftwareRequested
        ))
    ));
    renderer.retry_vulkan().unwrap();
    let gpu_frame = renderer.render_vector(&opaque).unwrap();
    assert_eq!(gpu_frame.report.backend, RenderBackend::VulkanSoftware);
    assert_eq!(
        gpu_frame.report.compositing,
        VectorCompositing::LinearSamples
    );
    assert_pixels_close(
        gpu_frame.surface().pixels(),
        cpu_frame.surface().pixels(),
        GPU_TOLERANCE,
    );
    for format in [VulkanDmaBufFormat::Rgba8888, VulkanDmaBufFormat::Bgra8888] {
        match renderer.render_vector_dma_buf_with_format(&translucent, format) {
            Err(GpuRenderError::Native(VulkanDmaBufError::Unsupported(reason))) => {
                assert!(reason.contains("opaque"), "{reason}")
            }
            other => panic!("structured native refusal expected: {other:?}"),
        }
    }
    let oversized = scene(2048, 2048, BLUE, VectorCoverage::Center, &[]);
    let dense = VulkanDmaBufIccOutput::new(&Arc::new(
        hex_toolkit::icc::IccProfile::parse(&icc_bytes(
            SRGB_D50_PRIMARIES,
            std::array::from_fn(|_| IccCurveSpec::Sampled(vec![0, 30_000, 65_535])),
        ))
        .unwrap(),
    ))
    .unwrap();
    assert!(matches!(
        renderer.render_vector_dma_buf_with_icc(&oversized, VulkanDmaBufFormat::Bgra8888, &dense),
        Err(GpuRenderError::Native(VulkanDmaBufError::Unsupported(_)))
    ));
    let first = renderer.render_vector_gpu_icc(&opaque, &output).unwrap();
    let second = renderer
        .render_vector_gpu_icc(&opaque, &output.clone())
        .unwrap();
    assert!(Arc::ptr_eq(&first.output_profile, &profile));
    assert!(Arc::ptr_eq(&second.output_profile, &profile));
    assert_eq!(first.surface.pixels(), second.surface.pixels());
    assert_eq!(first.device, *renderer.vulkan_info().unwrap());
    drop(renderer);
    assert_eq!(
        first.surface.dimensions(),
        dims(20, 16),
        "frames outlive the renderer"
    );
    assert_no_gpu_node();
}

#[test]
fn row_workers_stay_deterministic_for_single_row_and_single_column_frames() {
    let renderer = lavapipe();
    for (width, height) in [(512u32, 1u32), (1, 512), (3, 97)] {
        let (w, h) = (f64::from(width), f64::from(height));
        let prepared = Arc::new(scene(
            width,
            height,
            BLUE,
            VectorCoverage::FourSamples,
            &[
                solid(
                    polygon(&[(0.25, 0.25), (w - 0.25, h * 0.4), (w * 0.3, h - 0.25)]),
                    RED,
                ),
                solid(rectangle(0.0, h / 3.0, w / 2.0, h / 3.0), GREEN),
            ],
        ));
        let first = render_vector_cpu(&prepared).unwrap();
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let scene = Arc::clone(&prepared);
                std::thread::spawn(move || render_vector_cpu(&scene).unwrap())
            })
            .collect();
        for thread in threads {
            assert_eq!(
                thread.join().unwrap().pixels(),
                first.pixels(),
                "{width}x{height}"
            );
        }
        assert_eq!(first.pixels().len(), (width * height) as usize);
        gpu_matches_cpu(&renderer, &prepared);
    }
    assert_no_gpu_node();
}

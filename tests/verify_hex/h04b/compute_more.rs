//! Module: hex_toolkit.tests.verify_hex.h04b.compute_more
//! Purpose: Prove shader edge cases and remaining compute lifecycles: hard stops, the maximum
//! stop count, transparent stops, tiny and two-circle radials on the GPU; GPU-safe opacity
//! admission; maximum-fill scenes across renderer generations; and the ordered paint path's
//! reusable host scratch through growing and shrinking job counts.
//! Created: 2026-11-25
//! Architecture: Every GPU result is compared with the CPU raster (or exact replacement bytes
//! for ordered paints) within the documented single-precision tolerance.

use crate::hex_h04b_support::*;
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::PathFillRule;
use hex_toolkit::vector_render::{
    MAX_VECTOR_FILL_JOBS, MAX_VECTOR_GRADIENT_STOPS, VectorCompositing, VectorCoverage, VectorFill,
    VectorGradientSpread, VectorGradientStop, VectorLinearGradient, VectorPaint, VectorPaintFill,
    VectorRadialGradient, VectorRenderError, VectorScene,
};
use hex_toolkit::vulkan::{MAX_VULKAN_PAINT_JOBS, VulkanError, VulkanPaintJob, VulkanRenderer};

fn stop(offset: f64, color: ProfiledColor) -> VectorGradientStop {
    VectorGradientStop { offset, color }
}

fn paint_scene(paints: Vec<VectorPaint>, compositing: VectorCompositing) -> VectorScene {
    let count = paints.len() as f64;
    let fills: Vec<VectorPaintFill> = paints
        .into_iter()
        .enumerate()
        .map(|(index, paint)| VectorPaintFill {
            path: rectangle(0.0, index as f64 * 24.0 / count, 32.0, 24.0 / count),
            paint,
            rule: PathFillRule::NonZero,
        })
        .collect();
    VectorScene::prepare_paints(
        dims(32, 24),
        RgbaPixel::new(12, 34, 56, 255),
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &fills,
    )
    .unwrap()
    .with_compositing(compositing)
}

fn compare(renderer: &VulkanRenderer, scene: &VectorScene) {
    let gpu = renderer.render_vector(scene).unwrap();
    assert_pixels_close(gpu.pixels(), cpu(scene).pixels(), GPU_TOLERANCE);
}

#[test]
fn gradient_edge_cases_sample_identically_on_the_gpu_and_the_cpu() {
    let opaque = |pixel| srgb(pixel);
    let clear = ProfiledColor::new([1.0, 1.0, 1.0], 0.0, RgbProfile::Srgb).unwrap();
    let hard = vec![
        stop(0.0, opaque(RED)),
        stop(0.5, opaque(RED)),
        stop(0.5, opaque(BLUE)),
        stop(1.0, opaque(BLUE)),
    ];
    let transparent = vec![stop(0.0, clear), stop(0.3, opaque(GREEN)), stop(1.0, clear)];
    let many: Vec<VectorGradientStop> = (0..MAX_VECTOR_GRADIENT_STOPS)
        .map(|index| {
            let offset = index as f64 / (MAX_VECTOR_GRADIENT_STOPS - 1) as f64;
            let shade = (index % 256) as u8;
            stop(
                offset,
                opaque(RgbaPixel::new(shade, 255 - shade, shade / 2, 255)),
            )
        })
        .collect();
    let line = |stops: Vec<VectorGradientStop>, spread| {
        VectorPaint::LinearGradient(
            VectorLinearGradient::new(point(2.3, 0.0), point(29.7, 3.1), spread, stops).unwrap(),
        )
    };
    let paints = vec![
        line(hard.clone(), VectorGradientSpread::Reflect),
        line(transparent.clone(), VectorGradientSpread::Repeat),
        VectorPaint::RadialGradient(
            VectorRadialGradient::new(
                point(16.1, 2.9),
                0.01,
                VectorGradientSpread::Pad,
                hard.clone(),
            )
            .unwrap(),
        ),
        VectorPaint::RadialGradient(
            VectorRadialGradient::new_two_circle(
                point(10.3, 3.0),
                0.0,
                point(20.1, 3.4),
                6.0,
                VectorGradientSpread::Repeat,
                transparent,
            )
            .unwrap(),
        ),
        VectorPaint::RadialGradient(
            VectorRadialGradient::new_two_circle(
                point(16.2, 3.1),
                4.0,
                point(16.2, 3.1),
                1.0,
                VectorGradientSpread::Reflect,
                hard,
            )
            .unwrap(),
        ),
    ];
    let renderer = lavapipe();
    for compositing in [
        VectorCompositing::QuantizedLayers,
        VectorCompositing::LinearSamples,
    ] {
        compare(&renderer, &paint_scene(paints.clone(), compositing));
    }
    // The scene-wide stop budget equals one gradient's maximum: alone it fits, plus more fails.
    let maximal = line(many, VectorGradientSpread::Pad);
    compare(
        &renderer,
        &paint_scene(vec![maximal.clone()], VectorCompositing::QuantizedLayers),
    );
    let over_budget = VectorScene::prepare_paints(
        dims(4, 4),
        BLUE,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[maximal, paints[0].clone()].map(|paint| VectorPaintFill {
            path: rectangle(0.0, 0.0, 4.0, 4.0),
            paint,
            rule: PathFillRule::NonZero,
        }),
    );
    assert!(matches!(
        over_budget,
        Err(VectorRenderError::GradientStopLimit)
    ));
    assert!(matches!(
        VectorLinearGradient::new(
            point(0.0, 0.0),
            point(1.0, 0.0),
            VectorGradientSpread::Pad,
            vec![stop(0.0, clear); MAX_VECTOR_GRADIENT_STOPS + 1],
        ),
        Err(hex_toolkit::vector_render::VectorGradientError::StopLimit)
    ));
    assert_no_gpu_node();
}

#[test]
fn gpu_safe_opacity_admission_refuses_subnormal_risk_and_renders_faint_paint() {
    let faint = ProfiledColor::new([1.0, 0.0, 0.0], 0.002, RgbProfile::Srgb).unwrap();
    let vanishing = ProfiledColor::new([1.0, 0.0, 0.0], 1e-40, RgbProfile::Srgb).unwrap();
    let fill = |color| VectorFill {
        path: rectangle(0.0, 0.0, 4.0, 4.0),
        color,
        rule: PathFillRule::NonZero,
    };
    assert!(matches!(
        VectorScene::prepare(
            dims(4, 4),
            BLUE,
            RgbProfile::Srgb,
            VectorCoverage::Center,
            &[fill(vanishing)]
        ),
        Err(VectorRenderError::PaintUnsupported)
    ));
    let renderer = lavapipe();
    for compositing in [
        VectorCompositing::QuantizedLayers,
        VectorCompositing::LinearSamples,
    ] {
        let prepared = VectorScene::prepare(
            dims(4, 4),
            BLUE,
            RgbProfile::Srgb,
            VectorCoverage::FourSamples,
            &[fill(faint)],
        )
        .unwrap()
        .with_compositing(compositing);
        compare(&renderer, &prepared);
    }
    assert!(
        renderer.is_available(),
        "preparation refusals never reach the device"
    );
    assert_no_gpu_node();
}

fn maximum_scene(background: RgbaPixel) -> VectorScene {
    let fills: Vec<VectorFill> = (0..MAX_VECTOR_FILL_JOBS)
        .map(|index| {
            let x = (index % 32) as f64;
            let y = (index / 32 % 16) as f64;
            solid(rectangle(x, y, 1.5, 1.5), [RED, GREEN, BLUE][index % 3])
        })
        .collect();
    scene(32, 16, background, VectorCoverage::FourSamples, &fills)
}

#[test]
fn maximum_fill_scenes_render_across_renderer_generations() {
    let first = maximum_scene(RgbaPixel::new(1, 2, 3, 255));
    let second = maximum_scene(RgbaPixel::new(200, 100, 0, 255));
    for _ in 0..2 {
        let renderer = lavapipe();
        compare(&renderer, &first);
        compare(&renderer, &second);
        drop(renderer);
    }
    let overfull: Vec<VectorFill> = (0..=MAX_VECTOR_FILL_JOBS)
        .map(|_| solid(rectangle(0.0, 0.0, 1.0, 1.0), RED))
        .collect();
    assert!(matches!(
        VectorScene::prepare(
            dims(2, 2),
            BLUE,
            RgbProfile::Srgb,
            VectorCoverage::Center,
            &overfull
        ),
        Err(VectorRenderError::JobLimit)
    ));
    assert_no_gpu_node();
}

#[test]
fn ordered_paint_scratch_grows_and_shrinks_with_job_counts_until_drop() {
    let renderer = lavapipe();
    let replace = |x: i64, y: i64, pixel| VulkanPaintJob::replace(rect(x, y, 1, 1), pixel);
    let sizes = [
        1usize,
        MAX_VULKAN_PAINT_JOBS,
        3,
        MAX_VULKAN_PAINT_JOBS / 2,
        1,
    ];
    for count in sizes {
        let jobs: Vec<VulkanPaintJob> = (0..count)
            .map(|index| {
                replace(
                    (index % 16) as i64,
                    (index / 16 % 8) as i64,
                    [RED, GREEN][index % 2],
                )
            })
            .collect();
        let frame = renderer.render_painted(dims(16, 8), BLUE, &jobs).unwrap();
        let mut expected = vec![BLUE; 16 * 8];
        for (index, _) in jobs.iter().enumerate() {
            expected[index % 16 + (index / 16 % 8) * 16] = [RED, GREEN][index % 2];
        }
        assert_eq!(frame.pixels(), expected.as_slice(), "{count} ordered jobs");
    }
    let blended = renderer
        .render_painted(
            dims(2, 1),
            BLUE,
            &[
                replace(0, 0, RED),
                VulkanPaintJob::source_over(rect(0, 0, 2, 1), [0.0, 1.0, 0.0], 0.5).unwrap(),
            ],
        )
        .unwrap();
    assert_ne!(
        blended.pixel(0, 0),
        Some(RED),
        "later source-over jobs blend in order"
    );
    assert!(matches!(
        renderer.render_painted(
            dims(1, 1),
            BLUE,
            &vec![replace(0, 0, RED); MAX_VULKAN_PAINT_JOBS + 1]
        ),
        Err(VulkanError::TooManyPaintJobs)
    ));
    let after = renderer
        .render_painted(dims(2, 2), GREEN, &[replace(1, 1, RED)])
        .unwrap();
    assert_eq!(after.pixels(), [GREEN, GREEN, GREEN, RED]);
    drop(renderer);
    assert_eq!(
        after.pixels(),
        [GREEN, GREEN, GREEN, RED],
        "readbacks own their pixels"
    );
    assert_no_gpu_node();
}

#[test]
fn rotated_and_axis_clips_keep_sample_admission_through_renderer_reuse() {
    use hex_toolkit::vector_render::{VectorClipRect, VectorClippedPaintFill};
    use hex_toolkit::vector_transform::VectorTransform;
    let rotate = VectorTransform::rotation(std::f64::consts::FRAC_PI_6)
        .unwrap()
        .then(VectorTransform::translation(6.0, 1.0).unwrap())
        .unwrap();
    let clipped = |pixel, clip| {
        VectorClippedPaintFill::from(solid(rectangle(0.0, 0.0, 10.0, 8.0), pixel).with_clip(clip))
    };
    let rotated = [
        clipped(RED, VectorClipRect::new(1.0, 1.0, 6.0, 4.0).unwrap())
            .transformed_affine(rotate)
            .unwrap(),
        clipped(GREEN, VectorClipRect::new(2.5, 0.0, 2.5, 8.0).unwrap())
            .transformed_affine(rotate)
            .unwrap(),
        clipped(BLUE, VectorClipRect::new(0.0, 5.0, 3.0, 8.0).unwrap())
            .transformed_affine(VectorTransform::translation(1.0, 1.0).unwrap())
            .unwrap(),
    ];
    assert!(rotated[2].clip.is_some(), "translated clips stay explicit");
    let renderer = lavapipe();
    for round in 0..2 {
        for compositing in [
            VectorCompositing::QuantizedLayers,
            VectorCompositing::LinearSamples,
        ] {
            let affine = VectorScene::prepare_transformed_paints(
                dims(16, 12),
                RgbaPixel::WHITE,
                RgbProfile::Srgb,
                VectorCoverage::FourSamples,
                &rotated,
            )
            .unwrap()
            .with_compositing(compositing);
            compare(&renderer, &affine);
            let axis = VectorScene::prepare_clipped(
                dims(16, 12),
                RgbaPixel::WHITE,
                RgbProfile::Srgb,
                VectorCoverage::Center,
                &[solid(rectangle(0.0, 0.0, 16.0, 12.0), RED)
                    .with_clip(VectorClipRect::new(0.5 + round as f64, 0.25, 9.75, 11.5).unwrap())],
            )
            .unwrap()
            .with_compositing(compositing);
            compare(&renderer, &axis);
        }
    }
    let empty = VectorScene::prepare_transformed_paints(
        dims(4, 4),
        BLUE,
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &[rotated[1].clone()],
    )
    .unwrap();
    assert_eq!(
        cpu(&empty).pixels(),
        [BLUE; 16],
        "an empty rotated clip admits nothing"
    );
    compare(&renderer, &empty);
    assert_no_gpu_node();
}

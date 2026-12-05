//! Module: hex_toolkit.tests.verify_hex.a4.vector
//! Purpose: Prove vector leftovers on the CPU raster: refused gradient transforms leave the
//! user-space gradient intact while nonsingular reflections keep it in user space, and prepared
//! gradient and solid scenes keep their work accounting through reuse, compositing changes,
//! input drops and shared queue jobs.
//! Created: 2026-11-29
//! Architecture: Scenes render on the CPU raster and on a software-backed vector queue worker;
//! no Vulkan device is created. Accounting is read through the scene's public counters.

use crate::hex_a4_support::{refusing_queue, wait};
use crate::hex_h04_support::{BLUE, GREEN, RED, cpu, dims, point, rectangle, solid, srgb};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::PathFillRule;
use hex_toolkit::vector_render::{
    MAX_VECTOR_GPU_COORDINATE, VectorCompositing, VectorCoverage, VectorGradientError,
    VectorGradientSpread, VectorGradientStop, VectorLinearGradient, VectorPaint, VectorPaintFill,
    VectorRenderError, VectorScene,
};
use hex_toolkit::vector_transform::{VectorTransform, VectorTransformError};
use std::sync::Arc;

const WIDTH: u32 = 8;
const HEIGHT: u32 = 4;
const JOBS: usize = 3;
/// One binary32-rounding step of gradient parameters may move an 8-bit channel by one.
const TOLERANCE: u8 = 1;

fn stops() -> Vec<VectorGradientStop> {
    [(0.0, RED), (0.5, GREEN), (1.0, BLUE)]
        .into_iter()
        .map(|(offset, pixel)| VectorGradientStop {
            offset,
            color: srgb(pixel),
        })
        .collect()
}

fn gradient() -> VectorLinearGradient {
    VectorLinearGradient::new(
        point(1.1, 0.9),
        point(6.7, 2.3),
        VectorGradientSpread::Pad,
        stops(),
    )
    .unwrap()
}

fn painted(
    path: Arc<hex_toolkit::vector_path::FlattenedPath>,
    paint: VectorLinearGradient,
) -> VectorPaintFill {
    VectorPaintFill {
        path,
        paint: VectorPaint::LinearGradient(paint),
        rule: PathFillRule::NonZero,
    }
}

fn gradient_scene(fills: &[VectorPaintFill]) -> VectorScene {
    VectorScene::prepare_paints(
        dims(WIDTH, HEIGHT),
        BLUE,
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        fills,
    )
    .unwrap()
}

fn close(left: RgbaPixel, right: RgbaPixel) -> bool {
    [
        (left.red, right.red),
        (left.green, right.green),
        (left.blue, right.blue),
        (left.alpha, right.alpha),
    ]
    .iter()
    .all(|(a, b)| a.abs_diff(*b) <= TOLERANCE)
}

#[test]
fn refused_gradient_transforms_leave_the_user_space_gradient_intact() {
    let original = gradient();
    let full = rectangle(0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT));
    let baseline = cpu(&gradient_scene(&[painted(full.clone(), original.clone())]));
    let invalid_line = |result: &Result<VectorLinearGradient, VectorTransformError>| {
        matches!(
            result,
            Err(VectorTransformError::Preparation(
                VectorRenderError::Gradient(VectorGradientError::InvalidLine)
            ))
        )
    };
    let singular = |result: &Result<VectorLinearGradient, VectorTransformError>| {
        matches!(result, Err(VectorTransformError::Singular))
    };
    let coordinate = |result: &Result<VectorLinearGradient, VectorTransformError>| {
        matches!(result, Err(VectorTransformError::Path(_)))
    };
    let at_origin = VectorLinearGradient::new(
        point(0.0, 0.0),
        point(5.6, 1.4),
        VectorGradientSpread::Pad,
        stops(),
    )
    .unwrap();
    type Check = fn(&Result<VectorLinearGradient, VectorTransformError>) -> bool;
    let refusals: [(&VectorLinearGradient, VectorTransform, &str, Check); 6] = [
        (
            &original,
            VectorTransform::scaling(0.0, 1.0).unwrap(),
            "zero axis",
            singular,
        ),
        (
            &original,
            VectorTransform::new(1.0, 1.0, 1.0, 1.0, 0.0, 0.0).unwrap(),
            "collapsed matrix",
            singular,
        ),
        (
            &original,
            VectorTransform::translation(2.0 * MAX_VECTOR_GPU_COORDINATE, 0.0).unwrap(),
            "origin beyond the GPU coordinate range",
            invalid_line,
        ),
        (
            &original,
            VectorTransform::scaling(1e-30, 1e-30).unwrap(),
            "parameter rows beyond the GPU coordinate range",
            invalid_line,
        ),
        (
            &at_origin,
            VectorTransform::scaling(1e39, 1e39).unwrap(),
            "parameter rows below normal binary32",
            invalid_line,
        ),
        (
            &original,
            VectorTransform::scaling(1e40, 1e40).unwrap(),
            "origin beyond the path coordinate limit",
            coordinate,
        ),
    ];
    for (source, transform, case, expected) in refusals {
        let refused = source.transformed(transform);
        assert!(expected(&refused), "{case}: {refused:?}");
        assert_eq!(original.stops().len(), stops().len());
        assert_eq!(
            cpu(&gradient_scene(&[painted(full.clone(), original.clone())])).pixels(),
            baseline.pixels(),
            "{case}: the original gradient is unchanged"
        );
    }

    let mirror = VectorTransform::scaling(-1.0, 1.0)
        .unwrap()
        .then(VectorTransform::translation(f64::from(WIDTH), 0.0).unwrap())
        .unwrap();
    let mirrored = painted(full.clone(), original.clone())
        .transformed(mirror)
        .unwrap();
    let reflected = cpu(&gradient_scene(&[mirrored]));
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let left = reflected.pixel(x, y).unwrap();
            let right = baseline.pixel(WIDTH - 1 - x, y).unwrap();
            assert!(close(left, right), "({x},{y}): {left:?} vs {right:?}");
        }
    }
}

#[test]
fn prepared_gradient_and_solid_scenes_keep_their_work_accounting_through_reuse() {
    let build = || {
        let offscreen = solid(rectangle(-6.0, -2.0, 9.0, 3.0), RED);
        [
            painted(rectangle(0.0, 0.0, 6.0, 4.0), gradient()),
            VectorPaintFill::from(offscreen),
            VectorPaintFill::from(solid(rectangle(5.0, 1.0, 40.0, 40.0), GREEN)),
        ]
    };
    let scene = gradient_scene(&build());
    let accounting = (scene.jobs(), scene.edges(), scene.storage_bytes());
    assert_eq!(accounting.0, 3, "every fill keeps its job");
    assert_eq!(
        accounting.1, 12,
        "partly offscreen fills keep all their winding edges"
    );
    let first = cpu(&scene);
    assert_eq!(
        cpu(&scene).pixels(),
        first.pixels(),
        "reuse renders identically"
    );
    let again = gradient_scene(&build());
    assert_eq!(
        (again.jobs(), again.edges(), again.storage_bytes()),
        accounting,
        "re-preparation from equal inputs gives equal accounting"
    );
    let linear = gradient_scene(&build()).with_compositing(VectorCompositing::LinearSamples);
    assert_eq!(
        (linear.jobs(), linear.edges(), linear.storage_bytes()),
        accounting,
        "a compositing change keeps the prepared work"
    );
    let owned = {
        let fills = build();
        gradient_scene(&fills)
    };
    assert_eq!(
        cpu(&owned).pixels(),
        first.pixels(),
        "inputs may drop after preparation"
    );

    let shared = Arc::new(scene);
    let queue = refusing_queue(FrameQueueMode::Fifo);
    let mut jobs: Vec<_> = (0..JOBS)
        .map(|_| queue.submit(Arc::clone(&shared)).unwrap())
        .collect();
    for job in &mut jobs {
        let frame = wait(job).unwrap();
        assert_eq!(frame.frame.surface.pixels(), first.pixels());
    }
    assert_eq!(
        (shared.jobs(), shared.edges(), shared.storage_bytes()),
        accounting,
        "shared queue jobs leave the accounting unchanged"
    );
    queue.request_shutdown();
}

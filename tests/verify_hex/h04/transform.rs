//! Module: hex_toolkit.tests.verify_hex.h04.transform
//! Purpose: Prove checked affine matrices, half-open clip transforms and rational logical
//! scene preparation with snapped frame edges, fractional vertices and preflight refusals.
//! Created: 2026-11-18
//! Architecture: Matrix scenarios assert exact coefficients and typed errors; logical scenes
//! are rasterized on the CPU and compared with independently prepared physical scenes.

use crate::hex_h04_support::{BLUE, RED, cpu, dims, point, rect, rectangle, scene, solid, srgb};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::geometry::GeometryError;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::{PathError, PathFillRule};
use hex_toolkit::vector_render::{
    MAX_VECTOR_GPU_COORDINATE, VectorClipRect, VectorCompositing, VectorCoverage, VectorRenderError,
};
use hex_toolkit::vector_transform::{LogicalVectorScene, VectorTransform, VectorTransformError};
use std::f64::consts::FRAC_PI_2;

#[test]
fn affine_matrices_compose_invert_and_reject_nonfinite_singular_or_overflow() {
    assert_eq!(VectorTransform::default(), VectorTransform::IDENTITY);
    assert_eq!(
        VectorTransform::new(1.0, f64::NAN, 0.0, 1.0, 0.0, 0.0),
        Err(VectorTransformError::NonFinite)
    );
    assert_eq!(
        VectorTransform::rotation(f64::INFINITY),
        Err(VectorTransformError::NonFinite)
    );
    let translate_then_scale = VectorTransform::translation(1.0, 2.0)
        .unwrap()
        .then(VectorTransform::scaling(2.0, 3.0).unwrap())
        .unwrap();
    assert_eq!(
        translate_then_scale.coefficients(),
        [2.0, 0.0, 0.0, 3.0, 2.0, 6.0]
    );
    assert_eq!(
        translate_then_scale.apply(point(1.0, 1.0)).unwrap(),
        point(4.0, 9.0)
    );
    let quarter = VectorTransform::rotation(FRAC_PI_2).unwrap();
    let rotated = quarter.apply(point(1.0, 0.0)).unwrap();
    assert!(rotated.x().abs() < 1e-15 && (rotated.y() - 1.0).abs() < 1e-15);
    let inverse = translate_then_scale.inverse().unwrap();
    assert_eq!(inverse.apply(point(4.0, 9.0)).unwrap(), point(1.0, 1.0));
    let round_trip = quarter.then(quarter.inverse().unwrap()).unwrap();
    for (actual, expected) in round_trip
        .coefficients()
        .into_iter()
        .zip(VectorTransform::IDENTITY.coefficients())
    {
        assert!((actual - expected).abs() < 1e-15);
    }
    assert_eq!(
        VectorTransform::scaling(0.0, 1.0).unwrap().inverse(),
        Err(VectorTransformError::Singular)
    );
    assert_eq!(
        VectorTransform::scaling(1e-200, 1e-200).unwrap().inverse(),
        Err(VectorTransformError::Singular),
        "an underflowed determinant is singular"
    );
    let huge = VectorTransform::scaling(1e300, 1e300).unwrap();
    assert_eq!(
        huge.inverse(),
        Err(VectorTransformError::ArithmeticOverflow)
    );
    assert_eq!(
        huge.then(huge),
        Err(VectorTransformError::ArithmeticOverflow)
    );
    assert_eq!(
        huge.apply(point(1.0, 1.0)),
        Err(VectorTransformError::Path(PathError::CoordinateLimit))
    );
    let scale = VectorTransform::from_scale(ScaleFactor::new(3, 2).unwrap());
    assert_eq!(scale.coefficients(), [1.5, 0.0, 0.0, 1.5, 0.0, 0.0]);
    let diamond = VectorTransform::rotation(FRAC_PI_2 / 2.0).unwrap();
    let bounds = diamond.pixel_bounds(rect(0, 0, 2, 2)).unwrap();
    assert_eq!(
        bounds,
        rect(-2, 0, 4, 3),
        "outward integer rounding of all corners"
    );
    assert_eq!(
        diamond.pixel_bounds(rect(3, 3, 0, 0)).unwrap().width(),
        0,
        "empty input stays empty"
    );
}

#[test]
fn clip_transforms_keep_half_open_axis_mapping_and_reject_other_affines() {
    let clip = VectorClipRect::new(1.0, 2.0, 3.0, 4.0).unwrap();
    let mapped = VectorTransform::new(2.0, 0.0, 0.0, 0.5, 1.0, -1.0)
        .unwrap()
        .apply_clip(clip)
        .unwrap();
    assert_eq!(mapped.bounds(), [3.0, 0.0, 7.0, 1.0]);
    let collapsed = VectorTransform::scaling(0.0, 1.0)
        .unwrap()
        .apply_clip(clip)
        .unwrap();
    assert!(
        collapsed.is_empty(),
        "zero scale gives an explicit empty clip"
    );
    for unsupported in [
        VectorTransform::rotation(FRAC_PI_2).unwrap(),
        VectorTransform::scaling(-1.0, 1.0).unwrap(),
        VectorTransform::new(1.0, 0.5, 0.0, 1.0, 0.0, 0.0).unwrap(),
    ] {
        assert_eq!(
            unsupported.apply_clip(clip),
            Err(VectorTransformError::ClipTransformUnsupported)
        );
    }
    let clipped = solid(rectangle(0.0, 0.0, 4.0, 4.0), RED).with_clip(clip);
    let rotation = VectorTransform::rotation(FRAC_PI_2).unwrap();
    assert_eq!(
        clipped.transformed(rotation).unwrap_err(),
        VectorTransformError::ClipTransformUnsupported
    );
    let free = solid(rectangle(0.0, 0.0, 4.0, 4.0), RED).unclipped();
    let rotated = free.transformed(rotation).unwrap();
    assert!(rotated.clip.is_none());
    assert_eq!(rotated.fill.path.points()[1].y(), 4.0);
    let shifted = clipped
        .transformed(VectorTransform::translation(1.0, 0.0).unwrap())
        .unwrap();
    assert_eq!(shifted.clip.unwrap().bounds(), [2.0, 2.0, 4.0, 4.0]);
    assert_eq!(clipped.clip.unwrap().bounds(), [1.0, 2.0, 3.0, 4.0]);
    assert_eq!(
        VectorTransform::translation(MAX_VECTOR_GPU_COORDINATE, 0.0)
            .unwrap()
            .apply_clip(clip),
        Err(VectorTransformError::Preparation(
            VectorRenderError::CoordinateLimit
        ))
    );
}

#[test]
fn logical_scenes_snap_frame_edges_and_scale_fractional_vertices_and_clips() {
    let scale = ScaleFactor::new(3, 2).unwrap();
    // Logical 1.2..2.2 maps to physical 1.8..3.3, covering only pixel center 2.5.
    let fills = [solid(rectangle(1.2, 1.2, 1.0, 1.0), RED)];
    let logical = LogicalVectorScene::prepare(
        dims(5, 4),
        srgb(BLUE),
        scale,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &fills,
    )
    .unwrap();
    assert_eq!(
        logical.scene.dimensions(),
        dims(8, 6),
        "5 * 1.5 ties upward to 8"
    );
    assert_eq!(logical.logical_dimensions, dims(5, 4));
    assert_eq!(logical.scale, scale);
    assert!(!logical.background_gamut_clipped);
    let surface = cpu(&logical.scene);
    for y in 0..6 {
        for x in 0..8 {
            let expected = if (x, y) == (2, 2) { RED } else { BLUE };
            assert_eq!(surface.pixel(x, y), Some(expected), "({x}, {y})");
        }
    }
    let physical = scene(
        8,
        6,
        BLUE,
        VectorCoverage::Center,
        &[solid(rectangle(1.8, 1.8, 1.5, 1.5), RED)],
    );
    assert_eq!(cpu(&physical).pixels(), surface.pixels());
    let linear = logical.with_compositing(VectorCompositing::LinearSamples);
    assert_eq!(linear.scene.compositing(), VectorCompositing::LinearSamples);
    assert_eq!(linear.scene.dimensions(), dims(8, 6));
    assert_eq!(linear.scale, scale);
    assert_eq!(cpu(&linear.scene).pixels(), surface.pixels());

    let clip = VectorClipRect::new(0.0, 0.0, 2.0, 4.0).unwrap();
    let clipped = [solid(rectangle(0.0, 0.0, 4.0, 4.0), RED).with_clip(clip)];
    let doubled = LogicalVectorScene::prepare_clipped(
        dims(4, 4),
        srgb(BLUE),
        ScaleFactor::new(2, 1).unwrap(),
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &clipped,
    )
    .unwrap();
    let surface = cpu(&doubled.scene);
    assert_eq!(surface.pixel(3, 7), Some(RED));
    assert_eq!(
        surface.pixel(4, 0),
        Some(BLUE),
        "the clip scaled with the path"
    );

    let p3_red = ProfiledColor::new([1.0, 0.0, 0.0], 1.0, RgbProfile::DisplayP3).unwrap();
    let clipped_background = LogicalVectorScene::prepare(
        dims(2, 2),
        p3_red,
        ScaleFactor::default(),
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[],
    )
    .unwrap();
    assert!(clipped_background.background_gamut_clipped);
    assert_eq!(clipped_background.scene.background(), RED);
    assert_eq!(clipped_background.scene.jobs(), 0);
}

#[test]
fn logical_scene_preflight_rejects_extent_coordinate_and_rule_failures_atomically() {
    let fill = solid(rectangle(0.0, 0.0, 1.0, 1.0), RED);
    let wide = LogicalVectorScene::prepare(
        dims(4, 4),
        srgb(BLUE),
        ScaleFactor::new(5000, 1).unwrap(),
        RgbProfile::Srgb,
        VectorCoverage::Center,
        std::slice::from_ref(&fill),
    );
    assert_eq!(
        wide.unwrap_err(),
        VectorTransformError::Geometry(GeometryError::DimensionTooLarge)
    );
    let far = solid(rectangle(40_000.0, 0.0, 1.0, 1.0), RED);
    let outside = LogicalVectorScene::prepare(
        dims(4, 4),
        srgb(BLUE),
        ScaleFactor::new(2, 1).unwrap(),
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[far],
    );
    assert_eq!(
        outside.unwrap_err(),
        VectorTransformError::Preparation(VectorRenderError::CoordinateLimit)
    );
    let mut even_odd = fill.clone();
    even_odd.rule = PathFillRule::EvenOdd;
    let prepared = LogicalVectorScene::prepare(
        dims(2, 2),
        srgb(BLUE),
        ScaleFactor::new(2, 1).unwrap(),
        RgbProfile::Srgb,
        VectorCoverage::FourSamples,
        &[even_odd],
    )
    .unwrap();
    assert_eq!(prepared.scene.coverage(), VectorCoverage::FourSamples);
    assert_eq!(prepared.scene.edges(), 4);
    assert_eq!(cpu(&prepared.scene).pixel(1, 1), Some(RED));
    assert_eq!(cpu(&prepared.scene).pixel(2, 2), Some(BLUE));
    assert_eq!(
        fill.path.points()[2],
        point(1.0, 1.0),
        "inputs are not scaled in place"
    );
    let transparent = RgbaPixel::new(10, 20, 30, 0);
    let hidden = LogicalVectorScene::prepare(
        dims(1, 1),
        srgb(transparent),
        ScaleFactor::default(),
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &[],
    )
    .unwrap();
    assert_eq!(cpu(&hidden.scene).pixel(0, 0), Some(transparent));
}

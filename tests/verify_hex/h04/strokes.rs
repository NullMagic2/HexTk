//! Module: hex_toolkit.tests.verify_hex.h04.strokes
//! Purpose: Prove stroke option policy, positive-orientation union fills, caps, joins with the
//! miter limit, dash normalization with per-contour phase and closed-seam merging, and the
//! stroke-to-fill adapter.
//! Created: 2026-11-18
//! Architecture: Stroke geometry is classified with exact NonZero point evaluation at chosen
//! points just inside or outside each documented edge; one CPU raster checks overlap alpha.

use crate::hex_h04_support::{BLUE, cpu, dims, flatten, point, polygon_commands, scene, srgb};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::{FlattenedPath, PathCommand, PathFillRule, PathPointLocation};
use hex_toolkit::vector_render::{VectorCoverage, VectorFill, VectorRenderError, VectorScene};
use hex_toolkit::vector_stroke::{
    MAX_STROKE_LENGTH, MIN_STROKE_LENGTH, StrokeCap, StrokeDash, StrokeError, StrokeGeometry,
    StrokeJoin, StrokeOptions,
};

/// Round geometry within this sagitta keeps radius-one discs within one percent.
const FINE_ARC_TOLERANCE: f64 = 0.001;

fn line(points: &[(f64, f64)]) -> FlattenedPath {
    let mut commands = vec![PathCommand::Move(point(points[0].0, points[0].1))];
    commands.extend(
        points[1..]
            .iter()
            .map(|(x, y)| PathCommand::Line(point(*x, *y))),
    );
    flatten(commands)
}

fn stroke(source: &FlattenedPath, options: StrokeOptions) -> StrokeGeometry {
    StrokeGeometry::prepare(source, &options).unwrap()
}

fn inside(geometry: &StrokeGeometry, x: f64, y: f64) -> bool {
    let evaluation = geometry
        .flattened()
        .evaluate(point(x, y), PathFillRule::NonZero);
    evaluation.location != PathPointLocation::Outside
}

fn options(width: f64, cap: StrokeCap, join: StrokeJoin) -> StrokeOptions {
    StrokeOptions {
        width,
        cap,
        join,
        arc_tolerance: FINE_ARC_TOLERANCE,
        ..StrokeOptions::default()
    }
}

#[test]
fn stroke_options_and_dashes_validate_before_output_and_zero_width_has_no_ink() {
    let source = line(&[(0.0, 0.0), (4.0, 0.0)]);
    let defaults = StrokeOptions::default();
    assert_eq!(defaults.width, 1.0);
    assert_eq!(
        (defaults.cap, defaults.join),
        (StrokeCap::Butt, StrokeJoin::Miter)
    );
    for invalid in [
        StrokeOptions {
            width: f64::NAN,
            ..StrokeOptions::default()
        },
        StrokeOptions {
            width: -1.0,
            ..StrokeOptions::default()
        },
        StrokeOptions {
            width: MIN_STROKE_LENGTH / 2.0,
            ..StrokeOptions::default()
        },
        StrokeOptions {
            width: MAX_STROKE_LENGTH * 2.0,
            ..StrokeOptions::default()
        },
        StrokeOptions {
            miter_limit: 0.5,
            ..StrokeOptions::default()
        },
        StrokeOptions {
            arc_tolerance: 0.0,
            ..StrokeOptions::default()
        },
    ] {
        assert_eq!(
            StrokeGeometry::prepare(&source, &invalid).unwrap_err(),
            StrokeError::InvalidOptions
        );
    }
    let zero = stroke(&source, options(0.0, StrokeCap::Round, StrokeJoin::Round));
    assert!(
        zero.flattened().contours().is_empty(),
        "zero width emits no ink"
    );
    assert_eq!(zero.fill_rule(), PathFillRule::NonZero);

    let odd = StrokeDash::new(&[2.0, 1.0, 1.0], -1.0).unwrap();
    assert_eq!(odd.intervals(), [2.0, 1.0, 1.0, 2.0, 1.0, 1.0]);
    assert_eq!(odd.cycle(), 8.0);
    assert_eq!(odd.phase(), 7.0, "negative phase wraps backward");
    let solid = StrokeDash::new(&[], 5.0).unwrap();
    assert_eq!((solid.cycle(), solid.phase()), (0.0, 0.0));
    assert_eq!(
        StrokeDash::new(&[1.0], f64::INFINITY).unwrap_err(),
        StrokeError::InvalidOptions
    );
    assert_eq!(
        StrokeDash::new(&[1.0, -1.0], 0.0).unwrap_err(),
        StrokeError::UnsupportedDash
    );
    assert_eq!(
        StrokeDash::new(&[0.0, 0.0], 0.0).unwrap_err(),
        StrokeError::UnsupportedDash
    );
    let zero_dash = StrokeOptions {
        dash: Some(StrokeDash::new(&[0.0, 2.0], 0.0).unwrap()),
        ..StrokeOptions::default()
    };
    assert_eq!(
        StrokeGeometry::prepare(&source, &zero_dash).unwrap_err(),
        StrokeError::UnsupportedDash,
        "zero intervals belong to the legacy line consumer only"
    );
}

#[test]
fn butt_square_and_round_caps_shape_open_ends_and_degenerate_points() {
    let source = line(&[(2.0, 5.0), (8.0, 5.0)]);
    let butt = stroke(&source, options(2.0, StrokeCap::Butt, StrokeJoin::Miter));
    assert!(inside(&butt, 2.5, 5.0) && inside(&butt, 5.0, 5.9));
    assert!(!inside(&butt, 1.5, 5.0) && !inside(&butt, 5.0, 6.1) && !inside(&butt, 8.5, 5.0));
    let square = stroke(&source, options(2.0, StrokeCap::Square, StrokeJoin::Miter));
    assert!(inside(&square, 1.1, 5.9) && inside(&square, 8.9, 4.1));
    assert!(!inside(&square, 0.9, 5.0) && !inside(&square, 9.1, 5.0));
    let round = stroke(&source, options(2.0, StrokeCap::Round, StrokeJoin::Miter));
    assert!(inside(&round, 1.3, 5.0) && inside(&round, 8.6, 5.5));
    assert!(!inside(&round, 1.3, 5.9), "outside the radius-one cap disc");
    assert!(!inside(&round, 0.9, 5.0));
    assert!(round.path().commands().len() > butt.path().commands().len());

    let dot = flatten(vec![
        PathCommand::Move(point(3.0, 3.0)),
        PathCommand::Line(point(3.0, 3.0)),
    ]);
    let round_dot = stroke(&dot, options(2.0, StrokeCap::Round, StrokeJoin::Miter));
    assert!(inside(&round_dot, 3.0, 3.0) && inside(&round_dot, 3.6, 3.6));
    assert!(!inside(&round_dot, 3.8, 3.8));
    let butt_dot = stroke(&dot, options(2.0, StrokeCap::Butt, StrokeJoin::Miter));
    assert!(
        butt_dot.flattened().contours().is_empty(),
        "no tangent, no butt ink"
    );
    let move_only = flatten(vec![PathCommand::Move(point(1.0, 1.0))]);
    let nothing = stroke(
        &move_only,
        options(2.0, StrokeCap::Round, StrokeJoin::Round),
    );
    assert!(nothing.flattened().contours().is_empty());
    let tiny = line(&[(0.0, 0.0), (1e-12, 0.0)]);
    assert_eq!(
        StrokeGeometry::prepare(&tiny, &StrokeOptions::default()).unwrap_err(),
        StrokeError::PrecisionLimit
    );
}

#[test]
fn miter_bevel_and_round_joins_follow_the_miter_limit_and_reversals() {
    let corner = line(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)]);
    let miter = stroke(&corner, options(2.0, StrokeCap::Butt, StrokeJoin::Miter));
    assert!(inside(&miter, 4.9, -0.9), "miter tip reaches (5, -1)");
    assert!(inside(&miter, 3.0, 0.5) && inside(&miter, 3.5, 3.0));
    let bevel = stroke(&corner, options(2.0, StrokeCap::Butt, StrokeJoin::Bevel));
    assert!(inside(&bevel, 4.6, -0.2));
    assert!(!inside(&bevel, 4.9, -0.9));
    let round = stroke(&corner, options(2.0, StrokeCap::Butt, StrokeJoin::Round));
    assert!(inside(&round, 4.6, -0.6));
    assert!(!inside(&round, 4.8, -0.8));
    let limited = StrokeOptions {
        miter_limit: 1.0,
        ..options(2.0, StrokeCap::Butt, StrokeJoin::Miter)
    };
    let fallback = stroke(&corner, limited);
    assert!(
        !inside(&fallback, 4.9, -0.9),
        "ratio sqrt(2) exceeds limit 1: bevel"
    );
    assert!(inside(&fallback, 4.6, -0.2));
    let reversal = line(&[(0.0, 0.0), (4.0, 0.0), (0.0, 0.0)]);
    let reversed = stroke(&reversal, options(2.0, StrokeCap::Butt, StrokeJoin::Miter));
    assert!(inside(&reversed, 2.0, 0.5));
    assert!(
        !inside(&reversed, 6.0, 0.0),
        "a reversal never emits an unbounded miter"
    );
    assert!(
        reversed
            .flattened()
            .points()
            .iter()
            .all(|vertex| vertex.x() <= 5.0 + 1e-9)
    );
}

#[test]
fn closed_strokes_form_positive_unions_without_double_blending_overlaps() {
    let square = flatten(polygon_commands(&[
        (1.0, 1.0),
        (5.0, 1.0),
        (5.0, 5.0),
        (1.0, 5.0),
    ]));
    let ring = stroke(&square, options(2.0, StrokeCap::Butt, StrokeJoin::Miter));
    assert!(!inside(&ring, 3.0, 3.0), "closed contours keep their hole");
    assert!(inside(&ring, 1.0, 3.0) && inside(&ring, 0.1, 3.0) && inside(&ring, 0.1, 0.1));
    assert!(!inside(&ring, -0.1, 3.0));
    for (x, y) in [(1.0, 3.0), (0.2, 0.2), (5.5, 5.5), (3.0, 1.5)] {
        let winding = ring
            .flattened()
            .evaluate(point(x, y), PathFillRule::NonZero)
            .winding;
        assert!(
            winding > 0,
            "union pieces share positive orientation at ({x}, {y})"
        );
    }
    // A self-crossing open path covers its crossing pixel twice; one NonZero fill keeps it
    // at the same single-layer alpha as any other covered pixel.
    let crossing = line(&[(0.0, 2.5), (8.0, 2.5), (8.0, 0.0), (4.5, 0.0), (4.5, 6.0)]);
    let geometry = stroke(&crossing, options(1.0, StrokeCap::Butt, StrokeJoin::Miter));
    let half = ProfiledColor::new([1.0, 0.0, 0.0], 0.5, RgbProfile::Srgb).unwrap();
    let fill = VectorFill::from_stroke(geometry, half);
    assert_eq!(fill.rule, PathFillRule::NonZero);
    let surface = cpu(&scene(10, 7, BLUE, VectorCoverage::Center, &[fill]));
    let single = surface.pixel(1, 2).unwrap();
    assert_ne!(single, BLUE);
    assert_eq!(
        surface.pixel(4, 2),
        Some(single),
        "the crossing pixel blends once"
    );
    assert_eq!(surface.pixel(4, 4), Some(single));
    assert_eq!(surface.pixel(2, 5), Some(BLUE));
}

#[test]
fn dashes_wrap_phase_per_contour_and_merge_runs_across_closed_seams() {
    let source = line(&[(0.0, 0.0), (10.0, 0.0)]);
    let dashed = |phase: f64| StrokeOptions {
        dash: Some(StrokeDash::new(&[2.0, 2.0], phase).unwrap()),
        ..options(1.0, StrokeCap::Butt, StrokeJoin::Miter)
    };
    let plain = stroke(&source, dashed(0.0));
    assert!(inside(&plain, 1.0, 0.0) && inside(&plain, 5.0, 0.0) && inside(&plain, 9.0, 0.0));
    assert!(!inside(&plain, 3.0, 0.0) && !inside(&plain, 7.0, 0.0));
    let shifted = stroke(&source, dashed(1.0));
    assert!(inside(&shifted, 0.5, 0.0) && inside(&shifted, 3.5, 0.0));
    assert!(!inside(&shifted, 1.5, 0.0) && !inside(&shifted, 5.5, 0.0));
    let wrapped = stroke(&source, dashed(-3.0));
    assert!(
        inside(&wrapped, 0.5, 0.0) && !inside(&wrapped, 1.5, 0.0),
        "-3 wraps to 1"
    );
    let two = flatten({
        let mut commands = vec![
            PathCommand::Move(point(0.0, 0.0)),
            PathCommand::Line(point(10.0, 0.0)),
        ];
        commands.push(PathCommand::Move(point(0.0, 5.0)));
        commands.push(PathCommand::Line(point(10.0, 5.0)));
        commands
    });
    let per_contour = stroke(&two, dashed(1.0));
    assert!(inside(&per_contour, 0.5, 5.0) && !inside(&per_contour, 1.5, 5.0));

    let square = flatten(polygon_commands(&[
        (0.0, 0.0),
        (4.0, 0.0),
        (4.0, 4.0),
        (0.0, 4.0),
    ]));
    let seam = StrokeOptions {
        dash: Some(StrokeDash::new(&[3.0, 1.0], 2.0).unwrap()),
        ..options(1.0, StrokeCap::Butt, StrokeJoin::Miter)
    };
    let merged = stroke(&square, seam);
    assert!(
        inside(&merged, -0.4, -0.4),
        "the run crossing the start vertex is joined, not capped"
    );
    assert!(inside(&merged, 0.5, 0.0) && !inside(&merged, 1.5, 0.0));
    assert!(inside(&merged, 0.0, 3.5) && !inside(&merged, 0.0, 2.5) && inside(&merged, 0.0, 1.0));
}

#[test]
fn stroke_fills_keep_nonzero_union_and_later_gpu_admission_limits() {
    let source = line(&[(1.0, 1.5), (7.0, 1.5)]);
    let geometry = stroke(&source, options(1.0, StrokeCap::Butt, StrokeJoin::Miter));
    let fill = VectorFill::from_stroke(geometry, srgb(RgbaPixel::WHITE));
    let surface = cpu(&scene(8, 3, BLUE, VectorCoverage::Center, &[fill]));
    let row: Vec<_> = (0..8).map(|x| surface.pixel(x, 1).unwrap()).collect();
    let mut expected = vec![RgbaPixel::WHITE; 8];
    expected[0] = BLUE;
    expected[7] = BLUE;
    assert_eq!(row, expected);
    assert!((0..8).all(|x| surface.pixel(x, 0) == Some(BLUE)));
    let far = line(&[(70_000.0, 0.0), (70_010.0, 0.0)]);
    let far_fill = VectorFill::from_stroke(
        stroke(&far, StrokeOptions::default()),
        srgb(RgbaPixel::WHITE),
    );
    assert_eq!(
        VectorScene::prepare(
            dims(4, 4),
            BLUE,
            RgbProfile::Srgb,
            VectorCoverage::Center,
            &[far_fill]
        )
        .unwrap_err(),
        VectorRenderError::CoordinateLimit,
        "conversion keeps GPU admission for preparation"
    );
}

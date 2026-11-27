//! Module: hex_toolkit.tests.verify_hex.h04.paths
//! Purpose: Prove checked path commands, immutable snapshots, curve bounds, deterministic
//! flattening, contour edge iteration, exact winding predicates and affine path copies.
//! Created: 2026-11-18
//! Architecture: Each scenario builds owned path data through the public vector_path API and
//! asserts exact binary64 points, edge sequences and typed refusals.

use crate::hex_h04_support::{flatten, point, polygon_commands};
use hex_toolkit::vector_path::{
    FlattenOptions, MAX_PATH_COORDINATE, MAX_PATH_FLATTEN_DEPTH, PathBuilder, PathCommand,
    PathCoverageMask, PathError, PathFillRule, PathOrientation, PathPoint, PathPointLocation,
    PathSnapshot, PathSubpixelOrder, exact_orientation,
};
use hex_toolkit::vector_transform::{VectorTransform, VectorTransformError};
use std::sync::Arc;
use std::thread;

fn quadratic() -> PathSnapshot {
    PathSnapshot::from_commands(vec![
        PathCommand::Move(point(0.0, 0.0)),
        PathCommand::Quadratic {
            control: point(1.0, 2.0),
            end: point(2.0, 0.0),
        },
    ])
    .unwrap()
}

#[test]
fn path_commands_require_a_current_point_and_rejections_keep_prior_geometry() {
    assert_eq!(
        PathPoint::new(f64::NAN, 0.0),
        Err(PathError::NonFiniteCoordinate)
    );
    assert_eq!(
        PathPoint::new(0.0, MAX_PATH_COORDINATE * 2.0),
        Err(PathError::CoordinateLimit)
    );
    assert!(PathPoint::new(-MAX_PATH_COORDINATE, MAX_PATH_COORDINATE).is_ok());
    let mut builder = PathBuilder::new();
    assert_eq!(
        builder.push(PathCommand::Line(point(1.0, 1.0))),
        Err(PathError::MissingMove)
    );
    assert_eq!(
        builder.push(PathCommand::Close),
        Err(PathError::MissingMove)
    );
    assert!(builder.commands().is_empty());
    builder.push(PathCommand::Move(point(0.0, 0.0))).unwrap();
    builder.push(PathCommand::Line(point(4.0, 0.0))).unwrap();
    builder
        .push(PathCommand::Cubic {
            control_one: point(5.0, 1.0),
            control_two: point(5.0, 3.0),
            end: point(4.0, 4.0),
        })
        .unwrap();
    builder.push(PathCommand::Close).unwrap();
    builder.push(PathCommand::Close).unwrap();
    // After Close the start point is current, so a Line needs no new Move.
    builder.push(PathCommand::Line(point(0.0, 4.0))).unwrap();
    let snapshot = builder.snapshot();
    assert_eq!(snapshot.commands().len(), 6);
    builder.clear();
    assert!(builder.commands().is_empty());
    assert_eq!(
        builder.push(PathCommand::Line(point(1.0, 1.0))),
        Err(PathError::MissingMove),
        "clear also drops the current point"
    );
    assert_eq!(
        snapshot.commands().len(),
        6,
        "snapshots are independent copies"
    );
    assert_eq!(snapshot.commands()[1], PathCommand::Line(point(4.0, 0.0)));
    assert_eq!(
        PathSnapshot::from_commands(vec![PathCommand::Line(point(1.0, 1.0))]).unwrap_err(),
        PathError::MissingMove
    );
    let flattened = snapshot.flatten(FlattenOptions::default()).unwrap();
    assert_eq!(flattened.contours().len(), 2);
    assert!(flattened.contours()[0].is_closed());
    assert_eq!(
        flattened.contour_points(1).unwrap(),
        [point(0.0, 0.0), point(0.0, 4.0)]
    );
    let shared = Arc::new(snapshot);
    let copies: Vec<_> = (0..2)
        .map(|_| {
            let shared = Arc::clone(&shared);
            thread::spawn(move || shared.commands().to_vec())
        })
        .collect();
    for copy in copies {
        assert_eq!(copy.join().unwrap(), shared.commands());
    }
}

#[test]
fn control_and_curve_bounds_enclose_quadratic_and_cubic_extrema() {
    let quadratic = quadratic();
    let control = quadratic.control_bounds().unwrap();
    assert_eq!(control.maximum(), point(2.0, 2.0));
    let curve = quadratic.curve_bounds().unwrap();
    assert_eq!(curve.minimum(), point(0.0, 0.0));
    assert_eq!(
        curve.maximum(),
        point(2.0, 1.0),
        "quadratic apex at t = 0.5"
    );
    let cubic = PathSnapshot::from_commands(vec![
        PathCommand::Move(point(0.0, 0.0)),
        PathCommand::Cubic {
            control_one: point(0.0, 4.0),
            control_two: point(4.0, 4.0),
            end: point(4.0, 0.0),
        },
        PathCommand::Move(point(-3.0, 9.0)),
    ])
    .unwrap();
    let curve = cubic.curve_bounds().unwrap();
    assert_eq!(
        curve.minimum(),
        point(-3.0, 0.0),
        "move-only points are included"
    );
    assert_eq!(curve.maximum(), point(4.0, 9.0));
    let hull = cubic.control_bounds().unwrap();
    assert_eq!(hull.maximum(), point(4.0, 9.0));
    let tight = PathSnapshot::from_commands(cubic.commands()[..2].to_vec()).unwrap();
    let tight_bounds = tight.curve_bounds().unwrap();
    assert!((tight_bounds.maximum().y() - 3.0).abs() < 1e-12);
    assert!(tight_bounds.maximum().y() <= tight.control_bounds().unwrap().maximum().y());
    let empty = PathSnapshot::from_commands(Vec::new()).unwrap();
    assert!(empty.control_bounds().is_none());
    assert!(empty.curve_bounds().is_none());
    let shared = Arc::new(tight);
    let worker = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || shared.curve_bounds())
    };
    assert_eq!(worker.join().unwrap(), shared.curve_bounds());
}

#[test]
fn flattening_is_deterministic_left_first_and_atomic_on_bad_options() {
    let quadratic = quadratic();
    let coarse = quadratic.flatten(FlattenOptions::default()).unwrap();
    let fine_options = FlattenOptions {
        tolerance: 0.001,
        ..FlattenOptions::default()
    };
    let fine = quadratic.flatten(fine_options).unwrap();
    let again = quadratic.flatten(fine_options).unwrap();
    assert_eq!(fine.points(), again.points(), "flattening is deterministic");
    assert_eq!(fine.tolerance(), 0.001);
    assert!(fine.points().len() > coarse.points().len());
    assert_eq!(fine.points().first(), Some(&point(0.0, 0.0)));
    assert_eq!(fine.points().last(), Some(&point(2.0, 0.0)));
    assert!(
        fine.points()
            .windows(2)
            .all(|pair| pair[0].x() < pair[1].x()),
        "left subdivisions precede right ones"
    );
    // Implicit closure adds one fill edge to the open curve contour.
    assert_eq!(fine.fill_edge_count(), fine.points().len());
    for options in [
        FlattenOptions {
            tolerance: 0.0,
            ..FlattenOptions::default()
        },
        FlattenOptions {
            tolerance: f64::NAN,
            ..FlattenOptions::default()
        },
        FlattenOptions {
            maximum_depth: 0,
            ..FlattenOptions::default()
        },
        FlattenOptions {
            maximum_depth: MAX_PATH_FLATTEN_DEPTH + 1,
            ..FlattenOptions::default()
        },
    ] {
        assert_eq!(options.validate(), Err(PathError::InvalidFlattenOptions));
        assert_eq!(
            quadratic.flatten(options).unwrap_err(),
            PathError::InvalidFlattenOptions
        );
    }
    let shallow = FlattenOptions {
        tolerance: 1e-12,
        maximum_depth: 1,
    };
    assert_eq!(
        quadratic.flatten(shallow).unwrap_err(),
        PathError::SubdivisionLimit
    );
    let lines =
        PathSnapshot::from_commands(polygon_commands(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]))
            .unwrap();
    assert_eq!(
        lines.flatten(shallow).unwrap().points().len(),
        3,
        "line-only paths never subdivide"
    );
}

#[test]
fn edge_iterators_keep_contour_order_and_separate_drawing_from_fill_closure() {
    let mut commands = vec![
        PathCommand::Move(point(0.0, 0.0)),
        PathCommand::Line(point(2.0, 0.0)),
        PathCommand::Line(point(2.0, 2.0)),
    ];
    commands.extend(polygon_commands(&[
        (5.0, 0.0),
        (6.0, 0.0),
        (6.0, 1.0),
        (5.0, 1.0),
    ]));
    commands.push(PathCommand::Move(point(9.0, 9.0)));
    commands.push(PathCommand::Move(point(8.0, 8.0)));
    commands.push(PathCommand::Close);
    let path = flatten(commands);
    let contours = path.contours();
    assert_eq!(contours.len(), 4);
    assert_eq!(
        contours
            .iter()
            .map(|contour| (
                contour.first_point(),
                contour.point_count(),
                contour.is_closed()
            ))
            .collect::<Vec<_>>(),
        [(0, 3, false), (3, 4, true), (7, 1, false), (8, 1, true)]
    );
    let drawing: Vec<_> = path.drawing_edges().collect();
    assert_eq!(drawing.len(), 2 + 4 + 1);
    assert!(
        drawing[..2]
            .iter()
            .all(|edge| edge.contour == 0 && !edge.closing)
    );
    assert!(drawing[5].closing);
    assert_eq!(drawing[5].end, point(5.0, 0.0));
    assert_eq!(
        drawing[6].start, drawing[6].end,
        "closed move-only edge is degenerate"
    );
    let fill: Vec<_> = path.fill_edges().collect();
    assert_eq!(fill.len(), 3 + 4 + 1);
    assert_eq!(path.fill_edge_count(), fill.len());
    assert!(fill[2].closing && fill[2].contour == 0);
    assert_eq!(
        (fill[2].start, fill[2].end),
        (point(2.0, 2.0), point(0.0, 0.0))
    );
    assert!(
        fill.iter().all(|edge| edge.contour != 2),
        "open move-only has no edge"
    );
    let bounds = path.bounds().unwrap();
    assert_eq!(
        (bounds.minimum(), bounds.maximum()),
        (point(0.0, 0.0), point(9.0, 9.0))
    );
    assert!(path.contour_points(4).is_none());
}

#[test]
fn point_evaluation_uses_exact_winding_parity_and_boundaries() {
    let outer = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let same = [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)];
    let mut nested = polygon_commands(&outer);
    nested.extend(polygon_commands(&same));
    let path = flatten(nested);
    let center = path.evaluate(point(5.0, 5.0), PathFillRule::NonZero);
    assert_eq!(center.winding.abs(), 2);
    assert!(!center.parity);
    assert_eq!(center.location, PathPointLocation::Inside);
    assert_eq!(
        path.evaluate(point(5.0, 5.0), PathFillRule::EvenOdd)
            .location,
        PathPointLocation::Outside,
        "the even-odd hole"
    );
    let ring = path.evaluate(point(1.0, 5.0), PathFillRule::EvenOdd);
    assert_eq!((ring.winding.abs(), ring.parity), (1, true));
    assert_eq!(ring.location, PathPointLocation::Inside);
    let opposite: Vec<_> = same.iter().rev().copied().collect();
    let mut holed = polygon_commands(&outer);
    holed.extend(polygon_commands(&opposite));
    let holed = flatten(holed);
    let hole = holed.evaluate(point(5.0, 5.0), PathFillRule::NonZero);
    assert_eq!(
        (hole.winding, hole.location),
        (0, PathPointLocation::Outside)
    );
    for boundary in [point(0.0, 5.0), point(10.0, 10.0), point(2.0, 3.5)] {
        assert_eq!(
            holed.evaluate(boundary, PathFillRule::NonZero).location,
            PathPointLocation::Boundary
        );
    }
    assert_eq!(
        holed
            .evaluate(point(11.0, 5.0), PathFillRule::NonZero)
            .location,
        PathPointLocation::Outside
    );
    let tiny = f64::from_bits(1);
    let origin = point(0.0, 0.0);
    // The determinant tiny*tiny underflows binary64 to zero; the exact sign is positive.
    assert_eq!(
        exact_orientation(origin, point(tiny, 0.0), point(0.0, tiny)),
        PathOrientation::Left
    );
    assert_eq!(
        exact_orientation(origin, point(0.0, tiny), point(tiny, 0.0)),
        PathOrientation::Right
    );
    assert_eq!(
        exact_orientation(point(1.0, 1.0), point(3.0, 3.0), point(2.0, 2.0)),
        PathOrientation::Collinear
    );
    let large = 1.0e11;
    assert_eq!(
        exact_orientation(
            point(large, large),
            point(-large, -large),
            point(large + 1.0, large)
        ),
        PathOrientation::Left
    );
}

#[test]
fn affine_snapshot_and_flattened_copies_preserve_order_reflection_and_closure() {
    let cubic = PathSnapshot::from_commands(vec![
        PathCommand::Move(point(1.0, 1.0)),
        PathCommand::Cubic {
            control_one: point(2.0, 3.0),
            control_two: point(4.0, 3.0),
            end: point(5.0, 1.0),
        },
        PathCommand::Close,
    ])
    .unwrap();
    let mirror = VectorTransform::new(2.0, 0.0, 0.0, -1.0, 10.0, 20.0).unwrap();
    let mapped = cubic.transformed(mirror).unwrap();
    assert_eq!(
        mapped.commands(),
        [
            PathCommand::Move(point(12.0, 19.0)),
            PathCommand::Cubic {
                control_one: point(14.0, 17.0),
                control_two: point(18.0, 17.0),
                end: point(20.0, 19.0),
            },
            PathCommand::Close,
        ]
    );
    let explode = VectorTransform::scaling(MAX_PATH_COORDINATE, 1.0).unwrap();
    assert_eq!(
        cubic.transformed(explode).unwrap_err(),
        VectorTransformError::Path(PathError::CoordinateLimit)
    );
    assert_eq!(cubic.commands()[0], PathCommand::Move(point(1.0, 1.0)));

    let square = flatten(polygon_commands(&[
        (0.0, 0.0),
        (2.0, 0.0),
        (2.0, 1.0),
        (0.0, 1.0),
    ]))
    .with_coverage_mask(PathCoverageMask::Subpixel(PathSubpixelOrder::Bgr));
    let reflected = square.transformed(mirror).unwrap();
    assert_eq!(
        reflected.points(),
        [
            point(10.0, 20.0),
            point(14.0, 20.0),
            point(14.0, 19.0),
            point(10.0, 19.0)
        ]
    );
    assert_eq!(reflected.contours(), square.contours());
    assert_eq!(reflected.fill_edge_count(), square.fill_edge_count());
    assert_eq!(reflected.coverage_mask(), square.coverage_mask());
    assert!((reflected.tolerance() - square.tolerance() * 5f64.sqrt()).abs() < 1e-15);
    let collapsed = square
        .transformed(VectorTransform::scaling(0.0, 1.0).unwrap())
        .unwrap();
    assert!(collapsed.points().iter().all(|vertex| vertex.x() == 0.0));
    assert_eq!(
        collapsed.fill_edge_count(),
        4,
        "collapse keeps degenerate edges"
    );
    assert_eq!(collapsed.tolerance(), square.tolerance());
    assert_eq!(
        square.transformed(explode).unwrap_err(),
        VectorTransformError::Path(PathError::CoordinateLimit)
    );
    assert_eq!(
        square.points()[1],
        point(2.0, 0.0),
        "failed copies change nothing"
    );
}

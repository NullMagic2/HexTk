//! Module: hex_toolkit.tests.verify_hex.h07.grid
//! Purpose: Verify Grid ownership, cell lookup, line insertion and removal, properties, the
//! static GridLayout track algorithm and the contextual GridMeasureContext.
//! Created: 2026-11-18
//! Architecture: Grids hold support Leaf children; GridLayout receives explicit caller requests
//! so every track and rectangle follows gtkgrid.c arithmetic exactly, and GridMeasureContext
//! receives a recording height-for-width provider.

use crate::hex_h07_support::{Log, assert_admission_refusals, leaf, pixels, show};
use hex_toolkit::grid::{
    Grid, GridAttachment, GridAxis, GridBaselinePosition, GridChildId, GridError, GridProperty,
    GridPropertyValue, GridSide, MAX_GRID_SPACING,
};
use hex_toolkit::grid_layout::{
    GridChildRequest, GridLayout, GridLayoutDirection, GridLayoutError,
};
use hex_toolkit::grid_measure::{
    GridChildMeasureSpec, GridChildMeasurement, GridMeasureContext, GridMeasureError,
    GridMeasureQuery, GridRequestMode,
};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;

fn cell(left: i32, top: i32, width: u32, height: u32) -> GridAttachment {
    GridAttachment::new(left, top, width, height).unwrap()
}

fn shown_grid() -> Grid {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    grid
}

fn attachment_of(grid: &Grid, id: GridChildId) -> (i32, i32, u32, u32) {
    let attachment = grid.child(id).unwrap().attachment;
    (
        attachment.left(),
        attachment.top(),
        attachment.width(),
        attachment.height(),
    )
}

#[test]
fn grid_children_overlap_newest_first_and_attach_relative_to_siblings() {
    let grid = shown_grid();
    assert_admission_refusals(&OwnedWidget::new(grid.clone()), |child| {
        grid.attach_object(child.clone(), cell(9, 9, 1, 1))
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    });
    assert!(matches!(
        GridAttachment::new(0, 0, 0, 1),
        Err(GridError::EmptySpan)
    ));
    assert!(matches!(
        GridAttachment::new(i32::MAX, 0, 1, 1),
        Err(GridError::CoordinateOverflow)
    ));
    let negative = GridAttachment::new(-3, -2, 2, 1).unwrap();
    assert_eq!((negative.right(), negative.bottom()), (-1, -1));
    let (a, cover, c) = (leaf("a", 1, 1), leaf("cover", 1, 1), leaf("c", 1, 1));
    let id_a = grid.attach(a.clone(), cell(0, 0, 1, 1)).unwrap();
    let id_cover = grid.attach(cover.clone(), cell(0, 0, 2, 2)).unwrap();
    assert_eq!(
        grid.get_child_at(0, 0).unwrap().id,
        id_cover,
        "newest child wins"
    );
    cover.hide().unwrap();
    assert_eq!(
        grid.get_child_at(1, 1).unwrap().id,
        id_cover,
        "visibility does not filter lookup"
    );
    let id_c = grid
        .attach_next_to(c.clone(), Some(id_a), GridSide::Right, 2, 1)
        .unwrap();
    assert_eq!(attachment_of(&grid, id_c), (1, 0, 2, 1));
    let d = leaf("d", 1, 1);
    let id_d = grid
        .attach_next_to(d.clone(), Some(id_c), GridSide::Bottom, 1, 3)
        .unwrap();
    assert_eq!(attachment_of(&grid, id_d), (1, 1, 1, 3));
    let e = leaf("e", 1, 1);
    let id_e = grid
        .attach_next_to(e.clone(), Some(id_a), GridSide::Top, 1, 1)
        .unwrap();
    assert_eq!(
        attachment_of(&grid, id_e),
        (0, -1, 1, 1),
        "negative rows are valid"
    );
    assert!(matches!(
        grid.attach_next_to(leaf("z", 1, 1), Some(id_a), GridSide::Left, 0, 1),
        Err(GridError::EmptySpan)
    ));
    grid.set_attachment(id_a, cell(4, 4, 1, 1)).unwrap();
    assert_eq!(grid.get_child_at(4, 4).unwrap().id, id_a);
    assert_eq!(grid.get_child_at(9, 9).map(|child| child.id), None);
    grid.remove(id_a).unwrap();
    assert!(a.container_parent().is_none() && !a.is_destroyed());
    assert!(matches!(grid.remove(id_a), Err(GridError::MissingChild)));
    let other = Grid::new();
    assert!(matches!(other.remove(id_c), Err(GridError::ForeignChild)));
    d.destroy();
    assert!(
        matches!(grid.child(id_d), Err(GridError::MissingChild)),
        "a destroyed child leaves the grid"
    );
    grid.widget().destroy();
    assert!(
        c.is_destroyed() && e.is_destroyed(),
        "grid destruction destroys children"
    );
    assert!(grid.attach(leaf("late", 1, 1), cell(0, 0, 1, 1)).is_err());
}

#[test]
fn grid_lines_insert_and_remove_with_span_growth_shrink_and_detachment() {
    let grid = shown_grid();
    let (a, b, c) = (leaf("a", 1, 1), leaf("b", 1, 1), leaf("c", 1, 1));
    let id_a = grid.attach(a.clone(), cell(0, 0, 1, 1)).unwrap();
    let id_b = grid.attach(b.clone(), cell(0, 1, 1, 2)).unwrap();
    let id_c = grid.attach(c.clone(), cell(1, 2, 1, 1)).unwrap();
    grid.set_row_baseline_position(2, GridBaselinePosition::Top);
    grid.set_baseline_row(2);
    let log = Log::default();
    for (widget, name) in [(&a, "a"), (&b, "b"), (&c, "c")] {
        let sink = log.clone();
        widget
            .connect_child_notify(move |event| sink.push(format!("{name} {}", event.property)))
            .unwrap();
    }
    grid.insert_row(2).unwrap();
    assert_eq!(attachment_of(&grid, id_a), (0, 0, 1, 1));
    assert_eq!(
        attachment_of(&grid, id_b),
        (0, 1, 1, 3),
        "a crossing span grows"
    );
    assert_eq!(attachment_of(&grid, id_c), (1, 3, 1, 1), "later rows shift");
    let mut notified = log.take();
    notified.sort();
    assert_eq!(notified, ["b height", "c top-attach"]);
    assert_eq!(grid.row_baseline_position(3), GridBaselinePosition::Top);
    assert_eq!(grid.row_baseline_position(2), GridBaselinePosition::Center);
    assert_eq!(
        grid.baseline_row(),
        2,
        "the global baseline row is not shifted"
    );
    grid.insert_next_to(id_c, GridSide::Left).unwrap();
    assert_eq!(attachment_of(&grid, id_c), (2, 3, 1, 1));
    log.take();
    grid.remove_row(0).unwrap();
    assert!(
        matches!(grid.child(id_a), Err(GridError::MissingChild)),
        "a zero span detaches the child"
    );
    assert!(a.container_parent().is_none() && !a.is_destroyed());
    assert_eq!(attachment_of(&grid, id_b), (0, 0, 1, 3));
    assert_eq!(attachment_of(&grid, id_c), (2, 2, 1, 1));
    assert_eq!(
        grid.row_baseline_position(3),
        GridBaselinePosition::Top,
        "removal keeps row properties where GTK keeps them"
    );
    grid.remove_column(1).unwrap();
    assert_eq!(attachment_of(&grid, id_c), (1, 2, 1, 1));
    grid.widget().destroy();
}

#[test]
fn grid_properties_validate_spacing_and_notify_changed_values() {
    let grid = shown_grid();
    let log = Log::default();
    let sink = log.clone();
    grid.connect_property_notify(move |event| {
        sink.push(format!("{} {:?}", event.property.name(), event.value))
    });
    assert!(matches!(
        grid.set_row_spacing(MAX_GRID_SPACING + 1),
        Err(GridError::SpacingOutOfRange)
    ));
    grid.set_row_spacing(MAX_GRID_SPACING).unwrap();
    grid.set_row_spacing(MAX_GRID_SPACING).unwrap();
    grid.set_spacing(GridAxis::Columns, 3).unwrap();
    grid.set_homogeneous(GridAxis::Rows, true);
    grid.set_property(GridProperty::BaselineRow, GridPropertyValue::Row(-4))
        .unwrap();
    assert!(matches!(
        grid.set_property(GridProperty::BaselineRow, GridPropertyValue::Spacing(1)),
        Err(GridError::WrongProperty)
    ));
    assert_eq!(
        log.take(),
        [
            format!("row-spacing Spacing({MAX_GRID_SPACING})"),
            "column-spacing Spacing(3)".to_owned(),
            "row-homogeneous Homogeneous(true)".to_owned(),
            "baseline-row Row(-4)".to_owned()
        ],
        "equal writes notify nothing"
    );
    assert_eq!(
        (
            grid.row_spacing(),
            grid.column_spacing(),
            grid.row_homogeneous()
        ),
        (MAX_GRID_SPACING, 3, true)
    );
    assert!(!grid.column_homogeneous());
    assert_eq!(
        grid.property(GridProperty::BaselineRow),
        GridPropertyValue::Row(-4)
    );
    grid.widget().destroy();
}

fn request(id: GridChildId, width: (u32, u32), height: (u32, u32)) -> GridChildRequest {
    GridChildRequest {
        id,
        width: RequestedSize::new(width.0, width.1).unwrap(),
        height: RequestedSize::new(height.0, height.1).unwrap(),
        horizontal_expand: false,
        vertical_expand: false,
        baselines: None,
    }
}

fn rectangles(
    allocation: &hex_toolkit::grid_layout::GridAllocation,
    ids: &[GridChildId],
) -> Vec<String> {
    ids.iter()
        .map(|id| {
            let child = allocation
                .children
                .iter()
                .find(|child| child.id == *id)
                .unwrap();
            show(child.rect)
        })
        .collect()
}

/// A grid with A (0,0), B (1,0) and C spanning both columns of row 1.
fn spanning_grid() -> (Grid, [GridChildId; 3]) {
    let grid = shown_grid();
    grid.set_column_spacing(2).unwrap();
    grid.set_row_spacing(1).unwrap();
    let a = grid.attach(leaf("a", 1, 1), cell(0, 0, 1, 1)).unwrap();
    let b = grid.attach(leaf("b", 1, 1), cell(1, 0, 1, 1)).unwrap();
    let c = grid.attach(leaf("c", 1, 1), cell(0, 1, 2, 1)).unwrap();
    (grid, [a, b, c])
}

#[test]
fn grid_tracks_take_nonspanning_maxima_then_spread_spanning_deficits_late() {
    let (grid, [a, b, c]) = spanning_grid();
    let requests = [
        request(a, (10, 20), (5, 5)),
        request(b, (6, 6), (8, 8)),
        request(c, (41, 51), (4, 4)),
    ];
    let layout = GridLayout::new(&grid.snapshot(), &requests).unwrap();
    let columns: Vec<_> = layout
        .track_requests(GridAxis::Columns)
        .iter()
        .map(|track| (track.index, track.size.minimum(), track.size.natural()))
        .collect();
    assert_eq!(
        columns,
        [(0, 21, 31), (1, 18, 18)],
        "a 23 pixel deficit gives 11 to the first column and the remainder 12 to the last"
    );
    let measured = layout.measurement();
    assert_eq!(
        (
            measured.width.minimum(),
            measured.width.natural(),
            measured.height.minimum(),
            measured.height.natural()
        ),
        (41, 51, 13, 13)
    );
    let ids = [a, b, c];
    let allocation = layout
        .allocate(pixels(0, 0, 60, 20), GridLayoutDirection::LeftToRight)
        .unwrap();
    assert_eq!(
        rectangles(&allocation, &ids),
        ["0,0 31x8", "33,0 18x8", "0,9 51x4"],
        "without expanding tracks the surplus stays unused"
    );
    let mirrored = layout
        .allocate(pixels(0, 0, 60, 20), GridLayoutDirection::RightToLeft)
        .unwrap();
    assert_eq!(
        rectangles(&mirrored, &ids),
        ["29,0 31x8", "9,0 18x8", "9,9 51x4"]
    );
    let mut expanding = requests;
    expanding[1].horizontal_expand = true;
    let layout = GridLayout::new(&grid.snapshot(), &expanding).unwrap();
    let allocation = layout
        .allocate(pixels(10, 5, 60, 20), GridLayoutDirection::LeftToRight)
        .unwrap();
    assert_eq!(
        rectangles(&allocation, &ids),
        ["10,5 20x8", "32,5 38x8", "10,14 60x4"],
        "the spanning deficit goes to the expanding column, which also takes the surplus; \
         rectangles include the parent origin"
    );
    assert_eq!(
        GridLayout::new(&grid.snapshot(), &requests[..2]).err(),
        Some(GridLayoutError::MissingChildRequest)
    );
    assert_eq!(
        GridLayout::new(
            &grid.snapshot(),
            &[requests[0], requests[0], requests[1], requests[2]]
        )
        .err(),
        Some(GridLayoutError::DuplicateChild)
    );
    grid.widget().destroy();
}

#[test]
fn homogeneous_grid_tracks_split_evenly_with_earlier_remainders_and_hidden_children_vanish() {
    let (grid, [a, b, c]) = spanning_grid();
    grid.set_column_homogeneous(true);
    let requests = [
        request(a, (10, 20), (5, 5)),
        request(b, (6, 6), (8, 8)),
        request(c, (41, 51), (4, 4)),
    ];
    let layout = GridLayout::new(&grid.snapshot(), &requests).unwrap();
    let allocation = layout
        .allocate(pixels(0, 0, 61, 13), GridLayoutDirection::LeftToRight)
        .unwrap();
    assert_eq!(
        rectangles(&allocation, &[a, b, c]),
        ["0,0 30x8", "32,0 29x8", "0,9 61x4"]
    );
    let undersized = layout
        .allocate(pixels(0, 0, 0, 13), GridLayoutDirection::LeftToRight)
        .unwrap();
    assert!(
        undersized.columns.iter().any(|track| track.size < 0),
        "undersized homogeneous tracks keep raw negative sizes"
    );
    let floor = rectangles(&undersized, &[a]);
    assert_eq!(floor, ["0,0 1x8"], "visible children still get one pixel");
    let child_b: WidgetState = grid.child(b).unwrap().widget;
    child_b.hide().unwrap();
    let layout = GridLayout::new(&grid.snapshot(), &requests).unwrap();
    let allocation = layout
        .allocate(pixels(0, 0, 61, 13), GridLayoutDirection::LeftToRight)
        .unwrap();
    assert!(
        allocation.children.iter().all(|child| child.id != b),
        "hidden children get no rectangle"
    );
    assert_eq!(
        layout.measurement().height.minimum(),
        10,
        "row 0 shrinks to A"
    );
    grid.widget().destroy();
}

fn spec(id: GridChildId, mode: GridRequestMode) -> GridChildMeasureSpec {
    GridChildMeasureSpec {
        id,
        mode,
        horizontal_expand: false,
        vertical_expand: false,
        direction: WidgetLayoutDirection::LeftToRight,
    }
}

#[test]
fn grid_contextual_measurement_votes_modes_and_measures_dependent_rows_per_column() {
    let grid = shown_grid();
    let a = grid.attach(leaf("a", 1, 1), cell(0, 0, 1, 1)).unwrap();
    let b = grid.attach(leaf("b", 1, 1), cell(1, 0, 1, 1)).unwrap();
    let c = grid.attach(leaf("c", 1, 1), cell(2, 0, 1, 1)).unwrap();
    let hfw = GridRequestMode::HeightForWidth;
    let wfh = GridRequestMode::WidthForHeight;
    let ltr = GridLayoutDirection::LeftToRight;
    let vote = |modes: [GridRequestMode; 3]| {
        let specs = [spec(a, modes[0]), spec(b, modes[1]), spec(c, modes[2])];
        GridMeasureContext::new(&grid, &specs, ltr).map(|context| context.request_mode())
    };
    assert_eq!(
        vote([hfw, wfh, GridRequestMode::ConstantSize]).unwrap(),
        hfw
    );
    assert_eq!(
        vote([wfh, wfh, hfw]).unwrap(),
        wfh,
        "a strict majority picks WFH"
    );
    assert!(matches!(
        GridMeasureContext::new(&grid, &[spec(a, hfw), spec(b, hfw)], ltr),
        Err(GridMeasureError::MissingChild)
    ));
    assert!(matches!(
        GridMeasureContext::new(
            &grid,
            &[spec(a, hfw), spec(a, hfw), spec(b, hfw), spec(c, hfw)],
            ltr
        ),
        Err(GridMeasureError::DuplicateChild)
    ));
    let context =
        GridMeasureContext::new(&grid, &[spec(a, hfw), spec(b, hfw), spec(c, hfw)], ltr).unwrap();
    let log = Log::default();
    let sink = log.clone();
    let mut provider = |query: &GridMeasureQuery| {
        sink.push(format!("{:?} {:?}", query.axis, query.for_size));
        let size = match (query.axis, query.for_size) {
            (GridAxis::Columns, _) => RequestedSize::new(10, 20).unwrap(),
            (GridAxis::Rows, Some(width)) => {
                let height = 180u32.div_ceil(width);
                RequestedSize::new(height, height).unwrap()
            }
            (GridAxis::Rows, None) => RequestedSize::new(6, 12).unwrap(),
        };
        Ok(GridChildMeasurement {
            size,
            baselines: None,
        })
    };
    let rows = context
        .measure(GridAxis::Rows, Some(45), None, &mut provider)
        .unwrap();
    assert_eq!((rows.size.minimum(), rows.size.natural()), (12, 12));
    let queries = log.take();
    assert_eq!(
        queries,
        [
            "Columns None",
            "Columns None",
            "Columns None",
            "Rows Some(15)",
            "Rows Some(15)",
            "Rows Some(15)"
        ],
        "width at the counterpart minimum of 45 first, then heights per column: {queries:?}"
    );
    let rows = context
        .measure(GridAxis::Rows, Some(10), None, &mut provider)
        .unwrap();
    assert_eq!(
        rows.size.minimum(),
        18,
        "a constraint below the minimum width of 30 measures at that minimum"
    );
    let failing = context.measure(GridAxis::Columns, None, None, &mut |_| {
        Err(GridMeasureError::CallbackRejected("declined".to_owned()))
    });
    assert!(matches!(
        failing,
        Err(GridMeasureError::CallbackRejected(_))
    ));
    let allocated = context
        .allocate(pixels(0, 0, 60, 30), None, &mut provider)
        .unwrap_or_else(|error| panic!("{error:?}"));
    assert_eq!(
        rectangles(&allocated.allocation, &[a, b, c]),
        ["0,0 20x9", "20,0 20x9", "40,0 20x9"],
        "natural widths, then heights for them; unexpanded rows keep their request"
    );
    grid.widget().destroy();
}

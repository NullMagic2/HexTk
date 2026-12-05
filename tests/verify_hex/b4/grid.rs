//! Module: hex_toolkit.tests.verify_hex.b4.grid
//! Purpose: Verify GridLayout baseline splitting, homogeneous requests, spanning and natural
//! distribution against GTK 3.24.52, plus capture and reuse life states and GridMeasureContext.
//! Created: 2026-11-29
//! Architecture: Each case builds a Grid of support leaves, gives GridLayout explicit requests
//! and compares every rectangle and baseline with V/probes/hex4-b/grid.out (a GtkGrid of
//! fixed-size leaves allocated with gtk_widget_size_allocate_with_baseline).

use crate::hex_h07_support::{Log, leaf, pixels};
use hex_toolkit::grid::{
    Grid, GridAttachment, GridAxis, GridBaselinePosition, GridChildId, MAX_GRID_SPACING,
};
use hex_toolkit::grid_layout::{
    GridChildBaselines, GridChildRequest, GridLayout, GridLayoutDirection, GridLayoutError,
};
use hex_toolkit::grid_measure::{
    GridChildMeasureSpec, GridChildMeasurement, GridMeasureContext, GridMeasureError,
    GridMeasureQuery, GridRequestMode,
};
use hex_toolkit::layout::{MAX_PIXEL_COUNT, RequestedSize};
use hex_toolkit::widget_layout::WidgetLayoutDirection;

fn cell(left: i32, top: i32, width: u32, height: u32) -> GridAttachment {
    GridAttachment::new(left, top, width, height).unwrap()
}

fn sizes(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

/// One named grid child with its caller request.
struct Placed {
    name: &'static str,
    request: GridChildRequest,
}

fn placed(
    grid: &Grid,
    name: &'static str,
    at: GridAttachment,
    width: (u32, u32),
    height: (u32, u32),
) -> Placed {
    let id = grid.attach(leaf(name, 1, 1), at).unwrap();
    Placed {
        name,
        request: GridChildRequest {
            id,
            width: sizes(width.0, width.1),
            height: sizes(height.0, height.1),
            horizontal_expand: false,
            vertical_expand: false,
            baselines: None,
        },
    }
}

fn layout_of(grid: &Grid, children: &[Placed]) -> GridLayout {
    let requests: Vec<_> = children.iter().map(|child| child.request).collect();
    GridLayout::new(&grid.snapshot(), &requests).unwrap()
}

fn name_of(children: &[Placed], id: GridChildId) -> &'static str {
    children
        .iter()
        .find(|child| child.request.id == id)
        .unwrap()
        .name
}

/// "A=x,y wxh bN ..." in name order, in the probe's format (b-1 for no baseline).
fn allocate(
    layout: &GridLayout,
    children: &[Placed],
    width: u32,
    height: u32,
    baseline: Option<u32>,
) -> String {
    let allocation = layout
        .allocate_with_baseline(
            pixels(0, 0, width, height),
            GridLayoutDirection::LeftToRight,
            baseline,
        )
        .unwrap();
    let mut parts: Vec<_> = allocation
        .children
        .iter()
        .map(|child| {
            format!(
                "{}={},{} {}x{} b{}",
                name_of(children, child.id),
                child.rect.x(),
                child.rect.y(),
                child.rect.width(),
                child.rect.height(),
                child.baseline.unwrap_or(-1)
            )
        })
        .collect();
    parts.sort();
    parts.join(" ")
}

fn requests_of(layout: &GridLayout) -> String {
    let measured = layout.measurement();
    format!(
        "width {},{} height {},{} baseline {},{}",
        measured.width.minimum(),
        measured.width.natural(),
        measured.height.minimum(),
        measured.height.natural(),
        measured.minimum_baseline.map_or(-1, i64::from),
        measured.natural_baseline.map_or(-1, i64::from)
    )
}

/// Rows A (10 high), B (20/30 high, baselines 15/20) and C (5 high); baseline row 1.
fn baseline_rows(expand: bool, homogeneous: bool) -> (Grid, Vec<Placed>) {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    let mut a = placed(&grid, "A", cell(0, 0, 1, 1), (10, 10), (10, 10));
    let mut b = placed(&grid, "B", cell(0, 1, 1, 1), (10, 10), (20, 30));
    let mut c = placed(&grid, "C", cell(0, 2, 1, 1), (10, 10), (5, 5));
    b.request.baselines = Some(GridChildBaselines {
        minimum: 15,
        natural: 20,
    });
    a.request.vertical_expand = expand;
    c.request.vertical_expand = expand;
    grid.set_baseline_row(1);
    grid.set_row_homogeneous(homogeneous);
    (grid, vec![a, b, c])
}

#[test]
fn allocated_parent_baselines_split_rows_like_gtk_grid() {
    let (grid, rows) = baseline_rows(false, false);
    let layout = layout_of(&grid, &rows);
    assert_eq!(
        requests_of(&layout),
        "width 10,10 height 35,45 baseline 25,30"
    );
    let cases: [(u32, Option<u32>, &str); 5] = [
        (
            100,
            Some(60),
            "A=0,35 10x10 b-1 B=0,45 10x30 b15 C=0,75 10x5 b-1",
        ),
        (
            100,
            None,
            "A=0,0 10x10 b-1 B=0,10 10x30 b20 C=0,40 10x5 b-1",
        ),
        (
            100,
            Some(5),
            "A=0,-20 10x10 b-1 B=0,-10 10x30 b15 C=0,20 10x5 b-1",
        ),
        (
            40,
            Some(200),
            "A=0,175 10x10 b-1 B=0,185 10x20 b15 C=0,205 10x5 b-1",
        ),
        (
            20,
            Some(10),
            "A=0,-15 10x10 b-1 B=0,-5 10x20 b15 C=0,15 10x5 b-1",
        ),
    ];
    for (height, baseline, expected) in cases {
        assert_eq!(
            allocate(&layout, &rows, 50, height, baseline),
            expected,
            "height {height} baseline {baseline:?}"
        );
    }
    for (position, unaligned) in [
        (GridBaselinePosition::Top, 15),
        (GridBaselinePosition::Center, 20),
        (GridBaselinePosition::Bottom, 25),
    ] {
        grid.set_row_baseline_position(1, position);
        let layout = layout_of(&grid, &rows);
        assert_eq!(
            allocate(&layout, &rows, 50, 100, Some(60)),
            "A=0,35 10x10 b-1 B=0,45 10x30 b15 C=0,75 10x5 b-1",
            "an allocated baseline ignores the row position {position:?}"
        );
        assert_eq!(
            allocate(&layout, &rows, 50, 100, None),
            format!("A=0,0 10x10 b-1 B=0,10 10x30 b{unaligned} C=0,40 10x5 b-1"),
            "without one the row position places the baseline"
        );
    }
    grid.widget().destroy();
}

#[test]
fn baseline_partitions_expand_independently_and_homogeneous_rows_take_the_smaller_share() {
    let (grid, rows) = baseline_rows(true, false);
    let layout = layout_of(&grid, &rows);
    assert_eq!(
        requests_of(&layout),
        "width 10,10 height 35,45 baseline 25,30"
    );
    for (baseline, expected) in [
        (
            Some(60),
            "A=0,0 10x45 b-1 B=0,45 10x30 b15 C=0,75 10x25 b-1",
        ),
        (
            Some(20),
            "A=0,-5 10x10 b-1 B=0,5 10x30 b15 C=0,35 10x65 b-1",
        ),
        (None, "A=0,0 10x38 b-1 B=0,38 10x30 b20 C=0,68 10x32 b-1"),
    ] {
        assert_eq!(
            allocate(&layout, &rows, 50, 100, baseline),
            expected,
            "expanding rows, baseline {baseline:?}"
        );
    }
    let (grid_h, rows_h) = baseline_rows(false, true);
    let layout = layout_of(&grid_h, &rows_h);
    assert_eq!(
        requests_of(&layout),
        "width 10,10 height 60,90 baseline 35,50"
    );
    for (height, baseline, expected) in [
        (
            100,
            Some(60),
            "A=0,17 10x28 b-1 B=0,45 10x27 b15 C=0,72 10x27 b-1",
        ),
        (
            100,
            Some(20),
            "A=0,0 10x5 b-1 B=0,5 10x5 b15 C=0,10 10x5 b-1",
        ),
        (
            100,
            None,
            "A=0,0 10x34 b-1 B=0,34 10x33 b21 C=0,67 10x33 b-1",
        ),
        (
            61,
            Some(30),
            "A=0,0 10x15 b-1 B=0,15 10x15 b15 C=0,30 10x15 b-1",
        ),
    ] {
        assert_eq!(
            allocate(&layout, &rows_h, 50, height, baseline),
            expected,
            "homogeneous rows, height {height} baseline {baseline:?}"
        );
    }
    let (grid_both, rows_both) = baseline_rows(true, true);
    assert_eq!(
        allocate(
            &layout_of(&grid_both, &rows_both),
            &rows_both,
            50,
            100,
            Some(60)
        ),
        "A=0,17 10x28 b-1 B=0,45 10x27 b15 C=0,72 10x27 b-1",
        "homogeneous rows ignore expansion"
    );
    assert_eq!(
        layout
            .allocate_with_baseline(
                pixels(0, 0, 50, 100),
                GridLayoutDirection::LeftToRight,
                Some(MAX_PIXEL_COUNT + 1)
            )
            .err(),
        Some(GridLayoutError::InvalidBaseline),
        "a parent baseline beyond the pixel range is refused"
    );
    for grid in [grid, grid_h, grid_both] {
        grid.widget().destroy();
    }
}

fn homogeneous_columns() -> Grid {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    grid.set_column_homogeneous(true);
    grid.set_column_spacing(4).unwrap();
    grid
}

#[test]
fn homogeneous_requests_keep_empty_track_spacing_and_raw_minimum_natural_pairs() {
    let grid = homogeneous_columns();
    let gap = vec![
        placed(&grid, "A", cell(0, 0, 1, 1), (10, 20), (5, 5)),
        placed(&grid, "B", cell(2, 0, 1, 1), (6, 30), (5, 5)),
    ];
    let layout = layout_of(&grid, &gap);
    assert_eq!(
        requests_of(&layout),
        "width 34,94 height 5,5 baseline -1,-1"
    );
    assert_eq!(
        allocate(&layout, &gap, 100, 5, None),
        "A=0,0 48x5 b-1 B=52,0 48x5 b-1"
    );
    assert_eq!(
        allocate(&layout, &gap, 20, 5, None),
        "A=0,0 8x5 b-1 B=12,0 8x5 b-1"
    );
    let empty = layout
        .track_requests(GridAxis::Columns)
        .iter()
        .map(|track| {
            (
                track.index,
                track.size.minimum(),
                track.size.natural(),
                track.empty,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        empty,
        [(0, 10, 30, false), (1, 10, 30, true), (2, 10, 30, false)],
        "the second pass raises every track, the empty one included, to the maxima"
    );
    grid.widget().destroy();

    let grid = homogeneous_columns();
    let spanning = vec![
        placed(&grid, "A", cell(0, 0, 1, 1), (10, 20), (5, 5)),
        placed(&grid, "C", cell(0, 1, 2, 1), (31, 51), (5, 5)),
    ];
    let layout = layout_of(&grid, &spanning);
    assert_eq!(
        requests_of(&layout),
        "width 32,52 height 10,10 baseline -1,-1"
    );
    assert_eq!(
        allocate(&layout, &spanning, 100, 10, None),
        "A=0,0 48x5 b-1 C=0,5 100x5 b-1"
    );
    grid.widget().destroy();

    let grid = homogeneous_columns();
    let hidden = vec![
        placed(&grid, "A", cell(0, 0, 1, 1), (10, 20), (5, 5)),
        placed(&grid, "B", cell(1, 0, 1, 1), (50, 60), (5, 5)),
    ];
    grid.child(hidden[1].request.id)
        .unwrap()
        .widget
        .hide()
        .unwrap();
    let layout = layout_of(&grid, &hidden);
    assert_eq!(
        requests_of(&layout),
        "width 20,40 height 5,5 baseline -1,-1"
    );
    assert_eq!(allocate(&layout, &hidden, 100, 5, None), "A=0,0 100x5 b-1");
    grid.widget().destroy();

    let grid = homogeneous_columns();
    let layout = layout_of(&grid, &[]);
    assert_eq!(requests_of(&layout), "width 0,0 height 0,0 baseline -1,-1");
    assert!(layout.track_requests(GridAxis::Columns).is_empty());
    grid.widget().destroy();
}

#[test]
fn spanning_deficits_skip_hidden_expanders_and_cross_empty_tracks_like_gtk() {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    let mut hidden = placed(&grid, "H", cell(0, 0, 1, 1), (10, 10), (5, 5));
    hidden.request.horizontal_expand = true;
    let mut spanning = placed(&grid, "C", cell(0, 1, 2, 1), (41, 41), (5, 5));
    spanning.request.horizontal_expand = true;
    let children = vec![
        hidden,
        placed(&grid, "B", cell(1, 0, 1, 1), (10, 10), (5, 5)),
        spanning,
        placed(&grid, "D", cell(0, 2, 1, 1), (1, 1), (5, 5)),
    ];
    grid.child(children[0].request.id)
        .unwrap()
        .widget
        .hide()
        .unwrap();
    let layout = layout_of(&grid, &children);
    assert_eq!(
        requests_of(&layout),
        "width 41,41 height 15,15 baseline -1,-1"
    );
    assert_eq!(
        allocate(&layout, &children, 41, 15, None),
        "B=16,0 25x5 b-1 C=0,5 41x5 b-1 D=0,10 16x5 b-1"
    );
    assert_eq!(
        allocate(&layout, &children, 60, 15, None),
        "B=26,0 34x5 b-1 C=0,5 60x5 b-1 D=0,10 26x5 b-1"
    );
    grid.widget().destroy();

    let grid = Grid::new();
    grid.widget().show().unwrap();
    grid.set_column_spacing(3).unwrap();
    let over_empty = vec![
        placed(&grid, "A", cell(0, 0, 1, 1), (4, 4), (5, 5)),
        placed(&grid, "C", cell(0, 1, 3, 1), (40, 47), (5, 5)),
    ];
    let layout = layout_of(&grid, &over_empty);
    assert_eq!(
        requests_of(&layout),
        "width 40,47 height 10,10 baseline -1,-1"
    );
    assert_eq!(
        allocate(&layout, &over_empty, 47, 10, None),
        "A=0,0 16x5 b-1 C=0,5 47x5 b-1"
    );
    grid.widget().destroy();
}

#[test]
fn natural_distribution_keeps_raw_minimum_geometry_when_the_parent_is_undersized() {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    grid.set_column_spacing(4).unwrap();
    let mut children = vec![
        placed(&grid, "A", cell(0, 0, 1, 1), (10, 20), (5, 5)),
        placed(&grid, "B", cell(1, 0, 1, 1), (10, 30), (5, 5)),
    ];
    let layout = layout_of(&grid, &children);
    assert_eq!(
        requests_of(&layout),
        "width 24,54 height 5,5 baseline -1,-1"
    );
    for (width, expected) in [
        (15, "A=0,0 10x5 b-1 B=14,0 10x5 b-1"),
        (2, "A=0,0 10x5 b-1 B=14,0 10x5 b-1"),
        (0, "A=0,0 10x5 b-1 B=14,0 10x5 b-1"),
        (30, "A=0,0 13x5 b-1 B=17,0 13x5 b-1"),
    ] {
        assert_eq!(
            allocate(&layout, &children, width, 5, None),
            expected,
            "width {width}"
        );
    }
    children[1].request.horizontal_expand = true;
    let layout = layout_of(&grid, &children);
    assert_eq!(
        allocate(&layout, &children, 100, 5, None),
        "A=0,0 20x5 b-1 B=24,0 76x5 b-1"
    );
    assert_eq!(
        layout
            .allocate(
                pixels(0, 0, MAX_PIXEL_COUNT + 1, 5),
                GridLayoutDirection::LeftToRight
            )
            .err(),
        Some(GridLayoutError::ArithmeticOverflow),
        "bounds beyond the pixel range are refused"
    );
    grid.widget().destroy();
}

#[test]
fn captured_layouts_keep_no_widgets_and_reallocate_identically_after_the_grid_is_gone() {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    grid.set_column_spacing(2).unwrap();
    grid.set_row_homogeneous(true);
    let mut children = vec![
        placed(&grid, "A", cell(0, 0, 1, 1), (10, 20), (5, 9)),
        placed(&grid, "B", cell(1, 0, 1, 2), (6, 6), (8, 8)),
        placed(&grid, "C", cell(0, 1, 2, 1), (41, 51), (4, 4)),
        placed(&grid, "D", cell(5, 5, 1, 1), (7, 7), (7, 7)),
    ];
    children[2].request.horizontal_expand = true;
    let dead = grid.child(children[3].request.id).unwrap().widget;
    dead.destroy();
    assert!(
        grid.child(children[3].request.id).is_err(),
        "a destroyed child leaves the grid"
    );
    children.pop();
    let weak: Vec<_> = grid
        .snapshot()
        .children
        .iter()
        .map(|child| child.widget.downgrade())
        .collect();
    let layout = layout_of(&grid, &children);
    let first = allocate(&layout, &children, 80, 30, None);
    let copy = layout.clone();
    grid.widget().destroy();
    drop(grid);
    assert!(
        weak.iter().all(|widget| widget.upgrade().is_none()),
        "the captured layout and its clone keep no widget alive"
    );
    assert_eq!(
        allocate(&layout, &children, 80, 30, None),
        first,
        "reallocation after the grid is gone"
    );
    assert_eq!(allocate(&copy, &children, 80, 30, None), first);
    drop(layout);
    assert_eq!(
        allocate(&copy, &children, 80, 30, None),
        first,
        "the clone outlives its original"
    );
    let tracks = copy.track_requests(GridAxis::Rows);
    assert_eq!(
        tracks
            .iter()
            .map(|track| (track.index, track.size.minimum(), track.size.natural()))
            .collect::<Vec<_>>(),
        [(0, 5, 9), (1, 5, 9)],
        "homogeneous rows share the nonspanning maxima; B's span of 8 already fits"
    );
    let rtl = copy
        .allocate(pixels(0, 0, 80, 30), GridLayoutDirection::RightToLeft)
        .unwrap();
    let ltr = copy
        .allocate(pixels(0, 0, 80, 30), GridLayoutDirection::LeftToRight)
        .unwrap();
    for (mirrored, plain) in rtl.children.iter().zip(&ltr.children) {
        assert_eq!(mirrored.id, plain.id, "children keep their captured order");
        assert_eq!(
            mirrored.rect.x(),
            80 - plain.rect.x() - i64::from(plain.rect.width()),
            "RTL mirrors each rectangle inside the bounds"
        );
    }
    assert_eq!(rtl.columns, ltr.columns, "track offsets are not mirrored");
}

#[test]
fn layout_capture_refuses_invalid_snapshots_and_baselines_without_partial_results() {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    let mut children = vec![
        placed(&grid, "A", cell(0, 0, 1, 1), (10, 10), (10, 10)),
        placed(&grid, "B", cell(1, 0, 1, 1), (10, 10), (10, 10)),
    ];
    let mut snapshot = grid.snapshot();
    snapshot.row_spacing = MAX_GRID_SPACING + 1;
    let requests: Vec<_> = children.iter().map(|child| child.request).collect();
    assert_eq!(
        GridLayout::new(&snapshot, &requests).err(),
        Some(GridLayoutError::InvalidSpacing)
    );
    let mut repeated = grid.snapshot();
    repeated.children.push(repeated.children[0].clone());
    assert_eq!(
        GridLayout::new(&repeated, &requests).err(),
        Some(GridLayoutError::DuplicateChild)
    );
    let other = Grid::new();
    let stranger = other.attach(leaf("x", 1, 1), cell(0, 0, 1, 1)).unwrap();
    let mut unknown = requests.clone();
    unknown.push(GridChildRequest {
        id: stranger,
        ..requests[0]
    });
    assert_eq!(
        GridLayout::new(&grid.snapshot(), &unknown).err(),
        Some(GridLayoutError::UnknownChild)
    );
    children[0].request.baselines = Some(GridChildBaselines {
        minimum: 11,
        natural: 5,
    });
    let requests: Vec<_> = children.iter().map(|child| child.request).collect();
    assert_eq!(
        GridLayout::new(&grid.snapshot(), &requests).err(),
        Some(GridLayoutError::InvalidBaseline),
        "a baseline beyond its height request"
    );
    assert_eq!(
        GridLayout::new(&grid.snapshot(), &[]).err(),
        Some(GridLayoutError::MissingChildRequest)
    );
    other.widget().destroy();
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
fn measure_contexts_return_owned_results_and_see_new_application_content_each_operation() {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    let a = grid.attach(leaf("a", 1, 1), cell(0, 0, 1, 1)).unwrap();
    let b = grid.attach(leaf("b", 1, 1), cell(1, 0, 1, 1)).unwrap();
    let hfw = GridRequestMode::HeightForWidth;
    let context = GridMeasureContext::new(
        &grid,
        &[spec(a, hfw), spec(b, hfw)],
        GridLayoutDirection::LeftToRight,
    )
    .unwrap();
    let content_width = std::rc::Rc::new(std::cell::Cell::new(10u32));
    let log = Log::default();
    let (sink, width_now) = (log.clone(), content_width.clone());
    let mut provider = move |query: &GridMeasureQuery| {
        sink.push(format!("{:?}", query.axis));
        let size = match query.axis {
            GridAxis::Columns => sizes(width_now.get(), width_now.get()),
            GridAxis::Rows => sizes(4, 4),
        };
        Ok(GridChildMeasurement {
            size,
            baselines: None,
        })
    };
    let first = context
        .measure(GridAxis::Columns, None, None, &mut provider)
        .unwrap();
    assert_eq!(log.take(), ["Columns", "Columns"], "one query per child");
    content_width.set(25);
    let second = context
        .measure(GridAxis::Columns, None, None, &mut provider)
        .unwrap();
    assert_eq!(
        (first.size.minimum(), second.size.minimum()),
        (20, 50),
        "results are owned: the next operation queries the changed content again"
    );
    let allocated = context
        .allocate(pixels(0, 0, 60, 10), None, &mut provider)
        .unwrap();
    grid.widget().destroy();
    drop(grid);
    assert_eq!(
        allocated.allocation.children.len(),
        2,
        "an owned allocation outlives the grid"
    );
    assert_eq!(
        context
            .measure(GridAxis::Columns, None, None, &mut provider)
            .unwrap()
            .size
            .minimum(),
        0,
        "the reused context measures the destroyed children as absent"
    );
    assert!(matches!(
        context.measure(
            GridAxis::Rows,
            Some(MAX_PIXEL_COUNT + 1),
            None,
            &mut provider
        ),
        Err(GridMeasureError::ArithmeticOverflow | GridMeasureError::NegativeConstraint)
    ));
}

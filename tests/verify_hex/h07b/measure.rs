//! Module: hex_toolkit.tests.verify_hex.h07b.measure
//! Purpose: Verify the contextual measure contexts of Grid, Paned and WidgetBox: base policy
//! (margins, size requests, baselines), constraint propagation, operation caches, center-widget
//! queries and their behaviour after the container changes or dies.
//! Created: 2026-11-24
//! Architecture: Containers hold support Leaf children whose base layout properties are set
//! explicitly; recording providers return fixed or height-for-width sizes, so every query and
//! aggregate is derived from gtkgrid.c, gtkpaned.c and gtkbox.c arithmetic.

use crate::hex_h07_support::{Log, leaf, owned, pixels, show};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::grid::{Grid, GridAttachment, GridAxis, GridChildId};
use hex_toolkit::grid_layout::{GridChildBaselines, GridLayoutDirection};
use hex_toolkit::grid_measure::{
    GridChildMeasureSpec, GridChildMeasurement, GridMeasureContext, GridMeasureError,
    GridMeasureQuery, GridRequestMode,
};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::paned::{Paned, PanedChildId, PanedError, PanedSlot};
use hex_toolkit::paned_layout::PanedChildPolicy;
use hex_toolkit::paned_measure::{
    PanedChildMeasureSpec, PanedMeasureContext, PanedMeasureError, PanedMeasureQuery,
    PanedMeasureTarget,
};
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxChildId, WidgetBoxError};
use hex_toolkit::widget_box_measure::{
    WidgetBoxChildMeasureSpec, WidgetBoxChildMeasurement, WidgetBoxMeasureContext,
    WidgetBoxMeasureError, WidgetBoxMeasureQuery,
};
use hex_toolkit::widget_layout::{
    WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection, WidgetMargins, WidgetRequestMode,
};
use std::collections::BTreeMap;

const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;
const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;
const CONSTANT: WidgetRequestMode = WidgetRequestMode::ConstantSize;
const HFW: WidgetRequestMode = WidgetRequestMode::HeightForWidth;

fn sizes(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn cell(left: i32, top: i32, width: u32, height: u32) -> GridAttachment {
    GridAttachment::new(left, top, width, height).unwrap()
}

fn grid_spec(id: GridChildId, mode: GridRequestMode) -> GridChildMeasureSpec {
    GridChildMeasureSpec {
        id,
        mode,
        horizontal_expand: false,
        vertical_expand: false,
        direction: LTR,
    }
}

#[test]
fn grid_measurement_applies_child_margins_explicit_heights_and_baseline_policy() {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    let (a, b) = (leaf("a", 1, 1), leaf("b", 1, 1));
    a.set_margins(WidgetMargins {
        left: 2,
        right: 3,
        top: 1,
        bottom: 0,
    })
    .unwrap();
    a.set_alignment(V, WidgetAlignment::Baseline).unwrap();
    b.set_alignment(V, WidgetAlignment::Baseline).unwrap();
    b.set_size_request(-1, 50).unwrap();
    let id_a = grid.attach(a.clone(), cell(0, 0, 1, 1)).unwrap();
    let id_b = grid.attach(b.clone(), cell(1, 0, 1, 1)).unwrap();
    let context = GridMeasureContext::new(
        &grid,
        &[grid_spec(id_a, CONSTANT), grid_spec(id_b, CONSTANT)],
        GridLayoutDirection::LeftToRight,
    )
    .unwrap();
    assert_eq!(context.request_mode(), CONSTANT);
    let log = Log::default();
    let sink = log.clone();
    let mut provider = |query: &GridMeasureQuery| {
        sink.push(format!("{:?} {:?}", query.axis, query.for_size));
        Ok(match query.axis {
            GridAxis::Columns => GridChildMeasurement {
                size: sizes(10, 20),
                baselines: None,
            },
            GridAxis::Rows => GridChildMeasurement {
                size: sizes(8, 12),
                baselines: Some(GridChildBaselines {
                    minimum: 6,
                    natural: 9,
                }),
            },
        })
    };
    let width = context
        .measure(GridAxis::Columns, Some(77), None, &mut provider)
        .unwrap();
    assert_eq!(
        (
            width.size.minimum(),
            width.size.natural(),
            width.minimum_baseline
        ),
        (25, 45, None),
        "a gains its 5 px of margins; widths have no baseline"
    );
    assert_eq!(
        log.take(),
        ["Columns None", "Columns None"],
        "constant children ignore constraints"
    );
    let height = context
        .measure(GridAxis::Rows, None, None, &mut provider)
        .unwrap();
    assert_eq!(
        (height.size.minimum(), height.size.natural()),
        (50, 50),
        "b's explicit height dominates the row"
    );
    assert_eq!(
        (height.minimum_baseline, height.natural_baseline),
        (Some(27), Some(28)),
        "a's baselines plus its top margin (7/10), centered in the 50 px row as GTK's Center \
         row baseline position does ((50 - 9) / 2 and (50 - 13) / 2 rounded down); b's \
         explicit height suppresses its baselines"
    );
    // Negative margins never shrink a request below the provider's content size.
    a.set_margins(WidgetMargins {
        left: -9,
        right: 0,
        top: 0,
        bottom: 0,
    })
    .unwrap();
    let context = GridMeasureContext::new(
        &grid,
        &[grid_spec(id_a, CONSTANT), grid_spec(id_b, CONSTANT)],
        GridLayoutDirection::LeftToRight,
    )
    .unwrap();
    let width = context
        .measure(GridAxis::Columns, None, None, &mut provider)
        .unwrap();
    assert_eq!((width.size.minimum(), width.size.natural()), (20, 40));
    // A baseline outside the content height is refused instead of being clamped.
    let mut bad = |query: &GridMeasureQuery| {
        Ok(GridChildMeasurement {
            size: sizes(8, 12),
            baselines: (query.axis == GridAxis::Rows).then_some(GridChildBaselines {
                minimum: 9,
                natural: 9,
            }),
        })
    };
    assert!(matches!(
        context.measure(GridAxis::Rows, None, None, &mut bad),
        Err(GridMeasureError::UnsupportedBaseline)
    ));
    assert!(matches!(
        context.measure(GridAxis::Rows, Some(u32::MAX), None, &mut provider),
        Err(GridMeasureError::ArithmeticOverflow)
    ));
    grid.widget().destroy();
}

#[test]
fn grid_contexts_measure_their_captured_children_and_cache_each_query_once() {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    let a = grid.attach(leaf("a", 1, 1), cell(0, 0, 1, 1)).unwrap();
    let b = grid.attach(leaf("b", 1, 1), cell(1, 0, 1, 1)).unwrap();
    let wide = grid.attach(leaf("wide", 1, 1), cell(0, 1, 2, 1)).unwrap();
    let context = GridMeasureContext::new(
        &grid,
        &[grid_spec(a, HFW), grid_spec(b, HFW), grid_spec(wide, HFW)],
        GridLayoutDirection::LeftToRight,
    )
    .unwrap();
    let names = BTreeMap::from([(a, "a"), (b, "b"), (wide, "wide")]);
    let log = Log::default();
    let (sink, mutating) = (log.clone(), grid.clone());
    let mut provider = |query: &GridMeasureQuery| {
        sink.push(format!(
            "{} {:?} {:?}",
            names[&query.id], query.axis, query.for_size
        ));
        // Providers run outside grid borrows: editing the grid here does not panic and the
        // operation keeps measuring the captured structure.
        mutating.set_column_spacing(4).unwrap();
        Ok(GridChildMeasurement {
            size: match (query.axis, query.for_size) {
                (GridAxis::Columns, _) => sizes(10, 30),
                (GridAxis::Rows, Some(width)) => {
                    sizes(120u32.div_ceil(width), 120u32.div_ceil(width))
                }
                (GridAxis::Rows, None) => sizes(4, 4),
            },
            baselines: None,
        })
    };
    let allocated = context
        .allocate(pixels(0, 0, 60, 100), None, &mut provider)
        .unwrap();
    assert_eq!(
        log.take(),
        [
            "b Columns None",
            "a Columns None",
            "wide Columns None",
            "wide Rows Some(60)",
            "b Rows Some(30)",
            "a Rows Some(30)"
        ],
        "GTK prepends children, so each pass runs newest first; for widths the two-column span \
         waits for the nonspanning pass, for heights every child spans one row"
    );
    let rows: Vec<_> = allocated
        .allocation
        .rows
        .iter()
        .map(|track| track.size)
        .collect();
    assert_eq!(
        rows,
        [4, 2],
        "heights for the 30 px columns and the 60 px span"
    );
    assert_eq!(
        grid.snapshot().column_spacing,
        4,
        "the provider's edit was committed"
    );
    let width = context
        .measure(GridAxis::Columns, None, None, &mut provider)
        .unwrap();
    assert_eq!(
        (width.size.minimum(), width.size.natural()),
        (20, 60),
        "the captured context still has zero column spacing"
    );
    let calls = log.take().len();
    assert_eq!(calls, 3, "one query per child per operation");
    let current = GridMeasureContext::new(
        &grid,
        &[grid_spec(a, HFW), grid_spec(b, HFW), grid_spec(wide, HFW)],
        GridLayoutDirection::LeftToRight,
    )
    .unwrap();
    let width = current
        .measure(GridAxis::Columns, None, None, &mut provider)
        .unwrap();
    assert_eq!(
        (width.size.minimum(), width.size.natural()),
        (24, 64),
        "a fresh capture sees the spacing"
    );
    grid.remove(b).unwrap();
    assert!(matches!(
        GridMeasureContext::new(
            &grid,
            &[grid_spec(a, HFW), grid_spec(b, HFW), grid_spec(wide, HFW)],
            GridLayoutDirection::LeftToRight
        ),
        Err(GridMeasureError::UnknownChild)
    ));
    grid.widget().destroy();
}

fn paned_spec(id: PanedChildId, mode: WidgetRequestMode) -> PanedChildMeasureSpec {
    PanedChildMeasureSpec {
        id,
        mode,
        direction: LTR,
    }
}

fn paned_name(query: &PanedMeasureQuery) -> &'static str {
    match query.target {
        PanedMeasureTarget::Child {
            slot: PanedSlot::First,
            ..
        } => "first",
        PanedMeasureTarget::Child { .. } => "second",
        PanedMeasureTarget::Handle => "handle",
    }
}

#[test]
fn paned_main_requests_add_base_adjusted_children_and_honour_shrink_policies() {
    let paned = Paned::horizontal();
    paned.widget().show().unwrap();
    let (a, b) = (leaf("a", 1, 1), leaf("b", 1, 1));
    a.set_margins(WidgetMargins {
        left: 3,
        right: 2,
        top: 0,
        bottom: 0,
    })
    .unwrap();
    a.set_size_request(40, -1).unwrap();
    let first = paned.add_first(owned(&a)).unwrap();
    let second = paned.add_second(owned(&b)).unwrap();
    let context = PanedMeasureContext::new(
        &paned,
        &[paned_spec(first, CONSTANT), paned_spec(second, CONSTANT)],
        LTR,
    )
    .unwrap();
    assert_eq!(context.request_mode(), CONSTANT);
    let log = Log::default();
    let sink = log.clone();
    let mut provider = |query: &PanedMeasureQuery| {
        sink.push(format!(
            "{} {:?} {:?}",
            paned_name(query),
            query.axis,
            query.for_size
        ));
        Ok(match (query.target, query.axis) {
            (PanedMeasureTarget::Handle, WidgetLayoutAxis::Horizontal) => sizes(6, 6),
            (PanedMeasureTarget::Handle, WidgetLayoutAxis::Vertical) => sizes(1, 1),
            (_, WidgetLayoutAxis::Horizontal) => sizes(20, 30),
            (_, WidgetLayoutAxis::Vertical) => sizes(7, 9),
        })
    };
    assert_eq!(
        context.measure(H, Some(500), &mut provider).unwrap(),
        sizes(6, 81),
        "shrinkable panes add no minimum; a = max(20,40) + 5 = 45, b = 30, handle 6"
    );
    assert_eq!(
        log.take(),
        [
            "first Horizontal None",
            "second Horizontal None",
            "handle Horizontal None"
        ]
    );
    paned
        .set_child_policy(
            second,
            PanedChildPolicy {
                resize: true,
                shrink: false,
            },
        )
        .unwrap();
    assert_eq!(
        context.measure(H, None, &mut provider).unwrap(),
        sizes(26, 81),
        "b's minimum counts now"
    );
    b.hide().unwrap();
    log.take();
    assert_eq!(
        context.measure(H, None, &mut provider).unwrap(),
        sizes(0, 45),
        "one pane: no handle"
    );
    assert_eq!(log.take(), ["first Horizontal None"]);
    b.show().unwrap();
    // A margin adjustment that would shrink the content request keeps the raw request.
    a.set_size_request(-1, -1).unwrap();
    a.set_margins(WidgetMargins {
        left: -15,
        right: 0,
        top: 0,
        bottom: 0,
    })
    .unwrap();
    assert_eq!(
        context.measure(H, None, &mut provider).unwrap(),
        sizes(26, 66)
    );
    // The context reads the current panes: a new unspecified child is refused.
    paned.remove(second).unwrap();
    let c = paned.add_second(owned(&leaf("c", 1, 1))).unwrap();
    assert!(matches!(
        context.measure(H, None, &mut provider),
        Err(PanedMeasureError::MissingChild)
    ));
    let context = PanedMeasureContext::new(
        &paned,
        &[paned_spec(first, CONSTANT), paned_spec(c, CONSTANT)],
        LTR,
    )
    .unwrap();
    assert!(matches!(
        context.measure(V, Some(u32::MAX), &mut provider),
        Err(PanedMeasureError::ArithmeticOverflow)
    ));
    paned.widget().destroy();
    assert!(matches!(
        context.allocate(pixels(0, 0, 100, 50), &mut provider),
        Err(PanedMeasureError::Paned(PanedError::Widget(
            WidgetError::Destroyed
        )))
    ));
}

#[test]
fn paned_cross_requests_split_the_extent_with_the_cross_handle_and_position_history() {
    let paned = Paned::horizontal();
    paned.widget().show().unwrap();
    let first = paned.add_first(owned(&leaf("a", 1, 1))).unwrap();
    let second = paned.add_second(owned(&leaf("b", 1, 1))).unwrap();
    let context = PanedMeasureContext::new(
        &paned,
        &[paned_spec(first, HFW), paned_spec(second, HFW)],
        LTR,
    )
    .unwrap();
    let log = Log::default();
    let sink = log.clone();
    let mut provider = |query: &PanedMeasureQuery| {
        sink.push(format!(
            "{} {:?} {:?}",
            paned_name(query),
            query.axis,
            query.for_size
        ));
        Ok(match (query.target, query.axis, query.for_size) {
            (PanedMeasureTarget::Handle, WidgetLayoutAxis::Horizontal, _) => sizes(6, 6),
            (PanedMeasureTarget::Handle, WidgetLayoutAxis::Vertical, _) => sizes(4, 4),
            (_, WidgetLayoutAxis::Horizontal, _) => sizes(5, 30),
            (_, WidgetLayoutAxis::Vertical, Some(width)) => {
                sizes(600u32.div_ceil(width), 600u32.div_ceil(width))
            }
            (_, WidgetLayoutAxis::Vertical, None) => sizes(1, 1),
        })
    };
    assert_eq!(
        context.measure(V, Some(100), &mut provider).unwrap(),
        sizes(120, 120),
        "first keeps its 5 px minimum; second gets 100 - 5 - 4 = 91"
    );
    assert_eq!(
        log.take(),
        [
            "handle Vertical None",
            "first Horizontal None",
            "second Horizontal None",
            "first Vertical Some(5)",
            "second Vertical Some(91)"
        ],
        "GTK queries the handle in the cross axis for this split"
    );
    paned.set_position(90).unwrap();
    assert_eq!(
        context.measure(V, Some(100), &mut provider).unwrap(),
        sizes(100, 100),
        "second gets 6"
    );
    paned.set_position(-1).unwrap();
    let allocation = context
        .allocate(pixels(0, 0, 100, 50), &mut provider)
        .unwrap();
    assert_eq!(
        [
            show(allocation.first.unwrap().viewport),
            show(allocation.handle.unwrap()),
            show(allocation.second.unwrap().viewport)
        ],
        ["0,0 5x50", "5,0 6x50", "11,0 89x50"]
    );
    assert_eq!(
        paned.position(),
        5,
        "the measured allocation commits its divider"
    );
    let history = paned.snapshot().history;
    assert_eq!(
        (history.explicitly_set, history.last_allocation),
        (false, Some(94))
    );
    assert!(matches!(
        context.measure(V, Some(2), &mut provider),
        Err(PanedMeasureError::InvalidSplitConstraint {
            slot: PanedSlot::Second,
            constraint: -2
        })
    ));
    paned.widget().destroy();
}

fn box_spec(id: WidgetBoxChildId) -> WidgetBoxChildMeasureSpec {
    WidgetBoxChildMeasureSpec {
        id,
        mode: HFW,
        direction: LTR,
        horizontal_expand: false,
        vertical_expand: false,
    }
}

#[test]
fn box_center_children_measure_as_ordinary_slots_but_allocate_in_the_middle() {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    row.widget().show().unwrap();
    let a = row.add(owned(&leaf("a", 1, 1))).unwrap();
    let b = row
        .pack_end(owned(&leaf("b", 1, 1)), false, false, 0)
        .unwrap();
    row.set_center_widget(Some(&owned(&leaf("c", 1, 1))))
        .unwrap();
    let c = row.center_child_id().unwrap();
    let names = BTreeMap::from([(a, "a"), (b, "b"), (c, "c")]);
    let specs: Vec<_> = row
        .snapshot()
        .children
        .iter()
        .map(|child| box_spec(child.id))
        .collect();
    let context = WidgetBoxMeasureContext::new(&row, &specs).unwrap();
    let log = Log::default();
    let sink = log.clone();
    let mut provider = |query: &WidgetBoxMeasureQuery| {
        sink.push(format!(
            "{} {:?} {:?}",
            names[&query.id], query.axis, query.for_size
        ));
        let size = match (query.axis, query.for_size) {
            (WidgetLayoutAxis::Horizontal, _) => sizes(10, 20),
            (WidgetLayoutAxis::Vertical, Some(width)) => {
                sizes(200u32.div_ceil(width), 200u32.div_ceil(width))
            }
            (WidgetLayoutAxis::Vertical, None) => sizes(5, 5),
        };
        Ok(WidgetBoxChildMeasurement {
            size,
            baselines: None,
        })
    };
    let height = context.measure_axis(V, Some(60), 0, &mut provider).unwrap();
    assert_eq!((height.size.minimum, height.size.natural), (10, 10));
    let queries = log.take();
    assert_eq!(
        queries[3..]
            .iter()
            .filter(|query| query.ends_with("Some(20)"))
            .count(),
        3,
        "each of the three children, center included, is measured at its 20 px planned slot: {queries:?}"
    );
    let width = context.measure_axis(H, None, 0, &mut provider).unwrap();
    assert_eq!((width.size.minimum, width.size.natural), (30, 60));
    log.take();
    let allocation = context
        .allocate(pixels(0, 0, 90, 40), 0, None, &mut provider)
        .unwrap();
    let placed: BTreeMap<&str, String> = allocation
        .children
        .iter()
        .map(|child| (names[&child.id], show(child.content)))
        .collect();
    assert_eq!(
        placed,
        BTreeMap::from([
            ("a", "0,0 20x40".to_owned()),
            ("b", "70,0 20x40".to_owned()),
            ("c", "35,0 20x40".to_owned())
        ]),
        "sides at their edges, the center centered in the whole box"
    );
    let queries = log.take();
    let vertical: Vec<_> = queries
        .iter()
        .filter(|query| query.contains("Vertical Some"))
        .cloned()
        .collect();
    assert_eq!(
        vertical.last().map(String::as_str),
        Some("c Vertical Some(20)"),
        "the center is queried last at its final extent: {queries:?}"
    );
    assert!(matches!(
        context.allocate(pixels(0, 0, 90, 40), 0, Some(-1), &mut provider),
        Err(WidgetBoxMeasureError::Box(WidgetBoxError::InvalidBaseline))
    ));
    assert!(matches!(
        context.measure_axis(V, Some(4), 3, &mut provider),
        Err(WidgetBoxMeasureError::BelowOuterPadding)
    ));
    row.set_homogeneous(true).unwrap();
    assert!(matches!(
        context.measure_axis(H, None, 0, &mut provider),
        Err(WidgetBoxMeasureError::Box(WidgetBoxError::ObsoleteSnapshot))
    ));
    let context = WidgetBoxMeasureContext::new(&row, &specs).unwrap();
    row.widget().destroy();
    assert!(matches!(
        context.allocate(pixels(0, 0, 90, 40), 0, None, &mut provider),
        Err(WidgetBoxMeasureError::Box(WidgetBoxError::ObsoleteSnapshot))
    ));
}

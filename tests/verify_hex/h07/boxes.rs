//! Module: hex_toolkit.tests.verify_hex.h07.boxes
//! Purpose: Verify WidgetBox ownership, packing, layout captures, contextual measurement with
//! caller providers, the center widget and committed change callbacks.
//! Created: 2026-11-18
//! Architecture: Boxes hold support Leaf children and are allocated directly, so rectangles are
//! the box's own GTK arithmetic. Captures and WidgetBoxMeasureContext take explicit requests or
//! a recording provider; changed observers log kinds and historical child counts.

use crate::hex_h07_support::{
    Log, all_children_names, assert_admission_refusals, leaf, owned, pixels, placed, rect, show,
    width_of,
};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_box::{
    WidgetBox, WidgetBoxChangeKind, WidgetBoxChildRequest, WidgetBoxError, WidgetBoxPack,
    WidgetBoxPacking,
};
use hex_toolkit::widget_box_measure::{
    WidgetBoxChildMeasureSpec, WidgetBoxChildMeasurement, WidgetBoxMeasureContext,
    WidgetBoxMeasureError,
};
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use hex_toolkit::widget_object::OwnedWidget;

fn shown_box(orientation: BoxOrientation, spacing: i16) -> WidgetBox {
    let widget_box = WidgetBox::new(orientation, spacing);
    widget_box.widget().show().unwrap();
    widget_box
}

fn request(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

#[test]
fn box_children_are_exclusive_and_detach_without_destruction() {
    let row = shown_box(BoxOrientation::Horizontal, 0);
    assert_admission_refusals(&OwnedWidget::new(row.clone()), |child| {
        row.add(child.clone())
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    });
    assert!(row.snapshot().children.is_empty(), "refusals admit nothing");
    let (a, b) = (leaf("a", 10, 10), leaf("b", 10, 10));
    let id_a = row.add(owned(&a)).unwrap();
    let id_b = row.add(owned(&b)).unwrap();
    assert_ne!(id_a, id_b);
    assert!(a.container_parent().is_some());
    row.remove(id_a).unwrap();
    assert!(a.container_parent().is_none() && !a.is_destroyed());
    assert_eq!(row.remove(id_a), Err(WidgetBoxError::MissingChild));
    let other = shown_box(BoxOrientation::Horizontal, 0);
    assert_eq!(other.remove(id_b), Err(WidgetBoxError::ForeignChild));
    let again = row.add(owned(&a)).unwrap();
    assert_ne!(again, id_a, "a fresh admission gets a fresh identity");
    b.destroy();
    let names: Vec<_> = row
        .snapshot()
        .children
        .iter()
        .map(|child| child.widget.get_name().to_string())
        .collect();
    assert_eq!(names, ["a"], "a destroyed child leaves its box");
    row.widget().destroy();
    assert!(a.is_destroyed(), "destroying the box destroys its children");
    assert_eq!(
        row.add(owned(&leaf("late", 1, 1))),
        Err(WidgetBoxError::Widget(WidgetError::Destroyed))
    );
    other.widget().destroy();
}

#[test]
fn box_packing_edges_padding_and_rtl_mirroring_place_exact_rectangles() {
    let row = shown_box(BoxOrientation::Horizontal, 4);
    let (a, b, c) = (leaf("a", 10, 10), leaf("b", 20, 10), leaf("c", 10, 10));
    let id_a = row.pack_start(owned(&a), true, false, 5).unwrap();
    let id_b = row.pack_end(owned(&b), false, true, 0).unwrap();
    row.pack_start(owned(&c), false, true, 0).unwrap();
    assert_eq!(
        width_of(&row.widget()),
        (58, 58),
        "padded requests plus two spacings"
    );
    row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
    assert_eq!(
        [&a, &c, &b].map(placed),
        ["26,0 10x10", "66,0 10x10", "80,0 20x10"],
        "the expanding non-fill child centers in its padded slot; end children stack right"
    );
    row.widget()
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
    assert_eq!(
        [&a, &c, &b].map(placed),
        ["64,0 10x10", "24,0 10x10", "0,0 20x10"],
        "horizontal RTL mirrors every rectangle"
    );
    let packing = row.query_child_packing(id_a).unwrap();
    assert_eq!(
        packing,
        WidgetBoxPacking {
            expand: true,
            fill: false,
            padding: 5,
            pack: WidgetBoxPack::Start
        }
    );
    let log = Log::default();
    let sink = log.clone();
    a.connect_child_notify(move |event| sink.push(event.property.to_string()))
        .unwrap();
    row.set_child_packing(
        id_a,
        WidgetBoxPacking {
            fill: true,
            padding: 0,
            ..packing
        },
    )
    .unwrap();
    assert_eq!(
        log.take(),
        ["padding", "fill"],
        "changed fields only, source order"
    );
    row.reorder_child(id_a, -1).unwrap();
    let order: Vec<_> = row
        .snapshot()
        .children
        .iter()
        .map(|child| child.id)
        .collect();
    assert_eq!(order[2], id_a, "negative positions move to the end");
    assert_eq!(log.take(), ["position"]);
    row.reorder_child(id_a, 2).unwrap();
    assert_eq!(log.len(), 0, "the current index is a no-op");
    assert_eq!(
        row.reorder_child(id_b, 0)
            .map(|_| row.snapshot().children[0].id),
        Ok(id_b)
    );
    row.widget().destroy();
}

#[test]
fn box_layout_captures_measure_explicit_requests_and_go_obsolete() {
    let column = shown_box(BoxOrientation::Vertical, 2);
    let x = column.add(owned(&leaf("x", 1, 1))).unwrap();
    let y = column.add(owned(&leaf("y", 1, 1))).unwrap();
    let capture = column.capture_layout().unwrap();
    let requests = [
        WidgetBoxChildRequest {
            id: x,
            horizontal: request(10, 30),
            vertical: request(5, 8),
            computed_expand: false,
            baselines: None,
        },
        WidgetBoxChildRequest {
            id: y,
            horizontal: request(20, 20),
            vertical: request(6, 6),
            computed_expand: false,
            baselines: None,
        },
    ];
    let measured = capture.measure(&requests, 3).unwrap();
    assert_eq!(
        (
            measured.horizontal.minimum(),
            measured.horizontal.natural(),
            measured.vertical_minimum,
            measured.vertical_natural
        ),
        (26, 36, 19, 22),
        "cross maxima and main sums with spacing and the symmetric inset"
    );
    assert_eq!(
        capture.measure(&[requests[0], requests[0]], 0),
        Err(WidgetBoxError::DuplicateRequest)
    );
    assert_eq!(
        capture.measure(&requests[..1], 0),
        Err(WidgetBoxError::MissingRequest)
    );
    let allocation = capture
        .allocate(&requests, pixels(0, 0, 40, 30), 3, None)
        .unwrap();
    let slots: Vec<_> = allocation
        .children
        .iter()
        .map(|child| show(child.slot))
        .collect();
    assert_eq!(slots, ["3,3 34x8", "3,13 34x6"]);
    assert_eq!(
        allocation.unused_main, 8,
        "start-packed space trails the children"
    );
    assert_eq!(column.snapshot().allocation, Some(allocation.clone()));
    assert!(
        capture
            .allocate(&requests, pixels(0, 0, 40, 10), 3, None)
            .is_err(),
        "undersized geometry is refused"
    );
    assert_eq!(
        column.snapshot().allocation,
        Some(allocation),
        "a refused allocation commits nothing"
    );
    column.set_spacing(5).unwrap();
    assert_eq!(
        capture.check_current(),
        Err(WidgetBoxError::ObsoleteSnapshot)
    );
    assert_eq!(
        capture.measure(&requests, 3),
        Err(WidgetBoxError::ObsoleteSnapshot)
    );
    assert!(
        column.snapshot().allocation.is_none(),
        "layout edits clear the allocation"
    );
    column.widget().destroy();
    assert!(column.capture_layout().is_err());
}

fn spec(
    id: hex_toolkit::widget_box::WidgetBoxChildId,
    mode: WidgetRequestMode,
) -> WidgetBoxChildMeasureSpec {
    WidgetBoxChildMeasureSpec {
        id,
        mode,
        direction: WidgetLayoutDirection::LeftToRight,
        horizontal_expand: false,
        vertical_expand: false,
    }
}

#[test]
fn contextual_box_measurement_plans_main_slots_before_constrained_cross_queries() {
    let row = shown_box(BoxOrientation::Horizontal, 0);
    let a = row.add(owned(&leaf("a", 1, 1))).unwrap();
    let b = row.add(owned(&leaf("b", 1, 1))).unwrap();
    let hfw = WidgetRequestMode::HeightForWidth;
    let wfh = WidgetRequestMode::WidthForHeight;
    assert!(matches!(
        WidgetBoxMeasureContext::new(&row, &[spec(a, hfw), spec(a, hfw)]),
        Err(WidgetBoxMeasureError::DuplicateChild)
    ));
    assert!(matches!(
        WidgetBoxMeasureContext::new(&row, &[spec(a, hfw)]),
        Err(WidgetBoxMeasureError::MissingChild)
    ));
    let other = shown_box(BoxOrientation::Horizontal, 0);
    let foreign = other.add(owned(&leaf("f", 1, 1))).unwrap();
    assert!(matches!(
        WidgetBoxMeasureContext::new(&row, &[spec(a, hfw), spec(b, hfw), spec(foreign, hfw)]),
        Err(WidgetBoxMeasureError::UnknownChild)
    ));
    let tie = WidgetBoxMeasureContext::new(&row, &[spec(a, hfw), spec(b, wfh)]).unwrap();
    assert_eq!(tie.request_mode(), hfw, "height-for-width wins a tie");
    let context = WidgetBoxMeasureContext::new(&row, &[spec(a, hfw), spec(b, hfw)]).unwrap();
    let log = Log::default();
    let watched = row.clone();
    let sink = log.clone();
    let mut provider = |query: &hex_toolkit::widget_box_measure::WidgetBoxMeasureQuery| {
        // Providers run outside box borrows, so they may read the box.
        let index = watched
            .snapshot()
            .children
            .iter()
            .position(|child| child.id == query.id)
            .unwrap();
        sink.push(format!("{index} {:?} {:?}", query.axis, query.for_size));
        let size = match (query.axis, query.for_size) {
            (WidgetLayoutAxis::Horizontal, _) => request(10, 20),
            (WidgetLayoutAxis::Vertical, Some(width)) => {
                let height = 200u32.div_ceil(width);
                request(height, height)
            }
            (WidgetLayoutAxis::Vertical, None) => request(10, 20),
        };
        Ok(WidgetBoxChildMeasurement {
            size,
            baselines: None,
        })
    };
    let height = context
        .measure_axis(WidgetLayoutAxis::Vertical, Some(60), 0, &mut provider)
        .unwrap();
    assert_eq!((height.size.minimum, height.size.natural), (10, 10));
    assert_eq!(
        log.take(),
        [
            "0 Horizontal None",
            "1 Horizontal None",
            "0 Vertical Some(20)",
            "1 Vertical Some(20)"
        ],
        "main requests first, then the cross axis at each planned natural slot"
    );
    let width = context
        .measure_axis(WidgetLayoutAxis::Horizontal, None, 2, &mut provider)
        .unwrap();
    assert_eq!((width.size.minimum, width.size.natural), (24, 44));
    log.take();
    let allocation = context
        .allocate(pixels(0, 0, 60, 40), 0, None, &mut provider)
        .unwrap();
    let slots: Vec<_> = allocation
        .children
        .iter()
        .map(|child| show(child.content))
        .collect();
    assert_eq!(slots, ["0,0 20x40", "20,0 20x40"]);
    assert_eq!(allocation.unused_main, 20);
    let mutating = row.clone();
    let result = context.measure_axis(WidgetLayoutAxis::Horizontal, None, 0, &mut |_| {
        mutating.set_spacing(9).unwrap();
        Ok(WidgetBoxChildMeasurement {
            size: request(1, 1),
            baselines: None,
        })
    });
    assert!(
        matches!(
            result,
            Err(WidgetBoxMeasureError::Box(WidgetBoxError::ObsoleteSnapshot))
        ),
        "a box change during a provider call makes the result obsolete: {result:?}"
    );
    row.widget().destroy();
    other.widget().destroy();
}

#[test]
fn center_widgets_stay_centered_and_count_as_one_homogeneous_slot() {
    let row = shown_box(BoxOrientation::Horizontal, 0);
    let (a1, a2, b1, b2) = (
        leaf("a1", 5, 10),
        leaf("a2", 5, 10),
        leaf("b1", 10, 10),
        leaf("b2", 10, 10),
    );
    row.pack_start(owned(&a1), false, true, 0).unwrap();
    row.pack_start(owned(&a2), false, true, 0).unwrap();
    row.pack_end(owned(&b1), false, true, 0).unwrap();
    row.pack_end(owned(&b2), false, true, 0).unwrap();
    assert_eq!(
        width_of(&row.widget()),
        (30, 30),
        "plain sum without a center"
    );
    let center = leaf("center", 30, 10);
    let center_id = row
        .set_center_widget(Some(&owned(&center)))
        .unwrap()
        .unwrap();
    assert_eq!(row.center_child_id(), Some(center_id));
    assert_eq!(
        width_of(&row.widget()),
        (60, 60),
        "a non-homogeneous center is summed like an ordinary child"
    );
    assert_eq!(
        all_children_names(&OwnedWidget::new(row.clone())),
        ["a1", "a2", "center", "b2", "b1"],
        "Start, then the center, then End reversed"
    );
    row.widget().size_allocate(rect(0, 0, 100, 10)).unwrap();
    assert_eq!(
        [&a1, &a2, &center, &b2, &b1].map(placed),
        [
            "0,0 5x10",
            "5,0 5x10",
            "35,0 30x10",
            "80,0 10x10",
            "90,0 10x10"
        ]
    );
    row.widget().size_allocate(rect(0, 0, 70, 10)).unwrap();
    assert_eq!(placed(&center), "20,0 30x10");
    row.set_homogeneous(true).unwrap();
    assert_eq!(
        width_of(&row.widget()),
        (70, 70),
        "homogeneous: four side slots of the largest side plus the positive-minimum center"
    );
    let replacement = leaf("replacement", 0, 10);
    let replacement_id = row
        .set_center_widget(Some(&owned(&replacement)))
        .unwrap()
        .unwrap();
    assert!(center.container_parent().is_none() && !center.is_destroyed());
    assert_ne!(replacement_id, center_id);
    assert_eq!(
        width_of(&row.widget()),
        (50, 50),
        "a zero-minimum center counts as one more homogeneous slot"
    );
    assert_eq!(row.set_center_widget(None).unwrap(), None);
    assert_eq!(row.center_child_id(), None);
    assert!(replacement.container_parent().is_none());
    row.widget().destroy();
}

#[test]
fn box_changes_deliver_committed_history_and_allow_reentrant_edits() {
    let row = shown_box(BoxOrientation::Horizontal, 0);
    let log = Log::default();
    let (sink, weak) = (log.clone(), row.downgrade());
    row.connect_changed(move |change| {
        let kind = match change.kind {
            WidgetBoxChangeKind::Added(_) => "added",
            WidgetBoxChangeKind::Removed(_) => "removed",
            WidgetBoxChangeKind::Policy | WidgetBoxChangeKind::PropertyNotified(_) => "policy",
            WidgetBoxChangeKind::Packing(_) => "packing",
            WidgetBoxChangeKind::Allocated => "allocated",
            _ => "other",
        };
        sink.push(format!(
            "{kind} {}->{} r{}",
            change.before.children.len(),
            change.after.children.len(),
            change.after.revision
        ));
        if let (WidgetBoxChangeKind::Added(id), Some(row)) = (change.kind, weak.upgrade()) {
            if change.after.children.len() == 2 {
                row.remove(id).unwrap();
            }
        }
    });
    let start = row.current_revision();
    row.add(owned(&leaf("one", 1, 1))).unwrap();
    let second = leaf("two", 1, 1);
    let second_id = row.add(owned(&second)).unwrap();
    let entries: Vec<_> = log
        .take()
        .into_iter()
        .filter(|entry| entry.starts_with("added") || entry.starts_with("removed"))
        .collect();
    assert_eq!(entries[0], format!("added 0->1 r{}", start + 1));
    assert!(entries[1].starts_with("added 1->2 r"), "{entries:?}");
    assert!(
        entries[2].starts_with("removed 2->1"),
        "the nested removal follows the committed add: {entries:?}"
    );
    assert_eq!(entries.len(), 3);
    assert_eq!(row.snapshot().children.len(), 1);
    assert_eq!(row.remove(second_id), Err(WidgetBoxError::MissingChild));
    assert!(second.container_parent().is_none());
    row.set_spacing(3).unwrap();
    row.set_spacing(3).unwrap();
    row.set_homogeneous(false).unwrap();
    let policies = log.take();
    assert_eq!(
        policies
            .iter()
            .filter(|entry| entry.starts_with("policy"))
            .count(),
        1,
        "unchanged policies emit nothing: {policies:?}"
    );
    let weak = row.downgrade();
    row.widget().destroy();
    drop(row);
    assert!(weak.upgrade().is_none(), "observers hold the box weakly");
}

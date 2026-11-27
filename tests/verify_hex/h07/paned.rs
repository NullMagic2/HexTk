//! Module: hex_toolkit.tests.verify_hex.h07.paned
//! Purpose: Verify Paned slot ownership, divider position history, caller-measured allocation
//! with collapsed and RTL geometry, and the contextual PanedMeasureContext.
//! Created: 2026-11-18
//! Architecture: Paned children are support Leaf widgets; allocation receives explicit caller
//! measurements and a handle size so every viewport, content rectangle and divider value follows
//! gtkpaned.c arithmetic. A recording provider exercises the contextual measurement order.

use crate::hex_h07_support::{Log, assert_admission_refusals, leaf, owned, pixels, show};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::paned::{
    Paned, PanedChangeKind, PanedChildId, PanedError, PanedMeasuredChild, PanedSlot,
};
use hex_toolkit::paned_layout::{PanedAllocation, PanedChildPolicy};
use hex_toolkit::paned_measure::{
    PanedChildMeasureSpec, PanedMeasureContext, PanedMeasureError, PanedMeasureQuery,
    PanedMeasureTarget,
};
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use hex_toolkit::widget_object::OwnedWidget;

const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;
const RTL: WidgetLayoutDirection = WidgetLayoutDirection::RightToLeft;
const HANDLE: u32 = 5;

fn measured(id: PanedChildId, width: (u32, u32), height: (u32, u32)) -> PanedMeasuredChild {
    PanedMeasuredChild {
        id,
        width: RequestedSize::new(width.0, width.1).unwrap(),
        height: RequestedSize::new(height.0, height.1).unwrap(),
    }
}

fn geometry(allocation: &PanedAllocation) -> [String; 3] {
    [
        show(allocation.first.unwrap().viewport),
        show(allocation.handle.unwrap()),
        show(allocation.second.unwrap().viewport),
    ]
}

#[test]
fn paned_slots_are_exclusive_keep_default_policies_and_detach_on_destruction() {
    let paned = Paned::horizontal();
    assert_admission_refusals(&OwnedWidget::new(paned.clone()), |child| {
        paned
            .add_first(child.clone())
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    });
    let (a, b, c) = (leaf("a", 1, 1), leaf("b", 1, 1), leaf("c", 1, 1));
    let first = paned.add_first(owned(&a)).unwrap();
    assert!(matches!(
        paned.add_first(owned(&c)),
        Err(PanedError::OccupiedSlot)
    ));
    assert!(
        c.container_parent().is_none(),
        "the refused child stays free"
    );
    let second = paned.add_second(owned(&b)).unwrap();
    assert_ne!(first, second);
    let snapshot = paned.snapshot();
    assert_eq!(
        snapshot.children[0].as_ref().unwrap().policy,
        PanedChildPolicy::FIRST_DEFAULT
    );
    assert_eq!(
        paned.child(PanedSlot::Second).unwrap().policy,
        PanedChildPolicy {
            resize: true,
            shrink: true
        }
    );
    paned.remove(first).unwrap();
    assert!(a.container_parent().is_none() && !a.is_destroyed());
    assert!(matches!(paned.remove(first), Err(PanedError::MissingChild)));
    let other = Paned::vertical();
    assert!(matches!(
        other.remove(second),
        Err(PanedError::ForeignChild)
    ));
    let again = paned.pack_first(owned(&a), false, false).unwrap();
    assert_ne!(again, first, "identities are never reused");
    b.destroy();
    assert!(
        paned.child(PanedSlot::Second).is_none(),
        "a destroyed child frees its slot"
    );
    paned.widget().destroy();
    assert!(a.is_destroyed(), "pane destruction destroys its children");
    assert!(paned.add_second(owned(&c)).is_err());
    assert!(paned.snapshot().children.iter().all(Option::is_none));
}

#[test]
fn caller_measured_panes_place_the_divider_from_requests_and_history() {
    let paned = Paned::horizontal();
    paned.widget().show().unwrap();
    let first = paned.add_first(owned(&leaf("a", 1, 1))).unwrap();
    let second = paned.add_second(owned(&leaf("b", 1, 1))).unwrap();
    let requests = [
        measured(first, (30, 50), (10, 20)),
        measured(second, (40, 60), (15, 15)),
    ];
    let measurement = paned.measure(&requests, HANDLE).unwrap();
    assert_eq!(
        (
            measurement.width.minimum(),
            measurement.width.natural(),
            measurement.height.minimum(),
            measurement.height.natural()
        ),
        (5, 115, 15, 20),
        "shrinkable minima count zero; naturals and the handle sum; cross takes maxima"
    );
    assert!(matches!(
        paned.measure(&requests[..1], HANDLE),
        Err(PanedError::MissingMeasurement)
    ));
    let log = Log::default();
    let sink = log.clone();
    paned.connect_changed(move |change| {
        if change.kind == PanedChangeKind::Allocated {
            sink.push(format!(
                "allocated {} range {}..{}",
                change.after.history.position,
                change.after.minimum_position,
                change.after.maximum_position
            ));
        }
    });
    let bounds = pixels(0, 0, 200, 30);
    let allocation = paned.allocate(&requests, HANDLE, bounds, LTR).unwrap();
    assert_eq!(
        geometry(&allocation),
        ["0,0 30x30", "30,0 5x30", "35,0 165x30"],
        "a non-resizing first pane keeps its minimum request"
    );
    assert_eq!(log.take(), ["allocated 30 range 0..195"]);
    let mirrored = paned.allocate(&requests, HANDLE, bounds, RTL).unwrap();
    assert_eq!(
        geometry(&mirrored),
        ["170,0 30x30", "165,0 5x30", "0,0 165x30"]
    );
    assert_eq!(log.len(), 0, "an unchanged history commits nothing");
    let notes = Log::default();
    let sink = notes.clone();
    paned.widget().connect_notify(None, move |event| {
        if event.name.starts_with("position") {
            sink.push(event.name)
        }
    });
    paned.set_position(500).unwrap();
    assert_eq!(
        paned.position(),
        500,
        "explicit positions stay unclamped until allocation"
    );
    assert_eq!(
        notes.take(),
        ["position", "position-set"],
        "frozen notifications thaw in GLib's reversed queue order"
    );
    let collapsed = paned.allocate(&requests, HANDLE, bounds, LTR).unwrap();
    assert_eq!(
        geometry(&collapsed),
        ["0,0 195x30", "195,0 5x30", "200,0 1x30"],
        "the clamped divider leaves a one-pixel collapsed viewport"
    );
    let second_pane = collapsed.second.unwrap();
    assert!(!second_pane.child_visible);
    assert_eq!(
        show(second_pane.content),
        "200,0 40x30",
        "content keeps its minimum and overflows the viewport"
    );
    assert_eq!(paned.position(), 195);
    assert_eq!(
        notes.take(),
        ["position"],
        "allocation clamping notifies position"
    );
    paned.set_position(-1).unwrap();
    assert_eq!(notes.take(), ["position-set"]);
    assert!(!paned.snapshot().history.explicitly_set);
    paned
        .set_child_policy(
            first,
            PanedChildPolicy {
                resize: true,
                shrink: true,
            },
        )
        .unwrap();
    let shared = paned.allocate(&requests, HANDLE, bounds, LTR).unwrap();
    assert_eq!(
        shared.position.unwrap().position,
        84,
        "two resizing panes split 195 by the 30:40 request ratio, rounded"
    );
    paned.set_position(100).unwrap();
    paned.allocate(&requests, HANDLE, bounds, LTR).unwrap();
    let grown = paned
        .allocate(&requests, HANDLE, pixels(0, 0, 300, 30), LTR)
        .unwrap();
    assert_eq!(
        grown.position.unwrap().position,
        151,
        "an explicit position scales with the previous allocation"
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
    paned.set_position(290).unwrap();
    let limited = paned
        .allocate(&requests, HANDLE, pixels(0, 0, 300, 30), LTR)
        .unwrap();
    assert_eq!(
        limited.position.unwrap().maximum,
        255,
        "a nonshrinkable second pane caps the divider at the allocation minus its minimum"
    );
    paned.widget().destroy();
}

#[test]
fn contextual_pane_measurement_queries_children_and_the_styled_handle() {
    let paned = Paned::vertical();
    paned.widget().show().unwrap();
    let first = paned.add_first(owned(&leaf("a", 1, 1))).unwrap();
    let second = paned.add_second(owned(&leaf("b", 1, 1))).unwrap();
    let spec = |id, mode| PanedChildMeasureSpec {
        id,
        mode,
        direction: LTR,
    };
    let hfw = WidgetRequestMode::HeightForWidth;
    assert!(matches!(
        PanedMeasureContext::new(&paned, &[spec(first, hfw), spec(first, hfw)], LTR),
        Err(PanedMeasureError::DuplicateChild)
    ));
    assert!(matches!(
        PanedMeasureContext::new(&paned, &[spec(first, hfw)], LTR),
        Err(PanedMeasureError::MissingChild)
    ));
    let context = PanedMeasureContext::new(
        &paned,
        &[
            spec(first, hfw),
            spec(second, WidgetRequestMode::WidthForHeight),
        ],
        LTR,
    )
    .unwrap();
    assert_eq!(
        context.request_mode(),
        hfw,
        "a tie favours height-for-width"
    );
    let log = Log::default();
    let sink = log.clone();
    let mut provider = |query: &PanedMeasureQuery| {
        let name = match query.target {
            PanedMeasureTarget::Child {
                slot: PanedSlot::First,
                ..
            } => "first",
            PanedMeasureTarget::Child { .. } => "second",
            PanedMeasureTarget::Handle => "handle",
        };
        sink.push(format!("{name} {:?} {:?}", query.axis, query.for_size));
        Ok(match (query.target, query.axis) {
            (PanedMeasureTarget::Handle, _) => RequestedSize::new(4, 4).unwrap(),
            (_, WidgetLayoutAxis::Vertical) => RequestedSize::new(20, 30).unwrap(),
            (_, WidgetLayoutAxis::Horizontal) => RequestedSize::new(50, 70).unwrap(),
        })
    };
    let height = context
        .measure(WidgetLayoutAxis::Vertical, None, &mut provider)
        .unwrap();
    assert_eq!(
        (height.minimum(), height.natural()),
        (4, 64),
        "shrinkable panes add no minimum; naturals plus the handle"
    );
    let queries = log.take();
    assert!(
        queries.contains(&"handle Vertical None".to_owned()),
        "{queries:?}"
    );
    let width = context
        .measure(WidgetLayoutAxis::Horizontal, None, &mut provider)
        .unwrap();
    assert_eq!((width.minimum(), width.natural()), (50, 70));
    let allocation = context
        .allocate(pixels(0, 0, 80, 100), &mut provider)
        .unwrap();
    assert_eq!(
        [
            show(allocation.first.unwrap().viewport),
            show(allocation.handle.unwrap()),
            show(allocation.second.unwrap().viewport)
        ],
        ["0,0 80x20", "0,20 80x4", "0,24 80x76"]
    );
    assert_eq!(
        paned.position(),
        20,
        "the measured allocation commits its divider"
    );
    paned.widget().destroy();
}

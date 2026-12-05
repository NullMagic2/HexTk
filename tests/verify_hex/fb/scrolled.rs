//! Module: hex_toolkit.tests.verify_hex.fb.scrolled
//! Purpose: Verify ScrolledWindow connection-fault latching and staged reattachment, and scroll
//! contexts that refuse after their owner or bin body changes.
//! Created: 2026-12-02
//! Architecture: A ScrolledWindow wraps content in its automatic Viewport; the Viewport's axis
//! sources are replaced directly (independently of the owner) and the owner reconnects them.

use crate::hex_h07_support::{leaf, owned, rect};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::scrolled_window::{
    ScrolledWindow, ScrolledWindowError, ScrolledWindowScrollContext,
};
use hex_toolkit::viewport::{Viewport, ViewportScrollUnit};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::{OwnedWidget, WidgetAncestryError};

const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;

fn scrolled_with_viewport() -> (ScrolledWindow, Viewport) {
    let scrolled = ScrolledWindow::new().unwrap();
    scrolled.widget().show().unwrap();
    scrolled.add(owned(&leaf("content", 300, 300))).unwrap();
    let viewport = scrolled
        .child()
        .unwrap()
        .downcast_ref::<Viewport>()
        .cloned()
        .expect("an automatic viewport");
    (scrolled, viewport)
}

#[test]
fn independent_source_replacement_latches_a_fault_until_a_complete_reattachment() {
    let (scrolled, viewport) = scrolled_with_viewport();
    assert_eq!(
        scrolled.connection_faults(),
        [false, false],
        "owner composition is clean"
    );
    let foreign = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
    viewport.set_hadjustment(Some(foreign)).unwrap();
    assert_eq!(scrolled.connection_faults(), [true, false]);
    viewport
        .set_hadjustment(Some(scrolled.hadjustment()))
        .unwrap();
    assert_eq!(
        scrolled.connection_faults(),
        [true, false],
        "restoring the source independently does not clear the latch"
    );
    let report = scrolled.reattach_connections().unwrap();
    assert_eq!(report.horizontal, Some(Ok(())));
    assert_eq!(report.vertical, None, "an unfaulted axis is not touched");
    assert!(report.restored);
    assert_eq!(scrolled.connection_faults(), [false, false]);
    assert!(viewport.hadjustment().same_owner(&scrolled.hadjustment()));

    let foreign = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
    viewport.set_vadjustment(Some(foreign.clone())).unwrap();
    viewport
        .set_hadjustment(Some(Adjustment::new(0.0, 0.0, 5.0, 1.0, 1.0, 1.0).unwrap()))
        .unwrap();
    assert_eq!(scrolled.connection_faults(), [true, true]);
    let report = scrolled.reattach_connections().unwrap();
    assert_eq!(
        (report.horizontal.clone(), report.vertical.clone()),
        (Some(Ok(())), Some(Ok(())))
    );
    assert!(report.restored, "both axes reconnected in order");
    assert!(viewport.vadjustment().same_owner(&scrolled.vadjustment()));
    assert!(!foreign.same_owner(&viewport.vadjustment()));
}

#[test]
fn reattachment_is_guarded_and_owner_assignments_never_fault() {
    let (scrolled, viewport) = scrolled_with_viewport();
    let replacement = Adjustment::new(0.0, 0.0, 50.0, 1.0, 1.0, 1.0).unwrap();
    scrolled.set_hadjustment(Some(replacement.clone())).unwrap();
    assert_eq!(
        scrolled.connection_faults(),
        [false, false],
        "the owner's own source change keeps its composition"
    );
    assert!(viewport.hadjustment().same_owner(&replacement));
    viewport
        .set_hadjustment(Some(Adjustment::new(0.0, 0.0, 1.0, 1.0, 1.0, 1.0).unwrap()))
        .unwrap();
    let child = scrolled.child().unwrap();
    scrolled.remove(&child).unwrap();
    assert_eq!(
        scrolled.connection_faults(),
        [false, false],
        "removing the faulted body clears its fault"
    );
    assert!(matches!(
        scrolled.reattach_connections(),
        Err(ScrolledWindowError::NotChild)
    ));
    let report = {
        scrolled.add(owned(&leaf("again", 10, 10))).unwrap();
        scrolled.reattach_connections().unwrap()
    };
    assert_eq!(
        (report.horizontal, report.vertical, report.restored),
        (None, None, true)
    );
    scrolled.widget().destroy();
    assert!(scrolled.reattach_connections().is_err());
}

#[test]
fn scroll_contexts_refuse_after_owner_or_body_epochs_change() {
    let (scrolled, _viewport) = scrolled_with_viewport();
    scrolled
        .widget()
        .size_allocate(rect(0, 0, 100, 100))
        .unwrap();
    let context = ScrolledWindowScrollContext::new(&scrolled).unwrap();
    context
        .scroll_delta(H, 5.0, ViewportScrollUnit::Logical)
        .unwrap();
    assert_eq!(scrolled.hadjustment().get_value(), 5.0);
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    column.widget().show().unwrap();
    let id = column
        .pack_start(OwnedWidget::new(scrolled.clone()), false, false, 0)
        .unwrap();
    assert!(matches!(
        context.scroll_to(H, 1.0),
        Err(ScrolledWindowError::StaleContext(
            WidgetAncestryError::Reparented
        ))
    ));
    column.remove(id).unwrap();
    scrolled
        .widget()
        .size_allocate(rect(0, 0, 100, 100))
        .unwrap();
    assert!(
        matches!(
            context.scroll_to(H, 1.0),
            Err(ScrolledWindowError::StaleContext(_))
        ),
        "moving back does not revive the epoch"
    );
    assert_eq!(
        scrolled.hadjustment().get_value(),
        5.0,
        "refused scrolls change nothing"
    );
    let context = ScrolledWindowScrollContext::new(&scrolled).unwrap();
    let body = scrolled.child().unwrap();
    scrolled.remove(&body).unwrap();
    scrolled.add(owned(&leaf("replacement", 300, 300))).unwrap();
    scrolled
        .widget()
        .size_allocate(rect(0, 0, 100, 100))
        .unwrap();
    assert!(matches!(
        context.scroll_to(H, 1.0),
        Err(ScrolledWindowError::StaleContext(
            WidgetAncestryError::Foreign
        ))
    ));
    let context = ScrolledWindowScrollContext::new(&scrolled).unwrap();
    context.scroll_to(H, 2.0).unwrap();
    scrolled.widget().destroy();
    assert!(context.scroll_to(H, 3.0).is_err());
}

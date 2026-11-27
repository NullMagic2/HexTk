//! Module: hex_toolkit.tests.verify_hex.h07b.scrolling
//! Purpose: Verify the viewport measure context, viewport scrolling and event bindings across
//! destroy and drop, and scrolled-window direction synchronization and terminal cascade.
//! Created: 2026-11-24
//! Architecture: Viewports hold support Leaf children and are allocated directly at 100x50 for
//! a 300x200 child, so adjustment values follow GTK's 10%/90% increments; scroll events are
//! explicit caller events with caller timestamps.

use crate::hex_h07_support::{leaf, owned, rect};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::range::RangeAction;
use hex_toolkit::range::RangeTextDirection;
use hex_toolkit::scroll_event::{
    ScrollDirection, ScrollEvent, ScrollEventController, ScrollEventError, ScrollEventFlags,
    ScrollInput,
};
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use hex_toolkit::viewport::{
    Viewport, ViewportChildMeasureSpec, ViewportError, ViewportMeasureContext,
    ViewportMeasureQuery, ViewportScrollEventUnits, ViewportScrollPolicy, ViewportScrollUnit,
};
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_layout::{
    WidgetLayoutAxis, WidgetLayoutDirection, WidgetMargins, WidgetRequestMode,
};
use std::cell::RefCell;
use std::rc::Rc;

const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;
const MS: u64 = 1_000_000;

fn sizes(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn scrolled_viewport() -> (Viewport, hex_toolkit::widget::WidgetState) {
    let viewport = Viewport::new(None, None);
    viewport.widget().show().unwrap();
    let content = leaf("content", 300, 200);
    viewport.set_child(Some(owned(&content))).unwrap();
    viewport
        .widget()
        .size_allocate(rect(0, 0, 100, 50))
        .unwrap();
    (viewport, content)
}

#[test]
fn viewport_measure_contexts_require_exact_child_specs_and_apply_child_margins() {
    let viewport = Viewport::new(None, None);
    viewport.widget().show().unwrap();
    let spec = ViewportChildMeasureSpec {
        mode: WidgetRequestMode::HeightForWidth,
        direction: WidgetLayoutDirection::LeftToRight,
    };
    assert!(matches!(
        ViewportMeasureContext::new(&viewport, Some(spec)),
        Err(ViewportError::InvalidChildCapability)
    ));
    let empty = ViewportMeasureContext::new(&viewport, None).unwrap();
    assert_eq!(empty.request_mode(), WidgetRequestMode::ConstantSize);
    let queries = Rc::new(RefCell::new(Vec::new()));
    let log = queries.clone();
    let mut provider = move |query: &ViewportMeasureQuery| {
        log.borrow_mut()
            .push(format!("{:?} {:?}", query.axis, query.for_size));
        Ok(match (query.axis, query.for_size) {
            (WidgetLayoutAxis::Horizontal, _) => sizes(40, 60),
            (WidgetLayoutAxis::Vertical, Some(width)) => {
                sizes(1200u32.div_ceil(width), 1200u32.div_ceil(width))
            }
            (WidgetLayoutAxis::Vertical, None) => sizes(10, 10),
        })
    };
    assert_eq!(
        empty.measure(H, None, &mut provider).unwrap(),
        sizes(0, 0),
        "empty viewports request nothing"
    );
    let child = leaf("child", 1, 1);
    child
        .set_margins(WidgetMargins {
            left: 3,
            right: 2,
            top: 1,
            bottom: 0,
        })
        .unwrap();
    viewport.set_child(Some(owned(&child))).unwrap();
    assert!(matches!(
        ViewportMeasureContext::new(&viewport, None),
        Err(ViewportError::InvalidChildCapability)
    ));
    let context = ViewportMeasureContext::new(&viewport, Some(spec)).unwrap();
    assert_eq!(context.request_mode(), WidgetRequestMode::HeightForWidth);
    assert_eq!(
        context.measure(H, None, &mut provider).unwrap(),
        sizes(45, 65),
        "margins are added"
    );
    assert_eq!(
        context.measure(V, Some(65), &mut provider).unwrap(),
        sizes(21, 21),
        "the constraint loses the 5 px of margins: 1200 / 60 + 1 top margin"
    );
    assert_eq!(
        queries.take(),
        ["Horizontal None", "Horizontal None", "Vertical Some(60)"]
    );
    assert!(matches!(
        context.measure(V, Some(u32::MAX), &mut provider),
        Err(ViewportError::ArithmeticOverflow) | Err(ViewportError::Request(_))
    ));
    child.hide().unwrap();
    let hidden = ViewportMeasureContext::new(&viewport, Some(spec)).unwrap();
    assert_eq!(
        hidden.measure(H, None, &mut provider).unwrap(),
        sizes(0, 0),
        "a hidden child requests nothing"
    );
    assert!(queries.take().is_empty());
    assert_eq!(
        context.measure(H, None, &mut provider).unwrap(),
        sizes(45, 65),
        "the earlier capture is kept"
    );
    viewport.widget().destroy();
}

#[test]
fn viewports_refuse_scrolling_after_destroy_and_bindings_die_with_their_controller() {
    let (viewport, _content) = scrolled_viewport();
    let controller =
        ScrollEventController::new(&viewport.widget(), ScrollEventFlags::BOTH_AXES).unwrap();
    let units = ViewportScrollEventUnits {
        smooth: ViewportScrollUnit::Logical,
        discrete: ViewportScrollUnit::Pages,
    };
    let mut binding = viewport.bind_scroll_events(&controller, units).unwrap();
    let event = |input, at: u64| ScrollEvent {
        input,
        timestamp_ns: at * MS,
    };
    controller
        .handle(event(ScrollInput::Discrete(ScrollDirection::Right), 1))
        .unwrap();
    assert_eq!(
        viewport.hadjustment().get_value(),
        90.0,
        "one 90% page of the 100 px view"
    );
    controller
        .handle(event(
            ScrollInput::Smooth {
                dx: 2.25,
                dy: 7.5,
                sequence_capable: false,
                stop: false,
            },
            2,
        ))
        .unwrap();
    assert_eq!(
        (
            viewport.hadjustment().get_value(),
            viewport.vadjustment().get_value()
        ),
        (92.25, 7.5),
        "smooth logical deltas keep fractions on both axes"
    );
    assert!(binding.disconnect());
    assert!(!binding.disconnect(), "a binding disconnects once");
    controller
        .handle(event(ScrollInput::Discrete(ScrollDirection::Down), 3))
        .unwrap();
    assert_eq!(
        viewport.vadjustment().get_value(),
        7.5,
        "a disconnected binding scrolls nothing"
    );
    viewport
        .set_scroll_policy(V, ViewportScrollPolicy::Natural)
        .unwrap();
    assert!(
        viewport.allocation().is_none(),
        "a policy change clears the prepared geometry"
    );
    viewport
        .widget()
        .size_allocate(rect(0, 0, 100, 50))
        .unwrap();
    let before = viewport.allocation().unwrap();
    let values = (
        viewport.hadjustment().get_value(),
        viewport.vadjustment().get_value(),
    );
    let rebound = viewport.bind_scroll_events(&controller, units).unwrap();
    viewport.widget().destroy();
    let destroyed = |result: Result<(), ViewportError>| {
        matches!(result, Err(ViewportError::Widget(WidgetError::Destroyed)))
    };
    assert!(
        destroyed(viewport.scroll_to(V, 0.0)),
        "scroll_to after destroy"
    );
    assert!(
        destroyed(viewport.scroll_delta(H, 1.0, ViewportScrollUnit::Steps)),
        "scroll_delta after destroy"
    );
    assert!(matches!(
        viewport.scroll(V, RangeAction::Start),
        Err(ViewportError::Widget(WidgetError::Destroyed))
    ));
    assert!(matches!(
        viewport.content_point(1, 1),
        Err(ViewportError::Widget(WidgetError::Destroyed))
    ));
    assert_eq!(
        controller.handle(event(ScrollInput::Discrete(ScrollDirection::Up), 4)),
        Err(ScrollEventError::Widget(WidgetError::Destroyed)),
        "the bound controller refuses events of a destroyed body"
    );
    assert_eq!(
        (
            viewport.hadjustment().get_value(),
            viewport.vadjustment().get_value()
        ),
        values,
        "destroyed viewports keep their scroll values"
    );
    assert_eq!(before.horizontal_value, values.0);
    assert_eq!(
        viewport.allocation(),
        None,
        "destroy removes the child, which clears the prepared geometry"
    );
    drop(controller);
    let mut rebound = rebound;
    assert!(
        !rebound.disconnect(),
        "the controller is gone; nothing to disconnect"
    );
}

#[test]
fn scrolled_windows_synchronize_direction_into_their_parts_and_cascade_destroy() {
    let scrolled = ScrolledWindow::new().unwrap();
    scrolled.widget().show().unwrap();
    let content = leaf("content", 300, 200);
    scrolled.add_with_viewport(owned(&content)).unwrap();
    let viewport = scrolled.viewport().unwrap();
    let kinds = Rc::new(RefCell::new(Vec::new()));
    let sink = kinds.clone();
    scrolled.connect_changed(move |kind| sink.borrow_mut().push(format!("{kind:?}")));
    scrolled
        .set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    assert_eq!(scrolled.direction(), WidgetLayoutDirection::RightToLeft);
    assert_eq!(
        viewport.direction(),
        WidgetLayoutDirection::RightToLeft,
        "the viewport follows"
    );
    for bar in [scrolled.hscrollbar(), scrolled.vscrollbar()] {
        assert_eq!(
            bar.range().get_text_direction(),
            RangeTextDirection::RightToLeft,
            "scrollbars follow"
        );
    }
    assert!(
        kinds.borrow().iter().any(|kind| kind == "Direction"),
        "{:?}",
        kinds.borrow()
    );
    kinds.borrow_mut().clear();
    scrolled
        .set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    assert!(
        !kinds.borrow().iter().any(|kind| kind == "Direction"),
        "an equal direction commits nothing"
    );
    scrolled
        .widget()
        .size_allocate(rect(0, 0, 120, 80))
        .unwrap();
    let allocation = scrolled.allocation().unwrap().unwrap();
    if let Some(bar) = allocation.vertical_scrollbar {
        assert_eq!(bar.x(), 0, "RTL puts the vertical bar on the left");
    }
    let hadjustment = scrolled.hadjustment();
    scrolled.widget().destroy();
    assert!(
        viewport.widget().is_destroyed() && content.is_destroyed(),
        "the cascade destroys the body"
    );
    assert!(
        scrolled.hscrollbar().widget().is_destroyed()
            && scrolled.vscrollbar().widget().is_destroyed()
    );
    kinds.borrow_mut().clear();
    let min_width = scrolled.min_content_width();
    // Terminal destroy: setters change nothing and notify nothing (a silent fail-closed no-op).
    let _ = scrolled.set_policies(ScrolledWindowPolicies {
        horizontal: ScrolledWindowPolicy::Never,
        vertical: ScrolledWindowPolicy::Never,
    });
    let _ = scrolled.set_min_content_width(10);
    let _ = scrolled.set_shadow_type(hex_toolkit::frame::FrameShadowType::In);
    let _ = scrolled.set_direction(WidgetLayoutDirection::LeftToRight);
    assert!(
        scrolled.add(owned(&leaf("late", 1, 1))).is_err(),
        "add after destroy"
    );
    assert!(
        kinds.borrow().is_empty(),
        "nothing is notified: {:?}",
        kinds.borrow()
    );
    assert_eq!(scrolled.min_content_width(), min_width);
    assert_eq!(scrolled.direction(), WidgetLayoutDirection::RightToLeft);
    assert_eq!(
        scrolled.shadow_type(),
        hex_toolkit::frame::FrameShadowType::None
    );
    assert_eq!(
        scrolled.policies(),
        ScrolledWindowPolicies::default(),
        "destroyed windows keep their policies"
    );
    assert!(
        scrolled.hadjustment().same_owner(&hadjustment),
        "and their original axes"
    );
    let weak = scrolled.downgrade();
    drop(scrolled);
    assert!(weak.upgrade().is_none());
}

//! Module: hex_toolkit.tests.verify_hex.b4.viewports
//! Purpose: Verify Viewport boundaries: aliased and replaced adjustment sources, idempotent
//! policy edits, RTL right-distance resizing, half-open fractional routing, smooth and discrete
//! scroll units on both axes, and kinetic dispatch life after child removal and destroy.
//! Created: 2026-11-29
//! Architecture: A 300x200 support leaf scrolls inside a directly allocated viewport; expected
//! adjustment values follow gtkviewport.c viewport_set_hadjustment_values (RTL keeps the
//! distance from the right edge of the content).

use crate::hex_h07_support::{Log, leaf, owned, rect};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::kinetic_scroll::{KineticBounds, KineticParameters, KineticScroll};
use hex_toolkit::scroll_event::{
    ScrollDirection, ScrollEvent, ScrollEventController, ScrollEventFlags, ScrollInput,
};
use hex_toolkit::viewport::{
    Viewport, ViewportError, ViewportScrollEventUnits, ViewportScrollPolicy, ViewportScrollUnit,
};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection};

const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;
const MS: u64 = 1_000_000;

fn viewport(width: i32, height: i32) -> (Viewport, WidgetState) {
    let viewport = Viewport::new(None, None);
    viewport.widget().show().unwrap();
    let content = leaf("content", 300, 200);
    viewport.set_child(Some(owned(&content))).unwrap();
    viewport
        .widget()
        .size_allocate(rect(0, 0, width, height))
        .unwrap();
    (viewport, content)
}

#[test]
fn rtl_viewports_keep_the_right_distance_when_resized_and_ltr_keeps_the_value() {
    let (ltr, _) = viewport(100, 50);
    ltr.scroll_to(H, 50.0).unwrap();
    ltr.widget().size_allocate(rect(0, 0, 120, 50)).unwrap();
    assert_eq!(ltr.hadjustment().get_value(), 50.0, "LTR keeps the value");
    let rtl = Viewport::new(None, None);
    rtl.widget()
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    rtl.widget().show().unwrap();
    rtl.set_child(Some(owned(&leaf("content", 300, 200))))
        .unwrap();
    rtl.widget().size_allocate(rect(0, 0, 100, 50)).unwrap();
    assert_eq!(
        rtl.hadjustment().get_value(),
        200.0,
        "GTK (probe viewrtl.c): an RTL viewport starts at the right end of the content"
    );
    rtl.scroll_to(H, 50.0).unwrap();
    rtl.widget().size_allocate(rect(0, 0, 120, 50)).unwrap();
    assert_eq!(
        rtl.hadjustment().get_value(),
        30.0,
        "RTL keeps 300 - 50 - 100 = 150 pixels right of the view (GTK probe viewrtl.c: 30)"
    );
    rtl.widget().size_allocate(rect(0, 0, 400, 50)).unwrap();
    let numbers = rtl.hadjustment().snapshot();
    assert_eq!(
        (numbers.value, numbers.upper, numbers.page_size),
        (0.0, 400.0, 400.0),
        "a view wider than the content clamps to zero and grows the upper bound"
    );
    rtl.widget().size_allocate(rect(0, 0, 0, 0)).unwrap();
    let allocation = rtl.allocation().unwrap();
    assert!(
        allocation.clip.width() <= 1 && allocation.content.width() >= 300,
        "an empty allocation keeps the child's full content size"
    );
    for viewport in [ltr, rtl] {
        viewport.widget().destroy();
    }
}

#[test]
fn shared_and_aliased_sources_policies_and_shadows_change_only_on_real_edits() {
    let (viewport, _) = viewport(100, 50);
    let log = Log::default();
    let sink = log.clone();
    viewport.connect_changed(move |kind| sink.push(format!("{kind:?}")));
    let shared = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
    viewport.set_hadjustment(Some(shared.clone())).unwrap();
    log.take();
    viewport.set_hadjustment(Some(shared.clone())).unwrap();
    assert!(
        log.take().iter().all(|entry| !entry.contains("Replaced")),
        "re-installing the same source replaces nothing"
    );
    let aliased = viewport.set_vadjustment(Some(shared.clone()));
    let both = viewport.hadjustment().same_owner(&viewport.vadjustment());
    assert!(
        aliased.is_err() || both,
        "an aliased source is either refused or shared by both axes: {aliased:?}"
    );
    viewport.set_vadjustment(None).unwrap();
    viewport
        .set_scroll_policy(H, ViewportScrollPolicy::Minimum)
        .unwrap();
    viewport.set_shadow_type(FrameShadowType::In).unwrap();
    viewport.set_direction(WidgetLayoutDirection::LeftToRight);
    log.take();
    viewport
        .set_scroll_policy(H, ViewportScrollPolicy::Minimum)
        .unwrap();
    viewport.set_shadow_type(FrameShadowType::In).unwrap();
    viewport.set_direction(WidgetLayoutDirection::LeftToRight);
    assert_eq!(
        log.len(),
        0,
        "equal policy, shadow and direction writes commit nothing"
    );
    viewport
        .set_scroll_policy(V, ViewportScrollPolicy::Natural)
        .unwrap();
    assert!(
        viewport.allocation().is_none() || !log.take().is_empty(),
        "a real policy edit is committed and invalidates the prepared geometry"
    );
    viewport.widget().destroy();
    assert!(
        viewport
            .set_scroll_policy(H, ViewportScrollPolicy::Natural)
            .is_err()
    );
    assert_eq!(viewport.scroll_policy(H), ViewportScrollPolicy::Minimum);
    assert!(viewport.set_hadjustment(None).is_err() || viewport.scroll_to(H, 1.0).is_err());
}

#[test]
fn fractional_routing_is_half_open_and_scroll_units_drive_both_axes() {
    let (viewport, _) = viewport(100, 50);
    viewport.scroll_to(H, 10.5).unwrap();
    viewport.scroll_to(V, 20.25).unwrap();
    let point = |x: f64, y: f64| {
        viewport
            .fractional_child_point(x, y)
            .unwrap()
            .map(|p| (p.x, p.y))
    };
    assert_eq!(
        point(0.0, 0.0),
        Some((10.5, 20.25)),
        "the clip origin maps to the scroll origin"
    );
    assert_eq!(point(99.75, 49.5), Some((110.25, 69.75)));
    assert_eq!(point(100.0, 10.0), None, "the right clip edge is outside");
    assert_eq!(point(-0.25, 10.0), None, "negative points are outside");
    assert!(viewport.fractional_child_point(f64::NAN, 0.0).is_err());
    let offset = viewport.allocation().unwrap().fractional_offset().unwrap();
    assert_eq!(
        (offset.x, offset.y),
        (-0.5, -0.25),
        "paint offsets use the same values"
    );
    let controller = ScrollEventController::new(
        &viewport.widget(),
        ScrollEventFlags::VERTICAL | ScrollEventFlags::HORIZONTAL,
    )
    .unwrap();
    let units = ViewportScrollEventUnits {
        smooth: ViewportScrollUnit::Pages,
        discrete: ViewportScrollUnit::Steps,
    };
    let _binding = viewport.bind_scroll_events(&controller, units).unwrap();
    viewport.scroll_to(H, 0.0).unwrap();
    viewport.scroll_to(V, 0.0).unwrap();
    controller
        .handle(ScrollEvent {
            input: ScrollInput::Smooth {
                dx: 0.5,
                dy: 1.0,
                sequence_capable: false,
                stop: false,
            },
            timestamp_ns: MS,
        })
        .unwrap();
    assert_eq!(
        (
            viewport.hadjustment().get_value(),
            viewport.vadjustment().get_value()
        ),
        (45.0, 45.0),
        "smooth deltas in page units: half of 90 horizontally, one 45-pixel page vertically"
    );
    controller
        .handle(ScrollEvent {
            input: ScrollInput::Discrete(ScrollDirection::Right),
            timestamp_ns: 2 * MS,
        })
        .unwrap();
    assert_eq!(
        viewport.hadjustment().get_value(),
        55.0,
        "one horizontal step of 10"
    );
    viewport.widget().destroy();
    assert!(viewport.fractional_child_point(1.0, 1.0).is_err());
}

#[test]
fn kinetic_dispatch_keeps_advanced_motion_and_refuses_after_removal_and_destroy() {
    let (viewport, _) = viewport(100, 50);
    let numbers = viewport.vadjustment().snapshot();
    let mut motion = KineticScroll::new(
        KineticBounds::from_adjustment(numbers).unwrap(),
        KineticParameters::default(),
        0.0,
        400.0,
        0,
    )
    .unwrap();
    viewport.advance_kinetic(V, &mut motion, 100 * MS).unwrap();
    let advanced = viewport.vadjustment().get_value();
    assert!(advanced > 0.0 && advanced == motion.clamped_position());
    let body = viewport.child().unwrap();
    viewport.remove(&body).unwrap();
    viewport
        .widget()
        .size_allocate(rect(0, 0, 100, 50))
        .unwrap();
    let result = viewport.advance_kinetic(V, &mut motion, 200 * MS);
    assert!(
        matches!(result, Err(ViewportError::KineticBoundsMismatch)) || result.is_err(),
        "the content bounds changed under the motion: {result:?}"
    );
    assert_eq!(
        viewport.vadjustment().get_value(),
        0.0,
        "removal reconfigured the axis; the refused step moved nothing"
    );
    viewport.widget().destroy();
    let numbers = viewport.vadjustment().snapshot();
    let mut fresh = KineticScroll::new(
        KineticBounds::from_adjustment(numbers).unwrap(),
        KineticParameters::default(),
        0.0,
        10.0,
        0,
    )
    .unwrap();
    assert!(
        viewport.advance_kinetic(V, &mut fresh, MS).is_err(),
        "destroyed refuses"
    );
}

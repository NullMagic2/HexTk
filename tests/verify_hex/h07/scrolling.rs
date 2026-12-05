//! Module: hex_toolkit.tests.verify_hex.h07.scrolling
//! Purpose: Verify kinetic motion, scroll-event normalization, Viewport scrolling and routing,
//! scroll-event bindings, Scrollbar geometry and input, and ScrolledWindow composition.
//! Created: 2026-11-18
//! Architecture: Kinetic and scroll-event models run on explicit nanosecond clocks with analytic
//! expectations. Viewports and scrolled windows hold support Leaf content and are allocated
//! directly; Scrollbar geometry and its input adapter use caller rectangles and slider metrics.

use crate::hex_h07_support::{
    Log, all_children_names, assert_admission_refusals, leaf, owned, pixels, rect, show,
};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxMeasurement;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::kinetic_scroll::{
    KineticBounds, KineticEdge, KineticError, KineticParameters, KineticPhase, KineticScroll,
    MAX_KINETIC_VELOCITY,
};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::range::RangeAction;
use hex_toolkit::scroll_event::{
    ScrollDirection, ScrollEvent, ScrollEventController, ScrollEventError, ScrollEventFlags,
    ScrollEventPhase, ScrollInput,
};
use hex_toolkit::scrollbar::{
    Scrollbar, ScrollbarInputAdapter, ScrollbarInputApplicationKind, ScrollbarInputOutcome,
    ScrollbarLayoutInput, ScrollbarLayoutMetrics, ScrollbarTroughAction,
};
use hex_toolkit::scrolled_window::{
    ScrolledWindow, ScrolledWindowAxisSizing, ScrolledWindowError, ScrolledWindowPolicies,
    ScrolledWindowPolicy, ScrolledWindowScrollContext,
};
use hex_toolkit::viewport::ViewportScrollUnit as Unit;
use hex_toolkit::viewport::{
    Viewport, ViewportError, ViewportScrollEventUnits, ViewportScrollPolicy, ViewportScrollUnit,
};
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const MS: u64 = 1_000_000;
const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;
const TOLERANCE: f64 = 1e-9;
/// GtkScrolledWindow's default scrollbar-spacing style property.
const SCROLLBAR_SPACING: i64 = 3;

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= TOLERANCE * expected.abs().max(1.0)
}

fn bounds(lower: f64, upper: f64) -> KineticBounds {
    KineticBounds::new(lower, upper).unwrap()
}

#[test]
fn kinetic_decay_follows_the_exponential_and_stops_at_the_analytic_time() {
    assert_eq!(
        KineticBounds::new(5.0, 1.0),
        Err(KineticError::InvalidBounds)
    );
    assert_eq!(
        KineticBounds::new(f64::NAN, 1.0),
        Err(KineticError::NonFinite)
    );
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 130.0).unwrap();
    let collapsed = KineticBounds::from_adjustment(adjustment.snapshot()).unwrap();
    assert_eq!(
        (collapsed.lower(), collapsed.upper()),
        (0.0, 0.0),
        "oversized pages collapse"
    );
    assert_eq!(
        KineticParameters::new(0.0, 20.0, 100.0, 0.01, 0.01),
        Err(KineticError::InvalidParameters)
    );
    assert_eq!(
        KineticParameters::new(4.0, 20.0, -1.0, 0.01, 0.01),
        Err(KineticError::InvalidParameters)
    );
    let parameters = KineticParameters::default();
    assert_eq!(
        KineticScroll::new(bounds(0.0, 1000.0), parameters, -101.0, 0.0, 0).err(),
        Some(KineticError::InvalidMotion),
        "outside the overshoot band"
    );
    assert_eq!(
        KineticScroll::new(
            bounds(0.0, 1000.0),
            parameters,
            0.0,
            MAX_KINETIC_VELOCITY * 2.0,
            0
        )
        .err(),
        Some(KineticError::InvalidMotion)
    );
    let mut motion = KineticScroll::new(bounds(0.0, 1000.0), parameters, 100.0, 400.0, 0).unwrap();
    let snapshot = motion;
    motion.advance_to(250 * MS).unwrap();
    let decay = (-4.0f64 * 0.25).exp();
    assert!(close(
        motion.position(),
        100.0 + 400.0 * (1.0 - decay) / 4.0
    ));
    assert!(close(motion.velocity(), 400.0 * decay));
    assert_eq!(motion.phase(), KineticPhase::Decelerating);
    assert_eq!(
        snapshot.position(),
        100.0,
        "copies keep their own trajectory"
    );
    assert_eq!(
        motion.advance_to(200 * MS),
        Err(KineticError::TimeWentBackwards)
    );
    assert_eq!(
        motion.timestamp_ns(),
        250 * MS,
        "a refused tick changes nothing"
    );
    motion.advance_to(10_000 * MS).unwrap();
    assert_eq!(motion.phase(), KineticPhase::Finished);
    assert_eq!(motion.velocity(), 0.0);
    assert!(
        close(motion.position(), 100.0 + (400.0 - 0.01) / 4.0),
        "stops where the speed reaches the tolerance: {}",
        motion.position()
    );
    let finished_at = motion.position();
    motion.advance_to(20_000 * MS).unwrap();
    assert_eq!(
        motion.position(),
        finished_at,
        "later ticks only advance time"
    );
    assert_eq!(motion.timestamp_ns(), 20_000 * MS);
}

#[test]
fn kinetic_edges_return_critically_damped_cap_overshoot_and_rebase_on_resize() {
    let parameters = KineticParameters::default();
    let mut motion = KineticScroll::new(bounds(0.0, 150.0), parameters, 100.0, 400.0, 0).unwrap();
    motion.advance_to(10_000 * MS).unwrap();
    assert_eq!(
        (motion.position(), motion.phase()),
        (150.0, KineticPhase::Finished),
        "the edge hit consumes the rest of the interval in the spring and settles exactly"
    );
    let hit = (2.0f64).ln() / 4.0;
    let mut early = KineticScroll::new(bounds(0.0, 150.0), parameters, 100.0, 400.0, 0).unwrap();
    early.advance_to(((hit + 0.05) * 1e9) as u64).unwrap();
    assert_eq!(early.phase(), KineticPhase::Returning(KineticEdge::Upper));
    assert!(early.position() > 150.0 && early.clamped_position() == 150.0);
    let capped_parameters = KineticParameters::new(4.0, 20.0, 5.0, 0.01, 0.01).unwrap();
    let mut capped =
        KineticScroll::new(bounds(0.0, 150.0), capped_parameters, 100.0, 400.0, 0).unwrap();
    capped.advance_to(((hit + 0.04) * 1e9) as u64).unwrap();
    assert!(
        capped.position() <= 155.0 && capped.position() > 154.9,
        "the 5 unit cap holds the overshoot: {}",
        capped.position()
    );
    assert!(
        capped.velocity() <= 0.0,
        "outward velocity is discarded at the cap"
    );
    let rigid = KineticParameters::new(4.0, 20.0, 0.0, 0.01, 0.01).unwrap();
    let mut stopped = KineticScroll::new(bounds(0.0, 150.0), rigid, 100.0, 400.0, 0).unwrap();
    stopped.advance_to(200 * MS).unwrap();
    assert_eq!(
        (stopped.position(), stopped.phase()),
        (150.0, KineticPhase::Finished),
        "zero overshoot width stops at the edge"
    );
    let mut resized = KineticScroll::new(bounds(0.0, 1000.0), parameters, 500.0, 0.0, 0).unwrap();
    assert_eq!(
        resized.phase(),
        KineticPhase::Finished,
        "low speed finishes at once"
    );
    resized.resize(bounds(0.0, 450.0), 10 * MS).unwrap();
    assert_eq!(
        (resized.position(), resized.phase()),
        (500.0, KineticPhase::Returning(KineticEdge::Upper)),
        "a smaller range keeps the fractional position and starts a return"
    );
    resized.resize(bounds(0.0, 100.0), 20 * MS).unwrap();
    assert_eq!(
        resized.position(),
        200.0,
        "positions outside the new band clamp to it"
    );
    assert_eq!(resized.velocity(), 0.0);
    assert_eq!(
        resized.resize(bounds(0.0, 100.0), 5 * MS),
        Err(KineticError::TimeWentBackwards)
    );
    resized.restart(30.0, -50.0, 30 * MS).unwrap();
    assert_eq!(
        (resized.position(), resized.velocity(), resized.phase()),
        (30.0, -50.0, KineticPhase::Decelerating),
        "restart replaces the trajectory without accumulating velocity"
    );
    resized.restart(-20.0, 0.0, 40 * MS).unwrap();
    resized.stop(50 * MS).unwrap();
    assert_eq!(
        (resized.position(), resized.phase()),
        (0.0, KineticPhase::Finished),
        "stop clamps without evolving"
    );
}

fn smooth(dx: f64, dy: f64, stop: bool, at_ms: u64) -> ScrollEvent {
    ScrollEvent {
        input: ScrollInput::Smooth {
            dx,
            dy,
            sequence_capable: true,
            stop,
        },
        timestamp_ns: at_ms * MS,
    }
}

#[test]
fn scroll_events_mask_axes_accumulate_discrete_fractions_and_reject_bad_input() {
    assert_eq!(
        ScrollEventFlags::from_bits(0x10),
        Err(ScrollEventError::InvalidFlags)
    );
    let flags = ScrollEventFlags::VERTICAL | ScrollEventFlags::DISCRETE;
    assert_eq!(ScrollEventFlags::from_bits(flags.bits()), Ok(flags));
    let widget = leaf("scrolled", 10, 10);
    let controller = ScrollEventController::new(&widget, flags).unwrap();
    let log = Log::default();
    let sink = log.clone();
    controller.connect_scroll(move |delta| sink.push(format!("{} {}", delta.dx, delta.dy)));
    assert!(controller.handle(smooth(3.0, 0.4, false, 1)).unwrap());
    assert!(controller.handle(smooth(0.0, 0.4, false, 2)).unwrap());
    assert!(controller.handle(smooth(0.0, 0.4, false, 3)).unwrap());
    assert!(controller.handle(smooth(0.0, -2.7, false, 4)).unwrap());
    assert_eq!(
        log.take(),
        ["0 1", "0 -2"],
        "x is masked; 0.4 steps reach one whole step, then 0.2 - 2.7 truncates to -2"
    );
    controller.set_flags(ScrollEventFlags::BOTH_AXES | ScrollEventFlags::DISCRETE);
    assert!(controller.handle(smooth(0.6, 1.6, false, 5)).unwrap());
    assert_eq!(
        log.take(),
        ["0 1"],
        "the -0.5 remainder survives a flag change"
    );
    controller.reset();
    assert!(controller.handle(smooth(0.9, 0.9, false, 6)).unwrap());
    assert_eq!(log.len(), 0, "reset cleared the remainders");
    assert_eq!(
        controller.handle(smooth(f64::NAN, 0.0, false, 7)),
        Err(ScrollEventError::InvalidDelta)
    );
    assert_eq!(
        controller.handle(smooth(0.0, 1.0, false, 5)),
        Err(ScrollEventError::TimeWentBackwards)
    );
    controller.set_flags(ScrollEventFlags::DISCRETE);
    assert!(
        !controller.handle(smooth(0.0, 5.0, false, 8)).unwrap(),
        "no axis enabled: unhandled and unchanged"
    );
    controller.set_flags(ScrollEventFlags::VERTICAL);
    let wheel = ScrollEvent {
        input: ScrollInput::Discrete(ScrollDirection::Up),
        timestamp_ns: 9 * MS,
    };
    assert!(controller.handle(wheel).unwrap());
    assert_eq!(
        log.take(),
        ["0 -1"],
        "a wheel step is one negative unit upward"
    );
    widget.set_sensitive(false).unwrap();
    assert!(
        controller.handle(wheel).is_err(),
        "insensitive targets refuse input"
    );
    widget.set_sensitive(true).unwrap();
    let weak = controller.downgrade();
    drop(widget);
    assert_eq!(
        controller.handle(ScrollEvent {
            timestamp_ns: 10 * MS,
            ..wheel
        }),
        Err(ScrollEventError::TargetDropped)
    );
    drop(controller);
    assert!(
        weak.upgrade().is_none(),
        "the controller does not own itself"
    );
}

#[test]
fn scroll_sequences_begin_scroll_end_and_decelerate_from_recent_history() {
    let widget = leaf("kinetic", 10, 10);
    let controller = ScrollEventController::new(
        &widget,
        ScrollEventFlags::BOTH_AXES | ScrollEventFlags::KINETIC,
    )
    .unwrap();
    let log = Log::default();
    let (sink, watched) = (log.clone(), controller.downgrade());
    controller.connect_begin(move || {
        let phase = watched.upgrade().unwrap().phase();
        sink.push(format!("begin {phase:?}"))
    });
    let sink = log.clone();
    controller.connect_scroll(move |delta| sink.push(format!("scroll {}", delta.dy)));
    let sink = log.clone();
    controller.connect_consumer(move |_| {
        sink.push("first consumer");
        true
    });
    let sink = log.clone();
    controller.connect_consumer(move |_| {
        sink.push("second consumer");
        false
    });
    let (sink, watched) = (log.clone(), controller.downgrade());
    controller.connect_end(move || {
        let phase = watched.upgrade().unwrap().phase();
        sink.push(format!("end {phase:?}"))
    });
    let sink = log.clone();
    controller.connect_decelerate(move |velocity| {
        sink.push(format!(
            "decelerate {} {} at {}",
            velocity.velocity_x, velocity.velocity_y, velocity.timestamp_ns
        ))
    });
    controller.handle(smooth(0.0, 4.0, false, 0)).unwrap();
    controller.handle(smooth(0.0, 6.0, false, 200)).unwrap();
    controller.handle(smooth(0.0, 10.0, false, 250)).unwrap();
    assert_eq!(controller.phase(), ScrollEventPhase::Active);
    controller.handle(smooth(0.0, 0.0, true, 300)).unwrap();
    assert_eq!(
        log.take(),
        [
            "begin Active",
            "scroll 4",
            "first consumer",
            "scroll 6",
            "first consumer",
            "scroll 10",
            "first consumer",
            "end Idle",
            "decelerate 0 160 at 300000000"
        ],
        "the 150 ms window keeps 6, 10 and the stop: 16 units over 100 ms"
    );
    assert_eq!(controller.phase(), ScrollEventPhase::Idle);
    controller.handle(smooth(0.0, 0.0, true, 310)).unwrap();
    assert_eq!(
        log.take(),
        ["begin Active", "end Idle", "decelerate 0 0 at 310000000"],
        "an idle capable stop begins and ends at once, as GTK does; a zero span has no speed"
    );
}

/// A shown viewport of 100x50 over a 300x200 leaf.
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
fn viewports_own_one_child_and_share_replaceable_adjustment_sources() {
    let viewport = Viewport::new(None, None);
    viewport.widget().show().unwrap();
    assert_admission_refusals(&OwnedWidget::new(viewport.clone()), |child| {
        viewport
            .set_child(Some(child.clone()))
            .map_err(|e| format!("{e:?}"))
    });
    assert_eq!(
        viewport.shadow_type(),
        FrameShadowType::In,
        "GTK default shadow"
    );
    assert_eq!(viewport.scroll_policy(H), ViewportScrollPolicy::Minimum);
    let log = Log::default();
    let sink = log.clone();
    viewport.connect_changed(move |kind| sink.push(format!("{kind:?}")));
    let shared = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
    viewport.set_hadjustment(Some(shared.clone())).unwrap();
    assert!(viewport.hadjustment().same_owner(&shared));
    let entries = log.take();
    assert!(
        entries.iter().any(|entry| entry.contains("Replaced")),
        "replacement is recorded: {entries:?}"
    );
    shared.changed();
    assert!(
        log.take().iter().any(|entry| entry.contains("Parameters")),
        "the shared source forwards its emissions"
    );
    let replaced = shared.clone();
    viewport.set_hadjustment(None).unwrap();
    log.take();
    replaced.changed();
    assert_eq!(log.len(), 0, "an old source no longer forwards");
    assert_eq!(
        viewport.hadjustment().get_upper(),
        0.0,
        "None installs a fresh zero source"
    );
    viewport
        .set_scroll_policy(V, ViewportScrollPolicy::Natural)
        .unwrap();
    viewport.set_shadow_type(FrameShadowType::None).unwrap();
    assert_eq!(viewport.scroll_policy(V), ViewportScrollPolicy::Natural);
    let child = leaf("child", 5, 5);
    viewport.set_child(Some(owned(&child))).unwrap();
    viewport.set_child(Some(owned(&child))).unwrap();
    let body = viewport.child().unwrap();
    viewport.remove(&body).unwrap();
    assert!(child.container_parent().is_none() && !child.is_destroyed());
    assert!(matches!(
        viewport.remove(&body),
        Err(ViewportError::MissingChild)
    ));
    viewport.set_child(Some(owned(&child))).unwrap();
    viewport.widget().destroy();
    assert!(child.is_destroyed());
}

#[test]
fn viewport_allocation_configures_axes_and_routes_points_through_the_scroll_origin() {
    let (viewport, content) = scrolled_viewport();
    let vertical = viewport.vadjustment().snapshot();
    assert_eq!(
        (
            vertical.upper,
            vertical.page_size,
            vertical.step_increment,
            vertical.page_increment
        ),
        (200.0, 50.0, 5.0, 45.0),
        "GTK configures 10% steps and 90% pages of the view"
    );
    assert_eq!(viewport.hadjustment().get_upper(), 300.0);
    assert!(viewport.scroll(V, RangeAction::StepForward).unwrap());
    assert_eq!(viewport.vadjustment().get_value(), 5.0);
    viewport.scroll_delta(H, 2.5, Unit::Logical).unwrap();
    viewport.scroll_delta(H, 1.0, Unit::Pages).unwrap();
    assert_eq!(
        viewport.hadjustment().get_value(),
        92.5,
        "fractions are kept"
    );
    let allocation = viewport.allocation().unwrap();
    assert_eq!(show(allocation.clip), "0,0 100x50");
    assert_eq!(
        show(allocation.content),
        "-92,-5 300x200",
        "integer origins truncate"
    );
    let offset = allocation.fractional_offset().unwrap();
    assert_eq!((offset.x, offset.y), (-0.5, 0.0));
    let point = viewport.content_point(10, 10).unwrap().unwrap();
    assert_eq!((point.x, point.y), (102, 15));
    assert_eq!(
        viewport.content_point(100, 10).unwrap(),
        None,
        "the clip is half-open"
    );
    let fractional = viewport
        .fractional_child_point(10.0, 10.0)
        .unwrap()
        .unwrap();
    assert_eq!((fractional.x, fractional.y), (102.5, 15.0));
    viewport.scroll_to(V, 1e6).unwrap();
    assert_eq!(
        viewport.vadjustment().get_value(),
        150.0,
        "page-adjusted clamp"
    );
    assert!(matches!(
        viewport.scroll_to(V, f64::NAN),
        Err(ViewportError::InvalidScrollValue)
    ));
    let numbers = viewport.vadjustment().snapshot();
    let mut motion = KineticScroll::new(
        KineticBounds::from_adjustment(numbers).unwrap(),
        KineticParameters::default(),
        150.0,
        -400.0,
        0,
    )
    .unwrap();
    viewport.advance_kinetic(V, &mut motion, 250 * MS).unwrap();
    assert_eq!(
        viewport.vadjustment().get_value(),
        motion.clamped_position()
    );
    assert!(viewport.vadjustment().get_value() < 150.0);
    let mut foreign =
        KineticScroll::new(bounds(0.0, 9.0), KineticParameters::default(), 0.0, 0.0, 0).unwrap();
    assert!(matches!(
        viewport.advance_kinetic(V, &mut foreign, 0),
        Err(ViewportError::KineticBoundsMismatch)
    ));
    content.set_sensitive(false).unwrap();
    assert!(
        viewport.child_point(10, 10).is_err(),
        "an insensitive child is not routed"
    );
    viewport.widget().set_sensitive(false).unwrap();
    assert!(viewport.scroll(V, RangeAction::StepBackward).is_err());
    viewport.widget().destroy();
}

#[test]
fn viewport_scroll_bindings_apply_units_and_consume_only_actual_moves() {
    let (viewport, _content) = scrolled_viewport();
    let controller = ScrollEventController::new(
        &viewport.widget(),
        ScrollEventFlags::VERTICAL | ScrollEventFlags::DISCRETE,
    )
    .unwrap();
    let outsider =
        ScrollEventController::new(&leaf("other", 1, 1), ScrollEventFlags::VERTICAL).unwrap();
    let units = ViewportScrollEventUnits {
        smooth: ViewportScrollUnit::Logical,
        discrete: ViewportScrollUnit::Steps,
    };
    assert!(matches!(
        viewport.bind_scroll_events(&outsider, units),
        Err(ViewportError::ForeignScrollController)
    ));
    let binding = viewport.bind_scroll_events(&controller, units).unwrap();
    let unconsumed = Rc::new(Cell::new(0));
    let counter = unconsumed.clone();
    controller.connect_consumer(move |_| {
        counter.set(counter.get() + 1);
        false
    });
    let wheel = |direction, at| ScrollEvent {
        input: ScrollInput::Discrete(direction),
        timestamp_ns: at * MS,
    };
    controller.handle(wheel(ScrollDirection::Down, 1)).unwrap();
    assert_eq!(viewport.vadjustment().get_value(), 5.0, "one step of 5");
    controller.handle(smooth(0.0, 2.5, false, 2)).unwrap();
    assert_eq!(
        viewport.vadjustment().get_value(),
        15.0,
        "DISCRETE-coerced smooth deltas use discrete units"
    );
    assert_eq!(
        unconsumed.get(),
        0,
        "moving events are consumed by the binding"
    );
    controller.handle(wheel(ScrollDirection::Up, 3)).unwrap();
    controller.handle(wheel(ScrollDirection::Up, 4)).unwrap();
    controller.handle(wheel(ScrollDirection::Up, 5)).unwrap();
    controller.handle(wheel(ScrollDirection::Up, 6)).unwrap();
    assert_eq!(viewport.vadjustment().get_value(), 0.0);
    assert_eq!(unconsumed.get(), 1, "the clamped no-op was not consumed");
    drop(binding);
    controller.handle(wheel(ScrollDirection::Down, 7)).unwrap();
    assert_eq!(
        viewport.vadjustment().get_value(),
        0.0,
        "dropping the binding disconnects"
    );
    viewport.widget().destroy();
}

fn vertical_frame() -> (ScrollbarLayoutInput, ScrollbarLayoutMetrics) {
    let input = ScrollbarLayoutInput {
        widget: pixels(0, 0, 10, 120),
        contents_margin: pixels(0, 0, 10, 120),
        trough: pixels(0, 10, 10, 100),
        steppers: [
            Some(pixels(0, 0, 10, 10)),
            None,
            None,
            Some(pixels(0, 110, 10, 10)),
        ],
    };
    let metrics = ScrollbarLayoutMetrics {
        slider: BoxMeasurement {
            horizontal: RequestedSize::new(6, 6).unwrap(),
            vertical: RequestedSize::new(8, 8).unwrap(),
        },
    };
    (input, metrics)
}

#[test]
fn scrollbar_thumbs_are_proportional_truncated_inverted_and_fixed_on_request() {
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 25.0).unwrap();
    let scrollbar = Scrollbar::vertical(Some(adjustment.clone())).unwrap();
    assert!(scrollbar.adjustment().same_owner(&adjustment));
    let (input, metrics) = vertical_frame();
    let thumb =
        |scrollbar: &Scrollbar| show(scrollbar.snapshot().geometry(input, metrics).unwrap().thumb);
    assert_eq!(
        thumb(&scrollbar),
        "2,10 6x25",
        "page 25 of 100 over a 100 pixel trough"
    );
    adjustment.set_value(30.0).unwrap();
    assert_eq!(thumb(&scrollbar), "2,40 6x25");
    adjustment.set_value(10.0 / 3.0).unwrap();
    assert_eq!(thumb(&scrollbar), "2,13 6x25", "13.33 truncates");
    let geometry = scrollbar.snapshot().geometry(input, metrics).unwrap();
    assert!(geometry.steppers[0].unwrap().sensitive && geometry.steppers[3].unwrap().sensitive);
    adjustment.set_value(0.0).unwrap();
    let geometry = scrollbar.snapshot().geometry(input, metrics).unwrap();
    assert!(
        !geometry.steppers[0].unwrap().sensitive,
        "the backward stepper at the start"
    );
    scrollbar.set_inverted(true);
    assert_eq!(
        thumb(&scrollbar),
        "2,85 6x25",
        "inversion mirrors the thumb"
    );
    scrollbar.set_inverted(false);
    scrollbar.set_fixed_slider_length(true);
    assert_eq!(
        thumb(&scrollbar),
        "2,10 6x8",
        "a fixed slider uses the minimum length"
    );
    let mut mismatched = input;
    mismatched.steppers[1] = Some(pixels(0, 10, 10, 10));
    assert!(
        scrollbar.snapshot().geometry(mismatched, metrics).is_err(),
        "stepper boxes must match the stepper flags"
    );
    let log = Log::default();
    let sink = log.clone();
    scrollbar.connect_changed(move |kind| sink.push(format!("{kind:?}")));
    let replacement = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
    scrollbar.set_adjustment(Some(replacement)).unwrap();
    assert!(log.take().contains(&"Source".to_owned()));
    adjustment.set_value(50.0).unwrap();
    assert_eq!(log.len(), 0, "the replaced source no longer forwards");
    scrollbar.widget().destroy();
}

#[test]
fn scrollbar_input_routes_steppers_trough_pages_warps_and_thumb_drags() {
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 25.0).unwrap();
    let scrollbar = Scrollbar::vertical(Some(adjustment.clone())).unwrap();
    scrollbar.widget().show().unwrap();
    let adapter = ScrollbarInputAdapter::new(&scrollbar);
    let (input, metrics) = vertical_frame();
    assert!(
        adapter
            .primary_press(5, 5, ScrollbarTroughAction::Page)
            .is_err(),
        "no frame yet"
    );
    adapter.install_frame(input, metrics).unwrap();
    let page = ScrollbarTroughAction::Page;
    assert_eq!(
        adapter.primary_press(5, 5, page).unwrap(),
        ScrollbarInputOutcome::Ignored,
        "the insensitive backward stepper ignores presses"
    );
    assert_eq!(
        adapter.primary_press(5, 115, page).unwrap(),
        ScrollbarInputOutcome::Applied(ScrollbarInputApplicationKind::Stepper(
            hex_toolkit::scrollbar::ScrollbarStepper::ForwardTrailing
        ))
    );
    assert_eq!(adjustment.get_value(), 1.0);
    assert_eq!(
        adapter.primary_press(5, 100, page).unwrap(),
        ScrollbarInputOutcome::Applied(ScrollbarInputApplicationKind::TroughPage)
    );
    assert_eq!(adjustment.get_value(), 11.0, "one page toward the click");
    assert_eq!(
        adapter.primary_press(5, 200, page).unwrap(),
        ScrollbarInputOutcome::Ignored,
        "outside the widget"
    );
    let thumb = scrollbar.snapshot().geometry(input, metrics).unwrap().thumb;
    let grab_y = thumb.y() + 5;
    assert_eq!(
        adapter.primary_press(5, grab_y, page).unwrap(),
        ScrollbarInputOutcome::Captured
    );
    assert!(adapter.is_capturing());
    assert_eq!(
        adapter.pointer_motion(5, grab_y + 30).unwrap(),
        ScrollbarInputOutcome::Applied(ScrollbarInputApplicationKind::Drag)
    );
    assert_eq!(
        adjustment.get_value(),
        41.0,
        "30 pixels of 75 travel move 30 units"
    );
    assert_eq!(adapter.primary_release(), ScrollbarInputOutcome::Released);
    assert!(!adapter.is_capturing());
    adapter
        .primary_press(5, 20, ScrollbarTroughAction::Warp)
        .unwrap();
    assert!(adapter.is_capturing(), "a warp starts a drag");
    assert!(adapter.cancel_capture());
    assert!(!adapter.cancel_capture());
    let warped = adjustment.get_value();
    assert!(
        warped < 41.0,
        "the warp centered the thumb near the click: {warped}"
    );
    scrollbar.widget().set_sensitive(false).unwrap();
    assert!(
        adapter.primary_press(5, 115, page).is_err(),
        "insensitive bars refuse input"
    );
    scrollbar.widget().destroy();
}

#[test]
fn scrolled_windows_compose_one_viewport_and_two_scrollbars_with_policies() {
    let scrolled = ScrolledWindow::new().unwrap();
    scrolled.widget().show().unwrap();
    assert_eq!(scrolled.policies(), ScrolledWindowPolicies::default());
    assert!(
        scrolled
            .hscrollbar()
            .adjustment()
            .same_owner(&scrolled.hadjustment())
    );
    assert!(!scrolled.hadjustment().same_owner(&scrolled.vadjustment()));
    let content = leaf("content", 300, 200);
    scrolled.add_with_viewport(owned(&content)).unwrap();
    let viewport = scrolled.viewport().unwrap();
    viewport.widget().set_name(Some("viewport")).unwrap();
    scrolled
        .vscrollbar()
        .widget()
        .set_name(Some("vbar"))
        .unwrap();
    scrolled
        .hscrollbar()
        .widget()
        .set_name(Some("hbar"))
        .unwrap();
    assert_eq!(
        all_children_names(&OwnedWidget::new(scrolled.clone())),
        ["viewport", "vbar", "hbar"],
        "internal-inclusive order: child, vertical then horizontal scrollbar"
    );
    assert!(viewport.vadjustment().same_owner(&scrolled.vadjustment()));
    assert!(matches!(
        ScrolledWindowAxisSizing::new(Some(10), Some(5), false),
        Err(ScrolledWindowError::InvalidSizing)
    ));
    // GTK stores a negative limit other than -1 as written and treats it as unset.
    scrolled.set_min_content_width(-5).unwrap();
    assert_eq!(scrolled.min_content_width(), -5);
    assert_eq!(scrolled.sizing(H).minimum(), None);
    scrolled.set_min_content_height(40).unwrap();
    assert_eq!(scrolled.min_content_height(), 40);
    assert_eq!(scrolled.max_content_height(), -1, "unset maps to -1");
    let log = Log::default();
    let sink = log.clone();
    scrolled.connect_changed(move |kind| sink.push(format!("{kind:?}")));
    let policies = ScrolledWindowPolicies {
        horizontal: ScrolledWindowPolicy::Never,
        vertical: ScrolledWindowPolicy::Always,
    };
    scrolled.set_policies(policies).unwrap();
    scrolled.set_policies(policies).unwrap();
    assert_eq!(
        log.take().iter().filter(|entry| *entry == "Policy").count(),
        1,
        "an equal policy commits nothing"
    );
    scrolled.remove(&scrolled.child().unwrap()).unwrap();
    assert!(viewport.widget().container_parent().is_none());
    assert!(scrolled.child().is_none());
    scrolled.widget().destroy();
    assert!(
        scrolled.vscrollbar().widget().is_destroyed(),
        "internals are destroyed with it"
    );
}

#[test]
fn scrolled_window_allocation_settles_scrollbar_visibility_and_gates_scrolling() {
    let scrolled = ScrolledWindow::new().unwrap();
    scrolled.widget().show().unwrap();
    let content = leaf("content", 300, 40);
    scrolled.add_with_viewport(owned(&content)).unwrap();
    scrolled.set_overlay_scrolling(false).unwrap();
    scrolled
        .widget()
        .size_allocate(rect(0, 0, 200, 150))
        .unwrap();
    let allocation = scrolled.allocation().unwrap().unwrap();
    assert!(
        allocation.visibility.horizontal && !allocation.visibility.vertical,
        "Automatic shows only the overflowing axis: {:?}",
        allocation.visibility
    );
    let bar = allocation.horizontal_scrollbar.unwrap();
    assert_eq!(
        (bar.y(), bar.bottom(), bar.width()),
        (
            i64::from(allocation.viewport_slot.height()) + SCROLLBAR_SPACING,
            150,
            200
        ),
        "the bar fills the bottom edge after GTK's default 3 pixel scrollbar spacing"
    );
    assert_eq!(allocation.junction, None);
    let horizontal = scrolled.hadjustment().snapshot();
    assert_eq!(horizontal.upper, 300.0);
    assert!(close(horizontal.step_increment, horizontal.page_size * 0.1));
    let context = ScrolledWindowScrollContext::new(&scrolled).unwrap();
    context.scroll_delta(H, 2.0, Unit::Steps).unwrap();
    assert_eq!(
        scrolled.hadjustment().get_value(),
        2.0 * horizontal.step_increment,
        "two steps of the shared horizontal source"
    );
    assert!(
        matches!(
            context.scroll_delta(V, 1.0, Unit::Logical),
            Err(ScrolledWindowError::AxisUnavailable)
        ),
        "a concealed Automatic axis does not scroll"
    );
    scrolled
        .set_policies(ScrolledWindowPolicies {
            horizontal: ScrolledWindowPolicy::External,
            vertical: ScrolledWindowPolicy::Always,
        })
        .unwrap();
    scrolled
        .widget()
        .size_allocate(rect(0, 0, 200, 150))
        .unwrap();
    let allocation = scrolled.allocation().unwrap().unwrap();
    assert!(!allocation.visibility.horizontal && allocation.visibility.vertical);
    let context = ScrolledWindowScrollContext::new(&scrolled).unwrap();
    context.scroll_to(H, 1e9).unwrap();
    assert_eq!(
        scrolled.hadjustment().get_value(),
        scrolled.hadjustment().get_upper() - scrolled.hadjustment().get_page_size(),
        "External hides the bar but still scrolls"
    );
    scrolled
        .set_policies(ScrolledWindowPolicies {
            horizontal: ScrolledWindowPolicy::Never,
            vertical: ScrolledWindowPolicy::Always,
        })
        .unwrap();
    scrolled
        .widget()
        .size_allocate(rect(0, 0, 200, 150))
        .unwrap();
    let context = ScrolledWindowScrollContext::new(&scrolled).unwrap();
    assert!(
        matches!(
            context.scroll_delta(H, 1.0, Unit::Logical),
            Err(ScrolledWindowError::AxisUnavailable)
        ),
        "Never refuses scrolling"
    );
    assert!(matches!(
        context.scroll_delta(V, f64::INFINITY, Unit::Logical),
        Err(ScrolledWindowError::InvalidValue)
    ));
    scrolled.widget().destroy();
}

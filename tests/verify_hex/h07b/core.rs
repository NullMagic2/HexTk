//! Module: hex_toolkit.tests.verify_hex.h07b.core
//! Purpose: Verify handled-signal registry lifecycles, context recovery after a panicking task,
//! widget layout properties across destroy, the logical widget tree, kinetic motion, scroll
//! event controllers and Range forwarding across source replacement.
//! Created: 2026-11-24
//! Architecture: Each test drives one public service directly with recording callbacks and drop
//! marks; kinetic and scroll tests use explicit caller nanoseconds, so no clock is involved.

use crate::hex_h07_support::{Log, leaf};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::context::MainContext;
use hex_toolkit::kinetic_scroll::{
    KineticBounds, KineticEdge, KineticError, KineticParameters, KineticPhase, KineticScroll,
};
use hex_toolkit::range::{RangeAction, RangeChange, RangeModel, RangeTextDirection};
use hex_toolkit::scroll_event::{
    ScrollDirection, ScrollEvent, ScrollEventController, ScrollEventError, ScrollEventFlags,
    ScrollEventPhase, ScrollInput,
};
use hex_toolkit::signal::HandledSignal;
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_layout::{
    WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis,
    WidgetLayoutDirection, WidgetLayoutError, WidgetMargins,
};
use hex_toolkit::widget_tree::{WidgetTree, WidgetTreeChange, WidgetTreeError};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const MS: u64 = 1_000_000;

/// Pushes its label into the log when dropped, proving a capture was released.
struct DropMark(Log, &'static str);

impl Drop for DropMark {
    fn drop(&mut self) {
        self.0.push(format!("drop {}", self.1));
    }
}

#[test]
fn handled_signal_registries_release_captures_and_defer_handlers_added_mid_emission() {
    let signal: HandledSignal<u8> = HandledSignal::new();
    let log = Log::default();
    let late_ids = Rc::new(RefCell::new(Vec::new()));
    let (sink, registry, late) = (log.clone(), signal.clone(), late_ids.clone());
    let mark = DropMark(log.clone(), "first");
    let first = signal.connect(move |value| {
        let _keep = &mark;
        sink.push(format!("first{value}"));
        if late.borrow().is_empty() {
            let sink = sink.clone();
            let id = registry.connect(move |value| {
                sink.push(format!("late{value}"));
                true
            });
            late.borrow_mut().push(id);
        }
        false
    });
    let (sink, registry) = (log.clone(), signal.clone());
    let second_mark = DropMark(log.clone(), "second");
    let second = Rc::new(Cell::new(None));
    let own = second.clone();
    let id = signal.connect(move |value| {
        let _keep = &second_mark;
        sink.push(format!("second{value}"));
        // Disconnecting itself mid-emission is immediate and drops the capture afterwards.
        if *value == 2 {
            registry.disconnect(own.get().unwrap());
        }
        false
    });
    second.set(Some(id));
    let sink = log.clone();
    let after = signal.connect_after(move |value| {
        sink.push(format!("after{value}"));
        true
    });
    assert_eq!(signal.emit_handled(&1), Some(after));
    assert_eq!(
        log.take(),
        ["first1", "second1", "after1"],
        "a handler connected during emission waits for the next one"
    );
    let late = late_ids.borrow()[0];
    assert_eq!(
        signal.emit_handled(&2),
        Some(late),
        "the late handler now runs before the after phase and handles"
    );
    assert_eq!(
        log.take(),
        ["first2", "second2", "drop second", "late2"],
        "the self-disconnected capture is released once its call returns"
    );
    assert!(!signal.disconnect(id), "already disconnected");
    assert_eq!(signal.len(), 3);
    assert!(signal.set_blocked(late, true));
    assert_eq!(
        signal.emit_handled(&3),
        Some(after),
        "blocked handlers are skipped"
    );
    log.take();
    let other: HandledSignal<u8> = HandledSignal::new();
    let foreign = other.connect(|_| true);
    assert!(!signal.disconnect(foreign) && !signal.set_blocked(foreign, true));
    assert!(signal.disconnect(after));
    assert_eq!(signal.emit_handled(&4), None, "no handler returned true");
    assert_eq!(log.take(), ["first4"]);
    assert!(signal.disconnect(first));
    assert_eq!(log.take(), ["drop first"]);
    drop(signal);
    assert!(log.names().is_empty(), "late's capture holds no mark");
}

#[test]
fn a_panicking_task_does_not_strand_the_tasks_queued_behind_it() {
    let context = MainContext::new();
    let log = Log::default();
    let sink = log.clone();
    context.post(|| panic!("first task fails"));
    context.post(move || sink.push("second"));
    let sink = log.clone();
    context.post(move || sink.push("third"));
    let turn = context.clone();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| turn.iteration()));
    assert!(outcome.is_err(), "the panic reaches the iterating caller");
    assert_eq!(
        context.pending_tasks(),
        2,
        "only the failed task was removed"
    );
    assert!(
        context.has_ready_tasks(),
        "the queued tasks are still ready"
    );
    let report = context.iteration().unwrap();
    assert_eq!(report.completed, 2);
    assert_eq!(
        log.take(),
        ["second", "third"],
        "they run in their posted order"
    );
    assert_eq!(context.pending_tasks(), 0);
}

#[test]
fn widget_layout_properties_resolve_policies_and_survive_destroy_unchanged() {
    let widget = leaf("layout", 10, 10);
    widget
        .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Baseline)
        .unwrap();
    assert_eq!(
        widget.vertical_alignment(),
        WidgetAlignment::Fill,
        "legacy read"
    );
    assert_eq!(
        widget.vertical_alignment_with_baseline(),
        WidgetAlignment::Baseline
    );
    assert_eq!(
        widget.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Baseline),
        Err(WidgetLayoutError::InvalidAlignment)
    );
    widget
        .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End)
        .unwrap();
    widget.set_size_request(0, -1).unwrap();
    assert_eq!(
        (
            widget.size_request().width(),
            widget.size_request().height()
        ),
        (Some(1), None),
        "zero normalizes to one and -1 is unset"
    );
    assert_eq!(
        widget.set_size_request(30, -2),
        Err(WidgetLayoutError::InvalidSizeRequest)
    );
    assert_eq!(
        widget.size_request().as_signed(),
        (1, -1),
        "refusals are atomic"
    );
    widget
        .set_expand(WidgetLayoutAxis::Horizontal, false)
        .unwrap();
    let horizontal = widget
        .layout_properties()
        .expansion(WidgetLayoutAxis::Horizontal);
    assert!(horizontal.explicitly_set && !horizontal.requested);
    assert!(
        !horizontal.resolve(true),
        "an explicit false overrides children"
    );
    widget
        .set_expand_override(WidgetLayoutAxis::Horizontal, false)
        .unwrap();
    let horizontal = widget
        .layout_properties()
        .expansion(WidgetLayoutAxis::Horizontal);
    assert!(
        horizontal.resolve(true) && !horizontal.resolve(false),
        "children decide"
    );
    widget
        .set_margins(WidgetMargins {
            left: i16::MIN,
            right: i16::MAX,
            top: -3,
            bottom: 4,
        })
        .unwrap();
    widget
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    assert_eq!(
        (widget.margin_start(), widget.margin_end()),
        (i16::MAX, i16::MIN)
    );
    widget.set_margin_start(5).unwrap();
    assert_eq!(
        widget.margin_right(),
        5,
        "logical start is the right edge in RTL"
    );
    assert_eq!(widget.margin_left(), i16::MIN);
    let properties = widget.layout_properties();
    // Signed request adjustment adds left + right = -32768 + 5.
    assert_eq!(
        properties
            .adjust_size_request(
                WidgetLayoutAxis::Horizontal,
                WidgetAxisSize {
                    minimum: 0,
                    natural: 40
                }
            )
            .unwrap(),
        WidgetAxisSize {
            minimum: 1 - 32763,
            natural: 40 - 32763
        },
        "the explicit minimum raises 0 to 1 before the margins"
    );
    assert_eq!(
        properties.adjust_size_request(
            WidgetLayoutAxis::Vertical,
            WidgetAxisSize {
                minimum: i32::MAX,
                natural: i32::MAX
            }
        ),
        Err(WidgetLayoutError::ArithmeticOverflow)
    );
    widget
        .set_margins(WidgetMargins {
            left: 2,
            right: 6,
            top: 3,
            bottom: 1,
        })
        .unwrap();
    let properties = widget.layout_properties();
    let allocation = WidgetAxisAllocation {
        request: WidgetAxisSize {
            minimum: 18,
            natural: 28,
        },
        position: 10,
        size: 108,
    };
    assert_eq!(
        properties
            .adjust_size_allocation(
                WidgetLayoutAxis::Horizontal,
                WidgetLayoutDirection::RightToLeft,
                allocation
            )
            .unwrap(),
        WidgetAxisAllocation {
            request: WidgetAxisSize {
                minimum: 10,
                natural: 20
            },
            position: 12,
            size: 20
        },
        "End in RTL behaves as Start: margins removed, natural width at the left"
    );
    assert_eq!(
        properties
            .adjust_size_allocation(
                WidgetLayoutAxis::Horizontal,
                WidgetLayoutDirection::LeftToRight,
                allocation
            )
            .unwrap()
            .position,
        12 + 100 - 20
    );
    assert_eq!(
        properties
            .adjust_baseline_request(WidgetBaselines {
                minimum: 7,
                natural: -1
            })
            .unwrap(),
        WidgetBaselines {
            minimum: 10,
            natural: 2
        },
        "the top margin is added to raw values, even the -1 sentinel"
    );
    assert_eq!(properties.adjust_baseline_allocation(9).unwrap(), 6);
    assert_eq!(properties.adjust_baseline_allocation(-1).unwrap(), -1);
    widget.set_size_request(-1, 12).unwrap();
    assert_eq!(
        widget
            .layout_properties()
            .adjust_baseline_request(WidgetBaselines {
                minimum: 7,
                natural: 7
            })
            .unwrap(),
        WidgetBaselines {
            minimum: -1,
            natural: -1
        },
        "an explicit height suppresses baselines"
    );
    let before = widget.layout_properties();
    widget.destroy();
    let destroyed = Err(WidgetLayoutError::Widget(WidgetError::Destroyed));
    for (got, member) in [
        (
            widget.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Start),
            "set_alignment",
        ),
        (widget.set_size_request(5, 5), "set_size_request"),
        (
            widget.set_expand(WidgetLayoutAxis::Vertical, true),
            "set_expand",
        ),
        (
            widget.set_expand_override(WidgetLayoutAxis::Horizontal, true),
            "set_expand_override",
        ),
        (widget.set_margins(WidgetMargins::default()), "set_margins"),
        (widget.set_margin_start(1), "set_margin_start"),
        (widget.set_margin_top(1), "set_margin_top"),
    ] {
        assert_eq!(got, destroyed, "{member} after destroy");
    }
    assert_eq!(
        widget.layout_properties(),
        before,
        "destroyed widgets keep their last state"
    );
}

#[test]
fn widget_trees_keep_removed_bodies_and_refuse_destroyed_nodes_without_consuming_ids() {
    let tree = WidgetTree::new();
    let log = Log::default();
    let sink = log.clone();
    tree.connect_changed(move |change| {
        sink.push(match change {
            WidgetTreeChange::Inserted {
                revision, position, ..
            } => format!("r{revision} inserted @{position}"),
            WidgetTreeChange::Reparented {
                revision,
                previous_position,
                position,
                ..
            } => {
                format!("r{revision} reparented {previous_position}->{position}")
            }
            WidgetTreeChange::Removed { revision, nodes } => {
                let alive: Vec<bool> = nodes
                    .iter()
                    .map(|node| !node.widget.is_destroyed())
                    .collect();
                format!("r{revision} removed {alive:?}")
            }
        })
    });
    let (root_widget, child_widget, other_widget) =
        (leaf("root", 1, 1), leaf("child", 1, 1), leaf("other", 1, 1));
    let root = tree.insert(root_widget.clone(), None, 0).unwrap();
    let child = tree.insert(child_widget.clone(), Some(root), 0).unwrap();
    let other = tree.insert(other_widget.clone(), None, 1).unwrap();
    assert_eq!(tree.is_effectively_visible(child), Ok(true));
    root_widget.set_sensitive(false).unwrap();
    assert_eq!(
        tree.is_effectively_sensitive(child),
        Ok(false),
        "an insensitive ancestor"
    );
    assert_eq!(
        tree.is_effectively_visible(child),
        Ok(true),
        "visibility is separate"
    );
    root_widget.set_sensitive(true).unwrap();
    root_widget.destroy();
    assert_eq!(
        tree.is_effectively_visible(child),
        Ok(false),
        "a destroyed ancestor"
    );
    assert_eq!(tree.is_effectively_sensitive(child), Ok(false));
    let revision = tree.revision();
    assert_eq!(
        tree.reparent(other, Some(root), 0),
        Err(WidgetTreeError::Destroyed)
    );
    assert_eq!(
        tree.reparent(root, None, 1),
        Err(WidgetTreeError::Destroyed)
    );
    assert_eq!(
        tree.insert(leaf("x", 1, 1), Some(root), 0),
        Err(WidgetTreeError::Destroyed)
    );
    let dead = leaf("dead", 1, 1);
    dead.destroy();
    assert_eq!(tree.insert(dead, None, 0), Err(WidgetTreeError::Destroyed));
    assert_eq!(
        tree.insert(leaf("far", 1, 1), None, 3),
        Err(WidgetTreeError::InvalidPosition)
    );
    let foreign = WidgetTree::new().insert(leaf("f", 1, 1), None, 0).unwrap();
    assert_eq!(
        tree.reparent(foreign, None, 0),
        Err(WidgetTreeError::ForeignNode)
    );
    assert_eq!(
        tree.reparent(child, Some(child), 0),
        Err(WidgetTreeError::Cycle),
        "a node cannot become its own parent"
    );
    assert_eq!(tree.revision(), revision, "refusals commit nothing");
    assert_eq!(
        tree.snapshot(root).unwrap().children,
        [child],
        "destroyed nodes stay readable"
    );
    tree.reparent(child, None, 0).unwrap();
    assert_eq!(tree.roots(), [child, root, other]);
    let next = tree.insert(leaf("next", 1, 1), None, 3).unwrap();
    assert_eq!(tree.roots().last(), Some(&next));
    tree.remove_subtree(root).unwrap();
    assert_eq!(
        tree.snapshot(root).err(),
        Some(WidgetTreeError::MissingNode)
    );
    tree.remove_subtree(child).unwrap();
    assert_eq!(
        log.take(),
        [
            "r1 inserted @0",
            "r2 inserted @0",
            "r3 inserted @1",
            "r4 reparented 0->0",
            "r5 inserted @3",
            "r6 removed [false]",
            "r7 removed [true]"
        ]
    );
    assert!(
        !child_widget.is_destroyed(),
        "removal does not destroy the body"
    );
    assert_eq!(tree.len(), 2);
    let weak = tree.downgrade();
    drop(tree);
    assert!(weak.upgrade().is_none());
    assert!(
        !other_widget.is_destroyed(),
        "dropping the tree destroys nothing"
    );
}

#[test]
fn kinetic_motion_snapshots_are_independent_and_rejected_steps_change_nothing() {
    let bounds = KineticBounds::new(0.0, 1000.0).unwrap();
    let parameters = KineticParameters::new(4.0, 20.0, 50.0, 0.5, 0.5).unwrap();
    let mut motion = KineticScroll::new(bounds, parameters, 100.0, 400.0, 0).unwrap();
    assert_eq!(motion.phase(), KineticPhase::Decelerating);
    let snapshot = motion;
    motion.advance_to(250 * MS).unwrap();
    // x(t) = x0 + v0 (1 - e^(-ft)) / f with f = 4.
    let expected = 100.0 + 400.0 * (1.0 - (-1.0f64).exp()) / 4.0;
    assert!(
        (motion.position() - expected).abs() < 1e-9,
        "{}",
        motion.position()
    );
    assert_eq!(
        (snapshot.position(), snapshot.timestamp_ns()),
        (100.0, 0),
        "the copy is independent"
    );
    let before = (
        motion.position(),
        motion.velocity(),
        motion.timestamp_ns(),
        motion.phase(),
    );
    assert_eq!(
        motion.advance_to(100 * MS),
        Err(KineticError::TimeWentBackwards)
    );
    assert_eq!(motion.stop(0), Err(KineticError::TimeWentBackwards));
    assert_eq!(
        motion.restart(f64::NAN, 0.0, 300 * MS),
        Err(KineticError::NonFinite)
    );
    assert_eq!(
        motion.restart(2000.0, 0.0, 300 * MS),
        Err(KineticError::InvalidMotion)
    );
    assert_eq!(
        motion.resize(
            KineticBounds::new(0.0, f64::from(i32::MAX)).unwrap(),
            300 * MS
        ),
        Err(KineticError::InvalidBounds),
        "the overshoot band would leave the coordinate domain"
    );
    assert_eq!(
        (
            motion.position(),
            motion.velocity(),
            motion.timestamp_ns(),
            motion.phase()
        ),
        before,
        "rejected operations keep the whole state"
    );
    // A resize below the current position starts an edge return from inside the band.
    motion
        .resize(KineticBounds::new(0.0, 150.0).unwrap(), 250 * MS)
        .unwrap();
    assert_eq!(motion.phase(), KineticPhase::Returning(KineticEdge::Upper));
    assert_eq!(motion.position(), before.0, "fractional history is kept");
    assert_eq!(motion.clamped_position(), 150.0);
    motion.advance_to(5_000 * MS).unwrap();
    assert_eq!(
        (motion.phase(), motion.position(), motion.velocity()),
        (KineticPhase::Finished, 150.0, 0.0)
    );
    motion.advance_to(6_000 * MS).unwrap();
    assert_eq!(
        (motion.position(), motion.timestamp_ns()),
        (150.0, 6_000 * MS),
        "finished ticks only advance time"
    );
    motion.restart(-20.0, 0.0, 6_000 * MS).unwrap();
    assert_eq!(motion.phase(), KineticPhase::Returning(KineticEdge::Lower));
    motion.stop(6_001 * MS).unwrap();
    assert_eq!(
        (motion.position(), motion.phase()),
        (0.0, KineticPhase::Finished),
        "stop clamps without evolving"
    );
    motion.restart(10.0, 0.25, 6_002 * MS).unwrap();
    assert_eq!(
        (motion.phase(), motion.velocity()),
        (KineticPhase::Finished, 0.0),
        "slow motion finishes at once"
    );
}

#[test]
fn kinetic_overshoot_caps_absorb_outward_velocity_and_zero_width_stops_at_the_edge() {
    let bounds = KineticBounds::new(0.0, 100.0).unwrap();
    let capped = KineticParameters::new(4.0, 20.0, 10.0, 0.01, 0.01).unwrap();
    let mut motion = KineticScroll::new(bounds, capped, 100.0, 5_000.0, 0).unwrap();
    assert_eq!(
        motion.phase(),
        KineticPhase::Decelerating,
        "on the edge, moving outward"
    );
    motion.advance_to(MS).unwrap();
    assert_eq!(motion.phase(), KineticPhase::Returning(KineticEdge::Upper));
    motion.advance_to(100 * MS).unwrap();
    assert!(
        motion.position() <= 110.0 + 1e-9,
        "the cap bounds the overshoot: {}",
        motion.position()
    );
    motion.advance_to(3_000 * MS).unwrap();
    assert_eq!(
        (motion.position(), motion.phase()),
        (100.0, KineticPhase::Finished)
    );
    let zero = KineticParameters::new(4.0, 20.0, 0.0, 0.01, 0.01).unwrap();
    let mut motion = KineticScroll::new(bounds, zero, 90.0, 5_000.0, 0).unwrap();
    motion.advance_to(500 * MS).unwrap();
    assert_eq!(
        (motion.position(), motion.velocity(), motion.phase()),
        (100.0, 0.0, KineticPhase::Finished),
        "zero width stops exactly at the edge"
    );
    assert_eq!(
        KineticScroll::new(bounds, zero, 100.5, 0.0, 0).err(),
        Some(KineticError::InvalidMotion),
        "no overshoot band to start in"
    );
    assert_eq!(
        KineticParameters::new(4.0, 20.0, -1.0, 0.01, 0.01),
        Err(KineticError::InvalidParameters)
    );
    let collapsed = KineticBounds::new(5.0, 5.0).unwrap();
    let mut fixed = KineticScroll::new(collapsed, capped, 5.0, 0.0, 0).unwrap();
    fixed.advance_to(MS).unwrap();
    assert_eq!(
        (fixed.position(), fixed.phase()),
        (5.0, KineticPhase::Finished)
    );
}

fn smooth(dx: f64, dy: f64, stop: bool, ms: u64) -> ScrollEvent {
    ScrollEvent {
        input: ScrollInput::Smooth {
            dx,
            dy,
            sequence_capable: true,
            stop,
        },
        timestamp_ns: ms * MS,
    }
}

#[test]
fn scroll_controllers_keep_fractions_across_flag_changes_and_stop_with_their_widget() {
    let widget = leaf("scrolled", 10, 10);
    let flags = ScrollEventFlags::VERTICAL | ScrollEventFlags::DISCRETE | ScrollEventFlags::KINETIC;
    let controller = ScrollEventController::new(&widget, flags).unwrap();
    let log = Log::default();
    let sink = log.clone();
    controller.connect_begin(move || sink.push("begin"));
    let sink = log.clone();
    controller.connect_scroll(move |delta| sink.push(format!("scroll {} {}", delta.dx, delta.dy)));
    let sink = log.clone();
    controller.connect_end(move || sink.push("end"));
    let sink = log.clone();
    controller.connect_decelerate(move |velocity| {
        sink.push(format!("decelerate {:.1}", velocity.velocity_y))
    });
    assert_eq!(controller.handle(smooth(3.0, 0.6, false, 0)), Ok(true));
    assert_eq!(controller.phase(), ScrollEventPhase::Active);
    controller.set_flags(ScrollEventFlags::VERTICAL | ScrollEventFlags::KINETIC);
    controller.set_flags(flags);
    controller.handle(smooth(0.0, 0.7, false, 50)).unwrap();
    controller.handle(smooth(0.0, -2.9, false, 100)).unwrap();
    assert_eq!(
        log.take(),
        ["begin", "scroll 0 1", "scroll 0 -2"],
        "the 0.6 fraction survived the flag change; horizontal motion is masked"
    );
    controller.reset();
    assert_eq!(controller.phase(), ScrollEventPhase::Idle);
    controller.handle(smooth(0.0, 1.2, false, 100)).unwrap();
    assert_eq!(
        log.take(),
        ["begin", "scroll 0 1"],
        "reset cleared the -0.6 remainder (else 0.6 gives no step) without an end"
    );
    assert_eq!(
        controller.handle(smooth(0.0, 1.0, false, 99)),
        Err(ScrollEventError::TimeWentBackwards),
        "reset keeps the last timestamp"
    );
    assert_eq!(
        controller.handle(smooth(f64::NAN, 0.0, false, 120)),
        Err(ScrollEventError::InvalidDelta)
    );
    controller.handle(smooth(0.0, 1.5, false, 125)).unwrap();
    controller.handle(smooth(0.0, 0.0, true, 150)).unwrap();
    assert_eq!(
        log.take(),
        ["scroll 0 1", "end", "decelerate 40.0"],
        "two whole steps over the 50 ms history give 40 units per second"
    );
    let discrete = ScrollEvent {
        input: ScrollInput::Discrete(ScrollDirection::Up),
        timestamp_ns: 160 * MS,
    };
    controller.handle(discrete).unwrap();
    assert_eq!(
        log.take(),
        ["scroll 0 -1"],
        "wheel steps neither begin nor end a sequence"
    );
    controller.set_flags(ScrollEventFlags::HORIZONTAL);
    assert_eq!(controller.handle(discrete), Ok(true));
    assert!(
        log.names().is_empty(),
        "a masked axis delivers nothing but stays enabled"
    );
    controller.set_flags(ScrollEventFlags::NONE);
    assert_eq!(controller.handle(discrete), Ok(false), "no axis: ignored");
    assert_eq!(
        ScrollEventFlags::from_bits(0x10),
        Err(ScrollEventError::InvalidFlags)
    );
    controller.set_flags(flags);
    widget.destroy();
    assert_eq!(
        controller.handle(discrete),
        Err(ScrollEventError::Widget(WidgetError::Destroyed))
    );
    let weak = controller.downgrade();
    let widget = leaf("gone", 10, 10);
    let orphan = ScrollEventController::new(&widget, flags).unwrap();
    drop(widget);
    assert_eq!(
        orphan.handle(discrete),
        Err(ScrollEventError::TargetDropped)
    );
    assert!(
        orphan.widget().is_none(),
        "controllers hold their widget weakly"
    );
    drop(controller);
    assert!(weak.upgrade().is_none());
    let dead = leaf("dead", 1, 1);
    dead.destroy();
    assert_eq!(
        ScrollEventController::new(&dead, flags).err(),
        Some(ScrollEventError::Widget(WidgetError::Destroyed))
    );
}

#[test]
fn scroll_consumers_stop_at_the_first_true_and_reentrant_resets_skip_later_stages() {
    let widget = leaf("consumer", 10, 10);
    let controller = ScrollEventController::new(
        &widget,
        ScrollEventFlags::BOTH_AXES | ScrollEventFlags::KINETIC,
    )
    .unwrap();
    let log = Log::default();
    let sink = log.clone();
    let first = controller.connect_consumer(move |delta| {
        sink.push(format!("consumer1 {}", delta.dy));
        delta.dy > 0.0
    });
    let sink = log.clone();
    controller.connect_consumer(move |_| {
        sink.push("consumer2");
        true
    });
    let sink = log.clone();
    controller.connect_end(move || sink.push("end"));
    let sink = log.clone();
    controller.connect_decelerate(move |_| sink.push("decelerate"));
    let (sink, weak) = (log.clone(), controller.downgrade());
    controller.connect_scroll(move |delta| {
        sink.push(format!("scroll {}", delta.dy));
        let controller = weak.upgrade().unwrap();
        if delta.dy < -5.0 {
            controller.reset();
        }
        if delta.dy == 7.0 {
            // A nested event commits before the outer stages continue.
            controller.handle(smooth(0.0, 1.0, false, 20)).unwrap();
        }
    });
    assert_eq!(controller.handle(smooth(0.0, 2.0, false, 0)), Ok(true));
    assert_eq!(
        log.take(),
        ["scroll 2", "consumer1 2"],
        "a true consumer stops the chain"
    );
    assert_eq!(
        controller.handle(smooth(0.0, -1.0, false, 10)),
        Ok(true),
        "the handled result is unchanged"
    );
    assert_eq!(log.take(), ["scroll -1", "consumer1 -1", "consumer2"]);
    controller.handle(smooth(0.0, 7.0, false, 15)).unwrap();
    assert_eq!(
        log.take(),
        ["scroll 7", "scroll 1", "consumer1 1", "consumer1 7"],
        "the nested event is delivered inside the outer scroll stage"
    );
    controller.handle(smooth(0.0, -9.0, true, 30)).unwrap();
    assert_eq!(
        log.take(),
        ["scroll -9", "consumer1 -9", "consumer2"],
        "a reset from the scroll stage suppresses end and deceleration"
    );
    assert_eq!(controller.phase(), ScrollEventPhase::Idle);
    assert!(controller.disconnect_consumer(first));
    assert!(!controller.disconnect_consumer(first));
    controller.handle(smooth(0.0, 3.0, false, 40)).unwrap();
    controller.handle(smooth(0.0, 0.0, true, 50)).unwrap();
    assert_eq!(log.take(), ["scroll 3", "consumer2", "end", "decelerate"]);
}

#[test]
fn ranges_move_their_replacement_adjustment_and_keep_direction_policy() {
    let first = Adjustment::new(50.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
    let model = RangeModel::new(first.clone(), BoxOrientation::Horizontal);
    model.set_flippable(true);
    model.set_text_direction(RangeTextDirection::RightToLeft);
    assert!(model.snapshot().effective_inverted);
    let log = Log::default();
    let sink = log.clone();
    model.connect_value_changed(move |snapshot| {
        sink.push(format!("value {}", snapshot.adjustment.value))
    });
    let sink = log.clone();
    model.connect_changed(move |change| {
        if let RangeChange::AdjustmentReplaced(snapshot) = change {
            sink.push(format!("replaced inverted {}", snapshot.effective_inverted));
        }
    });
    let second = Adjustment::new(5.0, 0.0, 20.0, 2.0, 4.0, 0.0).unwrap();
    model.set_adjustment(second.clone());
    model.apply(RangeAction::StepRight).unwrap();
    assert_eq!(
        second.snapshot().value,
        3.0,
        "flipped RTL steps right toward lower values"
    );
    assert_eq!(
        first.snapshot().value,
        50.0,
        "the replaced source is untouched"
    );
    model.apply(RangeAction::PageForward).unwrap();
    assert_eq!(model.get_value(), 7.0);
    first.set_value(60.0).unwrap();
    model.apply(RangeAction::End).unwrap();
    assert_eq!(
        log.take(),
        ["replaced inverted true", "value 3", "value 7", "value 20"],
        "only the current source forwards values"
    );
    let weak = model.downgrade();
    drop(model);
    assert!(weak.upgrade().is_none());
    second.set_value(1.0).unwrap();
    assert!(log.names().is_empty(), "a dropped range forwards nothing");
    assert_eq!(
        second.snapshot().value,
        1.0,
        "the adjustment outlives the range"
    );
}

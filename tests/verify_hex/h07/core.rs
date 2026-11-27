//! Module: hex_toolkit.tests.verify_hex.h07.core
//! Purpose: Verify the shared signal registry, the local main context, pixel geometry, the
//! stateless box layout, adjustment increments and the Range numeric pipeline.
//! Created: 2026-11-18
//! Architecture: Each test drives one public service directly: signals and contexts with
//! recording callbacks and drop guards, a cross-thread waker for context wakes, and RangeModel
//! over shared Adjustments with explicit actions; no widgets or displays are involved.

use crate::hex_h07_support::Log;
use hex_toolkit::adjustment::{Adjustment, AdjustmentError};
use hex_toolkit::box_layout::{BoxChild, BoxLayout, BoxLayoutError, BoxOrientation};
use hex_toolkit::context::{ContextError, MainContext};
use hex_toolkit::geometry::{GdkRectangle, GeometryError, PixelDimensions, PixelRect};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::range::{RangeAction, RangeChange, RangeError, RangeModel, RangeTextDirection};
use hex_toolkit::signal::{HandledSignal, Signal};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

/// Pushes its label into the log when dropped, proving a capture or future was released.
struct DropMark(Log, &'static str);

impl Drop for DropMark {
    fn drop(&mut self) {
        self.0.push(format!("drop {}", self.1));
    }
}

#[test]
fn signal_handlers_run_in_order_block_and_release_their_captures() {
    let signal: Signal<i32> = Signal::new();
    let log = Log::default();
    let mut ids = Vec::new();
    for name in ["a", "b", "c"] {
        let (sink, mark) = (log.clone(), DropMark(log.clone(), name));
        ids.push(signal.connect(move |value| {
            let _ = &mark;
            sink.push(format!("{name}{value}"));
        }));
    }
    let after_sink = log.clone();
    signal.connect_after(move |value| after_sink.push(format!("after{value}")));
    signal.emit(&1);
    assert_eq!(log.take(), ["a1", "b1", "c1", "after1"]);
    assert!(signal.set_blocked(ids[1], true));
    signal.emit(&2);
    assert_eq!(log.take(), ["a2", "c2", "after2"], "blocked b is skipped");
    assert!(signal.set_blocked(ids[1], false));
    assert!(signal.disconnect(ids[0]));
    assert_eq!(
        log.take(),
        ["drop a"],
        "disconnection releases the capture at once"
    );
    assert!(
        !signal.disconnect(ids[0]),
        "a second disconnect finds nothing"
    );
    assert!(
        !signal.set_blocked(ids[0], true),
        "blocking a gone handler fails"
    );
    signal.emit(&3);
    assert_eq!(log.take(), ["b3", "c3", "after3"]);
    assert_eq!(signal.len(), 3);
    let other: Signal<i32> = Signal::new();
    assert!(
        !other.disconnect(ids[1]),
        "a foreign registry rejects the id"
    );
    let clone = signal.clone();
    drop(signal);
    clone.emit(&4);
    assert_eq!(
        log.take(),
        ["b4", "c4", "after4"],
        "clones share the registry"
    );
    drop(clone);
    let mut dropped = log.take();
    dropped.sort();
    assert_eq!(
        dropped,
        ["drop b", "drop c"],
        "the last owner releases every capture"
    );
}

#[test]
fn signal_emission_snapshots_membership_and_allows_reentry() {
    let signal: Signal<u32> = Signal::new();
    let log = Log::default();
    let late_id = Rc::new(Cell::new(None));
    let (sink, weak_signal, late) = (log.clone(), signal.clone(), late_id.clone());
    let added = Rc::new(Cell::new(false));
    let added_flag = added.clone();
    signal.connect(move |depth| {
        sink.push(format!("first{depth}"));
        if !added_flag.replace(true) {
            let late_sink = sink.clone();
            weak_signal.connect(move |depth| late_sink.push(format!("late{depth}")));
        }
        if *depth == 0 {
            // Reentrant emission: the registry is not borrowed while user code runs.
            weak_signal.emit(&1);
        }
    });
    let (sink, remover) = (log.clone(), signal.clone());
    signal.connect(move |depth| {
        sink.push(format!("second{depth}"));
        if let Some(id) = late.get() {
            remover.disconnect(id);
        }
    });
    let sink = log.clone();
    let third = signal.connect(move |depth| sink.push(format!("third{depth}")));
    late_id.set(Some(third));
    signal.emit(&0);
    assert_eq!(
        log.take(),
        ["first0", "first1", "second1", "late1", "second0"],
        "the nested emission saw the new handler; the outer snapshot did not, and third was \
         removed by the nested second handler before the outer delivery reached it"
    );
    signal.emit(&2);
    assert_eq!(log.take(), ["first2", "second2", "late2"]);
}

#[test]
fn a_panicking_handler_unwinds_and_leaves_the_registry_usable() {
    let signal: Signal<()> = Signal::new();
    let log = Log::default();
    let armed = Rc::new(Cell::new(true));
    let (sink, trigger) = (log.clone(), armed.clone());
    signal.connect(move |_| {
        sink.push("first");
        if trigger.get() {
            panic!("handler failure");
        }
    });
    let sink = log.clone();
    signal.connect(move |_| sink.push("second"));
    let emitter = signal.clone();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| emitter.emit(&())));
    assert!(outcome.is_err(), "the panic reaches the emitter");
    assert_eq!(log.take(), ["first"]);
    armed.set(false);
    signal.emit(&());
    assert_eq!(
        log.take(),
        ["first", "second"],
        "no borrow stays held after the unwind"
    );
    assert_eq!(signal.len(), 2);
}

#[test]
fn handled_signals_stop_at_the_first_true_and_recursive_emissions_are_independent() {
    let signal: HandledSignal<u8> = HandledSignal::new();
    let log = Log::default();
    let (sink, inner) = (log.clone(), signal.clone());
    let first = signal.connect(move |value| {
        sink.push(format!("first{value}"));
        if *value == 1 {
            let handled = inner.emit_handled(&2);
            sink.push(format!("nested handled {}", handled.is_some()));
        }
        false
    });
    let sink = log.clone();
    let second = signal.connect(move |value| {
        sink.push(format!("second{value}"));
        *value == 2
    });
    let sink = log.clone();
    signal.connect(move |value| {
        sink.push(format!("third{value}"));
        true
    });
    let handled = signal.emit_handled(&1);
    assert_eq!(
        log.take(),
        [
            "first1",
            "first2",
            "second2",
            "nested handled true",
            "second1",
            "third1"
        ]
    );
    assert!(handled.is_some() && handled != Some(first) && handled != Some(second));
    assert_eq!(
        signal.emit_handled(&2),
        Some(second),
        "second stops value 2"
    );
    log.take();
    signal.emit_all(&2);
    assert_eq!(
        log.take(),
        ["first2", "second2", "third2"],
        "emit_all ignores results"
    );
    assert!(signal.set_blocked(second, true));
    assert_ne!(signal.emit_handled(&2), Some(second));
    assert!(signal.disconnect(first));
}

#[test]
fn posted_callbacks_run_on_a_later_turn_and_each_ready_task_polls_once() {
    let context = MainContext::new();
    let log = Log::default();
    let sink = log.clone();
    context.post(move || sink.push("posted"));
    assert_eq!(log.len(), 0, "post never runs inline");
    assert_eq!(context.pending_tasks(), 1);
    // A task that wakes itself on every poll is polled once per turn, not in a loop.
    let polls = Rc::new(Cell::new(0));
    let counter = polls.clone();
    context.spawn_local(std::future::poll_fn(move |task: &mut Context<'_>| {
        counter.set(counter.get() + 1);
        task.waker().wake_by_ref();
        if counter.get() == 3 {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }));
    let report = context.iteration().unwrap();
    assert_eq!((report.polled, report.completed), (2, 1));
    assert_eq!(log.names(), ["posted"]);
    assert_eq!(polls.get(), 1, "the self-wake waits for the next turn");
    assert!(context.has_ready_tasks());
    context.iteration().unwrap();
    assert_eq!(polls.get(), 2);
    let report = context.iteration().unwrap();
    assert_eq!((report.polled, report.completed), (1, 1));
    assert_eq!(context.pending_tasks(), 0);
    let report = context.iteration().unwrap();
    assert_eq!(
        (report.polled, report.completed),
        (0, 0),
        "an idle turn polls nothing"
    );
}

#[test]
fn nested_iteration_is_rejected_unless_requested_and_cancel_releases_futures() {
    let context = MainContext::new();
    let log = Log::default();
    let (sink, inner) = (log.clone(), context.clone());
    context.post(move || {
        sink.push(format!("plain {:?}", inner.iteration().err()));
        sink.push(format!("nested ok {}", inner.nested_iteration().is_ok()));
    });
    context.iteration().unwrap();
    assert_eq!(
        log.take(),
        [
            format!("plain {:?}", Some(ContextError::ReentrantIteration)),
            "nested ok true".to_owned()
        ]
    );
    // Cancelling a queued task drops its future before it ever runs.
    let mark = DropMark(log.clone(), "future");
    let sink = log.clone();
    let id = context.spawn_local(async move {
        let _keep = mark;
        sink.push("ran");
    });
    assert!(context.cancel(id));
    assert_eq!(log.take(), ["drop future"]);
    assert!(!context.cancel(id), "a second cancel finds nothing");
    let other = MainContext::new();
    let foreign = other.post(|| {});
    assert!(!context.cancel(foreign), "a foreign task id is refused");
    context.iteration().unwrap();
    assert_eq!(log.len(), 0, "the cancelled task never runs");
    // A task cancelling itself while it polls retires once its poll returns.
    let slot = Rc::new(Cell::new(None));
    let (own, canceller, sink) = (slot.clone(), context.clone(), log.clone());
    let mark = DropMark(log.clone(), "self");
    let id = context.spawn_local(std::future::poll_fn(move |_task: &mut Context<'_>| {
        let _ = &mark;
        sink.push(format!("cancel {}", canceller.cancel(own.get().unwrap())));
        Poll::<()>::Pending
    }));
    slot.set(Some(id));
    context.iteration().unwrap();
    assert_eq!(log.take(), ["cancel true", "drop self"]);
    assert_eq!(context.pending_tasks(), 0);
}

#[test]
fn a_panicking_task_unwinds_and_is_removed_from_the_context() {
    let context = MainContext::new();
    let log = Log::default();
    let mark = DropMark(log.clone(), "panicking");
    context.post(move || {
        let _keep = mark;
        panic!("task failure");
    });
    let sink = log.clone();
    let turn = context.clone();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| turn.iteration()));
    assert!(outcome.is_err(), "the panic reaches the iterating caller");
    assert_eq!(log.take(), ["drop panicking"], "its future was dropped");
    assert_eq!(context.pending_tasks(), 0);
    context.post(move || sink.push("later"));
    let report = context.iteration().unwrap();
    assert_eq!(
        report.completed, 1,
        "the context iterates again after the unwind"
    );
    assert_eq!(log.names(), ["later"]);
}

/// Ready on its second poll; stores its waker for another thread.
struct Parked {
    waker: Arc<Mutex<Option<Waker>>>,
    polls: Rc<Cell<u32>>,
}

impl Future for Parked {
    type Output = ();

    fn poll(self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<()> {
        self.polls.set(self.polls.get() + 1);
        if self.polls.get() > 1 {
            return Poll::Ready(());
        }
        *self.waker.lock().unwrap() = Some(task.waker().clone());
        Poll::Pending
    }
}

#[test]
fn wakers_from_other_threads_queue_tasks_for_the_owner_thread() {
    let context = MainContext::new();
    let waker = Arc::new(Mutex::new(None));
    let polls = Rc::new(Cell::new(0));
    context.spawn_local(Parked {
        waker: waker.clone(),
        polls: polls.clone(),
    });
    context.iteration().unwrap();
    assert_eq!(polls.get(), 1);
    assert!(!context.has_ready_tasks(), "a parked task is not ready");
    let remote = waker.lock().unwrap().take().unwrap();
    std::thread::spawn(move || {
        remote.wake_by_ref();
        remote.wake();
    })
    .join()
    .unwrap();
    assert_eq!(polls.get(), 1, "the other thread never polls");
    assert!(context.has_ready_tasks());
    let report = context.iteration().unwrap();
    assert_eq!(
        (report.polled, report.completed),
        (1, 1),
        "two wakes queue one poll"
    );
    assert_eq!(context.iteration().unwrap().polled, 0);
}

#[test]
fn pixel_dimensions_and_rectangles_check_bounds_translation_and_intersection() {
    assert_eq!(
        PixelDimensions::new(0, 5),
        Err(GeometryError::EmptyDimensions)
    );
    assert_eq!(
        PixelDimensions::new(16_385, 1),
        Err(GeometryError::DimensionTooLarge)
    );
    let dimensions = PixelDimensions::new(16_384, 3).unwrap();
    let copy = dimensions;
    assert_eq!(copy.pixel_count(), 49_152);
    assert_eq!(
        dimensions.bounds(),
        PixelRect::new(0, 0, 16_384, 3).unwrap()
    );
    let a = PixelRect::new(-5, 10, 20, 10).unwrap();
    let b = PixelRect::new(10, 15, 10, 10).unwrap();
    let both = a.intersection(b).unwrap();
    assert_eq!(
        (both.x(), both.y(), both.width(), both.height()),
        (10, 15, 5, 5)
    );
    let touching = PixelRect::new(15, 10, 5, 5).unwrap();
    assert_eq!(
        a.intersection(touching),
        None,
        "half-open edges do not touch"
    );
    assert!(PixelRect::new(0, 0, 0, 7).unwrap().is_empty());
    assert_eq!(
        PixelRect::new(i64::MAX, 0, 1, 1),
        Err(GeometryError::CoordinateOverflow)
    );
    let moved = a.translated(5, -10).unwrap();
    assert_eq!(
        (moved.x(), moved.y(), moved.right(), moved.bottom()),
        (0, 0, 20, 10)
    );
    assert_eq!(
        a.translated(i64::MAX, 0),
        Err(GeometryError::CoordinateOverflow)
    );
    assert_eq!(a.x(), -5, "a refused translation leaves the original value");
    let wide = GdkRectangle {
        x: i32::MIN,
        y: 0,
        width: i32::MAX,
        height: 1,
    };
    let far = GdkRectangle {
        x: i32::MAX - 1,
        y: 0,
        width: 1,
        height: 1,
    };
    assert_eq!(wide.union(&far), Err(GeometryError::CoordinateOverflow));
    let mut destination = far;
    assert!(!wide.intersect_into(&far, &mut destination).unwrap());
    assert_eq!((destination.width, destination.height), (0, 0));
}

fn request(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn child(width: (u32, u32), padding: u32, visible: bool, expand: bool, fill: bool) -> BoxChild {
    BoxChild::new(
        request(width.0, width.1),
        request(8, 12),
        padding,
        visible,
        expand,
        fill,
    )
    .unwrap()
}

#[test]
fn stateless_box_layout_measures_grows_naturally_and_shares_expansion() {
    let layout = BoxLayout::new(BoxOrientation::Horizontal, 4, 2, false).unwrap();
    let children = [
        child((10, 20), 1, true, false, true),
        child((30, 30), 0, false, true, true),
        child((5, 15), 0, true, true, false),
        child((10, 10), 0, true, true, true),
    ];
    let measured = layout.measure(&children).unwrap();
    assert_eq!(
        (measured.horizontal.minimum(), measured.horizontal.natural()),
        (2 * 2 + 12 + 5 + 10 + 2 * 4, 2 * 2 + 22 + 15 + 10 + 2 * 4),
        "visible requests, padding, spacing between visible children and the outer inset"
    );
    assert_eq!(
        (measured.vertical.minimum(), measured.vertical.natural()),
        (12, 16)
    );
    // 80 wide: natural growth first (59 natural), then 21 spare over two expanders.
    let allocation = layout
        .allocate(&children, PixelRect::new(0, 0, 80, 20).unwrap())
        .unwrap();
    let slots: Vec<_> = allocation
        .children
        .iter()
        .map(|placed| placed.map(|placed| (placed.slot.x(), placed.slot.width())))
        .collect();
    assert_eq!(slots, [Some((2, 22)), None, Some((28, 26)), Some((58, 20))]);
    let non_fill = allocation.children[2].unwrap().content;
    assert_eq!(
        (non_fill.x(), non_fill.width(), non_fill.height()),
        (33, 15, 16),
        "a non-fill child is centered at its natural width; the cross axis fills"
    );
    assert_eq!(allocation.unused_main, 0);
    // The same configuration is reusable and stateless across calls.
    assert_eq!(
        layout.allocate(&children, PixelRect::new(0, 0, 80, 20).unwrap()),
        Ok(allocation)
    );
    assert_eq!(
        layout.allocate(&children, PixelRect::new(0, 0, 30, 20).unwrap()),
        Err(BoxLayoutError::BelowMinimum)
    );
    let homogeneous = BoxLayout::new(BoxOrientation::Vertical, 0, 0, true).unwrap();
    let rows = [
        child((4, 4), 0, true, false, true),
        child((4, 4), 0, true, false, true),
        child((4, 4), 0, true, false, true),
    ];
    let allocation = homogeneous
        .allocate(&rows, PixelRect::new(0, 0, 4, 38).unwrap())
        .unwrap();
    let heights: Vec<_> = allocation
        .children
        .iter()
        .map(|placed| placed.unwrap().slot.height())
        .collect();
    assert_eq!(heights, [13, 13, 12], "earlier slots take the remainder");
    let empty = BoxLayout::new(BoxOrientation::Horizontal, 9, 3, false).unwrap();
    assert_eq!(empty.measure(&[]).unwrap().horizontal.minimum(), 6);
}

#[test]
fn minimum_increment_keeps_sign_prefers_page_on_ties_and_returns_positive_zero() {
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, -2.0, 5.0, 0.0).unwrap();
    assert_eq!(adjustment.get_minimum_increment(), -2.0);
    adjustment.set_step_increment(-5.0).unwrap();
    assert_eq!(
        adjustment.get_minimum_increment(),
        5.0,
        "a tie picks the page"
    );
    adjustment.set_step_increment(0.0).unwrap();
    assert_eq!(adjustment.get_minimum_increment(), 5.0);
    adjustment.set_page_increment(0.0).unwrap();
    let zero = adjustment.get_minimum_increment();
    assert!(zero == 0.0 && zero.is_sign_positive());
    assert_eq!(
        adjustment.set_page_increment(f64::NAN),
        Err(AdjustmentError::NonFinite)
    );
    assert_eq!(
        adjustment.get_page_increment(),
        0.0,
        "a rejected write changes nothing"
    );
}

fn range(value: f64, step: f64, page: f64, page_size: f64) -> RangeModel {
    let adjustment = Adjustment::new(value, 0.0, 100.0, step, page, page_size).unwrap();
    RangeModel::new(adjustment, BoxOrientation::Horizontal)
}

#[test]
fn range_actions_move_by_signed_steps_and_pages_and_reject_infinite_targets() {
    let model = range(50.0, 1.0, 10.0, 20.0);
    assert!(model.apply(RangeAction::StepForward).unwrap());
    assert_eq!(model.get_value(), 51.0);
    model.apply(RangeAction::PageBackward).unwrap();
    assert_eq!(model.get_value(), 41.0);
    model.apply(RangeAction::End).unwrap();
    assert_eq!(model.get_value(), 80.0, "upper minus the page size");
    assert!(
        !model.apply(RangeAction::PageForward).unwrap(),
        "clamped at the end"
    );
    model.apply(RangeAction::Start).unwrap();
    assert_eq!(model.get_value(), 0.0);
    assert!(!model.apply(RangeAction::None).unwrap());
    assert!(!model.apply(RangeAction::Jump).unwrap());
    model.adjustment().set_step_increment(-3.0).unwrap();
    model.set_value(10.0).unwrap();
    model.apply(RangeAction::StepForward).unwrap();
    assert_eq!(model.get_value(), 7.0, "a negative step moves backward");
    let huge = Adjustment::new(f64::MAX / 2.0, 0.0, f64::MAX, f64::MAX, 0.0, 0.0).unwrap();
    let overflow = RangeModel::new(huge, BoxOrientation::Vertical);
    assert_eq!(
        overflow.apply(RangeAction::StepForward),
        Err(RangeError::ArithmeticOverflow)
    );
    assert_eq!(overflow.get_value(), f64::MAX / 2.0, "nothing moved");
    assert_eq!(
        model.set_value(f64::INFINITY),
        Err(RangeError::Adjustment(AdjustmentError::NonFinite))
    );
}

#[test]
fn directional_actions_follow_inversion_and_horizontal_flippable_rtl() {
    let model = range(50.0, 1.0, 10.0, 0.0);
    model.apply(RangeAction::StepRight).unwrap();
    model.apply(RangeAction::StepDown).unwrap();
    assert_eq!(model.get_value(), 52.0);
    model.set_inverted(true);
    model.apply(RangeAction::StepRight).unwrap();
    assert_eq!(model.get_value(), 51.0, "inversion flips directional steps");
    model.apply(RangeAction::StepForward).unwrap();
    assert_eq!(model.get_value(), 52.0, "logical steps ignore inversion");
    model.set_inverted(false);
    model.set_text_direction(RangeTextDirection::RightToLeft);
    assert!(
        !model.snapshot().effective_inverted,
        "RTL alone needs flippable"
    );
    model.set_flippable(true);
    assert!(model.snapshot().effective_inverted);
    model.apply(RangeAction::PageLeft).unwrap();
    assert_eq!(
        model.get_value(),
        62.0,
        "page left moves forward in flipped RTL"
    );
    model.set_inverted(true);
    assert!(
        !model.snapshot().effective_inverted,
        "inverted and RTL flip cancel out"
    );
    model.set_orientation(BoxOrientation::Vertical);
    assert!(
        model.snapshot().effective_inverted,
        "vertical ranges ignore direction"
    );
    model.apply(RangeAction::End).unwrap();
    assert_eq!(model.get_value(), 100.0, "start and end ignore inversion");
}

#[test]
fn ranges_forward_their_current_adjustment_and_disconnect_replaced_sources() {
    let first = Adjustment::new(0.0, 0.0, 10.0, 1.0, 2.0, 0.0).unwrap();
    let model = RangeModel::new(first.clone(), BoxOrientation::Horizontal);
    let log = Log::default();
    let sink = log.clone();
    model.connect_changed(move |change| {
        sink.push(match change {
            RangeChange::AdjustmentChanged(snapshot) => {
                format!("changed upper {}", snapshot.adjustment.upper)
            }
            RangeChange::AdjustmentReplaced(snapshot) => {
                format!("replaced upper {}", snapshot.adjustment.upper)
            }
            RangeChange::PolicyChanged(snapshot) => format!("policy {}", snapshot.inverted),
        })
    });
    first.set_upper(20.0).unwrap();
    model.set_range(0.0, 30.0).unwrap();
    assert_eq!(model.snapshot().adjustment.upper, 30.0);
    model.set_increments(3.0, 6.0).unwrap();
    assert_eq!(model.snapshot().adjustment.page_increment, 6.0);
    assert_eq!(
        log.take(),
        ["changed upper 20", "changed upper 30", "changed upper 30"]
    );
    let second = Adjustment::new(5.0, 0.0, 50.0, 1.0, 2.0, 0.0).unwrap();
    model.set_adjustment(second.clone());
    model.set_adjustment(second.clone());
    assert_eq!(
        log.take(),
        ["replaced upper 50"],
        "the same source is a no-op"
    );
    first.set_upper(40.0).unwrap();
    assert_eq!(log.len(), 0, "the old source no longer forwards");
    assert_eq!(model.get_value(), 5.0);
    model.set_inverted(true);
    model.set_inverted(true);
    assert_eq!(log.take(), ["policy true"]);
    let values = Rc::new(RefCell::new(Vec::new()));
    let sink = values.clone();
    let shared = model.clone();
    second.connect_value_changed(move |snapshot| sink.borrow_mut().push(snapshot.value));
    shared.apply(RangeAction::StepForward).unwrap();
    assert_eq!(*values.borrow(), [6.0], "both owners see the shared source");
    let weak = model.downgrade();
    drop(model);
    drop(shared);
    assert!(weak.upgrade().is_none(), "no source keeps the range alive");
    second.set_upper(60.0).unwrap();
    assert_eq!(log.len(), 0, "the dropped range forwards nothing");
}

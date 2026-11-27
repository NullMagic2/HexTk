//! Module: hex_toolkit.tests.behavior
//! Purpose: Independently verify callback, async, scheduling and layout contracts.
//! Created: 2026-10-05
//! Architecture: Public APIs are observed through layout fixtures, callback
//! traces and instrumented wakers; this suite exercises no native backend.

use hex_toolkit::{ContextError, Dialog, DialogError, DialogOutcome, MainContext,
    RequestedSize, ResponseId, Signal, distribute_natural_allocation};
use hex_toolkit::layout::{LayoutError, MAX_PIXEL_COUNT};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};

const CUSTOM_RESPONSE: i32 = 42;
const UNKNOWN_NEGATIVE_RESPONSE: i32 = -99;
const SMALL_MINIMUM: u32 = 10;
const LARGE_MINIMUM: u32 = 20;
const SMALL_NATURAL: u32 = 12;
const LARGE_NATURAL: u32 = 30;
const PARTIAL_SPACE: u32 = 7;
const SURPLUS_SPACE: u32 = 20;
const EXPECTED_LARGE_PARTIAL: u32 = 25;
const EXPECTED_REMAINDER: u32 = 8;
const SIGNAL_FIRST_VALUE: i32 = 7;
const SIGNAL_SECOND_VALUE: i32 = 9;
const ORDERED_DELIVERIES: usize = 3;
const DUPLICATE_WAKES: usize = 5;

#[derive(Default)]
struct CounterWake(AtomicUsize);

impl Wake for CounterWake {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn poll_response(future: &mut hex_toolkit::ResponseFuture, wake: &Arc<CounterWake>) -> Poll<DialogOutcome> {
    let waker = Waker::from(wake.clone());
    Pin::new(future).poll(&mut Context::from_waker(&waker))
}

#[test]
fn callbacks_preserve_order_and_values() {
    let signal = Signal::new();
    let observed = Rc::new(RefCell::new(Vec::new()));
    for position in 0..ORDERED_DELIVERIES {
        let observed = observed.clone();
        signal.connect(move |value| observed.borrow_mut().push((position, *value)));
    }
    signal.emit(&SIGNAL_FIRST_VALUE);
    let expected: Vec<_> = (0..ORDERED_DELIVERIES).map(|position| (position, SIGNAL_FIRST_VALUE)).collect();
    assert_eq!(*observed.borrow(), expected);
}

#[test]
fn empty_signal_and_missing_handlers_are_harmless() {
    let signal = Signal::new();
    assert!(signal.is_empty());
    signal.emit(&());
    let id = signal.connect(|_| {});
    assert!(signal.disconnect(id));
    assert!(!signal.disconnect(id));
    assert!(!signal.set_blocked(id, true));
    assert!(signal.is_empty());
}

#[test]
fn callback_handles_cannot_affect_another_registry() {
    let first = Signal::<()>::new();
    let second = Signal::new();
    let calls = Rc::new(Cell::new(0));
    let captured = calls.clone();
    let foreign_id = first.connect(|_| {});
    let own_id = second.connect(move |_| captured.set(captured.get() + 1));
    assert_ne!(foreign_id, own_id);
    assert!(!second.disconnect(foreign_id));
    assert!(!second.set_blocked(foreign_id, true));
    second.emit(&());
    assert_eq!(calls.get(), 1);
    assert!(first.disconnect(foreign_id));
}

#[test]
fn task_handles_cannot_cancel_another_context() {
    let first = MainContext::new();
    let second = MainContext::new();
    let foreign_id = first.post(|| {});
    let own_id = second.post(|| {});
    assert_ne!(foreign_id, own_id);
    assert!(!second.cancel(foreign_id));
    assert_eq!(second.iteration().unwrap().completed, 1);
    assert!(first.cancel(foreign_id));
}

struct ReentrantDrop {
    signal: Signal<()>,
}

impl Drop for ReentrantDrop {
    fn drop(&mut self) {
        self.signal.connect(|_| {});
    }
}

#[test]
fn disconnect_releases_borrow_before_captured_value_destructors() {
    let signal = Signal::new();
    let captured = ReentrantDrop { signal: signal.clone() };
    let id = signal.connect(move |_| {
        let _keep_alive = &captured;
    });
    assert!(signal.disconnect(id));
    assert_eq!(signal.len(), 1);
    signal.emit(&());
}

#[test]
fn disconnect_during_emission_skips_later_handler() {
    let signal = Signal::new();
    let later = Rc::new(Cell::new(None));
    let later_in_callback = later.clone();
    let signal_in_callback = signal.clone();
    signal.connect(move |_| {
        signal_in_callback.disconnect(later_in_callback.get().unwrap());
    });
    later.set(Some(signal.connect(|_| panic!("disconnected callback executed"))));
    signal.emit(&());
    assert_eq!(signal.len(), 1);
}

#[test]
fn blocked_handlers_can_be_restored() {
    let signal = Signal::new();
    let calls = Rc::new(Cell::new(0));
    let captured = calls.clone();
    let id = signal.connect(move |_| captured.set(captured.get() + 1));
    assert!(signal.set_blocked(id, true));
    signal.emit(&());
    assert_eq!(calls.get(), 0);
    assert!(signal.set_blocked(id, false));
    signal.emit(&());
    assert_eq!(calls.get(), 1);
}

#[test]
fn additions_wait_for_next_emission() {
    let signal = Signal::new();
    let captured = signal.clone();
    let created = Rc::new(Cell::new(false));
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    signal.connect(move |_| {
        counter.set(counter.get() + 1);
        if !created.replace(true) {
            let counter = counter.clone();
            captured.connect(move |_| counter.set(counter.get() + 1));
        }
    });
    signal.emit(&());
    assert_eq!(calls.get(), 1);
    signal.emit(&());
    assert_eq!(calls.get(), 3);
}

#[test]
fn callbacks_may_recursively_emit_without_borrow_failure() {
    let signal = Signal::new();
    let captured = signal.clone();
    let values = Rc::new(RefCell::new(Vec::new()));
    let observed = values.clone();
    signal.connect(move |value| {
        observed.borrow_mut().push(*value);
        if *value == SIGNAL_FIRST_VALUE {
            captured.emit(&SIGNAL_SECOND_VALUE);
        }
    });
    signal.emit(&SIGNAL_FIRST_VALUE);
    assert_eq!(*values.borrow(), vec![SIGNAL_FIRST_VALUE, SIGNAL_SECOND_VALUE]);
}

#[test]
fn response_before_first_poll_is_retained() {
    let dialog = Dialog::new();
    let mut future = dialog.response_async(true).unwrap();
    dialog.respond(ResponseId::OK).unwrap();
    assert_eq!(poll_response(&mut future, &Arc::default()), Poll::Ready(DialogOutcome::Response(ResponseId::OK)));
    assert!(!dialog.is_modal());
}

#[test]
fn response_completes_once_and_callbacks_receive_all_emissions() {
    let dialog = Dialog::new();
    let values = Rc::new(RefCell::new(Vec::new()));
    let observed = values.clone();
    dialog.connect_response(move |response| observed.borrow_mut().push(*response));
    let mut future = dialog.response_async(false).unwrap();
    dialog.respond(ResponseId::YES).unwrap();
    dialog.respond(ResponseId::NO).unwrap();
    let wake = Arc::default();
    assert_eq!(poll_response(&mut future, &wake), Poll::Ready(DialogOutcome::Response(ResponseId::YES)));
    assert_eq!(poll_response(&mut future, &wake), Poll::Ready(DialogOutcome::Response(ResponseId::YES)));
    assert_eq!(*values.borrow(), vec![ResponseId::YES, ResponseId::NO]);
}

#[test]
fn competing_waiter_is_rejected_without_losing_first_waiter() {
    let dialog = Dialog::new();
    let mut original = dialog.response_async(true).unwrap();
    assert!(matches!(dialog.response_async(false), Err(DialogError::AlreadyPending)));
    assert!(dialog.is_modal());
    dialog.respond(ResponseId::ACCEPT).unwrap();
    assert_eq!(poll_response(&mut original, &Arc::default()), Poll::Ready(DialogOutcome::Response(ResponseId::ACCEPT)));
}

#[test]
fn explicit_cancellation_is_terminal_and_idempotent() {
    let dialog = Dialog::new();
    let mut future = dialog.response_async(true).unwrap();
    assert!(dialog.cancel());
    assert!(!dialog.cancel());
    dialog.respond(ResponseId::OK).unwrap();
    assert_eq!(poll_response(&mut future, &Arc::default()), Poll::Ready(DialogOutcome::Cancelled));
    assert!(!dialog.has_pending_response());
    assert!(!dialog.is_modal());
}

#[test]
fn dropping_future_releases_request_and_modal_flag() {
    let dialog = Dialog::new();
    let future = dialog.response_async(true).unwrap();
    drop(future);
    assert!(!dialog.has_pending_response());
    assert!(!dialog.is_modal());
    assert!(dialog.response_async(false).is_ok());
}

#[test]
fn old_future_drop_cannot_cancel_new_request() {
    let dialog = Dialog::new();
    let old = dialog.response_async(false).unwrap();
    dialog.respond(ResponseId::OK).unwrap();
    let mut new = dialog.response_async(true).unwrap();
    drop(old);
    assert!(dialog.has_pending_response());
    assert!(dialog.is_modal());
    dialog.respond(ResponseId::CANCEL).unwrap();
    assert_eq!(poll_response(&mut new, &Arc::default()), Poll::Ready(DialogOutcome::Response(ResponseId::CANCEL)));
}

#[test]
fn destruction_releases_waiter_and_rejects_new_operations() {
    let dialog = Dialog::new();
    let mut future = dialog.response_async(true).unwrap();
    dialog.destroy();
    dialog.destroy();
    assert!(dialog.is_destroyed());
    assert!(!dialog.is_modal());
    assert_eq!(poll_response(&mut future, &Arc::default()), Poll::Ready(DialogOutcome::Destroyed));
    assert!(matches!(dialog.response_async(false), Err(DialogError::Destroyed)));
    assert_eq!(dialog.respond(ResponseId::OK), Err(DialogError::Destroyed));
}

#[test]
fn last_owner_drop_completes_future_but_clone_keeps_owner_alive() {
    let dialog = Dialog::new();
    let clone = dialog.clone();
    let mut future = dialog.response_async(false).unwrap();
    drop(dialog);
    let wake = Arc::default();
    assert_eq!(poll_response(&mut future, &wake), Poll::Pending);
    drop(clone);
    assert_eq!(poll_response(&mut future, &wake), Poll::Ready(DialogOutcome::Destroyed));
}

#[test]
fn completion_wakes_only_latest_waiter_once() {
    let dialog = Dialog::new();
    let mut future = dialog.response_async(false).unwrap();
    let first = Arc::new(CounterWake::default());
    let latest = Arc::new(CounterWake::default());
    assert_eq!(poll_response(&mut future, &first), Poll::Pending);
    assert_eq!(poll_response(&mut future, &latest), Poll::Pending);
    dialog.respond(ResponseId::OK).unwrap();
    dialog.respond(ResponseId::CLOSE).unwrap();
    assert_eq!(first.0.load(Ordering::SeqCst), 0);
    assert_eq!(latest.0.load(Ordering::SeqCst), 1);
}

#[test]
fn cancellation_and_destruction_wake_pending_futures() {
    for destroy in [false, true] {
        let dialog = Dialog::new();
        let mut future = dialog.response_async(false).unwrap();
        let wake = Arc::new(CounterWake::default());
        assert_eq!(poll_response(&mut future, &wake), Poll::Pending);
        if destroy {
            dialog.destroy();
        } else {
            dialog.cancel();
        }
        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn custom_response_identifiers_round_trip() {
    for value in [CUSTOM_RESPONSE, UNKNOWN_NEGATIVE_RESPONSE, i32::MIN, i32::MAX, 0] {
        let dialog = Dialog::new();
        let mut future = dialog.response_async(false).unwrap();
        let response = ResponseId::new(value);
        dialog.respond(response).unwrap();
        assert_eq!(response.value(), value);
        assert_eq!(poll_response(&mut future, &Arc::default()), Poll::Ready(DialogOutcome::Response(response)));
    }
}

#[test]
fn response_callback_can_begin_next_request() {
    let dialog = Dialog::new();
    let captured = dialog.clone();
    let next = Rc::new(RefCell::new(None));
    let observed = next.clone();
    let id = dialog.connect_response(move |_| {
        *observed.borrow_mut() = Some(captured.response_async(true).unwrap());
    });
    let previous = dialog.response_async(false).unwrap();
    dialog.respond(ResponseId::OK).unwrap();
    drop(previous);
    assert!(dialog.has_pending_response());
    assert!(dialog.disconnect_response(id));
    dialog.cancel();
}

#[test]
fn posted_callbacks_are_deferred_and_preserve_order() {
    let context = MainContext::new();
    let observed = Rc::new(RefCell::new(Vec::new()));
    for value in [SIGNAL_FIRST_VALUE, SIGNAL_SECOND_VALUE] {
        let observed = observed.clone();
        context.post(move || observed.borrow_mut().push(value));
    }
    assert!(observed.borrow().is_empty());
    assert_eq!(context.iteration().unwrap().completed, 2);
    assert_eq!(*observed.borrow(), vec![SIGNAL_FIRST_VALUE, SIGNAL_SECOND_VALUE]);
    assert_eq!(context.pending_tasks(), 0);
}

#[test]
fn work_posted_during_turn_waits_until_next_turn() {
    let context = MainContext::new();
    let captured = context.clone();
    let calls = Rc::new(Cell::new(0));
    let observed = calls.clone();
    context.post(move || {
        captured.post(move || observed.set(1));
    });
    assert_eq!(context.iteration().unwrap().completed, 1);
    assert_eq!(calls.get(), 0);
    assert_eq!(context.iteration().unwrap().completed, 1);
    assert_eq!(calls.get(), 1);
}

struct SelfWaking {
    polled: Rc<Cell<usize>>,
}

impl Future for SelfWaking {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        self.polled.set(self.polled.get() + 1);
        for _ in 0..DUPLICATE_WAKES {
            context.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

#[test]
fn repeated_wakes_do_not_starve_other_tasks() {
    let context = MainContext::new();
    let polled = Rc::new(Cell::new(0));
    let id = context.spawn_local(SelfWaking { polled: polled.clone() });
    context.post(|| {});
    let first = context.iteration().unwrap();
    assert_eq!(first.polled, 2);
    assert_eq!(first.completed, 1);
    assert_eq!(context.iteration().unwrap().polled, 1);
    assert_eq!(polled.get(), 2);
    assert!(context.cancel(id));
}

#[test]
fn nested_iteration_is_rejected_and_context_recovers() {
    let context = MainContext::new();
    let captured = context.clone();
    context.post(move || {
        assert_eq!(captured.iteration(), Err(ContextError::ReentrantIteration));
    });
    assert_eq!(context.iteration().unwrap().completed, 1);
    assert_eq!(context.iteration().unwrap().polled, 0);
}

#[test]
fn task_cancellation_releases_response_waiter() {
    let context = MainContext::new();
    let dialog = Dialog::new();
    let response = dialog.response_async(true).unwrap();
    let id = context.spawn_local(async move { response.await; });
    assert!(context.cancel(id));
    assert!(!context.cancel(id));
    assert!(!dialog.has_pending_response());
    assert!(!dialog.is_modal());
    assert_eq!(context.iteration().unwrap().polled, 0);
}

struct ExternalWakeFuture {
    ready: Arc<AtomicUsize>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl Future for ExternalWakeFuture {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.ready.load(Ordering::SeqCst) != 0 {
            Poll::Ready(())
        } else {
            *self.waker.lock().unwrap() = Some(context.waker().clone());
            Poll::Pending
        }
    }
}

#[test]
fn external_thread_wakes_task_polled_on_owner_thread() {
    let context = MainContext::new();
    let ready = Arc::new(AtomicUsize::new(0));
    let waker = Arc::new(Mutex::new(None));
    context.spawn_local(ExternalWakeFuture { ready: ready.clone(), waker: waker.clone() });
    assert_eq!(context.iteration().unwrap().completed, 0);
    std::thread::spawn(move || {
        ready.store(1, Ordering::SeqCst);
        waker.lock().unwrap().take().unwrap().wake();
    }).join().unwrap();
    assert!(context.has_ready_tasks());
    assert_eq!(context.iteration().unwrap().completed, 1);
}

#[test]
fn async_response_and_unrelated_work_share_nonblocking_context() {
    let context = MainContext::new();
    let dialog = Dialog::new();
    let response = dialog.response_async(true).unwrap();
    let outcome = Rc::new(Cell::new(None));
    let observed = outcome.clone();
    context.spawn_local(async move { observed.set(Some(response.await)); });
    let unrelated = Rc::new(Cell::new(false));
    let other = unrelated.clone();
    context.post(move || other.set(true));
    assert_eq!(context.iteration().unwrap().completed, 1);
    assert!(unrelated.get());
    assert_eq!(outcome.get(), None);
    dialog.respond(ResponseId::OK).unwrap();
    assert_eq!(context.iteration().unwrap().completed, 1);
    assert_eq!(outcome.get(), Some(DialogOutcome::Response(ResponseId::OK)));
}

#[test]
fn natural_allocation_matches_independent_partial_fixture() {
    let mut requests = [RequestedSize::new(SMALL_MINIMUM, SMALL_NATURAL).unwrap(),
        RequestedSize::new(LARGE_MINIMUM, LARGE_NATURAL).unwrap()];
    assert_eq!(distribute_natural_allocation(PARTIAL_SPACE, &mut requests), Ok(0));
    assert_eq!(requests[0].minimum(), SMALL_NATURAL);
    assert_eq!(requests[1].minimum(), EXPECTED_LARGE_PARTIAL);
    assert_eq!(requests[1].natural(), LARGE_NATURAL);
}

#[test]
fn natural_allocation_returns_surplus_and_handles_empty_input() {
    let mut requests = [RequestedSize::new(SMALL_MINIMUM, SMALL_NATURAL).unwrap(),
        RequestedSize::new(LARGE_MINIMUM, LARGE_NATURAL).unwrap()];
    assert_eq!(distribute_natural_allocation(SURPLUS_SPACE, &mut requests), Ok(EXPECTED_REMAINDER));
    assert_eq!(requests[0].minimum(), SMALL_NATURAL);
    assert_eq!(requests[1].minimum(), LARGE_NATURAL);
    assert_eq!(distribute_natural_allocation(SURPLUS_SPACE, &mut []), Ok(SURPLUS_SPACE));
}

#[test]
fn natural_allocation_rejects_invalid_sizes_before_mutation() {
    assert_eq!(RequestedSize::new(LARGE_NATURAL, SMALL_NATURAL), Err(LayoutError::NaturalBelowMinimum));
    assert_eq!(RequestedSize::new(0, u32::MAX), Err(LayoutError::SizeOutOfRange));
    let mut requests = [RequestedSize::new(0, MAX_PIXEL_COUNT).unwrap()];
    let before = requests;
    assert_eq!(distribute_natural_allocation(u32::MAX, &mut requests), Err(LayoutError::SizeOutOfRange));
    assert_eq!(requests, before);
    assert_eq!(distribute_natural_allocation(MAX_PIXEL_COUNT, &mut requests), Ok(0));
}

const PROPERTY_MAX_MINIMUM: u32 = 3;
const PROPERTY_MAX_GAP: u32 = 5;
const PROPERTY_MAX_SPACE: u32 = 16;

#[test]
fn natural_allocation_conserves_space_and_is_monotonic_exhaustively() {
    for minimum in 0..=PROPERTY_MAX_MINIMUM {
        for first_gap in 0..=PROPERTY_MAX_GAP {
            for second_gap in 0..=PROPERTY_MAX_GAP {
                let initial = [RequestedSize::new(minimum, minimum + first_gap).unwrap(),
                    RequestedSize::new(minimum, minimum + second_gap).unwrap()];
                let mut previous = initial;
                for extra in 0..=PROPERTY_MAX_SPACE {
                    let mut requests = initial;
                    let remainder = distribute_natural_allocation(extra, &mut requests).unwrap();
                    let distributed: u32 = requests.iter().zip(initial).map(|(current, original)|
                        current.minimum() - original.minimum()).sum();
                    assert_eq!(distributed + remainder, extra);
                    for (current, previous) in requests.iter().zip(previous) {
                        assert!(current.minimum() >= previous.minimum());
                        assert!(current.minimum() <= current.natural());
                    }
                    previous = requests;
                }
            }
        }
    }
}

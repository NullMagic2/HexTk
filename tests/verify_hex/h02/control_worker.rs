//! Module: hex_toolkit.tests.verify_hex.h02.control_worker
//! Purpose: Prove the native control worker's explicit-factory start, sixteen-slot admission,
//! owned rejections, cancellation, last-owner shutdown, factory failure and once-only replies.
//! Created: 2026-11-18
//! Architecture: Gated factories hold the worker thread while requests queue, then fail through
//! the real out-of-range open refusal (no filesystem access). The reply-transfer scenario uses a
//! read-only descriptor of a discovered control node and issues reads only.

use crate::hex_h01_support::{Gate, GateGuard};
use crate::hex_h02_support::{
    UNREACHABLE_CONTROL_CARD, ask, control_nodes, control_worker, counting_waker, eventually,
    poll_once, refused_control, skip, wait,
};
use hex_toolkit::{
    AudioControlDevice, AudioDeviceError, AudioDeviceRejection, AudioDeviceReply,
    AudioDeviceRequest, AudioDeviceWorker, AudioDeviceWorkerError, MAX_AUDIO_CONTROL_EVENTS,
    MAX_AUDIO_DEVICE_REQUESTS,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Wake, Waker};

const EVENT_LIMIT: usize = 3;

/// A worker whose factory waits at the gate, then returns the real InvalidCardIndex refusal.
fn gated(panic_instead: bool) -> (AudioDeviceWorker, Arc<AtomicBool>, GateGuard) {
    let gate = Arc::new(Gate::default());
    let ran = Arc::new(AtomicBool::new(false));
    let (factory_gate, factory_ran) = (gate.clone(), ran.clone());
    let worker = AudioDeviceWorker::new(move || {
        factory_ran.store(true, Ordering::SeqCst);
        factory_gate.pass();
        if panic_instead {
            panic!("hex-h02 scripted control factory panic");
        }
        refused_control()
    })
    .unwrap();
    (worker, ran, GateGuard(gate))
}

fn initialization_source(error: AudioDeviceWorkerError) -> Arc<AudioDeviceError> {
    match error {
        AudioDeviceWorkerError::InitializationFailed(source) => source,
        other => panic!("expected InitializationFailed, got {other:?}"),
    }
}

#[test]
fn queued_requests_wait_for_the_factory_and_share_its_original_failure() {
    let (worker, ran, gate) = gated(false);
    eventually("the factory call", || ran.load(Ordering::SeqCst));
    let mut card = worker.submit(AudioDeviceRequest::CardInfo).unwrap();
    let mut list = worker.submit(AudioDeviceRequest::ListControls).unwrap();
    let mut events = worker
        .submit(AudioDeviceRequest::ReadEvents { limit: EVENT_LIMIT })
        .unwrap();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut card, &waker).is_pending());
    gate.release();
    eventually("the failure wake", || wake.count() == 1);
    let first = initialization_source(wait(&mut card).unwrap_err());
    let second = initialization_source(wait(&mut list).unwrap_err());
    let third = initialization_source(wait(&mut events).unwrap_err());
    assert!(Arc::ptr_eq(&first, &second) && Arc::ptr_eq(&second, &third));
    assert!(matches!(*first, AudioDeviceError::InvalidCardIndex));
    // Later admissions return the complete owned request with the retained cause.
    let rejected = worker
        .submit(AudioDeviceRequest::ReadEvents { limit: EVENT_LIMIT })
        .err()
        .expect("the worker rejected the request");
    match rejected.reason() {
        AudioDeviceRejection::InitializationFailed(source) => assert!(Arc::ptr_eq(source, &first)),
        other => panic!("expected InitializationFailed, got {other:?}"),
    }
    let (request, _) = rejected.into_parts();
    assert!(matches!(
        request,
        AudioDeviceRequest::ReadEvents { limit: EVENT_LIMIT }
    ));
    assert_eq!(
        refused_control().err().map(|error| error.to_string()),
        Some(first.to_string())
    );
    assert!(UNREACHABLE_CONTROL_CARD > hex_toolkit::MAX_AUDIO_CONTROL_CARD_INDEX);
}

#[test]
fn admission_bounds_queued_and_running_work_to_sixteen_and_returns_the_request() {
    let (worker, ran, gate) = gated(false);
    eventually("the factory call", || ran.load(Ordering::SeqCst));
    let mut admitted: Vec<_> = (0..MAX_AUDIO_DEVICE_REQUESTS)
        .map(|_| worker.submit(AudioDeviceRequest::CardInfo).unwrap())
        .collect();
    let rejected = worker
        .submit(AudioDeviceRequest::SubscribeEvents(true))
        .err()
        .expect("the worker rejected the request");
    assert!(matches!(
        rejected.reason(),
        AudioDeviceRejection::Backpressure
    ));
    assert!(matches!(
        rejected.request(),
        AudioDeviceRequest::SubscribeEvents(true)
    ));
    // Cancelling one queued request frees exactly one slot.
    assert!(admitted.pop().unwrap().cancel());
    admitted.push(worker.submit(AudioDeviceRequest::CardInfo).unwrap());
    assert!(worker.submit(AudioDeviceRequest::CardInfo).is_err());
    gate.release();
    for mut future in admitted {
        assert!(matches!(
            wait(&mut future),
            Err(AudioDeviceWorkerError::InitializationFailed(_))
        ));
    }
}

#[test]
fn cancellation_and_last_owner_drop_suppress_queued_work_without_joining() {
    let (worker, ran, gate) = gated(false);
    eventually("the factory call", || ran.load(Ordering::SeqCst));
    let mut cancelled = worker.submit(AudioDeviceRequest::ListControls).unwrap();
    assert!(cancelled.cancel());
    assert!(!cancelled.cancel());
    assert!(matches!(
        wait(&mut cancelled),
        Err(AudioDeviceWorkerError::Cancelled)
    ));
    let dropped = worker.submit(AudioDeviceRequest::ListControls).unwrap();
    drop(dropped);
    let weak = worker.downgrade();
    let clone = weak.upgrade().expect("a strong owner remains");
    let mut queued = clone.submit(AudioDeviceRequest::CardInfo).unwrap();
    drop(worker);
    assert!(weak.upgrade().is_some(), "the clone still owns the queue");
    drop(clone);
    // The factory is still blocked, so the drop above did not join the worker thread.
    assert!(weak.upgrade().is_none());
    assert!(matches!(
        wait(&mut queued),
        Err(AudioDeviceWorkerError::WorkerDropped)
    ));
    assert!(!queued.cancel());
    gate.release();
}

#[test]
fn factory_and_operation_panics_complete_waiters_and_seal_admission() {
    let (worker, ran, gate) = gated(true);
    eventually("the factory call", || ran.load(Ordering::SeqCst));
    let mut queued = worker.submit(AudioDeviceRequest::CardInfo).unwrap();
    gate.release();
    assert!(matches!(
        wait(&mut queued),
        Err(AudioDeviceWorkerError::WorkerPanicked)
    ));
    let rejected = worker
        .submit(AudioDeviceRequest::CardInfo)
        .err()
        .expect("the worker rejected the request");
    assert!(matches!(
        rejected.reason(),
        AudioDeviceRejection::WorkerPanicked
    ));
    assert!(
        AudioDeviceWorkerError::WorkerPanicked
            .to_string()
            .contains("WorkerPanicked")
    );
}

/// Waker that submits another request when woken; it would deadlock if run under a queue lock.
struct ResubmittingWake {
    worker: Mutex<Option<hex_toolkit::WeakAudioDeviceWorker>>,
    wakes: AtomicUsize,
    admitted: AtomicBool,
}

impl Wake for ResubmittingWake {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        let worker = self
            .worker
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|weak| weak.upgrade());
        if let Some(worker) = worker {
            let admitted = worker.submit(AudioDeviceRequest::CardInfo).is_ok();
            self.admitted.store(admitted, Ordering::SeqCst);
        }
        // Counted last, so a test observing the count also observes the admission result.
        self.wakes.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn replies_transfer_once_and_wakes_run_outside_the_queue_lock() {
    let Some(node) = control_nodes().into_iter().next() else {
        return skip("any control node");
    };
    let gate = Arc::new(Gate::default());
    let factory_gate = gate.clone();
    let card = node.card_index;
    let worker = AudioDeviceWorker::new(move || {
        factory_gate.pass();
        AudioControlDevice::open(card, hex_toolkit::AudioControlOpenMode::ReadOnly)
    })
    .unwrap();
    let guard = GateGuard(gate);
    let wake = Arc::new(ResubmittingWake {
        worker: Mutex::new(Some(worker.downgrade())),
        wakes: AtomicUsize::new(0),
        admitted: AtomicBool::new(false),
    });
    let waker = Waker::from(wake.clone());
    let (earlier_wake, earlier) = counting_waker();
    let mut future = worker.submit(AudioDeviceRequest::CardInfo).unwrap();
    assert!(poll_once(&mut future, &earlier).is_pending());
    assert!(poll_once(&mut future, &waker).is_pending());
    guard.release();
    eventually("the reply wake", || wake.wakes.load(Ordering::SeqCst) == 1);
    assert_eq!(earlier_wake.count(), 0, "a replaced waker was woken");
    assert!(
        wake.admitted.load(Ordering::SeqCst),
        "the wake ran under a lock"
    );
    match poll_once(&mut future, &waker) {
        Poll::Ready(Ok(AudioDeviceReply::CardInfo { card: info, .. })) => {
            assert_eq!(info.card_index, card);
        }
        other => panic!("expected CardInfo, got {other:?}"),
    }
    // The owned reply moved out; polling again never yields a second copy.
    assert!(poll_once(&mut future, &waker).is_pending());
    *wake.worker.lock().unwrap() = None;
    assert!(matches!(
        ask(
            &worker,
            AudioDeviceRequest::ReadEvents {
                limit: MAX_AUDIO_CONTROL_EVENTS + 1
            }
        ),
        Err(AudioDeviceWorkerError::Device(
            AudioDeviceError::InvalidEventLimit
        ))
    ));
    let same = control_worker(card);
    assert!(matches!(
        ask(&same, AudioDeviceRequest::CardInfo),
        Ok(AudioDeviceReply::CardInfo { .. })
    ));
}

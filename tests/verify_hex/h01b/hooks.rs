//! Module: hex_toolkit.tests.verify_hex.h01b.hooks
//! Purpose: Prove that hostile caller scheduling hooks (wakers that panic on wake or on drop)
//! cannot strand queued PCM work, lose cancellations or fabricate a worker-thread panic.
//! Created: 2026-11-25
//! Architecture: Gated workers hold requests in the queue; a scripted panicking waker is
//! registered on one future or observer, then shutdown or the factory refusal publishes results.
//! Every other future must still finish, and the worker thread must still join cleanly.

use crate::hex_h01b_support::{
    DropPanicWake, assert_no_sound_node, counting_waker, eventually, float_worker, hostile_waker,
    poll_once, wait,
};
use hex_toolkit::{
    AudioPcmDirection, AudioPcmRejection, AudioPcmStreamingTermination, AudioPcmWorkerError,
    AudioPcmWorkerRequest,
};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::task::{Poll, Waker};

use AudioPcmWorkerRequest as R;

const SAMPLES: [f32; 4] = [0.25, -0.25, 0.5, -0.5];

#[test]
fn a_panicking_request_waker_cannot_strand_later_queued_futures() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let mut hostile_future = gated.worker.submit(R::Status).unwrap();
    let mut later = gated
        .worker
        .submit(R::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    let (hostile, hostile_waker) = hostile_waker();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut hostile_future, &hostile_waker).is_pending());
    assert!(poll_once(&mut later, &waker).is_pending());
    let shutdown = catch_unwind(AssertUnwindSafe(|| gated.worker.request_shutdown()));
    assert!(shutdown.is_ok(), "a caller waker's panic stays isolated");
    assert_eq!(hostile.attempts(), 1);
    assert_eq!(wake.count(), 1, "the later future is still woken");
    match poll_once(&mut later, &waker) {
        Poll::Ready(Err(AudioPcmWorkerError::Cancelled {
            request: R::WriteFloat(samples),
        })) => assert_eq!(samples, SAMPLES),
        other => panic!("the later future was stranded: {other:?}"),
    }
    assert!(matches!(
        poll_once(&mut hostile_future, &waker),
        Poll::Ready(Err(AudioPcmWorkerError::Cancelled { request: R::Status }))
    ));
    assert_eq!(gated.worker.status().outstanding, 0);
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn a_panicking_admission_observer_cannot_block_initialization_failures() {
    let gated = float_worker(AudioPcmDirection::Capture);
    gated.await_factory();
    let mut observer = gated.worker.admission_closed();
    let mut second_observer = gated.worker.admission_closed();
    let mut queued = gated.worker.submit(R::Drain).unwrap();
    let (hostile, hostile_waker) = hostile_waker();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut observer, &hostile_waker).is_pending());
    assert!(poll_once(&mut second_observer, &waker).is_pending());
    assert!(poll_once(&mut queued, &waker).is_pending());
    gated.release();
    assert!(
        eventually(|| wake.count() >= 2),
        "the other observer and the queued request are both woken"
    );
    assert_eq!(hostile.attempts(), 1);
    assert!(matches!(
        poll_once(&mut queued, &waker),
        Poll::Ready(Err(AudioPcmWorkerError::InitializationFailed {
            request: R::Drain,
            ..
        }))
    ));
    assert!(matches!(
        poll_once(&mut second_observer, &waker),
        Poll::Ready(Ok(AudioPcmRejection::InitializationFailed(_)))
    ));
    assert!(matches!(
        poll_once(&mut observer, &waker),
        Poll::Ready(Ok(AudioPcmRejection::InitializationFailed(_)))
    ));
    let mut completion = gated.worker.completion();
    assert_eq!(
        wait(&mut completion),
        Ok(()),
        "a hook panic is not reported as a worker-thread panic"
    );
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn a_panicking_completion_waiter_cannot_fabricate_a_worker_panic() {
    let gated = float_worker(AudioPcmDirection::Playback);
    gated.await_factory();
    let mut hostile_completion = gated.worker.completion();
    let mut completion = gated.worker.completion();
    let (hostile, hostile_waker) = hostile_waker();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut hostile_completion, &hostile_waker).is_pending());
    assert!(poll_once(&mut completion, &waker).is_pending());
    gated.worker.request_shutdown();
    gated.release();
    assert!(
        eventually(|| wake.count() >= 1),
        "the other waiter is woken"
    );
    assert_eq!(hostile.attempts(), 1);
    assert_eq!(wait(&mut completion), Ok(()));
    assert_eq!(
        poll_once(&mut hostile_completion, &waker),
        Poll::Ready(Ok(()))
    );
    assert_eq!(gated.worker.try_join(), Ok(true));
    gated.finish();
}

/// Registers a waker whose last drop panics, then drops the future so that drop runs inside it.
fn drop_with_panicking_waker<F: Future + Unpin>(mut future: F) {
    let (wake, waker) = drop_panic_waker();
    assert!(poll_once(&mut future, &waker).is_pending());
    drop(waker);
    drop(wake);
    let dropped = catch_unwind(AssertUnwindSafe(move || drop(future)));
    assert!(dropped.is_ok(), "a waker drop panic stays isolated");
}

fn drop_panic_waker() -> (Arc<DropPanicWake>, Waker) {
    let wake = Arc::new(DropPanicWake {
        armed: AtomicBool::new(true),
    });
    (wake.clone(), Waker::from(wake))
}

#[test]
fn waker_drop_panics_keep_queued_cancellation_and_owned_results() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let request = gated.worker.submit(R::Prepare).unwrap();
    let streaming = gated
        .worker
        .submit_streaming(R::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    let mut kept = gated.worker.submit(R::Start).unwrap();
    drop_with_panicking_waker(request);
    drop_with_panicking_waker(streaming);
    assert_eq!(
        gated.worker.status().queued,
        1,
        "both dropped futures withdrew their queued requests"
    );
    let (replaced, replaced_waker) = drop_panic_waker();
    assert!(poll_once(&mut kept, &replaced_waker).is_pending());
    drop(replaced_waker);
    drop(replaced);
    let (wake, waker) = counting_waker();
    let repoll = catch_unwind(AssertUnwindSafe(|| {
        poll_once(&mut kept, &waker).is_pending()
    }));
    assert!(
        matches!(repoll, Ok(true)),
        "replacing a waiter isolates its drop"
    );
    gated.worker.request_shutdown();
    assert_eq!(wake.count(), 1);
    assert!(matches!(
        poll_once(&mut kept, &waker),
        Poll::Ready(Err(AudioPcmWorkerError::Cancelled { request: R::Start }))
    ));
    gated.finish();
}

#[test]
fn a_panicking_streaming_waker_keeps_the_original_vector_and_progress() {
    let gated = float_worker(AudioPcmDirection::Capture);
    let mut hostile_stream = gated
        .worker
        .submit_streaming(R::ReadFloat(vec![0.5; 4]))
        .unwrap();
    let mut other = gated
        .worker
        .submit_streaming(R::ReadFloat(vec![-0.5; 2]))
        .unwrap();
    let (_hostile, hostile_waker) = hostile_waker();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut hostile_stream, &hostile_waker).is_pending());
    assert!(poll_once(&mut other, &waker).is_pending());
    gated.await_factory();
    gated.release();
    assert!(eventually(|| wake.count() >= 1));
    for (future, fill, frames) in [(&mut hostile_stream, 0.5, 2), (&mut other, -0.5, 1)] {
        match poll_once(future, &waker) {
            Poll::Ready(Err(failure)) => {
                assert_eq!(failure.progress.requested_frames, frames);
                assert_eq!(failure.progress.confirmed_frames, 0);
                assert_eq!(
                    failure.progress.termination,
                    AudioPcmStreamingTermination::WorkerFailure
                );
                match failure.source {
                    AudioPcmWorkerError::InitializationFailed {
                        request: R::ReadFloat(samples),
                        ..
                    } => assert!(samples.iter().all(|sample| *sample == fill)),
                    other => panic!("unexpected source {other:?}"),
                }
            }
            other => panic!("expected an owned streaming failure, got {other:?}"),
        }
    }
    gated.finish();
    assert_no_sound_node();
}

/// A waker that, when woken, records whether admission closure was already observable.
struct ClosureProbe {
    observer: std::sync::Mutex<Option<hex_toolkit::AudioPcmWorkerClosedFuture>>,
    seen: std::sync::Mutex<Option<String>>,
}

impl std::task::Wake for ClosureProbe {
    fn wake(self: Arc<Self>) {
        let (_, idle) = counting_waker();
        let mut context = std::task::Context::from_waker(&idle);
        let mut observer = self.observer.lock().unwrap();
        let observed = match observer
            .as_mut()
            .map(|future| std::pin::Pin::new(future).poll(&mut context))
        {
            Some(Poll::Ready(result)) => format!("{result:?}"),
            Some(Poll::Pending) => "pending".to_owned(),
            None => "missing".to_owned(),
        };
        self.seen.lock().unwrap().get_or_insert(observed);
    }
}

#[test]
fn a_worker_panic_publishes_the_closure_reason_before_waking_queued_requests() {
    let gated = crate::hex_h01b_support::gated_worker(
        AudioPcmDirection::Playback,
        hex_toolkit::AudioPcmFormat::FloatLe,
        hex_toolkit::AudioPcmAccess::RwInterleaved,
        &crate::hex_h01b_support::STEREO,
        crate::hex_h01b_support::FactoryEnd::Panic,
    );
    let probe = Arc::new(ClosureProbe {
        observer: std::sync::Mutex::new(Some(gated.worker.admission_closed())),
        seen: std::sync::Mutex::new(None),
    });
    let mut queued = gated
        .worker
        .submit(R::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    let waker = Waker::from(probe.clone());
    assert!(poll_once(&mut queued, &waker).is_pending());
    gated.await_factory();
    gated.release();
    assert!(eventually(|| probe.seen.lock().unwrap().is_some()));
    assert_eq!(
        probe.seen.lock().unwrap().as_deref(),
        Some("Ok(WorkerPanicked)"),
        "the closure reason is visible when the queued request is woken"
    );
    match poll_once(&mut queued, &waker) {
        Poll::Ready(Err(AudioPcmWorkerError::WorkerPanicked {
            request: R::WriteFloat(samples),
            dispatched: false,
        })) => assert_eq!(samples, SAMPLES),
        other => panic!("expected the undispatched worker panic, got {other:?}"),
    }
    let mut completion = gated.worker.completion();
    assert_eq!(
        wait(&mut completion),
        Ok(()),
        "the factory panic was contained"
    );
    gated.finish();
    assert_no_sound_node();
}

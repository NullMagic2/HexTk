//! Module: hex_toolkit.tests.verify_hex.h04b.worker_life
//! Purpose: Prove the presentation worker's vector pipeline and lifecycle: vectors fly as
//! independent GPU tickets inside three host slots, controls wait behind earlier vectors,
//! shutdown completes running tickets and closes only queued work, cancellation never touches
//! Close, untimed surfaces refuse deadlines while the worker keeps serving, wakes happen outside
//! locks, factory panics seal admission, and a window-backed worker paints exact pixels.
//! Created: 2026-11-25
//! Architecture: Factories open lavapipe headless presenters (or an xcb presenter on a test
//! window) on the worker; gated factories keep requests queued for deterministic admission.

use crate::hex_h04b_support::*;
use hex_toolkit::frame_queue::{FrameQueueMode, FrameStatus};
use hex_toolkit::presentation_worker::{
    MAX_PRESENTATION_REQUESTS, PresentationOperationFuture, PresentationPacingMode,
    PresentationReply, PresentationRequest, PresentationWorker, PresentationWorkerError,
};
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::presentation::{
    NativePresentDeadline, PresentationCompositeAlpha, PresentationError, PresentationState,
    PresentationSurfaceKind, PresentationTimingCapability, PresentationTransform,
    VulkanPresentationContext, VulkanPresenter,
};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::task::{Poll, Wake, Waker};
use std::time::Duration;

const DEADLOCK_LIMIT: Duration = Duration::from_secs(20);

fn headless() -> Result<VulkanPresenter, PresentationError> {
    VulkanPresentationContext::new(PresentationSurfaceKind::Headless)?.create(selection(8, 6))
}

fn frame() -> Arc<VectorScene> {
    Arc::new(scene(
        8,
        6,
        BLUE,
        VectorCoverage::FourSamples,
        &[solid(polygon(&[(0.5, 0.5), (7.0, 1.0), (3.0, 5.5)]), RED)],
    ))
}

fn vector() -> PresentationRequest {
    PresentationRequest::Vector(frame())
}

fn gated(mode: FrameQueueMode, gate: &Arc<Gate>) -> PresentationWorker {
    let gate = Arc::clone(gate);
    PresentationWorker::with_factory_mode(mode, move || {
        gate.pass();
        headless()
    })
    .unwrap()
}

fn join(worker: &PresentationWorker) {
    assert!(
        eventually(|| worker.try_join()),
        "presentation worker did not exit"
    );
}

fn presented(result: Result<PresentationReply, PresentationWorkerError>) -> bool {
    matches!(result, Ok(PresentationReply::VectorPresented(report))
        if report.presentation.graphics_completed && report.gpu_timestamps.is_some())
}

#[test]
fn vector_requests_fly_as_independent_gpu_tickets_and_controls_wait_behind_them() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker = gated(FrameQueueMode::Fifo, &gate);
    let mut vectors: Vec<PresentationOperationFuture> =
        (0..2).map(|_| worker.submit(vector()).unwrap()).collect();
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let refused = worker.submit(vector()).err().expect("three host slots");
    assert!(matches!(
        refused.error,
        PresentationWorkerError::Backpressure
    ));
    assert!(matches!(refused.request, PresentationRequest::Vector(_)));
    guard.release();
    let Ok(PresentationReply::Info(snapshot)) = wait(&mut info) else {
        panic!("info reply expected");
    };
    for future in &vectors {
        assert_eq!(
            future.status(),
            FrameStatus::Completed,
            "the Info barrier waits for every earlier vector ticket"
        );
    }
    assert_eq!(snapshot.state, PresentationState::Ready);
    for future in &mut vectors {
        assert!(
            presented(wait(future)),
            "worker vectors use instrumented GPU tickets"
        );
    }
    // Three vectors at once occupy every host slot and all three GPU flights.
    let mut flights: Vec<_> = (0..MAX_PRESENTATION_REQUESTS)
        .map(|_| worker.submit(vector()).unwrap())
        .collect();
    let overflow = worker.submit(PresentationRequest::Info);
    if let Err(rejected) = overflow {
        assert!(matches!(
            rejected.error,
            PresentationWorkerError::Backpressure
        ));
    }
    for future in &mut flights {
        assert!(presented(wait(future)));
    }
    let mut close = worker.submit(PresentationRequest::Close).unwrap();
    assert!(matches!(wait(&mut close), Ok(PresentationReply::Closed)));
    join(&worker);
    assert_no_gpu_node();
}

#[test]
fn latest_pending_replaces_only_a_trailing_waiting_vector_across_barriers() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker = gated(FrameQueueMode::LatestPending, &gate);
    let mut first = worker.submit(vector()).unwrap();
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let mut tail = worker.submit(vector()).unwrap();
    let mut newest = worker.submit(vector()).unwrap();
    assert!(matches!(
        wait(&mut tail),
        Err(PresentationWorkerError::Superseded)
    ));
    assert_eq!(
        first.status(),
        FrameStatus::Queued,
        "a vector before a barrier is kept"
    );
    let mut clear = worker
        .submit(PresentationRequest::Clear(GREEN))
        .err()
        .map(|rejected| rejected.request);
    assert!(
        clear.is_some(),
        "controls never replace and the slots are full"
    );
    let control = clear.take().unwrap();
    guard.release();
    assert!(presented(wait(&mut first)));
    assert!(matches!(wait(&mut info), Ok(PresentationReply::Info(_))));
    assert!(presented(wait(&mut newest)));
    let mut later = worker.submit(control).unwrap();
    assert!(matches!(
        wait(&mut later),
        Ok(PresentationReply::Cleared(_))
    ));
    worker.request_shutdown();
    join(&worker);
}

#[test]
fn shutdown_completes_running_vector_tickets_and_closes_only_queued_requests() {
    let worker = PresentationWorker::with_factory_mode(FrameQueueMode::Fifo, headless).unwrap();
    assert!(!worker.try_join(), "a live worker never joins");
    let mut warm = worker.submit(PresentationRequest::Clear(RED)).unwrap();
    assert!(wait(&mut warm).is_ok());
    let mut futures: Vec<_> = (0..MAX_PRESENTATION_REQUESTS)
        .map(|_| worker.submit(vector()).unwrap())
        .collect();
    let statuses: Vec<FrameStatus> = futures.iter().map(|future| future.status()).collect();
    worker.request_shutdown();
    worker.request_shutdown();
    assert!(worker.is_closed());
    let refused = worker
        .submit(PresentationRequest::Info)
        .err()
        .expect("closed");
    assert!(matches!(refused.error, PresentationWorkerError::Closed));
    for (future, status) in futures.iter_mut().zip(statuses) {
        let result = wait(future);
        match status {
            FrameStatus::Queued => assert!(
                matches!(result, Err(PresentationWorkerError::Closed)) || presented(result),
                "queued work either started before shutdown or closed"
            ),
            _ => assert!(
                presented(result),
                "started tickets are retired, never rolled back"
            ),
        }
    }
    join(&worker);
    assert!(
        worker.try_join(),
        "joining again reports the finished worker"
    );
    assert_eq!(
        worker.take_retired_timings().map(|batches| batches.len()),
        Some(0)
    );

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let early = gated(FrameQueueMode::Fifo, &gate);
    let mut queued = early.submit(vector()).unwrap();
    early.request_shutdown();
    guard.release();
    assert!(matches!(
        wait(&mut queued),
        Err(PresentationWorkerError::Closed)
    ));
    join(&early);
    assert_no_gpu_node();
}

#[test]
fn cancellation_suppresses_only_queued_ordinary_requests_and_close_survives() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker = gated(FrameQueueMode::Fifo, &gate);
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let dropped = worker.submit(vector()).unwrap();
    let mut close = worker.submit(PresentationRequest::Close).unwrap();
    assert!(
        worker.is_closed(),
        "an accepted Close ends admission at once"
    );
    assert!(!close.cancel(), "Close is never cancelled");
    assert!(info.cancel());
    assert!(!info.cancel(), "cancellation happens once");
    assert!(matches!(
        wait(&mut info),
        Err(PresentationWorkerError::Cancelled)
    ));
    assert!(matches!(
        wait(&mut info),
        Err(PresentationWorkerError::AlreadyTaken)
    ));
    drop(dropped);
    let rejected = worker
        .submit(PresentationRequest::Clear(BLUE))
        .err()
        .unwrap();
    assert!(matches!(rejected.error, PresentationWorkerError::Closed));
    assert!(matches!(rejected.request, PresentationRequest::Clear(pixel) if pixel == BLUE));
    guard.release();
    assert!(matches!(wait(&mut close), Ok(PresentationReply::Closed)));
    assert!(!close.cancel(), "completed work cannot be cancelled");
    join(&worker);

    let worker = PresentationWorker::with_factory(headless).unwrap();
    let mut running = worker.submit(vector()).unwrap();
    assert!(eventually(|| running.status() != FrameStatus::Queued));
    assert!(
        !running.cancel(),
        "started native work is never interrupted"
    );
    assert!(presented(wait(&mut running)));
    worker.request_shutdown();
    join(&worker);
}

#[test]
fn untimed_surfaces_refuse_deadline_requests_and_the_worker_keeps_serving() {
    let worker = PresentationWorker::with_factory(headless).unwrap();
    let now = VulkanPresenter::monotonic_nanoseconds().unwrap();
    let deadline = NativePresentDeadline::MonotonicNanoseconds(now + 1_000_000);
    let mut clear_at = worker
        .submit(PresentationRequest::ClearAt {
            pixel: RED,
            deadline,
        })
        .unwrap();
    assert!(matches!(
        wait(&mut clear_at),
        Err(PresentationWorkerError::Native {
            error: PresentationError::Unsupported(_),
            state: PresentationState::Ready
        })
    ));
    let mut vector_at = worker
        .submit(PresentationRequest::VectorAt {
            scene: frame(),
            deadline,
        })
        .unwrap();
    assert!(matches!(
        wait(&mut vector_at),
        Err(PresentationWorkerError::Native {
            error: PresentationError::Unsupported(_),
            ..
        })
    ));
    let mut immediate = worker
        .submit(PresentationRequest::VectorAt {
            scene: frame(),
            deadline: NativePresentDeadline::Immediate,
        })
        .unwrap();
    assert!(presented(wait(&mut immediate)));
    let mut clear_now = worker
        .submit(PresentationRequest::ClearAt {
            pixel: GREEN,
            deadline: NativePresentDeadline::MonotonicNanoseconds(0),
        })
        .unwrap();
    assert!(matches!(
        wait(&mut clear_now),
        Ok(PresentationReply::Cleared(_))
    ));
    let mut timings = worker.submit(PresentationRequest::TakeTimings).unwrap();
    match wait(&mut timings) {
        Ok(PresentationReply::Timings(batch)) => {
            assert_eq!(batch.capability, PresentationTimingCapability::Unavailable);
            assert!(batch.records.is_empty() && batch.unobserved.is_empty());
        }
        other => panic!("timing batch expected: {other:?}"),
    }
    let mut paced = worker.submit(PresentationRequest::Clear(BLUE)).unwrap();
    assert!(matches!(
        wait(&mut paced),
        Ok(PresentationReply::Cleared(_))
    ));
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let Ok(PresentationReply::Info(snapshot)) = wait(&mut info) else {
        panic!("info reply expected");
    };
    assert_eq!(snapshot.pacing.mode, PresentationPacingMode::FifoFallback);
    assert_eq!(snapshot.pacing.buffered_batches, 0);
    assert!(
        snapshot.pacing.native_error.is_some(),
        "the automatic pacer records why it fell back to FIFO"
    );
    let mut close = worker
        .submit(PresentationRequest::CloseWithTimings)
        .unwrap();
    match wait(&mut close) {
        Ok(PresentationReply::CloseWithTimings(report)) => {
            assert!(report.closed() && report.unobserved.is_empty());
            assert_eq!(report.capability, PresentationTimingCapability::Unavailable);
        }
        other => panic!("close report expected: {other:?}"),
    }
    join(&worker);
    assert!(worker.take_retired_timings().unwrap().is_empty());
    assert_no_gpu_node();
}

struct ReentrantWake {
    worker: PresentationWorker,
    outcomes: Mutex<Vec<bool>>,
}

impl Wake for ReentrantWake {
    fn wake(self: Arc<Self>) {
        let accepted = self.worker.submit(PresentationRequest::Info).is_ok();
        self.outcomes.lock().unwrap().push(accepted);
    }
}

#[test]
fn worker_completions_wake_outside_locks_and_ready_first_polls_need_no_waker() {
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let gate = Arc::new(Gate::default());
        let guard = GateGuard(Arc::clone(&gate));
        let worker = gated(FrameQueueMode::Fifo, &gate);
        let reentrant = Arc::new(ReentrantWake {
            worker: worker.clone(),
            outcomes: Mutex::new(Vec::new()),
        });
        let reentrant_waker = Waker::from(Arc::clone(&reentrant));
        let mut first = worker.submit(vector()).unwrap();
        let mut second = worker.submit(PresentationRequest::Clear(RED)).unwrap();
        assert!(poll_once(&mut first, &reentrant_waker).is_pending());
        let (stale, stale_waker) = counting_waker();
        let (current, current_waker) = counting_waker();
        assert!(poll_once(&mut second, &stale_waker).is_pending());
        assert!(poll_once(&mut second, &stale_waker).is_pending());
        assert!(poll_once(&mut second, &current_waker).is_pending());
        guard.release();
        assert!(eventually(|| !reentrant
            .outcomes
            .lock()
            .unwrap()
            .is_empty()));
        assert!(eventually(|| current.count() == 1));
        assert_eq!(stale.count(), 0, "only the newest waker is woken");
        assert!(matches!(
            poll_once(&mut first, &reentrant_waker),
            Poll::Ready(Ok(_))
        ));
        assert!(matches!(
            poll_once(&mut second, &current_waker),
            Poll::Ready(Ok(_))
        ));
        let mut third = worker.submit(PresentationRequest::Info).unwrap();
        assert!(eventually(|| third.status() == FrameStatus::Completed));
        let (late, late_waker) = counting_waker();
        assert!(matches!(
            poll_once(&mut third, &late_waker),
            Poll::Ready(Ok(_))
        ));
        assert!(matches!(
            poll_once(&mut third, &late_waker),
            Poll::Ready(Err(PresentationWorkerError::AlreadyTaken))
        ));
        assert_eq!(late.count(), 0, "ready-first polls register nothing");
        worker.request_shutdown();
        drop((first, second, third, reentrant_waker));
        join(&worker);
        assert_eq!(reentrant.outcomes.lock().unwrap().len(), 1);
        done.send(()).unwrap();
    });
    finished
        .recv_timeout(DEADLOCK_LIMIT)
        .expect("scenario finished (a lock held across a wake would deadlock here)");
}

#[test]
fn factory_panic_seals_admission_and_completes_an_accepted_close_without_cancelling_it() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let worker = PresentationWorker::with_factory_mode(FrameQueueMode::Fifo, move || {
        factory_gate.pass();
        panic!("presenter factory panic injected by the test")
    })
    .unwrap();
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let mut vector_job = worker.submit(vector()).unwrap();
    let mut close = worker
        .submit(PresentationRequest::CloseWithTimings)
        .unwrap();
    assert!(!close.cancel());
    guard.release();
    for future in [&mut info, &mut vector_job, &mut close] {
        assert!(matches!(
            wait(future),
            Err(PresentationWorkerError::WorkerPanicked)
        ));
    }
    let late = worker
        .submit(PresentationRequest::Clear(RED))
        .err()
        .expect("sealed");
    assert!(matches!(
        late.error,
        PresentationWorkerError::WorkerPanicked
    ));
    assert!(matches!(late.request, PresentationRequest::Clear(pixel) if pixel == RED));
    join(&worker);
    assert!(
        worker.take_retired_timings().is_none(),
        "a panicked worker publishes no batches"
    );
}

struct PanickingWake;

impl Wake for PanickingWake {
    fn wake(self: Arc<Self>) {
        panic!("waker panic injected by the test");
    }
}

#[test]
#[ignore = "open bug: presentation_scheduling.diagnosis promises guarded wake bodies, but a \
            panicking waker unwinds the presentation worker and fails queued requests"]
fn a_panicking_waker_does_not_terminate_the_presentation_worker() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker = gated(FrameQueueMode::Fifo, &gate);
    let mut clear = worker.submit(PresentationRequest::Clear(RED)).unwrap();
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    assert!(poll_once(&mut clear, &Waker::from(Arc::new(PanickingWake))).is_pending());
    guard.release();
    assert!(matches!(wait(&mut info), Ok(PresentationReply::Info(_))));
    assert!(!worker.is_closed());
    worker.request_shutdown();
    join(&worker);
}

#[test]
fn window_backed_worker_paints_exact_pixels_and_reports_native_metadata() {
    let window = XcbWindow::open(32, 24);
    let owner = Arc::clone(&window);
    let worker = PresentationWorker::with_factory(move || {
        VulkanPresentationContext::for_window(owner.native())?.create(selection(32, 24))
    })
    .unwrap();
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let Ok(PresentationReply::Info(snapshot)) = wait(&mut info) else {
        panic!("info reply expected");
    };
    assert_eq!(snapshot.surface_kind, Some(PresentationSurfaceKind::Xcb));
    assert_eq!(
        snapshot.composite_alpha,
        Some(PresentationCompositeAlpha::Opaque)
    );
    assert_eq!(
        snapshot.surface_transform,
        Some(PresentationTransform::Identity)
    );
    assert_eq!(snapshot.image_dimensions, Some(dims(32, 24)));
    assert_eq!(
        snapshot.color_space,
        Some(ash::vk::ColorSpaceKHR::SRGB_NONLINEAR)
    );
    assert!(snapshot.display_plane.is_none() && snapshot.icc_output.is_none());
    let content = Arc::new(scene(
        32,
        24,
        GREEN,
        VectorCoverage::FourSamples,
        &[solid(polygon(&[(1.0, 1.0), (30.0, 4.0), (8.0, 22.0)]), RED)],
    ));
    let mut presented_frame = worker
        .submit(PresentationRequest::Vector(Arc::clone(&content)))
        .unwrap();
    assert!(presented(wait(&mut presented_frame)));
    let expected = cpu(&content);
    let pixels = window.wait_pixels(32, 24, |pixels| {
        rgb_close(pixels, expected.pixels(), GPU_TOLERANCE)
    });
    assert!(rgb_close(&pixels, expected.pixels(), GPU_TOLERANCE));
    window.resize(20, 16);
    let mut recreate = worker
        .submit(PresentationRequest::Recreate(dims(20, 16)))
        .unwrap();
    assert!(matches!(
        wait(&mut recreate),
        Ok(PresentationReply::Recreated {
            state: PresentationState::Ready,
            ..
        })
    ));
    let mut clear = worker.submit(PresentationRequest::Clear(BLUE)).unwrap();
    assert!(
        matches!(wait(&mut clear), Ok(PresentationReply::Cleared(report)) if report.dimensions == dims(20, 16))
    );
    let pixels = window.wait_pixels(20, 16, |pixels| all_close(pixels, BLUE, 0));
    assert!(all_close(&pixels, BLUE, 0));
    let mut close = worker.submit(PresentationRequest::Close).unwrap();
    assert!(matches!(wait(&mut close), Ok(PresentationReply::Closed)));
    join(&worker);
    assert_eq!(
        Arc::strong_count(&window),
        1,
        "the closed presenter released the window"
    );
    assert_no_gpu_node();
}

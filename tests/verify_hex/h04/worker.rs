//! Module: hex_toolkit.tests.verify_hex.h04.worker
//! Purpose: Prove the native presentation worker: caller factory execution, owned Info
//! snapshots, clear/vector/recreate/timing/close replies, bounded admission with latest-pending
//! vector replacement, cancellation, terminal Close, shutdown, factory failure and panic.
//! Created: 2026-11-18
//! Architecture: Factories open lavapipe headless presenters on the worker; gated factories
//! hold the worker before any device exists so admission is observed deterministically.

use crate::hex_h04_present::{headless, opaque_scene};
use crate::hex_h04_support::{BLUE, Gate, GateGuard, RED, dims, wait};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::frame_queue::{FrameQueueMode, FrameStatus};
use hex_toolkit::presentation_worker::{
    MAX_PRESENTATION_REQUESTS, PresentationPacingMode, PresentationReply, PresentationRequest,
    PresentationWorker, PresentationWorkerError,
};
use hex_toolkit::vulkan::presentation::{
    PresentationError, PresentationState, PresentationSurfaceKind, PresentationTimingCapability,
    VulkanPresenter,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

const JOIN_POLL: Duration = Duration::from_millis(2);
const JOIN_LIMIT: Duration = Duration::from_secs(5);

fn join(worker: &PresentationWorker) {
    let deadline = Instant::now() + JOIN_LIMIT;
    while !worker.try_join() {
        assert!(
            Instant::now() < deadline,
            "presentation worker did not exit"
        );
        std::thread::sleep(JOIN_POLL);
    }
}

fn gated(
    mode: FrameQueueMode,
    gate: &Arc<Gate>,
    factory: fn() -> Result<VulkanPresenter, PresentationError>,
) -> PresentationWorker {
    let gate = Arc::clone(gate);
    PresentationWorker::with_factory_mode(mode, move || {
        gate.pass();
        factory()
    })
    .unwrap()
}

fn small_headless() -> Result<VulkanPresenter, PresentationError> {
    Ok(headless(8, 6))
}

fn vector() -> PresentationRequest {
    PresentationRequest::Vector(Arc::new(opaque_scene(8, 6)))
}

#[test]
fn worker_runs_factory_and_native_operations_and_copies_info_snapshots() {
    let worker = PresentationWorker::with_factory(small_headless).unwrap();
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let Ok(PresentationReply::Info(snapshot)) = wait(&mut info) else {
        panic!("info reply expected");
    };
    assert_eq!(
        snapshot.surface_kind,
        Some(PresentationSurfaceKind::Headless)
    );
    assert_eq!(snapshot.dimensions, Some(dims(8, 6)));
    assert_eq!(snapshot.state, PresentationState::Ready);
    assert_eq!(snapshot.output_profile, Some(RgbProfile::Srgb));
    assert!(snapshot.device.as_ref().unwrap().software_device);
    assert_eq!(
        snapshot.timing_capability,
        PresentationTimingCapability::Unavailable
    );
    assert!(snapshot.icc_output.is_none());
    let mut clear = worker.submit(PresentationRequest::Clear(RED)).unwrap();
    assert!(
        matches!(wait(&mut clear), Ok(PresentationReply::Cleared(report)) if report.graphics_completed)
    );
    let mut presented = worker.submit(vector()).unwrap();
    match wait(&mut presented) {
        Ok(PresentationReply::VectorPresented(report)) => {
            assert!(report.presentation.graphics_completed);
            assert_eq!(report.presentation.dimensions, dims(8, 6));
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        wait(&mut presented),
        Err(PresentationWorkerError::AlreadyTaken)
    ));
    let mut refresh = worker.submit(PresentationRequest::RefreshCycle).unwrap();
    assert!(matches!(
        wait(&mut refresh),
        Err(PresentationWorkerError::Native {
            error: PresentationError::Unsupported(_),
            state: PresentationState::Ready
        })
    ));
    let mut timings = worker.submit(PresentationRequest::TakeTimings).unwrap();
    assert!(matches!(
        wait(&mut timings),
        Ok(PresentationReply::Timings(batch))
            if batch.capability == PresentationTimingCapability::Unavailable
    ));
    let mut discard = worker.submit(PresentationRequest::DiscardTimings).unwrap();
    assert!(
        matches!(wait(&mut discard), Ok(PresentationReply::TimingsDiscarded(ids)) if ids.is_empty())
    );
    let mut pacing = worker
        .submit(PresentationRequest::ConfigurePacing(None))
        .unwrap();
    assert!(matches!(
        wait(&mut pacing),
        Ok(PresentationReply::PacingConfigured)
    ));
    let mut recreate = worker
        .submit(PresentationRequest::Recreate(dims(5, 3)))
        .unwrap();
    assert!(matches!(
        wait(&mut recreate),
        Ok(PresentationReply::Recreated { dimensions, state: PresentationState::Ready })
            if dimensions == dims(5, 3)
    ));
    let mut stale = worker.submit(vector()).unwrap();
    assert!(matches!(
        wait(&mut stale),
        Err(PresentationWorkerError::Native {
            error: PresentationError::InvalidSelection,
            ..
        })
    ));
    let mut close = worker.submit(PresentationRequest::Close).unwrap();
    assert!(
        worker.is_closed(),
        "an accepted Close ends admission immediately"
    );
    assert!(!close.cancel(), "Close cannot be cancelled");
    let refused = worker
        .submit(PresentationRequest::Clear(BLUE))
        .err()
        .expect("closed");
    assert!(matches!(refused.error, PresentationWorkerError::Closed));
    assert!(matches!(refused.request, PresentationRequest::Clear(pixel) if pixel == BLUE));
    assert!(matches!(wait(&mut close), Ok(PresentationReply::Closed)));
    join(&worker);
    assert!(worker.take_retired_timings().is_some());
    assert!(
        worker.take_retired_timings().is_none(),
        "retired timings transfer once"
    );
}

#[test]
fn admission_bounds_requests_and_latest_pending_replaces_only_a_trailing_vector() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker = gated(FrameQueueMode::LatestPending, &gate, small_headless);
    assert_eq!(MAX_PRESENTATION_REQUESTS, 3);
    let mut first = worker.submit(vector()).unwrap();
    let mut second = worker.submit(vector()).unwrap();
    assert!(matches!(
        wait(&mut first),
        Err(PresentationWorkerError::Superseded)
    ));
    let info = worker.submit(PresentationRequest::Info).unwrap();
    let mut third = worker.submit(vector()).unwrap();
    let mut newest = worker.submit(vector()).unwrap();
    assert!(
        matches!(wait(&mut third), Err(PresentationWorkerError::Superseded)),
        "a full queue still replaces its trailing vector"
    );
    let rejected = worker
        .submit(PresentationRequest::Clear(RED))
        .err()
        .expect("full");
    assert!(matches!(
        rejected.error,
        PresentationWorkerError::Backpressure
    ));
    assert!(matches!(rejected.request, PresentationRequest::Clear(pixel) if pixel == RED));
    assert_eq!(info.status(), FrameStatus::Queued);
    assert!(info.cancel());
    let mut info = info;
    assert!(matches!(
        wait(&mut info),
        Err(PresentationWorkerError::Cancelled)
    ));
    let mut clear = worker.submit(rejected.request).unwrap();
    guard.release();
    assert!(matches!(
        wait(&mut second),
        Ok(PresentationReply::VectorPresented(_))
    ));
    assert!(matches!(
        wait(&mut newest),
        Ok(PresentationReply::VectorPresented(_))
    ));
    assert!(matches!(
        wait(&mut clear),
        Ok(PresentationReply::Cleared(_))
    ));
    worker.request_shutdown();
    join(&worker);

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let fifo = gated(FrameQueueMode::Fifo, &gate, small_headless);
    let mut accepted: Vec<_> = (0..MAX_PRESENTATION_REQUESTS)
        .map(|_| fifo.submit(vector()).unwrap())
        .collect();
    let rejected = fifo.submit(vector()).err().expect("FIFO never replaces");
    assert!(matches!(
        rejected.error,
        PresentationWorkerError::Backpressure
    ));
    guard.release();
    for future in &mut accepted {
        assert!(matches!(
            wait(future),
            Ok(PresentationReply::VectorPresented(_))
        ));
    }
    let mut close = fifo.submit(PresentationRequest::CloseWithTimings).unwrap();
    match wait(&mut close) {
        Ok(PresentationReply::CloseWithTimings(report)) => assert!(report.closed()),
        other => panic!("unexpected {other:?}"),
    }
    join(&fifo);
}

#[test]
fn factory_failure_panic_and_shutdown_complete_every_observer_with_typed_causes() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let failing = gated(FrameQueueMode::Fifo, &gate, || {
        Err(PresentationError::Unsupported(
            "factory refusal injected by the test",
        ))
    });
    let mut info = failing.submit(PresentationRequest::Info).unwrap();
    let mut clear = failing.submit(PresentationRequest::Clear(RED)).unwrap();
    guard.release();
    for future in [&mut info, &mut clear] {
        match wait(future) {
            Err(PresentationWorkerError::InitializationFailed(error)) => {
                assert!(matches!(*error, PresentationError::Unsupported(_)))
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    let late = failing
        .submit(PresentationRequest::Info)
        .err()
        .expect("terminal");
    assert!(matches!(
        late.error,
        PresentationWorkerError::InitializationFailed(_)
    ));
    join(&failing);

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let panicking = gated(FrameQueueMode::Fifo, &gate, || {
        panic!("presenter factory panic injected by the test")
    });
    let mut orphan = panicking.submit(PresentationRequest::Info).unwrap();
    guard.release();
    assert!(matches!(
        wait(&mut orphan),
        Err(PresentationWorkerError::WorkerPanicked)
    ));
    join(&panicking);

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker = gated(FrameQueueMode::Fifo, &gate, small_headless);
    let mut queued = worker.submit(PresentationRequest::Info).unwrap();
    let mut close = worker.submit(PresentationRequest::Close).unwrap();
    worker.request_shutdown();
    assert!(worker.is_closed());
    assert!(matches!(
        worker
            .submit(PresentationRequest::Info)
            .err()
            .unwrap()
            .error,
        PresentationWorkerError::Closed
    ));
    guard.release();
    assert!(matches!(
        wait(&mut queued),
        Err(PresentationWorkerError::Closed)
    ));
    assert!(
        matches!(wait(&mut close), Ok(PresentationReply::Closed)),
        "accepted Close survives cooperative shutdown"
    );
    join(&worker);

    let dropped = PresentationWorker::with_factory(small_headless).unwrap();
    let close = dropped.submit(PresentationRequest::Close).unwrap();
    let observer = dropped.clone();
    drop(close);
    drop(dropped);
    join(&observer);
    assert!(
        observer.is_closed(),
        "Close ran although its observer was dropped"
    );
}

#[test]
fn pacing_configuration_and_info_snapshots_follow_retained_presenter_state() {
    let worker =
        PresentationWorker::with_factory_pacing(FrameQueueMode::Fifo, None, small_headless)
            .unwrap();
    let mut info = worker.submit(PresentationRequest::Info).unwrap();
    let Ok(PresentationReply::Info(snapshot)) = wait(&mut info) else {
        panic!("info reply expected");
    };
    assert_eq!(snapshot.pacing.mode, PresentationPacingMode::Disabled);
    assert!(snapshot.pacing.render_lead_ns.is_none());
    let mut configure = worker
        .submit(PresentationRequest::ConfigurePacing(Some(
            Default::default(),
        )))
        .unwrap();
    assert!(matches!(
        wait(&mut configure),
        Ok(PresentationReply::PacingConfigured)
    ));
    let mut clear = worker.submit(PresentationRequest::Clear(BLUE)).unwrap();
    assert!(wait(&mut clear).is_ok());
    let mut resized = worker
        .submit(PresentationRequest::Recreate(dims(4, 4)))
        .unwrap();
    assert!(wait(&mut resized).is_ok());
    let mut after = worker.submit(PresentationRequest::Info).unwrap();
    let Ok(PresentationReply::Info(snapshot)) = wait(&mut after) else {
        panic!("info reply expected");
    };
    assert_eq!(snapshot.dimensions, Some(dims(4, 4)));
    assert_eq!(snapshot.image_dimensions, Some(dims(4, 4)));
    assert_ne!(
        snapshot.pacing.mode,
        PresentationPacingMode::Adaptive,
        "without native timing the pacer cannot be adaptive"
    );
    let mut close = worker
        .submit(PresentationRequest::CloseWithTimings)
        .unwrap();
    assert!(
        matches!(wait(&mut close), Ok(PresentationReply::CloseWithTimings(report)) if report.closed())
    );
    join(&worker);
}

//! Module: hex_toolkit.tests.verify_hex.h03b.gpu_life
//! Purpose: Prove the caller-context GPU output pipeline's admission, cancellation, shutdown,
//! Present-history, waiting-scene and cadence lifecycles up to its documented export refusal.
//! Created: 2026-11-25
//! Architecture: A real Present Complete+Idle selection comes from the Xvfb worker (Present is
//! advertised, DRI3 is not). The vector queue is a custom CPU backend, which refuses DMA-BUF
//! export, so every task ends at the Render stage without any GPU or DRI3 work.

use crate::hex_h03b_support::{NATIVE_WAIT, POLL_STEP, wait};
use crate::hex_h04_support::{BLUE, RED, rectangle, scene, solid};
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_pacing::{FrameCadence, FrameFeedback, FramePacingConfig, PacingDecision};
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::renderer::Renderer;
use hex_toolkit::vector_queue::{VectorFrame, VectorFrameQueue, VectorQueueError};
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::dma_buf::VulkanDmaBufFormat;
use hex_toolkit::x11::{
    X11EventMask, X11GpuProtocol, X11GpuProtocolVersion, X11PresentEventMask,
    X11PresentMscSchedule, X11PresentSelection, X11WindowGeometry,
};
use hex_toolkit::x11_output::{
    X11GpuCadence, X11GpuOutput, X11GpuOutputError, X11GpuOutputFuture, X11GpuOutputStatus,
    X11GpuPresentEventEffect, X11GpuPresentState,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult, X11Worker};
use std::sync::Arc;
use std::time::Instant;

const OFFER: X11GpuProtocolVersion = X11GpuProtocolVersion { major: 1, minor: 2 };
const GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 0,
    y: 0,
    width: 8,
    height: 8,
};
const SLOTS: usize = 3;
const FRAME_NS: u64 = 16_000_000;

fn run(worker: &X11Worker, operation: X11Operation) -> X11OperationResult {
    wait(&mut worker.submit(operation).unwrap()).unwrap()
}

/// Worker with a negotiated Present selection on its own window.
fn selection(mask: X11PresentEventMask) -> (X11Worker, X11PresentSelection) {
    let worker = X11Worker::with_factory(|| Ok(crate::hex_h03b_support::connect())).unwrap();
    let window = match run(
        &worker,
        X11Operation::Create {
            geometry: GEOMETRY,
            events: X11EventMask::DEFAULT,
        },
    ) {
        X11OperationResult::Created { window, .. } => window,
        other => panic!("unexpected {other:?}"),
    };
    run(
        &worker,
        X11Operation::QueryGpuProtocol {
            protocol: X11GpuProtocol::Present,
            offered: OFFER,
        },
    );
    match run(&worker, X11Operation::SelectPresentEvents { window, mask }) {
        X11OperationResult::PresentEventsSelected(selection) => (worker, selection),
        other => panic!("unexpected {other:?}"),
    }
}

fn both() -> X11PresentEventMask {
    X11PresentEventMask::COMPLETE.union(X11PresentEventMask::IDLE)
}

/// CPU queue whose backend refuses DMA-BUF export before rendering.
fn refusing_queue(mode: FrameQueueMode) -> VectorFrameQueue {
    VectorFrameQueue::with_factory(mode, || {
        let renderer = Renderer::software();
        Ok(move |scene: &VectorScene| {
            let frame = renderer
                .render_vector(scene)
                .map_err(VectorQueueError::Render)?;
            Ok(VectorFrame {
                frame,
                device: None,
            })
        })
    })
    .unwrap()
}

fn gpu_output(context: &MainContext) -> (X11GpuOutput, X11Worker) {
    let (worker, selection) = selection(both());
    let output = X11GpuOutput::with_queue(
        context.clone(),
        refusing_queue(FrameQueueMode::Fifo),
        worker.clone(),
        selection,
        VulkanDmaBufFormat::Bgra8888,
        None,
    )
    .unwrap();
    (output, worker)
}

fn frame() -> Arc<VectorScene> {
    Arc::new(scene(
        2,
        2,
        BLUE,
        VectorCoverage::Center,
        &[solid(rectangle(0.0, 0.0, 1.0, 1.0), RED)],
    ))
}

fn schedule() -> X11PresentMscSchedule {
    X11PresentMscSchedule::new(0, 0, 0).unwrap()
}

/// Iterates the context until the condition holds or the native bound expires.
fn pump(context: &MainContext, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + NATIVE_WAIT;
    while Instant::now() < deadline {
        context.iteration().unwrap();
        if done() {
            return true;
        }
        std::thread::sleep(POLL_STEP);
    }
    done()
}

fn render_refused(result: Result<impl std::fmt::Debug, X11GpuOutputError>) -> bool {
    matches!(
        result,
        Err(X11GpuOutputError::Render(
            VectorQueueError::DmaBufBackendUnsupported
        ))
    )
}

#[test]
fn admission_cancellation_and_shutdown_bound_three_unfinished_tasks() {
    let context = MainContext::new();
    let (_, complete_only) = selection(X11PresentEventMask::COMPLETE);
    let (worker, _) = selection(both());
    assert!(matches!(
        X11GpuOutput::with_queue(
            context.clone(),
            refusing_queue(FrameQueueMode::Fifo),
            worker,
            complete_only,
            VulkanDmaBufFormat::Bgra8888,
            None,
        ),
        Err(X11GpuOutputError::InvalidSelection)
    ));
    let (output, _worker) = gpu_output(&context);
    assert_eq!(
        output.queue_mode(),
        FrameQueueMode::Fifo,
        "FIFO is the default"
    );
    let mut futures: Vec<X11GpuOutputFuture> = (1..=SLOTS as u32)
        .map(|serial| output.submit(frame(), serial, schedule()).unwrap())
        .collect();
    assert_eq!(output.unfinished(), SLOTS);
    assert!(
        futures
            .iter()
            .all(|future| future.status() == X11GpuOutputStatus::Queued)
    );
    assert!(futures.windows(2).all(|pair| pair[0].id() < pair[1].id()));
    assert!(matches!(
        output.submit(frame(), 9, schedule()),
        Err(X11GpuOutputError::Backpressure)
    ));
    assert!(futures[1].cancel());
    assert!(!futures[1].cancel(), "cancellation is once-only");
    let dropped = futures.remove(2);
    drop(dropped);
    assert!(pump(&context, || output.unfinished() == 0));
    assert!(
        render_refused(wait(&mut futures[0])),
        "the chain stops at the export refusal"
    );
    assert!(matches!(
        wait(&mut futures[0]),
        Err(X11GpuOutputError::AlreadyTaken)
    ));
    assert!(matches!(
        wait(&mut futures[1]),
        Err(X11GpuOutputError::Cancelled)
    ));
    assert_eq!(futures[0].status(), X11GpuOutputStatus::Taken);
    assert!(!futures[0].cancel(), "a taken result cannot be cancelled");

    let mut later = output.submit(frame(), 10, schedule()).unwrap();
    assert!(pump(&context, || later.status() == X11GpuOutputStatus::Completed));
    assert!(
        render_refused(wait(&mut later)),
        "capacity returned after the tasks ended"
    );
    let mut pending = output.submit(frame(), 11, schedule()).unwrap();
    output.request_shutdown();
    assert!(output.is_closed());
    assert!(matches!(
        output.submit(frame(), 12, schedule()),
        Err(X11GpuOutputError::Closed)
    ));
    assert!(pump(&context, || output.unfinished() == 0));
    assert!(
        matches!(wait(&mut pending), Err(X11GpuOutputError::Closed)),
        "a started task observes the closure before rendering"
    );

    let (abandoned, _abandoned_worker) = gpu_output(&context);
    let mut orphan = abandoned.submit(frame(), 1, schedule()).unwrap();
    drop(abandoned);
    assert!(pump(&context, || orphan.status()
        == X11GpuOutputStatus::Completed));
    assert!(matches!(wait(&mut orphan), Err(X11GpuOutputError::Closed)));
}

#[test]
fn tracked_histories_enforce_serial_order_and_hold_capacity_until_taken() {
    let context = MainContext::new();
    let (output, _worker) = gpu_output(&context);
    output.enable_present_tracking();
    assert!(matches!(
        output.submit(frame(), 0, schedule()),
        Err(X11GpuOutputError::PresentSerialOrder)
    ));
    let mut first = output.submit(frame(), 5, schedule()).unwrap();
    for stale in [5, 4] {
        assert!(matches!(
            output.submit(frame(), stale, schedule()),
            Err(X11GpuOutputError::PresentSerialOrder)
        ));
    }
    assert_eq!(
        output.present_progress(5).unwrap().state(),
        X11GpuPresentState::Preparing
    );
    assert!(
        output.take_present_progress(5).is_none(),
        "an unfinished history is not taken"
    );
    assert!(output.abandon_present_progress(5).is_none());
    let mut waiting = Box::pin(output.wait_present_progress(5));
    assert!(
        crate::hex_h01_support::poll_once(
            &mut waiting,
            &crate::hex_h01_support::counting_waker().1
        )
        .is_pending()
    );
    let mut second = output.submit(frame(), 6, schedule()).unwrap();
    let mut third = output.submit(frame(), 7, schedule()).unwrap();
    assert!(pump(&context, || output.unfinished() == 0));
    for future in [&mut first, &mut second, &mut third] {
        assert!(render_refused(wait(future)));
    }
    assert!(
        matches!(
            output.submit(frame(), 8, schedule()),
            Err(X11GpuOutputError::Backpressure)
        ),
        "finished but uncollected histories still occupy capacity"
    );
    let history = output.present_progress(6).unwrap();
    assert_eq!(history.state(), X11GpuPresentState::NotSubmitted);
    assert!(history.pipeline_finished && !history.dispatch_accepted);
    assert_eq!((history.pixmap, history.request), (None, None));
    let transferred = wait(&mut waiting).unwrap();
    assert_eq!(
        (transferred.serial, transferred.state()),
        (5, X11GpuPresentState::NotSubmitted)
    );
    assert!(
        output.present_progress(5).is_none(),
        "the future took the history once"
    );
    assert!(matches!(
        wait(&mut Box::pin(output.wait_present_progress(5))),
        Err(X11GpuOutputError::MissingHistory)
    ));
    let mut fourth = output.submit(frame(), 8, schedule()).unwrap();
    assert_eq!(output.take_present_progress(6).unwrap().serial, 6);
    assert!(output.take_present_progress(6).is_none());
    assert_eq!(output.abandon_present_progress(7).unwrap().serial, 7);
    assert!(pump(&context, || output.unfinished() == 0));
    assert!(render_refused(wait(&mut fourth)));
    let mut closing = Box::pin(output.wait_present_progress(8));
    assert_eq!(wait(&mut closing).unwrap().serial, 8);
    let mut fifth = output.submit(frame(), 9, schedule()).unwrap();
    let mut pending_history = Box::pin(output.wait_present_progress(9));
    output.request_shutdown();
    assert!(pump(&context, || output.unfinished() == 0));
    assert!(matches!(wait(&mut fifth), Err(X11GpuOutputError::Closed)));
    match wait(&mut pending_history) {
        Ok(history) => assert_eq!(history.state(), X11GpuPresentState::NotSubmitted),
        Err(error) => assert!(matches!(error, X11GpuOutputError::Closed), "{error:?}"),
    }
}

#[test]
fn latest_pending_replaces_only_the_waiting_scene_and_shutdown_ends_it() {
    let context = MainContext::new();
    let (output, _worker) = gpu_output(&context);
    output.configure_queue_mode(FrameQueueMode::LatestPending);
    assert!(matches!(
        output.submit(frame(), 0, schedule()),
        Err(X11GpuOutputError::PresentSerialOrder)
    ));
    let mut started: Vec<_> = (1..=SLOTS as u32)
        .map(|serial| output.submit(frame(), serial, schedule()).unwrap())
        .collect();
    let mut superseded = output.submit(frame(), 10, schedule()).unwrap();
    assert_eq!(
        output.unfinished(),
        SLOTS,
        "the newest scene waits outside the slots"
    );
    let mut newest = output.submit(frame(), 11, schedule()).unwrap();
    assert!(matches!(
        wait(&mut superseded),
        Err(X11GpuOutputError::Superseded)
    ));
    assert!(matches!(
        output.submit(frame(), 11, schedule()),
        Err(X11GpuOutputError::PresentSerialOrder)
    ));
    assert!(pump(&context, || newest.status()
        == X11GpuOutputStatus::Completed));
    for future in &mut started {
        assert!(render_refused(wait(future)));
    }
    assert!(
        render_refused(wait(&mut newest)),
        "the waiting scene was promoted when a slot freed"
    );

    let mut busy: Vec<_> = (20..20 + SLOTS as u32)
        .map(|serial| output.submit(frame(), serial, schedule()).unwrap())
        .collect();
    let cancelled = output.submit(frame(), 30, schedule()).unwrap();
    assert!(cancelled.cancel(), "a waiting scene can be cancelled");
    let mut waiting = output.submit(frame(), 31, schedule()).unwrap();
    output.request_shutdown();
    assert!(matches!(wait(&mut waiting), Err(X11GpuOutputError::Closed)));
    assert!(pump(&context, || output.unfinished() == 0));
    for future in &mut busy {
        assert!(matches!(wait(future), Err(X11GpuOutputError::Closed)));
    }
}

#[test]
fn present_events_from_the_worker_pump_are_classified_without_tracked_pixmaps() {
    let context = MainContext::new();
    let (output, worker) = gpu_output(&context);
    output.enable_present_tracking();
    let selection = match run(
        &worker,
        X11Operation::SelectPresentEvents {
            window: match run(
                &worker,
                X11Operation::Create {
                    geometry: GEOMETRY,
                    events: X11EventMask::DEFAULT,
                },
            ) {
                X11OperationResult::Created { window, .. } => window,
                other => panic!("unexpected {other:?}"),
            },
            mask: both(),
        },
    ) {
        X11OperationResult::PresentEventsSelected(selection) => selection,
        other => panic!("unexpected {other:?}"),
    };
    let mut submitted = output.submit(frame(), 1, schedule()).unwrap();
    assert!(pump(&context, || submitted.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut submitted)));
    run(
        &worker,
        X11Operation::NotifyPresentMsc {
            selection,
            serial: 1,
            schedule: schedule(),
        },
    );
    let mut effects = Vec::new();
    let deadline = Instant::now() + NATIVE_WAIT;
    while effects.is_empty() && Instant::now() < deadline {
        let report = wait(&mut Box::pin(output.poll_present_events(8))).unwrap();
        assert_eq!(report.native.maximum, 8);
        for event in &report.events {
            assert!(event.message_index < report.native.messages.len());
            effects.push(*event.effect.as_ref().unwrap());
        }
        std::thread::sleep(POLL_STEP);
    }
    assert_eq!(
        effects,
        vec![X11GpuPresentEventEffect::Unrelated],
        "another selection's NotifyMSC completion is routed back unrelated"
    );
    assert!(matches!(
        wait(&mut Box::pin(output.poll_present_events(0))),
        Err(X11GpuOutputError::Native { .. })
    ));
    let history = output.present_progress(1).unwrap();
    assert_eq!(
        history.state(),
        X11GpuPresentState::NotSubmitted,
        "no event changes it"
    );
    assert_eq!(history.duplicates, 0);
}

#[test]
fn cadence_opportunities_bind_once_and_complete_as_dropped_on_refusal() {
    let context = MainContext::new();
    let (output, _worker) = gpu_output(&context);
    let config =
        FramePacingConfig::new(FrameCadence::from_interval_ns(FRAME_NS).unwrap(), 0, 4).unwrap();
    let mut cadence = X11GpuCadence::new(&output, config, 0).unwrap();
    assert!(matches!(cadence.reset(0), Ok(())));
    let opportunity = match cadence.request(FRAME_NS).unwrap() {
        PacingDecision::Ready(opportunity) => opportunity,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(cadence.outstanding(), Some(opportunity));
    assert!(matches!(
        cadence.request(FRAME_NS + 1).unwrap(),
        PacingDecision::Outstanding(_)
    ));
    assert!(matches!(
        cadence.finish_not_submitted(FRAME_NS),
        Err(X11GpuOutputError::NoSubmission)
    ));
    assert!(matches!(
        cadence.reset(0),
        Err(X11GpuOutputError::OutstandingOpportunity)
    ));
    let mut future = cadence.submit(opportunity, frame(), 1, schedule()).unwrap();
    let association = cadence.association().unwrap();
    assert_eq!(
        (association.opportunity, association.serial),
        (opportunity, 1)
    );
    assert_eq!(association.output_id, future.id());
    assert!(matches!(
        cadence.submit(opportunity, frame(), 2, schedule()),
        Err(X11GpuOutputError::AlreadySubmitted)
    ));
    assert!(matches!(
        cadence.finish_observed(FRAME_NS, FrameFeedback::Presented),
        Err(X11GpuOutputError::HistoryPending)
    ));
    assert!(pump(&context, || future.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut future)));
    assert!(
        matches!(
            cadence.finish_observed(2 * FRAME_NS, FrameFeedback::Presented),
            Err(X11GpuOutputError::HistoryPending)
        ),
        "a never-submitted frame cannot complete as observed"
    );
    let completion = cadence.finish_not_submitted(2 * FRAME_NS).unwrap();
    assert_eq!(completion.pacing.feedback, FrameFeedback::Dropped);
    assert_eq!(completion.association, Some(association));
    assert_eq!(
        completion.history.map(|history| history.state()),
        Some(X11GpuPresentState::NotSubmitted)
    );
    assert!(cadence.association().is_none() && cadence.outstanding().is_none());
    let metrics = cadence.metrics();
    assert_eq!(
        (
            metrics.issued_frames,
            metrics.dropped_frames,
            metrics.presented_frames
        ),
        (1, 1, 0)
    );
    assert!(
        output.present_progress(1).is_none(),
        "the completion took the history"
    );

    let next = match cadence.request(3 * FRAME_NS).unwrap() {
        PacingDecision::Ready(opportunity) => opportunity,
        other => panic!("unexpected {other:?}"),
    };
    assert!(matches!(
        cadence.submit(opportunity, frame(), 2, schedule()),
        Err(X11GpuOutputError::UnknownOpportunity)
    ));
    let abandoned = cadence.abandon(3 * FRAME_NS).unwrap();
    assert_eq!(abandoned.pacing.opportunity, next);
    assert!(abandoned.association.is_none() && abandoned.history.is_none());
    assert!(matches!(
        cadence.abandon(3 * FRAME_NS),
        Err(X11GpuOutputError::UnknownOpportunity)
    ));
    cadence.reset(10 * FRAME_NS).unwrap();
    assert!(matches!(
        cadence.request(10 * FRAME_NS).unwrap(),
        PacingDecision::Wait { .. } | PacingDecision::Ready(_)
    ));
    let fresh = cadence.metrics();
    assert_eq!(
        (fresh.issued_frames, fresh.dropped_frames),
        (u64::from(matches!(cadence.outstanding(), Some(_))), 0),
        "a reset timeline starts with fresh policy metrics"
    );
}

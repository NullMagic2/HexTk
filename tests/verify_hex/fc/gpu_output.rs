//! Module: hex_toolkit.tests.verify_hex.fc.gpu_output
//! Purpose: Prove the caller-context GPU output's history claims, waiting statistics, parked
//! present polls and interrupted-task recovery: claims hold one tracked slot against manual and
//! cadence collection, statistics separate waiting input from promoted leases, a dropped poll
//! observer parks its exact child for resume, and an interrupted task keeps its accepted child,
//! scene and lease for direct recovery or permanent quarantine.
//! Created: 2026-12-02
//! Architecture: Real Present selections on the runner's Xvfb with CPU vector queues that refuse
//! DMA-BUF export (held at a gate where needed), so no GPU, DRI3 or udmabuf work runs; the test
//! drives the MainContext and polls futures by hand.

use crate::hex_a4_support::{
    Gate, GateGuard, SLOTS, counting_waker, frame, gated_queue, gpu_output, output_on, poll_once,
    pump, render_refused, run, schedule, settle, wait,
};
use crate::hex_h03b_support::{NATIVE_WAIT, atom, connect};
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_pacing::{FrameCadence, FramePacingConfig, PacingDecision};
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::vector_queue::{VectorFrameQueue, VectorQueueError};
use hex_toolkit::vulkan::dma_buf::VulkanDmaBufFormat;
use hex_toolkit::x11::{X11EventMask, X11PropertyData, X11WindowGeometry};
use hex_toolkit::x11_output::{
    X11GpuCadence, X11GpuOutputError, X11GpuOutputStage, X11GpuOutputStatus,
    X11GpuPresentPollState, X11GpuPresentState, X11GpuRecoveredChild, X11GpuWaitingScene,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult, X11OperationStatus};
use std::sync::Arc;
use std::task::{Wake, Waker};
use std::time::{Duration, Instant};

const FRAME_NS: u64 = 16_000_000;
const LATENCY_WINDOW: usize = 4;
const POLL_MAXIMUM: usize = 8;
const STATUS_STEP: Duration = Duration::from_millis(2);
const BLOCKER: X11WindowGeometry = X11WindowGeometry {
    x: 0,
    y: 0,
    width: 4,
    height: 4,
};

struct PanickingWake;

impl Wake for PanickingWake {
    fn wake(self: Arc<Self>) {
        panic!("waker panic injected by the test");
    }
}

fn held_queue() -> (VectorFrameQueue, GateGuard) {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    (gated_queue(FrameQueueMode::Fifo, gate), guard)
}

fn eventually(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + NATIVE_WAIT;
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        std::thread::sleep(STATUS_STEP);
    }
    done()
}

#[test]
fn history_claims_hold_one_tracked_slot_against_manual_and_cadence_collection() {
    let context = MainContext::new();
    let (output, _worker) = gpu_output(&context);
    output.enable_present_tracking();
    output.configure_queue_mode(FrameQueueMode::LatestPending);
    let mut started: Vec<_> = (1..=SLOTS as u32)
        .map(|serial| output.submit(frame(), serial, schedule()).unwrap())
        .collect();
    let mut waiting = output.submit(frame(), 4, schedule()).unwrap();
    assert!(pump(&context, || output.unfinished() == 0));
    for future in &mut started {
        assert!(render_refused(wait(future)));
    }
    assert!(matches!(
        output.claim_present_history(4),
        Err(X11GpuOutputError::NotPromoted)
    ));
    assert!(matches!(
        output.claim_present_history(99),
        Err(X11GpuOutputError::MissingHistory)
    ));
    let mut first = output.claim_present_history(1).unwrap();
    assert_eq!((first.serial(), first.output_id()), (1, started[0].id()));
    assert!(matches!(
        output.claim_present_history(1),
        Err(X11GpuOutputError::HistoryClaimed)
    ));
    assert!(output.take_present_progress(1).is_none());
    assert!(output.abandon_present_progress(1).is_none());
    assert!(matches!(
        wait(&mut Box::pin(output.wait_present_progress(1))),
        Err(X11GpuOutputError::HistoryClaimed)
    ));
    assert!(
        output.present_progress(1).is_some(),
        "peeking stays allowed"
    );
    let history = wait(&mut first).unwrap();
    assert_eq!(
        (history.serial, history.state()),
        (1, X11GpuPresentState::NotSubmitted)
    );
    assert!(matches!(
        wait(&mut first),
        Err(X11GpuOutputError::AlreadyTaken)
    ));
    assert!(pump(&context, || waiting.status()
        == X11GpuOutputStatus::Completed));
    assert!(
        render_refused(wait(&mut waiting)),
        "the claim's collection promoted the waiting scene"
    );
    let dropped = output.claim_present_history(2).unwrap();
    drop(dropped);
    assert_eq!(
        output.take_present_progress(2).unwrap().serial,
        2,
        "dropping a claim releases its slot"
    );

    let mut closing = output.claim_present_history(3).unwrap();
    output.request_shutdown();
    assert_eq!(
        wait(&mut closing).unwrap().serial,
        3,
        "a ready history wins over closure while the output exists"
    );
    let mut orphan = output.claim_present_history(4).unwrap();
    drop(output);
    assert!(matches!(wait(&mut orphan), Err(X11GpuOutputError::Closed)));
}

#[test]
fn cadence_completion_refuses_a_claimed_history_before_the_pacer_commits() {
    let context = MainContext::new();
    let (output, _worker) = gpu_output(&context);
    let config = FramePacingConfig::new(
        FrameCadence::from_interval_ns(FRAME_NS).unwrap(),
        0,
        LATENCY_WINDOW,
    )
    .unwrap();
    let mut cadence = X11GpuCadence::new(&output, config, FRAME_NS).unwrap();
    let opportunity = match cadence.request(2 * FRAME_NS).unwrap() {
        PacingDecision::Ready(opportunity) => opportunity,
        other => panic!("unexpected {other:?}"),
    };
    let mut future = cadence.submit(opportunity, frame(), 1, schedule()).unwrap();
    assert!(pump(&context, || future.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut future)));
    let claim = output.claim_present_history(1).unwrap();
    assert!(matches!(
        cadence.finish_not_submitted(3 * FRAME_NS),
        Err(X11GpuOutputError::HistoryClaimed)
    ));
    assert!(matches!(
        cadence.abandon(3 * FRAME_NS),
        Err(X11GpuOutputError::HistoryClaimed)
    ));
    assert_eq!(
        cadence.outstanding(),
        Some(opportunity),
        "the pacer did not commit"
    );
    drop(claim);
    let completion = cadence.finish_not_submitted(3 * FRAME_NS).unwrap();
    assert_eq!(completion.history.unwrap().serial, 1);
    output.request_shutdown();
}

#[test]
fn waiting_statistics_separate_queued_input_from_promoted_leases_and_count_waker_panics() {
    let context = MainContext::new();
    let (queue, guard) = held_queue();
    let (output, _worker) = output_on(&context, queue.clone(), VulkanDmaBufFormat::Bgra8888);
    output.enable_present_tracking();
    output.configure_queue_mode(FrameQueueMode::LatestPending);
    let blockers: Vec<_> = (0..SLOTS).map(|_| queue.submit(frame()).unwrap()).collect();
    let mut started: Vec<_> = (1..=SLOTS as u32)
        .map(|serial| output.submit(frame(), serial, schedule()).unwrap())
        .collect();
    settle(&context);
    let stats = output.waiting_statistics();
    assert_eq!(stats.promoted, SLOTS, "three promoted tasks hold leases");
    assert_eq!(stats.waiting, None);
    assert!(
        stats.render_capacity_waits >= SLOTS as u64,
        "each task met a full render queue: {stats:?}"
    );
    let custom = schedule();
    let mut replaced = output.submit(frame(), 4, custom).unwrap();
    let mut newest = output.submit(frame(), 5, custom).unwrap();
    let stats = output.waiting_statistics();
    assert_eq!(
        stats.waiting,
        Some(X11GpuWaitingScene {
            output_id: newest.id(),
            serial: 5,
            schedule: custom,
        }),
        "the original requested serial and schedule of queued input"
    );
    assert_eq!((stats.entered_waiting, stats.superseded), (2, 1));
    assert!(matches!(
        wait(&mut replaced),
        Err(X11GpuOutputError::Superseded)
    ));
    assert!(newest.cancel());
    let stats = output.waiting_statistics();
    assert_eq!((stats.waiting, stats.cancelled_waiting), (None, 1));
    let mut promoted = output.submit(frame(), 6, schedule()).unwrap();

    let mut claim = output.claim_present_history(1).unwrap();
    assert!(poll_once(&mut claim, &Waker::from(Arc::new(PanickingWake))).is_pending());
    guard.release();
    assert!(pump(&context, || output.unfinished() == 0));
    for future in &mut started {
        assert!(render_refused(wait(future)));
    }
    assert!(
        output.waiting_statistics().waker_panics >= 1,
        "a panicking history waker was contained and counted"
    );
    assert!(wait(&mut claim).is_ok());
    assert!(pump(&context, || promoted.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut promoted)));
    let stats = output.waiting_statistics();
    assert_eq!(stats.promoted_from_waiting, 1);
    assert_eq!(stats.promoted, 0);
    drop(blockers);

    let mut last = output.submit(frame(), 7, schedule()).unwrap();
    assert_eq!(
        output
            .waiting_statistics()
            .waiting
            .map(|scene| scene.serial),
        Some(7)
    );
    output.request_shutdown();
    assert!(matches!(wait(&mut last), Err(X11GpuOutputError::Closed)));
    let stats = output.waiting_statistics();
    assert_eq!((stats.waiting, stats.closed_waiting), (None, 1));
    assert_eq!(stats.entered_waiting, 4, "counters persist after closure");
}

#[test]
fn a_dropped_present_poll_parks_its_exact_child_for_resume_and_teardown_keeps_it() {
    let context = MainContext::new();
    let (output, worker) = gpu_output(&context);
    let blocker = match run(
        &worker,
        X11Operation::Create {
            geometry: BLOCKER,
            events: X11EventMask::PROPERTY_CHANGED,
        },
    ) {
        X11OperationResult::Created { window, .. } => window,
        other => panic!("unexpected {other:?}"),
    };
    run(&worker, X11Operation::Synchronize);
    let mut observer = connect();
    let mut release = || {
        let target = observer.peer_window(blocker.id()).unwrap();
        let property = atom(&mut observer, "HEX_FC_POLL");
        let kind = atom(&mut observer, "STRING");
        observer
            .change_peer_property(
                target,
                property,
                kind,
                &X11PropertyData::from_bytes(b"go".to_vec()).unwrap(),
            )
            .unwrap();
        observer.synchronize().unwrap();
    };
    assert_eq!(output.present_poll_state(), X11GpuPresentPollState::Idle);
    assert!(matches!(
        output.resume_present_poll(),
        Err(X11GpuOutputError::NoParkedPresentPoll)
    ));

    let mut hold = worker.submit(X11Operation::ReadNextMessage).unwrap();
    assert!(eventually(|| hold.status() == X11OperationStatus::Running));
    let mut active = output.begin_present_poll(POLL_MAXIMUM).unwrap();
    assert_eq!(output.present_poll_state(), X11GpuPresentPollState::Active);
    assert!(matches!(
        output.begin_present_poll(POLL_MAXIMUM),
        Err(X11GpuOutputError::PresentPollBusy)
    ));
    assert!(poll_once(&mut active, &counting_waker().1).is_pending());
    drop(active);
    assert_eq!(
        output.present_poll_state(),
        X11GpuPresentPollState::Parked { ready: false }
    );
    assert!(matches!(
        output.begin_present_poll(POLL_MAXIMUM),
        Err(X11GpuOutputError::PresentPollBusy)
    ));
    release();
    assert!(wait(&mut hold).is_ok());
    assert!(
        eventually(|| output.present_poll_state() == X11GpuPresentPollState::Parked { ready: true }),
        "the detached relay records the finished child"
    );
    let mut resumed = output.resume_present_poll().unwrap();
    assert_eq!(output.present_poll_state(), X11GpuPresentPollState::Active);
    let report = wait(&mut resumed).unwrap();
    assert!(report.native.messages.len() <= POLL_MAXIMUM);
    assert_eq!(output.present_poll_state(), X11GpuPresentPollState::Idle);
    assert!(matches!(
        wait(&mut resumed),
        Err(X11GpuOutputError::AlreadyTaken)
    ));

    let finished = output.begin_present_poll(POLL_MAXIMUM).unwrap();
    let mut sync = worker.submit(X11Operation::Synchronize).unwrap();
    assert!(wait(&mut sync).is_ok(), "the earlier poll job has run");
    drop(finished);
    assert_eq!(
        output.present_poll_state(),
        X11GpuPresentPollState::Parked { ready: true },
        "a completed child parks with its collected result"
    );
    assert!(wait(&mut output.resume_present_poll().unwrap()).is_ok());

    let mut hold = worker.submit(X11Operation::ReadNextMessage).unwrap();
    assert!(eventually(|| hold.status() == X11OperationStatus::Running));
    let mut pending = output.begin_present_poll(POLL_MAXIMUM).unwrap();
    assert!(poll_once(&mut pending, &counting_waker().1).is_pending());
    drop(pending);
    drop(output);
    release();
    assert!(wait(&mut hold).is_ok());
    let mut after = worker.submit(X11Operation::Synchronize).unwrap();
    assert!(
        wait(&mut after).is_ok(),
        "the retained child neither hangs nor breaks the worker"
    );
    worker.request_shutdown();
    drop(context);
}

#[test]
fn interrupted_tasks_keep_their_child_scene_and_lease_for_recovery_or_quarantine() {
    let context = MainContext::new();
    let (queue, guard) = held_queue();
    let (output, _worker) = output_on(&context, queue.clone(), VulkanDmaBufFormat::Bgra8888);
    output.enable_present_tracking();
    let mut blocker = queue.submit(frame()).unwrap();
    let scene = frame();
    let mut first = output.submit(Arc::clone(&scene), 1, schedule()).unwrap();
    settle(&context);
    assert_eq!(first.status(), X11GpuOutputStatus::Rendering);
    assert!(first.interrupt(), "the running context task is cancelled");
    assert!(matches!(
        wait(&mut first),
        Err(X11GpuOutputError::Interrupted)
    ));
    assert!(!first.interrupt(), "no task remains");
    assert_eq!(output.unfinished(), 1, "the lease stays held");
    let mut tasks = output.take_interrupted();
    assert!(output.take_interrupted().is_empty(), "taken once");
    let task = tasks.pop().unwrap();
    assert_eq!((task.serial(), task.output_id()), (1, first.id()));
    assert_eq!(task.stage(), X11GpuOutputStage::Render);
    assert!(
        Arc::ptr_eq(&task.scene(), &scene),
        "the exact scene is retained"
    );
    assert_eq!(task.pixmap(), None);
    assert!(task.unresolved());
    output.request_shutdown();
    assert!(
        output.is_closed(),
        "shutdown is admitted with an interrupted lease"
    );
    assert_eq!(output.unfinished(), 1);
    guard.release();
    assert!(wait(&mut blocker).is_ok());
    let recovery = wait(&mut Box::pin(task.recover()));
    assert_eq!(recovery.serial, 1);
    assert!(Arc::ptr_eq(&recovery.scene, &scene));
    assert!(
        matches!(
            recovery.child,
            Some(X11GpuRecoveredChild::Render(Err(
                VectorQueueError::DmaBufBackendUnsupported
            )))
        ),
        "the retained child's original result: {:?}",
        recovery.child
    );
    assert!(recovery.cleanup.is_none(), "nothing was imported");
    assert_eq!(output.unfinished(), 0, "recovery released the lease");
    assert_eq!(
        output.abandon_present_progress(1).unwrap().state(),
        X11GpuPresentState::NotSubmitted
    );
}

#[test]
fn abandoned_interrupts_release_resolved_work_and_quarantine_unresolved_work_for_good() {
    let context = MainContext::new();
    let (queue, guard) = held_queue();
    let (output, _worker) = output_on(&context, queue.clone(), VulkanDmaBufFormat::Bgra8888);
    let full: Vec<_> = (0..SLOTS).map(|_| queue.submit(frame()).unwrap()).collect();
    let mut parked = output.submit(frame(), 1, schedule()).unwrap();
    settle(&context);
    assert!(output.waiting_statistics().render_capacity_waits >= 1);
    assert!(parked.interrupt());
    assert!(
        matches!(wait(&mut parked), Err(X11GpuOutputError::Closed)),
        "a task with no accepted native work just ends"
    );
    assert!(output.take_interrupted().is_empty());
    assert_eq!(output.unfinished(), 0);
    guard.release();
    for mut job in full {
        assert!(wait(&mut job).is_ok());
    }

    let (queue, guard) = held_queue();
    let (output, _worker) = output_on(&context, queue.clone(), VulkanDmaBufFormat::Bgra8888);
    let mut blocker = queue.submit(frame()).unwrap();
    let mut resolved = output.submit(frame(), 1, schedule()).unwrap();
    let mut stuck = output.submit(frame(), 2, schedule()).unwrap();
    settle(&context);
    assert!(resolved.interrupt() && stuck.interrupt());
    assert!(matches!(
        wait(&mut resolved),
        Err(X11GpuOutputError::Interrupted)
    ));
    assert!(matches!(
        wait(&mut stuck),
        Err(X11GpuOutputError::Interrupted)
    ));
    let mut tasks = output.take_interrupted();
    assert_eq!(tasks.len(), 2);
    let second = tasks.pop().unwrap();
    let first = tasks.pop().unwrap();
    assert!(second.unresolved());
    assert!(second.abandon(), "unresolved native work is quarantined");
    assert_eq!(output.quarantined(), 1);
    guard.release();
    assert!(wait(&mut blocker).is_ok());
    assert!(eventually(|| !first.unresolved()));
    assert!(!first.abandon(), "a resolved child just releases its lease");
    settle(&context);
    assert_eq!(
        output.unfinished(),
        1,
        "the quarantined lease is never reclaimed"
    );
    let refused: Vec<_> = (0..SLOTS)
        .map(|serial| output.submit(frame(), 10 + serial as u32, schedule()))
        .collect();
    assert!(
        matches!(refused.last(), Some(Err(X11GpuOutputError::Backpressure))),
        "capacity stays reduced by the quarantine"
    );
    for future in refused.into_iter().flatten() {
        let mut future = future;
        assert!(pump(&context, || future.status()
            == X11GpuOutputStatus::Completed));
        assert!(render_refused(wait(&mut future)));
    }
    assert_eq!(output.quarantined(), 1);
    assert_eq!(output.unfinished(), 1);
    output.request_shutdown();
    assert_eq!(output.quarantined(), 1, "shutdown keeps the quarantine");
}

//! Module: hex_toolkit.tests.verify_hex.a4.gpu_cadence
//! Purpose: Prove the caller-clock GPU cadence adapter's refusals and lifecycles: refused clock,
//! output and completion calls leave the opportunity, association and history exact; cancelled,
//! closed and abandoned submissions keep their histories independently owned.
//! Created: 2026-11-29
//! Architecture: A tracked GPU output over a real Xvfb Present selection and a CPU vector queue
//! that refuses DMA-BUF export, so every association finishes NotSubmitted; the test supplies
//! every caller-clock timestamp and drives the MainContext.

use crate::hex_a4_support::{frame, gpu_output, pump, render_refused, schedule, wait};
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_pacing::{
    FrameCadence, FrameFeedback, FrameOpportunity, FramePacingConfig, FramePacingError,
    PacingDecision,
};
use hex_toolkit::x11_output::{
    X11GpuCadence, X11GpuOutputError, X11GpuOutputStatus, X11GpuPresentState,
};

const FRAME_NS: u64 = 16_000_000;
const LATENCY_WINDOW: usize = 4;

fn config() -> FramePacingConfig {
    FramePacingConfig::new(
        FrameCadence::from_interval_ns(FRAME_NS).unwrap(),
        0,
        LATENCY_WINDOW,
    )
    .unwrap()
}

fn ready(cadence: &mut X11GpuCadence, now_ns: u64) -> FrameOpportunity {
    match cadence.request(now_ns).unwrap() {
        PacingDecision::Ready(opportunity) => opportunity,
        other => panic!("unexpected {other:?}"),
    }
}

fn pacing(result: Result<impl std::fmt::Debug, X11GpuOutputError>, expected: FramePacingError) {
    match result {
        Err(X11GpuOutputError::Pacing(error)) => assert_eq!(error, expected),
        other => panic!("expected {expected:?}, got {other:?}"),
    }
}

#[test]
fn refused_clock_output_and_completion_calls_leave_the_opportunity_and_association_exact() {
    let context = MainContext::new();
    let (untracked, _untracked_worker) = gpu_output(&context);
    pacing(
        X11GpuCadence::new(&untracked, config(), u64::MAX).map(|_| ()),
        FramePacingError::TimeOverflow,
    );
    let mut accepted = untracked.submit(frame(), 0, schedule()).unwrap();
    assert!(
        untracked.present_progress(0).is_none(),
        "a refused cadence enabled no tracking"
    );
    assert!(pump(&context, || accepted.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut accepted)));

    let (output, _worker) = gpu_output(&context);
    let mut cadence = X11GpuCadence::new(&output, config(), FRAME_NS).unwrap();
    let opportunity = ready(&mut cadence, 2 * FRAME_NS);
    pacing(
        cadence.request(FRAME_NS),
        FramePacingError::TimeWentBackwards,
    );
    assert_eq!(cadence.outstanding(), Some(opportunity));
    assert!(
        matches!(
            cadence.submit(opportunity, frame(), 0, schedule()),
            Err(X11GpuOutputError::PresentSerialOrder)
        ),
        "the cadence enabled serial-ordered tracking"
    );
    assert!(
        cadence.association().is_none(),
        "a refused output admission binds nothing"
    );
    assert_eq!(cadence.outstanding(), Some(opportunity));
    let mut future = cadence.submit(opportunity, frame(), 4, schedule()).unwrap();
    let association = cadence.association().unwrap();
    assert_eq!(
        (association.serial, association.output_id),
        (4, future.id())
    );
    assert!(pump(&context, || future.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut future)));
    pacing(
        cadence.finish_not_submitted(FRAME_NS),
        FramePacingError::TimeWentBackwards,
    );
    assert_eq!(
        cadence.association(),
        Some(association),
        "a clock refusal keeps the association"
    );
    assert_eq!(
        output.present_progress(4).unwrap().state(),
        X11GpuPresentState::NotSubmitted,
        "and the history"
    );
    pacing(
        cadence.abandon(FRAME_NS),
        FramePacingError::TimeWentBackwards,
    );
    assert_eq!(cadence.association(), Some(association));
    assert!(matches!(
        cadence.reset(0),
        Err(X11GpuOutputError::OutstandingOpportunity)
    ));
    let completion = cadence.finish_not_submitted(3 * FRAME_NS).unwrap();
    assert_eq!(
        (completion.pacing.feedback, completion.association),
        (FrameFeedback::Dropped, Some(association))
    );
    assert_eq!(completion.history.unwrap().serial, 4);
    assert_eq!(cadence.metrics().dropped_frames, 1);
    pacing(cadence.reset(u64::MAX), FramePacingError::TimeOverflow);
    assert_eq!(
        cadence.metrics().dropped_frames,
        1,
        "a refused reset keeps the timeline"
    );
}

#[test]
fn abandoning_an_unfinished_submission_leaves_its_history_independently_owned() {
    let context = MainContext::new();
    let (output, _worker) = gpu_output(&context);
    let mut cadence = X11GpuCadence::new(&output, config(), 0).unwrap();
    let opportunity = ready(&mut cadence, FRAME_NS);
    let mut future = cadence.submit(opportunity, frame(), 1, schedule()).unwrap();
    let abandoned = cadence.abandon(FRAME_NS).unwrap();
    assert_eq!(abandoned.pacing.feedback, FrameFeedback::Dropped);
    assert_eq!(abandoned.association.unwrap().output_id, future.id());
    assert!(
        abandoned.history.is_none(),
        "an unfinished history is not taken"
    );
    assert_eq!(
        future.status(),
        X11GpuOutputStatus::Queued,
        "abandonment cancels no accepted work"
    );
    assert!(pump(&context, || future.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut future)));
    assert_eq!(
        output.abandon_present_progress(1).unwrap().state(),
        X11GpuPresentState::NotSubmitted,
        "the output still owns the history"
    );

    let next = ready(&mut cadence, 2 * FRAME_NS);
    let cancelled = cadence.submit(next, frame(), 2, schedule()).unwrap();
    assert!(cancelled.cancel());
    assert!(pump(&context, || output
        .present_progress(2)
        .is_some_and(|history| history.pipeline_finished)));
    assert!(matches!(
        cadence.finish_observed(2 * FRAME_NS, FrameFeedback::Presented),
        Err(X11GpuOutputError::HistoryPending)
    ));
    let completion = cadence.finish_not_submitted(2 * FRAME_NS).unwrap();
    assert_eq!(
        completion.history.map(|history| history.state()),
        Some(X11GpuPresentState::NotSubmitted),
        "a cancelled submission completes as dropped with its history"
    );
    assert!(matches!(
        cadence.finish_not_submitted(2 * FRAME_NS),
        Err(X11GpuOutputError::NoSubmission)
    ));
}

#[test]
fn cadence_lifecycle_across_output_closure_reset_and_drop_keeps_histories_with_the_output() {
    let context = MainContext::new();
    let (output, _worker) = gpu_output(&context);
    let mut cadence = X11GpuCadence::new(&output, config(), 0).unwrap();
    assert!(matches!(
        cadence.finish_observed(0, FrameFeedback::Presented),
        Err(X11GpuOutputError::NoSubmission)
    ));
    let first = ready(&mut cadence, FRAME_NS);
    let mut future = cadence.submit(first, frame(), 1, schedule()).unwrap();
    let association = cadence.association().unwrap();
    for _ in 0..2 {
        assert!(matches!(
            cadence.finish_observed(FRAME_NS, FrameFeedback::Presented),
            Err(X11GpuOutputError::HistoryPending)
        ));
        assert_eq!(cadence.association(), Some(association));
        assert_eq!(cadence.outstanding(), Some(first));
    }
    assert!(pump(&context, || future.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut future)));
    cadence.finish_not_submitted(FRAME_NS).unwrap();

    let second = ready(&mut cadence, 2 * FRAME_NS);
    output.request_shutdown();
    assert!(matches!(
        cadence.submit(second, frame(), 2, schedule()),
        Err(X11GpuOutputError::Closed)
    ));
    assert!(cadence.association().is_none());
    let released = cadence.abandon(2 * FRAME_NS).unwrap();
    assert_eq!(
        (released.pacing.opportunity, released.association),
        (second, None)
    );
    cadence.reset(5 * FRAME_NS).unwrap();
    assert_eq!(cadence.metrics().issued_frames, 0, "fresh timeline");
    assert!(matches!(
        cadence.request(5 * FRAME_NS).unwrap(),
        PacingDecision::Wait { .. }
    ));
    let third = ready(&mut cadence, 6 * FRAME_NS);
    assert!(matches!(
        cadence.submit(third, frame(), 3, schedule()),
        Err(X11GpuOutputError::Closed)
    ));
    drop(cadence);
    assert!(output.is_closed());

    let (live, _worker) = gpu_output(&context);
    let mut owner = X11GpuCadence::new(&live, config(), 0).unwrap();
    let opportunity = ready(&mut owner, FRAME_NS);
    let mut kept = owner.submit(opportunity, frame(), 9, schedule()).unwrap();
    drop(owner);
    assert!(pump(&context, || kept.status() == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut kept)));
    assert_eq!(
        live.take_present_progress(9).unwrap().state(),
        X11GpuPresentState::NotSubmitted,
        "a dropped cadence leaves its submission's history with the output"
    );
    assert!(
        matches!(
            live.submit(frame(), 9, schedule()),
            Err(X11GpuOutputError::PresentSerialOrder)
        ),
        "tracking stays enabled after the cadence is dropped"
    );
}

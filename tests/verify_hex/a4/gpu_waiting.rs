//! Module: hex_toolkit.tests.verify_hex.a4.gpu_waiting
//! Purpose: Prove the GPU output's newest-waiting-scene and Present-history boundaries: waiting
//! input is promoted only when task and history capacity permit, history collection and
//! abandonment promote it, stale or refused calls never disturb it, and history waiters release
//! only their own claim on drop or closure.
//! Created: 2026-11-29
//! Architecture: Real Present selections on the runner's Xvfb with a CPU vector queue that
//! refuses DMA-BUF export, so every task ends NotSubmitted at the Render stage; the caller
//! drives the MainContext and polls futures by hand.

use crate::hex_a4_support::{
    Gate, GateGuard, SLOTS, counting_waker, frame, gated_queue, gpu_output, output_on, poll_once,
    pump, render_refused, schedule, settle, wait,
};
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::vulkan::dma_buf::VulkanDmaBufFormat;
use hex_toolkit::x11_output::{X11GpuOutputError, X11GpuOutputStatus, X11GpuPresentState};
use std::sync::Arc;

#[test]
fn waiting_input_stays_queued_until_history_collection_or_abandonment_frees_capacity() {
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
    settle(&context);
    assert_eq!(
        waiting.status(),
        X11GpuOutputStatus::Queued,
        "three uncollected histories still occupy the capacity"
    );
    assert_eq!(output.unfinished(), 0);
    assert!(
        output.present_progress(4).is_none(),
        "unpromoted input has no history"
    );
    assert!(matches!(
        wait(&mut Box::pin(output.wait_present_progress(4))),
        Err(X11GpuOutputError::MissingHistory)
    ));
    assert!(output.take_present_progress(99).is_none());
    assert!(output.abandon_present_progress(99).is_none());
    settle(&context);
    assert_eq!(
        waiting.status(),
        X11GpuOutputStatus::Queued,
        "a refused collection promotes nothing"
    );

    assert_eq!(output.take_present_progress(1).unwrap().serial, 1);
    assert!(pump(&context, || waiting.status()
        == X11GpuOutputStatus::Completed));
    assert!(
        render_refused(wait(&mut waiting)),
        "collection promoted the waiting scene"
    );
    let mut second = output.submit(frame(), 5, schedule()).unwrap();
    settle(&context);
    assert_eq!(second.status(), X11GpuOutputStatus::Queued);
    assert_eq!(
        output.abandon_present_progress(2).unwrap().state(),
        X11GpuPresentState::NotSubmitted
    );
    assert!(pump(&context, || second.status()
        == X11GpuOutputStatus::Completed));
    assert!(
        render_refused(wait(&mut second)),
        "abandonment promoted it too"
    );

    let mut last = output.submit(frame(), 6, schedule()).unwrap();
    output.request_shutdown();
    assert!(matches!(wait(&mut last), Err(X11GpuOutputError::Closed)));
    assert_eq!(output.take_present_progress(3).unwrap().serial, 3);
    settle(&context);
    assert_eq!(
        output.unfinished(),
        0,
        "collection after closure starts nothing"
    );
    let remaining: Vec<u32> = [4, 5]
        .iter()
        .filter_map(|serial| {
            output
                .present_progress(*serial)
                .map(|history| history.serial)
        })
        .collect();
    assert_eq!(remaining, vec![4, 5], "promoted histories stay retained");
}

#[test]
fn stale_serials_cancellation_and_fifo_switches_never_disturb_the_waiting_scene() {
    let context = MainContext::new();
    let (output, _worker) = gpu_output(&context);
    output.configure_queue_mode(FrameQueueMode::LatestPending);
    let mut busy: Vec<_> = (1..=SLOTS as u32)
        .map(|serial| output.submit(frame(), serial, schedule()).unwrap())
        .collect();
    let waiting = output.submit(frame(), 10, schedule()).unwrap();
    for stale in [0, 3, 10] {
        assert!(matches!(
            output.submit(frame(), stale, schedule()),
            Err(X11GpuOutputError::PresentSerialOrder)
        ));
    }
    assert_eq!(
        waiting.status(),
        X11GpuOutputStatus::Queued,
        "refused serials replace nothing"
    );
    drop(waiting);
    let mut next = output.submit(frame(), 11, schedule()).unwrap();
    assert_eq!(
        next.status(),
        X11GpuOutputStatus::Queued,
        "the dropped waiting scene left its slot empty"
    );
    let replaced = output.submit(frame(), 12, schedule()).unwrap();
    assert!(matches!(
        wait(&mut next),
        Err(X11GpuOutputError::Superseded)
    ));
    assert!(
        !next.cancel(),
        "a superseded scene cannot be cancelled again"
    );
    assert!(replaced.cancel());
    assert!(!replaced.cancel(), "cancellation is once-only");

    let mut kept = output.submit(frame(), 13, schedule()).unwrap();
    output.configure_queue_mode(FrameQueueMode::Fifo);
    assert_eq!(output.queue_mode(), FrameQueueMode::Fifo);
    assert!(
        matches!(
            output.submit(frame(), 14, schedule()),
            Err(X11GpuOutputError::Backpressure)
        ),
        "FIFO refuses while a scene waits and every slot is busy"
    );
    assert_eq!(kept.status(), X11GpuOutputStatus::Queued);
    assert!(pump(&context, || kept.status() == X11GpuOutputStatus::Completed));
    assert!(
        render_refused(wait(&mut kept)),
        "the waiting scene is still promoted after the mode switch"
    );
    for future in &mut busy {
        assert!(render_refused(wait(future)));
    }
    output.request_shutdown();
    assert!(matches!(
        output.submit(frame(), 20, schedule()),
        Err(X11GpuOutputError::Closed)
    ));
}

#[test]
fn history_waiters_release_only_their_own_claim_on_drop_or_closure() {
    let context = MainContext::new();
    let (output, _worker) = gpu_output(&context);
    output.enable_present_tracking();
    let mut first = output.submit(frame(), 1, schedule()).unwrap();
    let (_, waker) = counting_waker();
    let mut dropped = Box::pin(output.wait_present_progress(1));
    assert!(poll_once(&mut dropped, &waker).is_pending());
    drop(dropped);
    assert!(pump(&context, || first.status() == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut first)));
    assert_eq!(
        output.take_present_progress(1).unwrap().state(),
        X11GpuPresentState::NotSubmitted,
        "a dropped waiter left the history for manual collection"
    );

    let mut second = output.submit(frame(), 2, schedule()).unwrap();
    let mut winner = Box::pin(output.wait_present_progress(2));
    let mut loser = Box::pin(output.wait_present_progress(2));
    assert!(poll_once(&mut winner, &waker).is_pending());
    assert!(poll_once(&mut loser, &waker).is_pending());
    assert!(pump(&context, || second.status()
        == X11GpuOutputStatus::Completed));
    assert!(render_refused(wait(&mut second)));
    assert_eq!(wait(&mut winner).unwrap().serial, 2);
    assert!(
        matches!(wait(&mut loser), Err(X11GpuOutputError::MissingHistory)),
        "a ready result is transferred exactly once"
    );

    let gate = Arc::new(Gate::default());
    let _guard = GateGuard(Arc::clone(&gate));
    let queue = gated_queue(FrameQueueMode::Fifo, gate);
    let (held_output, _held_worker) =
        output_on(&context, queue.clone(), VulkanDmaBufFormat::Bgra8888);
    held_output.enable_present_tracking();
    let _held: Vec<_> = (0..SLOTS).map(|_| queue.submit(frame()).unwrap()).collect();
    let mut parked = held_output.submit(frame(), 3, schedule()).unwrap();
    settle(&context);
    let mut closing = Box::pin(held_output.wait_present_progress(3));
    assert!(poll_once(&mut closing, &waker).is_pending());
    held_output.request_shutdown();
    assert!(
        matches!(
            poll_once(&mut closing, &waker),
            std::task::Poll::Ready(Err(X11GpuOutputError::Closed))
        ),
        "closure ends a waiter whose history is unfinished"
    );
    assert!(
        !held_output.present_progress(3).unwrap().pipeline_finished,
        "the unfinished history stays retained"
    );
    assert!(pump(&context, || parked.status()
        == X11GpuOutputStatus::Completed));
    assert!(matches!(wait(&mut parked), Err(X11GpuOutputError::Closed)));
    let history = held_output.take_present_progress(3).unwrap();
    assert_eq!(history.state(), X11GpuPresentState::NotSubmitted);
    assert!(matches!(
        wait(&mut Box::pin(held_output.wait_present_progress(3))),
        Err(X11GpuOutputError::MissingHistory)
    ));
}

//! Module: hex_toolkit.tests.verify_hex.fc.workers
//! Purpose: Prove the sticky one-bit scheduling diagnosis of vector queue jobs, capacity
//! observers and presentation requests: panicking wake bodies, replaced-waker and final waker
//! drops are contained outside locks, results are never replaced, the workers keep serving and
//! the bit survives result transfer and worker loss.
//! Created: 2026-12-02
//! Architecture: CPU readback queues held at a gate and a presentation worker whose gated factory
//! refuses, so no GPU or display work runs; futures are polled by hand with hostile wakers.

use crate::hex_a4_support::{Gate, GateGuard, counting_waker, gated_queue, poll_once, wait};
use crate::hex_h04_support::{BLUE, RED, rectangle, scene, solid};
use hex_toolkit::frame_queue::{FrameQueueMode, FrameStatus};
use hex_toolkit::presentation_worker::{
    PresentationRequest, PresentationWorker, PresentationWorkerError,
};
use hex_toolkit::vector_queue::{MAX_VECTOR_FRAMES, VectorAdmissionError, VectorQueueError};
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::presentation::PresentationError;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Poll, Wake, Waker};
use std::time::{Duration, Instant};

const JOIN_LIMIT: Duration = Duration::from_secs(5);
const JOIN_STEP: Duration = Duration::from_millis(5);

/// A waker whose wake panics, as a broken executor's might.
struct PanickingWake;

impl Wake for PanickingWake {
    fn wake(self: Arc<Self>) {
        panic!("waker panic injected by the test");
    }
}

/// A waker whose last drop panics once armed (never during an unwind).
struct DropPanicWake(AtomicBool);

impl Wake for DropPanicWake {
    fn wake(self: Arc<Self>) {}
}

impl Drop for DropPanicWake {
    fn drop(&mut self) {
        if self.0.load(Ordering::SeqCst) && !std::thread::panicking() {
            panic!("waker drop panic injected by the test");
        }
    }
}

fn panicking() -> Waker {
    Waker::from(Arc::new(PanickingWake))
}

fn drop_panicking() -> Waker {
    Waker::from(Arc::new(DropPanicWake(AtomicBool::new(true))))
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

fn eventually(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + JOIN_LIMIT;
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        std::thread::sleep(JOIN_STEP);
    }
    done()
}

#[test]
fn vector_waker_faults_are_contained_sticky_and_never_replace_results() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let queue = gated_queue(FrameQueueMode::Fifo, Arc::clone(&gate));
    let mut woken = queue.submit(frame()).unwrap();
    let mut replaced = queue.submit(frame()).unwrap();
    let mut clean = queue.submit(frame()).unwrap();
    assert!(poll_once(&mut woken, &panicking()).is_pending());
    assert!(poll_once(&mut replaced, &drop_panicking()).is_pending());
    assert!(!replaced.scheduling_fault());
    let (count, waker) = counting_waker();
    assert!(poll_once(&mut replaced, &waker).is_pending());
    assert!(
        replaced.scheduling_fault(),
        "the retired waker's drop panic is caught at replacement"
    );
    let (clean_count, clean_waker) = counting_waker();
    assert!(poll_once(&mut clean, &clean_waker).is_pending());

    let mut observer = queue.wait_for_capacity().unwrap();
    assert!(poll_once(&mut observer, &panicking()).is_pending());
    guard.release();
    assert!(
        eventually(|| clean_count.count() == 1),
        "later jobs still complete"
    );
    assert!(count.count() >= 1);
    assert!(matches!(
        poll_once(&mut woken, &counting_waker().1),
        Poll::Ready(Ok(_))
    ));
    assert!(
        woken.scheduling_fault(),
        "the panicking wake body was contained and recorded"
    );
    assert!(wait(&mut replaced).is_ok(), "results are never replaced");
    assert!(wait(&mut clean).is_ok());
    assert!(!clean.scheduling_fault(), "faults are per job");
    assert!(eventually(|| matches!(
        poll_once(&mut observer, &counting_waker().1),
        Poll::Ready(Ok(()))
    )));
    assert!(observer.scheduling_fault());
    assert!(!queue.is_closed(), "the worker survived every hook");

    let mut after = queue.submit(frame()).unwrap();
    assert!(wait(&mut after).is_ok());
    queue.request_shutdown();
    assert!(eventually(|| queue.try_join().unwrap()));
    assert!(
        woken.scheduling_fault() && replaced.scheduling_fault(),
        "the bits outlive result transfer and the worker"
    );
}

#[test]
fn final_waker_disposal_and_shutdown_wakes_are_guarded_without_cancelling_running_work() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let queue = gated_queue(FrameQueueMode::Fifo, Arc::clone(&gate));
    let mut running = queue.submit(frame()).unwrap();
    let mut queued: Vec<_> = (1..MAX_VECTOR_FRAMES)
        .map(|_| queue.submit(frame()).unwrap())
        .collect();
    assert!(poll_once(&mut running, &drop_panicking()).is_pending());
    assert!(eventually(|| running.status() == FrameStatus::Running));
    drop(running);
    let mut observer = queue.wait_for_capacity().unwrap();
    assert!(poll_once(&mut observer, &panicking()).is_pending());
    let dropped = queue.wait_for_capacity().unwrap();
    let mut probe = dropped;
    assert!(poll_once(&mut probe, &drop_panicking()).is_pending());
    drop(probe);
    for future in &mut queued {
        assert!(poll_once(future, &panicking()).is_pending());
    }
    queue.request_shutdown();
    assert!(matches!(
        poll_once(&mut observer, &counting_waker().1),
        Poll::Ready(Err(VectorAdmissionError::Closed))
    ));
    assert!(
        observer.scheduling_fault(),
        "the closing wake ran outside the queue lock and was contained"
    );
    guard.release();
    for future in &mut queued {
        assert!(eventually(|| future.status() == FrameStatus::Completed));
        assert!(
            future.scheduling_fault(),
            "termination woke the queued job outside the lock"
        );
        assert!(matches!(wait(future), Err(VectorQueueError::Closed)));
    }
    assert!(eventually(|| queue.try_join().unwrap()), "the worker exits");
}

#[test]
fn presentation_waker_faults_survive_worker_loss_and_keep_the_original_failure() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let worker = PresentationWorker::with_factory_mode(FrameQueueMode::Fifo, move || {
        factory_gate.pass();
        Err(PresentationError::Unsupported(
            "factory refusal injected by the test",
        ))
    })
    .unwrap();
    let mut woken = worker.submit(PresentationRequest::Info).unwrap();
    let mut replaced = worker.submit(PresentationRequest::Info).unwrap();
    let mut clean = worker.submit(PresentationRequest::Info).unwrap();
    assert!(poll_once(&mut woken, &panicking()).is_pending());
    assert!(poll_once(&mut replaced, &drop_panicking()).is_pending());
    assert!(poll_once(&mut replaced, &counting_waker().1).is_pending());
    assert!(replaced.scheduling_fault());
    let (count, waker) = counting_waker();
    assert!(poll_once(&mut clean, &waker).is_pending());
    guard.release();
    assert!(eventually(|| count.count() == 1));
    for future in [&mut woken, &mut replaced, &mut clean] {
        assert!(
            matches!(
                wait(future),
                Err(PresentationWorkerError::InitializationFailed(_))
            ),
            "a contained hook never turns the failure into WorkerPanicked"
        );
    }
    assert!(woken.scheduling_fault() && replaced.scheduling_fault());
    assert!(!clean.scheduling_fault());
    assert!(eventually(|| worker.try_join()));
    assert!(
        woken.scheduling_fault(),
        "the bit survives result transfer and worker loss"
    );
    assert!(matches!(
        wait(&mut woken),
        Err(PresentationWorkerError::AlreadyTaken)
    ));
}

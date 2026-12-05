//! Module: hex_toolkit.tests.verify_hex.a4.gpu_capacity
//! Purpose: Prove render capacity waiting in the caller-context GPU output pipeline: a task
//! parks only after vector queue Backpressure, retries once capacity returns, and output
//! closure wakes a parked task without closing the caller's shared render queue.
//! Created: 2026-11-29
//! Architecture: A shared CPU vector queue is filled by caller readback jobs held at a gate,
//! so the output's DMA-BUF admission meets Backpressure. Releasing the gate frees capacity and
//! the retried export is refused by the CPU backend, so no GPU or DRI3 work ever runs.

use crate::hex_a4_support::{
    Gate, GateGuard, SLOTS, frame, gated_queue, gpu_output, output_on, pump, render_refused,
    schedule, settle, wait,
};
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::vector_queue::{VectorAdmissionError, VectorFrameQueue, VectorQueueError};
use hex_toolkit::vulkan::dma_buf::VulkanDmaBufFormat;
use hex_toolkit::x11_output::{X11GpuOutputError, X11GpuOutputStatus, X11GpuPresentState};
use std::sync::Arc;

/// Fills every vector queue slot with caller readback jobs held at the gate.
fn fill(queue: &VectorFrameQueue) -> Vec<hex_toolkit::vector_queue::VectorFrameFuture> {
    let held: Vec<_> = (0..SLOTS).map(|_| queue.submit(frame()).unwrap()).collect();
    assert!(matches!(
        queue
            .submit(frame())
            .map(|_| ())
            .map_err(|rejection| rejection.error),
        Err(VectorQueueError::Backpressure)
    ));
    held
}

fn held_queue() -> (VectorFrameQueue, GateGuard) {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    (gated_queue(FrameQueueMode::Fifo, gate), guard)
}

#[test]
fn a_task_parks_only_after_queue_backpressure_and_retries_its_scene_when_capacity_returns() {
    let context = MainContext::new();
    let (direct, _direct_worker) = gpu_output(&context);
    let mut immediate = direct.submit(frame(), 1, schedule()).unwrap();
    assert!(pump(&context, || immediate.status()
        == X11GpuOutputStatus::Completed));
    assert!(
        render_refused(wait(&mut immediate)),
        "a queue with capacity is submitted to at once"
    );

    let (queue, guard) = held_queue();
    let (output, _worker) = output_on(&context, queue.clone(), VulkanDmaBufFormat::Bgra8888);
    output.enable_present_tracking();
    let mut held = fill(&queue);
    let mut parked = output.submit(frame(), 7, schedule()).unwrap();
    settle(&context);
    assert_eq!(
        parked.status(),
        X11GpuOutputStatus::Rendering,
        "the task waits inside the render stage"
    );
    assert_eq!(output.unfinished(), 1, "the parked task keeps its slot");
    let history = output.present_progress(7).unwrap();
    assert_eq!(
        (history.state(), history.pipeline_finished),
        (X11GpuPresentState::Preparing, false),
        "the serial's history is retained while waiting"
    );
    guard.release();
    assert!(pump(&context, || parked.status()
        == X11GpuOutputStatus::Completed));
    assert!(
        render_refused(wait(&mut parked)),
        "the retried admission reached the backend, which refuses export"
    );
    for job in &mut held {
        assert!(wait(job).is_ok(), "caller jobs ran to completion first");
    }
    let finished = output.take_present_progress(7).unwrap();
    assert_eq!(finished.state(), X11GpuPresentState::NotSubmitted);
    assert_eq!(output.unfinished(), 0);
}

#[test]
fn shutdown_wakes_a_task_parked_on_render_capacity_and_keeps_the_shared_queue_open() {
    let context = MainContext::new();
    let (queue, guard) = held_queue();
    let (output, _worker) = output_on(&context, queue.clone(), VulkanDmaBufFormat::Bgra8888);
    let mut held = fill(&queue);
    let mut parked = output.submit(frame(), 1, schedule()).unwrap();
    settle(&context);
    assert_eq!(parked.status(), X11GpuOutputStatus::Rendering);
    output.request_shutdown();
    output.request_shutdown();
    assert!(
        pump(&context, || parked.status()
            == X11GpuOutputStatus::Completed),
        "closure must wake the parked task while the queue is still full"
    );
    assert!(matches!(wait(&mut parked), Err(X11GpuOutputError::Closed)));
    assert_eq!(output.unfinished(), 0);
    assert!(
        !queue.is_closed(),
        "the caller's shared render queue stays open"
    );

    let (second, _second_worker) = output_on(&context, queue.clone(), VulkanDmaBufFormat::Rgba8888);
    let mut orphan = second.submit(frame(), 1, schedule()).unwrap();
    settle(&context);
    assert_eq!(orphan.status(), X11GpuOutputStatus::Rendering);
    drop(second);
    assert!(
        pump(&context, || orphan.status()
            == X11GpuOutputStatus::Completed),
        "dropping the last output handle closes it and wakes the parked task"
    );
    assert!(matches!(wait(&mut orphan), Err(X11GpuOutputError::Closed)));
    assert!(!queue.is_closed());
    guard.release();
    for job in &mut held {
        assert!(
            wait(job).is_ok(),
            "held caller jobs finish after the outputs closed"
        );
    }
    let mut later = queue.submit(frame()).unwrap();
    assert!(
        wait(&mut later).is_ok(),
        "the shared queue still admits work"
    );
}

#[test]
fn closing_the_shared_queue_ends_parked_and_later_tasks_with_its_original_cause() {
    let context = MainContext::new();
    let (queue, _guard) = held_queue();
    let (output, _worker) = output_on(&context, queue.clone(), VulkanDmaBufFormat::Bgra8888);
    let _held = fill(&queue);
    let mut parked = output.submit(frame(), 1, schedule()).unwrap();
    settle(&context);
    assert_eq!(parked.status(), X11GpuOutputStatus::Rendering);
    queue.request_shutdown();
    assert!(pump(&context, || parked.status()
        == X11GpuOutputStatus::Completed));
    assert!(
        matches!(
            wait(&mut parked),
            Err(X11GpuOutputError::RenderCapacity(
                VectorAdmissionError::Closed
            ))
        ),
        "the capacity wait ends with the queue's closure"
    );
    assert!(!output.is_closed(), "the output itself stays open");
    let mut later = output.submit(frame(), 2, schedule()).unwrap();
    assert!(pump(&context, || later.status() == X11GpuOutputStatus::Completed));
    assert!(
        matches!(
            wait(&mut later),
            Err(X11GpuOutputError::Render(VectorQueueError::Closed))
        ),
        "a closed queue refuses admission instead of being waited for"
    );
    assert_eq!(output.unfinished(), 0);
}

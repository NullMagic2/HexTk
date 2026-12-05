//! Module: hex_toolkit.tests.verify_hex.a4.gpu_poll
//! Purpose: Prove the GPU output's native event pump and target admission across output and
//! worker lifetimes: polls keep returning the whole message prefix after output closure, end
//! with the worker's closure, and explicit storage formats admit the same task lifecycle.
//! Created: 2026-11-29
//! Architecture: Real Present selections on the runner's Xvfb; a NotifyMSC on the output's own
//! selection produces genuine traffic for the pump. A CPU vector queue refuses DMA-BUF export,
//! so tasks never reach import or Present.

use crate::hex_a4_support::{
    Gate, GateGuard, NATIVE_WAIT, POLL_STEP, SLOTS, both, frame, gated_queue, pump, refusing_queue,
    render_refused, run, schedule, selection, settle, wait,
};
use hex_toolkit::context::MainContext;
use hex_toolkit::frame_queue::FrameQueueMode;
use hex_toolkit::vulkan::dma_buf::VulkanDmaBufFormat;
use hex_toolkit::x11::{X11PresentEventMask, X11ServerMessage};
use hex_toolkit::x11_output::{
    X11GpuOutput, X11GpuOutputError, X11GpuOutputStage, X11GpuOutputStatus,
    X11GpuPresentEventEffect,
};
use hex_toolkit::x11_worker::{X11Operation, X11WorkerError};
use std::sync::Arc;
use std::time::Instant;

#[test]
fn the_native_pump_outlives_output_closure_and_ends_with_the_worker() {
    let context = MainContext::new();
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
    output.enable_present_tracking();
    let fresh = wait(&mut Box::pin(output.poll_present_events(4))).unwrap();
    assert_eq!(fresh.native.maximum, 4);
    assert!(fresh.events.len() <= fresh.native.messages.len());
    output.request_shutdown();
    run(
        &worker,
        X11Operation::NotifyPresentMsc {
            selection,
            serial: 5,
            schedule: schedule(),
        },
    );
    let mut seen = Vec::new();
    let deadline = Instant::now() + NATIVE_WAIT;
    while seen.is_empty() && Instant::now() < deadline {
        let report = wait(&mut Box::pin(output.poll_present_events(8))).unwrap();
        for event in &report.events {
            assert!(matches!(
                report.native.messages[event.message_index],
                X11ServerMessage::Event(_)
            ));
            seen.push(*event.effect.as_ref().unwrap());
        }
        std::thread::sleep(POLL_STEP);
    }
    assert_eq!(
        seen,
        vec![X11GpuPresentEventEffect::Untracked],
        "a closed output still classifies its own selection's MSC completion"
    );
    assert!(output.present_progress(5).is_none());
    worker.request_shutdown();
    assert!(matches!(
        wait(&mut Box::pin(output.poll_present_events(4))),
        Err(X11GpuOutputError::Native {
            stage: X11GpuOutputStage::Query,
            error: X11WorkerError::Closed
        })
    ));
}

#[test]
fn explicit_storage_formats_admit_the_same_task_lifecycle_until_shutdown() {
    let context = MainContext::new();
    let (_, complete_only) = selection(X11PresentEventMask::COMPLETE);
    for format in [VulkanDmaBufFormat::Rgba8888, VulkanDmaBufFormat::Bgra8888] {
        let gate = Arc::new(Gate::default());
        let guard = GateGuard(Arc::clone(&gate));
        let queue = gated_queue(FrameQueueMode::Fifo, gate);
        let (worker, selection) = selection(both());
        assert!(matches!(
            X11GpuOutput::with_queue(
                context.clone(),
                queue.clone(),
                worker.clone(),
                complete_only,
                format,
                None,
            ),
            Err(X11GpuOutputError::InvalidSelection)
        ));
        let output = X11GpuOutput::with_queue(
            context.clone(),
            queue.clone(),
            worker,
            selection,
            format,
            None,
        )
        .unwrap();
        let held: Vec<_> = (0..SLOTS).map(|_| queue.submit(frame()).unwrap()).collect();
        let mut task = output.submit(frame(), 1, schedule()).unwrap();
        assert_eq!(task.status(), X11GpuOutputStatus::Queued);
        settle(&context);
        assert_eq!(task.status(), X11GpuOutputStatus::Rendering, "{format:?}");
        assert!(!task.cancel(), "a started task cannot be cancelled");
        guard.release();
        assert!(pump(&context, || task.status() == X11GpuOutputStatus::Completed));
        assert!(render_refused(wait(&mut task)), "{format:?}");
        assert_eq!(task.status(), X11GpuOutputStatus::Taken);
        drop(held);
        output.request_shutdown();
        assert!(matches!(
            output.submit(frame(), 2, schedule()),
            Err(X11GpuOutputError::Closed)
        ));
        assert_eq!(output.unfinished(), 0);
    }
}

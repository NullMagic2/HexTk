//! Module: hex_toolkit.tests.verify_hex.h04.queues
//! Purpose: Prove the background vector queue: worker-owned renderer selection and identity,
//! bounded FIFO and latest-pending admission, once-only completions, cancellation, capacity
//! observers, shutdown, factory failures and panics, and per-backend output capability.
//! Created: 2026-11-18
//! Architecture: Admission scenarios use a custom CPU backend held at a Gate so queue states are
//! observed deterministically; renderer-backed scenarios use the automatic lavapipe renderer.
//! DMA_BUF is exercised only on refusal paths (custom backends and software renderers).

use crate::hex_h04_support::{
    BLUE, GPU_TOLERANCE, Gate, GateGuard, RED, assert_pixels_close, counting_waker, cpu, dims,
    linear_icc, poll_once, polygon, rectangle, scene, solid, srgb_icc, wait,
};
use hex_toolkit::frame_queue::{FrameQueueMode, FrameStatus};
use hex_toolkit::icc::IccProfile;
use hex_toolkit::managed_renderer::{ManagedVectorFinalFrame, ManagedVectorFinalPolicy};
use hex_toolkit::renderer::{GpuRenderError, RenderBackend, RenderFallback, Renderer};
use hex_toolkit::vector_queue::{
    MAX_VECTOR_FRAMES, VectorAdmissionError, VectorFrame, VectorFrameQueue, VectorJobFuture,
    VectorQueueError,
};
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::vulkan::dma_buf::{VulkanDmaBufFormat, VulkanDmaBufIccOutput};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

const STATUS_POLL: Duration = Duration::from_millis(2);
const STATUS_LIMIT: Duration = Duration::from_secs(5);

fn sized(width: u32) -> Arc<VectorScene> {
    Arc::new(scene(
        width,
        1,
        BLUE,
        VectorCoverage::Center,
        &[solid(rectangle(0.0, 0.0, 1.0, 1.0), RED)],
    ))
}

/// Custom CPU backend that records scene widths in execution order after passing the gate.
fn gated_queue(
    mode: FrameQueueMode,
    gate: &Arc<Gate>,
    log: &Arc<Mutex<Vec<u32>>>,
) -> VectorFrameQueue {
    let gate = Arc::clone(gate);
    let log = Arc::clone(log);
    VectorFrameQueue::with_factory(mode, move || {
        let renderer = Renderer::software();
        Ok(move |scene: &VectorScene| {
            gate.pass();
            log.lock().unwrap().push(scene.dimensions().width());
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

fn wait_status<T>(future: &VectorJobFuture<T>, status: FrameStatus) {
    let deadline = Instant::now() + STATUS_LIMIT;
    while future.status() != status {
        assert!(Instant::now() < deadline, "status {status:?} not reached");
        std::thread::sleep(STATUS_POLL);
    }
}

fn join(queue: &VectorFrameQueue) {
    let deadline = Instant::now() + STATUS_LIMIT;
    while !queue.try_join().unwrap() {
        assert!(Instant::now() < deadline, "vector worker did not exit");
        std::thread::sleep(STATUS_POLL);
    }
}

#[test]
fn default_queue_selects_lavapipe_on_its_worker_and_cpu_results_carry_no_device() {
    let queue = VectorFrameQueue::new(FrameQueueMode::Fifo).unwrap();
    let prepared = Arc::new(scene(
        9,
        6,
        BLUE,
        VectorCoverage::FourSamples,
        &[solid(polygon(&[(0.5, 0.5), (8.5, 1.0), (3.0, 5.5)]), RED)],
    ));
    let mut future = queue.submit(Arc::clone(&prepared)).unwrap();
    let result = wait(&mut future).unwrap();
    assert_eq!(result.frame.report.backend, RenderBackend::VulkanSoftware);
    let device = result.device.expect("native completions carry the device");
    assert!(device.software_device);
    assert_eq!(
        result.frame.report.device_name.as_deref(),
        Some(device.device_name.as_str())
    );
    assert_pixels_close(
        result.frame.surface().pixels(),
        cpu(&prepared).pixels(),
        GPU_TOLERANCE,
    );
    assert!(matches!(
        wait(&mut future),
        Err(VectorQueueError::AlreadyTaken)
    ));
    let software =
        VectorFrameQueue::with_renderer_factory(FrameQueueMode::Fifo, || Ok(Renderer::software()))
            .unwrap();
    let mut cpu_future = software.submit(Arc::clone(&prepared)).unwrap();
    let cpu_result = wait(&mut cpu_future).unwrap();
    assert_eq!(cpu_result.frame.report.backend, RenderBackend::Cpu);
    assert_eq!(
        cpu_result.frame.report.fallback,
        Some(RenderFallback::SoftwareRequested)
    );
    assert!(
        cpu_result.device.is_none(),
        "CPU work claims no native device"
    );
    assert_eq!(cpu_result.frame.surface().pixels(), cpu(&prepared).pixels());
    queue.request_shutdown();
    software.request_shutdown();
    join(&queue);
    join(&software);
}

#[test]
fn fifo_admission_bounds_unfinished_scenes_and_returns_the_rejected_scene() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let log = Arc::new(Mutex::new(Vec::new()));
    let queue = gated_queue(FrameQueueMode::Fifo, &gate, &log);
    assert_eq!(MAX_VECTOR_FRAMES, 3);
    let mut running = queue.submit(sized(1)).unwrap();
    wait_status(&running, FrameStatus::Running);
    let second = queue.submit(sized(2)).unwrap();
    let mut cancelled = queue.submit(sized(3)).unwrap();
    let rejected_scene = sized(4);
    let rejected = queue
        .submit(Arc::clone(&rejected_scene))
        .err()
        .expect("full");
    assert!(matches!(rejected.error, VectorQueueError::Backpressure));
    assert!(
        Arc::ptr_eq(&rejected.scene, &rejected_scene),
        "the exact scene comes back"
    );
    assert_eq!(second.status(), FrameStatus::Queued);
    assert!(cancelled.cancel());
    assert!(!cancelled.cancel(), "cancellation happens once");
    assert!(!running.cancel(), "running work is never cancelled");
    let mut fourth = queue.submit(rejected.scene).unwrap();
    let dropped = queue.submit(sized(5)).err().expect("still full");
    assert!(matches!(dropped.error, VectorQueueError::Backpressure));
    drop(second);
    let mut sixth = queue.submit(sized(6)).unwrap();
    guard.release();
    assert_eq!(
        wait(&mut running).unwrap().frame.surface().dimensions(),
        dims(1, 1)
    );
    assert!(matches!(
        wait(&mut cancelled),
        Err(VectorQueueError::Cancelled)
    ));
    assert_eq!(
        wait(&mut fourth).unwrap().frame.surface().dimensions(),
        dims(4, 1)
    );
    assert_eq!(
        wait(&mut sixth).unwrap().frame.surface().dimensions(),
        dims(6, 1)
    );
    assert_eq!(sixth.status(), FrameStatus::Taken);
    assert_eq!(
        *log.lock().unwrap(),
        [1, 4, 6],
        "dropped and cancelled scenes never ran"
    );
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn latest_pending_vector_admission_supersedes_only_the_queued_scene() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let log = Arc::new(Mutex::new(Vec::new()));
    let queue = gated_queue(FrameQueueMode::LatestPending, &gate, &log);
    let mut running = queue.submit(sized(1)).unwrap();
    wait_status(&running, FrameStatus::Running);
    let mut stale = queue.submit(sized(2)).unwrap();
    let mut staler = queue.submit(sized(3)).unwrap();
    let mut newest = queue.submit(sized(4)).unwrap();
    for _ in 0..4 {
        assert!(queue.wait_for_capacity().is_ok());
    }
    assert!(matches!(
        wait(&mut stale),
        Err(VectorQueueError::Superseded)
    ));
    assert!(matches!(
        wait(&mut staler),
        Err(VectorQueueError::Superseded)
    ));
    assert_eq!(
        running.status(),
        FrameStatus::Running,
        "running work is preserved"
    );
    guard.release();
    assert!(wait(&mut running).is_ok());
    assert_eq!(
        wait(&mut newest).unwrap().frame.surface().dimensions(),
        dims(4, 1)
    );
    assert_eq!(*log.lock().unwrap(), [1, 4]);
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn capacity_observers_resolve_once_on_release_unregister_on_drop_and_see_closure() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let log = Arc::new(Mutex::new(Vec::new()));
    let queue = gated_queue(FrameQueueMode::Fifo, &gate, &log);
    let mut ready = queue.wait_for_capacity().unwrap();
    let (ready_count, ready_waker) = counting_waker();
    assert!(matches!(
        poll_once(&mut ready, &ready_waker),
        Poll::Ready(Ok(()))
    ));
    assert!(matches!(
        poll_once(&mut ready, &ready_waker),
        Poll::Ready(Err(VectorAdmissionError::AlreadyTaken))
    ));
    assert_eq!(ready_count.count(), 0);
    let running = queue.submit(sized(1)).unwrap();
    wait_status(&running, FrameStatus::Running);
    let queued = queue.submit(sized(2)).unwrap();
    let third = queue.submit(sized(3)).unwrap();
    let mut observer = queue.wait_for_capacity().unwrap();
    let mut abandoned = queue.wait_for_capacity().unwrap();
    let (count, waker) = counting_waker();
    let (abandoned_count, abandoned_waker) = counting_waker();
    assert!(poll_once(&mut observer, &waker).is_pending());
    assert!(poll_once(&mut abandoned, &abandoned_waker).is_pending());
    drop(abandoned);
    assert!(third.cancel());
    assert_eq!(
        count.count(),
        1,
        "released capacity wakes the observer once"
    );
    assert_eq!(
        abandoned_count.count(),
        0,
        "dropped observers are unregistered"
    );
    assert!(matches!(
        poll_once(&mut observer, &waker),
        Poll::Ready(Ok(()))
    ));
    let fourth = queue.submit(sized(4)).unwrap();
    let mut closing = queue.wait_for_capacity().unwrap();
    let (closing_count, closing_waker) = counting_waker();
    assert!(poll_once(&mut closing, &closing_waker).is_pending());
    queue.request_shutdown();
    assert_eq!(closing_count.count(), 1);
    assert!(matches!(
        poll_once(&mut closing, &closing_waker),
        Poll::Ready(Err(VectorAdmissionError::Closed))
    ));
    assert!(matches!(
        queue.wait_for_capacity(),
        Err(VectorAdmissionError::Closed)
    ));
    guard.release();
    drop((running, queued, fourth));
    join(&queue);
}

#[test]
fn shutdown_and_owner_drop_keep_running_work_and_close_queued_work() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let log = Arc::new(Mutex::new(Vec::new()));
    let queue = gated_queue(FrameQueueMode::Fifo, &gate, &log);
    let clone = queue.clone();
    let mut running = queue.submit(sized(1)).unwrap();
    wait_status(&running, FrameStatus::Running);
    let mut queued = queue.submit(sized(2)).unwrap();
    clone.request_shutdown();
    assert!(queue.is_closed() && clone.is_closed());
    let refused = queue.submit(sized(3)).err().expect("closed");
    assert!(matches!(refused.error, VectorQueueError::Closed));
    assert_eq!(refused.scene.dimensions(), dims(3, 1));
    assert!(
        !queue.try_join().unwrap(),
        "the worker is still inside the backend"
    );
    guard.release();
    assert!(
        wait(&mut running).is_ok(),
        "accepted running work is not rolled back"
    );
    assert!(matches!(wait(&mut queued), Err(VectorQueueError::Closed)));
    join(&queue);
    assert!(
        clone.try_join().unwrap(),
        "joining again reports the finished worker"
    );

    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let dropped = gated_queue(FrameQueueMode::Fifo, &gate, &log);
    let mut orphan = dropped.submit(sized(7)).unwrap();
    wait_status(&orphan, FrameStatus::Running);
    let mut orphan_queued = dropped.submit(sized(8)).unwrap();
    drop(dropped);
    guard.release();
    assert!(
        wait(&mut orphan).is_ok(),
        "futures hold the queue weakly yet still complete"
    );
    assert!(matches!(
        wait(&mut orphan_queued),
        Err(VectorQueueError::Closed)
    ));
}

#[test]
fn factory_failures_and_backend_panics_complete_every_accepted_future() {
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let factory_gate = Arc::clone(&gate);
    let failing = VectorFrameQueue::with_factory(FrameQueueMode::Fifo, move || {
        factory_gate.pass();
        Err::<fn(&VectorScene) -> Result<VectorFrame, VectorQueueError>, _>(
            VectorQueueError::Cancelled,
        )
    })
    .unwrap();
    let mut first = failing.submit(sized(1)).unwrap();
    let mut second = failing.submit(sized(2)).unwrap();
    guard.release();
    for future in [&mut first, &mut second] {
        match wait(future) {
            Err(VectorQueueError::InitializationFailed(cause)) => {
                assert!(
                    matches!(*cause, VectorQueueError::Cancelled),
                    "original cause kept"
                )
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(matches!(
        failing.submit(sized(3)).err().unwrap().error,
        VectorQueueError::Closed
    ));
    join(&failing);
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let typed_gate = Arc::clone(&gate);
    let typed = VectorFrameQueue::with_renderer_factory(FrameQueueMode::Fifo, move || {
        typed_gate.pass();
        Err(VectorQueueError::Backpressure)
    })
    .unwrap();
    let mut typed_future = typed.submit(sized(1)).unwrap();
    guard.release();
    match wait(&mut typed_future) {
        Err(VectorQueueError::InitializationFailed(cause)) => {
            assert!(matches!(*cause, VectorQueueError::Backpressure))
        }
        other => panic!("unexpected {other:?}"),
    }
    join(&typed);

    let calls = Arc::new(AtomicUsize::new(0));
    let worker_calls = Arc::clone(&calls);
    let gate = Arc::new(Gate::default());
    let guard = GateGuard(Arc::clone(&gate));
    let worker_gate = Arc::clone(&gate);
    let panicking = VectorFrameQueue::with_factory(FrameQueueMode::Fifo, move || {
        Ok(
            move |_: &VectorScene| -> Result<VectorFrame, VectorQueueError> {
                worker_gate.pass();
                worker_calls.fetch_add(1, Ordering::SeqCst);
                panic!("backend failure injected by the test");
            },
        )
    })
    .unwrap();
    let mut running = panicking.submit(sized(1)).unwrap();
    wait_status(&running, FrameStatus::Running);
    let mut queued = panicking.submit(sized(2)).unwrap();
    guard.release();
    assert!(matches!(
        wait(&mut running),
        Err(VectorQueueError::WorkerPanicked)
    ));
    assert!(matches!(
        wait(&mut queued),
        Err(VectorQueueError::WorkerPanicked)
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(panicking.is_closed());
    join(&panicking);
}

#[test]
fn custom_backends_refuse_native_and_managed_outputs_before_any_driver_work() {
    let gate = Arc::new(Gate::default());
    gate.open();
    let log = Arc::new(Mutex::new(Vec::new()));
    let queue = gated_queue(FrameQueueMode::Fifo, &gate, &log);
    let scene = sized(2);
    let profile = linear_icc();
    let managed = queue
        .submit_managed_icc(
            Arc::clone(&scene),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::CpuFinal,
        )
        .err()
        .expect("custom backends cannot encode ICC");
    assert!(matches!(
        managed.error,
        VectorQueueError::ManagedIccBackendUnsupported
    ));
    assert!(Arc::ptr_eq(&managed.scene, &scene));
    let output = VulkanDmaBufIccOutput::new(&profile).unwrap();
    let gpu = queue
        .submit_gpu_icc(Arc::clone(&scene), output.clone())
        .err()
        .expect("refused before admission");
    assert!(matches!(
        gpu.error,
        VectorQueueError::GpuIccBackendUnsupported
    ));
    let mut export = queue.submit_dma_buf(Arc::clone(&scene)).unwrap();
    assert!(matches!(
        wait(&mut export),
        Err(VectorQueueError::DmaBufBackendUnsupported)
    ));
    let mut bgra = queue
        .submit_dma_buf_with_format(Arc::clone(&scene), VulkanDmaBufFormat::Bgra8888)
        .unwrap();
    assert!(matches!(
        wait(&mut bgra),
        Err(VectorQueueError::DmaBufBackendUnsupported)
    ));
    let mut icc_export = queue
        .submit_dma_buf_with_icc(Arc::clone(&scene), VulkanDmaBufFormat::Rgba8888, &output)
        .unwrap();
    assert!(matches!(
        wait(&mut icc_export),
        Err(VectorQueueError::DmaBufBackendUnsupported)
    ));
    assert!(
        log.lock().unwrap().is_empty(),
        "the readback callback never ran"
    );
    assert_eq!(
        Arc::strong_count(&profile),
        2,
        "only the prepared output retains the profile"
    );
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn renderer_queue_executes_gpu_icc_and_managed_jobs_with_original_owners() {
    let queue = VectorFrameQueue::new(FrameQueueMode::Fifo).unwrap();
    let prepared = Arc::new(scene(
        6,
        4,
        BLUE,
        VectorCoverage::FourSamples,
        &[solid(polygon(&[(0.5, 0.5), (5.5, 1.0), (2.0, 3.5)]), RED)],
    ));
    let profile: Arc<IccProfile> = srgb_icc();
    let output = VulkanDmaBufIccOutput::new(&profile).unwrap();
    let mut gpu = queue.submit_gpu_icc(Arc::clone(&prepared), output).unwrap();
    let mut cpu_final = queue
        .submit_managed_icc(
            Arc::clone(&prepared),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::CpuFinal,
        )
        .unwrap();
    let mut gpu_final = queue
        .submit_managed_icc(
            Arc::clone(&prepared),
            Arc::clone(&profile),
            ManagedVectorFinalPolicy::RequireGpuFinal,
        )
        .unwrap();
    let gpu = wait(&mut gpu).unwrap();
    assert!(Arc::ptr_eq(&gpu.output_profile, &profile));
    assert!(gpu.device.software_device);
    let cpu_final = wait(&mut cpu_final).unwrap();
    assert!(matches!(cpu_final, ManagedVectorFinalFrame::Cpu(_)));
    let gpu_final = wait(&mut gpu_final).unwrap();
    assert!(matches!(gpu_final, ManagedVectorFinalFrame::Gpu(_)));
    assert_pixels_close(
        gpu.surface.pixels(),
        cpu_final.surface().pixels(),
        GPU_TOLERANCE,
    );
    assert_pixels_close(
        gpu_final.surface().pixels(),
        cpu_final.surface().pixels(),
        GPU_TOLERANCE,
    );
    let steep = Arc::new(
        IccProfile::parse(&crate::hex_h04_support::icc_bytes(
            crate::hex_h04_support::SRGB_D50_PRIMARIES,
            std::array::from_fn(|_| {
                crate::hex_h04_support::IccCurveSpec::Parametric(1, vec![1.0, 100.0, -99.0])
            }),
        ))
        .unwrap(),
    );
    let mut refused = queue
        .submit_managed_icc(
            Arc::clone(&prepared),
            steep,
            ManagedVectorFinalPolicy::RequireGpuFinal,
        )
        .unwrap();
    match wait(&mut refused) {
        Err(VectorQueueError::ManagedIcc(error)) => {
            assert!(error.cpu_error.is_none() && error.gpu_refusal.is_some())
        }
        other => panic!("unexpected {other:?}"),
    }
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn software_typed_renderer_refuses_native_exports_without_cpu_descriptors() {
    let queue =
        VectorFrameQueue::with_renderer_factory(FrameQueueMode::Fifo, || Ok(Renderer::software()))
            .unwrap();
    let prepared = sized(3);
    let mut export = queue.submit_dma_buf(Arc::clone(&prepared)).unwrap();
    assert!(matches!(
        wait(&mut export),
        Err(VectorQueueError::DmaBuf(GpuRenderError::Unavailable(
            RenderFallback::SoftwareRequested
        )))
    ));
    let output = VulkanDmaBufIccOutput::new(&linear_icc()).unwrap();
    let mut gpu = queue
        .submit_gpu_icc(Arc::clone(&prepared), output.clone())
        .unwrap();
    assert!(matches!(
        wait(&mut gpu),
        Err(VectorQueueError::GpuIcc(GpuRenderError::Unavailable(_)))
    ));
    let mut managed = queue
        .submit_managed_icc(
            Arc::clone(&prepared),
            linear_icc(),
            ManagedVectorFinalPolicy::PreferGpuFinal,
        )
        .unwrap();
    assert!(matches!(
        wait(&mut managed).unwrap(),
        ManagedVectorFinalFrame::Cpu(_)
    ));
    let software = Renderer::software();
    assert!(matches!(
        software.render_vector_dma_buf(&prepared),
        Err(GpuRenderError::Unavailable(
            RenderFallback::SoftwareRequested
        ))
    ));
    assert!(matches!(
        software.render_vector_dma_buf_with_icc(&prepared, VulkanDmaBufFormat::Bgra8888, &output),
        Err(GpuRenderError::Unavailable(_))
    ));
    queue.request_shutdown();
    join(&queue);
}

#[test]
fn typed_renderer_factory_runs_once_on_the_worker_and_serves_mixed_outputs() {
    let calls = Arc::new(AtomicUsize::new(0));
    let names = Arc::new(Mutex::new(Vec::new()));
    let (factory_calls, factory_names) = (Arc::clone(&calls), Arc::clone(&names));
    let queue = VectorFrameQueue::with_renderer_factory(FrameQueueMode::Fifo, move || {
        factory_calls.fetch_add(1, Ordering::SeqCst);
        factory_names
            .lock()
            .unwrap()
            .push(std::thread::current().name().map(str::to_owned));
        Ok(Renderer::new())
    })
    .unwrap();
    let prepared = sized(4);
    let mut readback = queue.submit(Arc::clone(&prepared)).unwrap();
    let mut managed = queue
        .submit_managed_icc(
            Arc::clone(&prepared),
            linear_icc(),
            ManagedVectorFinalPolicy::PreferGpuFinal,
        )
        .unwrap();
    let mut again = queue.submit(Arc::clone(&prepared)).unwrap();
    let first = wait(&mut readback).unwrap();
    assert!(matches!(
        wait(&mut managed).unwrap(),
        ManagedVectorFinalFrame::Gpu(_)
    ));
    let second = wait(&mut again).unwrap();
    assert_eq!(first.device, second.device, "one renderer serves every job");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let names = names.lock().unwrap().clone();
    assert_eq!(names, [Some("hex-toolkit-vector-render".to_owned())]);
    assert_ne!(
        std::thread::current().name(),
        Some("hex-toolkit-vector-render"),
        "construction never happens on the submitting thread"
    );
    queue.request_shutdown();
    join(&queue);
}
